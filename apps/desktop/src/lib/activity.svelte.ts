//! Live activity: imports and update checks run as backend jobs, and the UI
//! polls them so you can watch work happen (and stop it) instead of waiting on
//! a blocked toolbar.

import { cancelJob, listJobs, type BulkStoreReport, type JobInfo } from "./api";
import { toast, type ToastKind } from "./toast.svelte";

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
      claimViewAnswered(jobs);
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

/** A run whose answer the view prints itself, because its own command returns its sentence
 *  (#88: one answer per action). The claim is a *kind* and lives only until the job it belongs
 *  to has been seen: a job of the same kind the app did not start - a clip from the browser
 *  extension - is still announced by the strip, because nothing claimed it. */
const claimedKinds = new Set<string>();

/** The job ids the last snapshot held. With `announced` this is what turns a claim about a
 *  kind into a claim about one job. */
const seenJobs = new Set<number>();

/** Is the next published snapshot the first this session will see? */
let firstSnapshot = true;

/** Spends the claims on the jobs they belong to: a job of a claimed kind that was not in the
 *  previous snapshot is one this view started, so it is marked told before the snapshot is
 *  published and the strip's own effect never sees it. The claim is spent on the first new job
 *  of that kind, running or finished, so it never silences the kind for good — a later run the
 *  app did not start is announced again.
 *
 *  Runs before the snapshot is published, which is the only reason the order works. */
