//! Job registry — imports, clips and update checks run as *jobs*, so one long
//! import never blocks the rest of the app and a nuke/lock can stop everything.
//!
//! The frontend polls [`Jobs::snapshot`] while something is running (cheap: a
//! dozen small rows) instead of receiving events — fewer moving parts, and a
//! late-loading webview still sees what happened.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobInfo {
    pub id: u64,
    /// What the run is. The words the strip prints for each one live in `JOB_LABELS`
    /// in `activity.svelte.ts`, which is the one place that list is written; an
    /// unknown kind prints its own name rather than a borrowed label.
    pub kind: String,
    pub done: usize,
    /// 0 = still unknown
    pub total: usize,
    /// The item this run is on right now. The strip draws this line, so it is the
    /// carrier of "which item" — the nested per-source detail the batch also used to
    /// send (`sub_current`) was a second copy of that fact and no reader drew it.
    pub current: String,
    pub note: String,
    pub finished: bool,
    pub cancelled: bool,
    pub started_at: u64,
    /// set when the job finishes — the UI fades finished rows after a while
    pub finished_at: u64,
}

struct Entry {
    info: JobInfo,
    cancel: Arc<AtomicBool>,
}

#[derive(Default)]
pub struct Jobs {
    next_id: AtomicU64,
    entries: Mutex<Vec<Entry>>,
}

/// Handle passed into the work loop. Cheap to clone, Send+Sync.
///
/// **One writer per level.** A job's `done`/`total`/`current` belong to whoever called
/// [`Jobs::start`]. A function that works *inside* the current item (one item's
/// sources, one archive's entries) takes [`JobHandle::child`], which shares the cancel
/// flag and writes none of those three — otherwise the outer count is silently replaced
/// by the inner one (#49: an 85-item batch displayed `0/1` for its whole run).
pub struct JobHandle {
    id: u64,
    jobs: Arc<Jobs>,
    cancel: Arc<AtomicBool>,
    /// true = this handle writes none of the job's numbers or words, only its cancel flag
    nested: bool,
}

impl JobHandle {
    /// True once the user pressed Stop, or the vault was locked/nuke'd.
    /// Long loops must check this per item and bail out.
    pub fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Handle for the work *inside* the current item. Cancellation is shared; the
    /// numbers and the words are not, and this handle cannot write them.
    pub fn child(&self) -> JobHandle {
        JobHandle {
            id: self.id,
            jobs: self.jobs.clone(),
            cancel: self.cancel.clone(),
            nested: true,
        }
    }

    /// Publishes where the run has got to. A **nested** handle answers nothing at all:
    /// the per-source numbers it used to write went out of the wire with #60, and the
    /// two lines the strip draws — `current` (the item) and `note` (the sentence) —
    /// belong to the run's owner. Writing them from inside one item is #49 in a smaller
    /// shape: the batch's `0/85` becomes `0/1`, and the item the batch is on becomes
    /// whichever source a worker happened to be reading.
    pub fn set_progress(&self, done: usize, total: usize, current: &str) {
        if self.nested {
            return;
        }
        self.jobs.patch(self.id, |info| {
            info.done = done;
            info.total = total;
            info.current = current.to_string();
        });
    }

    pub fn set_note(&self, note: &str) {
        if self.nested {
            return; // nested workers must not erase the owner's note
        }
        self.jobs
            .patch(self.id, |info| info.note = note.to_string());
    }

