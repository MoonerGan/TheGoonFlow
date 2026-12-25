# Text

The standard, in the shape it asks for.

## Rules

1. UI text is the shortest thing that is still true.
2. Over-expository text becomes a tooltip, or goes away.
3. A tooltip explains; it does not repeat the line it hangs on.
4. A failure is one line. Its long reason opens on click, and is never written to a
   file, a strip or a log.
5. Commit messages are five words or fewer. No detail, no rationale.
6. Code comments say what the code cannot say — a reason, a trap, an invariant. Not a
   restatement.
7. Replies to the operator follow the same rule: short unless the task needs length.
   Numbers, verdicts and blockers come first.
8. Long text is allowed where the task asks for it: a plan, a report, a document. That
   is an exception, not a default.
9. One action, one answer. Running work is shown by the activity strip; its result is one
   line in the corner; the long version opens on click. Nothing announces the same action
   twice, and nothing explains in a toast what a tooltip already says.
10. An issue title is the fact, in words a stranger would use: what is wrong, or what is
    wanted. Not where it came from, not who asked, not the date, not a step number. The
    provenance goes in the body.

## Applying it

- A paragraph under a control → `title` on that control.
- A paragraph beside a job's result → a toast, click for detail.
- A queue that was a button → type it in the query box.
- A panel that only explained itself → delete it.
- A button that names one internal step of the work → the word for what the person is
  waiting for. The unlock button says `Opening…`, not `Deriving key…`: the label is up
  2 782 ms across a real press (`%TEMP%\goon-dev\label2.log`), and the key derivation is
  one part of that, not the whole of it.
- A title that explains where the ask came from → the ask moves to the body, the title
  keeps the fact. `Sorting by a measured fact takes ~0.55 s a page at 100k items; sorting
  by a column takes 20 ms` (#97), not `Per the operator: sorting is slow (raised 2026-12-20)`.

## Checks

- `node tools/char-audit.js` counts citations and un-measured statements; compare
  against the recorded baseline rather than zero.
- The title standard is read, not run: `gh issue list --json title` and look. A title that
  needs a second sentence to be understood is the failure.
- A UI claim needs a live probe (`tools/filter-ui-probe.js`) or it is marked
  *not measured*.
