import type { Suggestion } from "./api";

/** The token the caret sits in: everything after the last space. A quoted phrase contains
 *  a space and is one token, so this is deliberately the same split the chip row uses. */
export function partialToken(text: string): string {
  return text.slice(text.lastIndexOf(" ") + 1);
}

/** The box's text once a candidate is taken: the token under the caret is **replaced**, not
 *  appended to, which is what makes a click on a suggestion finish the word instead of
 *  writing a second one next to it.
 *
 *  A `field` candidate (`sub:`) is the one kind that does not close the token: the value is
 *  still to come, and it has to keep typing inside the same word. A space after `sub:` makes
 *  it two terms — a field with nothing in it and a bare word — which is not what was
 *  offered. */
export function completeToken(text: string, row: Suggestion): string {
  const head = text.slice(0, text.lastIndexOf(" ") + 1);
  return row.kind === "field" ? `${head}${row.token}` : `${head}${row.token} `;
}

/** Whether this token is a word anything could complete. A comparison (`size>100mb`,
 *  `length<2:00`) is not a word: its value is a number, a date or a duration, and this app
 *  refuses to invent those as candidates (invariant 27). Asking anyway costs a read over the
 *  whole result on every keystroke and can only answer with a sentence nobody asked for (#95). */
export function completable(token: string): boolean {
  return token !== "" && !token.includes('"') && !/[<>]/.test(token);
}

/** Up/down through the list, wrapping at both ends so the ends are reachable from each
 *  other without holding the key down (#95: the box only ever had Enter). */
export function moveActive(index: number, delta: number, rows: Suggestion[]): number {
  if (rows.length === 0) return -1;
  const at = index + delta;
  return at < 0 ? rows.length - 1 : at >= rows.length ? 0 : at;
}