    pub fn finish(&self, note: &str) {
        self.jobs.patch(self.id, |info| {
            info.finished = true;
            info.finished_at = now_secs();
            info.current = String::new();
            info.note = note.to_string();
        });
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or_default()
}

impl Jobs {
    /// One job per kind at a time (two simultaneous bookmark imports of the
    /// same file would only race each other). Returns None if one is running.
    ///
    /// The kind is the whole identity: what the run was started *on* reaches the strip
    /// as `current` and `note` as the work happens, so there is no separate field for
    /// what the user picked (`label`), which the strip never drew.
    pub fn start(self: &Arc<Self>, kind: &str) -> Option<JobHandle> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut entries = self.entries.lock().unwrap();
        if entries
            .iter()
            .any(|e| !e.info.finished && e.info.kind == kind)
        {
            return None;
        }
        entries.push(Entry {
            info: JobInfo {
                id,
                kind: kind.to_string(),
                done: 0,
                total: 0,
                current: "starting…".into(),
                note: String::new(),
                finished: false,
                cancelled: false,
                started_at: now_secs(),
                finished_at: 0,
            },
            cancel: cancel.clone(),
        });
        // Keep the recent-finished list bounded so the strip stays readable.
        const KEEP_FINISHED: usize = 8;
        let finished: Vec<u64> = entries
            .iter()
            .filter(|e| e.info.finished)
            .map(|e| e.info.id)
            .collect();
        if finished.len() > KEEP_FINISHED {
            let drop_upto = finished.len() - KEEP_FINISHED;
            let drop: Vec<u64> = finished.iter().copied().take(drop_upto).collect();
            entries.retain(|e| !drop.contains(&e.info.id));
        }
        Some(JobHandle {
            id,
            jobs: self.clone(),
            cancel,
            nested: false,
        })
    }

    fn patch(&self, id: u64, f: impl FnOnce(&mut JobInfo)) {
        let mut entries = self.entries.lock().unwrap();
        if let Some(e) = entries.iter_mut().find(|e| e.info.id == id) {
            f(&mut e.info);
        }
    }

    pub fn snapshot(&self) -> Vec<JobInfo> {
        let entries = self.entries.lock().unwrap();
        entries.iter().map(|e| e.info.clone()).collect()
    }

    /// Stop one job. The work loop notices on its next item.
    pub fn cancel(&self, id: u64) {
        let mut entries = self.entries.lock().unwrap();
        if let Some(e) = entries.iter_mut().find(|e| e.info.id == id) {
            e.cancel.store(true, Ordering::Relaxed);
            e.info.cancelled = true;
            e.info.note = "stopping…".into();
        }
    }

    /// Lock/nuke: every running job is told to stop right now. Network fetches
    /// already in flight land nowhere, because the vault connection is closed
    /// and each loop re-checks `opened`.
    pub fn cancel_all(&self) {
        let mut entries = self.entries.lock().unwrap();
        for e in entries.iter_mut() {
            if !e.info.finished {
                e.cancel.store(true, Ordering::Relaxed);
                e.info.cancelled = true;
            }
        }
    }

