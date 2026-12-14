//! #73: a **Store selected** bulk action — pull the bytes in for whatever of the
//! selection is actually applicable, and say what it skipped and why.
//!
//! The card's three binding decisions shape this module:
//!
//! * **The whole match set, not the loaded page.** The ids handed here come from
//!   `db::search_item_ids`, the same predicate the grid page and the paired total
//!   read (see `db::planned_where`), so "250 selected" and "these 250 rows" are one
//!   predicate seen twice and cannot disagree. Nothing here caps them at a page.
//! * **"Whatever is applicable" is a classification with visible refusals.**
//!   [`classify_item`] splits the selection into already-in-the-vault, fetchable,
//!   and refused-with-a-named-reason **before a single byte is pulled**. Zero
//!   applicable is reported as zero applicable, never as a success, and no refusal
//!   is dropped from the report.
//! * **Honest jobs (D15).** One cancellable job whose numbers are all real:
//!   in-flight (`done/total`), stored, already-local, refused-with-reason, and
//!   where it stopped when cancelled. No optimistic total — `total` is the count of
//!   items this run can actually fetch, decided up front from the vault's own data.
//!
//! It **reuses the existing fetch/ingest path** rather than a parallel downloader:
//! a video goes through [`video::store_video`] (which copies a local `file://` file
//! in and honours the `STORE_CAP` guard), a picture goes through
//! [`ingest::store_picture`]. Both already take a polite per-site lane out of
//! `Core::queue` (`db::site_rate_ms`) and write their media facts through
//! `media::put_*` — so this action inherits the rate limiter (#15, #57), the byte
//! ceilings (#72), and the fact-writing rules (invariants 38/39) for free, and adds
//! no side channel of its own. The destination is today's vault BLOB; the storage
//! *path* is #75's to own, which has not landed.
//!
//! No merging, no dedup-driven identity resolution: if a fetch turns up a
//! duplicate it simply shows up in *Possible dupes* afterwards, which is what that
//! panel is for. Nothing here calls `db::merge_items`.

use serde::Serialize;
use std::collections::BTreeMap;
use std::path::PathBuf;

use rusqlite::{params, Connection};

use crate::ingest;
use crate::jobs::JobHandle;
use crate::video;
use crate::Core;

/// How many refusal rows travel back to the webview. The tally in `reasons` always
/// counts **every** refusal (so nothing is silently dropped); this caps only the
/// per-item detail list, and the report flags when it did.
const DETAIL_CAP: usize = 100;

/// The action a fetchable item resolves to. Both variants run through an existing
/// per-item store path; this module never downloads on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// store the item's video, downloaded or copied in from a local file
    Video,
    /// store this one image file (a source that is itself a file, or a remembered
    /// page candidate) — exactly one file per item, never a whole gallery
    Picture(String),
}

/// What [`classify_item`] decided about one item, before any byte is pulled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// the vault already holds `full`/`video` bytes for it — nothing to do
    Already,
    /// fetchable, and how
    Applicable(Action),
    /// refused, with a stable code and a reason the user can read
    Refused { code: &'static str, reason: String },
}

/// One item this run will actually try to fetch, with its title kept for the strip.
#[derive(Clone, Debug)]
pub struct WorkItem {
    pub id: String,
    pub title: String,
    pub action: Action,
}

/// One refusal: which item, its title, a stable code, and the human reason.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct RefusalRow {
    pub id: String,
    pub title: String,
    pub code: String,
    pub reason: String,
}

fn refused(code: &'static str, reason: impl Into<String>) -> Decision {
    Decision::Refused {
        code,
        reason: reason.into(),
    }
}

/// The local path behind a `file:///` url — **the same resolver `store_video`
/// uses** (`video::local_path`), so this classification can never promise to
/// copy in a path the store path would fail to open. A url of any other shape
/// is not a local file as far as either door is concerned.
fn local_target(url: &str) -> Option<PathBuf> {
    video::local_path(url)
}

/// Is any original byte of this item already in the vault? This is **word-for-word
/// the `stored:vault` predicate** the query box reads (`media.kind IN
/// ('full','video')`), so an item the grid would call "in the vault" is an item
/// this action also calls "already in vault" — the two counts cannot drift.
pub fn vaulted(conn: &Connection, item_id: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM media WHERE item_id = ?1 AND kind IN ('full','video') LIMIT 1",
        params![item_id],
        |_| Ok(()),
    )
    .is_ok()
}

