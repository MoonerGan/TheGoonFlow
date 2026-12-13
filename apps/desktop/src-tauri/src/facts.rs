//! #76 stage S7 / #78: the **facts job** — one cancellable, resumable, one-per-kind
//! job that answers, for every row in the library, what its file says about itself:
//! how big it is, how long it runs, how many pixels the original has.
//!
//! Three shapes of row, because the vault holds three:
//!
//! | row | size | duration / pixels | what a refusal writes |
//! |---|---|---|---|
//! | bytes in the vault (`media`) | `media.bytes`, already exact | the container's own atoms (`mvhd`, EBML `Duration`, `avih`/`strh`), sliced inside SQLCipher so no decrypted byte is ever written out | the fact stays NULL and `probe_note` says the atoms were silent |
//! | a file on disk (`sources.site='local'`) | `std::fs::metadata` | head slice, then the index slice if that is where the atom lives | a file that is gone is reported, never guessed |
//! | a link (any other `sources` row) | one ranged read + `Content-Length`/`Content-Range` | the head range, then a **tail** range if the index atom sits at the end | `Range` ignored, body over the cap, or 404 — each its own note |
//!
//! What the job never does: download a body to answer a filter word. Every read is
//! bounded ([`facts::HEAD_CAP`], [`facts::SECOND_CAP`]), and a host that will not
//! answer inside those bounds gets its fact left NULL with the reason named. A
//! `size>100mb` search against a link that refused still says "not measured" rather
//! than "no", which is the point of invariant 27.
//!
//! Resumable in both directions. `probed_at` marks every row this job looked at,
//! whether or not it learned anything, so a Stop in the middle resumes at the first
//! un-measured row and nothing is measured twice. `IFNULL` in [`db::record_source_facts`]
//! means a probe that cannot answer also cannot erase a fact some other path already
//! recorded. The one thing that *is* overwritten is a disk row whose file changed: a
//! replaced or resized file is a new fact, and the note says the file moved.

use crate::jobs::JobHandle;
use crate::Core;
use goon_core::db;
use goon_core::facts;
use serde::Serialize;
use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::time::Instant;

/// Rows per pass. Every pass is bounded so the vault lock is released between
/// batches — the same discipline the importers use — and Stop lands between rows.
/// This is also the knob the stage measured: how big a batch has to be before the
/// per-batch lock costs more than the reads.
pub const BATCH: usize = 200;

/// What the job learned. Every field counts rows, and the counts are what
/// [`JobHandle::finish`] prints: a job that just says "done" leaves the user
/// guessing whether it looked at four files or forty thousand.
#[derive(Debug, Default, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FactsReport {
    // stored originals
    pub media_rows: usize,
    pub media_pixels: usize,
    pub media_motion: usize,
    pub media_videos: usize,
    pub media_durations: usize,
    /// stored rows whose own atoms answered nothing
    pub media_silent: usize,
    // files on disk
    pub disk_rows: usize,
    pub disk_measured: usize,
    /// a size that changed because the file on disk changed
    pub disk_changed: usize,
    pub disk_gone: usize,
    // links
    pub link_rows: usize,
    pub link_measured: usize,
    /// refused: `Range` ignored, body over cap, or the file is not there
    pub link_refused: usize,
    // the one-time motion re-derive (#76 S7): rows somebody already read
    /// stamped `full` rows this run re-read because their `animated` was NULL
    pub motion_rows: usize,
    /// of those, rows whose own container answered, so `animated` is no longer NULL
    pub motion_derived: usize,
    /// rows re-read and still unable to answer — a truncated gif or a container this
    /// build does not recognise. Counted, not retried: re-asking a mute container is
    /// how a job becomes a permanent cost with no progress to show.
    pub motion_mute: usize,
    /// the marker already said this vault was swept, so this run read nothing — the
    /// honest answer for every run after the first, and the reason the pass is not
    /// O(library) forever
    pub motion_already_ran: bool,
    // extension backfill
    pub ext_from_url: usize,
    pub ext_from_mime: usize,
    /// items tagged by the disk pass, from a path this job `stat`'d as a file
    pub ext_from_path: usize,
    /// items with neither a name nor stored bytes to ask
    pub ext_ignorant: usize,
    pub stopped: bool,
    pub elapsed_ms: u128,
    /// refusal reasons, counted: `21 ignored Range`, `4 answered 404`…
    pub refusals: Vec<String>,
    /// what the job itself could not do — a batch the vault refused, a missing http
    /// client. Kept in the report because a pass that ended on an error must not read
    /// as a pass that finished, and the strip's note is gone the moment the job does.
    pub errors: Vec<String>,
    /// Where the wall-clock went, per pass. A job that reports only its total leaves
    /// the reader guessing whether the cost was the vault's bytes, a thousand sockets
    /// or a ten thousand item sweep — and those three have different fixes.
    pub stored_ms: u64,
    pub disk_ms: u64,
    pub link_ms: u64,
    pub tags_ms: u64,
    /// How long the motion re-derive took, kept out of the four-pass tail because it is
    /// a pass that runs **once per vault per reader version**: a run with nothing to do
    /// has nothing to time, and a tail that grows a zero every day is noise that hides
    /// the one day it mattered.
    pub motion_ms: u64,
    /// The same sentence [`FactsReport::summary`] builds, put on the wire so the UI
    /// prints this vocabulary rather than a second copy written in TypeScript.
    #[serde(default)]
    pub summary_text: String,
}

impl FactsReport {
    /// The sentence the activity strip shows when the job ends, and the tail of the
    /// command's return value.
    pub fn summary(&self) -> String {
        let mut bits = vec![format!(
            "{} stored, {} on disk, {} links measured",
            self.media_rows, self.disk_rows, self.link_measured
        )];
        if self.refusals.is_empty() {
            bits.push("nothing refused".into());
        } else {
            bits.push(format!("refused: {}", self.refusals.join(", ")));
        }
        if !self.errors.is_empty() {
            bits.push(format!("problems: {}", self.errors.join("; ")));
        }
        bits.push(format!(
            "extension tags: {} named by url, {} by mime, {} by path, {} nothing to ask",
            self.ext_from_url, self.ext_from_mime, self.ext_from_path, self.ext_ignorant
        ));
        // The motion re-derive gets a sentence only when it read rows, which is once per
        // vault per reader version. Saying "0 rows" on every later run would be the
        // report claiming credit for a thing it did not do, and the field
        // `motionAlreadyRan` already carries the fact that the sweep is finished.
        if self.motion_rows > 0 {
            let noun = if self.motion_rows == 1 { "row" } else { "rows" };
            bits.push(format!(
                "motion re-derived on {} stamped {}: {} answered, {} still silent, {:.1} s",
                self.motion_rows,
                noun,
                self.motion_derived,
                self.motion_mute,
                self.motion_ms as f64 / 1000.0
            ));
        }
        if self.stopped {
            bits.push("stopped early".into());
        }
        // The total, and where it went. "214.9 s" alone would leave the reader unable
        // to tell a vault that is slow because of its bytes from one that is slow
        // because of a thousand refusing hosts, and those two want different answers.
        bits.push(format!(
            "{:.1} s — {:.1} stored, {:.1} disk, {:.1} links, {:.1} tags",
            self.elapsed_ms as f64 / 1000.0,
            self.stored_ms as f64 / 1000.0,
            self.disk_ms as f64 / 1000.0,
            self.link_ms as f64 / 1000.0,
            self.tags_ms as f64 / 1000.0,
        ));
        bits.join(" — ")
    }
}

/// One answer about one source row: what was learned, and the reason when nothing
/// was. `note` goes into `sources.probe_note`, so the sentence outlives the job.
#[derive(Debug, Default, Clone)]
pub struct Probe {
    pub facts: db::SourceFacts,
    pub note: Option<String>,
    /// the row's size changed because the file on disk did
    pub changed: bool,
    /// why a refusal happened, for the report's tally (`"ignored Range"`)
    pub refusal: Option<String>,
    /// The name of a file this probe **checked exists** — the disk pass sets it, the
    /// link pass does not. `ext:` is a fact about a file, and this is the one place a
    /// local source's folder-or-file question gets settled by `stat` rather than by
    /// reading a url and hoping ([`db::backfill_extension_tags`] deliberately refuses
    /// to guess from a `local` url for exactly that reason).
    pub tag: Option<String>,
}

impl Probe {
    fn refused(reason: &str, note: String) -> Self {
        Self {
            note: Some(note),
            refusal: Some(reason.to_string()),
            ..Default::default()
        }
    }
}

