// #123: how long a slide stays up.
//
// The ruling: the pace belongs to **this session** and nothing is stored, a picture and a video are
// paced the same, the unit is seconds, and the bounds are `> 0` and `<= 300` with 4 s still the
// default. All of that is here, in one pure function, because the number also has to survive being
// typed: a field hands over a string, an emptied field hands over "", and a paste can hand over
// "-3" or "1e9".
//
// A clamp would be the quiet wrong answer. Somebody who types 600 means ten minutes; clamped to 300
// they get five seconds and no indication the app disagreed, so an out-of-range value is refused and
// says why, and the pace that is already running stays where it was.
//
// Nothing here touches storage, and nothing here should: `playback.svelte.ts` writes its three
// switches into the vault, and the ruling says a slide pace is a property of the run in hand, not of
// the library. A future global default is a second decision, not an import to add here.
export const SLIDE_DEFAULT_SECONDS = 4;
export const SLIDE_MAX_SECONDS = 300;

export type SlidePace = { ok: true; seconds: number } | { ok: false; note: string };

/** The bounds stated once, so a message and its rule cannot drift apart. */
const TOO_LONG = `the most a slide will hold is ${SLIDE_MAX_SECONDS} s`;
const TOO_SHORT = "a slide has to last longer than 0 s";

/**
 * Reads what a person typed as a running pace. A number is checked by range; a string is checked for
 * spelling first, because `Number("1e9")` is a number and `Number("0x10")` is 16 — both are things a
 * person could paste, and a range test alone would accept them while the field still shows the
 * spelling that was typed. Digits and nothing else is the accepted spelling, so what runs is what is
 * on screen.
 */
export function slidePace(raw: string | number): SlidePace {
  if (typeof raw === "number") {
    if (!Number.isFinite(raw)) return { ok: false, note: "that is not a number of seconds" };
    if (!Number.isInteger(raw)) return { ok: false, note: "whole seconds only" };
    if (raw <= 0) return { ok: false, note: TOO_SHORT };
    if (raw > SLIDE_MAX_SECONDS) return { ok: false, note: TOO_LONG };
    return { ok: true, seconds: raw };
  }
  const text = raw.trim();
  if (text === "") return { ok: false, note: "type a number of seconds" };
  if (!/^\d+$/.test(text)) return { ok: false, note: `"${text}" is not a whole number of seconds` };
  const n = Number(text);
  if (n <= 0) return { ok: false, note: TOO_SHORT };
  if (n > SLIDE_MAX_SECONDS) return { ok: false, note: TOO_LONG };
  return { ok: true, seconds: n };
}

/** Milliseconds for the timer, from the one value the field shows. */
export function slideIntervalMs(seconds: number): number {
  return seconds * 1000;
}