/// Decide one item's fate from the vault's own rows — **no network here**. This is
/// the whole "whatever is applicable" rule; a refusal is a named reason, never a
/// silent drop. Order matters: already-in-vault first (nothing to do), then the
/// login gate, then a wholly-dead item, then the no-source case, then video, then
/// the picture file/candidate search, then the local-path and page refusals.
pub fn classify_item(conn: &Connection, item_id: &str) -> (String, Decision) {
    let d = match goon_core::db::get_item(conn, item_id).ok().flatten() {
        Some(d) => d,
        None => {
            return (
                String::new(),
                refused("gone", "the entry is no longer in this vault"),
            )
        }
    };
    let title = d.title.clone();

    if vaulted(conn, item_id) {
        return (title, Decision::Already);
    }

    // exhentai is the one always-login-gated host here: its file host 404s a guest.
    // Refusing before a doomed fetch is honest — but only when **every live source**
    // is exhentai; an item that also has a public e-hentai mirror is still fetchable
    // and should not be refused for a cookie one of its sources needs. The cookie is
    // read from the same per-site store every fetch uses (no side channel).
    let live: Vec<&goon_core::db::SourceRow> = d.sources.iter().filter(|s| !s.dead).collect();
    if !live.is_empty()
        && live.iter().all(|s| s.site == "exhentai")
        && goon_core::db::site_cookie(conn, "exhentai").is_none()
    {
        return (
            title,
            refused(
                "cookie",
                "exhentai needs a login cookie — add it under Sources first",
            ),
        );
    }

    if !d.sources.is_empty() && d.sources.iter().all(|s| s.dead) {
        return (
            title,
            refused(
                "dead",
                "every source for this item is marked dead — Re-fetch metadata or replace the link",
            ),
        );
    }

    let candidates = goon_core::db::source_images_for(conn, item_id);
    if d.sources.is_empty() && candidates.is_empty() {
        return (
            title,
            refused("nosrc", "this item has no source link to fetch bytes from"),
        );
    }

    // A video link is the case the operator's screenshot is full of: a clip kept as
    // a link. The same path copies a local `file://` video in; a `file://` folder is
    // refused rather than re-downloaded (there is nothing to download).
    if let Some((_site, url)) = video::video_source(&d.sources) {
        if let Some(p) = local_target(&url) {
            if p.is_file() {
                return (title, Decision::Applicable(Action::Video));
            }
            return (
                title,
                refused(
                    "folder",
                    format!(
                        "the video source is a local path that is not a file ({}) — add it with + Video",
                        p.display()
                    ),
                ),
            );
        }
        return (title, Decision::Applicable(Action::Video));
    }

    // A picture whose bytes can be fetched: a remembered page candidate that is an
    // image file and not yet stored, or a source that is itself a **remote** image
    // file. A `file://` source is excluded here — it belongs to the refusal below,
    // never to a doomed fetch (store_picture speaks http(s) only).
    if let Some(c) = candidates
        .iter()
        .find(|c| c.stored_at.is_none() && ingest::media_ext(&c.url) == Some("image"))
    {
        return (title, Decision::Applicable(Action::Picture(c.url.clone())));
    }
    if let Some(s) = d.sources.iter().find(|s| {
        !s.dead && !s.url.starts_with("file://") && ingest::media_ext(&s.url) == Some("image")
    }) {
        return (title, Decision::Applicable(Action::Picture(s.url.clone())));
    }

    // A local picture cannot be pulled by this action — store_picture fetches over
    // http(s) only, and the importer that *copies* a local file makes a *new item*,
    // which is not this card. So a `file://` picture is refused with the door that
    // does copy it, never handed to a doomed fetch. (A `file:///` **video** above
    // *is* applicable: `store_video` copies that in, and this reuses it.)
    if let Some(s) = d.sources.iter().find(|s| s.url.starts_with("file://")) {
        if ingest::media_ext(&s.url) == Some("image") {
            return (
                title,
                refused(
                    "local",
                    "the picture is already on this machine — + Images copies it into the vault; this button only pulls remote bytes",
                ),
            );
        }
        return (
            title,
            refused(
                "folder",
                format!(
                    "the source is a local folder/path ({}) — add it with + Images or + Video",
                    s.url
                ),
            ),
        );
    }

    // A source that is a page (a booru post page, a gallery, a game thread) or a
    // non-file link. Naming its file is Re-fetch metadata's job (#36), not a byte
    // pull; store that one file per item once it is named.
    if !d.sources.is_empty() {
        return (
            title,
            refused(
                "page",
                "the source is a page or a link, not a file — Re-fetch metadata names its file, then store that file per item",
            ),
        );
    }

    (
        title,
        refused("nosrc", "this item has no source link to fetch bytes from"),
    )
}

/// Classify the whole selection at once. `requested` is exactly the ids handed in,
/// so the count that made the selection and the set acted on are the same set.
#[derive(Default)]
pub struct Selection {
    pub requested: usize,
    pub already: usize,
    pub refusals: Vec<RefusalRow>,
    pub work: Vec<WorkItem>,
}

pub fn classify_selection(conn: &Connection, ids: &[String]) -> Selection {
    let mut sel = Selection {
        requested: ids.len(),
        ..Default::default()
    };
    for id in ids {
        let (title, decision) = classify_item(conn, id);
        match decision {
            Decision::Already => sel.already += 1,
            Decision::Applicable(action) => sel.work.push(WorkItem {
                id: id.clone(),
                title,
                action,
            }),
            Decision::Refused { code, reason } => sel.refusals.push(RefusalRow {
                id: id.clone(),
                title,
                code: code.to_string(),
                reason,
            }),
        }
    }
    sel
}

/// The whole outcome of a *Store selected* run, as the command returns it and as
/// the activity strip's final note phrases it.
#[derive(Serialize, Default, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct BulkStoreReport {
    /// ids this run was handed (== the selection size)
    pub requested: usize,
    /// items this run could actually fetch, decided before any byte was pulled
    pub applicable: usize,
    pub stored: usize,
    pub already: usize,
    pub refused: usize,
    pub video_stored: usize,
    pub picture_stored: usize,
    pub stopped: bool,
    /// items the loop reached a decision on (so a cancel can name the boundary)
    pub reached: usize,
    /// applicable items left unattempted because the run was cancelled
    pub remaining: usize,
    /// reason category -> count, over **every** refusal (nothing is dropped)
    pub reasons: Vec<(String, usize)>,
    /// a capped per-item detail sample; `reasons` already counts them all
    pub details: Vec<RefusalRow>,
    pub details_truncated: bool,
    /// the one-sentence verdict the strip and the view print
    pub summary: String,
}