function claimViewAnswered(jobs: JobInfo[]): void {
  if (firstSnapshot && jobs.length > 0) {
    firstSnapshot = false;
    // Jobs already finished when this session first saw the ledger are history,
    // not news (#88): the backend keeps finished rows, so after a reload or a
    // restart the strip would otherwise announce an old run as if it had just
    // ended — and a finished refused run announced by the strip reads bare
    // `bulk store: done`, the kick-back's exact complaint through the reload door.
    // A run that ends while the app is watching still appears unfinished first and
    // is announced when it ends; an empty first snapshot (locked vault) keeps the
    // marking armed for the ledger that actually arrives.
    for (const j of jobs) if (j.finished) announced.add(j.id);
  }
  for (const kind of [...claimedKinds]) {
    const mine = jobs.filter((j) => j.kind === kind && !seenJobs.has(j.id));
    if (mine.length === 0) continue;
    for (const j of mine) announced.add(j.id);
    claimedKinds.delete(kind);
  }
  seenJobs.clear();
  for (const j of jobs) seenJobs.add(j.id);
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
 *
 * `viewAnswers` is the caller saying "my own command returns this job's answer, and I
 * print it", so the strip keeps quiet about that job (#88) - for this job, not for the kind.
 */
export function noteJobStart(kind: string, viewAnswers = false): void {
  if (viewAnswers) claimedKinds.add(kind);
  void poll();
  let tries = 0;
  const burst = setInterval(() => {
    tries += 1;
    void poll();
    const last = activity.jobs.filter((j) => j.kind === kind).at(-1);
    if (last !== undefined && !last.finished) {
      clearInterval(burst);
      return;
    }
    if (tries < 12) return;
    clearInterval(burst);
    // Nothing of this kind ever showed up: the action started nothing (a refusal), or its
    // job was over before the first poll. Either way the claim is spent or worthless, and
    // must not outlive this action and hush some later run of the same kind.
    claimedKinds.delete(kind);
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

export function jobKind(kind: string): string {
  return JOB_LABELS[kind] ?? kind;
}

export function jobLabel(j: JobInfo): string {
  const kind = jobKind(j.kind);
  if (j.finished) return `${kind}: ${j.note || "done"}`;
  if (j.cancelled) return `${kind}: stopping\u2026`;
  if (j.total > 0) return `${kind} ${j.done}/${j.total}`;
  return `${kind}: ${j.note || j.current || "working"}`;
}

/**
 * Jobs whose end has already been announced (#88). Module-level, so switching tabs
 * does not re-toast a job that finished while another view was open: a remounted
 * view has a fresh ActivityBar, and it must not get a say in what already happened.
 */
const announced = new Set<number>();

/** A note this long is a report, not a line: it goes behind the click. Measured on
 *  this app's own notes — the shortest multi-part one starts at 96 characters. */
const LINE_MAX = 60;

/** Is this note too long to be one line? */
function isReport(note: string): boolean {
  return note.length > LINE_MAX || note.includes(" — ");
}

/**
 * The one line a finished run gets on screen (#88): its own sentence when that sentence
 * is a line, and the outcome word when it is a report. The word never overstates —
 * `stopped` is printed for a run that ended cancelled however much it got done — and the
 * full sentence stays available behind the click.
 *
 * `warned` is the operator's #88 kick-back in one rule: when a report is shortened and the
 * run was *not* clean, a bare `done` read as a clean finish and only the border colour said
 * otherwise. The words carry the warning now; the border is decoration.
 */
export function answerLine(
  kind: string,
  note: string,
  cancelled = false,
  warned = false,
): string {
  const outcome = cancelled
    ? "stopped"
    : warned
      ? "done, with a warning"
      : "done";
  if (isReport(note)) return `${jobKind(kind)}: ${outcome}`;
  return note || `${jobKind(kind)}: ${outcome}`;
}

/**
 * The one line a finished *Store selected* run gets (#88). Its report sentence carries the
 * counts but is a report, and shortening it to `done` was the complaint — the operator saw
 * `bulk store: done` for a run that refused six of nine selections. The typed counts from
 * the report make the line instead, and the full sentence stays behind the click. If the
 * counts themselves overflow a line, `answerLine` shortens this and the warn tone makes
 * that shortening read `done, with a warning` rather than a clean word.
 */
export function storeAnswerLine(r: BulkStoreReport): string {
  const bits: string[] = [];
  if (r.stored) bits.push(`${r.stored} stored`);
  if (r.refused) bits.push(`${r.refused} refused`);
  if (r.already) bits.push(`${r.already} already`);
  if (r.notes.length)
    bits.push(r.notesTruncated ? "some with a note" : `${r.notes.length} with a note`);
  return bits.length ? `bulk store: ${bits.join(", ")}` : r.summary;
}

/**
 * The one answer a finished run gets on screen (#88): the short line, and everything long
 * about that run — its own sentence and its per-item rows — behind the click. This is the
 * whole rule in one place, so no view writes its own long toast line.
 *
 * `stopped` is whether the run ended cancelled. The command that ran it knows this and
 * says so in its report, so callers pass it in: reading the strip's own row instead would
 * guess from a poll that may not have refreshed yet, and a stopped run printed as `done`
 * is a wrong answer on screen. The `tone` reaches the line the same way: a run answered
 * as a warning never shortens to a bare `done` (#88).
 */
function runAnswer(
  kind: string,
  sentence: string,
  lines: string[],
  tone: ToastKind,
  stopped: boolean,
): void {
  const line = answerLine(kind, sentence, stopped, tone === "warn");
  // The modal lists its lines keyed by the line itself, so the same line twice is a
  // duplicate key and the render dies with the toast hidden and nothing open. The
  // sentence is prepended here, and callers sometimes carry it in `lines` too (the
  // store report passes its whole sentence plus its rows), so the set is the rule:
  // a detail line appears once, in first-seen order.
  const extra = [...new Set([sentence, ...lines].filter((s) => s && s !== line))];
  toast(line, tone, 12_000, extra.length ? extra : undefined);
}

/**
 * The answer a view prints for a job it started and waited for (#88). One answer per
 * action: marking the job announced here is what keeps the strip from also announcing
 * it, and `noteJobStart(kind, true)` is what keeps the order right when the poll sees
 * the job finish before this call happens. Without `stopped`, the ledger row is the only
 * clue that the run was cancelled — a guess this function would rather not make.
 */
export function answerJob(
  kind: string,
  note: string,
  lines: string[] = [],
  tone: ToastKind = "info",
  stopped?: boolean,
): void {
  const j = activity.jobs.filter((x) => x.kind === kind).at(-1);
  if (j?.finished) announced.add(j.id);
  runAnswer(kind, note, lines, tone, stopped ?? j?.cancelled === true);
}

/** The finished jobs this session has not been told about yet, marked as told. A run the view
 *  answered itself is already in `announced` (see `claimViewAnswered`), so it never shows up
 *  here: the user is told once per action, not twice. */
export function takeUnannounced(jobs: JobInfo[]): JobInfo[] {
  const out: JobInfo[] = [];
  for (const j of jobs) {
    if (!j.finished || announced.has(j.id)) continue;
    announced.add(j.id);
    out.push(j);
  }
  return out;
}
