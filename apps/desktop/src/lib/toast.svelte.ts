// A message about *something that just happened* is a toast: it appears, names what
// happened, and leaves by itself. Persistent *state* stays in the panel that owns it.
//
// A toast may carry a `detail` — the long text that does not belong on screen or in a
// strip (#88). Clicking the toast opens it in a modal; the detail is never written to a
// file or a log.
//
// Privacy: a toast can name an item, a site or a path, so `endVaultSession()` clears
// the stack with the media cache. Nothing here is ever persisted.

export type ToastKind = "info" | "warn" | "bad";

export type Toast = {
  id: number;
  text: string;
  kind: ToastKind;
  /** Long text behind the one line: rows, paths, reasons. Screen-only. */
  detail?: string[];
};

const DEFAULT_MS = 9000;
const WARN_MS = 12000;
const MAX_ON_SCREEN = 4;

const live = $state<Toast[]>([]);
const timers = new Map<number, ReturnType<typeof setTimeout>>();
let seq = 0;

function remove(id: number): void {
  const t = timers.get(id);
  if (t !== undefined) clearTimeout(t);
  timers.delete(id);
  const at = live.findIndex((x) => x.id === id);
  if (at >= 0) live.splice(at, 1);
  if (open?.id === id) open = null;
}

function arm(id: number, ms: number): void {
  const old = timers.get(id);
  if (old !== undefined) clearTimeout(old);
  // ms <= 0 means "stays until dismissed": for a message with an action in it.
  if (ms > 0) timers.set(id, setTimeout(() => remove(id), ms));
  else timers.delete(id);
}

/** Two messages are the same message when both its line and its detail match. The detail
 *  matters (#88): two finished runs of one kind print the same short line - `bulk store:
 *  stopped` - and mean different things, so a toast that swallowed the second run's rows
 *  into the first one's click would hand the user the wrong numbers. */
function sameDetail(a: string[] | undefined, b: string[] | undefined): boolean {
  if (!a?.length && !b?.length) return true;
  if (!a || !b || a.length !== b.length) return false;
  return a.every((x, i) => x === b[i]);
}

/**
 * Show one line. The same sentence *with the same detail* is one toast, re-timed rather
 * than stacked. `detail` lines belong to the modal, not to the strip or the toast line.
 */
export function toast(
  text: string,
  kind: ToastKind = "info",
  ms?: number,
  detail?: string[],
): void {
  const line = String(text ?? "").trim();
  if (!line) return;
  const ttl = ms ?? (kind === "info" ? DEFAULT_MS : WARN_MS);
  const rows = detail?.map((d) => String(d)).filter((d) => d.length > 0);
  const same = live.find((x) => x.text === line && sameDetail(x.detail, rows));
  if (same) {
    // The click already holds these lines, so only the timer moves. Nothing is appended:
    // growing a detail across calls would mix two runs into one list.
    arm(same.id, ttl);
    return;
  }
  const id = ++seq;
  live.push({ id, text: line, kind, detail: rows?.length ? rows : undefined });
  arm(id, ttl);
  while (live.length > MAX_ON_SCREEN) remove(live[0].id);
}

export const info = (text: string, detail?: string[]): void =>
  toast(text, "info", undefined, detail);
export const warn = (text: string, detail?: string[]): void =>
  toast(text, "warn", undefined, detail);
export const bad = (text: string, detail?: string[]): void =>
  toast(text, "bad", undefined, detail);
/** Stays until the user closes it (a warning that needs a decision). */
export const sticky = (text: string, kind: ToastKind = "warn"): void => toast(text, kind, 0);

export function dismissToast(id: number): void {
  remove(id);
}

/** The modal. One at a time; opening it stops the toast from timing out underneath. */
let open = $state<Toast | null>(null);

export function openToastDetails(id: number): void {
  const t = live.find((x) => x.id === id);
  if (!t) return;
  if (!t.detail?.length) {
    remove(id);
    return;
  }
  timers.get(id) !== undefined && clearTimeout(timers.get(id)!);
  timers.delete(id);
  open = t;
}

export function closeToastDetails(): void {
  if (!open) return;
  const t = open;
  open = null;
  arm(t.id, t.kind === "info" ? DEFAULT_MS : WARN_MS);
}

export function clearToasts(): void {
  open = null;
  for (const id of [...live.map((x) => x.id)]) remove(id);
}

export const toasts = {
  get list(): Toast[] {
    return live;
  },
  get open(): Toast | null {
    return open;
  },
};
