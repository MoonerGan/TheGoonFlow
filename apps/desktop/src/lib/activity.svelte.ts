//! Live activity: imports and update checks run as backend jobs, and the UI
//! polls them so you can watch work happen (and stop it) instead of waiting on
//! a blocked toolbar.

import { cancelJob, listJobs, type JobInfo } from "./api";

export const activity = $state<{ jobs: JobInfo[] }>({ jobs: [] });

/** Bumps whenever a job started/finished or its current item/progress moved.
 * Views subscribe with onActivityChange() to re-read the grid — which is what
 * makes items visibly arrive while an import is still running. */
export const activityTick = $state({ n: 0 });

let timer: ReturnType<typeof setInterval> | null = null;
let pollErrors = 0;
let lastJobsJson = "";
/** so we refresh again a beat after the last progress bump */
let lastNotifyAt = 0;
const listeners = new Set<() => void>();

export function onActivityChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function notify() {
  activityTick.n += 1;
  lastNotifyAt = Date.now();
  for (const fn of listeners) fn();
}

async function poll() {
  try {
    const jobs = await listJobs();
    pollErrors = 0;
    const json = JSON.stringify(jobs);
    if (json !== lastJobsJson) {
      lastJobsJson = json;
      activity.jobs = jobs;
      notify();
    } else if (jobs.some((j) => !j.finished) && Date.now() - lastNotifyAt > 1500) {
      // long fetch pauses between items — still refresh the grid periodically
      notify();
    }
  } catch {
    // Vault may be locked/nuke'd while polling; stop hammering if it keeps failing.
    pollErrors += 1;
    if (pollErrors > 5 && timer !== null) {
      clearInterval(timer);
      timer = null;
      activity.jobs = [];
    }
  }
}

export function startWatching() {
  if (timer !== null) return;
  void poll();
  // 800 ms while something runs; slows to ~4 s while idle so a long-running
  // app doesn't burn cycles, but a job started from elsewhere is still seen.
  let idleTicks = 0;
  timer = setInterval(() => {
    if (activity.jobs.some((j) => !j.finished)) {
      idleTicks = 0;
      void poll();
      return;
    }
    idleTicks += 1;
    if (idleTicks <= 1 || idleTicks % 5 === 0) void poll();
  }, 800);
}

export function stopWatching() {
  if (timer !== null) {
    clearInterval(timer);
    timer = null;
  }
}

export function stopJob(id: number) {
  void cancelJob(id).catch(() => {});
}

/**
 * A job the UI has just asked the backend to start. While the app is idle the strip
 * is polled every ~4 s, which is fine for a job that runs for minutes and wrong for
 * one that runs for seconds: the row with its **Stop** control may never appear, and a
 * job the user cannot reach a Stop button for is not really cancellable, whatever the
 * backend says. So after starting a job we ask once immediately and then poll briskly
 * until the backend confirms it is running (or gives up: it may already have
 * finished, which is a legitimate answer).
 *
 * This does not fake anything in the strip — every row still comes from `list_jobs`.
 * It only decides *when* to ask.
 */
export function noteJobStart(kind: string): void {
  void poll();
  let tries = 0;
  const burst = setInterval(() => {
    tries += 1;
    void poll();
    const last = activity.jobs.filter((j) => j.kind === kind).at(-1);
    if ((last !== undefined && !last.finished) || tries >= 12) clearInterval(burst);
  }, 200);
}

/** "running" | "finished" | "cancelled" | "idle" per job kind, for buttons
 * that must not start a second job of the same kind.
 *
 * Careful using this to *disable* something: it reports the last job of that kind
 * the snapshot holds, and the backend keeps finished rows there until some new job
 * prunes them (`KEEP_FINISHED` in jobs.rs), so `"cancelled"` here can mean "ended
 * cancelled a while ago" just as easily as "stopping now". A control that must come
 * back on its own when the work ends has to ask `jobRunning`/`jobStopping` instead,
 * which only ever answer about an **unfinished** job (#73). */
export function jobState(kind: string): "running" | "cancelled" | "finished" | "idle" {
  const j = activity.jobs.filter((x) => x.kind === kind).at(-1);
  if (!j) return "idle";
  if (!j.finished) return j.cancelled ? "cancelled" : "running";
  return j.cancelled ? "cancelled" : "finished";
}

/** Is a job of this kind **unfinished right now** — running, or Stop pressed and not
 *  yet given up? Unlike [`jobState`], this never answers from a finished row, so it
 *  goes back to false by itself the moment the work ends: which is what a button that
 *  disables itself needs. The protection a second run needs is not lost either — the
 *  backend refuses a second job of the same kind while one is unfinished (`jobs.rs`)
 *  and says so in its own sentence, so a real race is answered with words rather than
 *  with a dead button. (#73) */
export function jobRunning(kind: string): boolean {
  return activity.jobs.some((j) => j.kind === kind && !j.finished);
}

/** Unfinished **and** cancelled: Stop was pressed and the job has not given up yet —
 *  bytes are still in flight until its last item notices. `jobState` collapses this
 *  and "finished, ended cancelled" into one `"cancelled"`, which is why a stopping
 *  label has to read this instead (#73). */
export function jobStopping(kind: string): boolean {
  return activity.jobs.some((j) => j.kind === kind && !j.finished && j.cancelled);
}

/** What an **unfinished** job of this kind says it is doing, or `null` when none is
 *  running. Multi-phase jobs write a new note as they move on, and a control that names
 *  the phase has to read it rather than guess: #73's *Store selected* spends minutes
 *  classifying before it asks for a single byte (measured in TESTING item 54), so a
 *  button that read only `jobRunning` would say `Storing…` while nothing was being
 *  stored — the same class of lie as saying it with no job at all. */
export function jobPhase(kind: string): string | null {
  const j = activity.jobs.filter((x) => x.kind === kind && !x.finished).at(-1);
  return j ? j.note : null;
}

/** The note #73's bulk store writes while it is classifying instead of fetching — a mirror
 *  of `bulkstore::PHASE_EXAMINING`. The strip prints that note verbatim, so a button that
 *  compares against this constant can only ever say what the strip is already saying. */
export const STORE_PHASE_EXAMINING = "examining the selection first";

/**
 * What the activity strip prints for a job. Every kind the backend starts is
 * listed here: `bookmarks`, `games`, `images`, `videos`, `enrich`, `updates`
 * (lib.rs), plus `clip` (both clip doors: lib.rs `clip_url` and the companion API),
 * `matches`, `video`, `extract`, `image` (lib.rs; #53's one-picture store),
 * `store` (#73's *Store selected* bulk action, one job over the whole match set)
 * and `facts` (#76 stage S7: *Measure my files*).
 *
 * An unknown kind falls back to its own name, never to a label that belongs to a
 * different job - that is what made an extension clip read as `updates: clipped …`.
 */
const JOB_LABELS: Record<string, string> = {
  bookmarks: "bookmarks",
  games: "games",
  images: "images",
  videos: "videos",
  enrich: "re-fetching",
  updates: "update check",
  clip: "clip",
  matches: "match search",
  video: "video store",
  extract: "extract",
  image: "picture store",
  store: "bulk store",
  facts: "measuring",
};

export function jobLabel(j: JobInfo): string {
  const kind = JOB_LABELS[j.kind] ?? j.kind;
  if (j.finished) return `${kind}: ${j.note || "done"}`;
  if (j.cancelled) return `${kind}: stopping\u2026`;
  if (j.total > 0) return `${kind} ${j.done}/${j.total}`;
  return `${kind}: ${j.note || j.current || "working"}`;
}
