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

/// The action a fetchable item resolves to. Every variant runs through an existing
/// per-item store path; this module never downloads on its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// store the item's video, downloaded or copied in from a local file
    Video,
    /// store this one image file (a source that is itself a file, or a remembered
    /// page candidate) — exactly one file per item, never a whole gallery
    Picture(String),
    /// #81: the item's lead is a booru **post page** on a host with a wired
    /// metadata api. Resolving it is one api read on the site's polite lane
    /// (`ingest::post_page_file_url` — the api the metadata reader already uses),
    /// and the file it names is then stored through the two paths above. Not a
    /// page scrape, not a mirror guess: the api is the only route, one request
    /// per page, cookie-gated like every other fetch.
    Resolve { site: String, remote_id: String },
}

/// What [`classify_item`] decided about one item, before any byte is pulled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decision {
    /// the vault already holds `full`/`video` bytes for it — nothing to do
    Already,
    /// fetchable, and how
    Applicable(Action),
    /// a booru post page whose file only the site's wired metadata api can name:
    /// storeable **after** the run makes that one api read. The read happens in
    /// the fetch phase, not here — classification stays pure and offline.
    PostPage { site: String, remote_id: String },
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

/// One item whose bytes **did** reach the vault and still left the user something
/// to look at: the picture is stored but would not decode into a tile, the video is
/// stored with no first frame. The reused store paths already produce this sentence
/// (`ingest::fetch_one`, `video::finish_store`) for #53's Sources button, which
/// prints it; a batch run that swallowed it would say `stored` about an item the grid
/// shows as a nameless card, which is a half-success reported as a whole one
/// (DEVELOPMENT 41: a sentence the app already owes the user is part of the
/// interface, whoever is holding the door open).
///
/// It is **not** a refusal and does not join that list or its tally: `refused`
/// counts items nothing was stored for, and these items have their bytes.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct StoreNoteRow {
    pub id: String,
    pub title: String,
    pub note: String,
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
/// the picture file/candidate search, then the local-path refusal, then the page
/// cases — a wired booru post page decides `PostPage` (the api read happens in the
/// run, not here; this function still asks nothing of any host), and every other
/// page is a named refusal.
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
                "exhentai needs a login cookie — add it under Settings first",
            ),
        );
    }

    if !d.sources.is_empty() && d.sources.iter().all(|s| s.dead) {
        return (
            title,
            refused(
                "dead",
                // The old sentence said "Re-fetch metadata or replace the link". The
                // first half was a no-op: nothing in this app ever clears `sources.dead`
                // (`insert_source` writes the schema's default of 0, `db.rs:1999`, and no
                // path UPDATEs the column), so a re-fetch over a dead source leaves the
                // item refused the same way. The door that does work is the Sources one:
                // `add_source` (`src-tauri/src/lib.rs:2326`) → `db::insert_source`, whose new row is
                // live. Pinned by `the_dead_refusal_names_the_door_that_lifts_the_mark_
                // because_refetch_does_not`.
                "every source for this item is marked dead — add a working link under Sources; \
                 re-fetching metadata does not lift the mark",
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
                    // The path is not a file, so this button has no byte to copy and no
                    // byte to fetch. The old sentence sent the user to + Video, which
                    // cannot make this path exist: `import_video_files` (`importer.rs:530`)
                    // takes a path list, skips anything whose name is not a video name,
                    // and otherwise makes a **new** entry tracked by `file:///` path — it
                    // never attaches a file to an item that already exists. So the
                    // sentence names what that door really is (a tracker of where a file
                    // is now), and nothing more.
                    format!(
                        "the video source is a local path that is not a file ({}) — nothing to \
                         copy; if the file moved, + Video tracks where it is now",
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
    //
    // A candidate may also be an e-hentai **slideshow page** (`/s/…`), because that
    // is what an e-hentai item's candidate list actually holds: `eh_gallery` keeps
    // `g.slides` (`ingest.rs:1185`) since the art url the page hands out carries a
    // per-request host and keystamp and is not worth remembering. Refusing those
    // would be the `page` sentence lying in a second costume — that door's own
    // button stores such a link today, through the `eh_is_show` branch of
    // `ingest::fetch_one` (`ingest.rs:1768`, branch at `:1815`), the fetch this action runs.
    if let Some(c) = candidates.iter().find(|c| {
        c.stored_at.is_none()
            && (ingest::media_ext(&c.url) == Some("image") || ingest::eh_is_show(&c.url))
    }) {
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
    //
    // The named door, measured by its own code: `importer::import_image_files`
    // (`importer.rs:429`, behind `api.ts:410`) reads each path with `fs::read` and
    // puts those bytes in the vault with `media::put_full_image` — under **one new
    // Gallery entry** for the batch (`new_id("i")` then `kind: ItemKind::Gallery`,
    // `importer.rs:443-446`), not as another frame on this item. Hence "as its own
    // entry" below, which is the part the old sentence left out.
    if let Some(s) = d.sources.iter().find(|s| s.url.starts_with("file://")) {
        if ingest::media_ext(&s.url) == Some("image") {
            return (
                title,
                refused(
                    "local",
                    "the picture is already on this machine — + Images copies it into the vault \
                     as its own entry; this button only pulls remote bytes",
                ),
            );
        }
        return (
            title,
            refused(
                "folder",
                // A folder is not something either door can take: `import_image_files`
                // `fs::read`s each path (`importer.rs:474`), so a directory counts as
                // failed, and `import_video_files` skips any path whose name is not a
                // video name (`importer.rs:546`). So the sentence points at the files
                // inside the folder, which is what those two doors do accept.
                format!(
                    "the source is a local folder/path ({}) — add the files inside it with \
                     + Images or + Video",
                    s.url
                ),
            ),
        );
    }

    // A source that is a page (a booru post page, a gallery, a game thread) or a
    // non-file link. Naming its file is Re-fetch metadata's job (#36), not a byte
    // pull; store that one file per item once it is named.
    //
    // The sentence is a **direction**, and both halves of it exist:
    //
    // * "Re-fetch metadata names its file" — `re_enrich_items` (`src-tauri/src/lib.rs:2252`) →
    //   `ingest::reenrich_item`, which now hands the names it read to
    //   `remember_candidates` (`ingest.rs:2719`), next to `apply_meta`, so the page's
    //   files land in `source_images` as candidates with `stored_at` NULL. Before
    //   that call this sentence was a no-op, measured: the case named in TESTING item
    //   54 failed with `left: []` where the two named files should have been, and the
    //   next press printed this same refusal again.
    // * "then store that file per item" — the candidate step above calls the item
    //   applicable and `run_work` stores one file per item through
    //   `ingest::fetch_one`, the same fetch the Sources button uses. One file, not
    //   the whole page: #53's rule, and the polite lane's (#57).
    if !d.sources.is_empty() {
        // **Three shapes reach this line, and #81 changed what the second one is.**
        //
        // A f95 thread or an e-hentai gallery is a page that *lists* files, and the
        // generic sentence below is measured end to end: `reenrich_item` hands the
        // names it read to `remember_candidates` (`ingest.rs:2797`), the candidate
        // step above then calls the item applicable, and a second press stores one
        // file (`refetch_names_the_file_the_page_refusal_sends_the_user_to`,
        // `the_page_refusal_sentence_is_honoured_end_to_end_down_to_stored_bytes`).
        //
        // A booru **post page** on a host with a wired api (gelbooru, rule34, e621 —
        // `ingest::booru_api_wired`, keyed on the same `Mode::BooruId` as before:
        // `ingest.rs:247-262`, `ingest.rs:263-282`, `ingest.rs:283-301`, site-pack
        // list `ingest.rs:352-363`) is **no longer refused at all**. It becomes
        // `Decision::PostPage`, and the run resolves it with one read of that site's
        // own metadata api — the api `fetch_meta` already uses
        // (`ingest::post_page_file_url`), on the site's polite lane, cookie-gated
        // like every other fetch. No scraping, no mirror guessing, no second fetch
        // lane: that is the card's boundary, in code. The picture or video the api
        // names is stored through the same per-item paths as everything else
        // (`run_work`'s Resolve arm): one press, one file, no manual steps. Measured
        // by `a_post_page_press_resolves_through_the_wired_api_and_stores_the_video`
        // and `a_post_page_press_stores_a_picture_post_without_a_second_press`. When
        // the api *refuses* — and the real dapi answers `403` with
        // `cf-mitigated: challenge` to both client identities this app has, measured
        // 2026-11-14 at `ingest.rs:605-610` — the refusal names the api's actual
        // answer, because that is the sentence the user can act on.
        //
        // The third shape is a post page with nothing to resolve it: an unwired host
        // (danbooru, safebooru, yande, konachan and the rest get **no new route**),
        // or a page url that names no post id. No request is made for those — the
        // sentence below is the whole answer, and its last clause stays true:
        // `add_source` (`src-tauri/src/lib.rs:2899`) with the file's own link makes
        // the item `Applicable` and this button stores it
        // (`the_same_post_page_becomes_storeable_when_a_source_names_the_video_file`).
        let mut resolve: Option<(String, String)> = None;
        let mut booru_page = false;
        for s in &d.sources {
            if let Some(c) = ingest::classify(&s.url) {
                if matches!(c.mode, ingest::Mode::BooruId) {
                    booru_page = true;
                    if let Some(id) = c.remote_id {
                        if ingest::booru_api_wired(&c.site) {
                            resolve = Some((c.site, id));
                            break;
                        }
                    }
                }
            }
        }
        if let Some((site, remote_id)) = resolve {
            return (title, Decision::PostPage { site, remote_id });
        }
        let reason: &'static str = if booru_page {
            "the source is a post page, not a file — this app has no metadata api for \
             that site, or the url names no post id: add the file's own link under \
             Sources, which this button does store"
        } else {
            "the source is a page or a link, not a file — Re-fetch metadata names its \
             file, then store that file per item"
        };
        return (title, refused("page", reason));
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
            // A post page becomes work the same way a file lead does: one item,
            // one lead, one file at the end. The lead just costs one api read
            // before the store, and that read lives in `run_work`.
            Decision::PostPage { site, remote_id } => sel.work.push(WorkItem {
                id: id.clone(),
                title,
                action: Action::Resolve { site, remote_id },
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

/// How many ids one examination hold covers. The size is chosen from the measured
/// per-row cost, not from taste: TESTING item 54 measures the pass at ~0.77 ms per row
/// in a debug build (four SQLCipher point lookups each), so 100 ids bound one mutex hold
/// at well under a tenth of a second there, and far less in the release build the
/// operator actually runs.
pub const CLASSIFY_CHUNK: usize = 100;

/// The two phases a run announces on the strip, as its job `note`. They are published words,
/// not prose: the frontend's *Store selected* label reads the first one to decide between
/// `Examining…` and `Storing…` (`activity.svelte.ts`'s `STORE_PHASE_EXAMINING`, which mirrors
/// this constant), and the strip prints them verbatim, so the button and the strip can never
/// claim different things about the same run.
pub const PHASE_EXAMINING: &str = "examining the selection first";
/// The fetch phase: the examination is over, so the run is asking for bytes.
pub const PHASE_STORING: &str = "storing what the examination found";

/// Why an examination pass stopped before it had looked at the whole selection. The two
/// are *not* the same event and the report says which: Stop leaves the vault open, a lock
/// or a nuke takes the mutex and closes it (`lock_core` / `nuke_core`, lib.rs), and since
/// the pass releases the mutex between holds, both of those can be served mid-pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interrupted {
    /// Stop was pressed (or every job was cancelled) and the vault is still open.
    Stopped,
    /// The vault is gone — locked or nuked — while the pass was between holds.
    VaultClosed,
}

/// The examination pass the command runs: [`classify_selection`] over at most
/// `CLASSIFY_CHUNK` ids per **vault-mutex hold**, one hold at a time, so the mutex is
/// released between holds. DEVELOPMENT invariant 41's lock-hold rule is why this exists:
/// a bulk action may hold that mutex only for work bounded per item, and a whole-library
/// pass is chunked — at 100 000 ids one hold measured tens of seconds of stop-the-world.
///
/// Chunking bounds the hold; it must not change the answer. Each id still gets the same
/// `('full','video')` read the grid badge uses, in the handed-in order, into the same
/// buckets, and `the_chunked_classification_answers_the_same_as_one_hold` compares that
/// hold-for-hold pass against the single-hold one.
///
/// Driving it hold by hold is also what makes the two **new** states reportable: the gap
/// between holds is exactly when `lock_core`/`nuke_core` can take the mutex, and when the
/// user presses Stop, so `next_hold` checks both before it takes another hold and
/// reports how far the examination actually got. Nothing is half-*stored* by a pass that
/// stops: classification pulls no bytes, and an item whose rows change between its hold
/// and its fetch is handled by the per-item re-read the fetch loop has always had (a row
/// that became vaulted in the meantime counts `already`, not stored).
pub struct Examination<'a> {
    core: &'a Core,
    ids: &'a [String],
    job: &'a JobHandle,
    rest: &'a [String],
    sel: Selection,
    /// ids this pass has decided, i.e. the honest denominator of anything it says
    pub examined: usize,
}

impl<'a> Examination<'a> {
    pub fn new(core: &'a Core, ids: &'a [String], job: &'a JobHandle) -> Self {
        // Publish the denominator before the first row is looked at. `total` is the
        // selection, so the strip's counter is real from the instant the press happens
        // (`bulk store 0/2000 selected`), and Stop is reachable across the whole pass —
        // which at 100 000 ids is the difference between a job and a two-minute freeze.
        job.set_progress(0, ids.len(), "");
        Self {
            core,
            ids,
            job,
            rest: ids,
            sel: Selection {
                requested: ids.len(),
                ..Default::default()
            },
            examined: 0,
        }
    }

    /// Take one hold. `None` means the whole selection has been examined;
    /// `Some(Err(reason))` means it stopped short, with [`Self::examined`] naming how far
    /// it got; `Some(Ok(()))` is one chunk decided.
    ///
    /// Both checks happen **inside** the hold, in one order: is the vault still open, then
    /// is the run cancelled. That order is what makes the two events nameable.
    /// `lock_core` (`src-tauri/src/lib.rs:320`) and `nuke_core` (`src-tauri/src/lib.rs:827`) need
    /// this same mutex to close the vault, so while a hold is running they cannot act; the instant
    /// they do act is the gap this loop leaves, and the next hold then sees `opened == None` and
    /// says so. A cancelled flag is only read when the vault is open at that same instant, which
    /// means Stop was pressed — the one honest reading available, because `lock_core` calls
    /// `jobs.cancel_all()` *before* it can reach the mutex, so a Lock that is still on its way
    /// shows up as `Stopped` one instant before its close shows up as `VaultClosed`. Nothing is
    /// fetched in either case, which is the part that has to be true.
    pub fn next_hold(&mut self) -> Option<Result<(), Interrupted>> {
        if self.rest.is_empty() {
            return None;
        }
        let n = self.rest.len().min(CLASSIFY_CHUNK.max(1));
        let held = {
            let inner = self.core.inner.lock().unwrap();
            let opened = match inner.opened.as_ref() {
                // The vault is gone: it was locked or nuked between holds. Nothing was
                // half-stored — the examination pulls no bytes — but the selection is not
                // answered either, so `interrupted` carries the examined count and the
                // report carries no buckets.
                None => return Some(Err(Interrupted::VaultClosed)),
                Some(o) => o,
            };
            if self.job.cancelled() {
                return Some(Err(Interrupted::Stopped));
            }
            classify_selection(&opened.conn, &self.rest[..n])
        };
        self.sel.already += held.already;
        self.sel.work.extend(held.work);
        self.sel.refusals.extend(held.refusals);
        self.examined += n;
        self.rest = &self.rest[n..];
        // The strip's real done/total for the examination phase: this is what makes the
        // pass a job the user can watch and stop rather than a silent gap before the run.
        // `current` stays empty on purpose - the examination has no item in hand, and the
        // strip prints label + note + current in one line, so repeating the note there
        // reads as stutter (#5, and the house note in `filter-ui-probe.js`).
        // The jobs ledger has its own mutex and is taken outside the vault hold.
        self.job.set_progress(self.examined, self.ids.len(), "");
        Some(Ok(()))
    }

    /// The buckets this pass decided. Only correct to use when `next_hold` returned
    /// `None`; an interrupted pass must report [`interrupted`] instead, because these
    /// buckets cover part of the selection and would read as the whole answer.
    pub fn finish(self) -> Selection {
        self.sel
    }
}

/// The report for an examination that stopped short of the selection. This is the shape a
/// partial examination has to print: `stored 0 — nothing to store` is a sentence about a
/// selection that was never looked at, and carrying the partial bucket table would present
/// a part of the selection as its answer. So the report counts what it examined, names why
/// it stopped, and reports **no** buckets.
fn interrupted(requested: usize, examined: usize, why: Interrupted) -> BulkStoreReport {
    let remaining = requested.saturating_sub(examined);
    let event = match why {
        Interrupted::Stopped => "stopped",
        Interrupted::VaultClosed => "the vault closed (locked or nuked)",
    };
    let seen = if examined == 0 {
        "no row of the selection was examined".to_string()
    } else {
        format!("{examined} of {requested} selected were examined, and that part is not the selection's answer")
    };
    BulkStoreReport {
        requested,
        applicable: 0,
        stored: 0,
        already: 0,
        refused: 0,
        video_stored: 0,
        picture_stored: 0,
        stopped: true,
        reached: examined,
        remaining,
        reasons: Vec::new(),
        details: Vec::new(),
        details_truncated: false,
        // Nothing was fetched on this path, so no reused store path ever had the
        // chance to hand back a note: an examination that stopped short stores no
        // bytes and leaves no holes to describe.
        notes: Vec::new(),
        notes_truncated: false,
        summary: format!(
            "{event} while examining the selection ({seen}) — nothing was fetched, {remaining} not examined"
        ),
    }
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
    /// every stored item the reused path left a sentence for — bytes in the vault,
    /// and something still missing (no tile, no first frame). Counted whole; only
    /// this list is capped, and `notes_truncated` says when it was.
    pub notes: Vec<StoreNoteRow>,
    pub notes_truncated: bool,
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
        // A stalled source is the realistic failure in a lived-in library, and it is not
        // a refusal: the host never said anything. Named apart so a wall of dead links
        // and a hung host cannot be read as the same problem.
        "timeout" => "host did not answer",
        "cap" => "over the vault cap",
        "notimage" => "not a picture",
        _ => "fetch error",
    }
}

/// Bucket a fetch error into a refusal code, so the tally groups like with like
/// while the per-item detail keeps the real sentence.
///
/// Every pattern matches a sentence one of the reused store paths really emits
/// (`video::store_video`, `ingest::store_picture`/`storable_picture`) — the tests quote
/// them — because a bucket invented from what a failure *felt* like is a guess. The order
/// is deliberate: the specific shapes first, the generic transport words last, and the
/// phrases are distinctive enough that a url inside the sentence cannot trip them (the
/// loose `contains("cap")`/`contains("over")` this replaced would have read a host named
/// `capacity…` as an over-cap refusal, and `contains("download")` swallowed a timeout).
fn runtime_code(err: &str) -> String {
    let e = err.to_ascii_lowercase();
    // First, because nothing else says "we waited and got nothing". Only reachable
    // because `http::timeout_note` puts the words into the sentence: reqwest's own
    // `Display` for a timeout is `error sending request for url (…)`, which reads
    // exactly like a connection failure.
    if e.contains("timed out") {
        "timeout".into()
    } else if e.contains("vault cap") || e.contains("mb limit") {
        // "…over the 512 MB vault cap; keep it as a link (D17)" (video),
        // "…over this app's 96 MB limit for stored pictures…" (picture).
        "cap".into()
    } else if e.contains("not a picture") || e.contains("recognizable") {
        // "that link is video/mp4, not a picture", "was not a recognizable image",
        // "not a recognizable media file".
        "notimage".into()
    } else if e.contains("http")
        || e.contains("no bytes")
        || e.contains("web page")
        || e.contains("refused")
        || e.contains("download failed")
        || e.contains("download interrupted")
    {
        "host".into()
    } else {
        "error".into()
    }
}

/// What one fetch ended as: stored, already had the bytes, or refused with the
/// real reason. Split out so [`run_work`] reads as a decision per item.
///
/// `Stored` and `Already` carry the sentence the reused store path produced, if it
/// produced one: bytes reached the vault, and the item is still not showable in the
/// grid. That is not a refusal, so it travels in its own list rather than this
/// loop's refusal tally ([`StoreNoteRow`]).
enum Outcome {
    Stored(StoredKind, Option<String>),
    Already(Option<String>),
    Refused(String),
    /// #81: the metadata api refused to name the post page's file. Stays a `page`
    /// refusal — the tally and the detail row must say "page, not a file", which
    /// is what the item still is; only the sentence adds what the api answered.
    PageRefused(String),
}

/// Which reused store path put the bytes in the vault — decides whether the item
/// counts as a video or a picture in the run's tallies.
enum StoredKind {
    Video,
    Picture,
}

/// Run the fetch loop over already-classified work, driving one job. Split out of
/// [`store_selected`] so the cancellation boundary and the per-item tallies are
/// testable with a handle the test controls. `job` owns the batch's `done/total`.
///
/// Returns `(stored, video_stored, picture_stored, dedup, refused, notes, stopped,
/// reached)`, where `reached` is the number of items this loop finished a decision
/// on (stored, already, or refused). A cancelled run returns the boundary: items
/// before `reached` were fully decided, item `reached` and after were not — a video
/// aborted mid-stream is all-or-nothing, so it left no half-written row.
pub async fn run_work(
    core: &Core,
    work: &[WorkItem],
    job: &JobHandle,
) -> (
    usize,
    usize,
    usize,
    usize,
    Vec<RefusalRow>,
    Vec<StoreNoteRow>,
    bool,
    usize,
) {
    let (mut stored, mut v_stored, mut p_stored, mut dedup) = (0usize, 0usize, 0usize, 0usize);
    let mut refusals: Vec<RefusalRow> = Vec::new();
    let mut notes: Vec<StoreNoteRow> = Vec::new();
    // The api client for #81 resolutions, built once per run when a page needs
    // it: `reqwest::Client` carries a thread pool, so building it per item would
    // be wasteful, and building it when nothing resolves would be a proxy read
    // for no request.
    let mut api_client: Option<Result<reqwest::Client, String>> = None;
    let total = work.len();
    for (i, w) in work.iter().enumerate() {
        if job.cancelled() {
            return (stored, v_stored, p_stored, dedup, refusals, notes, true, i);
        }
        job.set_progress(i, total, &w.title);
        let outcome = match &w.action {
            // `store_video` reports a first frame it could not extract as a **note**,
            // not an error: the clip is in the vault, only its tile is missing. The
            // Sources button prints that sentence, so the batch has to carry it too.
            Action::Video => match video::store_video(core, &w.id, &job.child()).await {
                Ok(r) => Outcome::Stored(StoredKind::Video, r.note),
                Err(e) => Outcome::Refused(e),
            },
            Action::Picture(url) => {
                // The same fetch the Sources button runs (`ingest::fetch_one`), so a
                // candidate this examination called applicable is stored by code that
                // is not allowed to disagree with the examination about what a
                // candidate is. `already` is the vault having these exact bytes: it is
                // counted as already-local, never as a new store.
                match ingest::fetch_one(core, &w.id, url).await {
                    Ok(r) if r.already => Outcome::Already(r.note),
                    Ok(r) => Outcome::Stored(StoredKind::Picture, r.note),
                    Err(e) => Outcome::Refused(e),
                }
            }
            // #81: one read of the site's own metadata api names this item's file,
            // and that file then goes through the two store paths above — the same
            // doors, the same notes, the same tallies. The read waits on the site's
            // polite lane and carries the vault's proxy and cookie like every other
            // fetch, and it runs **outside** the vault mutex (invariant 41), the way
            // every network step in this app does. One request per page: the card's
            // boundary — no scraping, no mirrors, no second lane.
            Action::Resolve { site, remote_id } => {
                let vault = {
                    let inner = core.inner.lock().unwrap();
                    inner.opened.as_ref().map(|o| {
                        (
                            inner.booru_api_base.clone(),
                            goon_core::db::site_rate_ms(
                                &o.conn,
                                site,
                                ingest::default_rate_ms(site),
                            ),
                        )
                    })
                };
                match vault {
                    // The vault closed between the examination and this item — the
                    // same words every other store path uses for the same event.
                    None => Outcome::Refused("vault is locked".into()),
                    Some((seam, rate)) => {
                        match seam.or_else(|| ingest::booru_api_origin(site)) {
                            // Reachable only if the wired table changed mid-run (it
                            // cannot): say what it is rather than fetch into nothing.
                            None => {
                                Outcome::PageRefused(format!("{site} has no metadata api wired"))
                            }
                            Some(base) => {
                                if !core.queue.reserve(site, rate, || job.cancelled()).await {
                                    Outcome::Refused("stopped".into())
                                } else {
                                    let client = api_client
                                        .get_or_insert_with(|| crate::http::client_for(core, 25));
                                    match client {
                                        Err(e) => Outcome::Refused(e.clone()),
                                        Ok(client) => {
                                            match ingest::post_page_file_url(
                                                client, site, remote_id, &base,
                                            )
                                            .await
                                            {
                                                Err(e) => Outcome::PageRefused(format!(
                                                    "the source is a post page, not a file — \
                                                     the {site} metadata api did not name its \
                                                     file ({e}): add the file's own link under \
                                                     Sources, which this button does store"
                                                )),
                                                Ok(url) => {
                                                    // Remember the link the api just named: the
                                                    // next press decides from the vault's own
                                                    // rows (no second api read, and the store
                                                    // dedup makes the bytes `already`), and the
                                                    // Sources list shows where the bytes came
                                                    // from. `insert_source` is `INSERT OR
                                                    // IGNORE` — one short hold, the shape every
                                                    // store path already takes.
                                                    {
                                                        let inner = core.inner.lock().unwrap();
                                                        if let Some(o) = inner.opened.as_ref() {
                                                            let file_site = ingest::classify(&url)
                                                                .map(|c| c.site)
                                                                .unwrap_or_else(|| site.clone());
                                                            let _ = goon_core::db::insert_source(
                                                                &o.conn, &w.id, &file_site, &url,
                                                                None, None,
                                                            );
                                                        }
                                                    }
                                                    if ingest::media_ext(&url) == Some("video") {
                                                        match video::store_video_url(
                                                            core,
                                                            &w.id,
                                                            &job.child(),
                                                            site,
                                                            &url,
                                                        )
                                                        .await
                                                        {
                                                            Ok(r) => Outcome::Stored(
                                                                StoredKind::Video,
                                                                r.note,
                                                            ),
                                                            Err(e) => Outcome::Refused(e),
                                                        }
                                                    } else {
                                                        match ingest::fetch_one(core, &w.id, &url)
                                                            .await
                                                        {
                                                            Ok(r) if r.already => {
                                                                Outcome::Already(r.note)
                                                            }
                                                            Ok(r) => Outcome::Stored(
                                                                StoredKind::Picture,
                                                                r.note,
                                                            ),
                                                            Err(e) => Outcome::Refused(e),
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        };
        match outcome {
            Outcome::Stored(kind, note) => {
                stored += 1;
                match kind {
                    StoredKind::Video => v_stored += 1,
                    StoredKind::Picture => p_stored += 1,
                }
                if let Some(n) = note {
                    notes.push(StoreNoteRow {
                        id: w.id.clone(),
                        title: w.title.clone(),
                        note: n,
                    });
                }
            }
            Outcome::Already(note) => {
                dedup += 1;
                // The bytes were already there and there is still no tile: the item is
                // counted in `already`, which is true, and the sentence is still the
                // user's, which is why it rides along here as well.
                if let Some(n) = note {
                    notes.push(StoreNoteRow {
                        id: w.id.clone(),
                        title: w.title.clone(),
                        note: n,
                    });
                }
            }
            Outcome::PageRefused(e) => {
                // The api said no, so the item is still the page it was: code `page`,
                // and the reason now carries the api's actual answer instead of a
                // direction the user cannot follow any more.
                refusals.push(RefusalRow {
                    id: w.id.clone(),
                    title: w.title.clone(),
                    code: "page".to_string(),
                    reason: e,
                });
            }
            Outcome::Refused(e) => {
                // A stopped store (video aborts mid-stream on Stop) is the boundary,
                // not a refusal; the bytes it already wrote are all-or-nothing, so
                // nothing half-stored exists.
                if job.cancelled() {
                    return (stored, v_stored, p_stored, dedup, refusals, notes, true, i);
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
    (
        stored, v_stored, p_stored, dedup, refusals, notes, false, total,
    )
}

/// The command behind *Store selected*. The examination comes first and is **a job**:
/// `core.jobs.start("store")` happens before the first hold, so the strip carries the
/// pass with real done/total and a working Stop, and one row is carried into the fetch
/// phase. The measured reason: the pass over 100 000 ids costs tens of seconds in **both**
/// profiles (TESTING item 54), and a window that long with no strip row and no Stop is a
/// job the user cannot reach — D15, and the invariant behind `noteJobStart`.
///
/// A pass that stops short — Stop pressed, or a lock/nuke served in the gap between holds —
/// reports the examined count and fetches nothing. A selection with zero applicable items
/// fetches nothing and never reads as success.
pub async fn store_selected(core: &Core, ids: Vec<String>) -> Result<BulkStoreReport, String> {
    if ids.is_empty() {
        return Err("nothing selected".into());
    }
    // One press, one row, opened **before** any work: the label is the selection's size,
    // because that is all the run knows at this moment, and the note names the phase the
    // views' labels read (`examining the selection first` -> the button says `Examining…`).
    let job = core
        .jobs
        .start("store")
        .ok_or("a bulk store is already running — see the activity strip")?;
    job.set_note(PHASE_EXAMINING);
    let mut exam = Examination::new(core, &ids, &job);
    let mut sel = loop {
        match exam.next_hold() {
            None => break exam.finish(),
            Some(Ok(())) => {}
            Some(Err(why)) => {
                // Nothing was fetched, and the buckets decided so far are a part of the
                // selection, so they are not reported: `interrupted` carries the examined
                // count and the reason instead. `finish` on the row keeps its `cancelled`
                // state, so the strip says stopped, not done.
                if why == Interrupted::VaultClosed && exam.examined == 0 {
                    // The vault was closed before a single row was looked at. That is the
                    // answer every other command gives — `vault is locked`, an error, no
                    // report — because there is nothing to report about an examination that
                    // never happened. A vault that closes **mid-pass** is the other case, and
                    // it gets the interrupted sentence, because there the examined count is
                    // real information.
                    job.finish("vault is locked");
                    return Err("vault is locked".into());
                }
                let report = interrupted(ids.len(), exam.examined, why);
                job.finish(&report.summary);
                return Ok(report);
            }
        }
    };

    // Refusals decided up front, plus any the fetch loop adds below.
    let mut refused_rows: Vec<RefusalRow> = std::mem::take(&mut sel.refusals);
    let applicable = sel.work.len();
    let mut already = sel.already;

    let report = if applicable > 0 {
        // The same row, the second phase: the denominator becomes the work list because the
        // examination is over, and the note is what says so.
        job.set_note(PHASE_STORING);
        let (stored, v_stored, p_stored, dedup, runtime_refused, runtime_notes, stopped, reached) =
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
            runtime_notes,
            stopped,
            reached,
            remaining,
        );
        // The job's own final line, from the same numbers the report carries. A
        // cancelled run keeps `cancelled` set, so the strip says stopped, not done.
        job.finish(&report.summary);
        report
    } else {
        // Zero applicable: nothing is fetched, and this must not read as a success. The
        // examination row still has to be finished, or its Stop button outlives the run.
        let report = finalize(
            sel.requested,
            applicable,
            0,
            0,
            0,
            already,
            refused_rows,
            // No fetch ran, so no store path had a sentence to hand back.
            Vec::new(),
            false,
            0,
            0,
        );
        job.finish(&report.summary);
        report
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
    note_rows: Vec<StoreNoteRow>,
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

    // A missing tile is counted whole and listed capped, exactly like a refusal: a
    // long run is not allowed to lose the holes in the grid quietly, and the summary
    // has to be able to name a number the list did not have to carry.
    let noted = note_rows.len();
    let notes_truncated = noted > DETAIL_CAP;
    let notes: Vec<StoreNoteRow> = note_rows.into_iter().take(DETAIL_CAP).collect();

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
        noted,
        notes_truncated,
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
        notes,
        notes_truncated,
        summary,
    }
}

/// The strip sentence. It states the applicable count, never rounds a refusal into
/// a success, and names the boundary when cancelled. `reasons` is already ordered.
///
/// `truncated` is the **refusal** list's flag, `noted`/`notes_truncated` the note
/// list's: two capped lists, two flags, and the summary states both over the full
/// counts. A zero-applicable run gets no note clause because nothing was fetched —
/// the only path that can produce a note ([`run_work`]) never ran.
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
    noted: usize,
    notes_truncated: bool,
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
    s.push_str(&note_clause(noted, notes_truncated));
    s
}

/// The clause for "the bytes reached the vault and the grid still has a hole" — a
/// picture that would not decode into a tile, a video with no first frame. It says
/// where to read the sentence each item came with, and it always carries the **full**
/// count, so a capped list can never make the number in the strip read small.
fn note_clause(noted: usize, truncated: bool) -> String {
    if noted == 0 {
        return String::new();
    }
    let verb = if noted == 1 { "is" } else { "are" };
    let hint = if truncated {
        format!("details capped at {DETAIL_CAP}; the count is the full set")
    } else {
        "see details".to_string()
    };
    format!("; {noted} {verb} in the vault with no tile ({hint})")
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

    /// EBML magic with a `webm` doctype in the header — the container a booru video
    /// post actually serves. `detect_video_mime` reads the magic, not the suffix
    /// (`media.rs:58-66`), and calls this `video/webm`, which is what makes the
    /// booru video case measurable: the bytes are a real video the store path can
    /// sniff, and it is small enough that a header-only body is honest.
    fn webm_body() -> Vec<u8> {
        let mut b = b"\x1a\x45\xdf\xa3".to_vec();
        b.extend_from_slice(b"webm");
        b.extend_from_slice(&[0u8; 24]);
        b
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

    /// An ISO-BMFF `ftyp` box branding HEIF. `detect_mime` calls it `image/heif`
    /// (`media.rs:36`) and this build cannot make a tile from it
    /// (`media.rs:116-121`, pinned by `media.rs:1293`), which is the whole point: the
    /// bytes are a storable picture and a picture with no decoder, in one fixture.
    fn heif_body() -> Vec<u8> {
        b"\x00\x00\x00\x18ftypheic\0\0\x00\x00heicmif1".to_vec()
    }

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
                    // A second picture, distinct bytes (`tag` 2) so two items cannot
                    // blur into one content-hash dedup inside a case.
                    "/9000003.png" => ("200 OK", "image/png", png_body(2), 0),
                    // HEIF bytes answered for a `.png` name — the #46 shape, where the
                    // type comes from the bytes and not the suffix. `IMAGE_EXTS`
                    // (`ingest.rs:138`) has no `.heic`, so this is the only honest way
                    // to reach the second note arm: `storable_picture` sniffs, not the
                    // url (`ingest.rs:1692-1696`).
                    "/9000004.png" => ("200 OK", "image/png", heif_body(), 0),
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

    /// The sentence a refusal carries, as a plain `String`. The two cases that pin the
    /// `page` wording need bytes to compare, and matching on `Decision` twice is noise.
    fn refusal_sentence(d: &Decision) -> String {
        match d {
            Decision::Refused { code, reason } => {
                assert_eq!(*code, "page", "these cases pin the `page` refusal: {d:?}");
                reason.clone()
            }
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    // ---------- a page that names its file, served on loopback ----------
    //
    // `serve_bulk` above is a **file** host: everything a bulk store can pull by
    // itself. What this section adds is the other half of the card — a source that is
    // a *page*, whose file only the site's own page states — because the `page`
    // refusal's sentence in `classify_item` ("the source is a page or a link, not a
    // file — Re-fetch metadata names its file, then store that file per item") sends the
    // user to Re-fetch metadata, and that claim can only be measured by running Re-fetch
    // over a page. A danbooru-family **post page** is refused with different words — it
    // goes through a metadata api rather than a link — and those are pinned by the two
    // cases at the end of this file; the f95 and e-hentai wording is pinned byte for byte
    // by `refetch_names_the_file_the_page_refusal_sends_the_user_to` and
    // `a_gallery_pages_candidate_stores_because_its_page_names_its_own_art`.
    //
    // Every url here is placeholder-shaped (`9000013`, `9000009`, `aaaaaaaaaa`): the
    // same fake vocabulary `goon-core`'s fixture audit lists in
    // `the_audit_refuses_a_real_shaped_url`, which is what keeps these from naming a
    // real item.

    /// The thread page a `Mode::F95` source points at.
    const F95_THREAD: &str = "http://f95zone.to/threads/some-game.9000013/";

    /// A XenForo thread page: `og:title` plus two post attachments. The second one
    /// is spelled with `data-url` rather than `data-src`, so the list the page names
    /// comes out of both halves of `parse_f95_post_images`' fallback chain.
    const F95_PAGE: &str = r##"<html><head><meta property="og:title" content="Fake Game [v0.3] [renpy] | f95zone"></head>
<body><article class="message-body">
<img src="data:image/svg+xml;charset=utf-8,%3Csvg%3E" data-src="http://attachments.f95zone.to/2026-11-9000015_first.png" class="bbImage lazyload" alt="screenshot">
<img src="data:image/svg+xml;charset=utf-8,%3Csvg%3E" data-url="http://attachments.f95zone.to/2026-11-9000016_second.png" class="bbImage lazyload" alt="screenshot">
</article></body></html>"##;

    /// The attachment host. It answers a **guest** with `403` and the logged-in
    /// cookie with the picture, which is the state the note at `ingest.rs:1609-1613`
    /// tells the user to fix by saving a cookie under Sources.
    const F95_FIRST: &str = "http://attachments.f95zone.to/2026-11-9000015_first.png";
    const F95_SECOND: &str = "http://attachments.f95zone.to/2026-11-9000016_second.png";

    /// An e-hentai gallery page: the name, the page count, and one slideshow link
    /// per page. Deliberately **no cover box** (`eh_cover_tile` finds none), so the
    /// picture this item ends up with can only have come from the first page link (#140).
    const EH_GRID: &str = r##"<html><body><h1 id="gn">Fake Gallery</h1>
<table><tr><td>Length:</td><td class="gdt2">2 pages</td></tr></table>
<div id="gdt"><div class="gdtm"><div><a href="http://e-hentai.org/s/aaaaaaaaaa/9000009-1">1</a></div></div>
<div class="gdtm"><div><a href="http://e-hentai.org/s/aaaaaaaaaa/9000009-2">2</a></div></div></div>
</body></html>"##;

    const EH_GALLERY: &str = "http://e-hentai.org/g/9000009/0123456789/";
    const EH_PAGE_1: &str = "http://e-hentai.org/s/aaaaaaaaaa/9000009-1";
    const EH_PAGE_2: &str = "http://e-hentai.org/s/aaaaaaaaaa/9000009-2";

    /// One slideshow page: the art it shows for that page, and the gallery link
    /// with its key (`eh_gallery_link` reads it back out of this). The same shell is
    /// answered for either page link; the case below never asks for page 2, and that
    /// is one of its assertions, so nothing here has to tell the two pages apart.
    const EH_SHOW: &str = r##"<html><head><title>Fake Gallery page 1</title></head><body>
<div id="i3"><img id="img" src="http://ehgt.org/f/9000009-1.png"></div>
<div id="i5"><a href="http://e-hentai.org/g/9000009/0123456789/">gallery</a> <span>1</span> / <span>2</span></div>
</body></html>"##;

    const EH_ART_1: &str = "http://ehgt.org/f/9000009-1.png";

    // ---------- #140: a gallery that needs the grid's pager ----------
    //
    // Six pages at three links a grid page is two grid pages, so one read of the url the
    // operator pastes names half of them — the `1 - 20` the card was filed as. The second
    // grid page's links carry a **different image key**, which is why the code reads the
    // grid rather than writing `<gid>-N` out of a guess. And it has a cover box on purpose:
    // the thing #140 must not store is exactly what this fixture offers.

    const EH2_GALLERY: &str = "http://e-hentai.org/g/9000010/0123456789/";
    const EH2_GALLERY_PAGE_2: &str = "http://e-hentai.org/g/9000010/0123456789/?page=2";
    const EH2_PAGE_1: &str = "http://e-hentai.org/s/aaaaaaaaaa/9000010-1";
    const EH2_PAGE_2: &str = "http://e-hentai.org/s/aaaaaaaaaa/9000010-2";
    const EH2_PAGE_3: &str = "http://e-hentai.org/s/aaaaaaaaaa/9000010-3";
    const EH2_PAGE_4: &str = "http://e-hentai.org/s/bbbbbbbbbb/9000010-4";
    const EH2_PAGE_5: &str = "http://e-hentai.org/s/bbbbbbbbbb/9000010-5";
    const EH2_PAGE_6: &str = "http://e-hentai.org/s/bbbbbbbbbb/9000010-6";
    const EH2_SHEET: &str = "http://ehgt.org/w/02/546/9000010-aaaaaaaaaa.png";
    const EH2_ART_1: &str = "http://ehgt.org/f/9000010-1.png";
    const EH2_ART_REST: &str = "http://ehgt.org/f/9000010-4.png";

    /// The grid page the pasted url answers: the name, the stated page count, the cover
    /// box, three page links, and the pager link to the rest of the gallery.
    const EH2_GRID_1: &str = r##"<html><body><h1 id="gn">Fake Paged Gallery</h1>
<table><tr><td>Length:</td><td class="gdt2">6 pages</td></tr></table>
<div id="taglist"><a id="ta_artist:fakeartist" href="https://e-hentai.org/tag/artist:fakeartist">artist:fakeartist</a>
<a id="ta_parody:fakeparody" href="https://e-hentai.org/tag/parody:fakeparody">parody:fakeparody</a></div>
<div id="gd1"><div style="width:250px;height:131px;background:transparent url(http://ehgt.org/w/02/546/9000010-aaaaaaaaaa.png) -0px 0 no-repeat"></div></div>
<div id="gdt"><div class="gdtm"><div><a href="http://e-hentai.org/s/aaaaaaaaaa/9000010-1">1</a></div></div>
<div class="gdtm"><div><a href="http://e-hentai.org/s/aaaaaaaaaa/9000010-2">2</a></div></div>
<div class="gdtm"><div><a href="http://e-hentai.org/s/aaaaaaaaaa/9000010-3">3</a></div></div></div>
<div class="gpc"><a href="http://e-hentai.org/g/9000010/0123456789/?page=2">2</a></div>
</body></html>"##;

    /// The second grid page, which the code only ever sees if it follows the pager. Its
    /// links carry their own keys, which no reader could know without asking.
    const EH2_GRID_2: &str = r##"<html><body><h1 id="gn">Fake Paged Gallery</h1>
<table><tr><td>Length:</td><td class="gdt2">6 pages</td></tr></table>
<div id="gdt"><div class="gdtm"><div><a href="http://e-hentai.org/s/bbbbbbbbbb/9000010-4">4</a></div></div>
<div class="gdtm"><div><a href="http://e-hentai.org/s/bbbbbbbbbb/9000010-5">5</a></div></div>
<div class="gdtm"><div><a href="http://e-hentai.org/s/bbbbbbbbbb/9000010-6">6</a></div></div></div>
<div class="gpc"><a href="http://e-hentai.org/g/9000010/0123456789/?page=1">1</a></div>
</body></html>"##;

    /// Page 1's slideshow page: the full-size art it shows, and the gallery link with its
    /// key. The count in `i5` is what the report sentence carries.
    const EH2_SHOW_1: &str = r##"<html><head><title>Fake Paged Gallery page 1</title></head><body>
<div id="i3"><img id="img" src="http://ehgt.org/f/9000010-1.png"></div>
<div id="i5"><a href="http://e-hentai.org/g/9000010/0123456789/">gallery</a> <span>1</span> / <span>6</span></div>
</body></html>"##;

    /// Any other page's slideshow shell. It names different art bytes, so a clip that
    /// stored the wrong page could not pass as having stored page 1.
    const EH2_SHOW_REST: &str = r##"<html><head><title>Fake Paged Gallery page 4</title></head><body>
<div id="i3"><img id="img" src="http://ehgt.org/f/9000010-4.png"></div>
<div id="i5"><a href="http://e-hentai.org/g/9000010/0123456789/">gallery</a> <span>4</span> / <span>6</span></div>
</body></html>"##;

    // ---------- a danbooru-family post page (the shape a booru bookmark is) ----------
    //
    // A post **page** url, the way a user pastes it: `classify` routes it to
    // `Mode::BooruId` (`ingest.rs:274-280` for rule34, `ingest.rs:293-299` for e621), so
    // the site's metadata api answers for it and the page itself is never fetched.
    const R34_PAGE: &str = "https://rule34.xxx/index.php?page=post&s=view&id=9000004";

    /// That same post's **file** link, on the file host rather than the page host,
    /// spelled `http://` for one reason and no other: it is a plain-HTTP target,
    /// and a plain HTTP forward proxy — the app's own `proxy_url` mechanism, what
    /// `point_at_host` wires in (`bulkstore.rs` below) — can serve plain-HTTP
    /// targets and nothing else; an `https` target becomes a `CONNECT` tunnel the
    /// fixture does not implement. The **production** metadata api is exactly such
    /// an `https` target (`booru_api_paths` builds `https://rule34.xxx/public/index.php?…`),
    /// so a real press still reaches the fixture only as a tunnel — measured by
    /// `a_booru_post_page_press_asks_the_metadata_api_and_refuses_with_what_it_answers`.
    /// What #81 adds is the test seam (`Inner::booru_api_base`, never set in
    /// production): a plain-HTTP api origin the `API_BASE` routes below answer for
    /// real, which is how the resolution path is finally measured offline. The
    /// real host refuses that api for its own reason — `403` with
    /// `cf-mitigated: challenge` to both client identities this app has, measured
    /// 2026-11-14 and recorded at `ingest.rs:605-610`.
    const R34_FILE_VIDEO: &str = "http://images.rule34.xxx/9000006.webm";

    // ---------- #81: the api answer itself, through the test seam ----------
    //
    // `Inner::booru_api_base` is `None` in every real run, which keeps the api on
    // its `https` origin. A test sets it to `API_BASE`, and the same
    // `booru_api_paths` the production readers use then builds a plain-HTTP url
    // this proxy answers like any other target here. The bodies below are the
    // json shapes the real hosts answer — the dapi family's `posts` array with
    // `file_url`, e621's `post.file.url` — and every id is placeholder-shaped
    // (`9000004`… `9000099`), the same fake vocabulary that keeps this file from
    // naming a real item.
    const API_BASE: &str = "http://api.rule34.test";
    const R34_API_VIDEO: &str =
        "http://api.rule34.test/public/index.php?page=dapi&s=post&q=index&json=1&id=9000004";
    const R34_API_PIC: &str =
        "http://api.rule34.test/public/index.php?page=dapi&s=post&q=index&json=1&id=9000005";
    const R34_API_GONE: &str =
        "http://api.rule34.test/public/index.php?page=dapi&s=post&q=index&json=1&id=9000099";
    const R34_API_JUNK: &str =
        "http://api.rule34.test/public/index.php?page=dapi&s=post&q=index&json=1&id=9000098";
    const E621_API_PIC: &str = "http://api.rule34.test/posts/9000008.json";
    const R34_JSON_VIDEO: &str = "{\"@attributes\":{\"limit\":\"1\"},\"posts\":[{\"id\":9000004,\
         \"file_url\":\"http://images.rule34.xxx/9000006.webm\",\"tags\":\"placeholder_tag\"}]}";
    const R34_JSON_PIC: &str = "{\"posts\":[{\"id\":9000005,\
         \"file_url\":\"http://images.rule34.xxx/9000005.png\",\"tags\":\"placeholder_tag\"}]}";
    const R34_JSON_GONE: &str = "{\"@attributes\":{\"count\":\"0\"},\"posts\":[]}";
    const E621_JSON_PIC: &str = "{\"post\":{\"id\":9000008,\
         \"file\":{\"url\":\"http://images.e621.test/9000008.png\"},\"tags\":{\"general\":[\"placeholder_tag\"]}}}";
    const R34_FILE_PIC: &str = "http://images.rule34.xxx/9000005.png";
    const E621_FILE_PIC: &str = "http://images.e621.test/9000008.png";
    const R34_PIC_PAGE: &str = "https://rule34.xxx/index.php?page=post&s=view&id=9000005";
    const R34_GONE_PAGE: &str = "https://rule34.xxx/index.php?page=post&s=view&id=9000099";
    const R34_JUNK_PAGE: &str = "https://rule34.xxx/index.php?page=post&s=view&id=9000098";
    const E621_PIC_PAGE: &str = "https://e621.net/posts/9000008";

    /// One loopback HTTP server, wired in as the vault's own `proxy_url`.
    ///
    /// Why a proxy rather than a plain `http://127.0.0.1:<port>` url: `ingest::classify`
    /// chooses the adapter from the **host**, and every adapter that reads a *page*
    /// (`Mode::F95`, `Mode::Ehentai`) belongs to a real host name — a loopback url
    /// classifies as `DirectMedia` or nothing. An HTTP proxy is handed the whole
    /// target url in its request line, so the adapter runs for real while every
    /// socket stays on 127.0.0.1: no DNS, no real host, nothing new to build. It is
    /// also the app's own mechanism (`meta.proxy_url`, read by `http::build_client`
    /// for every client this crate makes), and
    /// `http::wiring_tests::vault_proxy_is_applied_to_clients` is the test that
    /// already pins that route with no network.
    struct PageHost {
        proxy: String,
        /// every target url this fixture was asked for, in the order it was asked
        asked: Arc<std::sync::Mutex<Vec<String>>>,
        _server: std::thread::JoinHandle<()>,
    }

    fn serve_pages() -> PageHost {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback port");
        let port = listener.local_addr().unwrap().port();
        let asked: Arc<std::sync::Mutex<Vec<String>>> = Arc::new(std::sync::Mutex::new(Vec::new()));
        let asked2 = asked.clone();
        let server = std::thread::spawn(move || {
            for incoming in listener.incoming() {
                let Ok(mut stream) = incoming else { break };
                let mut buf = [0u8; 4096];
                let n = match stream.read(&mut buf) {
                    Ok(n) if n > 0 => n,
                    _ => continue,
                };
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                // A proxied request line names the whole target, not just a path.
                let target = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let member = head.to_ascii_lowercase().contains("cookie:");
                asked2.lock().unwrap().push(target.clone());
                let (status, ctype, body) = match target.as_str() {
                    F95_THREAD => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        F95_PAGE.as_bytes().to_vec(),
                    ),
                    F95_FIRST | F95_SECOND => {
                        if member {
                            ("200 OK", "image/png", png_body(15))
                        } else {
                            ("403 Forbidden", "text/plain", b"members only".to_vec())
                        }
                    }
                    EH_GALLERY => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        EH_GRID.as_bytes().to_vec(),
                    ),
                    EH_PAGE_1 | EH_PAGE_2 => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        EH_SHOW.as_bytes().to_vec(),
                    ),
                    EH_ART_1 => ("200 OK", "image/png", png_body(16)),
                    // #140: the paged gallery. The grid's second page answers only when
                    // asked with its pager number, and the cover sheet is answered too, so
                    // a clip that still fetched it would be caught by the request log.
                    EH2_GALLERY => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        EH2_GRID_1.as_bytes().to_vec(),
                    ),
                    EH2_GALLERY_PAGE_2 => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        EH2_GRID_2.as_bytes().to_vec(),
                    ),
                    EH2_PAGE_1 => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        EH2_SHOW_1.as_bytes().to_vec(),
                    ),
                    EH2_PAGE_2 | EH2_PAGE_3 | EH2_PAGE_4 | EH2_PAGE_5 | EH2_PAGE_6 => (
                        "200 OK",
                        "text/html; charset=utf-8",
                        EH2_SHOW_REST.as_bytes().to_vec(),
                    ),
                    EH2_SHEET => ("200 OK", "image/png", png_body(20)),
                    EH2_ART_1 => ("200 OK", "image/png", png_body(21)),
                    EH2_ART_REST => ("200 OK", "image/png", png_body(22)),
                    // The booru file urls: plain-HTTP targets, so the proxy serves
                    // them like any other file here.
                    R34_FILE_VIDEO => ("200 OK", "video/webm", webm_body()),
                    R34_FILE_PIC => ("200 OK", "image/png", png_body(17)),
                    E621_FILE_PIC => ("200 OK", "image/png", png_body(18)),
                    // #81: the api reads, answered for the plain-HTTP seam origin
                    // only (`API_BASE` / `point_at_api`) — production keeps its
                    // `https` origin and reaches this fixture as a CONNECT tunnel.
                    R34_API_VIDEO => (
                        "200 OK",
                        "application/json",
                        R34_JSON_VIDEO.as_bytes().to_vec(),
                    ),
                    R34_API_PIC => (
                        "200 OK",
                        "application/json",
                        R34_JSON_PIC.as_bytes().to_vec(),
                    ),
                    R34_API_GONE => (
                        "200 OK",
                        "application/json",
                        R34_JSON_GONE.as_bytes().to_vec(),
                    ),
                    R34_API_JUNK => (
                        "200 OK",
                        "application/json",
                        b"this was never json".to_vec(),
                    ),
                    E621_API_PIC => (
                        "200 OK",
                        "application/json",
                        E621_JSON_PIC.as_bytes().to_vec(),
                    ),
                    _ => ("404 Not Found", "text/plain", b"nothing here".to_vec()),
                };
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
        PageHost {
            proxy: format!("http://127.0.0.1:{port}"),
            asked,
            _server: server,
        }
    }

    /// Point this scratch vault at the fixture, through the same meta key the
    /// app's proxy setting writes — so the enrich path and the store paths share
    /// one route, exactly as they do for a user behind a real proxy.
    fn point_at_host(conn: &Connection, host: &PageHost) {
        db::set_meta(conn, "proxy_url", Some(&host.proxy)).unwrap();
    }

    /// Point the #81 seam at the fixture's plain-HTTP api origin. Production never
    /// sets this field (`Inner::booru_api_base`), so this is the only door through
    /// which the api read can run offline.
    fn point_at_api(core: &Core) {
        core.inner.lock().unwrap().booru_api_base = Some(API_BASE.to_string());
    }

    /// What the fixture was asked for, one entry per request, in order. Read off the
    /// socket, not out of the code: "it named the file" and "it fetched the file"
    /// have to be two different measurements.
    fn asked(host: &PageHost) -> Vec<String> {
        host.asked.lock().unwrap().clone()
    }

    /// The door the `page` sentence names. `re_enrich_items` (`src-tauri/src/lib.rs:2252`) calls
    /// `ingest::reenrich_item` per item, which is exactly what this does.
    async fn refetch(core: &Core, id: &str) -> ingest::EnrichReport {
        let job = core
            .jobs
            .start("enrich")
            .expect("no other enrich job is running in this scratch core");
        let report = ingest::reenrich_item(core, id, &job)
            .await
            .expect("the re-fetch reached the fixture");
        job.finish("done");
        report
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

    // ---------- the two states chunking created (#73) ----------
    //
    // A hold is now ~100 ids, not the whole selection, so the gaps between holds are where
    // everything else in the app gets to happen: the user's Stop, and `lock_core` /
    // `nuke_core` taking the same mutex to close the vault. Both are new states — before
    // chunking, a pass held the mutex start to finish and neither could be served until it
    // was over — so both are pinned here, and both are pinned as **reports**, because the
    // sentence a stopped examination must never print is `stored 0 — nothing to store`, a
    // sentence about a selection that was examined.

    /// A selection big enough to span several holds, every row applicable, so a pass that
    /// stopped early can never be confused with a pass that found nothing to do.
    fn mid_pass_set(core: &Core, tag: &str, holds: usize) -> Vec<String> {
        let ids: Vec<String> = (0..(CLASSIFY_CHUNK * holds))
            .map(|i| format!("{tag}-{i:05}"))
            .collect();
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        for (i, id) in ids.iter().enumerate() {
            mk(
                conn,
                id,
                &format!("Bulk Mid {i}"),
                &[("cdn", &format!("https://cdn.invalid/9{i:05}.mp4"))],
                &[],
            );
        }
        drop(inner);
        ids
    }

    /// Drives an examination exactly the way the command does, to the end. Used only by
    /// tests that compare *answers*; the tests below drive it hold by hold so they can
    /// stop it in the middle.
    fn drive_to_end(core: &Core, ids: &[String]) -> Selection {
        let job = core.jobs.start("store").expect("the store lane is free");
        let mut exam = Examination::new(core, ids, &job);
        loop {
            match exam.next_hold() {
                None => {
                    job.finish("examined");
                    return exam.finish();
                }
                Some(Ok(())) => {}
                Some(Err(why)) => {
                    job.finish("stopped");
                    panic!(
                        "the examination stopped on {why:?} at {}/{}",
                        exam.examined,
                        ids.len()
                    );
                }
            }
        }
    }

    /// Chunk 1: the vault closes in the gap between holds — the Lock/Nuke case. `opened =
    /// None` is exactly what `lock_core` does to the shared state under this same mutex
    /// (`src-tauri/src/lib.rs:320-327`), and the house test for the same race drives it the same way
    /// (`ingest::tests::clip_gives_up_when_the_vault_locks_while_it_waits`, `ingest.rs:4019`).
    /// The report has to say the selection was **not** examined, name how far the pass
    #[test]
    fn a_vault_that_closes_between_holds_reports_the_selection_as_not_examined() {
        let (core, tmp) = crate::scratch_core("bulk-midlock", true);
        let ids = mid_pass_set(&core, "bmid", 5);
        let job = core.jobs.start("store").expect("the store lane is free");
        let mut exam = Examination::new(&core, &ids, &job);
        assert!(matches!(exam.next_hold(), Some(Ok(()))));
        assert!(matches!(exam.next_hold(), Some(Ok(()))));
        let looked = exam.examined;
        assert_eq!(looked, CLASSIFY_CHUNK * 2, "two holds, then the lock");

        // The lock lands.
        core.inner.lock().unwrap().opened = None;

        let stop = exam.next_hold();
        assert!(
            matches!(stop, Some(Err(Interrupted::VaultClosed))),
            "a closed vault has to be named, not classified as an empty selection: {stop:?}"
        );
        // The buckets this pass decided are a **part** of the selection: they cover `looked`
        // rows out of `ids.len()`. Handing them back would present part of the selection as
        // its answer, which is why the interrupted report carries none of them.
        let partial = exam.finish();
        assert_eq!(
            partial.work.len() + partial.already + partial.refusals.len(),
            looked,
            "the partial table covers only the holds that ran"
        );
        assert!(partial.work.len() < ids.len());

        let report = interrupted(ids.len(), looked, Interrupted::VaultClosed);
        assert!(
            report.stopped,
            "an interrupted examination is not a completed run"
        );
        assert_eq!(report.requested, ids.len());
        assert_eq!(
            report.applicable, 0,
            "no applicable count from a partial pass"
        );
        assert_eq!(report.stored, 0);
        assert_eq!(
            report.already, 0,
            "the partial `already` count is not reported"
        );
        assert_eq!(
            report.refused, 0,
            "the partial refusal count is not reported"
        );
        assert!(report.reasons.is_empty(), "no partial tally");
        assert!(report.details.is_empty(), "no partial detail list");
        assert_eq!(report.reached, looked);
        assert_eq!(report.remaining, ids.len() - looked);
        assert!(
            !report.summary.contains("nothing to store"),
            "a selection that was never examined must not be reported as an empty one: {}",
            report.summary
        );
        assert!(
            !report.summary.contains("stored"),
            "no storing is claimed by a pass that fetched nothing: {}",
            report.summary
        );
        assert!(
            report.summary.contains("vault closed"),
            "{}",
            report.summary
        );
        assert!(
            report
                .summary
                .contains(&format!("{looked} of {} selected", ids.len())),
            "the sentence names how far the pass actually got: {}",
            report.summary
        );
        assert!(
            report
                .summary
                .contains(&format!("{} not examined", ids.len() - looked)),
            "and how far it did not: {}",
            report.summary
        );
        job.finish(&report.summary);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Chunk 1, the other half: Stop pressed in the gap between holds, vault still open.
    /// Same report shape, different named event — the operator's next move differs ("try
    /// again" versus "unlock first"), so the two sentences are not interchangeable.
    #[test]
    fn a_stop_during_the_examination_names_the_rows_it_had_examined() {
        let (core, tmp) = crate::scratch_core("bulk-midstop", true);
        let ids = mid_pass_set(&core, "bmsp", 5);
        let job = core.jobs.start("store").expect("the store lane is free");
        let mut exam = Examination::new(&core, &ids, &job);
        assert!(matches!(exam.next_hold(), Some(Ok(()))));
        assert!(matches!(exam.next_hold(), Some(Ok(()))));
        let looked = exam.examined;

        job.cancel();
        let stop = exam.next_hold();
        assert!(
            matches!(stop, Some(Err(Interrupted::Stopped))),
            "the vault is open, so a cancelled flag is a Stop and has to read as one: {stop:?}"
        );
        assert!(
            core.inner.lock().unwrap().opened.is_some(),
            "Stop does not close the vault — that is what distinguishes the two events"
        );

        let report = interrupted(ids.len(), looked, Interrupted::Stopped);
        assert!(report.stopped);
        assert_eq!(report.applicable, 0);
        assert!(report.reasons.is_empty() && report.details.is_empty());
        assert_eq!(report.reached, looked);
        assert_eq!(report.remaining, ids.len() - looked);
        assert!(
            report.summary.starts_with("stopped while examining"),
            "{}",
            report.summary
        );
        assert!(
            !report.summary.contains("nothing to store"),
            "{}",
            report.summary
        );
        assert!(
            report
                .summary
                .contains(&format!("{looked} of {} selected", ids.len())),
            "{}",
            report.summary
        );
        job.finish(&report.summary);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The same two states through the **command**, not just the loop: a Nuke/Lock served
    /// while the examination is running has to stop the run before a byte is fetched, name
    /// itself in the report, and finish its strip row so no Stop button outlives it. The
    /// closer waits on the strip's own counter rather than a sleep, so the lock lands
    /// mid-pass by construction.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_lock_served_during_the_examination_stops_the_run_before_any_fetch() {
        let (core, tmp) = crate::scratch_core("bulk-lockcmd", true);
        let ids = mid_pass_set(&core, "blk", 20);
        let closer = {
            let core2 = core.clone();
            tokio::spawn(async move {
                // Wait until the examination is really under way, reading the strip's own
                // numbers, then do what lock_core does to the shared state.
                let mut seen = None;
                for _ in 0..4000 {
                    let row = core2
                        .jobs
                        .snapshot()
                        .into_iter()
                        .rev()
                        .find(|j| j.kind == "store" && !j.finished);
                    if let Some(j) = row {
                        if j.done > 0 {
                            seen = Some((j.done, j.total, j.note));
                            break;
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(5)).await;
                }
                core2.inner.lock().unwrap().opened = None;
                seen.expect("the examination never reached the strip")
            })
        };
        let report = store_selected(&core, ids.clone()).await.unwrap();
        let (done, total, note) = closer.await.unwrap();

        // #60 took the row's `label` ("20 selected") out of the wire — nothing drew it.
        // The count a person reads is the denominator printed here, `store {done}/{total}`.
        assert_eq!(
            total,
            ids.len(),
            "the strip's denominator during the examination is the selection, not a page"
        );
        assert!(
            done > 0 && done < ids.len(),
            "caught mid-pass: {done}/{total}"
        );
        assert_eq!(note, PHASE_EXAMINING, "{note}");

        assert!(report.stopped, "{:?}", report.summary);
        assert_eq!(report.stored, 0, "a partial examination fetches nothing");
        assert_eq!(
            report.applicable, 0,
            "and does not report a partial bucket table"
        );
        assert!(report.reasons.is_empty() && report.details.is_empty());
        assert_eq!(report.reached + report.remaining, ids.len());
        assert!(
            !report.summary.contains("nothing to store"),
            "the sentence a partial examination must never print: {}",
            report.summary
        );
        let row = core
            .jobs
            .snapshot()
            .into_iter()
            .rev()
            .find(|j| j.kind == "store")
            .expect("the run had a strip row");
        assert!(row.finished, "no Stop button may outlive the run");
        assert_eq!(
            row.note, report.summary,
            "the strip says what the report says"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The 77-second window before the job existed, closed: the row is on the strip
    /// **before** the first hold takes the mutex, so a run the user cannot reach a Stop
    /// button for no longer exists. The proof is the mutex itself — a holder thread holds
    /// it, so the examination cannot have looked at a single row, and the strip already
    /// carries the run with the selection as its denominator.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_examination_reaches_the_strip_before_it_has_examined_anything() {
        let (core, tmp) = crate::scratch_core("bulk-strip", true);
        // No source links: the run ends when the examination does, so the case that pins
        // the strip cannot accidentally fetch anything either.
        let ids: Vec<String> = (0..CLASSIFY_CHUNK * 3)
            .map(|i| format!("bstr-{i:05}"))
            .collect();
        let want = ids.len();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            for (i, id) in ids.iter().enumerate() {
                mk(conn, id, &format!("Bulk Strip {i}"), &[], &[]);
            }
        }

        // Take the vault mutex *before* the run starts. `next_hold` needs it, so the
        // examination cannot pass its first hold until this releases. It is held on its own
        // thread, not across the awaits below: a std `MutexGuard` carried over an `await` is
        // what `await_holding_lock` warns about, and nothing here needs the guard — only that
        // somebody else owns the mutex while the strip is read.
        let (held_tx, held_rx) = std::sync::mpsc::channel::<()>();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let holder = {
            let inner = Arc::clone(&core.inner);
            std::thread::spawn(move || {
                let guard = inner.lock().unwrap();
                held_tx.send(()).ok();
                // Parked here with the mutex still held; the guard drops when the test drops
                // the sender below (or when the thread unwinds on a panic).
                let _ = release_rx.recv();
                drop(guard);
            })
        };
        // The holder has to own the mutex *before* the run is spawned, or the examination
        // slips past its first hold and the reading below means nothing. Ask it; do not sleep.
        held_rx
            .recv()
            .expect("the vault mutex holder died before taking the lock");
        let run = {
            let core2 = core.clone();
            tokio::spawn(async move { store_selected(&core2, ids).await })
        };
        // `total` is what says the examination has published its denominator. Polling for
        // that rather than for "a row exists" matters: the row appears the instant the press
        // is accepted, and the assertion below is about the counter the user reads.
        let row = {
            let mut seen = None;
            for _ in 0..4_000 {
                if let Some(j) = core.jobs.snapshot().into_iter().find(|j| j.kind == "store") {
                    seen = Some(j.clone());
                    if j.total > 0 {
                        break;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            seen.expect("the examination never put a row on the strip")
        };
        // Measured while the pass is still blocked on its first hold: a row that exists
        // with nothing examined yet. This is the whole point of starting the job first.
        assert!(!row.finished, "the run is on the strip, unfinished");
        assert_eq!(row.done, 0, "and it has not examined a single row yet");
        // #60: the row used to carry `label` = "600 selected" beside these numbers, and
        // nothing drew it. The denominator is the carrier of that count: the strip
        // prints `store 0/600`, so the selection's size is still on screen.
        assert_eq!(row.total, want, "{:?}", row.total);
        assert_eq!(row.note, PHASE_EXAMINING, "{row:?}");
        assert_eq!(row.current, "", "{row:?}");
        // Let the pass through, and wait for the holder to finish so the mutex is genuinely
        // free before the run's own report is checked.
        drop(release_tx);
        holder.join().ok();

        let report = run.await.unwrap().unwrap();
        assert_eq!(report.applicable, 0);
        assert_eq!(report.refused, want, "the whole selection was examined");
        assert!(
            !report.stopped,
            "the vault stayed open, so this is a completed pass"
        );
        assert!(
            report.summary.starts_with("nothing to store"),
            "a fully examined selection with nothing applicable *is* allowed to say it: {}",
            report.summary
        );
        let row = core
            .jobs
            .snapshot()
            .into_iter()
            .rev()
            .find(|j| j.kind == "store")
            .unwrap();
        assert!(row.finished, "the row the examination started is finished");
        assert_eq!(row.note, report.summary);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The same window from the other side: pressing *Store selected* while the vault is
    /// closed is answered the way every other command answers it — `vault is locked`, an
    /// error, not a report — and the row the press opened is finished, so the strip does not
    /// invite a Stop for work that never started. Reserved for the vault that is **already**
    /// closed; the one that closes mid-pass keeps the examined count instead.
    #[tokio::test]
    async fn a_press_while_the_vault_is_locked_is_refused_by_name() {
        let (core, tmp) = crate::scratch_core("bulk-locked", true);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            mk(
                conn,
                "blk-lock",
                "Bulk Locked",
                &[("cdn", "https://cdn.invalid/9000001.mp4")],
                &[],
            );
        }
        core.inner.lock().unwrap().opened = None;
        let e = store_selected(&core, vec!["blk-lock".into()])
            .await
            .expect_err("a closed vault is refused, not reported as an empty selection");
        assert_eq!(e, "vault is locked", "{e}");
        let row = core
            .jobs
            .snapshot()
            .into_iter()
            .rev()
            .find(|j| j.kind == "store")
            .expect("the press had a row to say it in");
        assert!(row.finished, "no Stop button for a run that never started");
        assert_eq!(row.note, "vault is locked", "{row:?}");
        assert_eq!(row.done, 0, "nothing was examined");
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Chunking bounds the mutex hold, so it must not change the **answer**. 250 ids is
    /// more than two holds at `CLASSIFY_CHUNK`, and the mixed buckets (already /
    /// applicable / refused) have to come back identical to the single-hold pass in content
    /// and in order: every id still gets the same `('full','video')` read the grid badge
    /// uses, which is the promise invariant 41 makes about the predicate.
    #[test]
    fn the_chunked_classification_answers_the_same_as_one_hold() {
        let (core, tmp) = crate::scratch_core("bulk-chunk", true);
        let ids: Vec<String> = (0..250).map(|i| format!("bchk-{i:03}")).collect();
        // Read on the fixture rather than on literals: the case only means anything if it
        // spans more than one hold, and the number that decides that is the id list.
        assert!(
            ids.len() > CLASSIFY_CHUNK * 2,
            "this fixture has to span more than two holds to mean anything"
        );
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            for (i, id) in ids.iter().enumerate() {
                if i % 3 == 0 && i % 5 != 4 {
                    // no source at all: refused `nosrc`
                    mk(conn, id, &format!("Bulk Chunk {i}"), &[], &[]);
                } else {
                    mk(
                        conn,
                        id,
                        &format!("Bulk Chunk {i}"),
                        &[("cdn", &format!("https://cdn.invalid/900{i:04}.mp4"))],
                        &[],
                    );
                }
                if i % 5 == 4 {
                    // every fifth row is already in the vault, whatever its source says
                    conn.execute(
                        "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
                         VALUES (?1, 'full', ?2, 'image/png', ?3, 40)",
                        params![id, format!("bchkhash-{id}"), png_body((i % 251) as u8)],
                    )
                    .unwrap();
                }
            }
        }

        // the reference: one hold over the whole set, the shape that measured tens of
        // seconds at 100 k rows and is the reason the command was changed.
        let one_shot = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            classify_selection(conn, &ids)
        };
        // the shape the command runs now: the same pass in holds of `CLASSIFY_CHUNK`.
        let chunked = drive_to_end(&core, &ids);

        let shape = |s: &Selection| {
            (
                s.requested,
                s.already,
                s.work.len(),
                s.refusals.len(),
                s.work.iter().map(|w| w.id.clone()).collect::<Vec<_>>(),
                s.refusals
                    .iter()
                    .map(|r| (r.id.clone(), r.code.clone()))
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            shape(&chunked),
            shape(&one_shot),
            "the chunked pass decided the same rows, in the same order"
        );
        assert_eq!(one_shot.requested, 250);
        assert!(
            one_shot.already > 0 && !one_shot.work.is_empty() && !one_shot.refusals.is_empty(),
            "the fixture must exercise all three buckets, got {:?} already / {:?} work / {:?} refused",
            one_shot.already,
            one_shot.work.len(),
            one_shot.refusals.len()
        );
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
        let report = finalize(
            125,
            0,
            0,
            0,
            0,
            0,
            sel.refusals.clone(),
            Vec::new(),
            false,
            0,
            0,
        );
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
            // nothing was fetched here, so there is no note clause either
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
        let s = build_summary(10, 8, 2, 1, 0, &[], true, 3, 5, false, 0, false);
        assert!(s.contains("stored 2"));
        assert!(s.contains("stopped after 3 of 8 to store"));
        assert!(s.contains("5 not attempted"));
        assert!(s.contains("(10 selected)"));
    }

    /// The strip sentence when the bytes arrived and the tile did not. Pinned here as
    /// well as in the fetch case below, because the strip prints this string and the
    /// sentence must not read `stored 2` about two cards the grid still cannot show.
    #[test]
    fn a_stored_item_with_no_tile_is_named_in_the_strip_sentence() {
        let one = build_summary(4, 3, 1, 1, 0, &[], false, 3, 0, false, 1, false);
        assert_eq!(
            one,
            "stored 1, skipped 1: 1 already in vault (3 to store of 4 selected); \
             1 is in the vault with no tile (see details)"
        );
        // Plural, and the count is the **full** set even when the list was capped:
        // the strip may not understate a hole because a detail list was trimmed.
        let many = build_summary(200, 200, 150, 0, 0, &[], false, 200, 0, false, 150, true);
        assert!(many.ends_with(
            "; 150 are in the vault with no tile (details capped at 100; \
             the count is the full set)"
        ));
        // No notes, no clause: the sentences the earlier cases pin stay byte-for-byte
        // what they were, which is what the probe's recorded strip text depends on.
        let clean = build_summary(4, 2, 2, 0, 0, &[], false, 2, 0, false, 0, false);
        assert_eq!(clean, "stored 2 (2 to store of 4 selected)");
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
        // A **stall** gets its own bucket — but only because `http::timeout_note` puts
        // the words there. The shape immediately below is the same failure with the
        // marker missing (reqwest's `Display` for a timeout says only this), and it
        // buckets `host`: that is the dishonesty, and it is why the naming happens where
        // the error is made, not in this function. Measured live, sentence quoted in
        // TESTING item 54 (`a_stalled_host_is_named_a_timeout_not_a_refusal`).
        assert_eq!(
            runtime_code(
                "download timed out: error sending request for url (http://127.0.0.1:9/stall.png)"
            ),
            "timeout"
        );
        assert_eq!(
            runtime_code("download timed out part-way: error decoding response body"),
            "timeout"
        );
        assert_eq!(
            runtime_code("download failed: error sending request for url (http://127.0.0.1:9/stall.png)"),
            "host",
            "with no timeout marker there is nothing to name it by — so the marker is emitted at the source"
        );
        assert_eq!(reason_label("timeout"), "host did not answer");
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
        // A note row alongside them, to pin the separation: the tally and `refused`
        // count only the three refusals, and the note keeps its own list and count.
        let notes = vec![StoreNoteRow {
            id: "d".into(),
            title: "D".into(),
            note: "stored as image/png; the picture would not decode into a tile".into(),
        }];
        let report = finalize(4, 4, 1, 0, 0, 0, rows, notes, false, 4, 0);
        assert_eq!(report.refused, 3);
        assert_eq!(report.notes.len(), 1);
        assert_eq!(report.notes[0].title, "D");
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
        assert!(
            report.summary.contains("1 is in the vault with no tile"),
            "the note is counted in the strip sentence, not only in the list"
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
        // applicable, no byte is fetched, and the sentence is not a success. The
        // examination **is** a job (#73), so the rerun opens a row of its own: a second row
        // is not a second run of work, and what has to be true is that both rows finished,
        // each carries its own run's sentence, and the host was not asked again.
        let again = store_selected(&core, vec!["b-vid".into(), "b-pic".into()])
            .await
            .unwrap();
        assert_eq!(again.applicable, 0);
        assert_eq!(again.already, 2);
        assert_eq!(again.stored, 0);
        assert!(!again.stopped, "the whole selection was examined again");
        assert!(again.summary.starts_with("nothing to store"));
        assert_eq!(
            lb.requests.load(Ordering::SeqCst),
            2,
            "the rerun fetched nothing again"
        );
        let jobs = core.jobs.snapshot();
        let store: Vec<_> = jobs.iter().filter(|j| j.kind == "store").collect();
        assert_eq!(store.len(), 2, "one row per press");
        assert!(
            store.iter().all(|j| j.finished),
            "no Stop button may outlive a finished run"
        );
        assert_eq!(
            store[0].note, report.summary,
            "the first run's row keeps its own sentence"
        );
        assert_eq!(
            store[1].note, again.summary,
            "the rerun's row carries the rerun's sentence, not the first one's"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Bytes can reach the vault and still leave the grid with a nameless card, and
    /// the reused fetch path already says so in a sentence (#53's Sources button
    /// prints it). This case is the whole answer to "where does that sentence go in a
    /// batch?": it survives the run as its own row, and the strip counts it. The
    /// second item is the control — the same store with a tile already in place, which
    /// must **not** produce a note row, so a green here is not "everything is a note".
    #[tokio::test]
    async fn a_stored_picture_with_no_tile_says_so_in_the_batch_report() {
        let (core, tmp) = crate::scratch_core("bulk-note-tile", true);
        let lb = serve_bulk();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            polite(conn, "loopback");
            // `png_body` is PNG magic and an IHDR with no pixel data: storable bytes,
            // undecodable picture — the exact shape `ingest::fetch_one` notes.
            mk(
                conn,
                "b-notile",
                "Bulk No Tile",
                &[("loopback", &format!("{}/9000002.png", lb.base))],
                &[],
            );
            // The control: a tile already in place, so the same store has no hole to
            // report. A thumb row is not the vault (`a_thumb_alone_is_not_the_vault`),
            // so this item is still applicable and really is fetched.
            mk(
                conn,
                "b-tiled",
                "Bulk Tiled",
                &[("loopback", &format!("{}/9000003.png", lb.base))],
                &[],
            );
            put_thumb_row(conn, "b-tiled");
            // The other arm of the picture path's sentence: a type this build can name
            // and cannot decode. `media::detect_mime` calls these bytes `image/heif`
            // (`media.rs:36`) and `media::thumbnailable` refuses it (`media.rs:116`,
            // pinned at `media.rs:1293`). Two different notes from two different arms of
            // the same `match`, and both have to survive the batch.
            mk(
                conn,
                "b-heif",
                "Bulk HEIF",
                &[("loopback", &format!("{}/9000004.png", lb.base))],
                &[],
            );
        }

        let report = store_selected(
            &core,
            vec!["b-notile".into(), "b-tiled".into(), "b-heif".into()],
        )
        .await
        .unwrap();
        assert_eq!(report.stored, 3, "{:?}", report.summary);
        assert_eq!(report.picture_stored, 3);
        // A note is not a refusal: nothing was skipped, so the tally stays empty and
        // `refused` stays 0. Folding these rows into the refusal list would have made
        // the run read as two failures or as a tally entry called "fetch error".
        assert_eq!(report.refused, 0, "{:?}", report.reasons);
        assert!(report.reasons.is_empty(), "{:?}", report.reasons);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(
                has_row(conn, "b-notile", "full"),
                "the bytes really are stored — the note is about the tile, not a hidden failure"
            );
            assert!(has_row(conn, "b-tiled", "full"));
            assert!(has_row(conn, "b-heif", "full"));
        }

        // Two rows, in the order the selection was handed, for the two items that have
        // no tile — and each carries the sentence its own arm of `fetch_one` writes
        // (`ingest.rs:1842` and `ingest.rs:1851`). Quoted rather than re-derived: a
        // batch report that paraphrased the store path would fail here.
        assert_eq!(report.notes.len(), 2, "{:?}", report.notes);
        assert_eq!(report.notes[0].id, "b-notile");
        assert_eq!(report.notes[0].title, "Bulk No Tile");
        assert_eq!(
            report.notes[0].note,
            "stored as image/png; the picture would not decode into a tile, so the grid tile stays missing"
        );
        assert_eq!(report.notes[1].id, "b-heif");
        assert_eq!(report.notes[1].title, "Bulk HEIF");
        assert_eq!(
            report.notes[1].note,
            "stored as image/heif; this build cannot decode image/heif into a tile, so the grid tile stays missing"
        );
        assert!(!report.notes_truncated);
        // And the strip's single sentence counts them, so the hole is visible without
        // opening the details list at all.
        assert!(
            report
                .summary
                .contains("; 2 are in the vault with no tile (see details)"),
            "{}",
            report.summary
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The same for the video path's sentence (`video::finish_store`, `video.rs:281`,
    /// the note at `:334`): the clip is in the vault, the first frame is not, and a
    /// batch that printed `stored 1` about a card the grid cannot draw would be
    /// reporting a half-success as a whole one.
    #[tokio::test]
    async fn a_stored_video_with_no_first_frame_says_so_in_the_batch_report() {
        let (core, tmp) = crate::scratch_core("bulk-note-thumb", true);
        let lb = serve_bulk();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            polite(conn, "loopback");
            // `mp4_body` is a `ftyp` box and nothing else: the store path accepts those
            // bytes (they are the shape its own unit tests use), and there is no frame
            // in them for any decoder to find — which is what makes this sentence
            // pinnable rather than dependent on the codecs one machine happens to have.
            mk(
                conn,
                "b-nothumb",
                "Bulk No Thumb",
                &[("loopback", &format!("{}/9000001.mp4", lb.base))],
                &[],
            );
        }

        let report = store_selected(&core, vec!["b-nothumb".into()])
            .await
            .unwrap();
        assert_eq!(report.stored, 1, "{:?}", report.summary);
        assert_eq!(report.video_stored, 1);
        assert_eq!(report.refused, 0, "{:?}", report.reasons);
        assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
        assert_eq!(report.notes[0].id, "b-nothumb");
        assert_eq!(report.notes[0].title, "Bulk No Thumb");
        assert_eq!(
            report.notes[0].note,
            "stored, but no first-frame thumbnail — Windows gave no frame for this mp4"
        );
        assert!(
            report
                .summary
                .contains("; 1 is in the vault with no tile (see details)"),
            "{}",
            report.summary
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

    /// Zero applicable still starts the **examination** row — that is the point of the
    /// examination being a job — but it fetches nothing, it must not read as a success, and
    /// it may not leave a Stop button on the strip. What "starts no job" used to mean is
    /// that no work job runs and no fake success is printed; the strip row is real work
    /// (the classification) and is finished when it ends.
    #[tokio::test]
    async fn zero_applicable_fetches_nothing_and_never_reads_as_a_success() {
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
        assert_eq!(report.stored, 0);
        assert!(!report.stopped, "the whole selection was examined");
        assert!(report.summary.starts_with("nothing to store"));
        assert!(
            core.jobs
                .snapshot()
                .iter()
                .all(|j| !(j.kind == "store" && !j.finished)),
            "no store row may stay unfinished, or its Stop button outlives the run"
        );
        let row = core
            .jobs
            .snapshot()
            .into_iter()
            .rev()
            .find(|j| j.kind == "store")
            .expect("the examination is on the strip");
        assert!(row.finished && !row.cancelled);
        assert_eq!(row.note, report.summary);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(
                !vaulted(conn, "b-page"),
                "a refused item must not have been fetched into the vault"
            );
        }
        assert!(
            store_selected(&core, vec![]).await.is_err(),
            "nothing selected is an error, not an empty success"
        );
        assert!(
            core.jobs
                .snapshot()
                .iter()
                .all(|j| !(j.kind == "store" && !j.finished)),
            "an empty selection starts nothing at all"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    // ---------- a host that never answers (the realistic stall) ----------

    /// A loopback host that accepts the connection, reads the request, and then **says
    /// nothing** — the shape of a stalled source. A dead link answers (404, reset); a
    /// hung one answers with nothing, and that is the common failure in a library whose
    /// links have aged. The handler sleeps past the client's own timeout and then hangs
    /// up, so no socket outlives the test. Loopback only (DEVELOPMENT §4 item 30).
    fn serve_stall() -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback port");
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            while let Ok((mut stream, _peer)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = stream.read(&mut buf);
                // deliberately no response; outlast the client's timeout, then close
                std::thread::sleep(Duration::from_secs(35));
                drop(stream);
            }
        });
        (format!("http://127.0.0.1:{port}"), server)
    }

    /// The stalled-host case, measured rather than asserted from a guess: it costs the
    /// picture path's own client timeout (`ingest::store_picture` asks reqwest for 25 s),
    /// which is why it is `#[ignore]`-gated. Invocation and the measured sentence are
    /// quoted in TESTING item 54.
    #[tokio::test]
    #[ignore = "waits out the reused picture path's 25 s client timeout; see TESTING item 54"]
    async fn a_stalled_host_is_named_a_timeout_not_a_refusal() {
        let (core, tmp) = crate::scratch_core("bulk-stall", true);
        let (base, _server) = serve_stall();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            polite(conn, "loopback");
            mk(
                conn,
                "b-stall",
                "Bulk Stall",
                &[("loopback", &format!("{base}/stall.png"))],
                &[],
            );
        }
        let at = std::time::Instant::now();
        let report = store_selected(&core, vec!["b-stall".into()]).await.unwrap();
        let waited = at.elapsed();
        println!(
            "stalled host: refused {} | tally {:?} | waited {} ms | sentence {:?}",
            report.refused,
            report.reasons,
            waited.as_millis(),
            report.details.iter().map(|d| &d.reason).collect::<Vec<_>>()
        );
        assert_eq!(report.refused, 1);
        assert_eq!(
            report.reasons,
            vec![("host did not answer".to_string(), 1)],
            "a host that never answered is not counted with the hosts that refused"
        );
        let why = &report.details[0].reason;
        assert!(
            why.contains("timed out"),
            "the per-item sentence has to say we waited: {why}"
        );
        // The wait is the evidence: ~25 s is the reused path's own timeout, so this is a
        // stall and not an instant connection error being dressed up as one.
        assert!(
            waited.as_millis() >= 20_000 && waited.as_millis() < 40_000,
            "waited {} ms — expected the 25 s client timeout",
            waited.as_millis()
        );
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        assert!(
            !vaulted(conn, "b-stall"),
            "a stalled fetch stores nothing, so there is nothing to undo"
        );
        drop(inner);
        std::fs::remove_dir_all(&tmp).ok();
    }

    // ---------- scale: what the classification's mutex hold costs ----------

    /// #73 asks for a number, not an estimate. `store_selected` classifies the whole
    /// handed-in id set before a byte is asked for, and that pass takes the global vault
    /// mutex — the one almost every other command in the app waits on — so its cost is a
    /// stop-the-world window, and the reachable size is *Select all* on a query that
    /// matches the whole library. This repo's scale fixture is 100 k items (the shape
    /// `filter_scale_probe` and the facts scale tests use), so this seeds that and times
    /// the pass in both shapes: one hold for the whole selection, and the chunked pass the
    /// command runs now. Cold and warm, because a page cache makes the first pass the
    /// honest worst case — measured here, warm came out **slower** than cold, which is why
    /// both are printed rather than the flattering one. Profile is printed too: a debug
    /// figure quoted beside a release run is a different claim.
    ///
    /// The answer, in one line: one hold over 100 k rows costs tens of seconds, so the pass
    /// is chunked and the assertion below is on the **hold**, not on the total — a ceiling
    /// on the total would be a ceiling on how many rows the action may cover, which is the
    /// paging bug rulings C closed. It does **not** run the fetch loop (30 k applicable rows
    /// would mean 30 k fetches); that loop already takes and releases the mutex once per
    /// item, which is the shape the classification was moved to. The measured figures, both
    /// profiles, are quoted in TESTING item 54.
    #[test]
    #[ignore = "seeds 100 000 items; the invocation and measured numbers live in TESTING item 54"]
    fn the_classification_of_100_000_rows_holds_the_vault_mutex_for_a_measured_time() {
        const N: usize = 100_000;
        let (core, tmp) = crate::scratch_core("bulk-100k", true);
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;

        // A realistic mix, not a worst case invented for the test: 60 % kept as a page
        // link (refused `page`), 20 % a video file link and 10 % a picture file link
        // (applicable), 10 % already in the vault (`already`). Same vault as production:
        // the crate's scratch helper opens the real SQLCipher database.
        let seeded = std::time::Instant::now();
        {
            let tx = conn.unchecked_transaction().unwrap();
            for i in 0..N {
                let id = format!("bsk-{i:06}");
                let already = i % 10 == 9;
                let (site, url) = match i % 10 {
                    0..=5 => ("gallery", format!("https://gallery.example/posts/{i}")),
                    6..=7 => ("cdn", format!("https://cdn.invalid/9{i:07}.mp4")),
                    _ => ("cdn", format!("https://cdn.invalid/9{i:07}.png")),
                };
                mk(
                    &tx,
                    &id,
                    &format!("Bulk Scale {i}"),
                    &[(site, url.as_str())],
                    &[],
                );
                if already {
                    tx.execute(
                        "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
                         VALUES (?1, 'full', ?2, 'image/png', ?3, 40)",
                        params![id, format!("bskhash-{id}"), png_body((i % 251) as u8)],
                    )
                    .unwrap();
                }
            }
            tx.commit().unwrap();
        }
        let seed_ms = seeded.elapsed().as_millis();

        // the id set *Select all* hands the button: every row the predicate matches.
        let set_at = std::time::Instant::now();
        let plan = query::parse("", Scope::Media).unwrap().plan();
        let ids = db::search_item_ids(conn, Scope::Media, &plan).unwrap();
        let set_ms = set_at.elapsed().as_millis();
        assert_eq!(ids.len(), N, "the id set is the whole match set");

        // what crosses IPC to start the run: the id list, as serde_json writes it
        let payload = serde_json::to_string(&ids).map(|s| s.len()).unwrap_or(0);

        let cold_at = std::time::Instant::now();
        let sel = classify_selection(conn, &ids);
        let cold_ms = cold_at.elapsed().as_millis();
        let warm_at = std::time::Instant::now();
        let warm = classify_selection(conn, &ids);
        let warm_ms = warm_at.elapsed().as_millis();
        drop(inner);

        // What the command actually runs now: the same pass in holds of `CLASSIFY_CHUNK`,
        // driven by `Examination` under a real job row, so the figure is measured on the
        // path the button uses rather than on a copy of it. The assertion is on the
        // **hold**, never on the pass total: a ceiling on the total would be a ceiling on
        // how many rows the action may cover, which is exactly the paging bug rulings C
        // closed. The pass total is stated in TESTING item 54 instead.
        let job = core.jobs.start("store").expect("the store lane is free");
        let mut exam = Examination::new(&core, &ids, &job);
        let chunked_at = std::time::Instant::now();
        let mut worst_hold_ms = 0u128;
        let mut holds = 0usize;
        loop {
            let hold_at = std::time::Instant::now();
            match exam.next_hold() {
                None => break,
                Some(Ok(())) => {
                    // The hold as the vault mutex gets it, plus the strip write that
                    // follows it (the strip's mutex is a different lock, taken outside).
                    let ms = hold_at.elapsed().as_millis();
                    if ms > worst_hold_ms {
                        worst_hold_ms = ms;
                    }
                    holds += 1;
                }
                Some(Err(why)) => {
                    job.finish("stopped");
                    panic!(
                        "the examination stopped on {why:?} at {}/{}",
                        exam.examined, N
                    );
                }
            }
        }
        let chunked_ms = chunked_at.elapsed().as_millis();
        job.finish("examined");
        let chunked = exam.finish();

        let profile = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        println!(
            "bulk store classification: {N} ids, profile {profile}, vault SQLCipher\n  \
             seed {seed_ms} ms (setup, not measured work), id set {set_ms} ms\n  \
             one mutex hold, whole selection: cold {cold_ms} ms ({:.1} us/row), warm {warm_ms} ms\n  \
             chunked at {CLASSIFY_CHUNK} ids/hold: {holds} holds, {chunked_ms} ms total, \
             worst single hold {worst_hold_ms} ms\n  \
             buckets: {} already, {} applicable, {} refused (same buckets, same order, chunked)\n  \
             ipc payload {} bytes ({} bytes/id)\n  \
             statements per row: 4 (get_item 2 + vaulted 1 + source_images_for 1) = about {} for the pass",
            cold_ms as f64 * 1000.0 / N as f64,
            sel.already,
            sel.work.len(),
            sel.refusals.len(),
            payload,
            payload / N,
            N * 4,
        );
        assert_eq!(sel.requested, N);
        assert_eq!(
            sel.already + sel.work.len() + sel.refusals.len(),
            N,
            "nothing is dropped between the buckets"
        );
        assert_eq!(
            (sel.already, sel.work.len(), sel.refusals.len()),
            (10_000, 30_000, 60_000)
        );
        assert_eq!(
            (warm.already, warm.work.len(), warm.refusals.len()),
            (10_000, 30_000, 60_000)
        );
        // The chunked pass is the same pass: same buckets, same counts, and the work list
        // in the order the ids came in. Chunking bounds the hold, it does not decide less.
        assert_eq!(
            (
                chunked.requested,
                chunked.already,
                chunked.work.len(),
                chunked.refusals.len()
            ),
            (N, 10_000, 30_000, 60_000)
        );
        assert_eq!(
            chunked
                .work
                .iter()
                .map(|w| w.id.clone())
                .collect::<Vec<_>>(),
            sel.work.iter().map(|w| w.id.clone()).collect::<Vec<_>>(),
            "chunking does not reorder or drop the batch"
        );
        // The bound that invariant 41's lock-hold rule is about: one hold must stay a
        // fraction of a second in the profile that builds the fixture, so a 100 k
        // *Select all* leaves the vault reachable for everything else the app does.
        // Measured figures, both profiles, are quoted in TESTING item 54.
        assert!(
            worst_hold_ms < 1_000,
            "one classification chunk of {CLASSIFY_CHUNK} ids held the vault mutex for {worst_hold_ms} ms in {profile}"
        );
        std::fs::remove_dir_all(&tmp).ok();
    }

    // ---------- the `page` refusal's sentence, measured ----------

    /// The `page` refusal is the one this action prints that talks about **another
    /// part of the app**: "Re-fetch metadata names its file, then store that file per
    /// item". That is a claim about what Re-fetch *keeps*, so it gets a case that runs
    /// the real Re-fetch path over a real page adapter on loopback and then reads the
    /// item back.
    ///
    /// What this case caught (measured before any fix, in the words the assertions
    /// failed with): `source_images_for` was **empty** and the second press answered
    /// `page` again. `apply_meta` writes the thumbnail, the tags and the title, and
    /// `reenrich_item` only *counted* the names it had read (`report.images_found`);
    /// the only production caller of `remember_candidates` was `clip()`
    /// (`ingest.rs:2317`). So the instruction was a no-op, and the item was refused the
    /// same way after following it as before it.
    #[tokio::test]
    async fn refetch_names_the_file_the_page_refusal_sends_the_user_to() {
        let (core, tmp) = crate::scratch_core("bulk-refetch-names", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "f95");
            mk(conn, "b-thread", "Bulk Thread", &[("f95", F95_THREAD)], &[]);

            // Step 1: the press the user starts with, and the sentence it prints.
            let (title, d) = classify_item(conn, "b-thread");
            assert_eq!(title, "Bulk Thread");
            assert_eq!(
                refusal_sentence(&d),
                "the source is a page or a link, not a file — Re-fetch metadata names its file, \
                 then store that file per item",
                "an f95 thread keeps the old words byte for byte: the booru split added in \
                 `classify_item` must not touch this shape"
            );
        }

        // Step 2: do exactly what the sentence says, through the door the app uses.
        let report = refetch(&core, "b-thread").await;
        assert_eq!(
            report.enriched, 1,
            "the thread page was read: {:?}",
            report.notes
        );
        assert_eq!(
            report.images_found, 2,
            "the page named two attachment files"
        );
        assert!(
            report.notes.iter().any(|n| n.contains("none came through")),
            "the attachment host refused the guest, and the report has to say so: {:?}",
            report.notes
        );

        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;

            // The half that was missing: naming a file means the item *keeps* the name.
            let cands = db::source_images_for(conn, "b-thread");
            let urls: Vec<&str> = cands.iter().map(|c| c.url.as_str()).collect();
            assert_eq!(
                urls,
                [F95_FIRST, F95_SECOND],
                "Re-fetch must leave the files it named on the item, or the sentence is a no-op"
            );
            assert!(
                cands.iter().all(|c| c.stored_at.is_none()),
                "naming a file is not fetching it (#53: one download stays a deliberate act)"
            );
            assert!(
                !vaulted(conn, "b-thread"),
                "the re-fetch stored no bytes, so this item is not `already`"
            );

            // Step 3: the press that must now work, with nothing else in between.
            let (_t, d) = classify_item(conn, "b-thread");
            assert_eq!(
                d,
                Decision::Applicable(Action::Picture(F95_FIRST.into())),
                "the second press must not print the first refusal again"
            );
        }

        // And what actually went over the wire: one page read, the two named
        // attachments tried for a cover, and nothing else.
        assert_eq!(
            asked(&host),
            [F95_THREAD, F95_FIRST, F95_SECOND].map(str::to_string)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The same sentence, walked all the way to bytes in the vault: refusal `page` →
    /// Re-fetch names the file → the item is applicable → **Store selected** stores it.
    /// Every count in this case is read off the fixture's socket, so "it named the
    /// file" and "it fetched the file" are separate measurements.
    #[tokio::test]
    async fn the_page_refusal_sentence_is_honoured_end_to_end_down_to_stored_bytes() {
        let (core, tmp) = crate::scratch_core("bulk-refetch-chain", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "f95");
            mk(conn, "b-chain", "Bulk Chain", &[("f95", F95_THREAD)], &[]);
            let (_t, d) = classify_item(conn, "b-chain");
            assert!(
                matches!(&d, Decision::Refused { code, .. } if *code == "page"),
                "first press: {d:?}"
            );
        }

        let report = refetch(&core, "b-chain").await;
        assert_eq!(report.images_found, 2, "the page named two files");
        // The re-fetch also says, in its own words, what stands between this item and
        // those bytes. That sentence is the one the next press then proves true, so it
        // is asserted here rather than assumed: `f95_thread` puts it in `Meta.note`
        // (`ingest.rs:1609-1613`) and `reenrich_item` carries it into the report
        // (`ingest.rs:2725-2727`).
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.contains("save your f95 cookie under Settings")),
            "the re-fetch names the login the fixture gates: {:?}",
            report.notes
        );

        // Second press: the item is now applicable, and the only thing in the way is
        // the login the re-fetch's own note named. That is a host refusal, not this
        // action refusing something it could have fetched.
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let (_t, d) = classify_item(conn, "b-chain");
            assert_eq!(d, Decision::Applicable(Action::Picture(F95_FIRST.into())));
        }
        let gated = store_selected(&core, vec!["b-chain".into()]).await.unwrap();
        assert_eq!(gated.applicable, 1, "the item is no longer refused by name");
        assert_eq!(gated.stored, 0);
        assert_eq!(gated.refused, 1);
        assert_eq!(gated.details[0].code, "host");
        assert!(
            gated.details[0].reason.contains("http 403"),
            "the attachment host refused the guest: {:?}",
            gated.details[0].reason
        );

        // Third press, after the fix the note asked for: the cookie goes in through the
        // Sources door, the same store every fetch reads.
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            db::set_site_setting(
                conn,
                "f95",
                Some(true),
                Some("ipb_member_id=1; ipb_pass_hash=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
                None,
                700,
            )
            .unwrap();
        }
        let stored = store_selected(&core, vec!["b-chain".into()]).await.unwrap();
        assert_eq!(stored.applicable, 1);
        assert_eq!(stored.stored, 1);
        assert_eq!(stored.picture_stored, 1);
        assert_eq!(stored.refused, 0, "{:?}", stored.details);
        assert!(stored.summary.contains("stored 1"), "{}", stored.summary);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(vaulted(conn, "b-chain"), "the named file is in the vault");
            let cands = db::source_images_for(conn, "b-chain");
            assert_eq!(cands.len(), 2, "both names the page carried are kept");
            assert!(
                cands[0].stored_at.is_some(),
                "the candidate that was stored is marked stored"
            );
            assert!(
                cands[1].stored_at.is_none(),
                "the other named file is still only a candidate: one picture per click (#53)"
            );
        }

        // The socket's own account: one page read, two attachments tried for the cover,
        // then one refused press, then the stored one. Page 2 was never fetched.
        assert_eq!(
            asked(&host),
            [
                F95_THREAD, F95_FIRST, F95_SECOND, // the re-fetch
                F95_FIRST,  // the press with no cookie
                F95_FIRST,  // the press that stored it
            ]
            .map(str::to_string)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The other page shape the `page` sentence has to hold for: an e-hentai gallery.
    /// What its Re-fetch remembers are slideshow **page** links, not file links
    /// (`eh_gallery`, `ingest.rs:1146`, keeps `g.slides` `:1185`, because the
    /// art url the page hands out is per-request and worthless to keep). Refusing those
    /// is the same lie in a different costume: the Sources button stores exactly such a
    /// link today, through the `eh_is_show` branch of `ingest::fetch_one`
    /// (`ingest.rs:1768`, branch at `:1815`), so Store selected has to accept what that
    /// door accepts. #140 changed what the re-fetch itself stores — the gallery's own first
    /// page — so this case now measures both states: an item that already has its picture,
    /// and an item that only has the list.
    #[tokio::test]
    async fn a_gallery_pages_candidate_stores_because_its_page_names_its_own_art() {
        let (core, tmp) = crate::scratch_core("bulk-refetch-gallery", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "ehentai");
            mk(
                conn,
                "b-gallery",
                "Bulk Gallery",
                &[("ehentai", EH_GALLERY)],
                &[],
            );
            let (_t, d) = classify_item(conn, "b-gallery");
            assert_eq!(
                refusal_sentence(&d),
                "the source is a page or a link, not a file — Re-fetch metadata names its file, \
                 then store that file per item",
                "an e-hentai gallery keeps the old words byte for byte too"
            );
        }

        let report = refetch(&core, "b-gallery").await;
        assert_eq!(report.images_found, 2, "the gallery named two of its pages");
        assert!(
            report
                .notes
                .iter()
                .any(|n| n.contains("listed under Sources")),
            "the report has to say where the pages went: {:?}",
            report.notes
        );
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let cands = db::source_images_for(conn, "b-gallery");
            assert_eq!(
                cands.iter().map(|c| c.url.as_str()).collect::<Vec<_>>(),
                [EH_PAGE_1, EH_PAGE_2],
                "a gallery keeps its page links, which is what #53 says is worth keeping"
            );
            // #140 changed this half of the case. This fixture never had a cover box, and
            // that used to be why a re-fetch stored nothing; what a gallery link stores now
            // is the gallery's own first page, full-size, box or no box. The pages are
            // still only listed — page 2 is never fetched (#53).
            assert!(
                vaulted(conn, "b-gallery"),
                "a re-fetch of a gallery link stores that gallery's first page"
            );
            let (_t, d) = classify_item(conn, "b-gallery");
            assert_eq!(
                d,
                Decision::Already,
                "#140: the re-fetch put the gallery's first page in the vault, so there is \
                 nothing left for Store selected to fetch — and no second download either"
            );
        }
        assert_eq!(
            asked(&host),
            [EH_GALLERY, EH_PAGE_1, EH_ART_1].map(str::to_string),
            "the gallery, that page, and the art that page named — page 2 was never asked for"
        );

        // The claim this case was written for is still worth measuring, and #140 leaves it
        // a real state rather than a contrived one: a gallery clipped by an older build has
        // the page list and no stored page. Take back the row the re-fetch just wrote and
        // Store selected has to do the whole job through the same eh door the Sources
        // button uses (`ingest::fetch_one`).
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            conn.execute("DELETE FROM media WHERE item_id = ?1", params!["b-gallery"])
                .unwrap();
            assert!(!vaulted(conn, "b-gallery"), "the item is back to list-only");
        }

        let stored = store_selected(&core, vec!["b-gallery".into()])
            .await
            .unwrap();
        assert_eq!(
            stored.stored, 1,
            "the store ran through the same eh door the Sources button uses: {:?}",
            stored.details
        );
        assert_eq!(stored.picture_stored, 1);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(vaulted(conn, "b-gallery"), "page 1's art is in the vault");
            let cands = db::source_images_for(conn, "b-gallery");
            assert!(cands[0].stored_at.is_some(), "page 1 is marked stored");
            assert!(
                cands[1].stored_at.is_none(),
                "page 2 was never fetched: one picture per click (#53)"
            );
        }
        // The gallery, that page, its art — twice over, once by the re-fetch (#140) and
        // once by Store selected. Page 2 was never asked for at all.
        assert_eq!(
            asked(&host),
            [EH_GALLERY, EH_PAGE_1, EH_ART_1, EH_PAGE_1, EH_ART_1].map(str::to_string)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// #140, measured end to end on a loopback stand-in: pasting a **base** gallery url
    /// used to store a crop of the cover sprite and list `1 - 20` — the grid page the url
    /// happens to name. So all three are asserted here: the item gets the name and tags that
    /// page states, every page of the gallery ends up under Sources, and the picture in the
    /// vault is page 1's own full-size art. The request log carries the last part of the
    /// claim: the cover sheet this fixture goes out of its way to offer is never asked for.
    #[tokio::test]
    async fn a_base_gallery_clip_lists_every_page_and_stores_page_one_not_the_cover() {
        let (core, tmp) = crate::scratch_core("bulk-eh-pager", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "ehentai");
        }

        let report = ingest::clip(&core, EH2_GALLERY.to_string())
            .await
            .expect("clipping an e-hentai gallery works");
        assert!(report.created, "the gallery becomes an item: {report:?}");
        assert_eq!(
            report.title, "Fake Paged Gallery",
            "the name the gallery page states lands on the item"
        );
        assert_eq!(
            report.tags, 2,
            "the tags on that page land as tags, not only in a sentence: {report:?}"
        );
        assert!(
            report.stored_image,
            "the clip has to put a picture in the vault: {report:?}"
        );
        let note = report.note.clone().unwrap_or_default();
        assert!(
            note.contains("page 1 stored from e-hentai's image host"),
            "the sentence must say which page became the picture: {note}"
        );
        assert!(
            note.contains("the gallery has 6 page(s)"),
            "and the whole gallery's count, not the 3 this one grid page named: {note}"
        );

        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let cands = db::source_images_for(conn, &report.item_id);
            assert_eq!(
                cands.iter().map(|c| c.url.as_str()).collect::<Vec<_>>(),
                [EH2_PAGE_1, EH2_PAGE_2, EH2_PAGE_3, EH2_PAGE_4, EH2_PAGE_5, EH2_PAGE_6],
                "Sources must hold every page of the gallery: the second grid page's links \
                 carry keys only that page could state"
            );
            let (hash, len): (String, i64) = conn
                .query_row(
                    "SELECT hash, bytes FROM media WHERE item_id = ?1 AND kind = 'full'",
                    params![report.item_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .expect("the item has a stored picture");
            assert_eq!(
                hash,
                goon_core::media::sha256_hex(&png_body(21)),
                "the vault holds page 1's own art, which is the only thing that answers to \
                 the art url that page named"
            );
            assert_eq!(len, png_body(21).len() as i64, "and all of it, not a crop");
        }

        let hits = asked(&host);
        assert_eq!(
            hits,
            [EH2_GALLERY, EH2_GALLERY_PAGE_2, EH2_PAGE_1, EH2_ART_1].map(str::to_string),
            "the gallery, the grid page its own pager links, page 1's slideshow page, and the \
             art that page named — one picture stored, the rest only listed (#53)"
        );
        assert!(
            !hits.iter().any(|u| u.starts_with(EH2_SHEET)),
            "the cover sheet is never fetched: #140 stores the page, not a smaller copy of it"
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Re-fetch now writes candidates on every pass, so two things have to stay true:
    /// the list does not grow (`remember_source_images` is `INSERT OR IGNORE` on
    /// UNIQUE (item_id, url), `db.rs:2058`), and a candidate the user already stored
    /// does not come back to life as a new one.
    #[tokio::test]
    async fn a_second_refetch_neither_grows_the_list_nor_unstores_a_stored_candidate() {
        let (core, tmp) = crate::scratch_core("bulk-refetch-twice", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "f95");
            mk(conn, "b-twice", "Bulk Twice", &[("f95", F95_THREAD)], &[]);
        }
        refetch(&core, "b-twice").await;
        let first = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let cands = db::source_images_for(conn, "b-twice");
            // Pretend the user stored the first one through the Sources button: that is
            // exactly what `store_picture` writes (`db::mark_source_image_stored`).
            db::mark_source_image_stored(conn, "b-twice", F95_FIRST, 1_700_000_600);
            cands
        };
        assert_eq!(
            first.len(),
            2,
            "one row per named file, from the first pass"
        );

        refetch(&core, "b-twice").await;
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let again = db::source_images_for(conn, "b-twice");
            assert_eq!(
                again.iter().map(|c| c.url.as_str()).collect::<Vec<_>>(),
                [F95_FIRST, F95_SECOND],
                "a re-fetch of the same page does not grow the list, or reorder it"
            );
            assert_eq!(
                again[0].found_at, first[0].found_at,
                "a known url's row is never touched, so its first sighting survives"
            );
            assert!(
                again[0].stored_at.is_some(),
                "the stored candidate is still stored after the re-fetch"
            );
            assert!(again[1].stored_at.is_none());
            // And with one candidate stored and one left, the item is still applicable —
            // for the one that is *not* stored.
            let (_t, d) = classify_item(conn, "b-twice");
            assert_eq!(
                d,
                Decision::Applicable(Action::Picture(F95_SECOND.into())),
                "a stored candidate must not be the one a later press re-fetches"
            );
        }
        assert_eq!(
            asked(&host),
            [F95_THREAD, F95_FIRST, F95_SECOND, F95_THREAD, F95_FIRST, F95_SECOND]
                .map(str::to_string)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// #82: the same door on the **bookmark import**. `apply_meta` writes the tile, the tags and
    /// the row and nothing in it touches `source_images`, so a bookmarked thread used to come in
    /// with a tile, tags, and an empty picture list, while the editor has said since #53 that an
    /// enrichment is what fills that list. This lives here rather than in `bookmarks.rs`'s own
    /// tests because the route is #73's: the same fixture, the same real f95 adapter, the vault's
    /// own `proxy_url`. The fixture's request log is the second half of the claim — remembering a
    /// list must cost one page read and not one picture byte.
    #[tokio::test]
    async fn an_enriched_bookmark_keeps_the_pictures_the_page_named() {
        let (core, tmp) = crate::scratch_core("bulk-bookmark-candidates", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "f95");
        }
        let bm_file = tmp.join("bookmarks.html");
        std::fs::write(
            &bm_file,
            format!(
                "<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<DL><p>\n    \
                 <DT><A HREF=\"{F95_THREAD}\">Fake Game</A>\n</DL><p>\n"
            ),
        )
        .unwrap();

        let job = core
            .jobs
            .start("bookmarks")
            .expect("no other bookmark job is running in this scratch core");
        let report =
            crate::bookmarks::import_bookmarks(&core, bm_file.display().to_string(), true, &job)
                .await
                .expect("the import reaches the fixture");
        job.finish("done");
        assert_eq!(report.imported, 1, "the thread came in: {report:?}");

        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let id: String = conn
                .query_row(
                    "SELECT item_id FROM sources WHERE url = ?1",
                    [F95_THREAD],
                    |r| r.get(0),
                )
                .expect("the bookmark's own source row");
            let cands = db::source_images_for(conn, &id);
            assert_eq!(
                cands.iter().map(|c| c.url.as_str()).collect::<Vec<_>>(),
                [F95_FIRST, F95_SECOND],
                "the two pictures the page named are on the item, in the order it named them"
            );
            assert!(
                cands.iter().all(|c| c.stored_at.is_none()),
                "candidates are names, not downloads: none of them is stored"
            );
            assert!(
                !vaulted(conn, &id),
                "and the item holds no original either — this import named pictures, it did not \
                 bring their bytes"
            );
            // The reason the card exists: a *Store selected* press on that row has something to
            // act on now, instead of refusing that the item offers nothing.
            let (_title, d) = classify_item(conn, &id);
            assert!(
                matches!(d, Decision::Applicable(Action::Picture(_))),
                "the item is applicable for its first candidate, got {d:?}"
            );
        }
        let got = asked(&host);
        assert_eq!(
            got.iter().filter(|u| *u == F95_THREAD).count(),
            1,
            "one page read for one bookmark, got {got:?}"
        );
        assert!(
            got.iter()
                .all(|u| u == F95_THREAD || u == F95_FIRST || u == F95_SECOND),
            "nothing outside the thread and the two pictures it named was asked for: {got:?}"
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The neighbouring sentence with the same shape: the `dead` refusal in
    /// `classify_item` used to say "Re-fetch metadata or replace the link". Measured,
    /// the first half was a no-op — `reenrich_item` never writes `sources.dead`, and no
    /// path in this app does (the only writer of that column in the tree is this
    /// module's own `kill_sources` helper). What does lift the mark is the Sources door:
    /// `add_source` (`src-tauri/src/lib.rs:2326`) → `db::insert_source` (`db.rs:1999`), whose new row
    /// takes the schema's `dead` default of 0. The sentence now names that door and
    /// nothing else, and this case pins both halves.
    #[tokio::test]
    async fn the_dead_refusal_names_the_door_that_lifts_the_mark_because_refetch_does_not() {
        let (core, tmp) = crate::scratch_core("bulk-dead-sentence", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "f95");
            mk(
                conn,
                "b-dead2",
                "Bulk Dead Refetch",
                &[("f95", F95_THREAD)],
                &[],
            );
            kill_sources(conn, "b-dead2");
            let (_t, d) = classify_item(conn, "b-dead2");
            assert!(
                matches!(&d, Decision::Refused { code, reason }
                    if *code == "dead" && reason.contains("Sources")
                        && !reason.contains("Re-fetch metadata or")),
                "the dead refusal must name a door that works: {d:?}"
            );
        }

        let report = refetch(&core, "b-dead2").await;
        assert_eq!(report.sources, 1);
        assert_eq!(
            report.images_found, 2,
            "the re-fetch really did read the page, dead mark or not"
        );
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            let (_t, d) = classify_item(conn, "b-dead2");
            assert!(
                matches!(&d, Decision::Refused { code, .. } if *code == "dead"),
                "Re-fetch metadata does not lift the mark, and the sentence no longer claims it does: {d:?}"
            );

            // The door it does name: drop the dead link, add the working one.
            let src = db::get_item(conn, "b-dead2").unwrap().unwrap().sources;
            db::delete_source(conn, "b-dead2", src[0].id).unwrap();
            db::insert_source(conn, "b-dead2", "f95", F95_FIRST, None, None).unwrap();
            let (_t, d) = classify_item(conn, "b-dead2");
            assert_eq!(
                d,
                Decision::Applicable(Action::Picture(F95_FIRST.into())),
                "a live source takes the dead one's place and the item is storeable"
            );
        }
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    // ---------- the `page` lead over a danbooru-family post page ----------

    /// #81 turned a wired booru **post page** from a refusal into a lead: the press
    /// makes exactly one metadata read, and the file it names goes through the same
    /// store paths as everything else. Classification still decides from the vault's
    /// own rows and asks nothing — that half of #73's rule stands. This case
    /// measures the shape a **real** press has when the api cannot be reached,
    /// which is what the app actually meets in the world: production keeps the
    /// `https` api origin (the seam is test-only), the plain-HTTP fixture proxy can
    /// hand it only a `CONNECT` tunnel, and the real rule34/e621 dapi answers `403`
    /// with `cf-mitigated: challenge` to both client identities this app has
    /// (`ingest.rs:605-610`, measured 2026-11-14). What it measures, in order:
    ///
    /// * classification decides `PostPage` from the rows and asks the host for
    ///   **nothing**;
    /// * the press makes **one** request — the api read — and refuses with `page`,
    ///   the reason framed by pinned sentence halves around the api's own answer (a
    ///   failed tunnel here, the `cf` refusal in the world: the same shape);
    /// * nothing lands — no media row, and **no source row either**: the file link
    ///   is recorded only after the api names a file;
    /// * Re-fetch metadata still cannot reach the api — its own sentence
    ///   `the rule34 metadata api refused us (…) and that link is not a file`
    ///   (`ingest.rs:626-631`) stands, unchanged by this card;
    /// * the second press asks again — the api answer is never cached — and refuses
    ///   in the same words.
    ///
    /// The seam-backed successes are the two cases that follow; the file-link door
    /// stays pinned by `the_same_post_page_becomes_storeable_when_a_source_names_the_video_file`.
    #[tokio::test]
    async fn a_booru_post_page_press_asks_the_metadata_api_and_refuses_with_what_it_answers() {
        let (core, tmp) = crate::scratch_core("bulk-booru-page", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "rule34");
            mk(conn, "b-r34", "Bulk R34 Post", &[("rule34", R34_PAGE)], &[]);
            let (_t, d) = classify_item(conn, "b-r34");
            assert_eq!(
                d,
                Decision::PostPage {
                    site: "rule34".into(),
                    remote_id: "9000004".into(),
                },
                "a wired post page is a lead the run resolves, not a refusal"
            );
            assert!(
                asked(&host).is_empty(),
                "the decision itself asked nothing: classification is still pure: {:?}",
                asked(&host)
            );
        }

        // The press the user starts with: one api read, and when the api cannot be
        // reached the refusal says so in words that name the api's answer.
        let first = store_selected(&core, vec!["b-r34".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(first.applicable, 1, "the page is a lead worth a request");
        assert_eq!(first.stored, 0);
        assert_eq!(first.refused, 1);
        assert_eq!(
            first.details[0].code, "page",
            "still a page until the api names a file"
        );
        let why = &first.details[0].reason;
        assert!(
            why.starts_with(
                "the source is a post page, not a file — the rule34 metadata api did not name its file ("
            ),
            "the refusal frames the api's answer with pinned words: {why}"
        );
        assert!(
            why.ends_with("): add the file's own link under Sources, which this button does store"),
            "and keeps the door that always works: {why}"
        );
        assert!(
            why.contains("fetch failed"),
            "the middle is the api read's own sentence — here the failed tunnel, in the \
             world the cf refusal: {why}"
        );
        assert_eq!(
            first.summary,
            "stored 0, skipped 1: 1 refused (page, not a file 1) (1 to store of 1 selected)"
        );
        assert_eq!(
            asked(&host),
            ["rule34.xxx:443".to_string()],
            "one request, the api read — and the **https** api target reaches this fixture \
             only as a CONNECT tunnel request line, which nothing here answers \
             (see `R34_FILE_VIDEO`): {:?}",
            asked(&host)
        );

        // Step 2: do exactly what the sentence says, through the real Re-fetch door.
        let report = refetch(&core, "b-r34").await;
        assert_eq!(report.sources, 1, "the item has the one page source");
        assert_eq!(report.enriched, 0, "nothing was read out of the api");
        assert!(
            report.notes.is_empty(),
            "the run never got far enough to have a note to hand back: {:?}",
            report.notes
        );
        assert_eq!(report.failures.len(), 1, "the one source failed");
        let why = format!(
            "{} -> {}",
            report.failures[0].url, report.failures[0].reason
        );
        assert!(
            why.contains(R34_PAGE),
            "the failure names the link the user pasted: {why}"
        );
        assert!(
            why.contains("the rule34 metadata api refused us"),
            "the api is what failed, and the report says which site: {why}"
        );
        assert!(
            why.contains("and that link is not a file"),
            "and it says what that leaves the user with (ingest.rs:626-631): {why}"
        );
        assert_eq!(
            asked(&host).len(),
            2,
            "the press asked once and the re-fetch asked once — both were CONNECT tunnel \
             requests to the https api, and no fixture route can answer those: {:?}",
            asked(&host)
        );
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(!vaulted(conn, "b-r34"), "nothing is in the vault");
            assert!(!has_row(conn, "b-r34", "full"));
            assert!(!has_row(conn, "b-r34", "video"));
            assert!(
                db::source_images_for(conn, "b-r34").is_empty(),
                "and no file name was remembered either"
            );
            let src = db::get_item(conn, "b-r34").unwrap().unwrap().sources;
            assert_eq!(
                src.len(),
                1,
                "no file link is recorded for a refused post: {:?}",
                src.iter().map(|s| s.url.as_str()).collect::<Vec<_>>()
            );
        }

        // Step 3: press again. The api answer is never cached, so the press asks
        // again — and answers the same way.
        let again = store_selected(&core, vec!["b-r34".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(again.applicable, 1);
        assert_eq!(again.refused, 1);
        assert_eq!(again.details[0].code, "page");
        assert_eq!(
            first.summary, again.summary,
            "the second press answers in the same words"
        );
        assert_eq!(
            asked(&host).len(),
            3,
            "press, re-fetch, press — one api request each, nothing else: {:?}",
            asked(&host)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The other door that stores a booru post's video, measured end to end: **the
    /// file's own link, added as a source**. Same item, same vault, same button.
    /// #81 built api resolution into the press itself, so the page alone no longer
    /// needs this door — but the door stays load-bearing, and it still earns its
    /// test: the real dapi answers `403` with `cf-mitigated: challenge` to both
    /// client identities (`ingest.rs:605-610`, measured 2026-11-14), and when the
    /// api is closed this is the route that stores. It also measures the
    /// examination order: **a file source beats the page lead**, so this item
    /// reaches the api not at all — the fixture is asked for the file and nothing
    /// else, and the decision is `Applicable(Action::Video)` from the rows alone.
    ///
    /// (The #73 finding that opened this door stays true on the re-fetch lane:
    /// `post_from_json` still records no candidate for the post's own file
    /// (`ingest.rs:757-760`), which is exactly why the api read is the only thing
    /// that can name the bytes without the user.)
    ///
    /// Fixture note, so nobody reads this as a production url: `http://` is what lets a
    /// loopback proxy answer the file (see `R34_FILE_VIDEO`). The real file host answers
    /// `https://`, and `store_video` takes either.
    #[tokio::test]
    async fn the_same_post_page_becomes_storeable_when_a_source_names_the_video_file() {
        let (core, tmp) = crate::scratch_core("bulk-booru-door", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "rule34");
            mk(
                conn,
                "b-r34-file",
                "Bulk R34 Video File",
                &[("rule34", R34_PAGE)],
                &[],
            );
            let (_t, d) = classify_item(conn, "b-r34-file");
            assert!(
                matches!(&d, Decision::PostPage { .. }),
                "the page alone is now a lead, not a refusal: {d:?}"
            );
            assert!(
                asked(&host).is_empty(),
                "and the lead was decided without a request: {:?}",
                asked(&host)
            );
        }

        // The door: Sources → add the file's own link. `add_source` (`src-tauri/src/lib.rs:2326`) is
        // `db::insert_source`, which is exactly what this calls.
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            db::insert_source(conn, "b-r34-file", "rule34", R34_FILE_VIDEO, None, None).unwrap();
            let (_t, d) = classify_item(conn, "b-r34-file");
            assert_eq!(
                d,
                Decision::Applicable(Action::Video),
                "the same item becomes storeable the moment a source names the video file"
            );
        }

        let run = store_selected(&core, vec!["b-r34-file".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(run.stored, 1);
        assert_eq!(run.video_stored, 1);
        assert_eq!(run.picture_stored, 0);
        assert_eq!(run.refused, 0, "{:?}", run.details);
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(
                has_row(conn, "b-r34-file", "video"),
                "the bytes that were unreachable from the post page are in the vault now"
            );
        }
        assert_eq!(
            run.notes.len(),
            1,
            "stored with no first frame, and the batch says so: {:?}",
            run.notes
        );
        assert!(run.notes[0].note.contains("no first-frame thumbnail"));
        assert_eq!(
            asked(&host),
            [R34_FILE_VIDEO.to_string()],
            "one request, to the file host: a file source beats the page lead, so this \
             item never touched the api and the page url was never fetched"
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    // ---------- #81: the press resolves a wired post page through the seam ----------

    /// One press, one api read, one stored video: the #81 door end to end, through
    /// the test seam (`point_at_api` — production keeps its `https` origin). The
    /// api answer is placeholder json naming the webm route above; everything
    /// **after** the answer is the store path the file-source door already used,
    /// so the new things measured here are: the api read happens once, in the
    /// press; the named link is recorded as a source; the video bytes land in the
    /// vault; and the second press decides from those rows without asking the host
    /// for anything. The note is owed and carried, same as the door case.
    #[tokio::test]
    async fn a_post_page_press_resolves_through_the_wired_api_and_stores_the_video() {
        let (core, tmp) = crate::scratch_core("bulk-r34-resolve", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "rule34");
            mk(
                conn,
                "b-r34-v",
                "Bulk R34 Resolve",
                &[("rule34", R34_PAGE)],
                &[],
            );
        }
        point_at_api(&core);
        let run = store_selected(&core, vec!["b-r34-v".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(run.applicable, 1);
        assert_eq!(run.stored, 1, "{:?}", run.details);
        assert_eq!(run.video_stored, 1);
        assert_eq!(run.picture_stored, 0);
        assert_eq!(run.refused, 0, "{:?}", run.details);
        assert_eq!(
            run.notes.len(),
            1,
            "fake webm, no first frame — the note is owed here too: {:?}",
            run.notes
        );
        assert!(run.notes[0].note.contains("no first-frame thumbnail"));
        assert_eq!(
            asked(&host),
            [R34_API_VIDEO.to_string(), R34_FILE_VIDEO.to_string()],
            "one api read naming the file, then one file fetch — and the page url \
             itself was never fetched: {:?}",
            asked(&host)
        );
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(has_row(conn, "b-r34-v", "video"));
            let item = db::get_item(conn, "b-r34-v").unwrap().unwrap();
            assert!(
                item.sources.iter().any(|s| s.url == R34_FILE_VIDEO),
                "the link the api named is recorded, so the next press needs no api \
                 read and the Sources list shows where the bytes came from: {:?}",
                item.sources
                    .iter()
                    .map(|s| s.url.as_str())
                    .collect::<Vec<_>>()
            );
        }

        // The press after: `already`, decided from the rows — nothing is asked.
        let again = store_selected(&core, vec!["b-r34-v".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(again.already, 1);
        assert_eq!(again.stored, 0);
        assert_eq!(
            asked(&host).len(),
            2,
            "the second press fetched nothing at all: {:?}",
            asked(&host)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// The picture half of the same door: a post page whose file is a picture is
    /// stored by the **press itself** — no Re-fetch, no second press. `fetch_one`
    /// is the reused path, so the candidate lane rules (#57) and the tile note
    /// rules ride along unchanged; what is new is only that the url came from the
    /// api read rather than from a remembered candidate.
    #[tokio::test]
    async fn a_post_page_press_stores_a_picture_post_without_a_second_press() {
        let (core, tmp) = crate::scratch_core("bulk-r34-pic", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "rule34");
            mk(
                conn,
                "b-r34-p",
                "Bulk R34 Picture",
                &[("rule34", R34_PIC_PAGE)],
                &[],
            );
        }
        point_at_api(&core);
        let run = store_selected(&core, vec!["b-r34-p".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(run.stored, 1, "{:?}", run.details);
        assert_eq!(run.picture_stored, 1);
        assert_eq!(run.video_stored, 0);
        assert_eq!(run.refused, 0, "{:?}", run.details);
        assert_eq!(
            asked(&host),
            [R34_API_PIC.to_string(), R34_FILE_PIC.to_string()],
            "the api read, then the one picture the api named — the page itself was \
             never fetched: {:?}",
            asked(&host)
        );
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            assert!(has_row(conn, "b-r34-p", "full"));
        }
        let again = store_selected(&core, vec!["b-r34-p".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(again.already, 1, "a second press has nothing left to do");
        assert_eq!(asked(&host).len(), 2, "and asked for nothing new");
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// When the api answers and the answer is **no** — a deleted post (`posts: []`)
    /// and a reply that is not json — the item is refused with the api's own
    /// words inside the pinned frame, no bytes are stored, and no source row is
    /// recorded: a file link enters the vault only when the api actually named
    /// one. Two items, one press: each gets exactly its one api request.
    #[tokio::test]
    async fn a_deleted_post_refuses_with_the_apis_own_answer_and_records_nothing() {
        let (core, tmp) = crate::scratch_core("bulk-r34-gone", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "rule34");
            mk(
                conn,
                "b-gone",
                "Bulk R34 Gone",
                &[("rule34", R34_GONE_PAGE)],
                &[],
            );
            mk(
                conn,
                "b-junk",
                "Bulk R34 Junk",
                &[("rule34", R34_JUNK_PAGE)],
                &[],
            );
        }
        point_at_api(&core);
        let run = store_selected(&core, vec!["b-gone".into(), "b-junk".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(run.stored, 0);
        assert_eq!(run.refused, 2, "{:?}", run.details);
        assert!(run.details.iter().all(|r| r.code == "page"));
        let gone = run
            .details
            .iter()
            .find(|r| r.id == "b-gone")
            .expect("the deleted post refused");
        let junk = run
            .details
            .iter()
            .find(|r| r.id == "b-junk")
            .expect("the junk reply refused");
        assert!(
            gone.reason.contains("post not found (deleted?)"),
            "the api's own answer, verbatim: {}",
            gone.reason
        );
        assert!(
            junk.reason.contains("api reply was not json"),
            "and the transport kept the reader's pinned sentence: {}",
            junk.reason
        );
        for r in [&gone.reason, &junk.reason] {
            assert!(r.starts_with(
                "the source is a post page, not a file — the rule34 metadata api did not name its file ("
            ));
            assert!(r.ends_with(
                "): add the file's own link under Sources, which this button does store"
            ));
        }
        assert_eq!(
            asked(&host),
            [R34_API_GONE.to_string(), R34_API_JUNK.to_string()],
            "one request per page, no file fetches: {:?}",
            asked(&host)
        );
        let inner = core.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        for id in ["b-gone", "b-junk"] {
            assert!(!vaulted(conn, id));
            let item = db::get_item(conn, id).unwrap().unwrap();
            assert_eq!(item.sources.len(), 1, "only the page source survives");
        }
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// An unwired booru host gets **no new route** (#81's boundary, kept): its
    /// post page is refused from the rows alone, byte-pinned to the sentence that
    /// names the missing door and the door that works — and the fixture is asked
    /// for nothing, because refusing is not fetching.
    #[tokio::test]
    async fn a_post_page_on_a_host_with_no_wired_api_never_leaves_the_vault() {
        let (core, tmp) = crate::scratch_core("bulk-r34-unwired", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "danbooru");
            mk(
                conn,
                "b-db",
                "Bulk Danbooru Post",
                &[("danbooru", "https://danbooru.donmai.us/posts/9000007")],
                &[],
            );
            let (_t, d) = classify_item(conn, "b-db");
            assert!(
                matches!(&d, Decision::Refused { code, .. } if *code == "page"),
                "a page with nothing to resolve it stays a refusal: {d:?}"
            );
        }
        point_at_api(&core); // even with the seam open, danbooru is not wired
        let run = store_selected(&core, vec!["b-db".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(run.applicable, 0);
        assert_eq!(run.refused, 1);
        assert_eq!(
            run.details[0].reason,
            "the source is a post page, not a file — this app has no metadata api for \
             that site, or the url names no post id: add the file's own link under \
             Sources, which this button does store",
            "the unwired shape gets the sentence that names the door that works, pinned \
             in full"
        );
        assert_eq!(
            run.summary,
            "nothing to store: of 1 selected, 0 already in vault, 1 refused (page, not a file 1)"
        );
        assert!(
            asked(&host).is_empty(),
            "a refusal is still not a fetch: {:?}",
            asked(&host)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// e621 is the third wired host and its reply has a different json shape
    /// (`post.file.url`, not the dapi `posts` array). The seam origin serves that
    /// shape at the reader's own url (`posts/9000008.json`), so this case measures
    /// the family branch of `post_page_file_url` end to end: resolve, then the
    /// picture store path, one api read and one file fetch.
    #[tokio::test]
    async fn a_wired_e621_page_resolves_through_its_own_reader_shape() {
        let (core, tmp) = crate::scratch_core("bulk-e621-resolve", true);
        let host = serve_pages();
        {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "e621");
            mk(
                conn,
                "b-e6",
                "Bulk E621 Post",
                &[("e621", E621_PIC_PAGE)],
                &[],
            );
            let (_t, d) = classify_item(conn, "b-e6");
            assert_eq!(
                d,
                Decision::PostPage {
                    site: "e621".into(),
                    remote_id: "9000008".into(),
                },
                "an e621 path-shaped page url still names its post id"
            );
        }
        point_at_api(&core);
        let run = store_selected(&core, vec!["b-e6".into()])
            .await
            .expect("one press at a time in this scratch core");
        assert_eq!(run.stored, 1, "{:?}", run.details);
        assert_eq!(run.picture_stored, 1);
        assert_eq!(
            asked(&host),
            [E621_API_PIC.to_string(), E621_FILE_PIC.to_string()],
            "the reader's own url shape, then the file it named: {:?}",
            asked(&host)
        );
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }

    /// Stop is honoured **before** the api read, not only between stores: a run
    /// that is already cancelled asks the host for nothing, stores nothing, and
    /// reports the same boundary the store loop has always reported.
    #[tokio::test]
    async fn a_stopped_run_never_asks_the_metadata_api() {
        let (core, tmp) = crate::scratch_core("bulk-r34-stop", true);
        let host = serve_pages();
        let work = {
            let inner = core.inner.lock().unwrap();
            let conn = &inner.opened.as_ref().unwrap().conn;
            point_at_host(conn, &host);
            polite(conn, "rule34");
            mk(
                conn,
                "b-r34-s",
                "Bulk R34 Stop",
                &[("rule34", R34_PAGE)],
                &[],
            );
            classify_selection(conn, &["b-r34-s".to_string()]).work
        };
        assert_eq!(work.len(), 1, "the page is work");
        point_at_api(&core);
        let job = core
            .jobs
            .start("store")
            .expect("one job at a time in this scratch core");
        job.cancel();
        let (stored, v_stored, p_stored, dedup, refusals, notes, stopped, reached) =
            run_work(&core, &work, &job).await;
        assert!(stopped, "the run reports its stop");
        assert_eq!((stored, v_stored, p_stored, dedup), (0, 0, 0, 0));
        assert!(
            refusals.is_empty(),
            "a stop is a boundary, not a refusal: {refusals:?}"
        );
        assert!(notes.is_empty());
        assert_eq!(reached, 0, "the item was never attempted");
        assert!(
            asked(&host).is_empty(),
            "Stop never spends a request: {:?}",
            asked(&host)
        );
        job.finish("stopped");
        drop(host);
        std::fs::remove_dir_all(&tmp).ok();
    }
}