/// One run of the facts job: stored originals, files on disk, links, and the
/// extension backfill — each in bounded passes, each checked for Stop.
pub async fn measure(state: &Core, job: &JobHandle) -> FactsReport {
    let started = Instant::now();
    let mut rep = FactsReport::default();
    let mut refusals: BTreeMap<String, usize> = Default::default();

    // ---- 1a. rows an older build stamped and left mute, read once --------
    // A `full` row with `probed_at` set and `animated` NULL is a row somebody opened,
    // read and left unable to answer: the shape every jpeg had under the old
    // [`crate::media::is_animated`]. The stored pass cannot help such a row, because it
    // only ever looks at rows nobody has stamped — the stamp is what says "already read".
    // So the vault gets one more read, in the stored pass's own shape: bytes come out of
    // SQLCipher row by row, no path, no network, no decode, and no decrypted copy written
    // anywhere. Bounded by the same `BATCH`, Stop between batches, and **one-time per
    // vault per reader version**: the marker in `meta` is what makes the next job pay one
    // `meta` read instead of walking the library again. It writes one column and never
    // `probed_at`, so a row it touches cannot lose the stamp that keeps pass 1 honest.
    //
    // It runs **before** pass 1, and the order is not decoration. Pass 1 stamps every row
    // it reads, including the rows whose container cannot answer, so running the sweep
    // afterwards would make those rows its candidates in the same run: a second read of a
    // file this job had just finished reading, to ask a question it had just been told the
    // answer to. Running first, its candidate set is exactly the rows stamped **before this
    // job started** — the legacy class, which is the only class that needs re-reading.
    // (A row pass 1 reads and cannot answer stays mute behind the finished marker; that is
    // correct, because a container cannot be argued into speaking, and it becomes
    // reachable again the one time it could matter: when the reader learns a format and
    // `MOTION_READER_VERSION` goes up.)
    let at_motion = Instant::now();
    loop {
        if job.cancelled() {
            rep.stopped = true;
            break;
        }
        let pass = {
            let inner = state.inner.lock().unwrap();
            match inner.opened.as_ref() {
                Some(o) => db::backfill_motion_facts(&o.conn, BATCH),
                None => break, // locked or nuked underneath us
            }
        };
        let pass = match pass {
            Ok(p) => p,
            Err(e) => {
                // Same discipline as every other pass: a batch the vault refused is not a
                // batch that finished, and the sweep's marker is not written on an error,
                // so the next run starts that batch again rather than calling the library
                // measured.
                let why = format!("the motion re-derive stopped: {e}");
                job.set_note(&why);
                rep.errors.push(why);
                rep.stopped = true;
                break;
            }
        };
        rep.motion_rows += pass.scanned;
        rep.motion_derived += pass.derived;
        rep.motion_mute += pass.mute;
        if pass.already_ran {
            // Only the sweep itself can say this: a run that never reached the pass
            // (vault locked, or Stop pressed before it started) has zero rows too, and
            // reporting that as "already swept" would tell the operator their vault was
            // measured when nobody measured it.
            rep.motion_already_ran = true;
        }
        if pass.already_ran || pass.finished {
            break;
        }
        job.set_progress(rep.motion_rows, 0, "motion facts");
    }
    rep.motion_ms = at_motion.elapsed().as_millis() as u64;

    // ---- 1. the bytes the vault holds ------------------------------------
    // No path and no network here: the slices are taken by `substr` inside the
    // encrypted engine, so a vaulted video's index is read without ever writing a
    // decrypted byte somewhere a lock or a nuke would not reach.
    let at_stored = Instant::now();
    loop {
        if job.cancelled() {
            rep.stopped = true;
            break;
        }
        let pass = {
            let inner = state.inner.lock().unwrap();
            match inner.opened.as_ref() {
                Some(o) => db::refine_stored_facts(&o.conn, BATCH),
                None => break, // locked or nuked underneath us
            }
        };
        let scan = match pass {
            Ok(s) => s,
            Err(e) => {
                // A batch that failed is not a batch that finished. The reason goes in
                // the report and the job's note, and this pass stops — rather than the
                // run reporting a library as measured when the vault refused the read.
                let why = format!("the stored pass stopped: {e}");
                job.set_note(&why);
                rep.errors.push(why);
                rep.stopped = true;
                break;
            }
        };
        if scan.scanned == 0 {
            break;
        }
        rep.media_rows += scan.scanned;
        rep.media_pixels += scan.dims;
        rep.media_motion += scan.animated;
        rep.media_videos += scan.video;
        rep.media_durations += scan.durations;
        rep.media_silent += scan.unknown_animation + scan.unknown_duration;
        // A pass's total is unknown until its last batch comes back empty, and
        // `400/400` on every batch would read as "finished". The strip is given the
        // rows done and where the job is, which is what the user can act on.
        job.set_progress(rep.media_rows, 0, "stored originals");
    }
    rep.stored_ms = at_stored.elapsed().as_millis() as u64;

    // ---- 2. the files the vault points at --------------------------------
    // This pass walks **every** local source, including rows measured before: a file
    // that moved, was replaced or was resized has to update its fact, and looking
    // again is the only way to notice. `stat` is cheap; this is the pass that keeps
    // the numbers from quietly going stale. Stamping `probed_at` here is also what
    // keeps pass 3 from treating a local row as a link.
    let at_disk = Instant::now();
    let mut after = 0i64;
    loop {
        if job.cancelled() {
            rep.stopped = true;
            break;
        }
        let rows = {
            let inner = state.inner.lock().unwrap();
            match inner.opened.as_ref() {
                Some(o) => db::disk_sources(&o.conn, BATCH, after),
                None => break,
            }
        };
        let rows = match rows {
            Ok(r) => r,
            Err(e) => {
                let why = format!("the disk pass stopped: {e}");
                job.set_note(&why);
                rep.errors.push(why);
                rep.stopped = true;
                break;
            }
        };
        if rows.is_empty() {
            break;
        }
        after = rows[rows.len() - 1].id;
        for row in &rows {
            rep.disk_rows += 1;
            let known = known_facts(state, row.id);
            let probe = probe_disk(&row.url, known.bytes);
            if let Some(why) = &probe.refusal {
                *refusals.entry(why.clone()).or_insert(0) += 1;
            }
            if probe.changed {
                rep.disk_changed += 1;
            }
            match probe.refusal.as_deref() {
                Some("gone") => rep.disk_gone += 1,
                _ if probe.facts.answered_any() => rep.disk_measured += 1,
                _ => {}
            }
            if write_probe(state, row.id, &row.item_id, &probe) {
                rep.ext_from_path += 1;
            }
        }
        job.set_progress(rep.disk_rows, 0, "files on disk");
    }
    rep.disk_ms = at_disk.elapsed().as_millis() as u64;

    // ---- 3. the links the vault only remembers ---------------------------
    let at_link = Instant::now();
    let mut after = 0i64;
    let client = crate::http::file_client_for(state, 20);
    loop {
        if job.cancelled() {
            rep.stopped = true;
            break;
        }
        let rows = {
            let inner = state.inner.lock().unwrap();
            match inner.opened.as_ref() {
                Some(o) => db::pending_sources(&o.conn, BATCH, after),
                None => break,
            }
        };
        let rows = match rows {
            Ok(r) => r,
            Err(e) => {
                let why = format!("the link pass stopped: {e}");
                job.set_note(&why);
                rep.errors.push(why);
                rep.stopped = true;
                break;
            }
        };
        if rows.is_empty() {
            break;
        }
        // The client is built once per job and its failure kept, so a vault whose
        // proxy setting cannot produce a client says which part was wrong instead of
        // quietly finishing with "0 links measured".
        let client = match client.as_ref() {
            Ok(c) => c,
            Err(e) => {
                let why = format!("no http client for the links: {e}");
                job.set_note(&why);
                rep.errors.push(why);
                rep.stopped = true;
                break;
            }
        };
        after = rows[rows.len() - 1].id;
        for row in rows.iter().filter(|r| !r.url.starts_with("file:")) {
            rep.link_rows += 1;
            let lane = lane_for(&row.site, &row.url);
            let rate = {
                let inner = state.inner.lock().unwrap();
                match inner.opened.as_ref() {
                    Some(o) => {
                        db::site_rate_ms(&o.conn, &lane, crate::ingest::default_rate_ms(&lane))
                    }
                    None => crate::ingest::default_rate_ms(&lane),
                }
            };
            // Politeness is not optional in a job that can walk ten thousand links:
            // the same per-site lane every other networked path uses (#15).
            if !state.queue.reserve(&lane, rate, || job.cancelled()).await {
                rep.stopped = true;
                break;
            }
            job.set_progress(rep.link_rows, 0, &row.url);
            let probe = probe_link(client, &row.url).await;
            if let Some(why) = &probe.refusal {
                *refusals.entry(why.clone()).or_insert(0) += 1;
            }
            if probe.facts.answered_any() {
                rep.link_measured += 1;
            } else {
                rep.link_refused += 1;
            }
            write_probe(state, row.id, &row.item_id, &probe);
        }
    }
    rep.link_ms = at_link.elapsed().as_millis() as u64;

    // ---- 4. the extension tag for vaults written without it --------------
    let at_tags = Instant::now();
    loop {
        if job.cancelled() {
            rep.stopped = true;
            break;
        }
        let pass = {
            let inner = state.inner.lock().unwrap();
            match inner.opened.as_ref() {
                Some(o) => db::backfill_extension_tags(&o.conn, BATCH),
                None => break,
            }
        };
        let back = match pass {
            Ok(b) => b,
            Err(e) => {
                let why = format!("the extension backfill stopped: {e}");
                job.set_note(&why);
                rep.errors.push(why);
                rep.stopped = true;
                break;
            }
        };
        if back.scanned == 0 {
            break; // the candidate set is empty: nothing in this vault lacks the tag
        }
        // Each item is visited once per sweep — the cursor only resets when the
        // candidate set runs out, which is also when this loop breaks — so the
        // ignorant items of a big library add up instead of overwriting each other.
        rep.ext_from_url += back.from_url;
        rep.ext_from_mime += back.from_mime;
        rep.ext_ignorant += back.ignorant;
        job.set_progress(
            rep.ext_from_url + rep.ext_from_mime + rep.ext_from_path,
            0,
            "extension tags",
        );
        if back.finished {
            break;
        }
    }

    rep.refusals = refusals
        .into_iter()
        .map(|(why, n)| format!("{n} {why}"))
        .collect();
    rep.tags_ms = at_tags.elapsed().as_millis() as u64;
    rep.elapsed_ms = started.elapsed().as_millis();
    rep.summary_text = rep.summary();
    rep
}

/// The facts a source row already carries, so a re-stat can tell "the same file"
/// from "the file moved and so did the number".
fn known_facts(state: &Core, source_id: i64) -> db::SourceFacts {
    let inner = state.inner.lock().unwrap();
    let Some(o) = inner.opened.as_ref() else {
        return db::SourceFacts::default();
    };
    o.conn
        .query_row(
            "SELECT bytes, duration_ms, width, height FROM sources WHERE id = ?1",
            rusqlite::params![source_id],
            |r| {
                Ok(db::SourceFacts {
                    bytes: r.get(0)?,
                    duration_ms: r.get(1)?,
                    width: r.get(2)?,
                    height: r.get(3)?,
                })
            },
        )
        .unwrap_or_default()
}

/// Writes one probe's answer, and the extension tag when the probe verified a file.
/// Never while the vault guard is held across an await: every network or disk read
/// happens before this is called. Returns true when this probe is what gave the item
/// its `extension` tag, which is a number the stage report counts.
fn write_probe(state: &Core, source_id: i64, item_id: &str, probe: &Probe) -> bool {
    let inner = state.inner.lock().unwrap();
    let Some(o) = inner.opened.as_ref() else {
        return false;
    };
    let _ = db::record_source_facts(&o.conn, source_id, &probe.facts, probe.note.as_deref());
    let Some(name) = &probe.tag else {
        return false;
    };
    // Only an item that has no extension tag yet gets one here: a re-run of the job
    // re-stats every local file, and counting an item it already tagged as a fresh
    // answer would make the report's numbers mean nothing.
    if db::has_extension_tag(&o.conn, item_id).unwrap_or(true) {
        return false;
    }
    db::set_item_extension_tag(&o.conn, item_id, name)
        .map(|t| t.is_some())
        .unwrap_or(false)
}

/// Which rate lane a source belongs to. A site the app knows keeps its lane and its
/// delay; a bare host gets its own name as the lane, so a job walking a thousand
/// links on one CDN waits that CDN's spacing instead of hammering it.
fn lane_for(site: &str, url: &str) -> String {
    if !site.is_empty() && site != "local" {
        return site.to_string();
    }
    url.split_once("://")
        .map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or("").to_string())
        .filter(|h| !h.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

/// A file this machine has. `stat` answers size; the container answers length and
/// pixels, read in two bounded slices — head, then the index slice if the atoms say
/// that is where the index sits. Nothing here decodes a frame.
pub fn probe_disk(url: &str, known_bytes: Option<i64>) -> Probe {
    let Some(path) = crate::ingest::file_url_path(url) else {
        return Probe::refused(
            "not a path",
            "the local source is not a file path this app can read".into(),
        );
    };
    let mut probe = probe_at(&path, known_bytes);
    // `bytes` is only set when the `stat` found a **file**, so this is the one place
    // the app can say "this name belongs to a file that exists" rather than guessing
    // from a folder's path.
    if probe.facts.bytes.is_some() {
        probe.tag = Some(path.to_string_lossy().into_owned());
    }
    probe
}

fn probe_at(path: &std::path::Path, known_bytes: Option<i64>) -> Probe {
    let meta = match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => {
            return Probe::refused(
                "folder",
                "the local source is a folder, and a folder has no file size".into(),
            );
        }
        Err(_) => {
            return Probe::refused(
                "gone",
                "the file is not on disk where the source says it is".into(),
            );
        }
    };
    let bytes = meta.len() as i64;
    let changed = known_bytes.is_some_and(|was| was != bytes);
    let slices = match read_slices(path, meta.len()) {
        Ok(s) => s,
        Err(e) => {
            return Probe {
                facts: db::SourceFacts {
                    bytes: Some(bytes),
                    ..Default::default()
                },
                note: Some(format!("the file is there but could not be read: {e}")),
                changed,
                refusal: Some("unreadable".into()),
                tag: None,
            };
        }
    };
    let mut facts = db::SourceFacts {
        bytes: Some(bytes),
        ..Default::default()
    };
    let second = slices.second.as_ref().map(|(at, buf)| (*at, &buf[..]));
    // Only the "no container at all" case needs special treatment here; a recognised
    // container falls through to the atoms below.
    if let facts::Container::NotRecognised = facts::container_of(&slices.head) {
        if let Some((w, h)) = goon_core::media::image_dimensions(&slices.head) {
            facts.width = Some(w as i64);
            facts.height = Some(h as i64);
            return Probe {
                facts,
                changed,
                ..Default::default()
            };
        }
        return Probe {
            facts,
            note: Some(
                "the file is there; its first bytes name no container this app can read".into(),
            ),
            changed,
            refusal: Some("no container".into()),
            tag: None,
        };
    }
    let v = facts::video_facts(&slices.head, second);
    facts.duration_ms = v.duration_ms;
    facts.width = v.width.map(|w| w as i64);
    facts.height = v.height.map(|h| h as i64);
    if !v.answered_any() {
        return Probe {
            facts,
            note: Some(facts::NOTES_NO_ATOMS.to_string()),
            changed,
            refusal: Some("no atoms".into()),
            tag: None,
        };
    }
    Probe {
        facts,
        changed,
        note: changed.then(|| {
            format!("the file on disk is now {bytes} bytes, not what this row remembered")
        }),
        ..Default::default()
    }
}