/// A short human name for a refusal code, for the strip's tally.
fn reason_label(code: &str) -> &str {
    match code {
        "nosrc" => "no source link",
        "dead" => "dead source",
        "local" => "already on disk (+ Images)",
        "folder" => "folder / local path",
        "page" => "page, not a file",
        "cookie" => "needs a login cookie",
        "gone" => "entry gone",
        "host" => "host refused",
        "cap" => "over the vault cap",
        "notimage" => "not a picture",
        _ => "fetch error",
    }
}

/// Bucket a fetch error into a refusal code, so the tally groups like with like
/// while the per-item detail keeps the real sentence.
fn runtime_code(err: &str) -> String {
    let e = err.to_ascii_lowercase();
    if e.contains("cap") || e.contains("over") {
        "cap".into()
    } else if e.contains("not a picture") || e.contains("recognizable image") {
        "notimage".into()
    } else if e.contains("http")
        || e.contains("no bytes")
        || e.contains("web page")
        || e.contains("refused")
        || e.contains("download")
    {
        "host".into()
    } else {
        "error".into()
    }
}

/// What one fetch ended as: stored, already had the bytes, or refused with the
/// real reason. Split out so [`run_work`] reads as a decision per item.
enum Outcome {
    Stored,
    Already,
    Refused(String),
}

/// Run the fetch loop over already-classified work, driving one job. Split out of
/// [`store_selected`] so the cancellation boundary and the per-item tallies are
/// testable with a handle the test controls. `job` owns the batch's `done/total`.
///
/// Returns `(stored, video_stored, picture_stored, dedup, refused, stopped,
/// reached)`, where `reached` is the number of items this loop finished a decision
/// on (stored, already, or refused). A cancelled run returns the boundary: items
/// before `reached` were fully decided, item `reached` and after were not — a video
/// aborted mid-stream is all-or-nothing, so it left no half-written row.
pub async fn run_work(
    core: &Core,
    work: &[WorkItem],
    job: &JobHandle,
) -> (usize, usize, usize, usize, Vec<RefusalRow>, bool, usize) {
    let (mut stored, mut v_stored, mut p_stored, mut dedup) = (0usize, 0usize, 0usize, 0usize);
    let mut refusals: Vec<RefusalRow> = Vec::new();
    let total = work.len();
    for (i, w) in work.iter().enumerate() {
        if job.cancelled() {
            return (stored, v_stored, p_stored, dedup, refusals, true, i);
        }
        job.set_progress(i, total, &w.title);
        let outcome = match &w.action {
            Action::Video => match video::store_video(core, &w.id, &job.child()).await {
                Ok(_) => Outcome::Stored,
                Err(e) => Outcome::Refused(e),
            },
            Action::Picture(url) => {
                match ingest::store_picture(core, w.id.clone(), url.clone()).await {
                    Ok(r) if r.already => Outcome::Already,
                    Ok(_) => Outcome::Stored,
                    Err(e) => Outcome::Refused(e),
                }
            }
        };
        match outcome {
            Outcome::Stored => {
                stored += 1;
                match &w.action {
                    Action::Video => v_stored += 1,
                    Action::Picture(_) => p_stored += 1,
                }
            }
            Outcome::Already => dedup += 1,
            Outcome::Refused(e) => {
                // A stopped store (video aborts mid-stream on Stop) is the boundary,
                // not a refusal; the bytes it already wrote are all-or-nothing, so
                // nothing half-stored exists.
                if job.cancelled() {
                    return (stored, v_stored, p_stored, dedup, refusals, true, i);
                }
                // Fold the real sentence into the report; the batch keeps going and
                // never retries a refusing host into the ground.
                refusals.push(RefusalRow {
                    id: w.id.clone(),
                    title: w.title.clone(),
                    code: runtime_code(&e),
                    reason: e,
                });
            }
        }
    }
    // Every item was attempted and decided: the run covered the whole set.
    (stored, v_stored, p_stored, dedup, refusals, false, total)
}

/// The command behind *Store selected*. Classifies the whole handed-in set, then —
/// if anything is fetchable — runs one cancellable job over it. A selection with
/// zero applicable items returns without starting a job and never reads as success.
pub async fn store_selected(core: &Core, ids: Vec<String>) -> Result<BulkStoreReport, String> {
    if ids.is_empty() {
        return Err("nothing selected".into());
    }
    let mut sel = {
        let inner = core.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        classify_selection(&opened.conn, &ids)
    };

    // Refusals decided up front, plus any the fetch loop adds below.
    let mut refused_rows: Vec<RefusalRow> = std::mem::take(&mut sel.refusals);
    let applicable = sel.work.len();
    let mut already = sel.already;

    let report = if applicable > 0 {
        let job = core
            .jobs
            .start("store", &format!("{applicable} to store"))
            .ok_or("a bulk store is already running — see the activity strip")?;
        let (stored, v_stored, p_stored, dedup, runtime_refused, stopped, reached) =
            run_work(core, &sel.work, &job).await;
        refused_rows.extend(runtime_refused);
        already += dedup;
        let remaining = if stopped { applicable - reached } else { 0 };
        let report = finalize(
            sel.requested,
            applicable,
            stored,
            v_stored,
            p_stored,
            already,
            refused_rows,
            stopped,
            reached,
            remaining,
        );
        // The job's own final line, from the same numbers the report carries. A
        // cancelled run keeps `cancelled` set, so the strip says stopped, not done.
        job.finish(&report.summary);
        report
    } else {
        // Zero applicable: no job was started, and this must not read as a success.
        finalize(
            sel.requested,
            applicable,
            0,
            0,
            0,
            already,
            refused_rows,
            false,
            0,
            0,
        )
    };

    Ok(report)
}