    pub fn clear(&self) {
        self.entries.lock().unwrap().clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_job_per_kind_and_progress_visible() {
        let jobs = Arc::new(Jobs::default());
        let bm = jobs.start("bookmarks").expect("first starts");
        assert!(jobs.start("bookmarks").is_none(), "same kind is refused");
        assert!(
            jobs.start("games").is_some(),
            "different kind runs alongside"
        );

        bm.set_progress(3, 10, "https://x/post/3");
        let snap = jobs.snapshot();
        let running = snap.iter().find(|j| j.kind == "bookmarks").unwrap();
        assert_eq!(running.done, 3);
        assert_eq!(running.total, 10);
        assert_eq!(running.current, "https://x/post/3");
        assert!(!running.finished);

        bm.finish("10 imported");
        let next = jobs.start("bookmarks");
        assert!(next.is_some(), "kind frees up after finish");
        let snap = jobs.snapshot();
        let live: Vec<&str> = snap
            .iter()
            .filter(|j| !j.finished)
            .map(|j| j.kind.as_str())
            .collect();
        assert_eq!(live, vec!["games", "bookmarks"]);
    }

    #[test]
    fn nested_worker_cannot_destroy_the_owner_counts() {
        // #49: an 85-item batch re-fetch showed "0/1" for its whole run because
        // the per-item worker wrote progress on the parent's own handle.
        let jobs = Arc::new(Jobs::default());
        let job = jobs.start("enrich").expect("first starts");
        let id = job.id;
        job.set_progress(0, 85, "item-1");

        let inner = job.child();
        inner.set_progress(0, 1, "https://example.org/post/1");
        inner.set_note("ignored");

        let snap = jobs.snapshot();
        let j = snap.iter().find(|j| j.id == id).unwrap();
        assert_eq!(j.done, 0);
        assert_eq!(j.total, 85, "the batch denominator survives");
        assert_eq!(j.current, "item-1", "and so does the item the batch names");
        assert_eq!(j.note, "", "a nested worker may not rewrite the job note");

        // the owner moving on takes the strip's item line to the next item
        drop(snap);
        job.set_progress(1, 85, "item-2");
        let snap = jobs.snapshot();
        let j = snap.iter().find(|j| j.id == id).unwrap();
        assert_eq!(j.done, 1);
        assert_eq!(j.current, "item-2");

        // Stop still reaches the nested worker
        jobs.cancel(id);
        assert!(inner.cancelled());
    }

    /// #60's measured line for the deleted `sub_*` detail: with the nested numbers gone
    /// out of the wire, a batch re-fetch still says which item it is on. The strip draws
    /// two lines per row — `current` (the item) and `note` (the sentence) — so those are
    /// what the batch has to carry, and a worker inside one item must not move either.
    #[test]
    fn a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs() {
        let jobs = Arc::new(Jobs::default());
        let job = jobs.start("enrich").expect("first starts");
        job.set_note("re-fetching every source");
        let id = job.id;

        // item 2 of 85, and its per-source worker: the shape `re_enrich_items` runs
        job.set_progress(1, 85, "item-2");
        let worker = job.child();
        worker.set_progress(0, 1, "https://example.org/post/1");

        let row = jobs
            .snapshot()
            .into_iter()
            .find(|j| j.id == id)
            .expect("the batch has a row");
        assert_eq!(
            row.current, "item-2",
            "the strip's item line names the item"
        );
        assert_eq!(
            row.note, "re-fetching every source",
            "…and the sentence says what is being done to it"
        );
        assert_eq!(
            (row.done, row.total),
            (1, 85),
            "with the batch's own counts"
        );

        job.finish("84 of 85 items done · 1 item(s) failed");
        let row = jobs
            .snapshot()
            .into_iter()
            .find(|j| j.id == id)
            .expect("a finished row stays");
        assert!(row.finished);
        assert_eq!(row.current, "", "a finished run stops naming an item");
        assert!(
            row.note.contains("84 of 85"),
            "and says what it did instead: {}",
            row.note
        );
    }

    /// The four deleted fields (`label`, `sub_done`, `sub_total`, `sub_current`) stay
    /// deleted: each was a second copy of something the screen already drew, and this
    /// pins the whole key set of the row so re-adding one is a failing test rather than
    /// a quiet return. `EnrichReport` keeps its own unread `images_found` — #60 names
    /// `ClipReport` only — so a sweep for unread wire fields has more to find.
    #[test]
    fn the_job_row_carries_no_second_copy_of_a_fact() {
        let jobs = Arc::new(Jobs::default());
        let job = jobs.start("clip").expect("first starts");
        job.set_progress(0, 1, "https://example.org/post/1");
        let row = serde_json::to_value(
            jobs.snapshot()
                .into_iter()
                .next()
                .expect("the clip job has a row"),
        )
        .expect("a job row serialises");
        let mut keys: Vec<&str> = row
            .as_object()
            .expect("a job row is an object")
            .keys()
            .map(|k| k.as_str())
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            vec![
                "cancelled",
                "current",
                "done",
                "finished",
                "finishedAt",
                "id",
                "kind",
                "note",
                "startedAt",
                "total",
            ],
            "every key the job row sends"
        );
    }

    #[test]
    fn cancel_reaches_the_work_loop() {
        let jobs = Arc::new(Jobs::default());
        let job = jobs.start("updates").unwrap();
        assert!(!job.cancelled());
        let id = jobs.snapshot()[0].id;
        jobs.cancel(id);
        assert!(job.cancelled());

        let other = jobs.start("clip").unwrap();
        jobs.cancel_all();
        assert!(other.cancelled());
        assert_eq!(jobs.snapshot().iter().filter(|j| j.cancelled).count(), 2);
    }
}