/// The two reads a container needs from a file: the head, and the index slice when
/// the container's own atoms say where the rest of it is. A file shorter than the
/// head cap is read whole, which is the same bytes either way.
struct Slices {
    head: Vec<u8>,
    /// `(where it starts, the bytes)` — [`facts::END_OF_FILE`] for the file's tail
    second: Option<(u64, Vec<u8>)>,
}

fn read_slices(path: &std::path::Path, file_len: u64) -> std::io::Result<Slices> {
    let mut file = std::fs::File::open(path)?;
    let mut head = vec![0u8; file_len.min(facts::HEAD_CAP) as usize];
    let got = read_up_to(&mut file, &mut head)?;
    head.truncate(got);
    let mut second = None;
    if let Some(what) = facts::plan_second(&head, Some(file_len)) {
        // Where to seek, and which marker the reader wants back: an atom read at its
        // own offset is walkable from its header, a tail read is not, and that
        // difference is why the marker travels with the bytes.
        let (seek_to, want, marker) = match what {
            facts::Second::At { offset, len } => (offset, len, offset),
            // The tail read starts where the last `want` bytes begin. The length the
            // `stat` already gave us is what makes that one seek instead of a scan.
            facts::Second::Tail { len } => (file_len.saturating_sub(len), len, facts::END_OF_FILE),
        };
        if seek_to > 0 && seek_to < file_len {
            let take = want.min(file_len - seek_to) as usize;
            let mut buf = vec![0u8; take];
            file.seek(SeekFrom::Start(seek_to))?;
            let n = read_up_to(&mut file, &mut buf)?;
            buf.truncate(n);
            if !buf.is_empty() {
                second = Some((marker, buf));
            }
        }
    }
    Ok(Slices { head, second })
}

