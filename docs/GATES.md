# Gate tiers, batching, and the falsification catalogue

The whole working flow, in one place. `AGENTS.md` (global and repo) points here; the honesty
rules stay in `docs/DEVELOPMENT.md` invariant 42; `tools/gate.ps1` and `tools/mutate.js`
implement it. Approved by the operator 2026-12-31 after #125 and #60 were measured.

Baseline this replaced, measured on those two cards: 3 whole-workspace runs and 3 whole-workspace
clippy runs across two cards, 501 s of falsification runs on one card, 45-50 machine minutes per
card — two thirds of it duplicate runs of a gate that had already answered. Numbers for the new
flow are reported per push below, and an escaped regression is counted too, so the quality cost is
a number and not a feeling.

## 1. Three tiers: which gate runs when

| tier | what runs | cost | when |
| --- | --- | --- | --- |
| 1 | `tools/gate.ps1 -Tier 1` — `cargo fmt --check`, `ctrl-scan`, `char-audit` (tracked tree; a second row for new untracked files) + `char-audit --self-check`, `command-readers`, `job-kind-check` + `--self-check`, `extension-check --self-check`, `doc-headings` + `--self-check`, `wire-readers --self-check`, `query-suggest-check`, `slide-pace-check`, `audit::` | under a minute measured (`m137t1`: 11 rows; `flow9`: 14 rows with `-Audit`, 3 s of row seconds; `flow10`, the same tier on the final docs bytes: exit `0`, 5 s; `w139rev`, the 15-row tier after #139's guard row joined it: exit `0`, **6 s of row seconds**) | every change, by the worker |
| 2 | `tools/gate.ps1 -Tier 2 [-Crates <a,b>]` — Tier 1 plus `cargo test -p <crate> --lib`, `cargo clippy -p <crate> --all-targets -- -D warnings`, and `svelte-check` + the bundle when a file under `apps\desktop\src` changed | ~100 s of row time measured (`m137rev`: 15 rows — 80 s desktop lib warm, 9 s clippy, 5 s svelte-check, 2 s build, the rest seconds) | every card, by the worker, and once here on the reviewed tree |
| 3 | `tools/gate.ps1 -Tier 3 -Tag <tag>` — whole-workspace `run-test.ps1`, whole-workspace clippy, the web half, the Tier-1 set, `audit::`, `plan-refs`, and the SHA it measured | **838 s + 465 s** (`flow7` at `0e9bb35`), re-measured **845 s + 469 s** (`c96t3` at `51083c6`: 15 rows, 1 329 s in total, the 13 cheap rows summing to 15 s). Its first full run (`m137ship`) answered exit `4` instead of `0`, because two rows could not read their own numbers | **once per push**, not per card |
| mutate | `tools/gate.ps1 -Tier mutate` — the standing cases in `tools/mutate.js`, three build groups | **265 s measured** (`m137mut3`: 12 cases, 12 fired. The four cargo rows — desktop baseline 114 s, desktop broken run 130 s, core 10 s, core broken run 9 s — add up to 263 s of the tier's 265 s), re-measured **282 s** for 12 cases (`c96mut` at `51083c6`). The catalogue is **17 cases** now: the 5 that grew this push (3 core, 2 node) were measured with `--run --only`, whose printed rows are a 7 s core baseline and a 10 s broken run plus two node checks that answer in seconds — the 114 s and 130 s desktop rows are not touched, which is why a five-case addendum is cheap and a full tier is not. That addendum is no longer the only 17-case number: **`w139mut` at `b94c454` ran all 17 in one tier — 17 fired / 17 measured / 17 in this run — at the same 282 s**, with `--verify` 17/17, 0 stale and `--self-check` 16/16 | once per push |

An estimated row says so. A number that has not been measured is not a budget.

| rule | detail |
| --- | --- |
| a card in review names its Tier-3 SHA | the comment says "crate gates passed on these bytes; the whole-workspace verdict is `<sha>`", and that SHA must contain the card's commits. A verdict for a SHA that does not contain them proves nothing |
| **prose is code-bearing, so a docs edit re-runs `audit::`** | `crates\goon-core\src\audit.rs::fixture_urls_in_the_repo_are_never_real` reads the tracked tree, `.md` files included, so a docs round is inside what that test measures. It costs 0.2 s warm and runs in every tier. What does **not** re-run for prose is the 820 s workspace suite and the 460 s clippy — that verdict holds and is re-quoted, not re-run. #137 measured both halves of this distinction, and its own record quotes it against the rule as first written |
| the bundle is Tier 3, and Tier 2 when the UI changed | #125 and #60 each produced a byte-identical bundle for type-only TS deletions, so a per-card `npm run build` proved nothing new. A card that touches a `.svelte` file is a different case: #137's bundle moved |
| one gate at a time | `gate.ps1` holds `%TEMP%\goon-gate.lock` and refuses a second run, because two cargo runs on one target directory serialize on cargo's own lock and both get slower. A lock left by a killed run is refused too, until `-Force` takes it over |
| a row's words stay in its log | each summary row carries a name, an exit, what was wanted, seconds and the log holding the program's own text. No tool output is copied through PowerShell on the way to the summary: this console's codepage destroys non-ASCII, which is how six mangled cells once got into a `docs\TESTING.md` table. A quoted sentence comes out of a log read by node |
| a warm run says it is warm | a clippy or suite that answers in seconds with few crates re-checked is reported as warm, never as a fresh verdict |

## 2. Falsifications: filtered per card, catalogue per push

| scope | how |
| --- | --- |
| per card | break the rule the **new** test owns, run the narrowest filter that runs that test, restore byte-exact with the SHA-256 printed before and after. A warm filtered run costs 1-13 s; the whole crate lib costs 80-160 s for the same proof |
| per push | `node tools\mutate.js --verify` (anchors present and unique, and every named test exists in the tree; writes nothing), then `tools\gate.ps1 -Tier mutate` |
| one build per group, not per case | every case in a group lands at once, the suite runs once, and each case is attributed to the **named test** it expects. That is what keeps a 17-case catalogue to minutes instead of half an hour |
| a baseline runs before the first break | it proves the named tests pass on the bytes as shipped, and stands in for the green run afterwards, because the restore is verified byte-for-byte against what was read |
| a compile error is never a falsification | a break that stops the crate building answers "the compiler works". The group reports **not measured** and the tier cannot pass. This happened on #137's own round, which is why the rule is in the tool rather than in a note. And the converse: **cargo's `error: test failed` line is a test-result summary, not a build break** - #112's first runner pass labelled sixteen genuine assertion failures `CARGO-COMPILE-ERROR` because it matched that line; only `error[Exxx]` / `could not compile` is a break (measured 2027-01-01) |
| **name crates to a tier through `-Command`, never `-File`** | `gate.ps1 -File` binds `-Crates goon-core,goonflow-desktop` as **one string** before PowerShell ever sees the `[string[]]` type, and cargo answers `error: invalid character ',' in package name` - the tier then builds nothing it names. Hit twice from opposite sides (#112's `g112b`, #101's `card101r`); the log line `crates=a,b` cannot tell one fake element from two real ones. Tracked as **#143**; until that lands, `-Command` only (measured 2027-01-02) |
| a stale anchor is never a pass | `--verify` prints `STALE` for a case whose code moved, and `--run` refuses to touch a group holding one. Reported as **not measured**, then re-anchored. A case that silently stopped breaking its rule is worse than no case |
| a suite that writes no log is not measured | if the command produces no log, or an empty one, the group answers **not measured** and the files are still restored. Measured 2026-12-31: `mutate --run` answered in 0 s with `ENOENT ... baseline-mutate-desktop.log`, because `cmd /c "prog > "C:\path" 2>&1"` dies on cmd's quote stripping and never creates the file. The same shape with a log left over from an earlier round would have read those old bytes and printed verdicts for a run that never happened, so the child writes the file itself and a missing log is a verdict, not a crash |
| a test's answer comes from cargo's rows, not from the line naming it | the scratch vault's `sqlcipher_mlock` refusal is written straight to stderr and lands **inside** cargo's own line: on a 319 MB baseline, 280 lines start with `test ` and only 234 end in `ok` / `FAILED` / `ignored`, and one `ok` went out on a line of its own. So the green/red answer comes from `test result:` rows, a name starting a `test ` line proves the test ran, and a failure is named by `---- <name> stdout ----` and by the list under cargo's last `failures:` header. Before this, three cases in a **green** baseline were reported as "not passing before anything was broken" |
| a case naming a test that is not in the tree is stale before anything is built | `--verify` greps the tree for `fn <name>`. Measured 2026-12-31: the cookie case said `tests::…` while the test lives in `mod integration_tests` (`lib.rs:3959`), so it could never fire — and no build was needed to find that out. The exact module path is confirmed at run time by the baseline, because only cargo knows it |
| a guard never quotes its own anchor | the census guard failed because the comment that named its anchor **contained** the anchor, so the anchor hit twice in the same file — the trap that guard exists to catch, caught by the guard. Fixture anchors are built at runtime |
| **a guard case must be written so the broken tool cannot pass it** | measured twice, both times by breaking the rule and watching the case not fail: `mutate.js --self-check`'s "absent anchor" fixture was sitting in the file it was meant to be absent from, and `doc-headings`' fence fixture answered `CLEAN` whether fence tracking worked or was turned off (2027-01-01, the break printed exit `0`, `7/7 guard cases OK`). A case that passes either way is not a guard; the fixture has to be built so only the working tool can satisfy it |
| **break the place that decides the answer, not the place that shares its name** | `wire-readers.js` has two blankers with the same job in prose and different rules in code: `blankNonRust` shapes a Rust row body (a quote there must end with its line) and `stripClient` decides what counts as a client reader (a quote there is a string that may span lines). Breaking the first left all 20 guard cases green while the rule the fixtures test was the second (measured 2027-01-01: three breaks printed `DID NOT FIRE`, and the same three anchors on the client side printed `FIRED`). A rule in two places is falsified once, at the place the fixture reads |
| a filter that matches nothing is not a baseline | a bare test name under `--exact` matches **zero** tests. #75/#102's first falsification batch printed `0 passed; 269 filtered out` fifteen times and read as fifteen fires. The runner must build the full `module::tests::name` path and demand the same filter green **unbroken** before a break counts; a big `filtered out` number is a verdict about the filter, not about the tests (measured 2027-01-01) |
| a guard whose trigger state cannot exist guards nothing | `facts-job-walks-file-rows` would not fire for a real reason: `put_video` stamps `probed_at` on **every** file row it writes, so the stored-bytes job's `AND path IS NULL` was unreachable-by-construction. The test now **plants** the row the guard exists for — the shape a folder restored from a copy leaves — and pins that the job leaves it alone. When a break cannot fire, ask whether the state the guard reads can ever occur, and plant it if it can (measured 2027-01-01) |
| a card's own harness is separate | a card may write its own break script (`tools\mutate.js` is the standing set). What it must not do is report a break that fired for the wrong reason |

The catalogue holds **standing rules**, not card trivia. Seventeen cases today, each naming one
shipped test or one tool's own guard:

| standing rule | case |
| --- | --- |
| a nested handle must not write the row its owner owns (#49) | `a-nested-handle-writes-the-owners-numbers-again` |
| a wire row carries each fact once; a deleted field stays deleted (#60) | `the-job-row-gets-a-second-copy-of-a-fact-back`, `the-clip-row-gets-a-second-count-back`, `the-settings-row-gets-the-cookie-flag-back` |
| the sentence that replaced a deleted number still names it (#60) | `the-clip-sentence-loses-its-number` |
| an unknown job kind prints its own name, never a borrowed label (#60) | `an-unknown-job-kind-borrows-another-words` |
| `items.last_launched` is NULL until a launch, never a fake zero (#125) | `the-launch-column-gets-a-default` |
| launching a game is not editing it (#125) | `a-launch-moves-the-edit-clock` |
| a rar never writes into a folder that is already there (#137) | `the-rar-path-writes-into-an-existing-folder` |
| an over-ceiling rar entry is refused before it is read (#137) | `the-rar-entry-ceiling-stops-answering` |
| a split rar is refused by its own file name, and a 7z by name (#137) | `the-rar-volume-name-guard-is-gone`, `the-7z-refusal-stops-naming-the-archive` |
| a typed `*` is a wildcard over tag names, not a literal name (#96) | `a-star-stops-matching-a-set-of-tags` |
| an `~` joins its branches with OR, and AND binds tighter (#96) | `a-tilde-stops-joining-branches-with-or` |
| an `~` with an empty side is refused, not silently dropped (#96) | `a-dangling-tilde-stops-being-refused` |
| the character audit reads C0 bytes and DEL, not only glyph classes (#138) | `a-control-byte-reads-clean-again` |
| a heading with nothing under it is a lost section body, not a stub | `a-lost-doc-body-reads-clean-again` |

Two things it deliberately does not attempt: a test whose guard does not exist
(`a_link_entry_in_a_rar_cannot_become_a_link` — tripping it would mean writing the bug), and a rule
the vendored reader enforces before this code sees the name
(`a_colon_in_a_rar_entry_name_never_reaches_the_disk_as_a_colon`, folded at `arcread.cpp`). #137
records both as not measured rather than leaving them off the list.

## 3. The record: a block per card, one docs item per push

The worker writes a block and **no docs**. It is a transcript, not an artifact: it lives in
`%TEMP%\goon-dev\card-<n>-block.md` and is quoted in the worker's report. This session writes the
`docs/TESTING.md` item **once per push**, from those blocks plus its own re-runs.

| rule | detail |
| --- | --- |
| a gate line without an exit is `not measured` | the block carries exits; nothing is inferred from them |
| a docs sentence with no exit behind it is not written | including "the run took N seconds", "no compile errors", and every falsification row |
| the card comment carries the gate table | `TESTING.md` points at the item, the comment and the verdict log rather than restating them |
| a number is never transcribed by hand | it is taken from the log the gate wrote. Hand-copying a tool's output is how both mangled glyphs and wrong counts got into a record |

```text
card: 137
head-before: <sha>        files: extract.rs, archive.rs, launcher.rs, lib.rs, api.ts, ItemEditor.svelte
gates:
  - name: cargo test -p goonflow-desktop --lib extract::
    exit: 0    seconds: 5     result: "test result: ok. 24 passed; 0 failed; 0 ignored"
  - name: node tools/job-kind-check.js
    exit: 0    seconds: 1     result: "VERDICT: pass - 51 assertions OK"
falsifications:
  - break: a traversal entry writes outside the folder
    file: extract.rs    hash-before: <sha256>    hash-after: <sha256>
    exit: 101    fired: extract::tests::a_rar_zip_slip_aborts_the_extract_and_leaves_no_folder
not-measured:
  - a real RAR5 repack: none exists, and RAR5 cannot be synthesised here
```

## 4. Batching cards per worker (operator's discretion, 2026-12-31)

| rule | detail |
| --- | --- |
| one worker, 2-3 cards | when the cards are small and their files are disjoint. It amortizes the cold build, the context setup, the docs round and one Tier-3 run. Cap at three. The reason is context, not speed: a worker that reads four unrelated modules gets a worse diff |
| never in one batch | two cards touching the same hot surface; a refactor plus a feature; anything needing a live browser alongside anything that does not |
| hot surfaces | `apps/desktop/src-tauri/src/lib.rs` (the command list), `crates/goon-core/src/db.rs` (the migration chain), `crates/goon-core/src/query.rs` (the sort list), `apps/desktop/src/lib/api.ts` (wire mirrors), `docs/TESTING.md` (item numbers — this session renumbers at merge) |
| one worker at a time | no parallel agents, no worktrees: `AGENTS.md` says why. A second agent splits attention instead of adding it |

## 5. Pipelining with background commands

```
worker builds (cargo)              ->  this session reads the diff, writes the comment,
Tier 3 / mutate from the previous      posts to the board
push, queued as one background job
```

| rule | detail |
| --- | --- |
| never two cargo runs at once | they serialize on cargo's lock and both slow down. The queue drains before the next worker starts |
| long runs go to the background with **no** timeout | the workspace suite is ~820 s. A 600 s timeout has already killed a falsification round mid-break and left broken bytes to restore |
| a killed run is not a result | its log is incomplete, so it is reported as not measured, never as a partial pass |
| read the log, not the console | `tools\gate-<tag>.log`, `tools\gate-<tag>-<check>.log`, `tools\cargo-test-<tag>.log`, `tools\last-test-summary.txt` |

## 6. What stays mandatory whatever the tier

| always | because |
| --- | --- |
| three-state reporting, a skipped half is never green, no unmeasured cause named | `docs/DEVELOPMENT.md` invariant 42 |
| every new test shown able to fail, with a byte-exact restore | a check that cannot fail is not a pass |
| `char-audit` and `ctrl-scan` | a guillemet got into a shipped file once, and a stray control byte got into a doc once; `char-audit` sees glyph classes and not bytes, `ctrl-scan` sees bytes and not glyph classes, so neither covers the other's damage. This very file carried a forbidden glyph on its first landing and the bare audit caught it. Measured gap, named: `ctrl-scan` reads **changed** files, so on a clean tree it audits nothing — `flow7` printed `data=0` — which means its byte half only earns its keep before the commit, and the tree-wide byte check is still an open item (#138) |
| the ~1 s node checks | they have caught real drift for a few seconds each |
| a test deletes only the `%TEMP%\goon-*` folder it made; a probe stops only its own processes | `docs/DEVELOPMENT.md` invariant 43, `tools/probe-guard.js` |
| no real local path in a committed file | `crates/goon-core/src/audit.rs::fixture_urls_in_the_repo_are_never_real` reads the tracked tree |
| a card comment states how to try it and where the logs are | the operator verifies by hand; every card says what to press and what file holds the evidence |

## 7. Per-push numbers (the flow is measured, not assumed)

| push | cards | machine min/card | Tier-3 runs per push | falsification s/card | review min/card | escaped regressions |
| --- | --- | --- | --- | --- | --- | --- |
| 2026-12-31 `c4e9972` | 2 (#125, #60) | 45-50 | 3 | 250 | ~20 | 0 known |
| 2027-01-01 `0e9bb35` — the harness round; #137's Tier-3 SHA lives here | 0 product cards | not measured | 1 (`flow7`: 838 s + 465 s + 17 s of cheap rows = **1 320 s**) | **265 s** for all 12 standing cases, once for the push instead of 501 s on one card | not measured | 0 known |
| #137 | 1 | not measured end to end; its Tier-2 row time was ~100 s (`m137rev`) and its own 26 falsifications cost 501 s | 0 of its own — it rides `flow7` above | 501 s of per-card breaks, of which 4 are now standing cases | not measured | 0 known |
| 2027-01-01 `51083c6` (#96, #138) | 2 | **not measured end to end.** What is measured is row time: Tier 1 **3 s** of rows (`flow9`, 14 rows; 5 s on the final docs bytes, `flow10`), Tier 2 on the reviewed tree **11 s** (`c96rev`, 14 rows), and the once-per-push tier - 1 329 s + 282 s - shared over two cards, so about **806 s/card** of push-level cost | 1 (`c96t3`: **1 329 s** = 845 s workspace + 469 s clippy + 15 s of cheap rows) | the catalogue grew **12 → 17** almost free: the 3 core cases ride the one core run, the 2 node cases cost two self-check runs. Per-card breaks cost 1-13 s warm each | not measured — review wall time is never timed, and that is the number the flow still owes | 0 known |
| 2027-01-01 `999eab5` (#139) | 1 | **not measured end to end**, same as every row above. Row time: Tier 1 **6 s** (`w139rev`, 15 rows), Tier 2 **104 s** (`w139t2`, 17 rows, one node tool + one gate line), push tier 1 285 s on one card | 1 (`w139t3`: **1 285 s** = 819 s workspace + 459 s workspace clippy + 7 s of the other 17 rows; `569 passed / 0 failed / 16 ignored`, the 16 **skipped, not green**; `tier-3-measured-head=999eab5…5fbb`) | a five-rule falsification cost **under a minute** (`--self-check` as the filter, 1.2 s a run) and found a shipped rule with no fixture reaching it. **The number the flow still owes is review time**, still untimed | `w139mut` at `b94c454`: **17 fired / 17 measured / 17 in this run** in 282 s, verify 17/17, guards 16/16 | 0 known |
| 2027-01-01 `16caf5f` (#75, #102) | 2 | **not measured end to end**, same as every row above. Row time: Tier 2 **792 s** (`w75102c`, 20 rows — 466 s of it is one cold `core-audit`, 4 s warm at Tier 3; the first attempt `w75102b` went red on `fmt` + 4 clippy findings and that cost counts), push tier 1 331 s on two cards ≈ **666 s/card**. Fifteen per-card falsifications with a baseline each cost roughly **12 min** of cargo runs, and one full batch of fifteen measured nothing until the filter was fixed — the cheapest failure mode in this table | 1 (`w75102t3`: **1 331 s** = 865 s workspace `583 / 0 / 16`, the 16 **skipped, not green** + 459 s workspace clippy + 7 s of the other rows; `tier-3-measured-head=16caf5f…e916`) | catalogue unchanged at **17** — none of the fifteen breaks is a standing rule yet (they guard #75's own new code); the two lessons went into §2 as rules instead: *a filter that matches nothing is not a baseline*, *a guard whose trigger state cannot exist guards nothing* | `w75102mut` at `c7321cf`: **17 fired / 17 measured / 17 in this run** in 270 s - three pushes running, the full tier costs 270-282 s whatever the tree grows by | review time still untimed | 0 known |
| 2027-01-01 `627c4f7` (#112) | 1 | **not measured end to end.** Row time: Tier 2 **670 s** (`g112c`, 18 rows — 458 s of it one cold `core-audit`), Tier 3 **1 374 s** (904 s workspace + 468 s clippy + ~20 s of cheap rows), mutate **747 s** — together **~2 790 s**, the most expensive push so far, and two intermediate red passes (`g112`, `g112b`) cost their own runs on top. The mutate tier's 747 s is itself two numbers: a 576 s desktop baseline that did not reuse the Tier-3 build (why — **not measured**) and a 139 s broken run | 1 (`g112t3`: **1 374 s** = 904 s workspace `591 / 0 / 16`, the 16 **skipped, not green**, + 468 s workspace clippy; `tier-3-measured-head=627c4f7…2753`) | catalogue still **17** — none of #112's seventeen breaks is a standing rule yet; two §2 rules added instead: the `error: test failed` summary line is not a build break, and a guard whose state may be unconstructible (F17) is reported as unproven rather than green | review time still untimed | 0 known |
| 2027-01-02 `c573785` (#101) | 1 | **not measured end to end.** Row time: Tier 2 `card101t` - the per-row seconds are on record (`core-audit` **495 s** of test-profile **build** against a test that answered in 0.20 s; `test-goonflow-desktop` 184 s; both clippy rows 12 s) but the tier's own total is **not measured**; Tier 3 **~1 455 s** (workspace 963 s `606 / 0 / 16`, the 16 **skipped, not green**, + clippy 472 s + cheap rows - and `core-audit` cost **4 s** warm inside it, so the 495 s does not recur once a workspace run built the test profile; why is **not measured**); mutate **778 s**. The card's own Tier-2 path also paid one aborted pass (`card101r`): cargo's `invalid character ',' in package name` - see the new §2 line, now #143 | 1 (`c101t3`: **~1 455 s**; `tier-3-measured-head=c573785…44c5`) | catalogue still **17** - none of #101's eleven breaks is a standing rule yet; one §2 line added instead: the `-Crates` / `-File` binding trap | review time still untimed | 0 known |
| 2027-01-02 `eff9fc7` (#140) | 1 | Tier 3 `c140t3` **~1 410 s** of rows (workspace **921 s** `611 / 0 / 16`, the 16 **skipped, not green**; clippy **467 s**; cheap rows; tier wall time **not measured**); mutate **770 s** `17 17 17`; this card's Tier 2 paid `core-audit` **468 s OVER-BUDGET** - the third measurement of the same test-profile build shape (495 s in #101's round, 468 s here, **4 s** warm inside Tier 3), mechanism still **not measured** | 1 (`c140t3`: **~1 410 s**; `tier-3-measured-head=eff9fc7…efc0`) | catalogue still **17** - none of #140's four breaks is a standing rule yet; no new §2 rule this round | review time still untimed | 0 known |

Two more of this push's own checks had to be broken before they could be trusted: the review harness
keyed "fired" on cargo's `101` and so called two real falsifications *did not fire*, and
`doc-headings`' fence guard answered `CLEAN` whether the rule worked or was switched off. Both are
rules in the tools now, and both were re-measured against a control run on clean bytes.

Two harness bugs found by running the harness on this push — a tier that answered in 0 s by reading
a log its own command had failed to create, and a tool that printed *"every named test passes before
a break"* for a baseline that never built. Both are now rules in the tool with guards in
`--self-check`, so they are reported rather than remembered.
