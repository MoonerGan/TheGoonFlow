// The query box's completion arithmetic, run for real. There is no JS test runner here, so
// this is a plain node script: `node tools/query-suggest-check.js`.
//
// It exists because #95's two rules are the kind that read fine and behave wrong: taking a
// candidate **replaces** the token under the caret, and a field candidate (`sub:`) is the one
// kind that must not be followed by a space — a space ends the token, and then the value the
// operator means to type becomes a second term. Neither rule is visible from the markup, and
// the keyboard rule (up/down wrap at both ends) is worse still.
import { completable, completeToken, moveActive, partialToken } from "../apps/desktop/src/lib/query-suggest.ts";

let fails = 0;
let total = 0;
const eq = (got, want, what) => {
  total += 1;
  const ok = Object.is(got, want);
  if (!ok) fails += 1;
  console.log(`${ok ? "ok  " : "FAIL"} ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
};
const row = (token, kind = "tag") => ({ token, kind, count: 1 });

// The token under the caret is what follows the last space. A quoted phrase has a space
// inside it, so the split lands in the middle of it — which is why the box stops offering
// anything once the partial token holds a quote, rather than completing half a phrase.
eq(partialToken("big_breasts sub:ta"), "sub:ta", "the token after one space");
eq(partialToken("sub:"), "sub:", "a colon mid-typing is part of the token");
eq(partialToken("sub:tag "), "", "a closed token offers nothing");
eq(partialToken('circle:"Red Garden"'), 'Garden"', "a quoted phrase splits inside itself");
eq(partialToken(""), "", "an empty box");

// Taking a candidate replaces the token, keeps everything typed before it, and closes the
// token — except for a field word, which has to stay open for its value.
eq(completeToken("source:ehentai pa", row("paizuri")), "source:ehentai paizuri ", "a tag closes with a space");
eq(completeToken("pai", row("paizuri")), "paizuri ", "a token typed alone");
eq(completeToken("sub", row("sub:", "field")), "sub:", "a field word leaves the token open");
eq(completeToken("-sub", row("-sub:", "field")), "-sub:", "the minus is part of the token");
eq(completeToken("big_breasts sub:ta", row("sub:tag")), "big_breasts sub:tag ", "the words before it survive");
eq(completeToken("tag:", row("tag:")), "tag: ", "a keyword closes");

// A comparison is not a word. `size>100mb` names a fact and a threshold; its value is a number,
// a date or a duration, and the app refuses to invent those as candidates, so asking about it
// costs a read over the whole result and can only answer with a sentence nobody asked for (#95).
eq(completable("size>100mb"), false, "a size threshold being typed");
eq(completable("length<2:00"), false, "a duration the other way round");
eq(completable('Garden"'), false, "a quoted phrase mid-typing");
eq(completable(""), false, "an empty token");
eq(completable("sub:ta"), true, "a field and the start of its value");
eq(completable("pai"), true, "a bare word");

// Up/down wrap, so the far end of the list is one keystroke away from the near end, and the
// first ArrowDown from nothing highlighted enters the list rather than skipping the first row.
const three = [row("a"), row("b"), row("c")];
eq(moveActive(-1, 1, three), 0, "down from nothing enters at the top");
eq(moveActive(-1, -1, three), 2, "up from nothing enters at the bottom");
eq(moveActive(0, -1, three), 2, "up past the top wraps to the bottom");
eq(moveActive(2, 1, three), 0, "down past the bottom wraps to the top");
eq(moveActive(1, 1, three), 2, "one step down the middle");
eq(moveActive(-1, 1, []), -1, "an empty list has nothing to highlight");

console.log(fails === 0 ? `${total} arithmetic cases OK` : `${fails} FAILED of ${total}`);
process.exit(fails === 0 ? 0 : 1);