/// Reads until `buf` is full or the file ends, and says how many bytes came.
/// `read_exact` would call a short file an error; a short file is a fact instead.
fn read_up_to(file: &mut std::fs::File, buf: &mut [u8]) -> std::io::Result<usize> {
    let mut got = 0usize;
    while got < buf.len() {
        match file.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

/// One link, in at most two ranged reads. The two-cap shape exists so the answer
/// never costs a download: a host that will not serve a slice of itself gets its
/// fact left NULL and a note naming what it did.
pub async fn probe_link(client: &reqwest::Client, url: &str) -> Probe {
    let head = match ranged(client, url, 0, facts::HEAD_CAP).await {
        Ok(Ranged::Partial { body, total }) => (body, total, false),
        Ok(Ranged::Whole { body, declared }) => {
            // The host answered a range request with a whole file — but a file that
            // fits the head budget, so nothing extra was downloaded and these bytes
            // really are the file. The note says Range was ignored; the facts are
            // honest because they came from bytes this request was already allowed
            // to read.
            let total = declared.or(Some(body.len() as u64));
            (body, total, true)
        }
        Ok(Ranged::TooBig { declared, cap }) => {
            // Size is still answerable from the header the host volunteered; the
            // body stays on the wire.
            return Probe {
                facts: db::SourceFacts {
                    bytes: Some(declared as i64),
                    ..Default::default()
                },
                note: Some(format!(
                    "the host offers {declared} bytes where this job asks for {cap}, so the \
                     file was not read and only its size was taken"
                )),
                refusal: Some("ignored Range".into()),
                ..Default::default()
            };
        }
        Ok(Ranged::Status(code)) => {
            return Probe {
                note: Some(format!("the host answered {code} for the file itself")),
                refusal: Some(if code == 404 || code == 410 {
                    "answered 404".into()
                } else {
                    format!("answered {code}")
                }),
                // A link row has no file on this machine, so nothing here "changed":
                // the field belongs to the disk probe, and saying so is clearer than
                // leaving a reader to wonder whether a NULL fact means a lost number.
                ..Default::default()
            };
        }
        Err(e) => {
            return Probe {
                note: Some(format!("the link could not be reached: {e}")),
                refusal: Some("unreachable".into()),
                ..Default::default()
            };
        }
    };
    let (head_bytes, total, mut range_ignored) = head;
    let mut facts = db::SourceFacts {
        bytes: total.map(|t| t as i64),
        ..Default::default()
    };
    let mut second: Option<(u64, Vec<u8>)> = None;
    if let Some(what) = facts::plan_second(&head_bytes, total) {
        let (off, want, marker) = match what {
            facts::Second::At { offset, len } => (offset, len, offset),
            facts::Second::Tail { len } => (
                total.map(|t| t.saturating_sub(len)).unwrap_or(0),
                len,
                facts::END_OF_FILE,
            ),
        };
        match ranged(client, url, off, want).await {
            Ok(Ranged::Partial { body, total: t2 }) => {
                if facts.bytes.is_none() {
                    facts.bytes = t2.map(|t| t as i64);
                }
                second = Some((marker, body));
            }
            Ok(Ranged::Whole { body, .. }) => {
                // It ignored the second range too, but what it sent was inside the
                // budget this ask set, so the bytes are usable and the note says
                // which host behaviour this answer came from.
                range_ignored = true;
                second = Some((marker, body));
            }
            Ok(Ranged::TooBig { declared, cap }) => {
                return Probe {
                    facts,
                    note: Some(format!(
                        "the second range came back as {declared} bytes over a {cap} byte budget, \
                         so it was thrown away"
                    )),
                    refusal: Some("ignored Range".into()),
                    ..Default::default()
                };
            }
            Ok(Ranged::Status(code)) => {
                return Probe {
                    facts,
                    note: Some(format!("the host answered {code} for the index range")),
                    refusal: Some(format!("answered {code}")),
                    ..Default::default()
                };
            }
            Err(e) => {
                return Probe {
                    facts,
                    note: Some(format!("the index range could not be read: {e}")),
                    refusal: Some("unreachable".into()),
                    ..Default::default()
                };
            }
        }
    }
    // What the bytes answered, in the order the container gets asked. Something
    // answered is something recorded; nothing answered leaves every fact NULL and
    // the note says the atoms were silent, which is the difference between "no" and
    // "nobody knows" (invariant 27).
    let video = facts::video_facts(
        &head_bytes,
        second.as_ref().map(|(at, buf)| (*at, &buf[..])),
    );
    let mut answered = false;
    if video.answered_any() {
        facts.duration_ms = video.duration_ms;
        facts.width = video.width.map(|w| w as i64);
        facts.height = video.height.map(|h| h as i64);
        answered = true;
    } else if let Some((w, h)) = goon_core::media::image_dimensions(&head_bytes) {
        facts.width = Some(w as i64);
        facts.height = Some(h as i64);
        answered = true;
    }
    let note = if range_ignored {
        Some(
            "this host ignores Range, so the answer came from whole-file reads inside the cap: \
             size is from its own header, length and pixels from those bytes"
                .to_string(),
        )
    } else if answered {
        None
    } else {
        Some(facts::NOTES_NO_ATOMS.to_string())
    };
    Probe {
        facts,
        note,
        // A host that will not slice itself is named even when the answer happened
        // to be cheap, because the next reader of this row has to know the number
        // came from a whole-file read and not from an index slice.
        refusal: if range_ignored {
            Some("ignored Range".into())
        } else if answered {
            None
        } else {
            Some("no atoms".into())
        },
        ..Default::default()
    }
}

/// What one ranged request came back as, before anything is parsed. Three of these
/// four are refusals by the **host**, and the note the user reads has to say which
/// one happened.
enum Ranged {
    /// 206 with `Content-Range`: the host honours `Range`
    Partial { body: Vec<u8>, total: Option<u64> },
    /// 200, and the whole body is no bigger than what was asked for
    Whole {
        body: Vec<u8>,
        declared: Option<u64>,
    },
    /// the host insists on sending more than this job may read
    TooBig { declared: u64, cap: u64 },
    /// 404, 403, 416… — the file, or the range, is not there
    Status(u16),
}

/// One GET with a `Range:` header. `offset` says where to start, `cap` bounds how
/// many bytes this function is willing to take, and a host that offers more without
/// honouring the range is refused **before** its body is read.
async fn ranged(
    client: &reqwest::Client,
    url: &str,
    offset: u64,
    cap: u64,
) -> Result<Ranged, String> {
    let cap = cap.min(facts::SECOND_CAP.max(facts::HEAD_CAP));
    let header = format!("bytes={offset}-{}", offset + cap - 1);
    let resp = client
        .get(url)
        .header(reqwest::header::RANGE, &header)
        .header(reqwest::header::USER_AGENT, crate::http::FILE_UA)
        .send()
        .await
        .map_err(|e| format!("{e}"))?;
    let status = resp.status().as_u16();
    if status >= 400 {
        return Ok(Ranged::Status(status));
    }
    let total = content_range_total(resp.headers());
    if status == 206 && total.is_some() {
        let body = resp.bytes().await.map_err(|e| format!("{e}"))?;
        return Ok(Ranged::Partial {
            body: body.to_vec(),
            total,
        });
    }
    // Not a partial answer: the host ignored the range. Take it only if it fits the
    // budget; a 900 MB body that arrived because `Range` means nothing here is
    // refused by length before a byte of it is read.
    if let Some(n) = resp.content_length() {
        if n > cap {
            return Ok(Ranged::TooBig { declared: n, cap });
        }
    }
    let body = resp.bytes().await.map_err(|e| format!("{e}"))?;
    if body.len() as u64 > cap {
        return Ok(Ranged::TooBig {
            declared: body.len() as u64,
            cap,
        });
    }
    Ok(Ranged::Whole {
        body: body.to_vec(),
        declared: Some(body.len() as u64),
    })
}

/// `Content-Range: bytes 0-262143/9000016` → the total. A host that answers 206
/// without it said it sliced the file but not how big the file is, which is a
/// different answer from a size of zero.
fn content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    let raw = headers.get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
    raw.rsplit('/').next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::jobs::Jobs;
    use crate::queue::SiteQueue;
    use crate::{Core, Inner, OpenedVault};
    use goon_core::facts::fixtures;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    // ---------- the loopback host ----------

    /// What the server does when it is handed a `Range:` header. Three shapes,
    /// because the three refusals this job has to tell apart are three different
    /// host behaviours, and a mock that agrees with the caller in advance is the
    /// one test that would never notice a broken `Range` header.
    #[derive(Clone, Copy)]
    enum Host {
        HonoursRange,
        IgnoresRange,
        NotFound,
    }

    struct Loopback {
        url: String,
        /// every `Range:` header the server saw, in order
        ranges: Arc<Mutex<Vec<String>>>,
        requests: Arc<AtomicUsize>,
        _server: std::thread::JoinHandle<()>,
    }

    /// A real HTTP/1.1 server on 127.0.0.1, serving `body` over a socket. The probe
    /// talks to it with the same reqwest client and the same headers it uses against
    /// a booru, so what is being tested is the request bytes and the response
    /// handling together, not a stub's idea of what a range response looks like.
    fn serve(host: Host, body: Vec<u8>) -> Loopback {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback port");
        let port = listener.local_addr().unwrap().port();
        let ranges: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let requests = Arc::new(AtomicUsize::new(0));
        let (ranges2, requests2) = (ranges.clone(), requests.clone());
        let server = std::thread::spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else { break };
                let mut buf = [0u8; 2048];
                let n = match stream.read(&mut buf) {
                    Ok(n) if n > 0 => n,
                    _ => continue,
                };
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("/").to_string();
                let range = head
                    .lines()
                    .find(|l| l.trim_start().to_ascii_lowercase().starts_with("range:"))
                    .map(|l| {
                        l.split_once(':')
                            .map(|(_, v)| v.trim().to_string())
                            .unwrap_or_default()
                    });
                requests2.fetch_add(1, Ordering::SeqCst);
                if let Some(r) = &range {
                    ranges2.lock().unwrap().push(r.clone());
                }
                let total = body.len();
                // One path per behaviour, so a test that wants a refusal asks for it
                // by url rather than by configuring the client differently.
                let reply = match (&path[..], host) {
                    ("/missing", _) => {
                        response("404 Not Found", "text/plain", b"no such file", None)
                    }
                    (_, Host::IgnoresRange) => {
                        let _ = range; // the whole point: this host drops the header
                        response("200 OK", "video/mp4", &body, None)
                    }
                    (_, Host::HonoursRange) => {
                        match parse_range(range.as_deref().unwrap_or(""), total) {
                            Some((from, to)) => {
                                let slice = &body[from..=to];
                                let mut out = response_head(
                                    "206 Partial Content",
                                    "video/mp4",
                                    slice.len(),
                                    Some(&format!("bytes {from}-{to}/{total}")),
                                );
                                out.extend_from_slice(slice);
                                out
                            }
                            None => response(
                                "416 Requested Range Not Satisfiable",
                                "text/plain",
                                b"bad range",
                                None,
                            ),
                        }
                    }
                    (_, Host::NotFound) => {
                        response("404 Not Found", "text/plain", b"no such file", None)
                    }
                };
                let _ = stream.write_all(&reply);
                let _ = stream.flush();
            }
        });
        Loopback {
            url: format!("http://127.0.0.1:{port}/clip.mp4"),
            ranges,
            requests,
            _server: server,
        }
    }

    fn response_head(
        status: &str,
        ctype: &str,
        len: usize,
        content_range: Option<&str>,
    ) -> Vec<u8> {
        let mut text = format!(
            "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {len}\r\n\
             Accept-Ranges: bytes\r\nConnection: close\r\n"
        );
        if let Some(cr) = content_range {
            text.push_str(&format!("Content-Range: {cr}\r\n"));
        }
        text.push_str("\r\n");
        text.into_bytes()
    }

    fn response(status: &str, ctype: &str, body: &[u8], content_range: Option<&str>) -> Vec<u8> {
        let mut out = response_head(status, ctype, body.len(), content_range);
        out.extend_from_slice(body);
        out
    }

    /// `bytes=0-262143` within a `total`-byte file. Suffix ranges (`bytes=-N`) are
    /// answered too, because that is the form that asks for a tail without the
    /// caller knowing the length — and a server that gets this wrong would hide a
    /// bug in the probe's tail read.
    fn parse_range(header: &str, total: usize) -> Option<(usize, usize)> {
        let spec = header.strip_prefix("bytes=")?;
        let (from, to) = spec.split_once('-')?;
        if from.is_empty() {
            let want: usize = to.parse().ok()?;
            if want == 0 || want > total {
                return None;
            }
            return Some((total - want, total - 1));
        }
        let from: usize = from.parse().ok()?;
        let to: usize = to.parse().ok()?;
        if from >= total || to < from {
            return None;
        }
        Some((from, to.min(total - 1)))
    }

    fn client() -> reqwest::Client {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap()
    }

    /// The layout a host serves when the file was written progressively: the media
    /// body first, the index at the end. It is bigger than the head cap on purpose,
    /// so answering *anything* requires the second, ranged read.
    fn big_index_last() -> Vec<u8> {
        fixtures::mp4_index_last().0
    }

    // ---------- the two-range path, against a socket ----------

    #[tokio::test]
    async fn a_host_that_slices_itself_is_asked_twice_and_answers() {
        let body = big_index_last();
        let host = serve(Host::HonoursRange, body.clone());
        let probe = probe_link(&client(), &host.url).await;
        assert_eq!(
            probe.facts.duration_ms,
            Some(45_000),
            "the duration came out of the index at the end of the file"
        );
        assert_eq!(
            (probe.facts.width, probe.facts.height),
            (Some(1280), Some(720))
        );
        assert_eq!(probe.facts.bytes, Some(body.len() as i64));
        assert!(probe.refusal.is_none(), "{:?}", probe.note);
        let ranges = host.ranges.lock().unwrap().clone();
        assert_eq!(ranges.len(), 2, "head, then the tail: {ranges:?}");
        let first = &ranges[0];
        assert!(first.starts_with("bytes=0-"), "{first}");
        let second = &ranges[1];
        assert!(
            second.starts_with("bytes=") && !second.starts_with("bytes=0-"),
            "the second read must be the tail, not the file again: {second}"
        );
        // and neither read asked for more than the job is allowed to read
        for r in &ranges {
            let (a, b) = r.trim_start_matches("bytes=").split_once('-').unwrap();
            let span: u64 = b.parse::<u64>().unwrap() - a.parse::<u64>().unwrap() + 1;
            assert!(
                span <= facts::HEAD_CAP.max(facts::SECOND_CAP),
                "a {span} byte read is over the cap: {r}"
            );
        }
    }

    #[tokio::test]
    async fn a_host_that_ignores_range_is_refused_before_its_body_is_read() {
        let body = big_index_last();
        let host = serve(Host::IgnoresRange, body.clone());
        let probe = probe_link(&client(), &host.url).await;
        assert_eq!(probe.refusal.as_deref(), Some("ignored Range"));
        assert_eq!(
            probe.facts.bytes,
            Some(body.len() as i64),
            "Content-Length still answers size, and that is the only fact taken"
        );
        assert_eq!(
            probe.facts.duration_ms, None,
            "no duration, because no body was read: refusing is the point"
        );
        assert_eq!(probe.facts.width, None);
        let note = probe.note.clone().unwrap_or_default();
        assert!(
            note.contains("bytes") && note.contains("not read"),
            "{note}"
        );
        let ranges = host.ranges.lock().unwrap().clone();
        assert_eq!(ranges.len(), 1, "one ask, then give up: {ranges:?}");
    }

    #[tokio::test]
    async fn a_host_that_says_404_names_itself_and_leaves_the_fact_null() {
        let host = serve(Host::NotFound, big_index_last());
        let probe = probe_link(&client(), &host.url).await;
        assert_eq!(probe.refusal.as_deref(), Some("answered 404"));
        assert!(!probe.facts.answered_any(), "{:?}", probe.facts);
        assert!(
            probe.note.clone().unwrap_or_default().contains("404"),
            "the note has to name which refusal: {:?}",
            probe.note
        );
        assert_eq!(host.requests.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_slice_that_arrives_as_a_whole_file_is_taken_only_inside_the_cap() {
        // A small file, answered as 200 with the body: the bytes were allowed anyway,
        // so the facts are honest and only the note says the host ignores `Range`.
        let body = fixtures::mp4_index_first();
        let host = serve(Host::IgnoresRange, body.clone());
        let probe = probe_link(&client(), &host.url).await;
        assert_eq!(probe.facts.duration_ms, Some(12_345));
        assert_eq!(probe.facts.bytes, Some(body.len() as i64));
        assert_eq!(
            probe.refusal.as_deref(),
            Some("ignored Range"),
            "a host that will not slice itself is named even when the answer was cheap"
        );
        assert!(
            probe
                .note
                .clone()
                .unwrap_or_default()
                .contains("ignores Range"),
            "{:?}",
            probe.note
        );
    }

    // ---------- the disk path ----------

    fn temp_vault_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "goonflow-facts-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn file_url(path: &std::path::Path) -> String {
        format!("file:///{}", path.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn a_file_on_disk_answers_and_a_changed_file_updates_the_fact() {
        let dir = temp_vault_dir("disk");
        let path = dir.join("clip.mp4");
        let body = big_index_last();
        std::fs::write(&path, &body).unwrap();

        let first = probe_disk(&file_url(&path), None);
        assert_eq!(first.facts.bytes, Some(body.len() as i64));
        assert_eq!(first.facts.duration_ms, Some(45_000));
        assert_eq!(
            (first.facts.width, first.facts.height),
            (Some(1280), Some(720))
        );
        assert!(first.refusal.is_none(), "{:?}", first.note);
        assert!(!first.changed, "nothing was remembered, so nothing moved");

        // The file is replaced with a longer one. The remembered size is the only
        // way to notice, and the row has to say so rather than keep the old number.
        let mut longer = body.clone();
        longer.extend_from_slice(&[0u8; 4096]);
        std::fs::write(&path, &longer).unwrap();
        let second = probe_disk(&file_url(&path), Some(body.len() as i64));
        assert!(second.changed, "the file is a different size now");
        assert_eq!(second.facts.bytes, Some(longer.len() as i64));
        assert!(
            second
                .note
                .clone()
                .unwrap_or_default()
                .contains(&longer.len().to_string()),
            "the note has to say the file moved: {:?}",
            second.note
        );

        // A folder is not a file, and an image whose magic is unknown says so too.
        let folder = probe_disk(&file_url(&dir), Some(0));
        assert_eq!(folder.refusal.as_deref(), Some("folder"));
        assert!(!folder.facts.answered_any());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_local_source_pointing_at_nothing_says_the_file_is_gone() {
        let dir = temp_vault_dir("gone");
        let missing = dir.join("nothing.mp4");
        let probe = probe_disk(&file_url(&missing), Some(12_345));
        assert_eq!(probe.refusal.as_deref(), Some("gone"));
        assert!(
            !probe.facts.answered_any(),
            "a missing file is not a zero-byte file"
        );
        assert_eq!(
            probe.note.clone().unwrap_or_default(),
            "the file is not on disk where the source says it is"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_the_container_does_not_understand_is_reported_not_guessed() {
        let dir = temp_vault_dir("junk");
        let path = dir.join("clip.mp4");
        // 400 KB of nothing: long enough to be a real file, naming no container.
        std::fs::write(&path, vec![0x5au8; 400 * 1024]).unwrap();
        let probe = probe_disk(&file_url(&path), None);
        assert_eq!(probe.facts.bytes, Some(400 * 1024));
        assert_eq!(probe.facts.duration_ms, None, "a guess is not a duration");
        assert_eq!(probe.refusal.as_deref(), Some("no container"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------- the job: counters, and resume without double work ----------

    /// A temp folder a test owns, deleted when the test ends — **after** the vault in it
    /// is closed. On Windows a directory still holding an open file cannot be deleted:
    /// `remove_dir_all` returns "the process cannot access the file because it is being
    /// used by another process", which is exactly the error this suite used to throw away
    /// with `let _ =`, and exactly why eight ~24 MB folders were sitting in `%TEMP%`
    /// weeks after the runs that made them (#76 S7 review). Closing the SQLCipher
    /// connection is the part that was missing; deleting the folder was always there.
    struct VaultDir {
        inner: Arc<Mutex<Inner>>,
        path: std::path::PathBuf,
    }

    impl VaultDir {
        /// Close the vault, then delete the folder. Idempotent, and callable: the scale
        /// test calls it in its own body so it can *assert* the folder is gone, and every
        /// other test gets it from `Drop`.
        fn cleanup(&mut self) -> Result<(), String> {
            // Assignment drops `OpenedVault`, which drops the connection, which releases
            // the file handle. Locked and released here so the delete below does not
            // happen while the mutex is held.
            let opened = {
                let mut inner = self.inner.lock().unwrap();
                inner.opened.take()
            };
            drop(opened);
            if !self.path.exists() {
                return Ok(());
            }
            match std::fs::remove_dir_all(&self.path) {
                Ok(()) => Ok(()),
                Err(e) => Err(format!("{}: {e}", self.path.display())),
            }
        }
    }

    impl Drop for VaultDir {
        fn drop(&mut self) {
            if let Err(why) = self.cleanup() {
                // Printed rather than returned: a Drop cannot propagate, and a silent
                // failure here is the bug being fixed. A test that cares asserts in its
                // own body, through [`VaultDir::cleanup`].
                eprintln!("left a test folder behind in %TEMP% — {why}");
            }
        }
    }

    /// Every stale test folder matching `goonflow-facts-{tag}-*` still in `%TEMP%`:
    /// left by an earlier run of this suite whose delete failed, or by a run that was
    /// killed part-way. Named by tag, so a sweep only ever touches the folders of the
    /// test that is asking — a broad sweep could delete a folder another test is using.
    fn stale_temp_dirs(tag: &str) -> Vec<std::path::PathBuf> {
        let prefix = format!("goonflow-facts-{tag}-");
        let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
            return Vec::new();
        };
        entries
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with(&prefix))
                    && p.is_dir()
            })
            .collect()
    }

    /// What those folders cost, in bytes, so the cleanup can say what it reclaimed
    /// instead of claiming it cleaned something.
    fn dir_bytes(path: &std::path::Path) -> u64 {
        let Ok(entries) = std::fs::read_dir(path) else {
            return 0;
        };
        entries
            .filter_map(|e| e.ok())
            .map(|e| {
                let p = e.path();
                if p.is_dir() {
                    dir_bytes(&p)
                } else {
                    e.metadata().map(|m| m.len()).unwrap_or(0)
                }
            })
            .sum()
    }

    fn opened_core(tag: &str) -> (Core, VaultDir) {
        let dir = temp_vault_dir(tag);
        let vault = dir.join("vault");
        let key = goon_vault::create_keyfile(&vault, "hunter2").unwrap();
        let conn = goon_vault::open_db(&vault, &key).unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        let inner = Arc::new(Mutex::new(Inner {
            vault_root: Some(vault.clone()),
            opened: Some(OpenedVault { conn, _key: key }),
            ..Default::default()
        }));
        let core = Core {
            inner: inner.clone(),
            jobs: Arc::new(Jobs::default()),
            queue: Arc::new(SiteQueue::default()),
        };
        (core, VaultDir { inner, path: dir })
    }

    fn add_item(conn: &rusqlite::Connection, id: &str, kind: &str, title: &str) {
        conn.execute(
            "INSERT INTO items (id, kind, title, status, created_at, updated_at) \
             VALUES (?1, ?2, ?3, 'seen', '1760000000', '1760000000')",
            rusqlite::params![id, kind, title],
        )
        .unwrap();
    }

    /// One row of each shape: bytes in the vault, a file on disk, a link that
    /// honours `Range`, a link that says 404, and an item with nothing to ask.
    fn seed(core: &Core, link_url: &str) -> std::path::PathBuf {
        let dir = temp_vault_dir("seed");
        let stored = core.inner.lock().unwrap();
        let conn = &stored.opened.as_ref().unwrap().conn;
        add_item(conn, "f_stored", "post", "stored clip");
        add_item(conn, "f_disk", "post", "disk clip");
        add_item(conn, "f_link", "post", "link clip");
        add_item(conn, "f_dead", "post", "dead link");
        add_item(conn, "f_page", "gallery", "page only");
        let disk_path = dir.join("clip.mp4");
        std::fs::write(&disk_path, big_index_last()).unwrap();
        db::insert_source(conn, "f_disk", "local", &file_url(&disk_path), None, None).unwrap();
        db::insert_source(conn, "f_link", "probe", link_url, None, None).unwrap();
        db::insert_source(
            conn,
            "f_dead",
            "probe",
            &link_url.replace("/clip.mp4", "/missing"),
            None,
            None,
        )
        .unwrap();
        // f_page deliberately has **no** source row: it is the item the vault only
        // holds bytes for, so the job has no link to ask and no file name to read.
        // a vaulted video, and a vaulted gif whose mime can answer `ext:`
        let mut media = conn
            .prepare("INSERT INTO media (item_id, kind, hash, mime, data, bytes) VALUES (?1,?2,?3,?4,?5,?6)")
            .unwrap();
        let clip = big_index_last();
        media
            .execute(rusqlite::params![
                "f_stored",
                "video",
                "hash-clip",
                "video/mp4",
                clip,
                clip.len() as i64
            ])
            .unwrap();
        let gif = fixtures::gif_frames(3);
        media
            .execute(rusqlite::params![
                "f_page",
                "full",
                "hash-gif",
                "image/gif",
                gif,
                gif.len() as i64
            ])
            .unwrap();
        drop(media);
        drop(stored);
        dir
    }

    fn source_facts(core: &Core, item_id: &str) -> (Option<i64>, Option<i64>, Option<String>) {
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        conn.query_row(
            "SELECT s.bytes, s.duration_ms, s.probe_note FROM sources s WHERE s.item_id = ?1",
            rusqlite::params![item_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    /// The `extension` tags this run left behind, as (item, extension).
    fn ext_tags(core: &Core) -> Vec<(String, String)> {
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        // Bound in a local, so the prepared statement is dropped before the vault
        // guard it borrows is.
        let rows = conn
            .prepare(
                "SELECT i.id, t.name FROM item_tags AS it
                 JOIN tags AS t ON t.id = it.tag_id
                 JOIN tag_types AS tt ON tt.id = t.type_id
                 JOIN items AS i ON i.id = it.item_id
                 WHERE tt.key = 'extension' ORDER BY i.id",
            )
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        rows
    }

    #[tokio::test]
    async fn one_run_measures_each_shape_and_reports_what_it_could_not() {
        let body = big_index_last();
        let host = serve(Host::HonoursRange, body.clone());
        let (core, _vault) = opened_core("job");
        let seed_dir = seed(&core, &host.url);
        let job = core.jobs.start("facts", "measure my files").unwrap();
        let rep = measure(&core, &job).await;
        job.finish(&rep.summary());

        let dump: String = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            conn.query_row(
                "SELECT group_concat(kind || '/' || IFNULL(probed_at,'null') || '/' || bytes, ' | ') FROM media",
                [],
                |r| r.get::<_, String>(0),
            )
            .unwrap_or_default()
        };
        assert_eq!(
            rep.media_rows, 2,
            "the stored clip and the stored gif; media rows are {dump}; job errors {:?}",
            rep.errors
        );
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert_eq!(
            rep.media_durations, 1,
            "only the clip has a duration to find"
        );
        assert_eq!(rep.media_motion, 1, "the gif says it moves");
        assert_eq!(rep.disk_rows, 1);
        assert_eq!(
            rep.disk_measured, 1,
            "the file on disk answered size and length"
        );
        assert_eq!(rep.link_rows, 2, "the live link and the 404 one");
        assert_eq!(rep.link_measured, 1);
        assert_eq!(rep.link_refused, 1);
        assert_eq!(
            rep.ext_from_url, 1,
            "only the link's url names a file the backfill is allowed to read"
        );
        assert_eq!(
            rep.ext_from_path, 1,
            "the disk item's tag comes from the path this job stat'd"
        );
        assert_eq!(
            rep.ext_from_mime, 2,
            "the stored clip and the stored gif have no file name to ask"
        );
        assert_eq!(
            rep.ext_ignorant, 1,
            "f_dead's url names no file and it holds no bytes: nothing to ask"
        );
        // The tags themselves, not the report's arithmetic: `ext:` reads these rows,
        // so this is the answer a query will give.
        assert_eq!(
            ext_tags(&core),
            [
                ("f_disk".to_string(), "mp4".to_string()),
                ("f_link".to_string(), "mp4".to_string()),
                ("f_page".to_string(), "gif".to_string()),
                ("f_stored".to_string(), "mp4".to_string()),
            ],
            "f_dead's url names no file, so it gets no tag at all"
        );
        assert!(!rep.stopped);
        assert!(
            rep.refusals.iter().any(|r| r.contains("404")),
            "{:?}",
            rep.refusals
        );

        // the answers are in the rows, not only in the report
        let (bytes, duration, note) = source_facts(&core, "f_link");
        assert_eq!(bytes, Some(body.len() as i64));
        assert_eq!(duration, Some(45_000));
        assert!(
            note.is_none(),
            "an answered row carries no refusal note: {note:?}"
        );
        let (bytes, _, _) = source_facts(&core, "f_disk");
        assert_eq!(bytes, Some(body.len() as i64));
        let (bytes, duration, note) = source_facts(&core, "f_dead");
        assert_eq!(bytes, None, "a 404 measures nothing, not even a size");
        assert_eq!(duration, None);
        assert!(note.unwrap_or_default().contains("404"));

        // `probed_at` is the text stamp the schema uses everywhere, so the row's own
        // evidence that it was measured is a timestamp string, not a counter.
        let stored: (Option<i64>, Option<i64>, Option<String>, Option<String>) = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            conn.query_row(
                "SELECT duration_ms, width, probed_at, probe_note FROM media WHERE item_id = 'f_stored'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
        };
        assert_eq!(
            stored.0,
            Some(45_000),
            "the vaulted clip's own atoms answered"
        );
        assert_eq!(stored.1, Some(1280));
        assert!(stored.2.is_some(), "the row is stamped measured");
        assert!(
            stored.3.is_none(),
            "an answered row carries no refusal note: {stored:?}"
        );

        let ext: Vec<String> = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let mut stmt = conn
                .prepare(
                    "SELECT t.name FROM tags t JOIN tag_types tt ON tt.id = t.type_id \
                     WHERE tt.key = 'extension' ORDER BY t.name",
                )
                .unwrap();
            stmt.query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap()
        };
        assert_eq!(
            ext,
            ["gif", "mp4"],
            "the file's own name is what got stored"
        );

        let _ = std::fs::remove_dir_all(&seed_dir);
    }

    #[tokio::test]
    async fn a_second_run_measures_nothing_twice_and_skips_nothing() {
        let body = big_index_last();
        let host = serve(Host::HonoursRange, body);
        let (core, _vault) = opened_core("resume");
        let seed_dir = seed(&core, &host.url);

        // First run: interrupted. A job that is cancelled before its first batch is
        // the honest way to test "stopped early leaves the next run complete work",
        // because every row is still un-measured.
        let first = core.jobs.start("facts", "measure").unwrap();
        first.cancel();
        let rep1 = measure(&core, &first).await;
        first.finish(&rep1.summary());
        assert!(rep1.stopped, "Stop is honoured before the first row");
        assert_eq!(rep1.media_rows, 0);

        // Second run: the whole library, in batches. Each row is read exactly once,
        // so the totals have to match the rows that exist - no double counting, no
        // row left behind.
        let second = core.jobs.start("facts", "measure").unwrap();
        let rep2 = measure(&core, &second).await;
        second.finish(&rep2.summary());
        assert_eq!(rep2.media_rows, 2);
        assert_eq!(rep2.disk_rows, 1);
        assert_eq!(rep2.link_rows, 2, "including the one that refuses");
        assert!(!rep2.stopped);

        // Third run: stored rows are never re-read, links are never re-asked, and
        // only the disk re-stat walks again - by design, because a file can change.
        let third = core.jobs.start("facts", "measure").unwrap();
        let rep3 = measure(&core, &third).await;
        third.finish(&rep3.summary());
        assert_eq!(rep3.media_rows, 0, "no stored row was opened twice");
        assert_eq!(rep3.link_rows, 0, "no host was asked twice");
        assert_eq!(
            rep3.disk_rows, 1,
            "re-stat is the one pass that looks again"
        );
        assert_eq!(rep3.disk_changed, 0, "and it found the file unchanged");
        assert_eq!(
            rep3.ext_from_url + rep3.ext_from_mime + rep3.ext_from_path,
            0,
            "the tags already exist, so the third run adds none"
        );

        let unprobed: i64 = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            conn.query_row(
                "SELECT count(*) FROM sources WHERE probed_at IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(unprobed, 0, "nothing in this library was skipped");

        let _ = std::fs::remove_dir_all(&seed_dir);
    }

    /// The writers, not only the job: the *Import images* / *Import videos* commands
    /// start an `images` / `videos` job and call these two functions, so calling them
    /// the same way here is the same path. A vault whose imports record their own
    /// file names needs no backfill before `ext:` can answer — and a video that
    /// stays a link on disk (D15) is still a video, because the name is a fact.
    #[test]
    fn a_file_import_tags_what_the_file_calls_itself() {
        let (core, _vault) = opened_core("import-ext");
        let src = temp_vault_dir("import-src");
        let gif = src.join("fixture.gif");
        std::fs::write(&gif, fixtures::gif_frames(2)).unwrap();
        let clip = src.join("fixture.mp4");
        std::fs::write(&clip, fixtures::mp4_index_first()).unwrap();

        let images = core.jobs.start("images", "1 image").unwrap();
        let rep =
            crate::importer::import_image_files(&core, vec![gif.display().to_string()], &images);
        images.finish("done");
        let rep = rep.unwrap_or_else(|e| panic!("the image import said: {e}"));
        assert_eq!(
            rep.images_stored, 1,
            "failed {}, stopped {}",
            rep.failed, rep.stopped
        );

        let videos = core.jobs.start("videos", "1 video").unwrap();
        let rep =
            crate::importer::import_video_files(&core, vec![clip.display().to_string()], &videos);
        videos.finish("done");
        let rep = rep.unwrap_or_else(|e| panic!("the video import said: {e}"));
        assert_eq!(rep.imported, 1, "titles {:?}", rep.titles);

        // Asked the way the grid asks it.
        let matched = |text: &str| -> Vec<String> {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let plan = goon_core::query::parse(text, goon_core::query::Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?}: {}", e.message))
                .plan();
            db::search_item_ids(conn, goon_core::query::Scope::Media, &plan).unwrap()
        };
        assert_eq!(
            matched("ext:gif").len(),
            1,
            "the picked gif knows it is a gif"
        );
        assert_eq!(
            matched("ext:mp4").len(),
            1,
            "and the picked video it is an mp4"
        );
        assert_eq!(
            matched("type:video"),
            matched("ext:mp4"),
            "its bytes never came near the vault: the extension is the fact"
        );
        assert_eq!(
            matched("-ext:gif"),
            matched("ext:mp4"),
            "with the name written down, the negation asks a real question"
        );

        let _ = std::fs::remove_dir_all(&src);
    }

    /// One page of the grid, asked the way the grid asks it: the plan, the ids, the
    /// paired total and the three-state flag — not a bare `SELECT` that could only show
    /// half of what the user sees. Returns `(ids, total, needs_facts)`.
    fn grid_page(core: &Core, text: &str) -> (Vec<String>, Option<i64>, bool) {
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        let plan = goon_core::query::parse(text, goon_core::query::Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?}: {}", e.message))
            .plan();
        let page = goon_core::db::search_items(
            conn,
            goon_core::query::Scope::Media,
            &plan,
            500,
            None,
            true,
        )
        .unwrap_or_else(|e| panic!("{text:?} failed: {e}"));
        (
            page.items.iter().map(|i| i.id.clone()).collect(),
            page.total,
            page.needs_facts,
        )
    }

    /// One `full` row's own evidence about itself, read as a row rather than five
    /// positional gets: the motion answer, the stamp that says somebody looked, the note a
    /// completely empty look leaves behind, and the pixels. Named because the order of those
    /// five in a tuple is a fact about the call site and not about the vault, because
    /// `.1` is not documentation, and because clippy's `type_complexity` objects to the type
    /// too — a fair complaint about a five-slot tuple of `Option`s.
    #[derive(Debug)]
    struct RowFacts {
        animated: Option<i64>,
        probed_at: Option<String>,
        probe_note: Option<String>,
        width: Option<i64>,
        height: Option<i64>,
    }

    /// The same columns, found by item id: for pins about what a **pass** left in a row.
    fn row_facts(core: &Core, item_id: &str) -> RowFacts {
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        conn.query_row(
            "SELECT animated, probed_at, probe_note, width, height FROM media \
             WHERE item_id = ?1 AND kind = 'full'",
            rusqlite::params![item_id],
            |r| {
                Ok(RowFacts {
                    animated: r.get(0)?,
                    probed_at: r.get(1)?,
                    probe_note: r.get(2)?,
                    width: r.get(3)?,
                    height: r.get(4)?,
                })
            },
        )
        .unwrap_or_else(|e| panic!("no full row for {item_id}: {e}"))
    }

    /// The same columns, found by kind instead of by item id: an import chooses its own
    /// id, so a pin about what a **writer** left in the row reads the one `full` row this
    /// test made rather than guessing what it was named.
    fn the_full_row(core: &Core) -> RowFacts {
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        conn.query_row(
            "SELECT animated, probed_at, probe_note, width, height FROM media \
             WHERE kind = 'full' LIMIT 1",
            [],
            |r| {
                Ok(RowFacts {
                    animated: r.get(0)?,
                    probed_at: r.get(1)?,
                    probe_note: r.get(2)?,
                    width: r.get(3)?,
                    height: r.get(4)?,
                })
            },
        )
        .expect("this test writes exactly one full row")
    }

    /// #76 S7 should-fix, at the command the operator actually uses. A picked jpeg gets
    /// its motion answer **on the day it is imported**, from the writer rather than from a
    /// later sweep: the grid answers `type:image` and `-type:gif` for it immediately, and
    /// the *Not measured yet* card never appears, because the row is stamped and its
    /// container answered. Before the fix this same import left `animated = NULL` behind a
    /// `probed_at` stamp — and the stamp is exactly what kept any later pass from reading
    /// the row again, so "later" meant never.
    #[test]
    fn an_imported_still_answers_motion_without_waiting_for_the_facts_job() {
        let (core, _vault) = opened_core("import-motion");
        let src = temp_vault_dir("import-motion-src");
        let photo = src.join("photo.jpg");
        std::fs::write(&photo, goon_core::facts::fixtures::jpeg_still())
            .expect("the fixture is writable");

        let job = core.jobs.start("images", "1 image").unwrap();
        let rep =
            crate::importer::import_image_files(&core, vec![photo.display().to_string()], &job);
        job.finish("done");
        let rep = rep.unwrap_or_else(|e| panic!("the image import said: {e}"));
        assert_eq!(
            rep.images_stored, 1,
            "failed {}, stopped {}",
            rep.failed, rep.stopped
        );

        // No facts job has run in this vault. Everything below is the row the import
        // wrote, asked about the way the grid asks.
        let (images, total, pending) = grid_page(&core, "type:image");
        assert_eq!(images.len(), 1, "the jpeg is a still image: {images:?}");
        assert_eq!(total, Some(1));
        assert!(
            !pending,
            "the grid may print that number: this vault has nothing un-measured"
        );
        let (moving, total, pending) = grid_page(&core, "type:gif");
        assert!(moving.is_empty(), "a jpeg does not move: {moving:?}");
        assert_eq!(total, Some(0), "and the zero is an answer, not a shrug");
        assert!(!pending);
        let (not_moving, _, pending) = grid_page(&core, "-type:gif");
        assert_eq!(
            not_moving.len(),
            1,
            "the negation asks a question this row can answer"
        );
        assert!(!pending);

        // The row itself, not only the query: stamped, answered, and with its pixels from
        // the same read. `probe_note` is empty because a fact came back — invariant 38.
        let row = the_full_row(&core);
        assert_eq!(row.animated, Some(0), "the container said it does not move");
        assert!(row.probed_at.is_some(), "and the row says somebody asked");
        assert_eq!(
            row.probe_note, None,
            "an answered row carries no apology: {row:?}"
        );
        assert_eq!(
            (row.width, row.height),
            (Some(8), Some(8)),
            "the same read recorded its pixels"
        );

        std::fs::remove_dir_all(&src).expect("the import source folder is removable");
    }

    /// The operator's vault in miniature, and the reason a reader fix is not enough on its
    /// own. Two mute rows, two different stories:
    ///
    /// * `legacy_jpeg` — stamped by a build that did not know jpeg cannot animate, so the
    ///   stored pass will never look at it again. The re-derive pass reads it once, writes
    ///   one column, and remembers it finished.
    /// * `mute_junk` — bytes that name no container. Read, silent, and **staying** silent:
    ///   `animated` remains NULL, which matches no polarity, and the reason lives in the
    ///   row's own `probe_note`. A measured-unknown is not the same as a zero, and neither
    ///   is it the same as never having been measured (invariant 27).
    ///
    /// The three states are asserted at each point where they differ, because the whole
    /// defect was one state being printed for another.
    #[tokio::test]
    async fn a_measured_row_that_could_not_answer_motion_is_read_once_by_the_job() {
        let (core, _vault) = opened_core("motion");
        let jpg = goon_core::facts::fixtures::jpeg_still();
        {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            // Hand-inserted, because no writer in this build can produce this shape any
            // more — which is precisely what makes the pass allowed to be one-time. It
            // carries its pixels, because the old reader really did read a jpeg's size: the
            // one column it could not fill was `animated`, and that is the row this pass is
            // for. Nothing else in the row is its business.
            add_item(conn, "legacy_jpeg", "gallery", "a jpeg from before the fix");
            conn.execute(
                "INSERT INTO media (item_id, kind, hash, mime, data, bytes, width, height, animated, probed_at)
                 VALUES ('legacy_jpeg', 'full', 'hash-legacy', 'image/jpeg', ?1, ?2, 8, 8, NULL, '1760000000')",
                rusqlite::params![jpg, jpg.len() as i64],
            )
            .unwrap();
            add_item(conn, "mute_junk", "gallery", "what a cut-off download left");
            let junk = vec![0x5au8; 512];
            conn.execute(
                "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
                 VALUES ('mute_junk', 'full', 'hash-junk', 'application/octet-stream', ?1, ?2)",
                rusqlite::params![junk, junk.len() as i64],
            )
            .unwrap();
        }
        let stamp_before = row_facts(&core, "legacy_jpeg").probed_at;
        assert!(
            stamp_before.is_some(),
            "the legacy row arrives already stamped"
        );

        // ---- before the job: neither row answers either polarity ----
        // The legacy row was measured and cannot say; the junk row has not been read at
        // all. The grid has to show *Not measured yet* rather than a bare zero, and the
        // stamp on the legacy row is what hides the difference from the stored pass — but
        // not from `facts_missing`, which looks at the rows nobody stamped.
        let (found, total, pending) = grid_page(&core, "type:image");
        assert!(
            found.is_empty(),
            "neither row answers `type:image`: {found:?}"
        );
        assert_eq!(total, Some(0));
        assert!(
            pending,
            "and the vault says so, because `mute_junk` has never been read"
        );
        let (found, _, pending) = grid_page(&core, "-type:gif");
        assert!(found.is_empty(), "and neither answers the negation");
        assert!(pending);

        let job = core.jobs.start("facts", "measure my files").unwrap();
        let rep = measure(&core, &job).await;
        job.finish(&rep.summary());
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(!rep.stopped);
        assert_eq!(
            (rep.motion_rows, rep.motion_derived, rep.motion_mute),
            (1, 1, 0),
            "one stamped mute row was read, and it answered"
        );
        assert!(
            !rep.motion_already_ran,
            "this is the first sweep this vault has ever had"
        );
        assert_eq!(
            rep.media_rows, 1,
            "the stored pass read the row nobody had stamped: {:?}",
            rep.media_rows
        );
        assert!(
            rep.summary()
                .contains("motion re-derived on 1 stamped row: 1 answered, 0 still silent"),
            "the sentence the strip shows: {}",
            rep.summary()
        );

        // ---- the legacy row: one column changed, nothing else ----
        let legacy = row_facts(&core, "legacy_jpeg");
        assert_eq!(
            legacy.animated,
            Some(0),
            "the container said what it always said"
        );
        assert_eq!(
            legacy.probed_at, stamp_before,
            "and the stamp that hid it was not rewritten"
        );
        assert_eq!(
            legacy.probe_note, None,
            "a row with a fact has no apology in it"
        );
        assert_eq!(
            (legacy.width, legacy.height),
            (Some(8), Some(8)),
            "pixels the fix did not touch"
        );

        // ---- the junk row: read, silent, and still silent ----
        let junk_row = row_facts(&core, "mute_junk");
        assert_eq!(
            junk_row.animated, None,
            "a container that cannot answer is not talked into one"
        );
        assert!(
            junk_row.probed_at.is_some(),
            "it was read, and the row says so"
        );
        assert!(
            junk_row
                .probe_note
                .unwrap_or_default()
                .contains("the container answered nothing"),
            "and why is in the row, not only in a log"
        );

        // ---- after the job: the three states, in the order they changed ----
        let (found, total, pending) = grid_page(&core, "type:image");
        assert_eq!(
            found,
            vec!["legacy_jpeg".to_string()],
            "the jpeg is now a still image"
        );
        assert_eq!(total, Some(1));
        assert!(
            !pending,
            "both rows have been read, so the honest zero for `type:gif` is printable"
        );
        let (found, total, pending) = grid_page(&core, "type:gif");
        assert!(found.is_empty());
        assert_eq!(total, Some(0), "a measured vault may print a zero");
        assert!(!pending);
        let (found, _, _) = grid_page(&core, "-type:gif");
        assert_eq!(found, vec!["legacy_jpeg".to_string()]);

        // ---- one-time, and remembered that way ----
        let marker = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            goon_core::db::get_meta(conn, goon_core::db::MOTION_CURSOR_KEY)
        };
        assert_eq!(
            marker.as_deref(),
            Some(format!("done:{}", goon_core::db::MOTION_READER_VERSION)).as_deref(),
            "the sweep records that it finished, under the reader's own version"
        );
        let second = core.jobs.start("facts", "measure my files").unwrap();
        let rep2 = measure(&core, &second).await;
        second.finish(&rep2.summary());
        assert_eq!(rep2.motion_rows, 0, "the next run reads no rows at all");
        assert_eq!((rep2.motion_derived, rep2.motion_mute), (0, 0));
        assert!(
            rep2.motion_already_ran,
            "and says so, rather than walking the library to find nothing"
        );
        assert!(
            !rep2.summary().contains("motion re-derived"),
            "a run that did nothing claims nothing: {}",
            rep2.summary()
        );
        let legacy = row_facts(&core, "legacy_jpeg");
        assert_eq!(legacy.animated, Some(0), "and nothing moved backwards");
        assert_eq!(legacy.probed_at, stamp_before, "still the same stamp");
    }

    #[test]
    fn one_facts_job_at_a_time_is_an_answer_not_a_hang() {
        let (core, _vault) = opened_core("one-kind");
        let job = core.jobs.start("facts", "measure my files").unwrap();
        assert!(
            core.jobs.start("facts", "again").is_none(),
            "the command says \"already running\" instead of queueing a second sweep"
        );
        assert!(
            core.jobs.start("images", "3 images").is_some(),
            "and an unrelated job still runs alongside it"
        );
        job.finish("done");
        assert!(
            core.jobs.start("facts", "later").is_some(),
            "the kind frees up"
        );
    }

    // ---------- the stage's numbers, measured rather than estimated ----------

    /// What the facts job costs: ten thousand rows in every shape it meets, a tenth of
    /// the links refusing, printed under `--ignored` so the normal run of this suite
    /// stays seconds long. This is not a claim that was skipped — it **is** the claim,
    /// and the stage report quotes what it prints:
    ///
    /// ```text
    /// cargo test -p goonflow-desktop --lib facts::tests::scale -- --ignored --nocapture
    /// ```
    ///
    /// Every number the report quotes is also asserted here, because a quoted figure
    /// that describes a fixture which quietly changed underneath it is worth nothing.
    #[tokio::test]
    #[ignore = "measures a 10 000-row fixture and a loopback server: run it on purpose"]
    async fn scale_ten_thousand_rows_three_shapes_and_refusing_hosts() {
        // The mix. Each shape deliberately contains rows that refuse, because a job
        // measured only on cooperative files reports a fantasy.
        const GIF_STILL: usize = 3_000;
        const GIF_MOVING: usize = 1_000;
        const MP4_FRONT: usize = 1_760; // index at the front: one slice answers
        const MP4_TAIL: usize = 20; // index at the end: the tail slice
        const MP4_STUB: usize = 1_500; // a `ftyp` box and nothing else: read, and silent
        const DISK_FILE: usize = 1_000;
        const DISK_STUB: usize = 500; // there, but the container has nothing to say
        const DISK_TAIL: usize = 20; // index at the end, so the second read happens
        const DISK_GONE: usize = 200; // not where the row says it is
        const LINK_FRONT: usize = 600; // honours Range, index at the front
        const LINK_TAIL: usize = 100; // honours Range, index at the end
        const LINK_WHOLE: usize = 150; // answers a range ask with a whole file
        const LINK_GONE: usize = 150; // 404
        const STORED: usize = GIF_STILL + GIF_MOVING + MP4_FRONT + MP4_TAIL + MP4_STUB;
        const DISK: usize = DISK_FILE + DISK_STUB + DISK_TAIL + DISK_GONE;
        const LINKS: usize = LINK_FRONT + LINK_TAIL + LINK_WHOLE + LINK_GONE;
        assert_eq!(
            STORED + DISK + LINKS,
            10_000,
            "the fixture is ten thousand rows"
        );

        let front = fixtures::mp4_index_first();
        let tail = big_index_last();
        let still = fixtures::gif_frames(1);
        let moving = fixtures::gif_frames(3);
        // A real `ftyp` box, 24 bytes, and no `moov` anywhere: the file exists, was
        // read, and cannot say how long it is. `None`, never a guessed zero.
        let stub: Vec<u8> = vec![
            0, 0, 0, 24, b'f', b't', b'y', b'p', b'i', b's', b'o', b'm', 0, 0, 0, 0x20, b'i', b's',
            b'o', b'm', b'i', b's', b'o', 2,
        ];

        // Four loopback behaviours, one port each.
        let host_front = serve(Host::HonoursRange, front.clone());
        let host_tail = serve(Host::HonoursRange, tail.clone());
        let host_whole = serve(Host::IgnoresRange, front.clone());
        let host_dead = serve(Host::NotFound, front.clone());

        // ---- reclaim what earlier runs of this test left behind (#76 S7) ----
        // Every run of this test used to leave two folders in `%TEMP%`: the vault, whose
        // folder nothing ever removed, and the disk fixture, whose removal was written
        // `let _ = remove_dir_all(..)` while the vault's file handle was still open. At
        // the time of writing eight such folders were on disk, ~24 MB each: that is the
        // eight runs before this one. They are reclaimed here, before this run makes its
        // own, and the end of the test asserts none are left — so a future regression
        // shows up as a failed assertion in the run that causes it, not as a full disk
        // three weeks later.
        let stale = stale_temp_dirs("scale");
        let stale_bytes: u64 = stale.iter().map(|p| dir_bytes(p)).sum();
        println!(
            "temp cleanup: {} stale goonflow-facts-scale folder(s), {stale_bytes} bytes",
            stale.len()
        );
        for path in &stale {
            if let Err(e) = std::fs::remove_dir_all(path) {
                eprintln!("could not remove a stale folder — {}: {e}", path.display());
            }
        }

        let (core, mut vault) = opened_core("scale");
        let dir = temp_vault_dir("scale");
        let seed_at = Instant::now();
        {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            // The lane these links belong to gets no delay. A real host is spaced by
            // `site_settings.rate_ms` (#15) and this fixture is not a host anyone
            // operates: what is being measured is the job's own cost. The delay is
            // real, and it is recorded where it belongs — in the stage note about what
            // ten thousand real links would take.
            conn.execute(
                "INSERT INTO site_settings (site, rate_ms) VALUES ('probe', 0)",
                [],
            )
            .unwrap();
            // One transaction: ten thousand single-statement commits would measure
            // SQLite's fsync, not this job.
            conn.execute_batch("BEGIN").unwrap();

            // ---- the rows the vault holds bytes for ----
            for n in 0..STORED {
                let id = format!("k{n}");
                conn.execute(
                    "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                     VALUES (?1, 'gallery', ?2, 'seen', '1760000000', '1760000100')",
                    rusqlite::params![id, format!("fixture stored {n}")],
                )
                .unwrap();
                let (kind, mime, data) = if n < GIF_STILL {
                    ("full", "image/gif", &still)
                } else if n < GIF_STILL + GIF_MOVING {
                    ("full", "image/gif", &moving)
                } else if n < GIF_STILL + GIF_MOVING + MP4_FRONT {
                    ("video", "video/mp4", &front)
                } else if n < GIF_STILL + GIF_MOVING + MP4_FRONT + MP4_TAIL {
                    ("video", "video/mp4", &tail)
                } else {
                    ("video", "video/mp4", &stub)
                };
                conn.execute(
                    "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    rusqlite::params![
                        id,
                        kind,
                        format!("hash-{id}"),
                        mime,
                        data,
                        data.len() as i64
                    ],
                )
                .unwrap();
                // A source row an earlier run already measured: the vault holds the
                // bytes, so the job has nothing to ask of any host for these rows. Two
                // urls in five name a file, the rest name a page — which is where the
                // backfill's `from_mime` number comes from.
                let url = if n % 5 == 0 {
                    format!("https://cdn.invalid/i/{n}.jpg?token=7")
                } else {
                    format!("https://booru.invalid/post/{n}")
                };
                db::insert_source(conn, &id, "probe", &url, None, None).unwrap();
                let sid: i64 = conn
                    .query_row(
                        "SELECT id FROM sources WHERE item_id = ?1",
                        rusqlite::params![id],
                        |r| r.get(0),
                    )
                    .unwrap();
                db::record_source_facts(
                    conn,
                    sid,
                    &db::SourceFacts::default(),
                    Some("fixture: measured by a run before this one"),
                )
                .unwrap();
            }

            // ---- the rows that point at a file on this machine ----
            for n in 0..DISK {
                let id = format!("d{n}");
                conn.execute(
                    "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                     VALUES (?1, 'post', ?2, 'seen', '1760000000', '1760000100')",
                    rusqlite::params![id, format!("fixture disk {n}")],
                )
                .unwrap();
                let name = if n < DISK_FILE {
                    format!("clip{n}.mp4")
                } else if n < DISK_FILE + DISK_STUB {
                    format!("stub{n}.mp4")
                } else if n < DISK_FILE + DISK_STUB + DISK_TAIL {
                    format!("tail{n}.mp4")
                } else {
                    format!("gone{n}.mp4")
                };
                let path = dir.join(&name);
                if n < DISK_FILE {
                    std::fs::write(&path, &front).unwrap();
                } else if n < DISK_FILE + DISK_STUB {
                    std::fs::write(&path, &stub).unwrap();
                } else if n < DISK_FILE + DISK_STUB + DISK_TAIL {
                    std::fs::write(&path, &tail).unwrap();
                }
                db::insert_source(conn, &id, "local", &file_url(&path), None, None).unwrap();
            }

            // ---- the rows that are only a link ----
            for n in 0..LINKS {
                let id = format!("l{n}");
                conn.execute(
                    "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                     VALUES (?1, 'post', ?2, 'seen', '1760000000', '1760000100')",
                    rusqlite::params![id, format!("fixture link {n}")],
                )
                .unwrap();
                let base = if n < LINK_FRONT {
                    host_front.url.clone()
                } else if n < LINK_FRONT + LINK_TAIL {
                    host_tail.url.clone()
                } else if n < LINK_FRONT + LINK_TAIL + LINK_WHOLE {
                    host_whole.url.clone()
                } else {
                    host_dead.url.replace("/clip.mp4", "/missing")
                };
                // `sources` is UNIQUE (site, url), so ten thousand rows that name the
                // same file would be ten thousand no-ops — one row per url is the
                // app's model, and the fixture has to respect it or it measures three
                // links instead of a thousand. The query string is what a real feed's
                // urls differ by anyway, and `extension_of` strips it.
                let url = format!("{base}?n={n}");
                assert!(
                    db::insert_source(conn, &id, "probe", &url, None, None).unwrap(),
                    "{url} must be a new source row"
                );
            }
            conn.execute_batch("COMMIT").unwrap();
        }
        let seed_ms = seed_at.elapsed().as_millis();

        // ---- the run the stage report quotes ----
        let job = core.jobs.start("facts", "measure my files").unwrap();
        let run_at = Instant::now();
        let rep = measure(&core, &job).await;
        let run_ms = run_at.elapsed().as_millis();
        job.finish(&rep.summary());
        println!("fixture: 10 000 rows seeded in {seed_ms} ms");
        println!("run 1: {run_ms} ms — {}", rep.summary());
        assert!(rep.errors.is_empty(), "{:?}", rep.errors);
        assert!(!rep.stopped);

        // Stored originals: every row read once, and the containers that cannot answer
        // stay unanswered rather than becoming a zero.
        assert_eq!(rep.media_rows, STORED);
        assert_eq!(rep.media_videos, MP4_FRONT + MP4_TAIL + MP4_STUB);
        assert_eq!(rep.media_durations, MP4_FRONT + MP4_TAIL);
        assert_eq!(
            rep.media_silent, MP4_STUB,
            "a `ftyp` box was read and said nothing"
        );
        assert_eq!(
            rep.media_motion, GIF_MOVING,
            "the frame table is the answer"
        );
        assert_eq!(rep.media_pixels, GIF_STILL + GIF_MOVING);

        // Files on disk. A row whose size was found is a measured row even when its
        // container refused: `disk_measured` and the refusal tally answer different
        // questions, which is why they overlap.
        assert_eq!(rep.disk_rows, DISK);
        assert_eq!(rep.disk_measured, DISK_FILE + DISK_STUB + DISK_TAIL);
        assert_eq!(rep.disk_gone, DISK_GONE);
        assert_eq!(rep.disk_changed, 0, "the files were not touched mid-run");

        // Links, including the two-range tail reads and the ways a host refuses.
        assert_eq!(rep.link_rows, LINKS);
        assert_eq!(
            rep.link_measured,
            LINK_FRONT + LINK_TAIL + LINK_WHOLE,
            "the whole-file host still answered, inside the budget it was given"
        );
        assert_eq!(rep.link_refused, LINK_GONE);
        let refusals = rep.refusals.join(", ");
        assert!(
            refusals.contains(&format!("{LINK_WHOLE} ignored Range"))
                && refusals.contains(&format!("{LINK_GONE} answered 404"))
                && refusals.contains(&format!("{DISK_GONE} gone")),
            "the tally has to name each refusal: {refusals}"
        );

        // Where each `extension` tag came from. The disk pass tags the files it proved
        // exist, before the sweep runs, so the sweep never re-answers them.
        assert_eq!(rep.ext_from_path, DISK_FILE + DISK_STUB + DISK_TAIL);
        assert_eq!(
            rep.ext_from_url,
            STORED / 5 + LINK_FRONT + LINK_TAIL + LINK_WHOLE
        );
        assert_eq!(rep.ext_from_mime, STORED - STORED / 5);
        assert_eq!(rep.ext_ignorant, DISK_GONE + LINK_GONE);
        assert_eq!(
            rep.ext_from_path + rep.ext_from_url + rep.ext_from_mime + rep.ext_ignorant,
            10_000,
            "one answer per item, counted once"
        );

        let pending_after = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            (
                conn.query_row(
                    "SELECT COUNT(*) FROM media WHERE probed_at IS NULL",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap(),
                conn.query_row(
                    "SELECT COUNT(*) FROM sources WHERE probed_at IS NULL",
                    [],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap(),
                db::facts_pending(conn).unwrap(),
            )
        };
        assert_eq!(pending_after, (0, 0, false), "nothing here was skipped");

        // ---- the resume, at the same scale ----
        let job2 = core.jobs.start("facts", "measure my files").unwrap();
        let again_at = Instant::now();
        let rep2 = measure(&core, &job2).await;
        let again_ms = again_at.elapsed().as_millis();
        job2.finish(&rep2.summary());
        println!("run 2: {again_ms} ms — {}", rep2.summary());
        assert_eq!(rep2.media_rows, 0, "no stored row was opened a second time");
        assert_eq!(rep2.link_rows, 0, "no host was asked a second time");
        assert_eq!(
            rep2.disk_rows, DISK,
            "re-stat is the one pass that looks again"
        );
        assert_eq!(rep2.disk_changed, 0);
        assert_eq!(
            rep2.ext_from_path + rep2.ext_from_url + rep2.ext_from_mime,
            0,
            "the tags exist, so this run adds none"
        );
        assert_eq!(
            rep2.ext_ignorant,
            DISK_GONE + LINK_GONE,
            "the items with nothing to ask are asked again: a sweep cannot know in \
             advance that they will stay ignorant, and re-asking 350 rows is cheaper \
             than a library that never gets its turn"
        );

        // ---- the motion re-derive, at the same scale ----
        // Nothing for it to do here, and that is the measurement. The sweep runs **before**
        // the stored pass, so at the moment it runs not one row of this fixture is stamped:
        // its candidate set is empty, it reads zero rows, and it writes the marker. Every
        // later run then pays one `meta` read instead of a walk of the media table. The
        // operator's vault is the opposite shape — thousands of jpegs behind a stamp, which
        // is the one case the sweep costs anything, and it costs it once.
        assert_eq!(
            (rep.motion_rows, rep.motion_derived, rep.motion_mute),
            (0, 0, 0),
            "a vault with no stamped-but-mute rows pays nothing for the sweep"
        );
        assert!(
            !rep.motion_already_ran,
            "run 1 is the run that looked, and it looked at nothing because there was nothing to read"
        );
        assert_eq!(
            rep2.motion_rows, 0,
            "run two does not walk the library again"
        );
        assert!(
            rep2.motion_already_ran,
            "run two reads one `meta` row and reports that the sweep is finished"
        );
        let motion_marker = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            goon_core::db::get_meta(conn, goon_core::db::MOTION_CURSOR_KEY)
        };
        println!(
            "motion re-derive: run 1 read {} rows in {} ms, run 2 read {} rows, marker {motion_marker:?} \
             (it runs before the stored pass, and no row of this fixture was stamped yet)",
            rep.motion_rows, rep.motion_ms, rep2.motion_rows
        );
        assert_eq!(
            motion_marker.as_deref(),
            Some(format!("done:{}", goon_core::db::MOTION_READER_VERSION)).as_deref(),
            "the sweep is remembered as finished, not reset like the extension cursor"
        );

        // ---- what the pass costs on the vault it exists for ----
        // The fixture above has no legacy rows, so that measurement was a sweep with
        // nothing to do. The class this pass was written for is a vault of stamped mute
        // stills, so it is built here on purpose: `animated` is wiped on the 4 000 `full`
        // rows — exactly the shape an older build left behind — the marker is cleared,
        // which is the same thing a `MOTION_READER_VERSION` bump does, and the sweep runs
        // at the job's own `BATCH`. The rows and batches are asserted; the milliseconds are
        // printed, because that is what they are on this machine. Afterwards the column
        // holds what it held before, since the containers did not change.
        let legacy = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            conn.execute("UPDATE media SET animated = NULL WHERE kind = 'full'", [])
                .unwrap();
            goon_core::db::set_meta(conn, goon_core::db::MOTION_CURSOR_KEY, None).unwrap();
            let mute: i64 = conn
                .query_row(
                    "SELECT COUNT(*) FROM media
                     WHERE kind = 'full' AND animated IS NULL AND probed_at IS NOT NULL",
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            let at = Instant::now();
            let (mut rows, mut derived, mut mute_rows, mut calls) =
                (0usize, 0usize, 0usize, 0usize);
            loop {
                let pass = db::backfill_motion_facts(conn, BATCH).unwrap();
                calls += 1;
                rows += pass.scanned;
                derived += pass.derived;
                mute_rows += pass.mute;
                if pass.finished {
                    break;
                }
            }
            (
                mute,
                rows,
                derived,
                mute_rows,
                calls,
                at.elapsed().as_millis(),
            )
        };
        assert_eq!(
            (legacy.0, legacy.1, legacy.2, legacy.3),
            (
                (GIF_STILL + GIF_MOVING) as i64,
                GIF_STILL + GIF_MOVING,
                GIF_STILL + GIF_MOVING,
                0
            ),
            "every stamped mute still was read once and answered"
        );
        assert_eq!(legacy.4, (GIF_STILL + GIF_MOVING).div_ceil(BATCH) + 1);
        println!(
            "motion re-derive, legacy shape: {} stamped mute stills, {} rows read in {} batches \
             of {BATCH}, {} answered, {} still mute, {} ms ({:.2} ms per row)",
            legacy.0,
            legacy.1,
            legacy.4 - 1,
            legacy.2,
            legacy.3,
            legacy.5,
            legacy.5 as f64 / legacy.1.max(1) as f64
        );
        let marker_after = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            goon_core::db::get_meta(conn, goon_core::db::MOTION_CURSOR_KEY)
        };
        assert_eq!(
            marker_after.as_deref(),
            Some(format!("done:{}", goon_core::db::MOTION_READER_VERSION)).as_deref(),
            "and a re-sweep ends the same way the first one did"
        );

        // ---- what the batch `limit` actually costs ----
        // `BATCH` is 200 because the vault lock has to come off between batches; the
        // question is what that costs. `probed_at` is cleared for the comparison, so
        // both numbers mean "every row read once" and neither is double work.
        let stored_pass = |limit: usize| -> (usize, usize, u128) {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            conn.execute("UPDATE media SET probed_at = NULL", [])
                .unwrap();
            let at = Instant::now();
            let (mut calls, mut rows) = (0usize, 0usize);
            loop {
                let scan = db::refine_stored_facts(conn, limit).unwrap();
                calls += 1;
                rows += scan.scanned;
                if scan.scanned == 0 {
                    break;
                }
            }
            (rows, calls - 1, at.elapsed().as_millis())
        };
        let batched = stored_pass(BATCH);
        let one_call = stored_pass(100_000);
        println!(
            "stored pass, {STORED} rows: BATCH {BATCH} = {} calls in {} ms; \
             uncapped = {} calls in {} ms",
            batched.1, batched.2, one_call.1, one_call.2
        );
        assert_eq!((batched.0, one_call.0), (STORED, STORED));
        // The point of the number: a batch is a vault-lock hand-off, so the question
        // is what those hand-offs cost. 37 of them, over 7 280 rows, are within
        // measurement noise of one — which is why `BATCH` stays at 200 (Stop lands
        // between batches, and a pass that cannot be stopped is not cancellable).
        assert_eq!(batched.1, STORED.div_ceil(BATCH));
        assert_eq!(one_call.1, 1);
        assert!(
            one_call.2.abs_diff(batched.2) * 20 < batched.2,
            "the per-batch lock must not be a fifth of the pass: {} vs {} ms",
            batched.2,
            one_call.2
        );

        // ---- where the stored pass's time actually goes ----
        // Three more runs over the same 7 280 rows, each one a piece of the pass: read
        // only (no write), write only (no read), and write only inside one transaction.
        // What they do not add up to is the container parse, which is pure Rust over
        // bytes already in memory. The point of measuring this is that "the job is slow"
        // and "the job commits once per row" want different fixes, and a stage that
        // quotes a total without saying which it is has not measured anything.
        let ids: Vec<i64> = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            let mut stmt = conn
                .prepare("SELECT id FROM media WHERE kind IN ('full','video') ORDER BY id")
                .unwrap();
            stmt.query_map([], |r| r.get(0))
                .unwrap()
                .map(|r| r.unwrap())
                .collect()
        };
        assert_eq!(ids.len(), STORED);
        let read_only = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            let at = Instant::now();
            let mut bytes = 0usize;
            for id in &ids {
                let head: Vec<u8> = conn
                    .query_row(
                        "SELECT CAST(substr(data, 1, ?2) AS BLOB) FROM media WHERE id = ?1",
                        rusqlite::params![id, facts::HEAD_CAP as i64],
                        |r| r.get(0),
                    )
                    .unwrap();
                bytes += head.len();
            }
            (at.elapsed().as_millis(), bytes)
        };
        let write_one = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            let at = Instant::now();
            for id in &ids {
                conn.execute(
                    "UPDATE media SET probe_note = ?2 WHERE id = ?1",
                    rusqlite::params![id, "measured"],
                )
                .unwrap();
            }
            at.elapsed().as_millis()
        };
        let write_batched = {
            let guard = core.inner.lock().unwrap();
            let conn = &guard.opened.as_ref().unwrap().conn;
            let at = Instant::now();
            conn.execute_batch("BEGIN").unwrap();
            for id in &ids {
                conn.execute(
                    "UPDATE media SET probe_note = ?2 WHERE id = ?1",
                    rusqlite::params![id, "measured"],
                )
                .unwrap();
            }
            conn.execute_batch("COMMIT").unwrap();
            at.elapsed().as_millis()
        };
        println!(
            "per-row cost, {STORED} rows: {} ms of head-slice reads ({} bytes), \
             {} ms of one-commit-per-row updates, {} ms of the same updates in one transaction",
            read_only.0, read_only.1, write_one, write_batched
        );
        assert!(read_only.0 + write_one + write_batched > 0);

        // ---- leave nothing behind ----
        // In this order, because the order is the bug: the connection has to go before
        // the folder does on Windows, and the removals are asserted rather than discarded.
        // `dir` holds the 1 720 disk fixture files; `vault` holds the SQLCipher database
        // and its keyfile. Both live under `%TEMP%\goonflow-facts-scale-*`.
        std::fs::remove_dir_all(&dir)
            .unwrap_or_else(|e| panic!("the disk fixture folder is not removable: {e}"));
        vault
            .cleanup()
            .unwrap_or_else(|e| panic!("the vault folder is not removable: {e}"));
        let left = stale_temp_dirs("scale");
        assert!(
            left.is_empty(),
            "this run left {} folder(s) behind in %TEMP%: {:?}",
            left.len(),
            left
        );
        println!("temp cleanup: 0 goonflow-facts-scale folder(s) left in %TEMP%");
    }
}
