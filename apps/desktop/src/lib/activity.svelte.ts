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
 * that must not start a second job of the same kind. */
export function jobState(kind: string): "running" | "cancelled" | "finished" | "idle" {
  const j = activity.jobs.filter((x) => x.kind === kind).at(-1);
  if (!j) return "idle";
  if (!j.finished) return j.cancelled ? "cancelled" : "running";
  return j.cancelled ? "cancelled" : "finished";
}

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