/// Build the report + summary from the counted pieces. Kept separate so the
/// sentence is one place and testable without a network.
#[allow(clippy::too_many_arguments)]
fn finalize(
    requested: usize,
    applicable: usize,
    stored: usize,
    v_stored: usize,
    p_stored: usize,
    already: usize,
    refused_rows: Vec<RefusalRow>,
    stopped: bool,
    reached: usize,
    remaining: usize,
) -> BulkStoreReport {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for r in &refused_rows {
        *counts.entry(r.code.clone()).or_insert(0) += 1;
    }
    // Highest first, ties by label, so the tally reads the same every run.
    let mut reasons: Vec<(String, usize)> = counts
        .into_iter()
        .map(|(code, n)| (reason_label(&code).to_string(), n))
        .collect();
    reasons.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let refused = refused_rows.len();
    let detail_truncated = refused > DETAIL_CAP;
    let details: Vec<RefusalRow> = refused_rows.into_iter().take(DETAIL_CAP).collect();

    let summary = build_summary(
        requested,
        applicable,
        stored,
        already,
        refused,
        &reasons,
        stopped,
        reached,
        remaining,
        detail_truncated,
    );

    BulkStoreReport {
        requested,
        applicable,
        stored,
        already,
        refused,
        video_stored: v_stored,
        picture_stored: p_stored,
        stopped,
        reached,
        remaining,
        reasons,
        details,
        details_truncated: detail_truncated,
        summary,
    }
}

/// The strip sentence. It states the applicable count, never rounds a refusal into
/// a success, and names the boundary when cancelled. `reasons` is already ordered.
#[allow(clippy::too_many_arguments)]
fn build_summary(
    requested: usize,
    applicable: usize,
    stored: usize,
    already: usize,
    refused: usize,
    reasons: &[(String, usize)],
    stopped: bool,
    reached: usize,
    remaining: usize,
    truncated: bool,
) -> String {
    let tally = if reasons.is_empty() {
        String::new()
    } else {
        let joined = reasons
            .iter()
            .map(|(label, n)| format!("{label} {n}"))
            .collect::<Vec<_>>()
            .join(", ");
        if truncated {
            format!("{joined} (details capped at {DETAIL_CAP}; the count is the full set)")
        } else {
            joined
        }
    };

    if applicable == 0 {
        // Zero applicable is its own sentence — not a success.
        let mut s =
            format!("nothing to store: of {requested} selected, {already} already in vault");
        if refused > 0 {
            s.push_str(&format!(", {refused} refused ({tally})"));
        }
        return s;
    }

    let mut s = format!("stored {stored}");
    if already > 0 || refused > 0 {
        let skipped = already + refused;
        let mut why: Vec<String> = Vec::new();
        if already > 0 {
            why.push(format!("{already} already in vault"));
        }
        if refused > 0 {
            why.push(format!("{refused} refused ({tally})"));
        }
        s.push_str(&format!(", skipped {skipped}: {}", why.join(", ")));
    }
    if stopped {
        s.push_str(&format!(
            " — stopped after {reached} of {applicable} to store; {remaining} not attempted ({requested} selected)"
        ));
    } else {
        s.push_str(&format!(" ({applicable} to store of {requested} selected)"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use goon_core::db;
    use goon_core::media;
    use goon_core::model::{Item, ItemKind, Status};
    use goon_core::query::{self, Scope};
    use rusqlite::params;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;

    // ---------- fixture helpers ----------

    fn mk(conn: &Connection, id: &str, title: &str, sources: &[(&str, &str)], candidates: &[&str]) {
        db::insert_item(
            conn,
            &Item {
                id: id.into(),
                kind: ItemKind::Gallery,
                title: title.into(),
                original_title: None,
                circle: None,
                status: Status::Seen,
                dnf: false,
                rating: None,
                notes: String::new(),
                version: None,
                created_at: "2026-01-01 00:00:00".into(),
                updated_at: "2026-01-01 00:00:00".into(),
            },
        )
        .unwrap();
        for (site, url) in sources {
            db::insert_source(conn, id, site, url, None, None).unwrap();
        }
        if !candidates.is_empty() {
            db::remember_source_images(
                conn,
                id,
                &candidates.iter().map(|c| c.to_string()).collect::<Vec<_>>(),
                1_700_000_000,
            );
        }
    }

    fn kill_sources(conn: &Connection, id: &str) {
        conn.execute(
            "UPDATE sources SET dead = 1 WHERE item_id = ?1",
            params![id],
        )
        .unwrap();
    }

    /// A `thumb`-only media row, written straight into the table so this fixture
    /// cannot accidentally satisfy the `('full','video')` predicate it is testing.
    fn put_thumb_row(conn: &Connection, id: &str) {
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
             VALUES (?1, 'thumb', ?2, 'image/png', ?3, 4)",
            params![id, format!("thumbhash-{id}"), b"\x89PNG".to_vec()],
        )
        .unwrap();
    }

    fn has_row(conn: &Connection, id: &str, kind: &str) -> bool {
        conn.query_row(
            "SELECT 1 FROM media WHERE item_id = ?1 AND kind = ?2",
            params![id, kind],
            |_| Ok(()),
        )
        .is_ok()
    }

    // ---------- fake bytes the sniffers recognise ----------

    /// A `ftyp` box and nothing else — the shape `media::put_video` and the video
    /// store path already accept in unit tests across this crate.
    fn mp4_body() -> Vec<u8> {
        b"\x00\x00\x00\x18ftypisom\0\0\x00\x00isom".to_vec()
    }

    /// PNG magic plus a minimal IHDR, so `detect_mime` says png and dimensions
    /// read from the header; the body is never decoded, which is the honest shape
    /// of "bytes a file host answered" for a vault store test. `tag` makes each
    /// fixture's bytes distinct so content-hash dedup cannot blur two items.
    fn png_body(tag: u8) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&13u32.to_be_bytes());
        b.extend_from_slice(b"IHDR");
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend_from_slice(&1u32.to_be_bytes());
        b.extend_from_slice(&[8, 6, 0, 0, 0]);
        b.extend_from_slice(&[tag, tag, tag, tag]);
        b.extend_from_slice(b"never decoded");
        b
    }

    // ---------- the loopback host (DEVELOPMENT §4 item 30: no real hosts) ----------

    struct Loopback {
        base: String,
        requests: Arc<AtomicUsize>,
        _server: std::thread::JoinHandle<()>,
    }

    /// One HTTP/1.1 server on 127.0.0.1 with four routes: a real-enough mp4, a
    /// real-enough png, a slow mp4 (for a Stop mid-fetch), and everything else
    /// 404. `Connection: close` ends each keep-alive so reqwest never reuses a
    /// socket the server has stopped reading — the same shape `facts.rs` uses.
    fn serve_bulk() -> Loopback {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback port");
        let port = listener.local_addr().unwrap().port();
        let requests = Arc::new(AtomicUsize::new(0));
        let requests2 = requests.clone();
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
                requests2.fetch_add(1, Ordering::SeqCst);
                let (status, ctype, body, sleep_ms) = match path.as_str() {
                    "/9000001.mp4" => ("200 OK", "video/mp4", mp4_body(), 0u64),
                    "/9000002.png" => ("200 OK", "image/png", png_body(1), 0),
                    "/slow.mp4" => ("200 OK", "video/mp4", mp4_body(), 400),
                    _ => ("404 Not Found", "text/plain", b"no such file".to_vec(), 0),
                };
                if sleep_ms > 0 {
                    std::thread::sleep(Duration::from_millis(sleep_ms));
                }
                let mut reply = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                )
                .into_bytes();
                reply.extend_from_slice(&body);
                let _ = stream.write_all(&reply);
                let _ = stream.flush();
            }
        });
        Loopback {
            base: format!("http://127.0.0.1:{port}"),
            requests,
            _server: server,
        }
    }

    /// The loopback test sites get a 0 ms lane: the politeness *mechanism* is the
    /// reused paths', not this module's, and a test must not spend seconds on it.
    fn polite(conn: &Connection, site: &str) {
        db::set_site_setting(conn, site, Some(true), None, Some(0), 0).unwrap();
    }

    // ---------- classification (pure, no network) ----------

    #[test]
    fn classification_partitions_a_mixed_selection_with_named_refusals() {
        let (core, tmp) = crate::scratch_core("bulk-classify", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;

        // applicable: a remote video link and a remembered page candidate
        mk(
            conn,
            "b-vid",
            "Bulk Vid",
            &[("cdn", "https://cdn.invalid/9000001.mp4")],
            &[],
        );
        mk(
            conn,
            "b-cand",
            "Bulk Cand",
            &[("gallery", "https://gallery.example/posts/9000002")],
            &["https://cdn.invalid/9000002.png"],
        );
        // already in vault: full/video bytes exist, whatever the sources say
        mk(
            conn,
            "b-vaulted",
            "Bulk Vaulted",
            &[("cdn", "https://cdn.invalid/9000003.mp4")],
            &[],
        );
        assert!(media::put_video(
            conn,
            "b-vaulted",
            "video/mp4",
            &mp4_body()
        ));
        // refused, each with its own named reason
        mk(
            conn,
            "b-page",
            "Bulk Page",
            &[("gallery", "https://gallery.example/posts/9000004")],
            &[],
        );
        mk(
            conn,
            "b-local",
            "Bulk Local",
            &[("local", "file:///C:/no-such-dir/b-9000005.png")],
            &[],
        );
        mk(conn, "b-nosrc", "Bulk Nosrc", &[], &[]);
        mk(
            conn,
            "b-dead",
            "Bulk Dead",
            &[("cdn", "https://cdn.invalid/9000006.mp4")],
            &[],
        );
        kill_sources(conn, "b-dead");
        mk(
            conn,
            "b-exh",
            "Bulk Exh",
            &[("exhentai", "https://exhentai.invalid/f/9000007.jpg")],
            &[],
        );
        mk(
            conn,
            "b-miss",
            "Bulk Miss",
            &[("cdn", "file:///C:/no-such-dir/b-9000008.mp4")],
            &[],
        );

        let ids = [
            "b-vid",
            "b-cand",
            "b-vaulted",
            "b-page",
            "b-local",
            "b-nosrc",
            "b-dead",
            "b-exh",
            "b-miss",
            "b-ghost",
        ];
        let sel = classify_selection(conn, ids.map(String::from).as_ref());
        assert_eq!(
            sel.requested, 10,
            "one row per handed id, including the id not in the vault"
        );
        assert_eq!(sel.already, 1);
        assert_eq!(
            sel.work.len(),
            2,
            "only the video link and the candidate are fetchable"
        );
        assert_eq!(sel.refusals.len(), 7);
        // the partition is honest: the three buckets add up to what was handed in
        assert_eq!(
            sel.requested,
            sel.already + sel.work.len() + sel.refusals.len()
        );
        // every refusal names its reason, and the set of codes is exactly the
        // reasons these fixtures were built to produce
        let codes: Vec<&str> = sel.refusals.iter().map(|r| r.code.as_str()).collect();
        for want in ["page", "local", "nosrc", "dead", "cookie", "folder", "gone"] {
            assert!(
                codes.contains(&want),
                "refusal {want} missing from {codes:?}"
            );
        }
        assert!(sel.refusals.iter().all(|r| !r.reason.is_empty()));
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_thumb_alone_is_not_the_vault() {
        let (core, tmp) = crate::scratch_core("bulk-thumb", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        mk(
            conn,
            "b-thumb",
            "Bulk Thumb",
            &[("cdn", "https://cdn.invalid/9000009.mp4")],
            &[],
        );
        put_thumb_row(conn, "b-thumb");
        assert!(has_row(conn, "b-thumb", "thumb"));
        // word-for-word `stored:vault`: a tile is not an original. This item is
        // still applicable, not "already".
        let (_title, d) = classify_item(conn, "b-thumb");
        assert_eq!(d, Decision::Applicable(Action::Video));
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn exhentai_without_a_cookie_is_refused_before_a_doomed_fetch() {
        let (core, tmp) = crate::scratch_core("bulk-exh", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        mk(
            conn,
            "b-exh",
            "Bulk Exh",
            &[("exhentai", "https://exhentai.invalid/f/9000010.jpg")],
            &[],
        );
        // all-live-exhentai and no cookie: named refusal, not a doomed request
        let (_t, d) = classify_item(conn, "b-exh");
        assert!(matches!(&d, Decision::Refused { code, .. } if *code == "cookie"));

        // with the cookie (the same store every fetch reads) it is applicable
        db::set_site_setting(
            conn,
            "exhentai",
            Some(true),
            Some("sess=placeholder"),
            None,
            10_500,
        )
        .unwrap();
        let (_t, d) = classify_item(conn, "b-exh");
        assert_eq!(
            d,
            Decision::Applicable(Action::Picture(
                "https://exhentai.invalid/f/9000010.jpg".into()
            ))
        );

        // a mixed item is never refused *for the cookie*: it has a public source
        db::set_site_setting(conn, "exhentai", Some(true), Some(""), None, 10_500).unwrap();
        mk(
            conn,
            "b-mix",
            "Bulk Mix",
            &[
                ("exhentai", "https://exhentai.invalid/g/9000011/"),
                ("ehentai", "https://ehentai.invalid/g/9000011"),
            ],
            &[],
        );
        let (_t, d) = classify_item(conn, "b-mix");
        assert!(matches!(&d, Decision::Refused { code, .. } if *code == "page"));
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn a_local_video_file_is_applicable_and_a_missing_one_is_not() {
        let (core, tmp) = crate::scratch_core("bulk-local", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        let file = tmp.join("clip-9000012.mp4");
        std::fs::write(&file, mp4_body()).unwrap();
        let url = format!("file:///{}", file.to_string_lossy().replace('\\', "/"));
        mk(
            conn,
            "b-local-file",
            "Bulk Local File",
            &[("local", &url)],
            &[],
        );
        let (_t, d) = classify_item(conn, "b-local-file");
        assert_eq!(
            d,
            Decision::Applicable(Action::Video),
            "the issue's copy-the-file row"
        );

        mk(
            conn,
            "b-local-gone",
            "Bulk Local Gone",
            &[("local", "file:///C:/no-such-dir-77/b-9000013.mp4")],
            &[],
        );
        let (_t, d) = classify_item(conn, "b-local-gone");
        assert!(matches!(&d, Decision::Refused { code, .. } if *code == "folder"));
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn the_whole_match_set_of_250_is_classified_whole_not_paged() {
        let (core, tmp) = crate::scratch_core("bulk-250", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        for i in 0..250 {
            mk(
                conn,
                &format!("b250-{i:03}"),
                "Bulk Row",
                &[("cdn", &format!("https://cdn.invalid/900{i:04}.mp4"))],
                &[],
            );
        }
        // the same predicate the grid page and the paired total read — the seam
        // *Select all* uses — and the batch covers every row it matches.
        let plan = query::parse("", Scope::Media).unwrap().plan();
        let ids = db::search_item_ids(conn, Scope::Media, &plan).unwrap();
        assert_eq!(ids.len(), 250, "no page limit on the id set");
        let sel = classify_selection(conn, &ids);
        assert_eq!(sel.requested, 250);
        assert_eq!(
            sel.work.len(),
            250,
            "the batch is the whole match set, not a page"
        );
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[test]
    fn the_refusal_count_never_truncates_only_the_detail_list_does() {
        let (core, tmp) = crate::scratch_core("bulk-cap", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        for i in 0..125 {
            mk(
                conn,
                &format!("bcap-{i:03}"),
                &format!("Bulk Cap {i}"),
                &[],
                &[],
            );
        }
        let ids: Vec<String> = (0..125).map(|i| format!("bcap-{i:03}")).collect();
        let sel = classify_selection(conn, &ids);
        assert_eq!(sel.refusals.len(), 125);
        let report = finalize(125, 0, 0, 0, 0, 0, sel.refusals.clone(), false, 0, 0);
        assert_eq!(report.refused, 125, "the count is the full set");
        assert_eq!(report.details.len(), DETAIL_CAP);
        assert!(report.details_truncated);
        assert_eq!(report.reasons, vec![("no source link".to_string(), 125)]);
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    // ---------- the sentences (pure) ----------

    #[test]
    fn zero_applicable_reads_as_nothing_to_store_never_a_success() {
        let s = build_summary(
            5,
            0,
            0,
            3,
            2,
            &[("no source link".into(), 2)],
            false,
            0,
            0,
            false,
        );
        assert!(s.starts_with("nothing to store"));
        assert!(s.contains("3 already in vault"));
        assert!(s.contains("2 refused (no source link 2)"));
        assert!(s.contains("of 5 selected"));
        assert!(!s.contains("stored 5"));
    }

    #[test]
    fn a_cancelled_run_names_the_boundary_it_stopped_at() {
        let s = build_summary(10, 8, 2, 1, 0, &[], true, 3, 5, false);
        assert!(s.contains("stored 2"));
        assert!(s.contains("stopped after 3 of 8 to store"));
        assert!(s.contains("5 not attempted"));
        assert!(s.contains("(10 selected)"));
    }

    #[test]
    fn a_host_error_becomes_a_tallied_category_and_keeps_its_sentence() {
        assert_eq!(
            runtime_code("videos.invalid refused the download (http 404). Nothing was stored."),
            "host"
        );
        assert_eq!(runtime_code("http 404 Not Found"), "host");
        assert_eq!(
            runtime_code(
                "that video is 900 MB — over the 512 MB vault cap; keep it as a link (D17)"
            ),
            "cap"
        );
        // the real sentences the reused store paths emit (ingest::storable_picture)
        assert_eq!(runtime_code("was not a recognizable image"), "notimage");
        assert_eq!(
            runtime_code("that link is video/mp4, not a picture"),
            "notimage"
        );
        assert_eq!(
            runtime_code("is 120 MB, over this app's 96 MB limit for stored pictures"),
            "cap"
        );
        assert_eq!(
            runtime_code("download interrupted: connection reset"),
            "host"
        );
        let rows = vec![
            RefusalRow {
                id: "a".into(),
                title: "A".into(),
                code: "host".into(),
                reason: "http 404".into(),
            },
            RefusalRow {
                id: "b".into(),
                title: "B".into(),
                code: "cap".into(),
                reason: "over the cap".into(),
            },
            RefusalRow {
                id: "c".into(),
                title: "C".into(),
                code: "host".into(),
                reason: "http 503".into(),
            },
        ];
        let report = finalize(3, 3, 0, 0, 0, 0, rows, false, 3, 0);
        assert_eq!(report.refused, 3);
        assert_eq!(
            report.reasons[0],
            ("host refused".to_string(), 2),
            "highest count first"
        );
        assert_eq!(report.reasons[1], ("over the vault cap".to_string(), 1));
        assert_eq!(
            report.details[0].reason, "http 404",
            "the per-item row keeps the real sentence"
        );
    }

    // ---------- the loop (loopback servers only) ----------

    #[tokio::test]
    async fn loopback_bytes_are_stored_then_a_rerun_skips_them() {
        let (core, tmp) = crate::scratch_core("bulk-loopback", true);
        let lb = serve_bulk();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            polite(conn, "loopback");
            mk(
                conn,
                "b-vid",
                "Bulk Vid",
                &[("loopback", &format!("{}/9000001.mp4", lb.base))],
                &[],
            );
            mk(
                conn,
                "b-pic",
                "Bulk Pic",
                &[("loopback", &format!("{}/9000002.png", lb.base))],
                &[],
            );
        }

        let report = store_selected(&core, vec!["b-vid".into(), "b-pic".into()])
            .await
            .unwrap();
        assert_eq!(report.requested, 2);
        assert_eq!(report.applicable, 2);
        assert_eq!(report.stored, 2);
        assert_eq!(report.video_stored, 1);
        assert_eq!(report.picture_stored, 1);
        assert_eq!(report.refused, 0);
        assert!(!report.stopped);
        assert!(report.summary.contains("stored 2"));
        assert!(report.summary.contains("2 to store of 2 selected"));
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(vaulted(conn, "b-vid"), "the video bytes are in the vault");
            assert!(vaulted(conn, "b-pic"), "the picture bytes are in the vault");
        }

        // re-running the same selection: everything is local now, so nothing is
        // applicable, **no job is started**, and the sentence is not a success.
        let again = store_selected(&core, vec!["b-vid".into(), "b-pic".into()])
            .await
            .unwrap();
        assert_eq!(again.applicable, 0);
        assert_eq!(again.already, 2);
        assert_eq!(again.stored, 0);
        assert!(again.summary.starts_with("nothing to store"));
        assert_eq!(
            lb.requests.load(Ordering::SeqCst),
            2,
            "the rerun fetched nothing again"
        );
        let jobs = core.jobs.snapshot();
        let store: Vec<_> = jobs.iter().filter(|j| j.kind == "store").collect();
        assert_eq!(store.len(), 1, "the rerun started no second job");
        assert!(store[0].finished);
        assert_eq!(
            store[0].note, report.summary,
            "the strip's final line carries the same numbers the report does"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn dead_hosts_are_refused_and_the_batch_keeps_going() {
        let (core, tmp) = crate::scratch_core("bulk-dead", true);
        let lb = serve_bulk();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            polite(conn, "loopback");
            // deliberately first and last: a host's "no" must not stop the batch
            mk(
                conn,
                "b-miss",
                "Bulk Miss",
                &[("loopback", &format!("{}/missing.mp4", lb.base))],
                &[],
            );
            mk(
                conn,
                "b-ok",
                "Bulk Ok",
                &[("loopback", &format!("{}/9000001.mp4", lb.base))],
                &[],
            );
            mk(
                conn,
                "b-misspic",
                "Bulk Misspic",
                &[("loopback", &format!("{}/missing.png", lb.base))],
                &[],
            );
        }

        let report = store_selected(
            &core,
            vec!["b-miss".into(), "b-ok".into(), "b-misspic".into()],
        )
        .await
        .unwrap();
        assert_eq!(
            report.applicable, 3,
            "all three *look* fetchable; the host decides"
        );
        assert_eq!(
            report.stored, 1,
            "the good item is stored despite its neighbours failing"
        );
        assert_eq!(report.refused, 2);
        assert_eq!(report.reasons, vec![("host refused".to_string(), 2)]);
        assert_eq!(report.details.len(), 2);
        assert!(
            report
                .details
                .iter()
                .all(|d| d.reason.contains("404") || d.reason.contains("http")),
            "each refusal carries the real sentence: {:?}",
            report.details.iter().map(|d| &d.reason).collect::<Vec<_>>()
        );
        assert!(!report.stopped);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        assert!(!vaulted(conn, "b-miss"));
        assert!(vaulted(conn, "b-ok"));
        assert!(!vaulted(conn, "b-misspic"));
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn stop_keeps_what_it_stored_and_names_the_boundary() {
        let (core, tmp) = crate::scratch_core("bulk-stop", true);
        let lb = serve_bulk();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            polite(conn, "loopback");
            mk(
                conn,
                "b-quick",
                "Bulk Quick",
                &[("loopback", &format!("{}/9000001.mp4", lb.base))],
                &[],
            );
            mk(
                conn,
                "b-slow",
                "Bulk Slow",
                &[("loopback", &format!("{}/slow.mp4", lb.base))],
                &[],
            );
        }

        // Stop while item 2 is mid-fetch: the run keeps item 1, gives up item 2
        // (all-or-nothing, nothing half-stored), and says where it stopped.
        let fut = store_selected(&core, vec!["b-quick".into(), "b-slow".into()]);
        let stopper = async {
            loop {
                if lb.requests.load(Ordering::SeqCst) >= 2 {
                    if let Some(j) = core
                        .jobs
                        .snapshot()
                        .into_iter()
                        .find(|j| j.kind == "store" && !j.finished)
                    {
                        core.jobs.cancel(j.id);
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        let (report, ()) = tokio::join!(fut, stopper);
        let report = report.unwrap();
        assert_eq!(report.stored, 1, "the run keeps what it already stored");
        assert!(report.stopped);
        assert_eq!(report.reached, 1);
        assert_eq!(report.remaining, 1);
        assert!(report.summary.contains("stopped after 1 of 2 to store"));
        assert!(report.summary.contains("1 not attempted"));
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(vaulted(conn, "b-quick"));
            assert!(
                !vaulted(conn, "b-slow"),
                "the stopped item left no half-written row"
            );
        }
        let jobs = core.jobs.snapshot();
        let job = jobs.iter().find(|j| j.kind == "store").unwrap();
        assert!(
            job.cancelled,
            "the strip still says stopped once the final note lands"
        );
        assert!(job.finished);
        assert_eq!(job.note, report.summary);
        std::fs::remove_dir_all(&tmp).ok();
    }

    #[tokio::test]
    async fn zero_applicable_starts_no_job_and_an_empty_selection_is_an_error() {
        let (core, tmp) = crate::scratch_core("bulk-nojob", true);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            mk(
                conn,
                "b-page",
                "Bulk Page",
                &[("gallery", "https://gallery.example/posts/9000020")],
                &[],
            );
        }
        let report = store_selected(&core, vec!["b-page".into()]).await.unwrap();
        assert_eq!(report.applicable, 0);
        assert_eq!(report.refused, 1);
        assert!(report.summary.starts_with("nothing to store"));
        assert!(
            core.jobs.snapshot().iter().all(|j| j.kind != "store"),
            "a zero-applicable run starts no fake job"
        );
        assert!(
            store_selected(&core, vec![]).await.is_err(),
            "nothing selected is an error, not an empty success"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }
}
