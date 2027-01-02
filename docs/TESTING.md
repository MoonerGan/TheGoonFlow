# Testing and verification

Design decisions are in [DESIGN.md](DESIGN.md), the build recipe and code
invariants in [DEVELOPMENT.md](DEVELOPMENT.md), and *what is finished* on the
[project board](https://github.com/MoonerGan/TheGoonFlow/projects/1). This file is
how any of it gets proven.

## 1. Automated, every increment

```powershell
powershell -ExecutionPolicy Bypass -File tools\dev-env.ps1        # MSVC + perl + nasm on PATH
powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -tag mNN   # cargo test --workspace -> tools\cargo-test-mNN.log (verdict rows + error blocks + a tail, filtered by tools\test-noise.txt, size budget checked); the untouched stream goes to tools\cargo-test-raw.log, overwritten by the next run
cmd /c "rustfmt --edition 2021 --config skip_children=true <every .rs file you touched>"
cmd /c "cargo clippy --workspace --all-targets"
cd apps\desktop
cmd /c "npx svelte-check --tsconfig ./tsconfig.json --output human"   # must be 0 errors AND 0 warnings
cmd /c "npm run build"
node tools\char-audit.js                                              # encoding guard. No arguments = every tracked text file (measured: "121 file(s) audited" when this line was written, "189 file(s) audited / CLEAN" on the 2026-12-31 tree); naming files narrows it. Quote the count it printed, never a bare "CLEAN" - "CLEAN" over zero files read is a pass that was never earned. **Fixed 2026-12-31:** a named path that could not be opened used to be counted as audited anyway, so `char-audit.js tools\does-not-exist.js` printed "1 file(s) audited / CLEAN" and exited `0` having read nothing (measured, along with a directory and a comma-joined argument doing the same). It now prints the real count, says `NOT MEASURED — nothing was read`, names each `UNREADABLE`/`REFUSED` argument and exits `2`. A gate row that audits nothing can no longer read as green
node tools\lost-calls.js apps\desktop\src\components\ItemEditor.svelte <rev before> HEAD
node tools\probe-guard-check.js                                         # the probe guard's own self-check (no vault, no exe, no window): quote the line it printed, "6/6 guard cases OK", same rule as char-audit - a guard check that ran zero cases is not a pass
cmd /c "cargo test -p goon-core audit -- --nocapture"        # the privacy guard, with the coverage line it printed
node tools\plan-refs.js                                              # citation drift (#80): every path:line claim in a markdown file is opened and judged in four counted states - definition-in-range, name-in-range, FAILED, NOT MEASURED - exiting 0/1/4 like tools/check-report.ps1. Quote all four counts, never a verdict. Measured 2026-12-20 on the working tree (the #85-#91 UI round applied): docs/plan = 16 definition-in-range, 16 name-in-range, 113 FAILED, 209 NOT MEASURED (exit 1). The same run in a clean worktree of `origin/main` (`43e9538`) printed the same four counts, and the two FAILED lists differ in one place only - the *printed hint* of a citation that was already wrong, whose real definition moved (`keyword_of`, `query.rs:632` to `:636`). So nothing drifted into being wrong this round, and none of the 113 is this round's text: no file under `docs/plan` was edited. Naming the files your branch touched is the run a reviewer can act on. A bare :NNNN is not a citation to this tool: it names no file, so there is no claim it could check. Measured again after the #83/#74 doc round: **354 citations - 15 definition-in-range, 16 name-in-range, 114 FAILED, 209 NOT MEASURED** (exit 1). One FAILED above the 113 above, no FAILED citation names a file this round edited, and no file under `docs/plan` was edited; the extra citation is **not attributed**
node tools\scratch-census.js                                          # #83: what test scratch is still in %TEMP% (entries, bytes, age, by family). A census, not a gate - exit 0 measured, 4 no temp folder. Measured 2026-12-20: 3 190 entries, 557.7 MiB, oldest 0.1 d
node tools\codec-id.js <file>                                         # #74: the codec a container declares, read from its own header, never from the extension. Read-only; exit 0 answered / 1 unreadable / 4 no file named
node tools\query-suggest-check.js                                    # #95: the query box's completion arithmetic — what a candidate replaces in the box, the field word that must not take a space, when a token is a word at all (a comparison is not), and the arrow keys that wrap. No vault, no window; quote the count it printed ("23 arithmetic cases OK")
node tools\command-readers.js                                          # #119: the wire and its readers — every command the UI `invoke()`s must be registered, and every registered command must have a caller in `apps\desktop\src` or in a `tools\*.js` probe. No vault, no window. Exit 0 nothing broken / 1 a command the page calls does not exist / 2 a command cannot be listed. Quote the counts ("95 commands, 0 broken") and the two it names but forgives (`close_window` is probe-only; `preview_mod` has no caller)
node tools\job-kind-check.js                                           # #60: the activity strip's job names, run for real — every kind the backend starts has its own `JOB_LABELS` row, no row names a job nothing starts, and an unknown kind prints its own name. No vault, no window. Quote the count ("51 assertions OK"); `--self-check` doctores five copies of the shipped file under `%TEMP%` and every one of the five must answer exit 1 — a check that cannot fail is not a pass
node tools\slide-pace-check.js                                         # #123: the slide-show pace, read off the project's own compiler — the timer's delay must be a state read inside the effect that starts the timer (so a pace changed mid-run takes effect), no literal 4000 may come back, and the viewer's bar must stand down while a field is focused. Plus the bounds run for real: `0` and `301` refused, not clamped. No vault, no window. Quote the count ("47 assertions OK"); three look-alike fixtures must stay red, so a check that stopped being able to fail shows up here
node tools\extension-check.js                                          # #70: the two clip extension trees must still be one program - byte-identical files, or a difference the tool names; the same context-menu ids, route names, fetch call sites and host grants on both sides, and every route and cookie host also present in companion.rs. Quote both counts ("50 parity case(s), 5 documented delta(s), 0 failure(s)"). --self-check doctores copies of both trees under %TEMP% and prints "8/8 guard cases OK"; same rule as probe-guard-check - a parity check that never fired is not a pass
node tools\doc-headings.js                                        # every tracked markdown file: a heading with nothing of its own between it and the next heading at its level or above is a finding, because that is the shape a lost section body takes. Measured 2027-01-01: **17 file(s) audited, CLEAN**, exit `0` — and on the bytes before this round it named `docs\TESTING.md:6935`, the house-rules section that `d776aea` had emptied on 2026-12-21 and eleven days of rounds read as a stub. A line inside a fenced block is not a heading; a parent whose content is its own `###` children is not empty. Exit 0 nothing to inspect / 1 a heading with nothing under it / 2 nothing was read
node tools\doc-headings.js --self-check                           # its own guards, run for real on doctored copies under `%TEMP%\goon-doc-head-*` (the folder is deleted on the way out): a lost body must be found, a parent with children must not, a table must count as body, a hash inside a fence must not be a heading, a path never opened must answer 2. Measured **7/7 guard cases OK**, exit `0`. The fence case had to be rewritten first — the first version answered `CLEAN` whether the rule worked or was switched off, which is the same trap as a test that cannot fail
node tools\wire-readers.js                                              # #139: every row the app sends to a client, its whole key set, and who reads each key. 95 commands -> 67 rows -> 356 keys, read under the name serde puts on the wire; a key no client code reads is a finding, and 48 of the 65 findings are named only in the `api.ts` mirror, which is not a reader. Exit 0 every key read / 4 a key has no reader, which is the finding this tool exists to print / 2 a row, reader tree or file was never opened, so no key may be called read or unread. Bare run measured 2027-01-01: **65 key(s) have no reader**, 2 keys not measured (a `BTreeMap` field and an untagged enum), 0 rows never read
node tools\wire-readers.js --self-check                                 # 21 guard cases on doctored fixture crates under `%TEMP%\goon-wire-readers-*`, deleted on the way out: a rename is the wire key, a skipped field is not a key, a comment and a TypeScript mirror are not readers, a method call is not a read, an apostrophe in prose cannot blank the reads after it, a string spanning 36 lines is a mangle and not a string, and a row, command fn or reader tree that was never read stops the run answering at all. Measured **21/21 guard cases OK**, exit `0`, 0 scratch folders left. This is the row Tier 1 runs, not the bare sweep: a sweep row would be red until every finding is ruled on and green when the list empties, which proves nothing
powershell -ExecutionPolicy Bypass -File tools\gate.ps1 -Tier 1 -Tag <t>   # the cheap tier, run on every change: fmt, ctrl-scan, char-audit (twice - once over the tracked tree, once over the files named with `-Audit`, which is how a new untracked file gets looked at) and char-audit's self-check, command-readers, job-kind-check and its self-check, extension-check self-check, doc-headings and its self-check, wire-readers' self-check, query-suggest-check, slide-pace-check, and goon-core's `audit::`. One row per check: name, the exit the program returned, what was wanted, seconds, a number pulled out of that program's own log by an ASCII-only pattern, and the log holding the rest. Measured as `m137t1` and `flow2`: 11 rows; as `flow9` with `-Audit`: 14 rows, 3 s of row seconds; after the docs round (`flow10`): 5 s; as `w139rev` with the wire-readers guard row: **15 rows, every exit `0`, 6 s of row seconds**. Exit `0` every row answered what was wanted / `1` a row did not / `2` another gate holds the lock / `4` a row could not be measured, so nothing is claimed about it
powershell -ExecutionPolicy Bypass -File tools\gate.ps1 -Tier 2 -Tag <t>   # Tier 1 plus the crates this card touched (`cargo test -p <crate> --lib`, `cargo clippy -p <crate> --all-targets -- -D warnings`, with the crates-rechecked count printed so a warm run says it is warm) and, when a file under `apps\desktop\src` changed, svelte-check and the bundle. Measured as `m137rev`: 15 rows, all exit `0` — 265/0/13 desktop lib in 80 s, clippy in 9 s with 19 crates re-checked, svelte-check 0 errors 0 warnings, `index-BoZHhe2Z.js` 179.82 kB. `-Tier 3` is the whole workspace and runs **once per push**; `-Tier mutate` runs the standing falsifications. Which tier runs when, and why, is `docs\GATES.md`
node tools\mutate.js --verify                                       # the standing falsification catalogue without touching a file: every case's anchor must be present and hit exactly once, **and the test each case names must exist in the tracked tree** (`git grep` for `fn <name>`). Exit 0 every case anchorable / 1 a case is stale and must be re-anchored before `--run` can prove anything. Measured 2026-12-31: 12 cases, 12/12 anchorable, 0 stale; 2027-01-01: **17 cases, 17/17 anchorable, 0 stale**, exit `0`; the name half found a case pointing at `tests::…` when the test sits in `mod integration_tests`, which no build was needed to learn
node tools\mutate.js --self-check                                   # the catalogue's own guards, run for real and cheap: an anchor that is absent must be reported stale rather than passed, an anchor that hits twice must be reported ambiguous, a case naming a test that is not in the tree must be stale, a crate that stopped compiling or a build script that died must not be credited as a fired case, a red baseline is never green, a named test that did not run in the baseline is named before any break, a test line the `sqlcipher_mlock` refusal was spliced into still counts as having run, and a failing test is still named when its cargo line lost the marker. Measured 2026-12-31: **6/6 guards OK**, then **16/16** after the round item 100 records, exit `0` both times. It found its own fixtures broken twice — the absent-anchor fixture was sitting in the file it was testing, and one guard's comment quoted the anchor it tested — which is what the guard is for
node tools\mutate.js --list                                         # the 17 standing rules, the shipped test each one must trip, and the sentence each rule is. A case that no longer breaks its rule is worse than no case, which is why the list is printed rather than remembered
node tools\mutate.js --run [--only a,b]                             # break, run, restore, for real: every case in a group lands at once, the suite runs once, and each case must answer with the **named test** failing. Run it through `gate.ps1 -Tier mutate`, which sources the dev env. A group is **not measured** — never a pass — when its log is missing or empty, when the build or a build script died, when the baseline is not green (exit `0`, no `test result:` failure, and every named test present in that run), or when a break stopped the crate building. Measured 2026-12-31 as `m137mut3`: **12 fired, 12 measured, 12 in this run** in 265 s, every file restored byte-exact. Re-measured 2027-01-01 as `c96mut`: 12 fired in **282 s**; the five cases that grew the same day were measured with `--run --only` — **5 fired, 5 measured, 5 in this run**, core baseline **255 passed, 0 failed, 3 ignored** with all three named tests present in that green run before any break, broken run exit `101` with 8 failing names read, `query.rs`, `char-audit.js` and `doc-headings.js` each restored byte-exact. Re-measured again at `b94c454` as `w139mut`: the whole 17-case tier in one run - **17 fired, 17 measured, 17 in this run** - in 282 s, with `--verify` `17 17 0` and `--self-check` `16 16`. Exit `0` every case fired / `1` one did not, or a restore was not byte-exact / `2` a stale anchor / `4` a group could not be measured
```

**`cargo fmt --all --check` answers `0` on this tree as of 2026-12-31** — measured at `c4e9972`
and again on the #137 tree, in each Tier run since — so the whole-workspace check is the gate and
Tier 1 runs it. The paragraph below is kept for two reasons that measurement does not touch: it is
still the narrower question to ask about one file, and the rustfmt trap it names (a crate-root run
rewriting its `mod` siblings) is still live. It is **not** kept because the wide files still fail —
they do not, measured, and no cause is claimed for the older answer.

**The formatting gate is rustfmt over the files your change touched, not
`cargo fmt --all -- --check`.** That command was reported **not** clean on `main`: `cookies.rs`,
`http.rs`, `ingest.rs`, `media.rs` and `video.rs`
are hand-formatted wider than rustfmt's default and stay that way (settled as ruling 2 of
the S6 acceptance — see DEVELOPMENT §1, "Formatting"). The trap that makes this a rule and
not a footnote: `rustfmt` on a single path follows that file's `mod` declarations, so
`rustfmt apps\desktop\src-tauri\src\lib.rs` — the crate root — **rewrites those four
siblings too** (~470 lines of pure reflow). Passing `--config skip_children=true` keeps
them alone — the flag form `--skip-children` is not accepted by the stable `rustfmt` here,
but the `--config` form is — and inline `mod tests` is deliberately left flowed, which is
why "canonical" is the wrong word for this tree. After formatting, run `git status --short`
and `git checkout --` anything this stage did not mean to touch. A 200-line formatting diff
in a query-box commit is review noise that hides the change that matters.

`lost-calls.js` exists because a dialog rework can pass every compiler and still
drop a button: it diffs the `await someApi(...)` calls and `onclick={handler}`
buttons of one file between two revisions and fails if either shrank. Renamed
handlers show up as a lost+new pair, which is the honest result - read it.

What the Rust suites actually cover (`DEVELOPMENT.md` §5 lists the per-crate
breakdown): vault key handling and rejection, locator resolution against a temp
vault, schema idempotency and migrations, media put/dedup, importer engine
fingerprints, the Netscape bookmark parser, `ingest::classify` for every URL
shape, the HTML parsers against fixtures, and the job registry (progress, cancel,
bounded history). Parsers are parse-only — no network in tests, by design.

The exceptions are `#[ignore]`d on purpose and run by hand: `tools\` drives the
real exe (below), and inside cargo `match_live_search_smoke`,
`first_frame_live_probe`, `f95_live_art_probe` (the live half of #46),
`live_f95_markers_separate_member_from_guest_under_our_ua` (the live half of #38)
and `f95_live_clip_rehearsal` (#52/#54: clips the live thread into a scratch
encrypted vault through the real `clip()` and then reads the vault rows back)
hit the real sites. `first_frame_live_probe` (#16) needs `GOON_FF_PATH` pointed at
any real video file and **skips** without it — it is the only one of the five that
depends on a file on this machine, so a whole-`--ignored` run stays readable. The
f95 ones need your own cookie in the environment, never
in the repo — and they need the dev env, because `dav1d-sys` builds the AVIF
decoder (#52):

```powershell
$env:GOON_F95_COOKIE = (Get-Content "$env:USERPROFILE\Downloads\f95cookie.txt" -Raw).Trim()
powershell -ExecutionPolicy Bypass -Command ". tools\dev-env.ps1; cargo test -p goonflow-desktop --lib -- --ignored --nocapture f95_live_art_probe"
powershell -ExecutionPolicy Bypass -Command ". tools\dev-env.ps1; cargo test -p goonflow-desktop --lib -- --ignored --nocapture f95_live_clip_rehearsal"
```

Last run, 2026-11-11 (same thread as #46, cookie refreshed): title parsed,
**15** lazy attachment images with the cookie, **0** as a guest (the login-wall
note instead), the first attachment 59 478 bytes and sniffed `image/avif`, and
the note reads *"cover stored from post #1 as image/avif; 15 attachment image(s)
on the page — they stay links, only the cover was downloaded"* — the AVIF now
decodes into a thumbnail instead of announcing a missing decoder (#52). The
#38 probe in the same run: `guest says signed-in = false, cookie says signed-in
= true`.

The rehearsal is the one that found a bug no offline test could see (#54): it
prints what the **vault** ends up holding, not what the report claimed.

```
clip  = created true stored_image true thumb true tags 0 images_found 15
vault = full 59 478 bytes mime image/avif (sniffed image/avif)
vault = thumb 33 144 bytes mime image/jpeg
grid  = 1 game row(s) for site f95, this one has_thumb
guest = created true stored_image false thumb false images_found 0
        note "f95 answered, but this page shows its art to members only …"
```

Two facts worth remembering from it: an f95 clip lands in the **Games** grid
(`kind = 'game'`), not Media — filtering the wrong kind is how a tile looks
missing — and it stores **0 tags**, because nothing in `f95_thread` reads the
thread's tag list yet.

Release build: `powershell -ExecutionPolicy Bypass -File tools\run-release.ps1
-tag mNN` (runs `tools\dev-env.ps1`, stops a live GoonFlow first, records the
exe's mtime/bytes/sha256 in `tools\last-build-summary.txt`). The frontend is
embedded by `build.rs`, so `target\release\GoonFlow.exe` is the whole app.
Then `tools\verify-artifact.ps1` runs section 2 against that exact exe.

**Only one release build at a time, and read the summary before quoting it.** The
wrapper holds `tools\last-build.lock` and aborts with exit 2 if another build
holds it; it also prints `build ran to completion: yes|NO` (derived from cargo's
own `Finished \`release\` profile` line in the log) and `exe rebuilt: yes|no|new`.
That ceremony exists because a run once reported `exit=0 sha=<previous build>`
for a build that never started — the log file was still held by the previous run,
`Out-File` threw, and the script went on hashing the old exe. If `build ran to
completion: NO`, the sha in that summary is someone else's artifact; quote
`Get-FileHash target\release\GoonFlow.exe` instead.

## 2. Live suite — real windows, real hotkeys

These drive the actual exe with Win32 calls, because the panic path and the
single-instance behaviour are the two things unit tests cannot cover.

| script | what it proves |
|---|---|
| `tools\webview-embedded-test.ps1` | the window shows the UI **inside the exe**: it opens a WebView2 DevTools port and reads the page it really loaded, so `url = http://tauri.localhost/` + the app's title pass and `http://localhost:<port>` (a vite dev server, `ERR_CONNECTION_REFUSED` on screen) fails the artifact; it also insists the hashed asset names in `dist\index.html` are inside the binary, so yesterday's UI cannot ship as today's |
| `tools\smoke-release.ps1` | release exe starts, companion answers on `127.0.0.1`, `/v1/status` handshake, window is findable; exits non-zero when the handshake fails, and refuses to call itself OK unless the handshake reports the vault **locked** (a smoke run must not be able to read library content). `-Exe` chooses the build; it exits `4` (not measured) while a GoonFlow instance it did not start is running, because it stops its process by image name |
| `tools\verify-artifact.ps1` | the sha256 of the exe + the git tip it came from, then step 0 (the row above) and the smoke and the checks below, so an artifact can be re-verified as a unit. Reports **one line per check in three states** - `PASS`, `FAIL`, `NOT MEASURED` - and ends `checks: N passed, M failed, K not measured`; exit 0 all passed, 1 something failed, 4 nothing failed but something was not measured. A skipped half is a result, not a green section (step 3 used to print "no flow.cfg - skipping the API part" and go green). Step 4 compares the exe against `tools\last-exe-sha.txt` and re-derives the per-asset digests in `tools\last-build-assets.txt` (it does **not** open the exe, so it says what the tree hashes to, not what is inside the binary), and step 4c refuses to call a sha re-derivable while any tracked working copy disagrees with its blob (#80) |
| `tools\close-exit-test.ps1` | closing the window really exits; panic-tap hides and leaves the process alive; a second launch hands off to the running instance and reveals its window, leaving one process (D19). Each question gets `pass` / `fail` / `not measured` and the script's exit code carries it; it will not run while a GoonFlow instance it did not start is up, because it stops every instance at the end |
| `tools\panic-tap-test.ps1` | tap hides the window, tap again brings it back, jobs stop. `-Exe` picks the artifact under test (verify-artifact points it at the scratch copy, which is what its step-3 heading always claimed); no titled window is `not measured`, not a pass, and it refuses to tap the global panic key into a session it did not open |
| `tools\panic-hold-test.ps1` | holding 3 s escalates to the crypto-erase path |
| `tools\panic-stale-test.ps1` | a stale erase marker from an old run does not fire (and the watcher really notices a fresh one) |
| `tools\window-probe.ps1` | enumerates every window a running instance owns, with styles + pixel proof — how the 16×16 hand-off window was shown to paint nothing |
| `tools\filter-ui-probe.js` | the #76 query box in a live session: it runs the **debug** exe of the tree it lives in (and refuses to start if that exe is older than any file under `apps\desktop\src` or `dist`, because the frontend is baked into the binary), against a throwaway vault it builds at `%TEMP%\goon-filter-probe`, and types real keystrokes into the real box through WebView2 DevTools, then reads the page back: one sidebar query box that owns its suggestions, its chips and its count line (#85 #86), `… matches` while typing and `N matches` after Enter, an inline parse error that survives as state, the *not measured yet* row for an unprobed fact, a finished run answering as one short toast line whose click holds its sentence (#88), the predicate shape each tag term got, *Load more* / *Back to start* across a real 300-row page boundary with no page numbers anywhere, an order typed in the same box (`sort:title`, `sort:size:asc`, and `sort:status` where the view has stages) that *Load more* keeps walking in and that a changed order resets to page 1 (#90), and the *Possible dupes* + *Vault* items plan §5 keeps. From stage S6 it drives the **games** grid in the same session and vault - three game folders through `import_game_folder`, moved onto three pipeline stages by `update_item` - and reads back `status:` selecting a stage, the five stages as candidate rows each wearing the count of the query already typed (`0` for an empty stage), typing `-has:tags` where a preset used to be, chip clicks editing the box, and sidebars that are only *Query* / *Queues* / *Vault* and *Query* / *Queues* / *Match* / *Vault* (#85), so a rail or a preset that came back would be caught (item 50). Its recorded states are compared against the tracked `docs\probes\filter-ui-probe.md`, so a rendering change nobody reviewed fails the run rather than becoming the new baseline. Since #95 it also types the prefixes the card names (`ta`, `sub`, `sub:ta`, `-ta`, `-sub`, `-sub:ta`, `lac`, `pai`, `paizuri`, and one nothing starts with) on **both** grids, presses a candidate through the browser's own input pipeline (`Input.dispatchMouseEvent`) rather than `Element.click()` and reads whether the box held focus through the press, whether the completed word re-runs the grid to the count the row promised, whether one arrow key highlights the first row and `Enter` on a field word leaves the token open, whether a dead prefix prints *nothing starts with X* while `Escape` prints nothing, and whether the candidate panel floats off the box's own bottom edge on a different surface while the chip row stays put. It stops GoonFlow **by image name**, so it first calls `tools\probe-guard.js` (#80 wrote that refusal inline here; #73 lifted it out) |
| `tools\query-suggest-check.js` | #95, no vault and no window: the arithmetic of taking a candidate — the token under the caret is what gets replaced, a field word (`sub:`) completes **without** a trailing space so its value keeps typing in the same word, and up/down wrap at both ends of the list. It imports the file the component imports, so a rule that drifts out of the .ts file shows up here rather than in the page |
| `tools\bulk-store-probe.js` | the #73 bulk *Store* (select mode) in a live session: a copy of the **debug** exe of the tree it lives in, at `%TEMP%\goon-bulk-store-probe` with its own throwaway vault, real DOM clicks on the button, and a loopback fixture host as the only source. Two cases: a two-row selection read **before / during / after a Stop** (the button's four states, the ledger row's `cancelled`/`finished`, and the window after the run's one-line answer has left the corner on its own while `list_jobs` still holds the cancelled-and-finished row — the case that cost the button for a session under the old rule), and a 4000-row selection whose files were never written, so the **examination** is measured mid-pass with a Stop pressed inside it and the fixture host's own request counter proving nothing was fetched. Compares its run against the tracked `docs\probes\bulk-store-probe.md` in the same three states as the row above (item 54) |
| `tools\probe-guard.js` | not a probe: the **one copy** of the rule that a tool which stops GoonFlow by image name may only run when every GoonFlow on the box is its own. Any process whose path is not under the caller's scratch folder — or whose path cannot be read, **or whose reply does not carry the `PROBE-GUARD-OK` sentinel that proves the query ran** — makes the caller refuse and touch nothing; `killForeign` is set only by the operator typing `--kill-foreign`. `filter-ui-probe.js` and `bulk-store-probe.js` both call it, so the rule cannot drift into two versions, and a refusal exits `4` (*not measured*), not `1` (item 54) |
| `tools\probe-guard-check.js` | the guard's own self-check, with no vault, no exe, no window and no network: the process query is stubbed so all four answers are forced — a list holding only the probe's own copy (no refusal), a foreign path (refusal naming pid and path), a query that **fails** (refusal, never a pass) and a reply without the `PROBE-GUARD-OK` sentinel (refusal, because an unknown list is not an empty one) — plus a proven-empty list (still no refusal) and the shared `EXIT_NOT_MEASURED = 4`. Exits 0 when the guard behaves and 1 when it does not (item 54) |
| `tools\viewer-layout-probe.js` / `tools\viewer-real-media-probe.js` | #76's two viewer probes. Both call the shared guard above before they clear, fetch or kill anything, and both exit `4` when an instance they did not start is up: measured against `DBEE20A60273…E072` with a foreign scratch copy running, each printed `not measured: the probe refused before it started (exit 4)`, named that pid, and left it alive. The layout probe has since been re-run live on that same artifact — `VERDICT: all cases OK`, 3 cases, exit 0, 0 instances left. The real-material probe has **not** been re-run: it needs the gitignored link list plus two login cookies this machine does not have, so no result is quoted from it this round (item 54) |
| `tools\webview-range-probe.js` | #79 step 2, measured in the shipping runtime: the **debug** exe in its own scratch folder, a loopback server the probe started itself, a fixture WAV it writes from bytes, and an `<audio>` element DevTools creates in the page. Three server manners — advertises `Accept-Ranges`, sends no header but honours `Range`, ignores `Range` — and per manner the requests, the statuses and the bytes the player cost. The measured facts are item 55; the probe's own verdict line is `all cases OK` / `N case(s) broken`, it calls the same `probe-guard.js` as the rows above, and it exits `4` when an instance it did not start is up |
| `tools\multiwindow-probe.js` | #22, two windows on one vault, in the shipping runtime: the **release** exe copied into its own scratch folder (`%TEMP%\goon-multiwindow-probe`), a throwaway vault plus two 1×1 PNGs the probe builds from bytes, a DevTools port, and the Win32 "what a person can see" count taken per process id with the same exclusions `panic-tap-test.ps1` uses. A page is chosen by **asking it its own window label**, never by DevTools target order, and a page with no `__TAURI_INTERNALS__` is not counted as a window (measured: a wedged app's second window sits on `about:blank` with an empty body). 22 checks in three states, last run 20 measured / 2 not measured: one window before / `open_window` / two pages / the same title on every window / the second page is the app / one vault core / a row stored in one window shows in the other / view state is per-window / the shell's window count / **a second launch on an unlocked vault opens another window** / **and that window is the app on the same vault, with its own view** / `close_window` / locking closes the extra window / the panic tap hides both and reveals one / closing the configured window leaves the other working / a lock with no configured window reloads instead of quitting / the panic tap with no configured window / **a second launch with no vault open reveals and adds nothing** / closing the last window quits / no GoonFlow left behind. Not measured by it: the native folder picker in an extra window, and **middle-click on the taskbar icon**, which is a shell gesture no probe can press (item 59). It calls the shared `probe-guard.js`, kills only the tree it started, deletes only the folder it made, and exits 0 all held, 1 one did not, 3 the probe itself broke, 4 something was not measured (item 59) |
| `tools\probe-cdp.js` | not a probe: the **one copy** of how a live probe talks to a page — a free devtools port, the target list, **one client per page target** (a second connection to a page a run already holds neither opens nor fails, it waits, which hung a whole #22 run), a deadline on every connect and every `Runtime.evaluate` (a wedged app answers nothing at all), a GoonFlow window recognised by **asking the page its own window label** rather than by target order, and `allTargets`: the unfiltered list, so a probe can tell *"no extension is loaded in that browser"* from *"an extension is loaded and said nothing"*, and it answers `null` when the list did not answer, because an empty list and an unreadable list are different facts. `tools\pairing-probe.js` runs on it; `tools\multiwindow-probe.js` still carries its own copy of the same three rules — that duplication is what this file exists to end, and it is named here instead of fixed silently |
| `tools\pairing-probe.js` | #66, one-click browser pairing in the shipping runtime: the **release** exe copied into a throwaway folder named for the second the run started (`%TEMP%\goon-pairing-probe-<stamp>`), a vault the app itself creates, attaches and unlocks, then a page reload so the window's own view matches what the process already knows, and a headless Chromium started with `--load-extension=extensions\goonflow-clip` — the extension the card ships, not a copy installed somewhere. The app's own `pair_browser` command is called from inside the page the way the *Pair a browser* button calls it, and the minted address is then asked twice: once by this probe as an ordinary HTTP client (what the page **says**) and once by that browser (what the **extension** does). The verdict is read out of the app — `app_status.companion.paired`. 23 checks in a full run: nothing paired before a press / the button and its tooltip / the address is loopback, carries a 32-hex code and holds no token / the page has no script, no token, no code, 653 B / looking at the page spends nothing / a browser holding the extension pairs with nothing typed / the paired label carries when / a spent code and a made-up code answer the same bytes / a used offer's page says so in words / the report route needs the token and writes a label / the companion answers on loopback only / a new start forgets the browser, mints a new token and refuses the old one / re-pairing after a restart is the same press / the run removes the throwaway folder it made. It calls the shared `probe-guard.js`, stops only the pids it started, prints the token's length and never the token, and exits 0 all held, 1 one did not, 3 the probe itself broke, 4 something was not measured (item 60) |
| `tools\clean-tree-build.ps1` | #80: does one commit build one exe? Exports HEAD with `git archive`, re-hashes every exported file against its own blob object, builds the UI and the workspace in that tree with its own `CARGO_TARGET_DIR`, and compares the frontend digest and the exe sha256 with the build `run-release.ps1` recorded. One line per question in the house's three states, `PASS` / `FAIL` / `NOT MEASURED`; exit 0 all measured questions held, 1 one did not, 4 something was not measured, 2 it refused (dirty tree, a release build holds the lock, no `node_modules` to build the UI with). It deletes the export and its target folder at the end, so it costs ~1-2 GB only while it runs (`-keep` leaves them). Measured at tips `b064f37` and `fba0477`: exit **1** both times — the export builds the identical frontend digest and never the recorded exe (item 58) |
| `tools\scratch-census.js` | #83: how much test scratch is sitting in `%TEMP%` — entries, files, bytes, age **by write time** and a per-family breakdown under one name prefix, reparse points skipped so a junction cannot inflate the total. Access time is not used to age an entry: a directory listing refreshes it, including this tool's own walk, so an access-dated folder never gets old (item 87). Exit 0 measured / 4 no temp folder to read. A **census, not a gate**: a kept folder, a leaked folder and another run's live folder look the same from outside, so the gate is in the tests (`the_scratch_guard_removes_the_folder_it_made`, and `facts.rs`'s scale test asserting its own prefix empty). It reads and never deletes (item 57) |
| `tools\codec-id.js` | #74: which codec a container declares, read out of the file's own header (Matroska `CodecID`, MP4 sample-entry fourcc), because the tile path never reads one and a matrix row can only name the container it sniffed. Read-only; a file it cannot read is named and costs the run its exit code rather than printing a guess. Exit 0 every file answered / 1 one unreadable / 4 no file named (item 56) |
| `tools\playback-autoplay-probe.js` | #108, two questions in the shipping runtime: what this WebView2 decides about `autoplay`, and whether the vault's player record reaches the element the app builds. The exe runs in its own scratch folder (`%TEMP%\goon-playback-probe`, so its `app-data` lands beside it), a loopback fixture host the probe starts itself, and the page is **proved to be this run's** before anything is measured — `app_status.appData.path` inside the scratch folder *and* `plugin:app|identifier` answering the identifier the exe was built with. Five hand-built `<video>` cases (unmuted `autoplay`, muted before it is attached, mute moved while a clip is open, `play()` with no gesture, `play()` after a trusted click), then the app's own viewer under real mouse clicks: the defaults, a real click on the *mute* box read back out of the vault, the element under mute on a page reloaded so its record came from the vault, controls off, loop off, and Lock + Unlock + reload for "kept with the vault". A switch write is a command the page sends and an answer that lands later, so the vault is read until it answers or a bounded wait runs out, and the read count and milliseconds print with the answer. It separates **PROBLEMS** (the app answered wrong) from **NOT MEASURED** (this run did not get to ask), prints both, and exits non-zero for either; `--self-check` answers 25 canned cases across the identity rule, the vault-open rule, the play-url leak rule — the app's own `/vault/<id>` route is *not* a leak — and the stale-instance guard. `--probe-identifier <id>` runs beside an instance this probe did not start, on an exe built with a different identifier, which is the only route on a busy box: a second launch under the shipped identifier is answered by the running instance and never opens a webview. Exits `0` measured and held, `1` a check broke, `3` the probe failed, `4` not measured (item 77) |
| `tools\svelte-muted-check.js` | #108, no vault and no window: it compiles **the shipped `Viewer.svelte`** with the project's own compiler and reads the emit — the mute must be written as a **property** (`video.muted = …`) *before* `$.append`, inside a reactive block that is still open, so the value is on the element before the page asks it to load. `controls` and `loop` are held to the same shape, and the look-alike `defaultMuted={…}` spelling must fail the same test. A fixture of its own is not proof: one earlier version fed the compiler `let muted = $state(false)` that nothing ever wrote, the fold turned it into a constant, and the check passed for a rule it had never measured. Exit `0` held / `1` it does not (item 77) |
| `tools\slide-pace-check.js` | #123, no vault and no window. It compiles **the shipped `Viewer.svelte`** with the project's own compiler and reads the emit for three claims the markup cannot show: the slide show's delay is a **value** and not a literal (the app ran at a hardcoded `4000` until this card), that value is read **inside** the `$.user_effect` that owns the timer — Svelte 5 tracks `$effect` reads at run time, so there is no dependency array to read and the read's location is the only evidence that a pace changed mid-run takes effect — and the bar's keymap **stands down while a field is focused**, because every key in that bar is a shortcut (`0` is Fit, space is the slide show, ←/→ step). The bounds are also run for real against `apps\desktop\src\lib\slide-pace.ts`: `0`, `301`, `1e9`, `0x10`, `""` and `-3` refused with a message rather than clamped. Three look-alike fixtures (hardcoded delay, read outside the effect, no guard) must stay red; the good fixture has to **write** its pace or the compiler folds it away, which is the same trap item 77 records for the mute check. Measured red on the real file three ways, each restored byte-exact (item 94). Exit `0` every claim answered as asked / `1` one stopped holding / `4` not measured |
| `tools\command-readers.js` | #119, no vault and no window: the wire and its readers. Every `invoke("name")` in `apps\desktop\src` (and in `extensions\*`) must be a command the crate registers, and every registered command must have a reader — the UI, or a `tools\*.js` probe named as such. It prints the counts and the exceptions it refuses to silently forgive: `close_window` is **probe-only** (#22 drives window commands over DevTools, which is the app's own test surface) and `preview_mod` has **no caller at all** — a dead wire entry, named rather than deleted, because deleting a wire entry is a ruling. Measured: **95 commands, 0 broken**, and the four falsifications that show it can fail — a registered command with no reader exits `4` under `--strict`, a page call with no command exits `1`, an old `lib.rs` under the new UI exits `1` naming the two missing commands, and a file whose command block cannot be parsed exits `2`. Exit codes: `0` clean / `1` a call with no command / `2` the command list could not be read / `4` a command nobody reads, when `--strict` asks for that to be a failure (item 93) |
| `tools\job-kind-check.js` | #60, no vault and no window: the activity strip's job names, run for real. Every kind the backend starts (read out of each `.start("<kind>"` call in `apps\desktop\src-tauri\src`) must have a row of its own in `JOB_LABELS`, no row may name a job nothing starts, and an unknown kind must print **its own name** — the shipped bug this owns is the ternary chain that ended in "updates", so an extension clip printed as `updates: clipped …`. `activity.svelte.ts` cannot be imported in node (module-level `$state`, and it imports `@tauri-apps/api/core`), so the check cuts `jobKind` / `jobLabel` / `answerLine` / `isReport` out of the shipped text, strips their type annotations, refuses to run if stripping changed a body, and calls the result. `--self-check` writes five doctored copies under `%TEMP%\goon-job-kind-check` (fallback replaced by a quoted default, fallback emptied, a kind with no row, a row for a job nothing starts, `jobLabel` printing a fixed word) and every one has to answer exit `1` naming its own line. Exit `0` every case OK / `1` a case failed / `2` the shipped table or helpers could not be read / `4` no job kind found to check against (item 98) |
| `tools\media-fixture.js` | #108: the **one copy** of the fixture bytes three probes each used to write — a 30 s PCM16 WAV, the same PCM inside an MP4 (`sniff_media` reads `ftyp`, and this WebView2 refuses `ipcm` and PCM-in-WebM, while a WAV is no `VIDEO_EXTS` entry), a bigger MP4, and the bare PCM. `webview-range-probe.js --fixtures-only` prints each file's sha256 and walks the tree for a stray copy, which is how the move is proven: byte identity, not a re-run of the slow probe (item 77) |
| `tools\length-filter-probe.js` | #111, the running-app half of the "a length search freezes the app" report, in the shipping runtime: the exe copied into its own scratch folder (`%TEMP%\goon-length-probe`, so its `app-data` lands beside it), proved to be **this run's window** before anything is typed — `app_status.appData.path` inside the scratch folder *and* `plugin:app|identifier` naming the identifier the exe was built with, with `--probe-identifier <id>` as the only route beside an instance this probe did not start — then a throwaway vault it builds and checks twice (`app_status.vaultRoot`), 300 real 30 s MP4s it writes from bytes plus 300 real 320×200 PNGs (a tile nobody has cannot measure a tile read), `import_video_files` / `import_image_files` / `measure_files` through the app's own commands, and the same six predicates (`length:>1s`, `type:video length:>1s`, `length:<1s`, `width:>1`, `ext:png`, `has:thumb`) measured twice: once as the commands the view calls (page alone, page+total, the tiles that page asks for with their byte count, *select all* over the same predicate) and once typed into the real box with the view's own debounce and Enter, read back out of `.query-count`, the grid and the empty line. The freeze question is answered by a **20 ms heartbeat** the probe installs in the page, with its `requestAnimationFrame` arm kept separate and the page's own `visibilityState` printed with every gap, and the runtime arguments that would otherwise throttle that timer; `FREEZE_MS` is stated before any number is taken, so the verdict cannot be picked to fit them. The tile *paint* is printed and not judged, because the grid lazy-loads its `<img>`s and "300 of 300" is not what the view promises. Prints one line per verdict in the house's three states and exits `0` all held / `1` one broke / `3` the probe itself failed / `4` something was not measured; it stops only the pid it spawned and deletes only the folder it made (`--keep` leaves it) (item 79) |

Safety rules for this group:

- **Hold-erase destroys a vault.** Run `panic-hold-test.ps1` /
  `panic-stale-test.ps1` against a *scratch copy* of the exe in its own folder with
  no `flow.cfg` beside it, so no real vault is attached. The scripts take `-Exe`
  and `-Dir` for that reason.
- `filter-ui-probe.js` types arbitrary queries into **whatever vault the app has**
  open, so it will not start unless the scratch folder is exactly
  `%TEMP%\goon-filter-probe`, and it checks a second time after unlocking that
  `app_status.vaultRoot` is that folder before it types a single character. If the
  single-instance plugin ever hands the copy to a running app, that second check is
  what stops the probe (invariant 29: a guard that cannot fire is worse than none).

- The probe writes its recorded states to `docs/probes/filter-ui-probe.md`, tracked, and a
  run that does not reproduce that file fails with a printed diff: a rendering change
  nobody reviewed turns red instead of quietly becoming the new baseline.
- Kill leftover instances before rebuilding (`Get-Process GoonFlow | Stop-Process
  -Force`) — a running instance holds `target\release\GoonFlow.exe` open and cargo
  fails with `failed to remove file`.
- `Ctrl+Alt+L` is the real hotkey: these scripts send real keystrokes, so do not run
  them while typing something else.

## 3. Manual field-test checklist

The order below surfaces problems fastest. Each item names the issue it covers;
the board's *In review* column is the current list.

1. Unlock the real vault → schema lands at the current version, old items intact.
2. Viewer (#21): click media cards — ←/→ through the grid, `+`/`−`/`0` zoom, space
   slideshow, big stored video falls back to its poster, `i` opens the editor.
3. Extension (#19): `chrome://extensions` → Load unpacked →
   `extensions/goonflow-clip`; paste port + token from *Settings → Browser*;
   right-click-clip a rule34/gelbooru post → it lands and notifies.
4. Extract (#17, rar by #137): game tracked by a loose zip or a single-volume rar →
   *Extract…* → folder linked → ▶ Launch works. Then try the refusals by hand: a
   `.7z`, a `.part1.rar`, and a second extract onto a folder that already exists —
   each should answer a sentence that names the archive and write nothing.
5. Mods (#25): register MTool (`mtool` kind) → ▶ opens it; add a real f95 zip mod
   as `dll` kind → Apply → `.flowbak` originals + deployed chip → Revert → game
   pristine; check the ⚠ chip on an update row for a modded game.
6. Proxy (#24): `socks5://127.0.0.1:9150` with Tor Browser running → *Re-fetch
   metadata* still succeeds; Clear → direct.
7. Panic (#23): the automated part is §2; the finger pass is — from another app,
   tap `Ctrl+Alt+L` → window vanishes and jobs stop, tap again → locked window
   returns; run the crypto-erase drill on a throwaway vault; store a custom key and
   try both; tick scrub-on-lock and watch the counts.
8. Deniability (#27): copy the exe to a boring name → works; set a *Decoy title* in
   Settings → taskbar title changes at once, brand returns after re-lock; check
   `chrome.cfg` reads like nothing sensitive (D21).
9. Settings rates (#28): enable a site that was never touched → its ms box starts at
   that site's own default, not one shared number. `ingest::default_rate_ms` says
   **10 500** for e-hentai and Exhentai, **1 200** for the five repack mirrors (kimochi,
   otomi, ryuugames, nagadoki, hentaihaven) and **700 for everything else — every booru
   included**, so an e621 box reads 700. Setting one site's rate must not move
   another's, and enabling a site for the first time must not reset a rate you had
   already set (#28).
10. Layout (#29 #30 #32): shrink to the 1100×640 minimum → one scrollbar for the
    grid, sidebar scrolls on its own, long folder names wrap per character, and an
    item with many tags keeps its Save/Cancel reachable.
11. Dupes (#31): *Possible dupes* rows show `1/2` with each entry's own link/path;
    **Keep both** on an obvious false pair → it disappears and stays gone after a
    restart.
12. MTool (#33 #48): ▶ on an NW.js install → the tool opens *with the game*, not
    empty-handed.
13. Viewer (#34 #35 #42): open a picture, start an import → no flicker; `f` fills
    the screen, first Esc leaves fullscreen, second Esc closes the viewer.
14. File links (#39) + queues (#40) + batch (#36): import a browser bookmark
    export → bare booru image links store the picture (with a *no post could be
    identified* note where that is the case); typing `-has:tags` lists
    exactly those; select all → **Re-fetch metadata** fixes what the sites can
    identify, and Stop works mid-run.
15. Hidden instance + unarmed key (#41): panic-tap to hide, then run the exe again →
    the same window returns and Task Manager still shows one GoonFlow; close it with
    the X and confirm the process is gone; if another program owns `Ctrl+Alt+L`, the
    top bar shows the red *panic key NOT armed* pill and says why.
16. Item dialog (#43 #45): open a game → it opens read-only with collapsed sections,
    counts in the headers; *Edit* turns fields into inputs, changing Notes then *Save*
    returns to view mode showing what the vault holds; leaving with unsaved edits asks
    first; in a 560 px window nothing scrolls sideways and Save stays reachable.
    #43's second round: in Edit mode **Cancel** leaves the form and keeps the entry open
    in view mode - it must not close the dialog - and it still asks before discarding a
    field you changed. In the Sources section a 120-character url must not be laid over
    its own *Store* / detach control: the row wraps instead.
17. Media memory (#44): hold `→` through a hundred images and watch the GoonFlow
    working set in Task Manager - it should plateau near 200 MB, not climb; press the
    panic key mid-load, tap again, re-unlock → the viewer refetches and shows nothing
    from the previous vault session.
18. f95 and e-hentai art (#46 #50 #54): with the f95 cookie set under *Settings*, *Re-fetch
     metadata* on a thread stores the post-#1 cover **and** its tile, and the note names
     the attachment count; an
    `e-hentai.org/s/...` link still finds its gallery; a gated page says *members only*
    instead of "carried nothing new".
19. Batch counters (#47 #49): start an extract or a batch re-fetch and watch the job
    row - `done` climbs while files appear, and the *Possible dupes* list holds no
    `mmnz-game` pairs.
20. Cookie truth (#38): *Settings* has a cookie box only for f95, E-hentai and
    Exhentai (no box anywhere else). Paste something with no `xf_session` → the app
    refuses it, names the missing key, and the vault keeps the cookie it had. Paste
    a live one → the line under the box says the site answered as a signed-in
    member, with the time. Press **Check** after logging out in the browser → that
    line goes red and says the site answered as a guest. Clip an f95 thread while
    the cookie is dead → the app answers in the corner with *members only* in the site's own
    words (the reason belongs to the answer, not the item: `items.notes` is your own
    notes field and no fetch writes into it) and the Settings line marks the cookie
    stale without being asked.
21. AVIF thumbnails (#52): an f95 item clipped **before #52** (m13 or older) has no
    tile while the viewer still shows the real art — the vault always held the
    picture, only the tile was missing. **Re-fetch metadata** on it → the tile
    appears, because f95 serves its cover as AVIF and dav1d now decodes it. Clip a
    *new* f95 thread link → the tile is there without asking. A HEIF/HEIC file still
    stores fine and still says out loud that this build cannot thumbnail that format.
22. Full cover, not only the tile (#54): an f95 item clipped with **m14 or m15** kept
    only the 360 px tile, so its viewer showed a soft, upscaled version of the cover.
    **Re-fetch metadata** with this build → the app answers *image stored,
    thumbnail made* and the viewer shows the real preview-size art (59 478 bytes of
    AVIF in the measured thread). Items clipped before #52, or clipped with this
    build, already hold the original.
23. Login-walled fetches mark the cookie that failed (#55): paste an e-hentai cookie
    under *Settings* (and later make it dead, or wait for the session to expire). Clip an
    `e-hentai.org/g/…` link → the item says the gate was hit **and** the Settings line
    for e-hentai turns red by itself, with the time. Exhentai keeps its own separate
    verdict: one site dying must not mark the other stale, and a site with **no** cookie
    saved is never shown as refused (there is no cookie there to be stale). f95 has worked
    this way since #38; the EH pair did not until now.
24. Search privacy (#56): with no f95 cookie saved, *Find online matches* must not
    contact f95zone.to at all — the report carries one line, *f95: search skipped — no
    login cookie saved (Settings)*, and the run is faster because no f95 lane slot is spent
    on a request that cannot work. With a cookie, f95 suggestions appear (live probe:
    `f95 hits with cookie: 3`). A refused cookie now says so differently from having none.
25. Clips obey the politeness lane (#57): set e-hentai's rate high (its default is
    10 500 ms) and clip two gallery links in a row → the second waits roughly 10 s before
    the site is touched at all, instead of firing immediately while a re-fetch job queues
    politely behind it. Press **Lock** during that wait → no item appears. Whether the
    clip's own sentence (*the vault was locked before ehentai could answer — the link was
    not clipped*) is still on screen afterwards is **not measured this round**: #88 moved
    it into the toast stack, and `endVaultSession()` clears that stack with the session, so
    the claim needs a fresh live check. The job's note is readable in `list_jobs` either way.
    A **first** clip to a quiet site never waits, and clipping the same link twice costs no
    lane slot (the dedup answers before the queue is asked).
26. A clip is a job now (#58 #60): *+ Clip URL* on a slow site (e-hentai at its 10 500 ms
    default) → the strip gains a `clip: <url>` line with a **Stop** button while it waits.
    Clip a second link from the browser extension during that wait → the app answers *a clip
    is still running - the activity strip shows where it got to* instead of fetching twice.
    Press **Lock** during the wait → the `clip:` line stops and no item appears (that is
    #57's lane giving up). The labels must read `clip:`, `match search:`, `video store:`,
    `extract:` - never `updates:` for something that is not an update check (#60).


 27. e-hentai with **no cookie saved at all** (#46): clip a gallery link of the shape
     `https://e-hentai.org/g/<gid>/<key>/` → the cover arrives even though the page names
     no `<img>` any more. It names a **sprite sheet plus a CSS box**, and that box is cut
     out of the sheet (measured 2026-11-14: a 250x131 cover out of an 11 422 B `ehgt.org`
     sheet, 20 tiles at 200x105/200x141 out of a 4000x300 `*.hath.network` sheet). The
     title, 16 tags and the 20-page count arrive, and Sources lists one link per page.
     Clip a `/s/<imgkey>/<gid>-<n>` slideshow link instead → the gallery's **key is read out
     of that page**, because `https://e-hentai.org/g/<gid>/` without the key is a bare
     apache 404 (236 B) now - that 404 was the whole of #46 - and the page's own art is
     stored (measured `200 image/jpeg 177 497 B` for page 1, `image/webp 76 300 B` for
     page 7, with or without a referer, with or without a cookie).
 28. A rule34/gelbooru **file** link (#50), e.g.
     `https://wimg.rule34.xxx/images/9000/a6cf….jpeg?9000003` → the picture stores, and the
     note must say the tags could not be read: that site's metadata api answers a
     Cloudflare bot check (measured `403 text/html` plus `cf-mitigated: challenge` for this
     app's honest UA, for a browser UA and for no UA at all, while the file host answers the
     same link at `200 image/jpeg 678 634 B`). A rule34 **post page** still goes to the api,
     and e621 keeps its api path - its api and its file host both answer 200.
 29. Settings, cookie controls (#38): **Set** checks a paste before storing it, **Check**
     re-asks the site exactly one page, **Clear** takes the paste back out - and the rate
     box and the on/off switch must survive that. What the sites answer decides the
     sentence: e-hentai's marker is `favorites.php` (a guest is bounced to
     `bounce_login.php?b=d&bt=1-6`, a member gets 11 496 B of page, three times in a row),
     so a good cookie is no longer accused by the `/g/` 404 the site now answers to
     *everybody*; exhentai answers `200` with **0 bytes** to a real cookie, to a made-up
     `ipb_pass_hash` and to a real member id with that bad hash alike, so its verdict says
     the site could not tell them apart and the row stays un-green instead of claiming a
     working session.
 30. Viewer, the parts that used to move on their own: open a media card whose tile is
     small and whose full copy is much larger → the filmstrip and the control bar must
     not jump when the full picture lands (the media sits in a box that already fills
     the stage). **Fit** (or `0`) puts the whole picture inside the window and **1:1** (or
     `a`) shows it at its own pixels; whichever one you are on is the highlighted
     button, and the number beside them is the picture's scale against its own pixels
     (`6000×4000 px, shown at 20%`). Item 31 below is the version of that sequence the
     2026-11-15 report asked for. A video
     that exists only as a link, or as a file in a folder, says *"kept as a link or as a
     path on this machine… not played here yet"*; a video stored in the vault past 96 MB
     states its size; and neither sentence says "open it from its source link", because
     for those items there is nothing to open.

 31. Viewer, the numbers (#62, 2026-11-15 report: "Actual is always `NaN%`"). Open a
     large picture — a 6000×4000 PNG import is the measured case → the bar reads the
     honest scale (`20%` in a normal window), **not** `100%`, and the info line spells
     it out: `6000×4000 px, shown at 20%`. Press **1:1** (or `a`) → the readout goes to
     `100%`, the picture grows until one picture pixel is one screen pixel, and the
     **1:1** button is the highlighted one. Press **Fit** (or `0`) → back to the first
     number and **Fit** is highlighted instead. `+` / `-` keep working past 1:1 for a
     frame that needs it. Nothing in this sequence may ever print `NaN%`, including
     while the full copy is still loading behind its thumbnail. Item 35 is the same
      sequence, run by a script against the real exe.
 32. Viewer, ordinary pictures (#62, same report: "almost every image shows *this
     build has no decoder for it*"). An ordinary `.jpg` / `.png` / `.webp` / `.gif`
     frame shows **no** such sentence in the stage at all, and no toast either: the
     false note came from a branch that tested `shown`, which is the frame's metadata
     row and is always present. A frame that genuinely cannot be shown says so as a
     **toast** in the corner that disappears by itself, and the picture's space is
     never reduced by a sentence — the stage text is an overlay, so a 6000 px frame is
     still laid out across the whole stage with a note floating over it.
 33. Settings, the same row again (#38, second kick-back). At a normal window width
     every site row shows: name / **enabled** / rate box on one line, then the cookie
     paste box with **Set · Check · Clear** beside it on **one** line — never stacked —
     and the cookie verdict on **its own line below**, never across the buttons. The
     paste box never collapses below about 16 rem (≈256 px) no matter how long the
     verdict sentence is, and hovering the box shows that verdict as a tooltip. Resize
     the window narrow: the row re-wraps, the buttons stay on one line and the box
     keeps at least 10 rem. Press **Check**: the answer appears both under the box
     (it stays) and as a toast (it leaves).
 34. One toast system for the whole app (#62's "this should apply for almost all
     warnings"). Store a picture from an item's attachment list → the corner says
     `stored image/webp (240 KB)` and vanishes on its own; so do *Clear* on a cookie
     (`… cookie forgotten`), a *Keep both* on a dupe pair, an update check, a match
     search, a scrub report, a refused launch and a mod that would not start. None of
     them may leave a line of text wedged between the controls it came from. What
     **must** stay written in the panel: a site switched off, *panic key NOT armed*, a
     cookie's per-site verdict, and a value the editor refuses. Press the panic key or
     **Lock** while a toast is up → the toast is gone with it, like the media cache.

  35. Viewer, **Fit** and **1:1** measured rather than assumed (2026-11-22 report:
      "Fit still doesn't make the image actually fit to the screen size… certain images
      show both as selected even though the image resolution definitely doesn't fit").
      The cases are the ones `tools\viewer-layout-probe.js` generates, imports and
      clicks for real — **2400×1600**, **1200×3000** and **600×400** PNGs in a 1380×860
      window. The two large ones must open *contained*, with the readout at their real
      scale (`45%` and `24%` in that window) and **Fit** as the only lit button; **1:1**
      must draw them at exactly 2400×1600 and 1200×3000 (`drawn/own 1.000`, bar `100%`)
      and leave the stage scrollable to **every** part of the frame — top edge and left
      edge reachable, not clipped behind a centred zoom. **Fit** returns them to the
      opening size in one press. The 600×400 picture is *smaller* than the window, so
      **Fit** has to enlarge it: it opens at `168%` filling the stage height —
      `1006×670` drawn in the `1348×670` box that measurement had — **Fit** the only
      lit button, and the bar saying
      `600×400 px, shown at 168% · Fit is enlarging it to fill the window`. Pressing
      **1:1** draws it at exactly 600×400 — smaller than the stage, `100%`, **1:1** the
      only lit button — and the bar adds `· Fit would be 181%`, quoted against the
      `1348×723` box that measurement had (the stage had 53 px more of itself at
      that moment, and Fit is always quoted against the box as it is then), so the
      difference between the two buttons is stated rather than implied. Nothing in this
      sequence may print
      `0×0 px` (the size was read off a detached `ImageBitmap`) or `zoom 100%` (the
      transform standing in for a scale the app did not know).
   36. The same buttons on **the material a real library holds**, not generated fixtures
      (2026-11-23 report, #65: the gelbooru jpeg named there "still has the same bug… it
      also seems to recur with anything animated and some e-hentai images").
      `tools\viewer-real-media-probe.js` clips the links in
      `tools\viewer-real-media-cases.json` (gitignored, see DEVELOPMENT §5) plus a stored mp4
      into a throwaway vault and measures every item at two window sizes; run it by hand
      (cookie-gated hosts read `GOON_F95_COOKIE` / `GOON_EH_COOKIE`). What it must show, in a
      1380×860 window with a 1348×765 box:

      - **1200×850 jpeg** — opens at `90%` filling the height (`1079×765` drawn), and at
        `130%` / `1559×1105` in a 1920×1200 window. Before the fix: drawn 1200×850 in the
        big window, 77% of the box, Fit and 1:1 both lit, pressing Fit doing nothing.
      - **176×256 gif** — opens enlarged to fill the height (`299%`, `526×765` drawn,
        still animating), and **1:1** drops it to exactly 176×256. Before: 176×256 at Fit,
        36% of the box; `431%` / `759×1105` in the big window.
      - **stored mp4** — the bar prints its own `1280×954`, read from `loadedmetadata`,
        and Fit contains it inside the box (`80%`, `1026×765`). The tile that stood in for
        it while the file decrypted must never be described as the picture: before, the
        bar read `360×268 px, shown at 100%` above a clip laid out **past the bottom of
        the stage** (954 px in a box with 712 px), with Fit, 1:1 and ± doing nothing at
        all.
      - **e-hentai gallery page** (`image/webp`, 1280×1811) — shrinks to fit (`42%`,
        `540×765`), reaches exactly its own pixels at 1:1, `full-res in vault` in the
        info line.

      For every item the info line’s `N×M px` must equal the frame actually on screen,
      ± and 1:1 must be enabled for a gif and a video, and nothing may spill out of the
      stage while Fit is selected. `--reuse` re-measures a vault an earlier run filled.

      The run on 2026-11-23 covered 12 items × 2 window sizes and printed
      `VERDICT: 0 of 24 cases broken`. Six of those measurements had **no picture on the
      stage at all** — two 18–19 MB gifs and a video link, none of which the app stores — and
      the probe reports those separately instead of failing them, because the stage says
      so in words (`nothing viewable is stored for this item … Press *Store* under
      Sources`). That storage gap is #72 (the 16 MiB cover-art ceiling applied to booru
      originals) and #64 (videos), not a geometry bug: an item whose bytes were never
      stored must show the sentence, must not print a pixel size, and must leave the zoom
      buttons disabled with the readout at `?`.

   37. **A linked video file can be stored in the vault** (#64, 2026-11-25: the
      report was `http 403 Forbidden` on a rule34 `.mp4` link that plays in a
      browser). Press *Store copy in vault* on an item whose source is a direct
      file link: it must store and report its size, or, if the host really
      refuses, the message must name the host that answered, the status, and where
      a redirect took the request — never a bare `http 403 Forbidden`. To check the
      wording without a real download, point the source at a local stub that
      answers `200` with `text/html` (rule34's real answer to a wrong referer is
      exactly that, behind a `302` to `hotlink.php`): the store must refuse,
      say it was a web page rather than a video, and leave **no** `kind=video` row
      holding the CAPTCHA. The replay lives in `http::live_probe` (ignored, live):
      `store_video replay, referer https://rule34 -> 403` while the URL's own origin
      and `https://rule34.xxx` both give `200 video/mp4 59 083 373 B`.
   38. **A picture is sized against the right ceiling** (#72, 2026-11-25 report:
      ordinary booru gifs of 19 185 473 and 18 910 422 bytes were refused outright,
      leaving the item with no bytes *and* no tile). Clip a booru post whose file is
      a big gif: it must store, and the tile must exist. The regression is asserted
      in `sniffed_bytes_not_the_url_decide_what_is_stored`: the same 19 MB gif is
      accepted as the artwork (`media::MAX_MEDIA_BYTES`, 96 MB) and still refused as
      **cover art** (`MAX_COVER_BYTES`, 16 MB). A refusal must name the size, the
      limit and what to do instead (`is 18 MB, over this app's 16 MB limit for cover
      art`, `… save the file and add it with + Images`), never a raw byte count.

  39. **The repo holds no url that names a real item** (found while reviewing #76:
      33 content urls - post ids, file hashes, one gallery gid **and its showkey**,
      one f95 poster avatar id - sat in committed test data and docs). The check is
      `fixture_urls_in_the_repo_are_never_real` in goon-core: it reads `git ls-files`,
      scans every tracked text file for a url that addresses one item (a CDN file link,
      a post id, a `/g/<gid>/<key>/` gallery, a `<slug>.<id>` thread, a content hash, a
      file named by a number) and insists every id inside it is placeholder-shaped. It
      prints its coverage - 106 tracked text files, 57 content-shaped urls at the time of
      writing - and `the_audit_refuses_a_real_shaped_url` feeds it real-shaped urls and
      insists it reject them, so it cannot rot into the vacuous `CLEAN` of DEVELOPMENT §4
      item 29. Live probes take their target from `GOON_PROBE_*` instead (same item, §4
      item 30).

      **The same check grew a second half on 2026-12-14, and it is the half that had been
      missing.** Six `file:///` fixtures out of the operator's real `Videos` and
      `Documents\New folder\Media` folders had been committed since the M1 field report — four
      in a `#[cfg(test)]` array in `ingest.rs`, two in a bookmark-HTML string in `bookmarks.rs`
      — and the url scan never saw them, because a local path has no host and no id token and
      the scan only looked at `http`. The folder names *are* the identifiers, which is why a
real one discloses more than a url does. So the one test in `audit.rs` scans local paths too,
**and the day it landed that half was widened once more**: it collects a `file:///` path and any
scheme-less drive path that carries a tell-tale - a `Users` folder, a media file extension, a
`%XX` run, or a bracketed group tag. That is how a clip filed on a **second drive** gets seen at
all: a `Users`-only scan never collected one, so the bracket and percent tests could not run on
it however many tests ran. The scheme-less scan also requires the drive letter to stand alone
before its colon, or the last letter of `https` plus `:/` reads as a drive root and every CDN
link in the repository comes back reported as a local path. A fixture escapes in two declared
ways only: a name from `FAKE_MARKERS` on the line, or a root from `declared_root` (an invented
user folder, the build output, this checkout's own tree, the probes' temp folder, a
`no-such-dir`). One exemption word was **dropped** the same day: `placeholder` was matching the
HTML attribute `placeholder=` on the clip box's own example line, so that line passed by
accident rather than because the fixture declared itself, and deleting the word left the tree
green with nothing flagged - the measurement that says the exemption was never load-bearing. The
example the clip box shows and the one the user guide quotes are the same string, and both carry
an `example` folder in the path now. The fake-name exemption is **line-scoped**, so one declared
fixture exempts every path on its line: that is why the plant below is planted one path per
line, and it is a limitation of a check that is not allowed to guess, not a strength.
`the_audit_refuses_a_real_shaped_local_path` keeps it honest, assembling its real-shaped strings
at run time so the check cannot ship the thing it hunts. Measured on this tree with the widening
in: `fixture audit: 126 tracked text files, 124 content-shaped urls, 0 not obviously fake` and
`local-path audit: 70 local path mentions, 0 not obviously fake`. The first line is the unchanged
number; the second went **down** from 81 because a `file:///` path used to be collected twice -
once by its scheme, once again as a bare drive path - while the coverage grew to media files on
any drive. Nine real-shaped paths planted into a tracked file, **one per line**, refuse **8** of
them and fail the test (exit 101). Three of the eight are no-username paths on a second, third
and fourth drive - the class the widening was written for, and the class the pushed rule never
collected at all - and the ninth planted path, a media file on another drive under a folder
called `example`, passes because it declares itself. Removing the plant returns it to 70
mentions, 0 refused, exit 0. The fixtures keep every shape their tests assert on - drive letter,
`%20` nesting, a bracketed group with an apostrophe, percent-encoded CJK (`サンプル` / `例の動画`:
"sample" and "example video") - under a user folder called `example`, and the twelve media paths
on a bare drive (`ingest`, `db`, `query`, `video`, `videothumb`, the clip box, the user guide)
now carry an `example` folder for the same reason. **Still open:** only the tip is fixed.
Measured 2026-12-14 per path, not estimated: the removed strings are 2 commits deep in
`origin/main` and 1 commit deep in each of the two stale feature branches - both fully merged (0
commits ahead of `main`), yet both still **serving the old file contents at their own tips**,
which is where a casual reader finds them first - and the repository has 0 forks, 0 watchers.
Rewriting `main`'s history is a separate operator decision, recorded on #84 with its costs.

   40. **Schema v10: an old vault upgrades without losing one tag** (#76 stage
      S1). Unlock a field-test vault made before this change: the grid holds the
      same items, every item's tag chips are the tags it had (the rebuild reuses
      the old tag ids, so `item_tags` never moves), the schema is at v10, and
      unlock must not stall — the upgrade reads no stored file at all, so a big
      vault is as quick as a small one. The
      automated trio that pins it, measured 2026-11-26 with `cargo test
      --workspace` = **146 passed, 0 failed, 8 ignored** (goon-core 40, desktop
      100 + 8 ignored, vault 4, locator 2):

      - `v10_rebuild_keeps_links_folds_names_and_backfills_facts` builds a
        v9-shaped vault by hand (6 tags, 6 item-links, 4 media rows whose bytes
        are **real files** — a 3-frame gif, a still PNG, a 6-byte gif stub and a
        tile), runs the migration twice, and asserts all **6** links still point
        at the tags they used to; `female:big_breasts` folds to `big_breasts`
        while `foo:bar` folds to **itself** (an unknown prefix is part of the
        tag); **0** rows gained a site (the backfill never invents provenance,
        invariant 21); `f95-completed` became `site_flag`; every stored row came
        back with `bytes` equal to its own plaintext length and **every** fact
        that needs the file still NULL — the upgrade reads no file, so the
        pre-v10 `0 px` row became NULL rather than a size `width<400` would
        match. Then the facts pass runs: `refine_stored_facts(&conn, 2)` returns
        `scanned 2, dims 2, animated 1, still 1` and writes `4x4 / animated=1`
        for the gif and `8x8 / animated=0` for the PNG; the next call scans the
        1 unreadable row and leaves it NULL; the third call scans **0** rows,
        which is the resume marker working; and the tile row never gained an
        animation fact.
      - `encrypted_media_length_equals_the_plaintext_length` runs the very
        statement the backfill uses (`bytes = length(data)`) inside a **real
        SQLCipher vault** on a body of **1 048 613 bytes** (1 MiB + 37, many
        pages deep) and gets **1 048 613** back, and the BLOB round-trips byte
        for byte. Every `size>` query depends on that being true.
      - `animation_comes_from_the_container_chunks` proves `animated` is read
        from the file rather than its name: `image`'s own encoder gives
        `Some(false)` for a 1-frame gif and `Some(true)` for a 2-frame one; a PNG
        with an `acTL` chunk and a WebP with an `ANMF` chunk are `Some(true)`; an
        mp4 is **`None`** — not probed, which is not the same as "not animated".

      What a user notices before stage S7 runs the facts job: `size>` works for
      everything (byte lengths come from the migration, free), while `width>`,
      `type:gif` and `length>` only match items stored from v10 forward. That is
      the honest state, not a bug to paper over — the pass costs about the time
      it takes to read the library once (measured **185 ms** for 1 000 rows at
      200 KB, ~1 GB/s), so it runs as a job with progress, never inside unlock.

   41. **The query box is understood before it is ever run** (#76 stage S2). Each
      worked example in `docs/plan/76-plan.md` §4 parses to the AST the plan
      promises, and the same set **prepares and binds as real SQL against the
      real v10 schema**, so stage S3 has nothing left to discover. Pinned by the
       `goon-core::query` tests, measured 2026-11-26 and again after the S2
       review pass described below, with `cargo test --workspace` = **209
       passed, 0 failed, 8 ignored** (goon-core **102**, desktop **101** + 8
       ignored, vault 4, locator 2):
      ignored, vault 4, locator 2):
      - one test per worked example, all **14** (`example_01…example_14`), plus
        `every_placeholder_has_exactly_one_parameter` over **28** queries (the `?`
        count equals the parameter count, and the parenthesis depth returns to
        **0**) and `every_example_is_sql_the_schema_can_run` (the same 28
        prepared, bound and stepped against `init_schema`'s v10 tables in
        memory). The depth check earned its keep immediately: `type:video`'s
        extension arm was one parenthesis short, which SQLite would have refused
        to prepare and no AST test would have caught.
      - the colon stays overloaded on purpose: `female:big_breasts`, `foo:bar` and
        `other:variant_set` are literal tags, and so is the `<site>:<name>` form
        (`ehentai:big_breasts`, `local:clip`) — plan §9 decision 2 deliberately
        does not reserve that shorthand, so a grammar sugar added later cannot
        break a query that exists today. Meanwhile `ext:banana` is a **predicate**
        whatever the value (`ext_is_reserved_whatever_the_value_is` — reservation
        must not depend on what a vault happens to contain), and
        `tag:"ext:something"` / `tag:"type:video"` / `tag:size` are the escape
        hatch back to a literal name that contains a keyword.
      - `a_date_is_compared_as_a_number_never_as_text` pins the trap that would
        otherwise live forever: SQLite reports `'999999999' > '1000000000'` as
        **1** and `CAST('999999999' AS INTEGER) > CAST('1000000000' AS INTEGER)`
        as **0**, and every `added:`/`updated:` plan emits
        `CAST(items.created_at AS INTEGER)` with only `Value::Int` bound. A bare
        `added:2026-11-01` is the **UTC day** `[1793491200, 1793577600)`, not one
        second; `added:>=2026-11-01` binds the day's start; `added:>2026-11-01`
        binds the next day's start; `2026-02-29`, `2026-04-31` and
        `2026-11-01T25:60` are refused rather than quietly normalized.
      - facts never measure a tile: `a_fact_never_measures_a_thumbnail` demands
        `m.kind IN ('full','video')` in every `size>`/`width>`/`height>`/`ratio:`
        fragment, and only `has:thumb` may look at the tile — the lie the code
        map's review note 1 warned about.
      - an error is a value, never a crash or a guess: `size>x` answers with
        `size>100mb`, `length>1:70` explains that minutes and seconds are 0-59,
        a lone `-` says it negates something, `"summer witch` says the quote
        never closes, `tag>big_breasts` says the keyword matches by name, and
        `status:wishlist` is refused in the **media** scope with a message naming
        Games — D14 enforced in the grammar, not only in the rails.
      - one vocabulary, not two: `ingest::VIDEO_EXTS` **is**
        `goon_core::query::VIDEO_EXTS`
        (`media_ext_follows_the_grammars_video_list` in `ingest`, which iterates
        the grammar's own list rather than a copy of it), so `type:video`
        cannot miss a file the importer called a video.
      - `an_id_predicate_is_exact_and_knows_the_real_id_shape` pins the id shape
        against the code rather than the plan: ids are `new_id(prefix)` —
        `c-1f9a2b7c11d4e5a6b7c8`, hyphen included — not the ULID plan §4 sketched,
        and an id that simply does not exist is a query matching nothing, not an
        error (only `id:cl/ip`, which cannot be an id, is refused).

      The second review pass (same day) added the half the AST tests could not
      see — what the planned SQL *selects* — so `query.rs` grew a synthetic
      fixture library (`seeded_library`, `fixture_item`, `matched`) and runs the
      planned `WHERE` against the real v10 schema:

      - **a negated fact plans the contrary comparison, not `NOT (…)`**
        (`a_negated_fact_never_counts_an_unmeasured_item`, `Cmp::opposite_sql`,
        `Term::self_negates`): `NOT (bytes > ?)` is true of an item nobody ever
        measured, so `-size>1gb` becomes `bytes <= ?` and the never-probed item
        is missed by both halves. Existence and derived predicates (`has:`,
        `stored:`, `source:`, `ext:`, a tag, a date) stay plain complements,
        because there is no unknown behind them. `type:` negation is derived the
        same way: `-type:video` wants a still row, `-type:image` wants a video
        row *or* an animated one, and a gif arm may read `kind IN
        ('full','video')` — it is not tied to the container alone.
      - **the three #40 rails are the same predicate in grammar text**
        (`the_old_source_queues_are_the_same_predicate_in_grammar_text`):
        `stored:local-only` is the old `local_only` badge word for word
        (`EXISTS sources site='local'` **and** `NOT EXISTS sources
        site<>'local'`), `-stored:disk` is `no_local`, `-has:tags` is `no_tags`,
        and the plan's `WHERE` counted by `COUNT(*)` equals what
        `db::source_stats` badges — so a preset chip cannot silently widen a
        queue the user already knows. That is why `stored:` has **four** values
        (`vault | disk | local-only | link`), and
        `closed_values("stored")` is what the error text lists.
      - a value never reaches SQL text: `every_placeholder_has_exactly_one_parameter`
        over **26** queries, and `a_value_is_bound_and_never_written_into_the_sql`
        which strips the code-owned fragments (`CODE_OWNED_DIGITS`: `SELECT 1
        FROM`, `animated = 0/1`, `height > 0`) and then insists no bound value's
        own text appears anywhere in the statement — the case the placeholder
        count cannot catch. `a_quoted_phrase_cannot_reach_the_sql_text` runs
        `"); DROP TABLE items;--"` as a phrase and checks the library still has
        the rows it had.
      - the bounds are refused, not guessed: `MAX_TERMS` **50** and
        `MAX_INPUT_CHARS` **2 048** (past which SQLite answers with a prepare
        error instead of a result, so the grammar says no first), a negative
        pixel count, a colon-form length whose milliseconds would overflow
        (`length>999999999999999:00`), a five-digit year, an epoch past
        `LAST_DATE_EPOCH`, and empty `""` / `circle:` / `tag:` values. Every
        epoch computation is `checked_mul`/`checked_add`: before this, a
        12-digit year overflowed — a panic in debug, a wrapped timestamp in
        release.
      - invisible input is caught where it is grammar: control, format, bidi,
        zero-width, en/em dash and fullwidth colon are refused **inside a term**
        (an en dash is not the `-` that negates, and that mistake is invisible),
        while inside quotes the text stays verbatim data, because a scraped
        title really does contain soft hyphens and NBSP.
      - `circle:` and `rating:` are valid in **both** views
        (`circle_and_rating_are_valid_in_both_views_because_items_carry_them` —
        the columns are on the shared `items` row and an e-hentai gallery has a
        circle), and only `status:` is Games-only
        (`status_is_games_only…`). Plan §1 said "Games get `status:`/`circle:`;
        Media never do", which contradicted §4's own vocabulary table; the
        sentence is corrected, and `keyword_hint(Scope::Media)` is generated from
        `keywords()` so a hint list can never drift from the grammar.

      What it costs, measured 2026-11-26 with a throwaway harness over 20 000
      rounds (the per-keystroke path stage S5 will use): parse+plan is **0.0032 ms**
      for one term, **0.0096 ms** for three, **0.0199 ms** for seven; typing the
      longest worked example parses every one of its **77** prefixes for **0.62 ms**
      in total. The parse is noise next to the SQL it feeds, so the suggester can
      re-plan on every debounce tick without a cache.

    42. **100k items, filtered, in milliseconds** (#76 stages S2 and S3, plan §6/§8.3).
      `cargo run -p goon-core --release --example filter_scale_probe` builds a
      throwaway plaintext vault under `%TEMP%` (**100 000 items**, 10 tags each
      ≈ **1 000 000** `item_tags` rows, 20 000 distinct tags, half vaulted, 70 %
      of those probed, the rest deliberately un-probed so invariant 27 has rows
      to hide) and prints p50/p95 for the two things stage S3 does.
      `GOON_SCALE_SUGGEST_ONLY=1` runs one section only — the query-box keystroke read (#95,
      item 62) — and that run prints its own *NOT MEASURED in this run* list naming the sections it
      skipped, so a partial run can never be read as a full one.
      `GOON_SCALE_ORDERS_ONLY=1` runs the worked-example table, the fact-key-columns
      section and the typed orders, and nothing else, for that same reason and with that
      same self-naming list: a full run of this file takes minutes on this box, and a card
      about the sort needs the orders, not the tag-shape study (item 65). A section whose queries are
      measured in minutes names its own run count on each line (`1 run` against `5 runs`) rather
      than trading honesty for wall time. The grid call is
      `db::search_items`: a 300-row page **and** the paired `COUNT(*)`, which is the
      one call the desktop makes. `db::count_matches` is timed on its own as well, so
      the difference between the two columns is what the page alone costs — the
      number stage S5 needs to decide what may run on every keystroke. Fixture ids,
      titles and tag names are synthetic (`fixture_tag_00421`), the media BLOB is an
      8-byte stub, and the whole thing is deleted again. It also prints
      `EXPLAIN QUERY PLAN` for five shapes through `db::planned_where` — the same
      string the shipping code builds — which is where the one cost the grammar
      knowingly accepts is recorded: `CAST(created_at AS INTEGER)` makes an index on
      the TEXT stamps useless, so `added:` is a **scan** of `items`.
      `tools/filter-scale-20261126.log` (release build, plaintext vault, 104 MiB,
      built in 13.8 s): the slowest grid call is `big_breasts -anal` at **330 ms
      p50 / 331 ms p95** (29 654 matches) and the dense single tag `big_breasts`
      (64 092 matches) at **288 ms**. The shape of the cost is the finding, not the
      worst case: the paired total on its own is **88 ms** for that tag, and it
      **dominates** a fact query — `size>100mb type:image` is 157 ms as one call,
      153 ms of it the count, `ratio:>2 height>800` is 184 ms of which 174 ms is the
      count, `-size>1gb type:gif` 172 ms of which 162 ms is the count.

      Subtracting one column from the other is how stage S5 chooses what to re-run
      while the user types, and the answer is **the grid, not the total**:
      `stored:local-only` costs 92 ms as a call but only 2 ms of page and 90 ms of
      count; `added:` windows 16/15 ms; `size>100mb type:image` 4 ms of page;
      `type:video length<1:30` 8 ms; `circle:"Red Sun" rating:>3` 20 ms.
      So at 100k items a keystroke can afford a page, but must not pay ~170 ms for a
      total nobody has read yet. The fixture is also what makes `-has:tags`
      measurable — one item in twelve carries no tags at all, and 1 in 6 knows no
      extension, which is the pre-v10 gap #77 has to close before `ext:` means what
      it says.

      Two numbers the log records on purpose rather than leaving to be inferred.
      `ext:gif ext:mp4` matched **0 rows by construction** *as the vault was at that
      moment* — `db::set_item_extension_tag` writes one tag per call and nothing called
      it twice — so the conjunction the plan's example shows looked like a query that can
      never be true, which stage S5 handled as a hint ("did you mean `ext:gif` **or**
      `ext:mp4`?") rather than a result. That construction is gone: stage S7 tags every
      file an import stores, so one item can answer both terms, and the hint was deleted
      with its premise (item 52). The measurement above stands as what that fixture
      held; the sentence about what is impossible by construction did not. And the `EXPLAIN QUERY PLAN` lines show
      `size>100mb`, `type:video` and every `added:` window start with `SCAN items`
      plus a correlated `SEARCH m USING INDEX media_hash_idx (item_id=? AND
      kind=?)`: the plan shape is item-at-a-time with an index probe per item, so
      the cost is the **`items` row count**, not the match count. A tag query is
      the opposite shape - `MULTI-INDEX OR` over `tags_fold_idx` / `tags_name_idx`
      then `item_tags_tag_idx` as a covering index - which is why it gets *slower*
      the more items match.

    43. **The planned predicate, run: `db::search_items` and its four siblings**
       (#76 stage S3). The grammar proved what a query *means*; these tests prove
       what it *returns* once the view scope, the paging and the sidebar aggregates
       are attached — all against the synthetic `query_fixture()` vault, whose ids
       are `q_big`, `q_small`, `q_unprobed`, `q_video`, `q_disk` and `q_game`.
       Measured 2026-11-26 with `cargo test --workspace` = **217 passed, 0 failed,
       8 ignored** (goon-core **110**, desktop **101** + 8 ignored, vault 4,
       locator 2):
      - `a_never_measured_item_matches_neither_a_fact_nor_its_negation` is the
        invariant-27 pin stage S3 exists to hold: `q_unprobed` has a stored row with
        every fact column NULL and appears in **neither** `size>1gb` nor
        `-size>1gb`, neither `width>1000` nor `-width>1000`. `animated` is the same
        story: `q_video` keeps it NULL because a container says nothing about
        frames, so that row answers neither `type:gif` nor `-type:gif`.
      - `the_page_and_the_paired_total_come_from_one_predicate` and
        `the_total_counts_the_result_and_the_page_limits_the_rows`: a page of 2 out
        of 5 media items reports `total = 5`, and the games total counts the games
        library. The old grid capped both numbers at `limit` and never said so —
        which is what plan §9 meant by "there is no server-side *everything
        matching this query*" (rulings C).
      - `select_all_ids_are_the_whole_result_in_grid_order`: `search_item_ids`
        carries no `LIMIT`, the page is a **prefix** of it, and five pages of one row
        each hold every id exactly once. That test is why the order is
        `updated_at DESC, items.id`: `q_big` and `q_small` were stamped in the same
        second — which is exactly what an importer writes to a batch —, and
        without the tie-break page 1 and page 2 are independent sorts that repeat
        one row and silently drop the other.
      - `the_view_scope_is_what_keeps_kinds_apart_not_the_query`: a `status:` plan
        parsed in the **games** grammar and run through the **media** scope returns
        nothing, because `db::planned_where` ANDs the view scope in first. So D14 is
        enforced in SQL rather than left to the UI to remember — and the media
        grammar still refuses the word outright.
      - `the_tag_cloud_and_the_site_counts_follow_the_query`:
        `top_tags_matching` and `counts_by_site_matching` count the **current
        result**, so `source:gelbooru` leaves an empty tag rail instead of offering a
        chip that produces an empty grid — the drift the old whole-library rails
        lived on. `stored:local-only` narrows the site counts to one row.
      - `a_query_reading_unmeasured_facts_says_so_on_the_page`:
        `SearchPage.needs_facts` makes `total = 0` from `size>1gb` a "not measured
        yet" rather than an answer, while a tag query does not get to claim the
        vault is unmeasured.
      - `the_scope_is_anded_before_the_plan_never_replaced_by_it` pins the
        composition itself. And the fixture stamps are ten digits wide because the
        grid orders by TEXT `updated_at` with no `CAST`: that equals a numeric order
        only while every stamp has one width, which is the contract
        `now_epoch_text()` keeps, and `items_updated_idx` is the index the page
        walks — a `CAST` there would trade that index for a full sort of the table.

    44. **The box, read while it is being typed: `filter_suggest` and the wire that
       carries a query** (#76 stage S4). S3 made the query select rows; S4 puts it on
       the wire and makes the box autocomplete. Measured 2026-11-26 with
       `cargo test --workspace` = **229 passed, 0 failed, 8 ignored** (goon-core
       **120** (was 110), desktop **103** + 8 ignored (was 101), vault 4, locator 2);
       `apps/desktop` `npm run build` clean and `svelte-check` **0 errors, 0
       warnings**, because `api.ts` is part of this contract (invariant 6).
       `tools/cargo-test-s4.log`, `tools/cargo-s4-desktop.log`,
       `tools/cargo-clippy-s4.log`.
      - `the_view_vocabulary_on_the_wire_is_two_words_and_no_others`: `Scope::parse_wire`
        takes `media` / `games` and refuses anything else **naming both**, so a
        frontend typo is an error the user can read rather than a silent default to
        one library.
      - `a_token_mid_flight_splits_into_the_query_and_what_is_being_typed`: the
        suggester sees the box as two things — the query *without* the token under the
        caret, and the token itself. `source:ehentai bi` keeps `source:ehentai` as the
        base (so the counts are measured against it) and `bi` as the value; `-stor`
        keeps `negated = true` with `keyword = None`, because no operator has been
        typed yet; and `size>10` and `size:>10` resolve to the *same* keyword, so a
        token cannot be a predicate in the parser and a tag name in the suggester.
      - `a_colon_inside_a_tag_name_is_not_a_keyword`: `female:big` is one tag name
        (`keyword = None`), the same rule that keeps a site vocabulary's `female:`
        prefix importable (plan §4).
      - `there_is_nothing_to_suggest_when_there_is_no_partial_token`: no candidates for
        an empty box, for `big_breasts ` (the term is finished), for a closed phrase
        `"summer witch"`, or for an **open** quote (`circle:"Red` wants a phrase and
        this pass has no phrase candidates); `status:wishlist` in the media box has no
        candidates either, because the media grammar already refuses it — while a bare
        `status` is honestly a tag name there and stays completeable. A box whose base
        does not parse (`type:banana bi`) gets nothing: completing past an error would
        hide the inline error the form is showing.
      - `the_suggester_only_offers_values_it_can_be_honest_about`: `type:`, `stored:`,
        `source:` and `ext:` can be completed; `size:`, `length:`, `width:`, `height:`,
        `ratio:`, `rating:`, `added:`, `updated:`, `circle:` and `id:` cannot, because
        the only value available would be an invented one (invariant 27).
      - `db::suggest`'s five tests run against the same `query_fixture()` as stage S3,
        so the candidate counts and the page counts come from one vault and can be
        compared: `a_half_typed_word_offers_the_grammar_first_and_the_vault_second`
        (`stor` → `stored:` with `count = None`, since grammar is not a fact about this
        vault; `big` → **one** row `big_breasts (2)`, because the cloud is grouped by
        the folded name exactly like a bare tag term is matched — e-hentai's
        `female:big_breasts` and a `big_breasts` are one family, which is what
        `tag:"…"` exists to override);
        `the_suggestion_for_a_closed_keyword_is_grammar_and_never_a_made_up_number`
        (`type:` offers exactly video/image/gif in the grammar's order; `size` offers
        the keyword, `size>10` offers nothing);
        `a_site_completion_counts_through_the_same_sql_the_query_would_run`
        (`source:e` → `source:ehentai (2)`, and after `stored:local-only` the candidate
        disappears — the dead-end chip the old rails were known for);
        `the_minus_being_typed_survives_into_the_completion` (`-has:t` →
        `-has:thumb`, `-has:tags`: the whole token, minus included, so clicking a row
        replaces the term instead of quietly dropping the negation); and
        `an_extension_completion_reads_the_tag_the_grammar_reads` — after
        `set_item_extension_tag` writes the type-4 row, `ext:g` offers `ext:gif (1)`
        read from the **same tag table** the `ext:` predicate reads, while `ext:big`
        offers nothing, because `ext:female:big_breasts` is a predicate that can never
        be true.
      - `the_query_wire_refuses_a_wrong_view_before_it_reads_the_vault` pins
        `planned_query`: `games` + `status:wishlist` plans against `items.status`, an
        empty box plans **no** predicate, and both refusals (`gallery` as a view word,
        `status:` in the media box) come back as the string stage S5 renders under the
        box as form state, not as a toast (invariant 24).
      - `a_tag_can_record_the_site_that_spells_its_name` is the provenance pin, in both
        directions: `tag_site_slug` normalises `  Ehentai ` to the invariant-10 slug and
        refuses `e-hentai` (a slug `source:` could never match), the two arms write
        `tags.site = 'ehentai'` and `tags.site = ''` respectively, and then the half
        that matters: **tag provenance is not item provenance**. With no `sources` row,
        `source:ehentai tag:"female:big_breasts"` matches nothing even though the tag's
        site is recorded (invariant 21); insert the ledger row the clip actually wrote
        and the same query finds the item.

    45. **Paging a result that changes under the grid: cursor, not row count** (#76
       plan open decision 10, now closed). The grid used to be able to ask for "page 5"
       by counting rows; it can now ask only for "the next 300 rows after this one",
       where *this one* is the sort key of the last row on screen. Two things had to be
       measured before that was a decision rather than a taste: what an offset costs at
       depth, and whether it is even correct while a bulk action is shortening the
       result. Measured 2026-11-26 with `cargo test --workspace` = **231 passed,
       0 failed, 8 ignored** (goon-core **121** (was 120), desktop **104** + 8 ignored
       (was 103), vault 4, locator 2) in `tools/cargo-test-s5-paging.log`, and at 100k
       items in `tools/filter-scale-20261126d.log` (plaintext SQLite, so a floor, not
       the number a locked vault shows — the same caveat item 42 carries).
       - `a_bulk_delete_cannot_make_a_paged_grid_skip_rows` is the correctness pin, on
         the five-row `query_fixture()`: read a page of two (`q_big`, `q_small`), delete
         exactly those two the way *Delete selected* does, and the cursor read returns
         `q_unprobed`, `q_video` — the next two survivors, nothing passed over, `total`
         still 3. The same test then runs the offset shape as its own counter-example,
         because a hazard that is only described stays unfixed: `LIMIT 2 OFFSET 2` after
         the delete returns `q_disk` alone, so `q_unprobed` and `q_video` are **never
         shown**. `filter_scale_probe` prints the same event at scale —
         `delete shift "big_breasts": 64092 matches, 20000 deleted in grid order (1200
         of the 1200 rows on screen were among them)`, offset continuation at
         **survivor #1200**, cursor continuation at **survivor #0**.
       - The cost half, `paging` in the probe, 21 reps, p50/p95, both shapes returning
         the same seven columns and the same page (the probe asserts the page sizes
         agree, or the timings would be comparing different work):

         | query | matches | page 1 | page 4 | last page |
         | --- | --- | --- | --- | --- |
         | `big_breasts` | 64 092 / 214 pages | 198/198 → 198/201 | 202/203 → 198/200 | 200/201 → **91/91** (page 214) |
         | `big_breasts -anal` | 29 654 / 99 pages | 189/190 → 188/190 | 191/192 → 188/189 | 188/190 → **136/137** (page 99) |
         | `-size>1gb type:gif` | 5 000 / 17 pages | 11/11 → 11/11 | 45/45 → 18/19 | 187/193 → **7/7** (page 17) |

         (offset → cursor, ms). The plans printed above each table say why: the tag
         queries end in `USE TEMP B-TREE FOR ORDER BY`, so they pay for sorting the
         whole match set whoever pages them, and the cursor only saves the walk; the
         fact query walks `items_updated_idx` and says `USE TEMP B-TREE FOR LAST TERM OF
         ORDER BY`, so an offset is pure throwaway work — 180 ms of it to reach page 17.
       - `select_all_ids_are_the_whole_result_in_grid_order` now walks the fixture five
         times by cursor instead of five times by offset, and adds the end of the walk:
         the page after the last row is empty **while `total` still says 5**, which is
         the pair the header renders ("5 matches · 5 total", nothing left to load).
       - `the_page_cursor_travels_the_wire_on_the_sort_keys` (desktop; #90 renamed it)
         pins the serde spelling:
         `{"sort":"updated:desc","keys":["1760000000"],"id":"w1"}` is protocol, and a cursor
         whose field name drifted would deserialize as "no cursor", i.e. page one forever,
         which reads like a 300-item library rather than like a bug. Its five rows all share
         one `updated_at — an importer's batch — so only the id arm of the
         cursor can make progress, and pages of two visit every row exactly once.
       - `db::GRID_ORDER` is why these can stay true: the page, `search_item_ids` and
         the probe's counter-example all sort by that one string, and `db::AFTER_CURSOR`
         is its cursor form (`<` on the stamp, `>` on the id inside the tie). #90 made both the
         **default** of a generated pair, pinned to the generator, so a typed `sort:` cannot
         leave one of the three readers behind (DEVELOPMENT invariant 46, item 61). Grep for
         `OFFSET` in `crates/goon-core/src/db.rs`: the only hits are `list_items`, which
         stage S5 deletes, and this counter-example.

    46. **What a filtered page costs, and what a keystroke may pay** (#76 plan open
       decision 9, measured 2026-11-26; DEVELOPMENT invariants 31 and 32). The budget in
       plan §6 was written before anything was measured, so this item is where the
       real numbers live: 100k items, 21 reps, p50/p95, plaintext SQLite (a floor, same
       caveat item 42 carries), logged in `tools/filter-scale-20261126h.log`. Four probe
       sections, each printing `EXPLAIN QUERY PLAN` and the row count beside every
       timing, because a fast empty page is not a measurement:
       - **An index on the grid’s own pair is not the fix.** `CREATE INDEX
         items_updated_id_idx ON items (updated_at DESC, id)` does what the review
         predicted for the plans that can use it (`size>100mb type:image` page 1 goes to
         `SCAN items USING INDEX items_updated_id_idx` with no temp B-tree, 3 ms → 2 ms;
         the `OR` cursor becomes two seeks, `(updated_at<?)` and
         `(updated_at=? AND id>?)`) and does nothing at all to the slow query:
         `big_breasts` (64 092 matches) is 196 ms page 1 with the index and 196 ms
         without it. Not added.
       - **A row-value cursor really can seek, and really is the wrong comparison here.**
         With `(updated_at DESC, id DESC)` and an index on that pair, the plan says
         `SEARCH items USING INDEX items_updated_id_desc_idx ((updated_at,id)<(?,?))` —
         a range seek, exactly the thing the `OR` form cannot do. But for the shipping
         order (`updated_at DESC, items.id`) a row value compares the id in the wrong
         direction: `a_row_value_cursor_is_the_wrong_comparison_for_a_mixed_direction_order`
         runs both forms over a batch stamped in one second and shows the row-value read
         dropping `q_small` — and the probe cannot show that on its own, because its 100k
         fixture stamps every row with a different second, so all three page reads agree
         there and the tie only exists in a fixture built like this test. Made correct by
         ordering both halves `DESC`, it wins nothing measurable (page 214 of
         `big_breasts`: 89/94 ms by row-value, 90/91 ms by the shipping cursor).
         `db::AFTER_CURSOR` stays.
         stays.
       - **The count is the part a keystroke must not pay, and now it can be skipped.**
         `db::page_items` is the page without the paired total, and `search_items` takes
         `with_count`. Measured cost of the split at 100k items:

         | query | page alone | count alone | page + total |
         | --- | --- | --- | --- |
         | `size>100mb type:image` (17 018 matches) | 3/3 ms | 151/152 ms | 155/155 ms |
         | `width<400 type:image -has:thumb` (646) | 80/80 ms | 149/150 ms | 227/229 ms |
         | `big_breasts` (64 092) | 196/197 ms | 86/86 ms | 282/283 ms |
         `a_page_without_the_count_says_it_has_no_number` pins that the page is identical
         either way and that an uncounted page carries no number, and
         `a_page_without_a_count_crosses_as_null_and_never_as_zero` (desktop) pins the
         wire spelling: `"total":null`, never `"total":0`.
       - **The 196 ms is the predicate’s shape, not the index and not the paging.**
         Tag-first (`items.id IN (SELECT …)`, plan §6) against row-first (`EXISTS (…
         WHERE it.item_id = items.id …)`), page 1 p50, at six cardinalities built by
         synthetic alias tags (created and dropped inside the section, so the rest of the
         log still describes the schema the app creates):

         | items matched | tag-first | row-first |
         | --- | --- | --- |
         | 1 | 0 ms | 97 ms |
         | 157 | 0 ms | 101 ms |
         | 1 588 | 3 ms | 100 ms |
         | 7 995 | 19 ms | 86 ms |
         | 32 002 | 85 ms | 38 ms |
         | 64 092 | **196 ms** | **1 ms** |

         The curves cross at about a fifth of the library; the decision query that would
         pick between them costs 0-1 ms. Recorded as plan open decision 13, and the
         reason §6’s ~50 ms is still reachable without FTS5.
       - `the_stamp_is_one_width_so_the_text_order_and_the_numeric_order_agree` is the
         check for invariant 32: it pins the width of what `now_epoch_text()` writes *and*
         demonstrates the disagreement on a mixed-width fixture (TEXT ranks
         `'999999999'` above `'1000000000'`, a number ranks it below), so the test can
         actually fail rather than restate a comment.

    47. **A fake fixture identifier has to stay the shape it stands in for** (#76
    review, 2026-11-27). The principle — no committed url may name a real item, and
    the audit that enforces it on every `cargo test` — is DEVELOPMENT §4 item 30, so
    this item is only the half of it that shows up on a diff and does not restate the
    rule.
    - The cheap way to obey item 30 badly is to swap a fixture for a string that no
      longer parses: it then looks clean and tests nothing. That is pinned against the
      app's own classifier,
      `the_placeholder_fixture_urls_are_still_the_shapes_they_stand_in_for`
      (`apps/desktop/src-tauri/src/lib.rs`): `ingest::classify` still reads the gallery
      fixture as an e-hentai **gallery** carrying gid `9999999`, and the image fixture
      as **DirectMedia** on the booru CDN with post id `9999999`. The same care covers
      ids, file names and hashes.
    - What this replaces: `tools/fixture-url-audit.js`, deleted 2026-11-27, a second
      implementation of the same rule. It disagreed with the shipping guard on the
      branch's own diff: six findings, every one a placeholder, plus a hit on the word
      *cookie*, while `fixture_urls_in_the_repo_are_never_real` reads the same strings
      and reports 0 (the reviewer's run over the same tip: **115 tracked text files,
      73 content-shaped urls, 0 not obviously fake**). A branch's added lines end up in
      the tree that test already reads, so one check loses nothing. The fixture
      rewrite itself, the ownership ruling and the disclosure finding stay on the
      record in `docs/plan/76-progress.md` ("Branch rewrite").

    48. **A tag term’s predicate shape is chosen from the vault’s counts, and the
       choice is printed** (#76 plan §9 decision 13, closed 2026-11-27; DEVELOPMENT
       invariant 34). `filter_scale_probe`’s `decision 13` section answers the four
       conditions the review set: 100 000 items, 80 000 library rows, a 300-row page,
       21 reps, p50/p95, plaintext SQLite, logged in `tools/filter-scale-20261127k.log`.

       - *Statistics.* One ladder tag at eight cardinalities, each rung measured with
         statistics absent, stale (taken **before** the postings existed, which is what
         a vault is right after an import) and fresh. The planner chose the **same** plan
         at the same speed in all three states at every rung — 1 posting: 0 ms as a
         semi-join against 100-102 ms as a probe; 20 000 postings: 44-46 against 76-78;
         40 000: 90 against 41-42 — while `ANALYZE` itself cost 366-405 ms per run and
         left `sqlite_stat1` at the same 15 rows. The `PRAGMA analyze` variant is rejected,
         and those numbers are a floor rather than an estimate for the encrypted vault:
         the probe reads plaintext SQLite, so a real vault pays the codec on every page
         `ANALYZE` walks, for a plan the planner did not change even once.
       - *The AND.* A hand-built ladder takes one set of tokens through every shape pair
         (`semi+semi`, `semi+probe`, `probe+semi`, `probe+probe`, and for a negated term
         `anti-semi` against `anti-probe`), in both typing orders, and every row of a
         group has to return the same ids in the same order or the log prints
         `!! DISAGREEMENT` instead of a timing.
       - *The rule, through the shipping code.* `query::parse` → `Query::plan_with` →
         `db::page_items`, printing the plan’s own note
         (`big_breasts: 60164 of 80000 items -> row probe`), the whole
         `EXPLAIN QUERY PLAN`, and the same page timed as the semi-join: dense tag 15 ms
         against 148, dense AND dense 17 against 149, dense AND `-dense` 17 against 164,
         `-dense` alone 1 ms either way, rare AND dense 0 against 30 with the dense term
         typed first and 0 against 62 with it typed second. Every row prints `same rows
         as the semi-join page: yes`, which is the claim the rule rests on.
       - *What the estimate costs.* The library’s row count 2 ms; a 6-posting token 0 ms;
         a token 42-60 k items carry 9-30 ms. The count is `COUNT(DISTINCT it.item_id)`,
         because raw postings report 79 407 where 60 164 items actually carry the token —
         a 32 % over-count fed straight into the threshold. The exactly-right question
         (count inside the view the query runs on) costs 80-93 ms, which is the price of
         the page the estimate exists to make cheap, so it does not run.
       - Pinned by `query::tests::the_shape_rule_is_the_measured_crossover_and_negation_
         overrides_it` (the arithmetic, including unknown statistics and an empty
         library) and by `db::tests::both_tag_shapes_answer_the_same_rows` plus
         `db::tests::the_shape_rule_reads_the_counts_and_negation_overrides_them` (same
         ids, same paired total, the dense token probed, the rare one still a semi-join,
         and a negated token never an anti-join whatever its count says).

    49. **The query box, typed into for real: `tools\filter-ui-probe.js`** (#76 stage
       S5, DESIGN D26). Everything S5 promises about the media view is a *rendering*
       claim, and the Rust suites prove only what a query means and what it returns.
       So the box is driven in a live session: a copy of the tree's own **debug** exe
       with a DevTools port, `window.__TAURI_INTERNALS__.invoke` plus
       `Runtime.evaluate` as `viewer-layout-probe.js` does, into a throwaway vault at
       `%TEMP%\goon-filter-probe` that the probe builds itself (three solid-colour PNGs
       in three folders, because `import_image_files` makes **one item per call**, plus
       900 stub video paths). The bulk is not there to be impressive: the paging case
       needs a result spanning **four** pages (300 + 300 + 300 + 3, so the short last page
       is visible), and since stage S7 it is also what makes the facts job *observable* —
       the activity strip is polled, and a sweep over a few hundred rows finished inside one
       poll interval, so the states S7 promises (the strip row, its Stop control, the
       card's "Measuring now.") existed only between two polls. Fixtures are seeded only
       through real
       commands - `create_vault`, `import_image_files`, `import_video_files`,
       `add_item_tag` - so nothing writes the vault behind the app's back. Measured
       2026-11-27: **13 cases / 16 recorded states, `VERDICT: all cases OK`**, exit 0.
       Stage S6 added the games grid to the same run (item 50); stage S7 added the paging
       pages, the facts card and the sampled *Measure my files* run. The current measurement
       is **41 recorded states, `VERDICT: all cases OK`**, exit 0 (#85 #86 #88 added the
       toast cases, and the case that a run a view answers itself is answered once, in the
       stack; the transient toast and strip fields print only in the cases that
       drive them, because whether a nine-second message is still up at the next sample
       is a timing question and a tracked report cannot be one).
       The states it recorded are **tracked** as `docs/probes/filter-ui-probe.md`
       (the box text, the count line, the chips, autocomplete rows, the paging controls
       and hint, the inline error and conflict sentences, the shape note, the facts card
       with its control, the tile count, the toast stack and its modal in the cases that
       drive them, the sidebar ownership booleans and the sidebar section list, per case). Paths, ports, pids and pixel
       positions are left out of it on purpose: a file that cannot be reproduced on another
       machine cannot be reviewed on another machine. So are the facts job's **digits** — its
       counts and seconds are printed to the console and asserted by the run case's
       booleans (a `measuring` strip row with a Stop control appeared while it ran, the
       card said "Measuring now." and stopped offering a second sweep, and the finished
       run answered as one toast line whose click held the sentence), because a wall
       clock cannot be diffed across machines. A plain run of the probe **compares**
       itself against that file and exits 2 with a printed diff if the app renders anything
       else; rewriting it takes `--write-report`, so evidence cannot drift by silence.
       Measured both ways on 2026-12-20, after the #85 #86 #88 UI round went in: the write
       run exits 0, and the run after it prints
       "report reproduces docs/probes/filter-ui-probe.md byte for byte (749 lines,
       24 443 chars)" and exits 0. `tools\filter-ui-probe.log` still keeps the raw snapshots.
      - *the number on the grid belongs to the query on screen.* Typing `big_breasts`
        without pressing Enter renders `… matches · 3 in the library` over a grid of 2,
        with `showing 2 (press Enter for the total)`; Enter renders
        `2 matches · 3 in the library`. Across a real page boundary (903 items): page 1 is
        `showing 300 of 903` with *Load more* enabled, page 2 is `showing 600 of 903`, page
        3 is `showing 900 of 903` and still offers more, and the short last page is
        `showing 903 of 903` with "That is all of it" — while the count line reads
        `903 matches` the whole way. That last
        claim **failed on the probe's first run**: `runQuery` copied `page.total` over
        the total, and an uncounted append answers `null`, so the hint went back to
        "(press Enter for the total)" for a number already paid for. Fixed (a page may
        not overwrite a known total; only a query change clears it) and pinned by the
        case. The same fix made *Load more* honest the other way: over a result the count
        says is finished — `-source:local` answers 3 of 3, and the walk above ends at 903
        of 903 — the control reads "That is all of it" (disabled) instead of offering a
        page that can only come back empty.
      - *a parse error is form state.* `type:banana` prints the parser's own sentence
        inline ("…is not a type - it is what GoonFlow read from the bytes…"), it is
        still there 1.5 s later, it is not a toast, and the grid goes empty rather than
        leave rows under a sentence that says the query is broken (invariant 24).
      - *an unsatisfiable conjunction is named, not rendered as an empty grid.*
        `status:played status:wishlist` says "cannot both be true — one status value per
        item" and the empty state repeats it. **This
        case used to be about `ext:gif ext:mp4` on the media grid, and stage S7 deleted
        that hint** rather than keeping it: its premise ("an item has exactly one `ext:`
        value") stopped being true the moment the writers tagged every file an import
        stores, and a warning that contradicts the vault's own data is worse than no
        warning. Two `ext:` terms are now a plain honest zero there (item 52).
      - *autocomplete and chips both write text into the box.* `has:` offers
        `has:thumb` / `has:tags`, and each row says what it answers on top of what is
        already typed (#89); typing `-has:tags` answers `1 match` for the one untagged
        import; clicking the
        `big_breasts` chip out of `big_breasts -anal` leaves `-anal` in the box, which
        answers `2 matches`. A candidate count is labelled for what it measures: a
        negated row reads "300 items carry this, and those are the rows that leave the
        grid", because the grid under `-source:local` holds 3 (invariant 35).
      - *an unmeasured fact still says so.* `length>30s` renders the "Not measured yet"
        row, and the count line reads `not measured yet · 3 in the library` instead of a
        number (invariant 27). A term that parses but matches nothing (`source:ehentai`)
        gets the plain "Nothing matches" state, so the two empties stay
        distinguishable. **Stage S7 changed both halves of this case.** The button is no
        longer disabled (it starts the job, and its title says what it reads), and that
        particular vault of three just-imported pictures is no longer un-measured — the
        writers stamp `probed_at` on bytes they store — so the case now asserts the
        opposite: **no** facts card, and the honest `0 matches`. The un-measured assertion
        moved to the 300 video paths the importers leave un-read (item 52).
      - *the chosen shape is printed.* `how this query ran (1 tag term)` expands to
        `big_breasts: 2 of 3 items -> row probe` and `-anal: 1 of 3 items -> row
        probe`: decision 13's fourth condition, carried on `SearchPage.shapes` and
        pinned at the wire by `the_page_carries_each_tag_terms_chosen_shape_printed`.
      - *invariant 24 measured rather than assumed.* In every grid state the probe
        samples - the media cases and the games cases of item 50 - the query box, its
        suggestion list, its chips and its count line sit inside the sidebar, the sidebar
        is left of the grid, and no control is labelled like a page number: a keyset-paged
        grid has *Load more* and *Back to start* (invariant 31). Booleans are what the
        report prints; pixel positions move with window size and DPI, so they stay in the
        console and the raw log.
      - *what the rail deletion promised to keep.* The media sidebar is exactly *Query*,
        *Queues*, *Vault* (#85), so a facet rail that came back would be caught;
        *Possible dupes* still opens ("No duplicates found." on the throwaway vault) and
        the Vault section names the throwaway path.
      - *honest limits, stated by the probe itself.* As written for S5/S6, *Measure my
        files* was inert until S7, so the `needs_facts` row was pinned only here, and
        `ext:` could not be exercised as a **filter** because `db::set_item_extension_tag`
        had no production caller. **Both limits are closed by S7** (item 52): the button
        starts the job, the writers call the extension-tag writer themselves, and `ext:` is
        now filtered in both polarities. What remains true from this paragraph is the
        discovery it records: there is no `add_source` command, so provenance is exercised
        through the two importers that do write `sources` rows - which differ: the video
        importer records a `local` source, the image importer stores bytes and records **no**
        source at all. That is why `source:local` answers 300 while `-source:local` answers
        3, and it is a fact about the importers that no rail ever showed.

    50. **The games grid, typed into for real** (#76 stage S6, invariant 37). The unit
       pins that the games grammar answers what the deleted rails answered compare
       against a *frozen copy* of that SQL - `db::legacy_grid_rows` and `db::legacy_ids`,
       both `#[cfg(test)]` - which can say what a predicate selects but not what a view
       renders. So the same probe drives the Games tab too, in the same session and
       the same throwaway vault: three folders written into `%TEMP%\goon-filter-probe\games`
       in the RenPy shape the round-trip test uses (a `game/` with a script, a `renpy/`
       beside it), put through the app's own `import_game_folder`, then moved by
       `update_item` onto three different pipeline stages - Alpha `wishlist`, Beta
       `played`, Gamma left where the importer files games, `downloaded` - with a tag the
       probe adds on two of them and the third stripped to no tags at all. Measured
       2026-11-27: **10 more recorded states, `VERDICT: all cases OK`**, exit 0.
      - *the empty box is the whole view*: 3 tiles, `3 matches · 3 in the library`,
        `showing 3 of 3`, one exhausted-result control ("That is all of it", disabled) and
        nothing labelled like a page number; the games sidebar is exactly *Query*,
        *Queues*, *Match*, *Vault* (#85), so the deleted rails are absent rather than
        merely unused, and *Possible dupes* still opens with the Vault section naming the
        throwaway path.
      - *`status:` is a term like any other*: `status:wishlist` selects the one game on
        that stage, the count line reads `1 match · 3 in the library`, and the term shows
        as a chip with the rest. `status:tracking`, a stage nothing is on, reads
        `0 matches` with the plain "Nothing matches" state and **no** *not measured yet*
        row: a stage is a column, not an unprobed fact.
      - *the pipeline is candidate rows, wearing their own counts*: typing `status:`
        offers `status:seen 0`, `status:tracking 0`, `status:wishlist 1`,
        `status:downloaded 1`, `status:played 1` - the five stages, the empty ones still
        offered as 0, each counted over the query already typed. The box holding the bare
        keyword is simultaneously a parse error (the parser names the five) and a request
        for those rows, which is what invariant 37 means in practice: there is no stage
        badge on the grid to be right or wrong.
      - *the queue that used to be a preset is typed grammar*: `-has:tags` in the box
        answers the one game with no tags, and it arrives as a chip like any other term.
      - *composition and chip removal both go through the text*: `status:played probe-tag`
        answers `1 match` over one tile; clicking the `status:played` chip off leaves
        `probe-tag` in the box, the uncommitted query renders `… matches` with
        "showing 2 (press Enter for the total)" - a query change drops the total, it is no
        longer this query's to keep (invariant 36) - and Enter gives
        `2 matches · 3 in the library` over 2 tiles.
      - *the fixtures were corrected by the measurement, not the app*: the game importer
        writes the engine as a tag of its own, so every imported game already carries
        `renpy`. The first version of these cases assumed an untagged import and failed on
        exactly that - `-has:tags` answered 0 and the tag term answered 3, not 2 - which is
        the kind of thing only a live run says.
      - *the two viewer probes could no longer run, and were aimed at another tree*: both
        enumerated their fixtures through `list_items`, which this stage deletes (the layout probe
        printed `Command list_items not found`), and both named `C:/Source/TheGoonFlow` and its
        **release** exe, so what they measured had no particular relation to the tree under
        review. They now resolve the checkout that owns the script and run that tree's **debug**
        exe, with `GOON_PROBE_EXE` / `GOON_PROBE_CASES` as overrides, and
        `tools\webview-layout-test.ps1` runs the probe sitting beside it. Measured on this tree:
        layout probe 3 cases, `VERDICT: all cases OK`, exit 0; real-material probe
        **0 of 20 cases broken**, exit 0, with its two login-wall cases skipped because the cookie
        env vars are unset here. Those links live in the gitignored
        `tools\viewer-real-media-cases.json`, which is not in this repository and never should be.

    51. **The facts job, and what a file will actually say about itself** (#76 stage S7,
       DEVELOPMENT invariants 38 and 39). Three layers, because the job has three shapes of
       answer and each one fails differently:

      - *the readers* (`crates/goon-core/src/facts.rs`, 13 pins): an mp4's length comes from
        `mvhd` (`timescale` and `duration` are u32 — a u64 read is a wrong number, not a
        bigger one), a WebM's from the EBML `Duration` float (and **an element whose value
        bits are all set has an unknown size**: an earlier version of the reader tested the
        wrong bit pattern and read 1 000 ms where the file said 980), an AVI's from its
        `avih` list. `plan_second` decides whether a second read is owed at all: `moov` in
        the head → `Second::At{offset,len}`, `mdat` first → `Second::Tail{len}`, EBML/AVI →
        nothing. A container cut before its answer returns `None` — the pin
        `a_webm_cut_before_the_answer_says_nothing` is the one that stops a truncated file
        becoming a zero. The fixture bytes are a **public non-test** `facts::fixtures`
        module, so the core db tests, the desktop job tests and the loopback probe test are
        all arguing about the same bytes.
      - *the stored pass* (`db::refine_stored_facts`, four pins): a stored video is measured
        from `substr` slices inside SQLCipher — `a_video_indexed_at_the_end_is_measured_from_the_end`
        is the tail slice, `a_truncated_container_answers_nothing_and_is_never_asked_again`
        pins that a row which refused is still stamped `probed_at`, and
        `a_stored_gif_is_read_whole_because_motion_lives_past_the_header` exists because the
        first version of this pass head-capped images and would have reported a 400 KB
        two-frame gif as *still* — inventing a fact. `the_stored_pass_measures_each_row_once_across_a_bounded_run`
        is the resume pin at pass level.
      - *the job* (`apps/desktop/src-tauri/src/facts.rs`, 11 pins): the ranged path is tested
        against a **real `TcpListener` server** in the test, in three behaviours
        (`HonoursRange` / `IgnoresRange` / 404), because a mock that agrees in advance never
        notices a broken `Range:` header. `a_host_that_slices_itself_is_asked_twice_and_answers`
        asserts the second ask is a **suffix or offset range and that exactly two requests
        were made**; `a_host_that_ignores_range_is_refused_before_its_body_is_read` asserts
        size came from `Content-Length`, duration stayed NULL, one request was made, and the
        note names the refusal; `a_slice_that_arrives_as_a_whole_file_is_taken_only_inside_the_cap`
        is the "an answer is allowed, a download is not" case. On the disk side,
        `a_file_on_disk_answers_and_a_changed_file_updates_the_fact` (the re-stat overwrites
        a size because the file did) and `a_local_source_pointing_at_nothing_says_the_file_is_gone`.
        `one_run_measures_each_shape_and_reports_what_it_could_not` then
        `a_second_run_measures_nothing_twice_and_skips_nothing` are the pair that pins
        resumability: the second run reads no stored row, asks no host, re-stats every local
        row, leaves the same 350 ignorant items, and adds no extension tag.
        `one_facts_job_at_a_time_is_an_answer_not_a_hang` is why the command can answer
        "a measurement is already running" instead of queueing a second sweep, and
        `a_file_import_tags_what_the_file_calls_itself` drives the real
        `import_image_files` / `import_video_files` commands so the `extension` tags are
        shown to come from the **writers**, not from the backfill.

        Run: `cmd /c "cargo test --workspace"` — measured 2026-11-28 as **276 passed /
        0 failed / 9 ignored** (goon-core 152, desktop 118 + 9 ignored, vault 4,
        locator 2).

      - *the extension evidence, both directions*: `an_extension_tag_comes_from_the_name_then_the_mime_and_never_a_guess`
        pins the order and pins that a `local` url is skipped (a folder named
        `Games\Doctor.Who` must not become `ext:who`);
        `an_unmeasured_vault_answers_no_extension_query_in_either_direction` pins that
        `ext:gif` **and** `-ext:gif` answer nothing in a vault with no extension tags, which
        is invariant 39's self-negation rule; and
        `a_measured_vault_answers_the_facts_queries_and_stops_apologising` drives the whole
        fixture through `refine_stored_facts` and then asks `ext:gif`, `type:video`,
        `size>100mb` and `length>30s` the way the grid does, with
        `db::facts_missing(conn, plan.unmeasured)` returning false afterwards — the vault-aware
        half of `SearchPage::needs_facts`, which is what lets the UI print a real zero.

    52. **What the facts job costs, measured at 10 000 rows** (#76 stage S7). The pin is
       `facts::tests::scale_ten_thousand_rows_three_shapes_and_refusing_hosts`, marked
       `#[ignore]` — the **9th** ignored test in this workspace and the only one this stage
       added. It is ignored because it is a *measurement*, not a gate: it builds 10 000 rows,
       6.6 MB of stored originals, 1 520 real files on disk and four HTTP servers, and holds
       the vault lock for that long. What "too slow for the gate" means here is measured, not
       assumed: the nine test binaries of `cargo test --workspace` report **29.4 s** of test
       time between them (goon-core 152 tests in 1.12 s, goonflow-desktop 118 in 10.69 s,
       goon-vault 4 in 17.58 s, goon-locator 2 in 0.0 s), and this one test would add
       **77.4 s** or **87.8 s** to that — two to three times the rest of the gate together, for
       figures that go stale the moment anyone edits the fixture. Nothing else in the tree
       measures this, so ignoring it is not skipping the claim — it is moving it to a run you
       choose.
       For it to run: the **release** profile (the debug profile measured 214.9 s against
       release's 77.4 s and 87.8 s for the same fixture, so debug answers the same question
       2.4–2.8× slower), `--ignored` explicitly, `--nocapture` to see the numbers it exists to
       print, disk under `%TEMP%` for a throwaway vault and its stub files — **measured:
       25.4 MB for the vault, 18.2 MB for the 1 520-file stub folder** — and permission to bind
       **127.0.0.1 on an ephemeral port**: four listeners, one per host behaviour, no outbound
       network, no cookie, no real host anywhere in it. One piece of tidiness it did not have when this item was written, and has now:
       It removed the stub folder and **failed** to remove the vault folder, because the
       SQLCipher connection was still open when it tried; on Windows the delete of a
       directory holding an open file fails, and the test threw that error away with
       `let _ =`. Measured before the fix: **8 `goonflow-facts-scale-*` folders,
       204 342 880 bytes**, 19.1–26.6 MB each, dated 2026-11-28 and 2026-12-03 — runs from
       two machines, which is why this sentence used to say six: six was this machine's
       share, and the review counted the eight that were actually on disk. It now closes the
       vault before deleting anything, sweeps stale `goonflow-facts-scale-*` folders at the
       start and prints what it reclaimed, then deletes both of its own folders and
       **asserts** that none are left, so a regression fails the run that causes it instead
       of filling a disk three weeks later. The measured fixed run (debug profile, this tree,
       2026-12-13, exit **0**, `1 passed`, `finished in 524.28 s`) prints
       `temp cleanup: 0 stale goonflow-facts-scale folder(s), 0 bytes` at the start — the eight
       had been deleted by hand first — and
       `temp cleanup: 0 goonflow-facts-scale folder(s) left in %TEMP%` at the end. Nor was
       the leak this test's alone: `opened_core`, the harness every other facts test uses,
       never removed its vault folder at all — **49** further `goonflow-facts-*` folders were in
       `%TEMP%` (`job` 14, `one-kind` 11, `resume` 11, `seed` 7, `import*` 6). Their cost is
       directories, not disk: all 49 measured **0 bytes**, each one an empty `vault`
       subdirectory — the database file itself was gone in every one of them, so what
       leaked there was the directory, not the vault. The scale
       folders are the ones that held real bytes (19.1–26.6 MB each), which is why that leak was
       the one worth fixing first. `opened_core` now hands every test a guard that closes the
       vault and deletes the folder when the test ends, printing the error rather than swallowing
       it; the 49 directories predating the fix were left in place rather than mass-deleted, and
       a lib-suite run after the fix added none. None of this moved a count: the fixture's
       asserted numbers below are unchanged.
       What the eight *other* ignores do when you run them, measured the same day with
       `cargo test -p goonflow-desktop --lib -- --ignored --skip scale` (debug profile, exit
       **101**): **four ran and passed** with no credential set
       (`videothumb::tests::first_frame_live_probe`, `ingest::tests::f95_live_art_probe`,
       `ingest::tests::match_live_search_smoke`, `http::live_probe::live_site_answers`), and
       **four panicked by design** —
       `ingest::tests::eh_cookie_verdicts_live`, `ingest::tests::f95_live_clip_rehearsal`,
       `ingest::tests::eh_live_clip_rehearsal` and
       `cookies::tests::live_f95_markers_separate_member_from_guest_under_our_ua` each name the
       variable they need (`GOON_EH_COOKIE`, `GOON_F95_COOKIE`, `GOON_PROBE_EH_GALLERY`) instead
       of skipping quietly, because a rehearsal that skips quietly is how #46 hid for a release.
       So `--ignored` is not a green button and is not meant to be one: on a machine with no
       cookies it fails, and the failure line says which credential is missing. The scale test
       is different in kind from all eight — it wants no credential, no cookie and no real host,
       only the release profile, some disk and a loopback port.
       Its fixture lane pins `site_settings.rate_ms = 0` itself, because what is being timed
       is the job, not the courtesy delay a real site is owed (#15); that delay is real and
       is accounted for in the prose instead. Every **count** quoted below is asserted inside
       it (`assert_eq!` on rows read per pass, durations answered, each refusal in the tally,
       the extension evidence split, and the sum being one answer per item), as is the fact
       that nothing was left unprobed; the **timings** are printed, not asserted, and are
       quoted here as measured:

       ```powershell
       . tools\dev-env.ps1
       cmd /c "cargo test --release -p goonflow-desktop --lib facts::tests::scale -- --ignored --nocapture"
       ```

       The fixture is 7 280 stored originals (3 000 one-frame gifs, 1 000 three-frame gifs,
       1 760 mp4s with the index at the front, 20 with the index at the end, 1 500 that are
       only a `ftyp` box), 1 720 rows that point at files on this machine (1 520 of them
       real, 200 pointing at nothing), and 1 000 links served by the loopback server in four
       behaviours. Measured 2026-11-28 in the **release** profile with
       `site_settings.rate_ms = 0` for the fixture lane, **twice**: once as written, and once
       again after the clippy fixes this stage made to the same module. Every count below was
       identical in both invocations; the seconds were not, and that difference is itself part
       of what this item records:

       | pass | A run 1 | A run 2 (the resume) | B run 1 | B run 2 (the resume) |
       | --- | --- | --- | --- | --- |
       | whole job | **77.4 s** | **16.1 s** | **87.8 s** | **18.1 s** |
       | stored originals | 27.0 s / 7 280 rows | 0.0 s / **0** rows | 28.6 s / 7 280 rows | 0.0 s / **0** rows |
       | files on disk | 12.5 s / 1 720 rows | 16.0 s / 1 720 rows | 13.1 s / 1 720 rows | 18.0 s / 1 720 rows |
       | links | 4.1 s / 850 of 1 000 | 0.0 s / **0** rows | 4.4 s / 850 of 1 000 | 0.0 s / **0** rows |
       | extension sweep | 33.8 s / 9 650 tagged | 0.1 s / **0** new tags | 41.6 s / 9 650 tagged | 0.1 s / **0** new tags |

       A and B are the same fixture and the same counts; the whole job differed by **10.4 s**
       (13 %) and the extension sweep by **7.8 s** (23 %). Nothing about the machine changed
       except the crate's own source lines and what the disk cache held. So the shape of the
       cost is the claim — which pass, how many rows, what refused — and the seconds are a
       range, not a number.

       Refusals run 1: `150 answered 404, 200 gone, 150 ignored Range, 500 no atoms`. Run 2
       reports the two permanent ones again (`200 gone, 500 no atoms`) without re-asking a
       single host. Extension evidence, run 1: `2 306 named by url, 5 824 by mime, 1 520 by
       path, 350 nothing to ask` — one answer per item, 10 000 total — and run 2 adds none,
       with the same 350 items still ignorant. Afterwards `probed_at IS NULL` is zero rows in
       both tables and `db::facts_pending` is false: **nothing was skipped**.

       The `BATCH` question, answered by counting calls instead of guessing: **37 calls of
       200 rows in 74.2 s against 1 uncapped call in 75.3 s** in invocation A, and **78.8 s
       against 78.6 s** in invocation B — the same conclusion twice, the vault-lock hand-off
       costs well under 1 %, so `BATCH` stays at 200 and Stop keeps landing between batches.
       The debug profile took 214.9 s against release's 77.4 s (invocation A) and 87.8 s
       (invocation B) for the same fixture, so the cost is statements and IO, not generated
       code.

       **Invocation C — a third machine, the debug profile, 2026-12-03**, recorded because it
       is an independent reproduction of every count in the tables above and because it is the
       run that says where the unresolved finding below actually lives:

       ```powershell
       . tools\dev-env.ps1
       cmd /c "cargo test -p goonflow-desktop scale -- --ignored --nocapture"
       ```

       Exit **0**, `1 passed`, `finished in 482.61 s`. Run 1 took **225 515 ms** — 7 280
       stored, 1 720 on disk, 850 links measured; refusals `150 answered 404, 200 gone, 150
       ignored Range, 500 no atoms`; extension tags `2 306 named by url, 5 824 by mime, 1 520
       by path, 350 nothing to ask`; per-pass `81.9 stored, 36.5 disk, 12.7 links, 94.4 tags`.
       Run 2 took **18 515 ms** — 0 stored, 1 720 on disk, 0 links. Every one of those counts
       is identical to invocation A's and B's, including the 10 000-row extension split and
       run 2 reporting only the two permanent refusals without re-asking a host, which is why
       "nothing was skipped" is a reproduced claim rather than one the fixture asserts about
       itself. Its split block printed `600 ms` of head-slice reads over `6 662 640 bytes`,
       `76 177 ms` of one-commit-per-row updates and `165 ms` of the same updates in one
       transaction; its `BATCH` comparison printed **37 calls in 76 841 ms** against **1
       uncapped call in 77 329 ms**.

       And C is what narrows the finding below it. In A and B the pass timer sits *below* the
       bare one-update-per-row loop (27.0 s against 74.6 s); in C the pass (**81.9 s**) sits
       *above* the identical loop (**76.2 s**), which is the ordering that must hold, since the
       pass also reads. So the inversion is a property of the **release** build or of the split
       block's placement in it, not of disk caching: debug reproduces the sane ordering,
       release does not. The next measurement is the release build's pass timer, not a fourth
       run of this fixture hoping for steadier seconds.

       **One finding this stage did not resolve, recorded rather than smoothed over.** The
       test also prints a per-row split of the stored pass, and it contradicts the pass's own
       timer: over the same 7 280 rows, the head-slice reads cost **360 ms** (6.66 MB) in A and
       **354 ms** in B, an identical one-update-per-row loop in autocommit costs **74.6 s** in A
       and **75.0 s** in B, and the same updates inside one transaction cost **133 ms** and
       **134 ms** — those six numbers agree to within 2 %. Yet the pass that does both, reading
       and writing the same rows, timed at **27.0 s** in A and **28.6 s** in B, and an earlier
       revision of the same test (before the split block was added) measured it at **76.0 s**
       and the whole job at 214.0 s, a figure no run since has reproduced. Two of those three numbers can be reconciled — per-commit
       cost is real, and one commit per row is ~10 ms of it — but the pass sitting exactly
       between the batched and unbatched loops, and the 3× swing between revisions, cannot.
       The honest summary is: **the stored pass is dominated by per-row statement and commit
       work, not by container parsing**, so the fix is a batch transaction, and nobody should
       quote a single wall-clock figure for this job from these numbers until the variance is
       understood. The split block runs before the timed passes, so its own numbers are a
       warm-cache measurement — which is why they are labelled a diagnostic here and not a
       fourth timing claim. Invocation C above is what bounds the search since this stage:
       the inversion did not appear in its debug run, so the thing to instrument is the
       release build's pass timer, and another run of this fixture hoping for steadier
       seconds answers nothing.

       `filter_scale_probe` was re-run for this stage rather than reused, and the reason is
       that stage S7 changed a predicate's shape: `-ext:gif` went from
       `NOT (tag name = ?)` to the term's own `t.name <> ?`. The query was added to
       `QUERIES` and re-measured at 100 k items: `ext:gif` **40 ms p50 / 40 ms p95**,
       `-ext:gif` **247 ms p50 / 251 ms p95** (55 728 matches) — the negation is a scan over
       items that carry an extension tag, and the 6× gap is the price of the self-negation
       rule in invariant 39. Everything else in that probe's report reproduced at the same
       order of magnitude as the S3/S5 measurements.

       The live half is `tools/filter-ui-probe.js`, which since this stage also clicks the
       *Measure my files* button (its facts cases run in both grids: the card and its
       enabled control in the media grid and again in the games grid, the click in the
       games grid, and both grids read back afterwards): the card appears only over rows
       nobody has read, one click puts a `measuring` row with a Stop control in the activity
       strip, the card changes to "Measuring now." and stops offering a second sweep, the
       count line refuses a number while it runs, and the same query afterwards is an honest
       zero — `size<10` then answers 900 because the disk pass read those sizes, and
       `-ext:gif` answers 903 because every item carries the name its own file has. The
       job's own sentence is printed by the view that started it: **0 stored, 903 on disk,
       0 links measured — refused: 3 folder, 900 no container — extension tags: 0 named by
       url, 0 by mime, 0 by path, 3 nothing to ask**, which is the whole stage in
       one line: the four-byte stubs have a size and no container, the three game folders are
       folders, and the **writers** had already tagged every file, so the sweep had nothing
       left to do. That sentence ends in a wall clock, and the clock is the one part of it
       that does not reproduce: the same 903 rows took **3.7 s**, then **9.9 s** and **9.8 s**
       in the two reproduction runs, then **10.6 s** after a `cargo clean` and a rebuild —
       same counts, same refusals, three times the clock. So the probe **prints** the sentence
       and asserts the states around it, and no seconds figure from the live probe is quoted
       as this job's cost anywhere in these docs. Cost is measured where it can be measured
       twice on purpose: the release-profile fixture in item 52 above.

    53. **Motion has three answers, and the re-derive pass is measured where it costs
        something** (#76 stage S7 review). DEVELOPMENT invariant 40 is the rule; this item is
        the evidence and the cost. Seven new pins, five in the library and two over the job:

        ```text
        media::tests::a_container_that_cannot_animate_says_so
        media::tests::a_stored_jpeg_answers_motion_on_the_row_that_holds_it
        db::tests::stamped_stills_that_never_answered_motion_are_read_once
        db::tests::the_motion_sweep_is_bounded_and_never_runs_its_cursor_ahead_of_its_writes
        db::tests::the_motion_marker_reopens_only_for_a_reader_that_has_learned_a_format
        facts::tests::an_imported_still_answers_motion_without_waiting_for_the_facts_job
        facts::tests::a_measured_row_that_could_not_answer_motion_is_read_once_by_the_job
        ```

        The first is a table over the magic bytes: jpeg, bmp, a one-page TIFF and a one-entry
        icon answer `Some(false)`; unrecognised magic, a truncated walk, a multi-page TIFF, a
        multi-entry icon and every video container answer `None`. It is the pin that makes `0`
        mean *the container was read and it says it does not animate* rather than *nobody
        looked*: the reader this review replaced passed every gif/png/webp case and answered
        `None` for a jpeg, which is exactly the shape that left a library mute. The TIFF and icon
        cases are hand-built bytes (`facts::fixtures::tiff_pages` / `ico_entries`), because
        goon-core's `image` features cover neither format and nothing else in the tree can produce
        them; the jpeg and bmp fixtures come from the real encoder. The truncation half is pinned
        on purpose — a TIFF whose IFD chain leaves the file, or will not terminate inside the
        bound, answers `None`, never "one still page" (invariant 27).

        The vault half runs with `cargo test -p goon-core motion -- --nocapture`: exit **0**,
        **5 passed**, 0 failed, 0 ignored. The sweep's timings are `println!`s inside the pins, so
        `--nocapture` is what makes a printed per-row figure appear; at this fixture's size the
        figure is noise (`motion re-derive over 5 mute stills (631 bytes each): 0 ms`), which is
        why the cost is measured in the scale test instead, below.

        The two job-level pins are what a `db`-layer test cannot see.
        `an_imported_still_answers_motion_without_waiting_for_the_facts_job` asserts the **writer**
        answers motion on the row it creates, so a freshly imported jpeg never needs the sweep and
        never shows *Not measured yet* — under the old reader it did, forever.
        `a_measured_row_that_could_not_answer_motion_is_read_once_by_the_job` hand-inserts the
        shape an older build produced (a stamped, pixel-carrying jpeg whose `animated` is NULL, a
        row no writer in this build can produce any more), runs the job, and asserts the row
        answers `0`; that `probed_at` and the pixels are untouched; that the report counts one row
        read and one answered; that the strip's sentence reads
        `motion re-derived on 1 stamped row: 1 answered, 0 still silent`; and that a **second**
        run reads nothing, because the marker is finished. Without the first pin the fix would be a
        backfill with a permanently wrong front door; without the second, a correct reader and a
        library that never catches up.

        **What the pass costs on a vault of the shape it exists for**, measured inside the scale
        test (debug profile, `cargo test -p goonflow-desktop scale -- --ignored --nocapture`, exit
        **0**, `1 passed`, `finished in 524.28 s`, 2026-12-13). After the ordinary fixture runs,
        the test wipes `animated` on the 4 000 stamped `full` rows and clears the marker — the same
        state a `MOTION_READER_VERSION` bump produces — and re-sweeps at the job's own `BATCH`:

        ```text
        motion re-derive, legacy shape: 4000 stamped mute stills, 4000 rows read in 20 batches
        of 200, 4000 answered, 0 still mute, 41735 ms (10.43 ms per row)
        motion re-derive: run 1 read 0 rows in 19 ms, run 2 read 0 rows, marker Some("done:1")
        ```

        Three things there are asserted rather than printed: every stamped mute still was read
        exactly once and answered, the call count is `div_ceil(rows / BATCH) + 1` (the last call
        finds nothing left and writes the marker), and the marker ends `done:1`. The seconds are
        printed, because they are one machine's debug figure — and they are the honest answer to
        "what does this cost the operator": about **10 ms a row, once**, so a library of a few
        thousand stamped stills pays tens of seconds on a single run and then **19 ms**, one `meta`
        read, on every run after. This fixture's own first run reads **0** rows, because the sweep
        runs **before** the stored pass and not one row was stamped when it ran; the assertion
        itself pins that ordering, and invariant 40 explains why it is the design. A vault whose
        stills were written by a reader that could name their format is the zero-row case forever;
        only learning a format reopens the question, which is what
        `the_motion_marker_reopens_only_for_a_reader_that_has_learned_a_format` pins — including
        that a `done:` written by a **newer** reader stays closed.

    54. **A bulk *Store* is measured as a classification first, a loop second**
        (#73). DEVELOPMENT invariant 41 is the rule; this item is the evidence. The default
        set is 27 cases, `cmd /c "cargo test -p goonflow-desktop --lib bulkstore"`; the two
        expensive ones are `#[ignore]`d and are quoted below **with their profile**, because
        a debug figure beside a release run is a different claim.

        ```text
        bulkstore::tests::classification_partitions_a_mixed_selection_with_named_refusals
        bulkstore::tests::a_thumb_alone_is_not_the_vault
        bulkstore::tests::exhentai_without_a_cookie_is_refused_before_a_doomed_fetch
        bulkstore::tests::a_local_video_file_is_applicable_and_a_missing_one_is_not
        bulkstore::tests::the_whole_match_set_of_250_is_classified_whole_not_paged
        bulkstore::tests::the_chunked_classification_answers_the_same_as_one_hold
        bulkstore::tests::the_refusal_count_never_truncates_only_the_detail_list_does
        bulkstore::tests::the_examination_reaches_the_strip_before_it_has_examined_anything
        bulkstore::tests::a_vault_that_closes_between_holds_reports_the_selection_as_not_examined
        bulkstore::tests::a_stop_during_the_examination_names_the_rows_it_had_examined
        bulkstore::tests::a_lock_served_during_the_examination_stops_the_run_before_any_fetch
        bulkstore::tests::a_press_while_the_vault_is_locked_is_refused_by_name
        bulkstore::tests::zero_applicable_reads_as_nothing_to_store_never_a_success
        bulkstore::tests::a_cancelled_run_names_the_boundary_it_stopped_at
        bulkstore::tests::a_host_error_becomes_a_tallied_category_and_keeps_its_sentence
        bulkstore::tests::a_stored_item_with_no_tile_is_named_in_the_strip_sentence
        bulkstore::tests::loopback_bytes_are_stored_then_a_rerun_skips_them
        bulkstore::tests::a_stored_picture_with_no_tile_says_so_in_the_batch_report
        bulkstore::tests::a_stored_video_with_no_first_frame_says_so_in_the_batch_report
        bulkstore::tests::dead_hosts_are_refused_and_the_batch_keeps_going
        bulkstore::tests::stop_keeps_what_it_stored_and_names_the_boundary
        bulkstore::tests::zero_applicable_fetches_nothing_and_never_reads_as_a_success
        bulkstore::tests::refetch_names_the_file_the_page_refusal_sends_the_user_to
        bulkstore::tests::the_page_refusal_sentence_is_honoured_end_to_end_down_to_stored_bytes
        bulkstore::tests::a_gallery_pages_candidate_stores_because_its_page_names_its_own_art
        bulkstore::tests::a_second_refetch_neither_grows_the_list_nor_unstores_a_stored_candidate
        bulkstore::tests::the_dead_refusal_names_the_door_that_lifts_the_mark_because_refetch_does_not
        ```

        The pure cases decide from rows alone, no network: a 10-id selection partitions
        1 already / 2 applicable / 7 refused and the three buckets must add up to what
        was handed in, every refusal carrying its own code and a non-empty reason, and a
        `thumb` row alone does **not** read as vaulted because the action reads the same
        `('full','video')` predicate as the `stored:vault` badge. Chunking bounds the mutex
        hold and must not change the **answer**: 250 ids is more than two holds, and its
        buckets come back identical to the single-hold pass in content *and* order. The
        250-id case is rulings C in code — `search_item_ids` hands the batch every row its
        predicate matches, no page limit, and all 250 come back classified — and 125
        refusals count 125 while only the detail list caps at 100.

        The loop cases talk only to loopback servers (DEVELOPMENT §4 item 30): the stored
        pass measures 2 fetched / 2 stored (1 video, 1 picture), and re-running the same
        selection fetches **zero** further requests and answers `nothing to store`. A press
        now opens exactly one strip row every time, because the examination itself is the
        job; what is pinned is that a selection already in the vault asks for no bytes, that
        no unfinished row survives the press, and that each row carries its own sentence —
        the finished row keeps the run's summary as its note, the same words the view
        printed. The dead-host case puts a 404 on both sides of the one good item: three
        applicable, one stored, two refused with their real sentences, the batch never
        stalls, and the tally reads `host refused 2`. The Stop case cancels while the second
        video is mid-fetch: the run keeps the one video it already stored, names the
        boundary (`stopped after 1 of 2 to store; 1 not attempted`), the stopped item has no
        half-written row, and the strip row is cancelled *and* finished with that sentence.

        **A stored item with nothing to draw is named in the batch report, in the store path's
        own words** (the review round's first finding: "where does the store path's sentence
        go?"). Three sentences that a *success* can carry were being thrown away by the batch.
        `ingest::fetch_one` writes one when a picture's bytes will not decode into a tile
        (`ingest.rs:1838-1845`), another when the type has no decoder in this build
        (`ingest.rs:1847-1855`), and `video::store_video` writes one when Windows returns no
        first frame (`video.rs:335`); `run_work` matched all three as `Ok(_) => Outcome::Stored`,
        so a run could print `stored 3` while two of those cards were nameless. The dedup
        sentence (`ingest.rs:1862`) survived only as the `already` tally, which is why it was
        never listed. Three cases close it, and the default set is **29 cases, 0 failed, 2
        `#[ignore]`d**, debug profile, 2026-12-14, `cmd /c "cargo test -p goonflow-desktop --lib
        bulkstore"` — **30.36 s** warm (`tools/q4-bulkstore.log`) and **81.73 s** cold, re-measured
        on the merged tree straight after `cargo clean -p goon-core -p goonflow-desktop`
        (`tools/q6-bulkstore.log`); both numbers are the same 29 cases, and the cold one is the one
        to quote beside a clippy run cleaned the same way. The two booru post-page cases further
        down this item are the newest two in it.
        `a_stored_picture_with_no_tile_says_so_in_the_batch_report` seeds three items — a PNG
        that sniffs and will not decode, the same store with a tile already in place, and bytes
        that sniff as HEIF behind a `.png` name (the #46 shape: `storable_picture` sniffs, never
        the suffix, `ingest.rs:1692-1696`) — stores all three, and asserts the report's two note
        rows carry both arms' sentences **verbatim** and in selection order:
        `stored as image/png; the picture would not decode into a tile, so the grid tile stays
        missing` and `stored as image/heif; this build cannot decode image/heif into a tile, so
        the grid tile stays missing`. The middle item is the control: `fetch_one` only writes
        those notes when the item has no tile yet (`ingest.rs:1835`), so a green here is not
        "everything is a note". `a_stored_video_with_no_first_frame_says_so_in_the_batch_report`
        pins the video sentence — `stored, but no first-frame thumbnail — Windows gave no
        frame for this mp4` — against an `ftyp`-only mp4, which is a storable video with no
        frame. The sentence used to read `… Windows has no codec for that format`, a cause
        nothing had measured; #74 took it out (item 56 is what is measured now).
        Both assert `refused == 0` with `reasons` empty, and
        `a_host_error_becomes_a_tallied_category_and_keeps_its_sentence` now asserts the same
        from the other side: a note never enters the refusal tally, because a note is a hole
        inside a success and the bytes **are** in the vault (both cases assert the `full` media
        row exists). `a_stored_item_with_no_tile_is_named_in_the_strip_sentence` pins the
        the summary builder — the exact string `stored 1, skipped 1: 1 already in vault (3 to
        store of 4 selected); 1 is in the vault with no tile (see details)`, the
        `(details capped at 100; the count is the full set)` form past `DETAIL_CAP`
        (`bulkstore.rs:48`), and that a run with **no** notes renders the old sentence byte for
        byte, which is what keeps every older case's wording assertion and the probe's recorded
        strip text true. The plural form comes from a **real** two-note run (the picture case
        above: `; 2 are in the vault with no tile (see details)`); the 150-note cap wording is
        `build_summary`'s arithmetic, and no case here seeded a run with more than `DETAIL_CAP`
        noted items, so **a real run past the note cap is not measured**. What the batch also
        keeps: a note from an item whose bytes were already in the vault rides in the same list
        (`Outcome::Already`, `bulkstore.rs:767-778`) while the item is counted in `already`, so
        the dedup sentence (`ingest.rs:1862`) is no longer only a tally. The over-ceiling
        sentences needed nothing: an over-`MAX_MEDIA_BYTES` picture (`ingest.rs:1698-1704`) and an
        over-`STORE_CAP` video (`video.rs:164-168`) come back as errors, so they were already
        counted refusals with their own sentences.

        **That claim is about the screen, so the probe reads the screen.** `api.ts` carries
        `notes`/`notesTruncated` and both views render a second details block — "N stored items
        with nothing to show in the grid" — whose rows are the store path's sentences.
        `tools/bulk-store-probe.js` does not trust the report field: its new check reads the
        block out of the DOM, asserts its heading, the row's sentence verbatim, and that the
        strip's own line counts it, and `docs/probes/bulk-store-probe.md` prints what the DOM
        said (item titles dropped, since they belong to the machine that ran it). Measured with
        the real exe on a real WebView2 against a throwaway vault and a loopback fixture: every
        check `ok`, and a plain run reproduces the tracked report **byte for byte** — 111 lines,
        9992 bytes — with the stopped run's sentence the only wording that moved
        (`…; 1 is in the vault with no tile (see details)`). `svelte-check` over 139 files: 0
        errors, 0 warnings; `npm run build` green.

        **The two states that chunking created are pinned.** Chunking the classification is
        what makes the pass interruptible, and it also made a Lock or a Nuke able to land
        *between* holds; and it left a window before the first hold in which a press had
        produced nothing on screen at all.
        `the_examination_reaches_the_strip_before_it_has_examined_anything` closes the second
        one: with the vault held by another thread, the run still opens its row and publishes
        `done = 0` with `total` equal to the whole selection, label `N selected`, note
        `examining the selection first`, and the strip's current-item slot deliberately empty
        (a pass that reads rows has no item in hand, and the strip prints label + note +
        current as one line, so repeating the note there reads as stutter). That same row
        finishes with the report as its note.
        `a_vault_that_closes_between_holds_reports_the_selection_as_not_examined` and
        `a_stop_during_the_examination_names_the_rows_it_had_examined` close the first: the
        selection spans twenty holds, the vault is closed (or Stop is pressed) once the pass
        is inside it, and what comes back is `stopped: true` with `stored 0`, `applicable 0`,
        **no** bucket table and no reasons or details, `reached + remaining` equal to the
        selection, and the sentence `stopped while examining the selection (N of M selected
        were examined, and that part is not the selection's answer) — nothing was fetched,
        R not examined` — in the vault case with `the vault closed (locked or nuked)` in
        front of it. It must never read `nothing to store`: that sentence belongs to a pass
        that really did look at every row, which is the other half of the pair, kept by
        `zero_applicable_reads_as_nothing_to_store_never_a_success`.

        **Which test answers "a zero-applicable press still shows a finished row, and fetches
        nothing"** (`zero_applicable_fetches_nothing_and_never_reads_as_a_success`,
        `bulkstore.rs:2795`): the row exists and is `finished && !cancelled` (`:2828`), so no
        Stop button outlives it (`:2814-2820` asserts no unfinished `store` row at all), its note is
        the zero-applicable sentence itself (`:2829`, `row.note == report.summary`), and the
        refused item has no vault row (`:2833-2836`, `!vaulted(conn, "b-page")`). The **no-requests**
        half is measured rather than inferred at the loopback host, by the re-run case above: a
        selection already in the vault asks for zero further bytes and still answers
        `nothing to store`. The one case that opens no row at all is an **empty** selection
        (`:2838-2841`: an error, and no unfinished row — `:2842-2848`). DEVELOPMENT invariant 41 used to
        state this as "zero applicable starts **no job**", written before the examination became
        a job; it now says **no fetch job**, and that test is what the sentence points at.
        `a_lock_served_during_the_examination_stops_the_run_before_any_fetch` drives the same
        thing through `store_selected` itself, with a second task closing the vault and
        waiting on the strip's own counter rather than a sleep, so the close lands mid-pass by
        construction; it asserts the mid-pass row exists with `0 < done < total`, that the run
        fetched nothing and reported no partial buckets, and that its row finishes — no Stop
        button may outlive a run. It is the slow case in the file (about a minute) because it
        seeds a twenty-hold selection. `a_press_while_the_vault_is_locked_is_refused_by_name`
        is the already-closed case, answered the way every other command answers it:
        `vault is locked` as an error, and the row the press opened finished with that
        sentence and `done = 0`, so a run that never started does not invite a Stop.

        **A refusal sentence that names another door is an interface, and it gets measured like
        one** (the #73 review round). Every sentence `classify_item` prints sends the user
        somewhere, so each one was checked against the code that is supposed to deliver the state
        it promises. The `page` sentence failed: "Re-fetch metadata names its file, then store that
        file per item". The case was written **first**, and it failed before any fix —
        `refetch_names_the_file_the_page_refusal_sends_the_user_to` measured `left: []` where the
        two attachment files its fixture page named should have been, on an item its own
        `ingest::reenrich_item` had just read end to end. `apply_meta` keeps the tile, the extension
        tag, the tags and the title; `report.images_found` only **counted** the names it had read;
        and the only production caller of `remember_candidates` was `clip()` (`ingest.rs:2317`). So
        following the instruction left the item exactly as it was, refused `page` a second time. The
        fix is one `remember_candidates` (`ingest.rs:2719`) beside `apply_meta` inside
        `reenrich_item` — **candidates only**, no byte fetched, so #53's
        one-download-stays-a-deliberate-act rule and the polite lanes (#15/#57) are untouched —
        and it is deliberately **not** lifted into `apply_meta`: `f95_thread` (`ingest.rs:1537`)
        fills `Meta.images` before it looks at `want_images` (`ingest.rs:1561`, early return
        `:1562`), and `check_updates` (`ingest.rs:2389`) calls it with `want_images = false`, so
        a version sweep that was told not to want images would start writing candidate rows.
        `clip()` keeps its own call, and nothing double-remembers, because
        `db::remember_source_images` is `INSERT OR IGNORE` over `UNIQUE (item_id, url)`
        (`db.rs:2058`).

        **The chain, end to end, with every request read off the socket**
        (`the_page_refusal_sentence_is_honoured_end_to_end_down_to_stored_bytes`): the press refuses
        `page`; the app's own Re-fetch door (`re_enrich_items`, `src-tauri/src/lib.rs:2252`, the command
        `ingest::reenrich_item` serves) names both files and leaves them on the item with
        `stored_at` NULL; the next press calls the item applicable **for the first named file**;
        `store_selected` then refuses `host` with the host's own `http 403 Forbidden`, because the
        fixture answers a guest that way — and the case **asserts the Re-fetch's own note** ("f95
        gates its art behind a login: save your f95 cookie under Settings and re-fetch",
        `ingest.rs:1609-1613`, carried into `EnrichReport::notes` at `ingest.rs:2725-2727`) names
        that same state, instead of assuming it. The cookie then goes in through
        `db::set_site_setting` (`db.rs:2660`), the store every fetch reads back with
        `db::site_cookie` (`db.rs:2726`); and the press after that stores 1 picture, marks that
        candidate `stored_at`, and leaves the second named file a candidate. What crossed the socket
        is asserted as an ordered list — thread page, then the two attachments (the cover attempt
        `f95_thread` makes), then one request for the press with no cookie, then one for the press
        that stored it: **five**, and the second named file is never fetched, because one press is
        one picture (#53).
        `a_second_refetch_neither_grows_the_list_nor_unstores_a_stored_candidate` pins what writing
        candidates on every pass has to keep true: a second Re-fetch of the same page adds no rows,
        does not move a row's `found_at`, does not clear a stored candidate, and the press after it
        aims at the candidate that is **not** stored.

        **The fixture, because no page adapter is reachable from a loopback url.**
        `ingest::classify` chooses its adapter from the **host** (`HOST_SUFFIXES`,
        `ingest.rs:90-117`), and every adapter that reads a page belongs to a real host name, so
        `http://127.0.0.1:<port>/…` can never reach `Mode::F95` or `Mode::Ehentai` — which is
        itself a fact about the `page` sentence: on the one host a test can name with an ip literal,
        no page mode exists to re-fetch. The cases therefore point the
        vault's own `proxy_url` meta at a loopback listener, the same key the app's proxy setting
        writes and that `http::build_client` reads for every client this crate makes
        (`http.rs:94-112`): an HTTP proxy is handed the **whole target url in its request line**, so
        the real adapter runs while every socket stays on 127.0.0.1 — no DNS, no real host, nothing
        new built — and that route is already pinned by
        `http::wiring_tests::vault_proxy_is_applied_to_clients` (`http.rs:302`). The one listener
        answers an f95 thread page naming two attachments (one via `data-src`, one via `data-url`, so
        both halves of `parse_f95_post_images`' fallback chain are exercised), `403` from the
        attachment host without a `Cookie` header and a PNG with it, and an e-hentai gallery grid
        with two slideshow links and **no cover box**, so a Re-fetch of that gallery stores no bytes
        and its item cannot quietly read as `already`. Its urls are the placeholder shapes the
        privacy audit blesses — an id starting with `9`, a one-repeated-digit id, a `1` followed by
        nothing but zeros, a four-digit year, a barely-varying hash (`id_is_placeholder`,
        `audit.rs:206-231`), or a host that cannot exist (`reserved_host`, `audit.rs:88-112`) —
        which is what keeps the fixture from naming a real item, and `cargo test -p goon-core audit`
        is in the §1 gate list for exactly that reason.

        **That audit passed one of this fixture's urls by accident, and the second review finding
        is right about it.** `https://attachments.f95zone.to/2026-11-9000015_first.png` — the shape
        a real f95 attachment has — was not **content-shaped** at all under the old rule, so
        `placeholders_only` never ran on it: `file_link` needs a `?` after the extension
        (`audit.rs:124-128`), the `thread` clause (`audit.rs:135-141`) read `png` as the id,
        `numeric_file` wants an all-digit stem (`audit.rs:158-166`), and the address carries no
        `/images/` or `/upload/` (`audit.rs:142`). A real attachment url —
        `/2023-09-4812345_cover.png` — was therefore green, and the gate printed `0 not obviously
        fake` without ever looking at it. The rule is tightened here rather than excused:
        `content_shaped` also matches a **digit run inside a file name** (`named_by_number`,
        `audit.rs:169-173`, split on `. - _`) and a **product-code digit tail** (`product_code` at
        `audit.rs:175-187` over `digit_tail`, `audit.rs:192-199`); `placeholders_only` judges that
        tail by the same placeholder rule (`audit.rs:253-261`); and `example_host` became
        `reserved_host`, which adds `.invalid`, `.localhost`, `localhost`, `127.*`, `[::1]`, `::1`
        and strips `:port` (`audit.rs:88-112`) — so the house's own synthetic vocabulary (`9…` ids,
        `.invalid`, `.example`, `127.0.0.1`, `goon-*` scratch paths) still passes while a plausible
        real resource path is flagged. What is left unfixed is stated in the module header
        (`audit.rs:14-20`): a file with **no** number in it — a hex-named static asset, a tile
        sheet — is not content-shaped and cannot be policed by this rule.

        **Re-running the tightened rule over the tracked tree failed, and what it flagged is
        reported here — in shape, not in number.** The first run after the tightening was
        `fixture audit: 124 tracked text files, 121 content-shaped urls, 9 not obviously fake`
        (`tools/audit-tight.log`, debug profile, 2026-12-14), and every one of the nine was a real
        item number already committed in a doc comment or a fixture. The ids are **not repeated
        here**: an url that names one real post is exactly what this audit exists to keep out of a
        public repo, and the audit proved that on this very paragraph — the first draft quoted the
        nine and `cargo test -p goon-core audit` failed on `docs/TESTING.md` with the same nine
        lines (`fixture audit: 124 tracked text files, 131 content-shaped urls, 9 not obviously
        fake`). The exact strings are in `tools/audit-tight.log` on this machine (`tools/*.log` is
        gitignored, which is the one place a real url may sit). What they were, by shape:

        ```text
        ingest.rs:839    hath.network   c2/…/<gallery id>-<page>.webp          (a hath gallery file)
        ingest.rs:1394   f95zone.to     attachments/2026-11-<attach id>_d_<thread id>pr.jpg
        ingest.rs:1395   f95zone.to     the same attachment url, second line
        ingest.rs:2860   dlsite.com     work/=/product_id/RJ<8 digits>.html
        ingest.rs:3395   dlsite.com     RJ<8 digits> (this product, three lines)
        ingest.rs:3397   dlsite.com     RJ<8 digits> (a second product)
        ingest.rs:3398   dlsite.com     circle/profile/=/maker_id/RG<5 digits>.html
        ingest.rs:3592   hath.network   h/<md5>-<post id>-1200-630-jpg/keystamp=<epoch>-0
        ```

        Each one is now the placeholder vocabulary instead — `…/9000006-0.webp`,
        `2026-11-9000015_first.jpg`, `RJ9000001`, `RJ9000002`, `RG900001`, `…-1000-630-jpg` — and
        `media.rs:18`, whose comment quoted the same attachment name, says `…_first.jpg`. After it,
        the gate line is `fixture audit: 124 tracked text files, 122 content-shaped urls, 0 not
        obviously fake` (`tools/q1-audit4.log`). Adding this round's booru fixture moved it to
        `fixture audit: 124 tracked text files, 124 content-shaped urls, 0 not obviously fake`
        (`tools/q3-audit5.log`, debug profile, 2026-12-14): the two new matches are a post-page url
        and a file-host url in `bulkstore.rs`, and both are the house's own vocabulary — a
        `9`-leading id for the post, and the same `9…` id used as the file name — which is exactly
        what that vocabulary is for. The url count moved from **92** to **122** over the
        **same 124 files** (`tools/gate-k-audit.log` is the 92 run) because file-name ids and
        product codes count as content now, not because the tree grew urls; one of the new matches,
        `ehgt.org/w/02/546/9000009-aaaaaaaaaa.webp`, moved from "a site link nobody would read as an
        item" to "content-shaped, and a placeholder", which is the honest place for it. Nothing was
        added to the audit's exemption list to reach 0. Merging `origin/main` added one tracked text
        file (`tools/plan-refs.js`), and the same gate line on the merged tree is
        `fixture audit: 125 tracked text files, 124 content-shaped urls, 0 not obviously fake`
        (`tools/q6-audit.log`, debug profile, 2026-12-14) — **one more file, the same 124 urls,
        still 0 flagged**, because a citation-checking tool's own text quotes `path:line` claims and
        not urls. That tool is also why this item's and invariant 41's citations were re-checked:
        **17 of them could not be checked as written** — the symbol quoted next to the number was
        not the thing living at that number — and `tools/plan-refs.js` named all 17 together with
        the line each symbol really lives on. Over its own default scope (`docs/plan`) the
        same tool counts 17 definition-in-range, 16 name-in-range, **112 FAILED**, 209 NOT MEASURED
        on this tip against 19 / 16 / 110 / 209 measured at `main` `342dcde`, and checked
        citation-by-citation against `origin/main` the branch is answerable for exactly **two** of
        them, both in `docs/plan/76-map.md` (lines 215 and 263) and both into `ingest.rs`:
        `direct_media` (`ingest.rs:1917`) used to fall inside the cited 1776-1886, and
        `store_bytes_in` (`ingest.rs:546`) used to fall inside the cited 515-545. The other 110
        were already wrong on `origin/main`. No plan file is edited here - a plan document records
        the state it surveyed - so those two are reported with the numbers they should carry.

        Re-measured 2026-12-20 on the tree with the #85-#91 UI round: **16 / 16 / 113 / 209**,
        exit 1 - and a clean worktree of `origin/main` (`43e9538`) counts the same 16 / 16 /
        113 / 209, so this round moved no citation into the failed set.

        **The other shape that sentence had to hold.** An e-hentai Re-fetch remembers slideshow
        **page** links, not file links (`eh_gallery`, `ingest.rs:1146`, keeps `g.slides` `:1185`,
        because the art url carries a per-request host and keystamp), and `classify_item`
        refused those with the same `page` sentence while the single-item Sources button stored
        exactly such a link through its `eh_is_show` branch. So the candidate step
        (`bulkstore.rs:249`) accepts a `/s/` candidate, and the fetch it hands it to is
        `ingest::fetch_one` (`ingest.rs:1768`) — the one-thing fetch pulled out of `store_picture`
        with its body unchanged, so the examination and the Sources button cannot disagree about what
        a candidate is; `store_picture` (`ingest.rs:1886`) is now that report's shape over it, so
        `run_work` (`bulkstore.rs:708`) calls `fetch_one` from its picture branch (`:745`).
        `a_gallery_pages_candidate_stores_because_its_page_names_its_own_art` measures it: gallery
        page, slideshow page, the art that page named — three requests, page 2 never asked for, one
        stored, page 1 marked stored and page 2 still a candidate.

        **A booru post page is the third shape that one `page` sentence was covering, and for
        that shape the sentence was a lie.** The rule that makes it a shape rather than a detail
        is #73's own: classification does no network, so `classify_item` cannot know whether a
        post's file is a picture or a clip — both arrive as `page`, and only the site's api knows.
        What the new cases measured, in the order the user meets it:

        * the press asks the fixture for **nothing** (`asked` is empty) — the answer comes out of
          the vault's own rows;
        * a post page classifies as `Mode::BooruId` (`ingest.rs:274-280` rule34,
          `ingest.rs:293-299` e621, `ingest.rs:354-362` for the site-pack hosts), and the door it
          opens is the site's **metadata api** (`booru_dapi`, `ingest.rs:678-692`) — not the
          "names its file" link path the old sentence pointed at. Nothing reaches `source_images`
          either: `post_from_json` (`ingest.rs:709`) returns `Meta { tags, ..Default }`
          (`:726-729`), so `remember_candidates` (`ingest.rs:2719`) is handed an empty list;
        * what becomes of the bytes the api path fetched is decided by sniffing them
          (`store_bytes_in`, `ingest.rs:546-578`). A **picture** goes into the vault inside that
          same pass (`apply_meta` → `media::put_full_image`, `ingest.rs:2529`), so the next press
          answers `already` — the state the re-run case pins, where an item already in the vault
          asks for no bytes and the answer is `nothing to store` (`bulkstore.rs:1021`). A
          **video** yields one sentence, `video (video/webm) — kept as a link, not stored in the
          vault` (`ingest.rs:563-568`), which names no url: no media row, no candidate row, and
          `video_source` (`video.rs:43-46`) reads `sources` and never `source_images`. The
          bytes are fetched and dropped, the link is kept nowhere, and every later press prints
          the same `page` refusal.

        Both halves are pinned, in the two places they are reachable, and the reason they are
        split is a fixture limit rather than a choice. `booru_dapi` builds an **https** url, and
        the `proxy_url` fixture this file uses is a plain HTTP forward proxy: an `https` target
        becomes a `CONNECT` tunnel that no route in this crate answers.
        `a_booru_post_page_press_asks_the_metadata_api_and_refuses_with_what_it_answers` — that
        case's name and two of its three answers changed under #81, which item 63 records; what
        was measured on the day it was written is recorded here unchanged — measures exactly
        that, running the press, the app's own Re-fetch door, and the press
        again: refusal `page` with the sentence of that moment and the exact strip line
        `nothing to store: of 1 selected, 0 already in vault, 1 refused (page, not a file 1)`;
        then `sources == 1`, `enriched == 0`, `notes` empty, one failure reading
        `the rule34 metadata api refused us (fetch failed: error sending request for url
        (…/public/index.php?page=dapi&s=post&q=index&json=1&id=9000004)) and that link is not a
        file` (`ingest.rs:626-631`); one `CONNECT rule34.xxx:443` on the socket and **no other
        request**, before or after; and no media row, no candidate row, and a second summary
        byte-identical to the first. **No test in this crate had ever read that api offline, and
        the real hosts were no kinder** — the first half changed under #81, item 63: rule34 and
        e621 answer it `403` with
        `cf-mitigated: challenge` to both client identities this app has (measured 2026-11-14 and
        recorded at `ingest.rs:605-610`), so a user's run ends at the same sentence from a
        different reason. The picture/video split therefore lives beside the writes it belongs to,
        in
        `ingest::tests::a_posts_own_file_is_judged_by_its_bytes_a_picture_ends_already_and_a_video_ends_as_a_lead`
        (renamed by #81, which changed the video half's answer):
        real bytes (a PNG that sniffs, a webm that sniffs) through `store_bytes_in`, then
        `apply_meta` (`ingest.rs:2700`) and `remember_candidates` (`ingest.rs:2719`) in the order
        `reenrich_item` (`ingest.rs:2600`) runs them, then the real `bulkstore::classify_item` —
        `Already` with one media row for the picture, `Refused { code: "page" }` with none
        for the video (that half became `PostPage` under #81, item 63), and `source_images_for`
        empty for **both** shapes.

        **The sentence is per shape now, and it names only a door that was measured.** A
        `Mode::BooruId` source got, byte for byte in that build (#81 replaced it; item 63 pins
        the two sentences that took its place): `the source is a post page, not a file — this app
        reaches a post page only through the site's metadata api: Re-fetch metadata stores the
        picture when that api answers and says so when it does not. A video is never stored from a
        post page: add the video's own file link under Sources, which this button does store`. The
        second half is a measurement, not a promise:
        `the_same_post_page_becomes_storeable_when_a_source_names_the_video_file` puts the file's
        own link on that same item through the door the Sources section uses — `add_source`
        (`src-tauri/src/lib.rs:2326`) → `db::insert_source` (`db.rs:1999`) — `classify_item` answers
        `Applicable(Action::Video)` on the spot, and the press stores 1 video with exactly one
        request (`asked` is that file url and nothing else), writes the `video` media row, and
        hands back the one note `stored, but no first-frame thumbnail …` (`video.rs:335`). The f95
        and e-hentai wording is untouched, and it is now pinned as bytes rather than substrings:
        `refetch_names_the_file_the_page_refusal_sends_the_user_to` and
        `a_gallery_pages_candidate_stores_because_its_page_names_its_own_art` each compare the
        whole sentence, which is what stops a "per shape" change from quietly rewriting the shape
        that was already true. That takes the default set to the **29 cases** quoted above, plus
        the one offline case in `ingest::tests`.

        **The capability gap, said once, in the sentence it should be said in: a booru post page
        whose file is a video cannot be stored by this app as it stands.** The only link this app
        ever learns from that page is the page's own, and the file's bytes are fetched, described
        in one sentence and thrown away. Closing it means recording the post's `file_url` as a
        candidate (`ingest.rs:726-729`) or resolving a page to its file inside the pass — a change
        of capability, not of wording, and neither belongs to this copy fix. Two neighbouring
        inaccuracies are reported rather than papered over: a booru host on the site-pack list
        with **no** wired api (`ingest.rs:636-641`) reaches the same `page` refusal and the same
        dead end, where the new sentence's "that api" is only as good as the re-fetch's own note
        (`no metadata API wired for … yet — stored as bare link`); and `ingest.rs:735-739` and
        `ingest.rs:781-785` carry two fallback note sentences no path can reach, because
        `store_bytes_in` always writes its own note when it returns `None` — so the live video
        sentence is `ingest.rs:563-568` and those two are dead code.
        **Every neighbouring sentence, answered.** `cookie` ("exhentai needs a login cookie — add it
        under Settings first", `bulkstore.rs:172`) is delivered by the door every fetch reads:
        `set_site_setting` (`api.ts:474` → `db::set_site_setting`, `db.rs:2660`) is what
        `db::site_cookie` reads back, and
        `exhentai_without_a_cookie_is_refused_before_a_doomed_fetch` (`bulkstore.rs:1606-1655`)
        measures both halves — refused with no cookie, applicable after one. `dead` was half a no-op:
        it said "Re-fetch metadata **or** replace the link", and nothing in this app ever clears
        `sources.dead` — `db::insert_source` (`db.rs:1999`) writes the schema's default of 0, no path
        updates the column, and the only writer of `dead = 1` anywhere in the tree is this module's
        own `kill_sources` helper — so a Re-fetch over a dead source left the item refused the same
        way. It now reads "add a working link under Sources; re-fetching metadata does not lift the
        mark", and `the_dead_refusal_names_the_door_that_lifts_the_mark_because_refetch_does_not`
        measures the no-op (the real Re-fetch reads the page, `images_found == 2`, the item is still
        refused `dead`) and the door (`add_source`, `src-tauri/src/lib.rs:2326` → `db::insert_source`, which makes
        it applicable). `local` promised "+ Images copies it into the vault", which is true of the
        door it names (`importer::import_image_files`, `importer.rs:429`: `fs::read` then
        `put_full_image`) but left out where those bytes land — **one new Gallery entry** for the
        batch (`importer.rs:443-446`), not another frame on this item — so the sentence now says "as
        its own entry". That door is pinned by its own tests, not by this module:
        `an_imported_still_answers_motion_without_waiting_for_the_facts_job` (`facts.rs:1874`) and
        `a_file_import_tags_what_the_file_calls_itself` (`facts.rs:1723`, already cited in item 51)
        both call `import_image_files` and `import_video_files` and assert on the rows they write;
        this module only decides the refusal. And no test anywhere asserted any of these sentences'
        wording (measured with `git grep` over the refusal fragments before they were changed), which
        is why rewording them broke nothing — and why nothing but a case like the ones above would
        ever have noticed they pointed nowhere. The two path/folder sentences promised "+ Video" and
        "+ Images or + Video" for a path that **is not a file**: `import_video_files` skips any path
        whose name is not a video name (`importer.rs:546`) and otherwise tracks a `file:///` path on a
        new item without copying bytes (`importer.rs:530`), and `import_image_files` counts a
        directory as failed because `fs::read` on a folder fails (`importer.rs:474`). Both now name
        what those doors actually take — the files inside the folder; where a moved file is now —
        rather than promising a fix neither performs. `nosrc` (`bulkstore.rs:200` and `:380`)
        promises nothing, so it stands as written. One door with the same hole as the `page` sentence
        is **reported and not fixed here**: bookmark-enrich calls `ingest::apply_meta`
        (`bookmarks.rs:336-337`) without remembering what the page named, so an enriched bookmark
        keeps its tile and tags and gains no candidates. That is #11's door, not #73's.

        **What this round did not measure.** This module prints sentences; it never calls either
        importer, so the two doors it names are decided here and measured somewhere else.
        *+ Video* is measured live by `tools/bulk-store-probe.js`, which seeds its rows through the
        command (`tools/bulk-store-probe.js:317`, `:398`) with paths that are **never written to
        disk** — an imported video is tracked as a path, not copied in (D13) — and then reports
        those same rows as refused, so "if the file moved, + Video tracks where it is now" and
        "add the files inside it with + Images or + Video" are backed by that run and by
        `a_file_import_tags_what_the_file_calls_itself` (`facts.rs:1723`), not by anything in
        `bulkstore.rs`. Two candidate shapes are claimed **nowhere**: nothing in this tree ever
        makes a `/g/` gallery link or a bare f95 thread page a candidate row — the only production
        writers of candidate rows are `clip()` (`ingest.rs:2317`) and Re-fetch
        (`ingest.rs:2719`), and what they store are `f95_thread`'s attachment names and
        `eh_gallery`'s slideshow links — so no case here stores either shape, and any sentence
        about storing them would be **not measured**. The `page` sentence is measured on the two
        page adapters the fixture can answer, and on a booru post page's **refusal** and the door
        that works there; the other page-shaped hosts (`HOST_SUFFIXES`, `ingest.rs:90-117`) are not
        re-fetched by any loopback case, and **no case anywhere read a booru metadata api's
        answer over a socket** — true until #81 gave that read a test-only api origin and the press
        its own resolution (item 63); the half below was pinned offline, beside the writes it
        produces
        (`ingest::tests::a_posts_own_file_is_judged_by_its_bytes_a_picture_ends_already_and_a_video_ends_as_a_lead`),
        because the api url is `https` and the fixture proxy is plain HTTP.

        **Scale, measured, both profiles.** The classification takes the global vault
        mutex, the one almost every other command waits on, and its reachable size is
        *Select all* on a query that matches the whole library — so the action asks for a
        number rather than an estimate. The two `#[ignore]`d cases are
        `bulkstore::tests::the_classification_of_100_000_rows_holds_the_vault_mutex_for_a_measured_time`
        and `bulkstore::tests::a_stalled_host_is_named_a_timeout_not_a_refusal`, and they run
        like this; the profile each prints is part of the figure:

        ```powershell
        . tools\dev-env.ps1
        cmd /c "cargo test -p goonflow-desktop --lib -- --ignored --nocapture --test-threads=1 bulkstore > tools\bulk-ignored-debug2.log 2>&1"
        cmd /c "cargo test --release -p goonflow-desktop --lib -- --ignored --nocapture --test-threads=1 bulkstore > tools\bulk-ignored-rel2.log 2>&1"
        ```

        ```text
        100 000 ids, vault SQLCipher, mix 60 % page link / 20 % video link / 10 % picture
        link / 10 % already in the vault

                              profile debug  profile release
        one hold, whole     cold 118 280 ms  cold 104 077 ms
        selection           warm 119 738 ms  warm 105 175 ms
                            1.18 ms per row  1.04 ms per row
        chunked at 100      1000 holds,      1000 holds,
        ids per hold        119 229 ms total 105 369 ms total
        worst hold             125 ms           126 ms
        seed (setup)          19 279 ms        15 085 ms
        id set                  765 ms           668 ms
        buckets             10 000 already / 30 000 applicable / 60 000 refused, both
        ipc payload         1 300 001 B (13 B/id)
        per-row statements  4 (get_item 2 + vaulted 1 + source_images_for 1) ≈ 400 000
        ```

        The answer in one line: **one hold over 100 000 rows costs about two minutes**
        (118 s debug, 104 s release) — a stop-the-world window for the whole app, since
        every other command waits on that mutex. So the command runs the same predicate in
        holds of `CLASSIFY_CHUNK` = 100 ids, and the worst hold the vault mutex now sees is
        **125 ms debug / 126 ms release**: about a thousand times smaller. Chunking does not
        make the pass faster (119 s / 105 s either way), and the pass total is *stated*,
        never asserted — a ceiling on the total would be a ceiling on how many rows the
        action may cover, which is exactly the paging bug rulings C closed. What the hold
        buys is that the rest of the app stays answerable through a two-minute pass and that
        Stop lands inside it, which is the same reason the examination has a strip row. Warm
        was never better than cold in these runs, and both are printed rather than the
        flattering one. The figures move between runs on this box (an earlier run of the same
        test measured 67 331 ms cold / 100 390 ms warm, debug) while the hold that matters
        moved far less (153 ms then, 125 ms now) — so a quoted figure always names the run
        and its profile. `per-row statements` is a **read of the code**, not a measurement:
        rusqlite's statement trace is off in this app, so there is no counter to print. The
        `sqlcipher_mlock: VirtualLock() returned 0 LastError=1453` lines in those logs are
        the scratch vault's own mlock refusal, printed by every test that opens one — noise,
        not a result. The one rule that drops them is `tools\test-noise.txt` (item 89). The
        logs are `tools/*.log`: gitignored, never committed.

        **A host that answers nothing is a timeout, and it is allowed to say so.**
        `bulkstore::tests::a_stalled_host_is_named_a_timeout_not_a_refusal` (same invocation
        as above) waits out the reused picture path's own 25 s client timeout against a
        loopback route that sends headers and no body, and both profiles answered alike:
        refused 1, tally `[("host did not answer", 1)]` — a stall is **not** filed with the
        hosts that refused — waited **25 012 ms** debug / **25 010 ms** release, per-item
        sentence `download timed out: error sending request for url
        (http://127.0.0.1:<port>/stall.png)`, nothing stored so nothing to undo.
        `http::timeout_note` is what puts the word there: reqwest's `Display` line for a
        timeout names only the url, so without it a stall reads exactly like a connection
        failure. The honest limit goes in the same place: the **video** path runs on a 600 s
        client timeout and `store_video` notices cancellation **between chunks**, and a
        stalled *send* produces no chunks — so one hung video item can hold its batch for
        about ten minutes and Stop cannot cut that short. That is a fact about the reused
        path, not damage this action did, and it is why the action names a boundary instead
        of pretending a Stop is instant.

        **Measured live, because none of the busy-state rules are visible to a Rust test.**
        `node tools\bulk-store-probe.js` (real exe, real WebView2, throwaway vault, DOM
        clicks, loopback fixture host only) compares its run against the tracked
        `docs/probes/bulk-store-probe.md` and exits non-zero with a printed diff if anything
        renders otherwise; `--write-report` regenerates it. Measured on this branch:
        `report reproduces docs/probes/bulk-store-probe.md byte for byte (104 lines,
        9026 bytes)` and `VERDICT: all cases OK; evidence: byte-for-byte`. That comparison
        has the same three states as `filter-ui-probe.js` — `byte-for-byte`,
        `ok-eol-normalised`, mismatch — because `* text=auto eol=lf` is a property of this
        repo (#80), and a CRLF working copy is never quietly called a reproduction. Case 1:
        `Store`/enabled before the press; `Storing…`/disabled with an unfinished
        ledger row and a live strip row during it; `stopping…`/disabled after Stop while the
        cancelled job is still unfinished; `Store`/enabled once the run answered and the
        view had its answer; still enabled after that one-line answer left the corner on its
        own, while `list_jobs` still holds the cancelled-and-finished row — and the old derivation,
        evaluated live on that same held row, still calls it busy. Case 2 is the examination:
        4000 video paths whose files were never written (a clip whose file moved away is the
        operator's own shape, and none of those rows is fetchable, so the case measures the
        pass and never a pull), *Select all* reading `4002 selected`; during the pass the
        strip held `examining the selection first` with a real `done/total` and a live Stop
        while the button read `Examining…`, and the Stop pressed inside it produced
        `stopped while examining the selection (800 of 4002 selected were examined, and that
        part is not the selection's answer) — nothing was fetched, 3202 not examined`, with
        the fixture host's own request counter unmoved across the whole case (2 at the press,
        2 after) — so "nothing was fetched" is measured on the socket rather than read out of
        the sentence that says it.

        **A probe may not close a session it did not open.** `tools/probe-guard.js` holds
        that rule once — `assertNoForeignInstance(scratch, { killForeign })` — and both live
        JS probes call it with their own scratch folder. The image name `GoonFlow.exe` is
        shared by a debug build, a probe's scratch copy and the release artifact under a field
        round, so `taskkill /IM GoonFlow.exe` cannot tell them apart; the path can, and a
        process whose path cannot be read counts as foreign.

        **Reading the list is part of the rule, not a detail of it.** The first version of
        this file caught the process query's own failure and answered "nothing foreign", which
        hands the caller straight to `taskkill /IM GoonFlow.exe /F` — a guard that reports a
        clean pass on the one run where it could not see anything, which is the bug #80 removed
        from `verify-artifact.ps1` in `1d95a06` (a step that could not measure reported PASS),
        and it contradicted this file's own sentence about an unreadable path. So the query has
        to prove it ran: PowerShell prints `PROBE-GUARD-OK` after the rows, and a reply without
        that marker — or a query that threw — is a **refusal**, in the words it measured:
        `refusing to run: probe-guard could not read the process list (exit 1), so it cannot
        prove that every GoonFlow on this box belongs to this probe`. The number in that
        sentence is whatever the query actually returned — here `1`, because the failure was
        cmd reporting `'powershell' is not recognized as an internal or external command`;
        `tools\probe-guard-check.js` forces the same branch with a stub that reports `9009`,
        which is the classic "command not found" code and a different host's number, so do not
        read either one as the only shape. An unknown process list is not an empty one. The
        exit code cannot carry that proof, because `Get-Process -ErrorAction SilentlyContinue`
        with no matches exits non-zero on some hosts, so the marker decides and the exit code
        is only detail in the message.

        **What the exit codes mean, for both probes.** The vocabulary is #80's, from
        `tools\check-report.ps1`: **0 passed, 1 failed, 4 not measured**, and
        `verify-artifact.ps1` reads a child's `4` as NOT MEASURED. A guard refusal — foreign
        instance, or unreadable process list — is *not measured*: nothing ran, and what stopped
        it is what is on the operator's screen, not the app. Both refusals therefore throw
        `err.code === 'EFOREIGN'` and both probes exit `probe-guard`'s `EXIT_NOT_MEASURED` (4);
        their own codes are unchanged (`filter-ui-probe.js` 0 ok / 1 cases broken / 2 evidence
        untrustworthy / 3 probe error, `bulk-store-probe.js` 0 ok / 1 probe error). Before this
        the two probes gave different codes for one event — filter 3, bulk 1 — and a refusal
        arriving as `1` invites someone to file an app bug about an operator's open window.

        `tools\probe-guard-check.js` is the guard's own self-check: no vault, no exe, no window,
        no network, the process query stubbed so the four answers are forced rather than
        arranged. `node tools\probe-guard-check.js` measured `6/6 guard cases OK` and exit 0 on
        this branch: only-own-instances is not a refusal, a foreign path is refused naming its
        pid and path, a query that throws is refused, a reply without the sentinel is refused, a
        proven-empty list is *not* a refusal (or the guard would block every ordinary run), and
        `EXIT_NOT_MEASURED` is 4.

        #80 wrote this rule inline in
        `tools\filter-ui-probe.js`; when this branch merged #80 it **deleted** that inline copy
        rather than keeping a second implementation, and left that file's `GOON_PROBE_EXE`
        identity print (sha256 + size, freshness guard off) and its three report outcomes
        (`byte-for-byte`, `ok-eol-normalised`, mismatch) exactly as #80 shipped them. Both
        probes now refuse with the same words because it is literally the same function.

        Measured, not asserted, and measured on **both** probes. With one GoonFlow started
        from `target\debug` (no `flow.cfg` beside it, so it attaches no library), pid 13904:

        ```text
        node tools\bulk-store-probe.js   -> exit 4
          refusing to run: GoonFlow is already running outside this probe's scratch folder:
            pid 13904: C:\...\feature-73-bulk\target\debug\GoonFlow.exe
          this probe closes every GoonFlow process by image name, so it would close a session
          that is not its own - including a release artifact someone is field-testing. Close
          that instance, or pass --kill-foreign if it is yours to close.
          not measured: the probe refused before it started (exit 4)
        node tools\filter-ui-probe.js    -> exit 4
          ... the same words, the same pid, the same exit 4. It is literally the same function,
          which is the point: it cannot say anything else.
        Get-Process -Id 13904            -> ALIVE after both refusals
        taskkill /PID 13904 /F           -> exit 0; GoonFlow count afterwards: 0
        ```

        **One event, one code.** Before this fix the same refusal exited **1** from
        `bulk-store-probe.js` and **3** from `filter-ui-probe.js` — two probes disagreeing
        about what one event means, `1` inviting a board report to log an app bug about an
        operator's open window, and `3` not being in the vocabulary at all. Both are **4**
        now, `EXIT_NOT_MEASURED`, which is what `verify-artifact.ps1` reads as NOT MEASURED.

        Neither probe closed it — the instance was still running after each refusal, and the
        only thing that ended it was `taskkill /PID 13904 /F`, typed by the operator against a
        pid, which is the only way this rule can be honoured: the image name is exactly what
        cannot be used. `--kill-foreign` exists for an operator to say out loud that an
        instance is theirs to close; it was not used to turn any line in this item green. The
        measurement needs the debug exe **present**: `filter-ui-probe.js` checks its exe before
        it asks the guard, so a missing exe is reported as its own error (`no exe at …`, exit 3)
        rather than as a refusal, and `bulk-store-probe.js` is the other way round. Then, with
        nothing alive, both probes ran clean **from the merged tip**, which is the part that
        matters for the rewire: `filter-ui-probe.js` printed `report reproduces
        docs/probes/filter-ui-probe.md byte for byte (733 lines, 23 930 chars)` and
        `VERDICT: all cases OK; evidence: ok` (exit 0) against #80's comparison code, with its
        tracked report left untouched — no `--write-report` was used anywhere in this item;
        `bulk-store-probe.js` printed `report reproduces docs/probes/bulk-store-probe.md byte
        for byte (120 lines, 10 440 bytes)` and `VERDICT: all cases OK; evidence: byte-for-byte`
        (exit 0).
        The branch's own copy of `filter-ui-probe.js` had **no** guard before that merge, which
        is how one run made from it closed every GoonFlow on the box by image name; whether
        anything was alive at that moment is not knowable after the fact, and that is exactly
        why the rule is one function both probes must call instead of a paragraph each file
        remembers to carry.

        **The unreadable-list refusal, measured end to end and not only stubbed.** The
        self-check forces that branch with a stubbed query, which proves the code but not the
        wiring. The honest version is a probe that genuinely cannot find PowerShell: neither
        probe starts an external process before `assertNoForeignInstance` (the only thing they
        import from `child_process` at that point is the pair of functions), so running one with
        its own `PATH` pointing at a directory that does not exist makes the guard's
        `Get-Process` query the first thing that fails. Both refused, and both exited 4:

        ```text
        node tools\bulk-store-probe.js   (PATH = C:\goon-no-such-dir)  -> exit 4
          'powershell' is not recognized as an internal or external command,
          refusing to run: probe-guard could not read the process list (exit 1), so it cannot
          prove that every GoonFlow on this box belongs to this probe. An unknown process list
          is not an empty one: this probe stops GoonFlow by image name, so running without that
          proof could close a session that is not its own - including a release artifact someone
          is field-testing.
          not measured: the probe refused before it started (exit 4)
        node tools\filter-ui-probe.js    (PATH = C:\goon-no-such-dir)  -> exit 4, same refusal
        ```

        Nothing was killed and nothing was started in those runs: with the old swallow-everything
        `catch` they were the runs that would have printed nothing and gone on to sweep the box
        by image name. The driver for this is a scratch harness under the temp dir, not a tool;
        the tracked pin of that branch is `tools\probe-guard-check.js`, which forces the same
        four answers without needing a broken environment, and it is in the §1 gate list so it
        runs on every increment rather than whenever someone remembers.

        What the sweepers in the tree are, named rather than left to grep: each probe still
        runs `taskkill /IM GoonFlow.exe /F` at startup and `/F /T` at teardown, because the
        single-instance plugin would otherwise hand off — both now sit **behind** the guard, so
        they only ever run once every live instance is inside that probe's scratch folder or
        the operator passed `--kill-foreign`. When this was written the two viewer probes
        (`viewer-layout-probe.js`, `viewer-real-media-probe.js`) were the exception: they swept
        on the image name with nothing in front of it, and this branch neither ran nor edited
        them. They now call the same guard, which is what makes the sentence above cover every
        sweeper in `tools/`. Measured after that change against the artifact this round ships
        (`DBEE20A60273…E072`), with a foreign scratch copy running: both printed
        `not measured: the probe refused before it started (exit 4)`, named the pid and path of
        the instance they would not close, and left it alive. The layout probe was then re-run
        with nothing else running and passed on that artifact — `VERDICT: all cases OK`, 3 cases,
        exit 0, 0 instances left. The real-material probe has still **not** been re-run: its links
        live in a gitignored file and two of its cases need login cookies, and this machine has
        neither, so no result of its own is quoted this round. The #80 PowerShell tools
        (`smoke-release.ps1`, `close-exit-test.ps1`, `panic-tap-test.ps1`,
        `webview-embedded-test.ps1`) carry the same rule in their own form: they refuse and exit
        `4` (not measured) while an instance they did not start is running, and
        `verify-artifact.ps1` stops only the processes it started, by pid.

    55. **Does the webview ask for bytes in ranges? `tools\webview-range-probe.js`**
        (#79 step 2). The card offers two transports for media bytes — a Tauri protocol
        handler, or the loopback port the companion already owns — and both are only worth
        building if the player really sends `Range` and really reads `206`. Nothing in the app
        exercises that today: a played video is one whole-file base64 `data:` URL. Measured
        2026-12-20 with the debug exe of this tree, in its own scratch folder, against a
        loopback server this probe started, on a fixture WAV the probe writes from bytes
        (180 s PCM16 mono, 2 880 044 B), three server manners, `VERDICT: all cases OK`, exit 0:

        - **advertises `Accept-Ranges: bytes` and honours `Range`**: first ask
          `Range: bytes=0-`, answered `206`; a jump to 144 s asked `bytes=2293760-` and got a
          second `206` of 573 KB. The player seeks by range.
        - **sends no `Accept-Ranges` header at all, but honours `Range`**: the same two asks
          and the same two `206`s. #79 point 4 holds inside the webview and not only on a
          socket — the player asks for ranges whether or not the host advertised them, so
          honouring `Range` is what matters and advertising it is decoration.
        - **ignores `Range` and answers `200` to everything**: one request, the whole
          2 880 044 B, and the jump **did not take** — `currentTime` stayed 0 and `seekable`
          was `[0, 0]` while 65.8 s had already buffered. A host that will not answer `206`
          cannot be seeked from this player at all, which is why the case fails rather than
          taking notes.

        The same run also prices the answer. `bytes=0-` **answered with the whole file** costs
        the whole file even under `preload=metadata`: 2 880 044 B before the jump, 3 466 328 B
        in total. So a ranged handler has to bound its first answer — #79 step 1's 4 MiB
        `RANGE_CHUNK` is transport, not a ceiling — and "everything, from 0" is not a range
        answer worth making.

        Not measured, and said rather than assumed: the same question for a **custom Tauri
        media scheme**, which does not exist in this app yet, and for a **video container** —
        a valid one cannot be written from bytes without an encoder, so the fixture is WAV and
        the element is `<audio>`; byte serving and seeking are the same mechanism, but this
        run measured the mechanism, not a codec.

    56. **What the tile path actually knows about a video: `videothumb`'s matrix, and the
        sentence the app is allowed to print** (#74). The toast that opened this card —
        `Windows has no codec for that format` — was a cause, printed about a file nobody had
        probed. What the code observes is one thing: `IThumbnailProvider::GetThumbnail`
        returned no bitmap. Measured 2026-12-20 in the app's own path (`first_frame` →
        `BHID_ThumbnailHandler` → `GetThumbnail(360)`), on fixtures the test writes from bytes
        so they need no encoder and carry nothing from anyone's library —
        `cargo test -p goonflow-desktop --lib -- --ignored --nocapture first_frame_matrix`,
        exit 0, `GOON_FF_KEEP=1` keeps them for another reader:

        | row | bytes | sniff | the handler said | cost |
        |---|---|---|---|---|
        | `synth-avi-rgb24.avi` (2 frames, 64x48 raw RGB) | 18 712 B | `video/x-msvideo` | **no frame** | 91 ms |
        | the same AVI cut at 40 % | 7 484 B | `video/x-msvideo` | **no frame**, and it did not hang | 47 ms |
        | `ftyp` box and nothing after it | 20 B | `video/mp4` | no frame | 13 ms |
        | 0 bytes named `.mp4` | 0 B | not a video | no frame | 3 ms |
        | an HTML page named `.mp4` | 63 B | not a video | no frame | 2 ms |

        5 rows, 5 no-frame. The four junk rows are not ignored any more —
        `junk_never_becomes_a_frame_and_never_panics` runs with the suite, because a thumbnail
        path that hands the process down, or turns a web page into a tile, is a defect on
        every machine whatever codecs it happens to have.

        The note that replaced the cause-claim is pinned in **both** shapes it can take, and
        the difference between them is a measured fact about sniffing, not about decoders: the
        unit case stores a complete `ftyp isom` box, so its bytes parse and the sentence is
        `stored, but no first-frame thumbnail — Windows gave no frame for this mp4`
        (`a_stored_video_with_no_first_frame_says_so_in_the_batch_report`), while the live
        bulk-store probe's loopback body is three 8-byte `ftyp` headers — a body the vault path
        accepts and stores, whose brand bytes never parse — so the same rule answers
        `… gave no frame for these bytes`, read off the DOM inside the answer's click.

        **Why the AVI row is information and not a broken fixture:** Windows' own AVI property
        reader parses that file — Explorer reports its frame height as `48` and its length as
        `00:00:00` (2 frames at 30 fps), where the `ftyp`-only mp4 yields nothing in the same
        columns — so the container is readable while the thumbnail handler still answers
        nothing. Whether that is this Windows having no Media Foundation AVI source
        (`C:\Windows\System32\mfavisrcsnk.dll` is absent; `mfmp4srcsnk.dll` is present) or the
        handler refusing 2-frame files was **not measured**: Windows Media Player automation
        never left `Connecting...` for either file, so it gave no independent verdict.

        **Corrected 2026-12-20: the claim above about this machine was wrong, and the codec rows
        are now partly measured.** The run used to print `not measured: … vp9 …` beside a
        sentence saying no video file exists anywhere on this box to read. A scan of
        `C:\Windows`, `C:\Program Files`, `C:\Program Files (x86)` and `C:\ProgramData` found
        9 `.mkv` (8.5 MiB: the Settings app's `HDRSample`, `SDRSample` and `EdrCalibration`,
        each also present under a `WinSxS` copy), 26 `.mp4` (12.7 MiB: VS Build Tools' Guide
        walkthrough clips), nothing in `C:\Program Files` or `C:\ProgramData`, and no `.wmv`,
        `.avi`, `.webm`, `.mov`, `.m4v`, `.ts` or `.flv` in any of those roots. Copies of six
        went into this harness's own scratch folder, were read there and were removed — nothing
        was opened inside `C:\Windows`, and none of it is library content. Each container's own
        header says what it holds (`tools/codec-id.js` reads Matroska's `CodecID` and the mp4
        sample entry, read-only):

        | file | bytes | header declares | the handler said | cost |
        |---|---|---|---|---|
        | `2Walkthrough_2_2_SlashReferences…mp4` | 1 055 708 B | `isom`, entry `avc1` | **frame 360x207** | 51 ms |
        | `Welcome.Themes.mp4` | 300 592 B | `isom`, entry `avc1` | **frame 360x203** | 288 ms |
        | `Walkthrough_1_1_SignIn.mp4` | 40 583 B | `isom`, entry `avc1` | **frame 360x167** | 259 ms |
        | `SDRSample.mkv` | 1 813 418 B | Matroska, `V_VP9` | **frame 360x203** | 342 ms |
        | `HDRSample.mkv` | 1 764 666 B | Matroska, `V_VP9` | **no frame** | 293 ms |
        | `EdrCalibration.mkv` | 897 810 B | Matroska, `V_VP9` | **no frame** | 137 ms |

        That run printed `rows 11 · no frame 7 · frame 4`: the four frames are the three avc1
        mp4s and `SDRSample.mkv`, the seven no-frame rows are the five synthetic fixtures and
        the other two mkv files. So AVC in an mp4 really does get a tile through this path —
        until now the card had one positive control from 2026-11-25 to stand on — and VP9 in a
        Matroska container gets a tile for one file and not for two. The app's sniffer reported
        all three mkv files as `video/webm`. **Why those two files gave nothing was not
        measured**: this path never reads a codec, nothing here probed HDR or EDR capability, and
        the words `HDR` and `Edr` in those names come from the files' own names, not from a
        measurement. HEVC/H.265, VP8 and AV1 stay **not measured**: this machine has no encoder
        to write them, and the header of every video file the scan found was then read with the
        same tool — **35 files: 26 declare `avc1`, 6 declare `V_VP9`, and 3 are 54-byte stubs
        under `C:\Windows\servicing\LCU` that name no container at all**. So their absence from
        these roots is now measured rather than assumed; it says nothing about another machine,
        and nothing about a file that was never in these four roots.

        **The spill, which the card owns and has not closed.** The handler takes a path, so a
        vault video's decrypted bytes are written to `%TEMP%\goon-ff-<item>.<ext>` before a
        tile can exist — the invariant hole stays open, and closing it needs a handler that
        reads a stream. What is now guaranteed rather than hoped: `video::FrameSource` removes
        the file on every way out (frame found, no frame, error, panic), and
        `the_temp_spill_goes_back_the_way_it_came` pins that the spill holds the bytes it was
        given, stays inside the temp folder, gives no frame for non-video bytes, and is gone
        afterwards. `docs/DEVELOPMENT.md` invariant 42 is the rule this leaves behind.

    57. **Does the suite leave its scratch behind? `tools\scratch-census.js`, and the one guard
        that owns the folder** (#83). Nearly every test makes a folder, and for a long time
        nothing was responsible for removing it: the delete sat at the end of the test body, or
        was written `let _ = remove_dir_all(..)`, so the run cleaned up exactly when nothing went
        wrong — and the run that leaks is the run whose author walked off to fix something.
        Counted on 2026-12-20: **3 188 `goon*` entries**, 1 608 of them vaults from
        `scratch_core`, 596 from the `extract` helper, 510 bookmark folders, 174 from `lib.rs`,
        150 `http` proxies, 43 tags in all. A census taken later the same day with the committed
        tool reads **3 190 entries / 557.7 MiB**; the byte total between the two readings fell by
        ~835 MiB and **the difference has not been attributed to anything** — both measure the
        same folder at different moments, and only the second is reproducible with a tool in the
        repo.

        The fix is a guard, not a sweep. `Scratch` in `lib.rs` owns the folder and removes it on
        every way out of the scope that made it — normal end, early `?`, panic — and the same
        rule is written again in `crates/vault` and `crates/locator`, whose tests cannot reach
        the desktop crate. Two rules it enforces, both learned in this round:

        - **The vault closes before the folder goes.** Windows will not delete a directory that
          still holds an open file, so `holding_vault(&core)` is what makes a vault folder
          removable; deleting first is a guard that fails in silence on exactly the folders that
          matter.
        - **A guard must not die before the thing it guards.** Handing `companion::serve` a guard
          that dropped when `serve` returned deleted a vault the spawned server task was still
          using: every request after the first answered `423`, and the two
          `left == right … 423 / 200` failures were the new code, not the product. Helpers return
          the guard now, so whoever keeps the folder usable is the one holding it.

        Folders are named `<name>-<pid>-<sequence>` because a fixed name (`goon-mods-mtool`,
        `goon-import-test`) is one folder two tests in one process can both be handed. Nothing
        sweeps `%TEMP%` for anything that looks like scratch — that deletes a concurrent run's
        work. Where a sweep is allowed it is one test's own prefix, which is what `facts.rs`'s
        scale test does and then asserts empty.

        Measured, in the order the checks ran:

        - `the_scratch_guard_removes_the_folder_it_made` (`lib.rs`) is the guard's own test. With
          no environment set it passes, and `goonflow-guard*` dirs were **0 before the run and 0
          after**: scope exit, an early `?` and a deliberate caught panic each removed its folder.
          The `guard-probe: this panic is on purpose` line in the log is the test working; the
          line under it says `test result: ok`.
        - The same test with `GOON_KEEP_SCRATCH=1` passes too, prints
          `SKIP the gone-assertions: GOON_KEEP_SCRATCH=1 keeps scratch on purpose` and then
          exactly three `kept scratch: …` paths, and the run that made them removed those three
          by name afterwards. `cleanup()` still deletes when a test asks for it, hatch or no
          hatch, and `Drop` only claims a folder is kept when it is really there.
        - One full suite (`tools\run-test.ps1 -tag m101`, exit 0: 164 + 2 + 4 + 154 passed,
          14 ignored, 0 failed) started at 3 189 `goon*` directories / 557.7 MiB and ended at
          3 189: **0 new directories, 0.0 MiB**. That is the card's claim — measured on one run,
          on this box.
        - `node tools\scratch-census.js` is the outside measurement: entries, files, bytes, age
          and a per-family breakdown, skipping reparse points so a junction cannot make the total
          lie. It exits 0 measured / 4 refused and is **deliberately not a gate**: a kept folder,
          a leaked folder and another run's live folder look identical from the outside, so the
          gate lives in the tests.

        What this does not close: `%TEMP%\goon-ff-<item>.<ext>`, a video tile's spilled vault
        bytes on a **shipping** code path (item 56, #74's open invariant hole), and probe scratch,
        which is kept on purpose and prints where it is.

    58. **Does one commit build one exe? `tools\clean-tree-build.ps1`, and what the two exes
        actually say** (#80). The tool exports HEAD with `git archive`, re-hashes every exported
        file against its own blob object, and builds the UI and the workspace in that export with
        its own `CARGO_TARGET_DIR`. Run at two tips, both against the release build of the same
        tip, both exit **1**:

        - tip `b064f37` (against m100): 136 files re-hashed, none differs; the export's
          `npm run build` produced the identical frontend digest `9BE16054…`; the exes differed —
          24 579 584 B / `A265BF6D…` in-tree against 24 580 096 B / `01297B75…` clean, first
          difference at offset 60.
        - tip `fba0477` (against m102, `C945F5D5…`): **6 passed / 1 failed / 0 not measured** —
          138 files re-hashed, none differs; same frontend digest from the export; cargo exit 0;
          the recorded build names its commit; the embedded UI is re-derivable from the commit;
          and the exe is **not** — 24 579 584 B against 24 580 096 B, first difference at
          offset `272`.

        Why, read out of the kept files (`-keep` leaves them; the run that made them removes them
        afterwards): each exe carries 17 025 printable strings of ten characters or more and
        **14 differ**. **13 of them are the same string with a different build folder** — identical
        last 60 bytes, `C:\Source\TheGoonFlow\target\release\build\openssl-sys-…` against
        `%TEMP%\goon-clean-tree-build\target\release\build\openssl-sys-…`, **34 bytes longer each**,
        13 × 34 = 442 B, which is exactly the measured total string growth (1 789 B against
        2 231 B). All thirteen are OpenSSL's: compiled-in `OPENSSLDIR`, `MODULESDIR`, `ENGINESDIR`
        and its own source file names. The needle `C:\Source\TheGoonFlow` hits 13 times in the
        in-tree exe and 0 in the clean one, and the other way round for `goon-clean-tree-build`.
        The **14th** is not a path: it is OpenSSL's `built on:` stamp, a different clock. All 512
        bytes are `.rdata` (virtual 5 071 778 → 5 071 906, raw 5 071 872 → 5 072 384, one
        file-alignment step, every later section shifted with it); `.text` and `SizeOfImage` are
        equal. **How 442 B of string growth becomes 128 B of virtual growth is not measured.** The
        linker's `REPRO` debug entry (type 13, 1 044 B) differs between the two folders
        (`407823A8…` against `9A45E39F…`) and holds no absolute path in either, so the folder
        reaches it by a route this reading cannot see.

        Separating the folder from the clock, same folder and same commit, `lib.rs` touched with no
        content change, `cargo build --release --workspace` exit 0: the two exes are **the same
        length** and differ in **28 bytes in 7 places** — the COFF `TimeDateStamp` at `0x110`
        (`0x6b27f5b8` = 15:35:20Z against `0x6b27f94e` = 15:50:38Z), the `TimeDateStamp` of each of
        the three debug-directory entries (codeview/PDB, type 12, REPRO) at `0x14720e4`,
        `0x1472100`, `0x147211c`, 16 bytes straight after an ASCII `RSDS` signature at `0x1473e50`,
        and 4 bytes inside the `built on:` string at `0x137d170`. `.text`, `SizeOfImage`, the REPRO
        bytes and the 13 path strings did not move. So **the moment moves 28 bytes; the folder
        moves size and content** — a release sha names commit + build folder + moment, and the
        frontend digest is the part re-derivable from the commit alone. Nothing here pins the
        timestamp or the OpenSSL prefix, so no claim of byte-reproducibility is made, and the two
        clean builds of two different tips cannot show that the comparison discriminates between
        commits, because the moment channel differs between any two builds anyway.

    59. **Two windows on one vault: `tools\multiwindow-probe.js`** (#22). The card asks for
        multi-window wiring, per-window view state, and one shared vault/job core — three
        questions about the shipping runtime, none answerable from Rust code alone. Three runs
        were needed, and the first two found bugs the compiler could not see.

        **`open_window` on the main thread wedges the app** (m103). A plain (non-`async`) Tauri
        command runs on the thread that owns the event loop; building a window from inside one
        waits on that loop. Measured: after `open_window`, the next command from the page
        (`list_windows`) got **no answer within 8 s**, the new window's page never left
        `about:blank` (`readyState: complete`, body **0 bytes**), and the app sat there for ten
        minutes with a window nobody could use. Making `open_window`, `list_windows` and
        `close_window` `async` — which is what the house already does for `clip_url` and
        `store_source_image` — is what changed the outcome: the same sequence afterwards opened
        `flow-2` on the second screen and answered every command. Nothing was measured about
        *why* inside Tauri, and nothing is claimed about that.

        **`close_window` reported a number it could not know** (m104). It returned
        `app_windows().len()` after asking for the close, and answered **2** while closing one of
        two windows — the count still holding the window on its way out, one second before the app
        had one. It now answers **how many windows it asked to close** (1) and says so in its doc;
        the caller re-reads `list_windows` for what is open.

        **Two of the failures were the probe's, not the app's** — recorded because both would have
        been posted as app bugs. DevTools keeps **one client per page**: a second connection to a
        page the run already holds neither opens nor fails, it waits, which hung the m103 run with
        the app alive (one connection per target, reused, is the fix). The "is the second page the
        app" question was asked **before any vault existed**, when both pages legitimately show
        the same "Create your vault" screen (#80's family: a check that can only fail). And the
        Win32 helper called `keybd_event(0x4C, UP, 0, …)` — the up-flag in the **scan** argument —
        so it failed to compile and its exception ended the run as "probe failed" with no line for
        the question it never answered; it is now `keybd_event(0x4C, 0, UP, …)`, a helper failure
        is a failed line, and the helper's compile is checkable on its own.

        What the run answered (m105: exe `A651F5FE96F99B608A7D40BBF4BE55331C17CD912178719B30942DC153F5DFA2`,
        24 747 008 B, frontend digest `F47548ED5F5B0B09F65740914B56FF41A2F30033C72242CAF52CC36A234A5B97`;
        three screens on this box — `0,0 1920×1080` primary, `1920,0 1920×1080`, `-1440,179 1440×900`):
        **18 passed / 0 failed / 1 not measured**, exit **4**.

        - one window before — `main`, 1396×899 at `262,74`, visible
        - `open_window` makes a second window — `flow-2` at **`1960,40`**, `placed=true`,
          monitor `{"x":1920,"y":0,"width":1920,"height":1080}`: the round-robin-to-the-next-screen
          branch really lands on screen 2, which is the card's case
        - two windows are two pages — 2 GoonFlow pages, `flow-2` and `main`, both `ready=complete`,
          bodies 181 and 1358 bytes
        - every window carries the same title — `flow-2="Flow" main="Flow"` (the #27 tell)
        - the second page is the app, with its own label — `main` / `flow-2`, both titles "Flow",
          brand "The Goon Flow"
        - both windows answer for one vault core — the same `vaultRoot`, `generation 2`,
          counts `[["game",0],["gallery",2],["post",0]]`
        - a row stored in one window shows in the other — 2 tiles in `flow-2`, both rows made in
          `main`
        - view state is per-window — `main` box `"tag:zzz-no-such-tag"` → 0 tiles while `flow-2`
          box empty → 2 tiles, at the same moment, on the same vault
        - the shell says how many windows there are — the button reads `Window2`
        - `close_window` closes one and the app lives — returned 1, windows 1, pages 1
        - **locking closes the extra window** — that page carried a marker (`window.__mwprobe`)
          before the lock; after it, 1 window and 1 page remain and page 1 shows "🔒 Vault locked".
          This is the `end_vault_session` → `close_extra_windows` path running from the `lock`
          command on the main thread: it does **not** wedge the app
        - **the panic tap hides everything** — 2 visible → **0** (windows 1) → 1 visible on the
          second tap (windows 1): the tap closes the extra window and hides the configured one, and
          the reveal finds the window it is allowed to show even though it no longer has two
        - closing the configured window leaves the other one working — `flow-2`, unlocked, process
          alive
        - **a lock with no configured window reloads the visible one instead of quitting** — the
          marker on that page reads `undefined` afterwards (the document it was set on is gone),
          1 window remains, and it shows "🔒 Vault locked"
        - the panic tap works with no configured window — 1 → 0 → 1 visible
        - a second launch hands off and reveals the surviving window — the second pid exited, the
          first shows 1 window (this is the single-instance callback with no `main` left to find)
        - **closing the last window quits the app** — the pid was gone within 10 s of the last
          close, so no headless process keeps the vault open, the jobs running and the companion
          port listening behind nothing on screen
        - the run leaves no GoonFlow of its own — `tasklist` names none

        **2026-12-21, the way in a person actually takes** (#22 kicked back). The reported path
        opened nothing: running the exe again, and middle-clicking the taskbar icon, only
        **revealed** what was already open — the single-instance callback held no call that builds a
        window, which was #41's fix for a second instance nobody could reach. The reveal half
        stands. The callback now calls the same `open_extra_window` the *Window* button uses when a
        vault is open, on a **worker thread**: building a window inside the callback is the
        event-loop wedge this item measured for `open_window` above, and a worker thread is what an
        `async` command's body gets. With no vault open it stops at the reveal, because a second
        setup box or a second lock screen answers nothing. DEVELOPMENT invariant 22 carries the rule.

        `cargo fmt --all`, `cargo check -p goonflow-desktop --all-targets` and
        `cargo test -p goonflow-desktop --all-targets` exit `0` — **159 passed, 0 failed, 13
        ignored** (`%TEMP%\goon-dev\test22.log`). `cargo clippy -p goonflow-desktop
        --all-targets` exits `0` with **four** lints, in `companion.rs`, `video.rs` and
        `videothumb.rs` — none of them a file this card touches — so DEVELOPMENT §7's "clippy
        reports 0" is **not met at HEAD** and this item does not claim it is.

        The run: exe `91A01C57428B98D8EFD792FEFFCA0B999D03287EBFDF701234A2A920DED06BFF`,
        24 870 912 B, frontend digest `D26A83B30BCADEA4FC91D4B3EE9D7F4E4BFC8BF1F76BAC04908F00FCF6E6B9AD`,
        git tip `3e81585` with a clean tree at build, so that sha names the commit and not only this
        folder (`tools\last-build-summary.txt`, tag `win22b`); the same three-screen box as m105.
        **20 passed / 0 failed / 2 not measured**, exit **4**. The eighteen lines m105 recorded
        passed again — `flow-2` landed on screen 2 at `1960,40` again — and two are new:

        - **a second launch on an unlocked vault opens another window** — the second pid `7708`
          exited, `list_windows` went `flow-2,main` → `flow-2,flow-3,main`, the Win32 count went
          **2 → 3**, and `flow-3` sits at `1960,40` 1396×899, `placed=true`, monitor
          `{"x":1920,"y":0,"width":1920,"height":1080}`: the same next-screen branch the *Window*
          button uses, reached by launching the exe a second time
        - **the window a second launch made is the app on the same vault** — brand "The Goon Flow",
          **2 tiles** (both rows made in `main`), same `vaultRoot`, `generation 2`, and its own box
          empty while `main` still held `"tag:zzz-no-such-tag"`: view state is per-window there too
        - **a second launch with no vault open reveals and adds nothing** — renamed check, second
          pid `13100` exited, one visible window, `list_windows` answers `flow-2` on a locked
          vault. Phase 4b closes the window it made before phase 5 runs, so phases 5-9 measure what
          they always measured

        `tools\close-exit-test.ps1` on that exe: **3 passed / 0 failed / 0 not measured**, exit
        `0` — close exits, the panic tap hides and the process survives, Q3's second launch leaves
        **one** process with its window visible again. Its captured stderr names the branch that
        ran: `second launch: revealed 1 window(s); no vault open here, so none added`. That test has
        no `flow.cfg` beside its copy, so it answers the locked half, not the unlocked one.

        **Not measured, and why.** *An extra window can open a native folder picker*: the dialog is
        a native modal this probe cannot drive. `capabilities/default.json` lists `"flow-*"` beside
        `"main"`, which is a file, not a click — that is the condition, not the measurement.
        *Middle-click on the taskbar icon opens another window*: the taskbar belongs to the Windows
        shell and no probe can press a middle-click. The hand-off it asks for is the second launch
        that was measured, so the app's half of the gesture is in the list above; whether Windows
        was asked, and what it did, was not measured here. Also not measured here: the **cascade**
        placement branch (`+60,+60`) and the `placed: false`
        branch, because this box has three screens and the OS answered every time; and two windows
        sharing one *job queue* under load was not exercised — the run shares the vault core, which
        is the part that holds decrypted bytes.

    60. **One press and a browser: `tools\pairing-probe.js`** (#66). The card asks whether a person can
        pair the browser extension **without typing a port and a token**, and whether that still works
        after the app restarts. Both are questions about the shipping runtime — the offer exists only
        inside a running app, the page is served only by that app, and what answers it is an extension
        in a real browser — and the Rust tests that already cover single-use, expiry and the page's own
        bytes answer neither. Four runs were needed, and the first three found things about the probe
        and one about the app's surroundings rather than about pairing.

        **A vault opened by command leaves the window on its setup screen** (m106, runs 1–2). The first
        two runs created, attached and unlocked a throwaway vault through the page's own
        `create_vault` / `attach_vault` / `unlock` calls, then went looking for the *Pair a browser*
        button and found no tabs at all; the rewrite went looking for a lock screen to type into and
        printed `no passphrase box on screen`. A page-state dump settled it: a page that boots before
        any vault exists shows the **setup** screen (`input#vault-dir`, `input#pw`, `input#pw2`, buttons
        `Create vault` / `Nuke vault`, 1 358 bytes of body); creating, attaching and unlocking from that
        page's own commands leaves the screen **unchanged** for the 6 s it was watched, because the view
        only changes when the app's own code does the thing; and after `location.reload()` the same page
        boots into the **library** — `.shell`, `.tabs` reading `Games 0` / `Media 0` / `Settings`, the
        port pill, `Lock`, 2 609 bytes — because the process is already unlocked and a reload re-reads
        it. There is no lock screen to type into at that point, which is what the earlier runs mistook
        for a missing box. So the run opens the vault by command, reloads, waits for the app's own tabs,
        and every check after that reads a view the app drew itself.

        **A press that opens the system browser can leave the folder the app was started from held**
        (run 3). With the app launched `cwd: <its own scratch>`, after a run that pressed the pairing
        control, removing `%TEMP%\goon-pairing-probe` answered `EPERM` naming **the folder itself** —
        while no process on the box named that folder in its command line, so the stray sweep the probe
        has (which stops only processes that name its own folder) found nobody to stop, six tries bought
        nothing, and every later run would have refused before it asked a single question. **Which
        process held it was not identified.** What was changed is the shape around it: the app is now
        launched with `cwd: %TEMP%`, the throwaway folder is named for the second the run started
        (`goon-pairing-probe-<stamp>`, DEVELOPMENT invariant 43's "name it per call"), and the run ends
        with a check that its own folder is gone — which has passed on every run since. The pointer file
        moved nowhere: `run()` resolves `flow.cfg` from `current_exe()`'s directory, not the cwd.

        **A browser started on a profile folder the probe force-killed does not answer the page**
        (run 4). The second Chromium, opened on the folder the first had been force-killed while holding,
        loaded the new offer page and left it on the first words the app itself writes there — which
        `pair.js` overwrites the instant it runs — while a Chromium on a folder of its own paired within
        seconds on the same restarted app. Which of the three it was (the leftover folder, the killed
        session, or the tab the browser restored) was **not measured**, so the case is a named row in
        the run rather than an answer, and each browser the probe starts now gets its own folder.

        **The devtools half moved into one copy** (`tools\probe-cdp.js`): one client per page target, a
        deadline on every connect and every `Runtime.evaluate`, a GoonFlow page recognised by asking it
        its own window label, and a new `allTargets` that hands back the unfiltered target list so a
        probe can say *"no extension is loaded in that browser"* instead of inferring it from silence —
        and answers `null` when the list did not answer, because an empty list and an unreadable list are
        different facts.

        What the run answered (m106: exe
        `C80F4C53D26EED679DF43986CB29348E8CF71E9FF4FB9F94AD21BA0D1D1FEF35`, 24 835 072 B; the browser was
        EdgeCore `159.0.4402.72` in `--headless=new` with
        `--load-extension=extensions\goonflow-clip`, manifest version `0.1.0`): **20 passed / 0 failed /
        3 not measured**, exit **4** — twice running, same counts both times.

        - nothing is paired before a press — `app_status.companion.paired` is `null`
        - Settings offers one *Pair a browser* button and a tooltip, and the port and token chips for
          the manual route are still on the panel next to it (the run records that the token chip is
          there and how long it is, never the token itself)
        - the minted address is loopback, carries a 32-hex code, holds no token, and Windows took it —
          `http://127.0.0.1:<port>/pair/<code> opened=true system=""`
        - the offer page answers 200 with no token, no code and no script — 653 B, `text/html; charset=utf-8`
        - **looking at the page spends nothing** — a second GET still answered the live page, which is
          what lets a browser prefetch, retry or restore that tab without costing the person a pairing
        - a real browser holding the unpacked extension pairs with **nothing typed** — the app reported
          `paired.version = "0.1.0"`, the manifest's own version, and the page's words went from the
          app's first line to `Paired. You can close this tab and clip from GoonFlow Clip.`
        - the paired label carries when it happened — 1 s old
        - the page never shows the token to the person looking at it — 155 characters of page text,
          token absent; the code is in the address bar, which is where it belongs
        - a spent code never answers again and hands out nothing — `404 {"error":"that pairing offer is gone"}`,
          and a made-up code answers the **same bytes**, so nobody can tell the three apart
        - a used offer shows its page as gone, in words — `h1="This pairing offer is gone"`,
          `pair-state="Not paired: that pairing offer is gone"`
        - the report route needs the token, and writes whatever label it is given — the probe overwrote
          what the extension had said, which is the proof that the label is a human note and not a
          credential
        - the companion answers on the loopback interface only — `http://10.2.0.2:<port>` refused
        - a new start forgets the last browser and mints a new token — `paired` is null, the token is
          32 chars and different, and the token the extension kept is refused — `401`, which is exactly
          why pairing is a press rather than a setting
        - **re-pairing after an app restart is the same press** — paired again as `0.1.0` on the new
          port, page said `Paired. You can close this tab and clip from GoonFlow Clip.`
        - the run leaves no GoonFlow of its own, and removes the throwaway folder it made

        **Not measured, and why.** *The same press pairs a Firefox holding the add-on*: this box has
        Firefox 162 and no way to put an unpacked add-on into a Firefox nobody is clicking —
        `--load-extension` is a Chromium flag and neither geckodriver nor web-ext is installed. What the
        run does know is a file fact (both extension copies carry the same `pair.js` and both manifests
        declare it), and a file fact is not a Firefox run. *What the browser Windows opened showed the
        person*: the app answered that Windows took the address and gave no complaint, but that browser
        is not one the probe started, so it has no handle on its window and cannot read or close its
        tabs — and a full run presses the control three times, so up to three offer pages sit in the
        default browser, each dead a minute after it was minted. *A browser that starts from the profile
        folder the last one left*: seen once, taken out of the run, three candidate causes, none
        measured (above). And the **sixty-second expiry** and the **six-offer ceiling** are Rust facts
        here (`set_age_for_test` ages a code by hand; the mint refuses with `too many pairing offers
        open`) — this run never sat a minute on a live page, and never pressed a seventh time.

    61. **A grid order you type, and the cursor that keeps walking in it** (#90). Measured
        2026-12-21: `cargo fmt --all`, `cargo check --workspace --all-targets` and
        `cargo test --workspace --all-targets` exit `0`, the test run **346 passed, 0 failed,
        15 ignored** (goon-core **181** + 2 ignored, desktop **159** + 13 ignored, vault 4,
        locator 2) in `tools/cargo-test-90sort.log`.
        `cargo clippy --workspace --all-targets` exits `0` after
        `cargo clean -p goon-core -p goonflow-desktop` with **five** lints
        (`tools/cargo-clippy-90sort.log`): four of them appeared on `db.rs` lines this card
        added (two loop-index lints, two needless borrows) and are fixed here, and the five
        that remain are in `companion.rs`, `media.rs`, `video.rs` and `videothumb.rs` — files
        this branch does not modify, so DEVELOPMENT §7's "clippy reports 0" is **not met at
        HEAD** and this item does not claim it is.
        `node node_modules\typescript\bin\tsc --noEmit` in `apps/desktop` exit `0`.
        Seventeen tests are new and one is renamed; the shipped rule is DEVELOPMENT
        invariant 46.
        - The grammar (`query.rs`, 8 new): `a_sort_term_orders_the_grid_and_selects_nothing`
          — the count line keeps its number, because an order selects nothing —
          `sort_terms_are_precedence_left_to_right`,
          `a_sort_without_a_direction_means_the_fields_own`,
          `a_bad_sort_term_says_what_to_type` (an unknown field, `sort:size:sideways`,
          `sort>title`, `-sort:title`, and a media hint that refuses to offer the
          `sort:status` it would then reject), `a_tag_named_sort_is_still_reachable_quoted`
          (`tag:"sort:size"` is still a tag), `a_sort_spec_spells_keys_and_directions_in_order`,
          `the_order_clause_puts_unmeasured_facts_last_and_the_id_last`, and
          `sorting_by_an_unmeasured_fact_reports_the_fact`.
        - The page (`db.rs`, 9 new): `the_grid_order_is_the_generated_sort_clause` and
          `the_default_cursor_is_what_after_clause_builds` pin `db::GRID_ORDER` and
          `db::AFTER_CURSOR` against the generator — byte for byte, and in the same bind
          order — which is what keeps the page statement, and `items_updated_idx`, the one
          #76 measured. `a_page_walk_by_size_visits_every_row_once` walks a fixture whose
          sizes sit on both sides of every page boundary;
          `a_two_key_sort_with_a_tied_first_key_walks_once`;
          `an_unmeasured_fact_sorts_last_in_both_directions`;
          `the_source_key_is_the_alphabetically_first_slug`;
          `a_cursor_from_another_sort_starts_at_page_one`;
          `a_page_selects_one_column_per_sort_key`; and
          `the_media_box_offers_only_the_sorts_it_accepts` — 8 fields on the media box, no
          `sort:status`, 9 on the games box.
        - The wire (`lib.rs`): `the_page_cursor_travels_the_wire_on_the_sort_keys`, renamed
          from `…_on_the_grid_sort_key`, pins `{"sort":…,"keys":[…],"id":…}`; that a byte
          count crosses as a **number** and an unmeasured fact as `null`, because binding a
          size as text would compare across SQLite's storage classes instead of comparing
          sizes; and that a five-row batch sharing one `updated_at` walked in pages of two
          visits every row once, which only the id arm can do.
        - The box, live: `node tools\filter-ui-probe.js` — **51 cases all OK** (9 of them
          about a typed order), and a second run said `report reproduces
          docs/probes/filter-ui-probe.md` byte for byte (930 lines, 30 420 chars). What the
          regenerated report records for a bad sort field is the eight words **this view**
          takes — no `sort:status`, which the same box refuses two keystrokes later.
          `sort:title` over the 903-row vault renders 300 tiles in title order and *Load
          more* takes it to 600 with no tile twice; `sort:title:desc` puts the grid back on
          page 1 rather than appending to a walk whose keys now mean something else;
          `sort:` autocompletes 8 fields on the media grid and 9 on the games grid;
          `sort:tile`, and `sort:status` typed on the media grid, are refused with the words
          to type; `sort:status` on the games grid puts Gamma (`downloaded`), Beta
          (`played`), Alpha (`wishlist`) in that order; and `sort:length` over 903 rows
          nobody timed is still a walk — 300 then 600, none twice, count line still 903 and
          no *not measured yet* row, because the shipped apology fires only when a fact
          query answers **zero**.
        - **What the fixture had to change, and what that measured.** The first sort run said
          two tiles showed twice. Reading the same vault straight through `search_items`
          answered it: every walk held **903 distinct ids** with none repeated, and the three
          fixture pictures were all titled `page-1`, because `batch_title` (`importer.rs:1085`)
          gives a **one-file** import the file's stem — the folder name only arrives with a
          multi-file batch, which is what the probe's comment claimed and the code does not
          do. So the repeat was three items wearing one title, and a title-based check could
          not tell a walk bug from a naming collision. The three stems are distinct now, the
          comment says what the code does, and the report's fixture paragraph with it.
        - What a typed order costs at the design target, measured rather than assumed
          (`tools/filter-scale-20261221a.log`, plaintext SQLite — the floor item 42
          carries). Page 1 with its paired total, then the page alone at depths 2, 5, 10 and
          20 of an 80 000-row media scope, every number a p50 of 21 runs: `sort:title` 30 ms
          then 20 ms flat; `sort:circle sort:title` 32 ms then 21 ms; `sort:updated:asc`
          12 ms then 0-1 ms, the stamp index walked backwards; `sort:size` 327 ms then
          **569 ms flat**; `big_breasts sort:size:asc` 410 ms then 538 ms. The probe's own
          slowest-grid-call line, which #76 recorded at 384 ms for `big_breasts -anal`, now
          names `big_breasts sort:size:asc` at 414 ms. Each walk held **5 700 distinct items
          over 19 pages**, none twice, so the cursor is not what costs: a fact key is a
          correlated subquery per row — `EXPLAIN` says `SCAN items` and
          `USE TEMP B-TREE FOR ORDER BY` — and SQLite will not index a subquery. That is
          about eleven times decision 9's ~50 ms, flat with depth, and it is **#97**, a
          schema question (store the key when the fact is measured) rather than something
          this branch settles by itself.

        **Not measured, and why.** *A typed order inside a locked vault*, and *a partly
        measured library*: the scale numbers are plaintext SQLite — the same floor item 42
        carries — and this vault holds each fact either missing everywhere or present, so a
        half-timed library, where a `sort:length` cursor walks a mix of null and real keys,
        was not built here. *The games grid past page 1 in a typed order*: three fixtures, so
        that case measures the order, not the walk. The *Firefox* half of #66 and the
        **HEVC / VP8 / AV1** codec rows are unchanged from items 60 and 56.


    62. **The query box answers what is typed, and a candidate completes inside the token** (#95).
        Measured 2026-12-21. The card named three complaints and refused to name a cause, so the
        first job was to measure one rather than guess it.
        - **The cause of the silence is measured.** The suggester read the twelve most common tags
          of the current result and filtered **those twelve rows in memory**, so the limit was
          applied before the prefix. `crowded_tag_fixture` puts 17 tags on twenty items — fifteen
          answer 20 each, so they fill any twelve-row pool, while `lactation` and `paizuri` answer 1
          each: the old shape answers neither, the new one answers
          both (`a_rare_tag_answers_its_prefix_though_it_ranks_below_the_pool`), and `sub`,
          `sub:ta`, `-ta`, `-sub`, `-sub:ta` with the minus kept
          (`the_six_prefixes_the_card_names_all_answer`).
        - **The number beside a row is the number Enter prints** (invariant 27), so one read decides
          the filter and the display word together — they cannot be decided apart. No colon typed:
          filter the **fold family** (`t.fold IN (SELECT fold FROM tags WHERE fold LIKE ? OR name
          LIKE ?)`), count every spelling it holds, print `MIN(t.fold)`, so `fem` completes to
          `big_breasts` with the family's count — proved against `count_matches`, not asserted. A
          colon typed: filter the **row** and print the spelling that term selects, so `female:big`
          completes to `female:big_breasts` at its own count and `sub:t` to `sub:tag`, never to the
          bare `tag`. Both arms always bind two `?` so one statement shape serves both.
        - **A colon's number was measured wrong first, and the test said so.** `LIKE` answers
          case-insensitively and the term's `=` does not, so one colon prefix reaches
          `female:big_breasts` and `FEMALE:big_breasts` — two spellings, one fold — while the word
          the box completes to selects one of them. Run against the code as it stood,
          `a_colon_prefix_that_reaches_two_spellings_answers_two_numbers` failed: the row answered
          `FEMALE:big_breasts` with **2** where that term answers **1**. The colon arm groups by the
          spelling now, so the two spellings answer two rows with two honest counts, each proved
          against `count_matches`.
        - **A broad prefix on a dense base was measured, and it hung.** The first scale run of the
          new read cost a **p50 of 497 s for one keystroke** — `fixture_tag_0`, which reaches
          **10 000** of the fixture's 20 012 tag families, typed on top of `big_breasts` (64 092
          matches). The same base costs the old whole-pool read **1 369 ms**, and an empty box costs
          it 4 859 ms.
          So a keystroke now considers at most `SUGGEST_FAMILY_CAP` = **200** families, taken in
          fold order. The cap bounds the **breadth** of the ranking, never the number printed beside
          a row, so invariant 27 is untouched; what it gives up is completeness, and
          `docs/USER-GUIDE.md` now says that out loud instead of the code pretending to it.
          `a_prefix_broader_than_the_family_cap_ranks_only_what_it_considered` pins it: a vault
          spelling 250 families under one prefix answers exactly 200 groups, every printed number is
          proved against `count_matches`, and the most common word — sorted outside those 200 — is
          proved absent and proved real at 5 items. What the cap costs and buys is the cost table
          below, and the worst keystroke it still leaves is named there.
        - **A word two tags spell is one row with no number.** The same fold under two tag types is
          two groups and the term selects both, so neither group's count is what Enter prints: the
          word keeps completing, the number goes away — which is also the unique `each` key the list
          needs (`a_word_two_tags_share_shows_no_number_rather_than_one_of_them`).
        - **A field the vault spells is a candidate of its own.** `sub` with no colon yet typed
          offers `sub:`, count-free, read vault-wide from the `tags` table (`fields_matching_prefix`)
          rather than from the current result, because the row claims only that the vault *spells*
          that field. The box contract that goes with it is what the card asked for: taking a
          `field` row **leaves the token open** — no trailing space — so the value keeps typing
          inside the same word, while every other kind closes it. `tools\query-suggest-check.js` is
          new and runs that arithmetic for real — **23 cases OK**, including `sub` + `sub:` →
          `sub:`, `-sub` + `-sub:` → `-sub:`, `big_breasts sub:ta` + `sub:tag` →
          `big_breasts sub:tag `, and up/down wrapping at both ends.
        - **A comparison is not a word, so the box asks nothing about it.** `size>100mb` names a
          fact and a threshold; its value is a number, a date or a duration, and this app refuses to
          invent those as candidates (invariant 27). Asking anyway costs a read over the whole
          result on every keystroke and can only answer with a sentence nobody asked for, so
          `completable` decides whether there is a word to finish at all. Measured live on both
          grids: under `length>30s` and `size>100mb` the panel prints no rows **and** no
          `nothing starts with …`.
        - **The candidates are a panel, not a second chip row** — the card's third complaint. The
          markup both views had copied is now one component (`components/QuerySuggest.svelte`) and
          the list floats on its own surface off the bottom edge of the box. Measured live on both
          grids: `position: absolute` inside `.query-anchor`, its top **3 px** below the box, the
          applied-chip row moved **0 px** while it was open, and its background `rgb(14, 18, 24)` is
          not the chip's `rgb(29, 34, 44)`. Pixels go to the console; the tracked report carries the
          relations, because pixels move with DPI.
        - **Keyboard, and a press through the browser's own input pipeline.** One `ArrowDown`
          highlights the first row and `ArrowUp` from no highlight lands on the last; `Enter` on the
          field word leaves the box holding `sub:` with the panel closed and the focus still in the
          box; `Enter` on `sub:tag` closes the token and re-runs the grid to the **1 tile** the row
          counted (`sub:tag: 1 of 3 items -> row probe`). The click case is pressed with CDP
          `Input.dispatchMouseEvent`, not `Element.click()` — `click()` skips the focus decision the
          engine makes: the press holds focus in the box, the release completes `paizuri ` and
          re-runs to 1 tile with the chip row reading `paizuri`. Its control is the same press on a
          sidebar spot that cancels nothing: that one does move focus out of the box and the panel
          does close, which is the mechanism a row answers by cancelling its own `mousedown`.
        - **Silence and an answer are different answers.** A prefix nothing starts with prints
          `nothing starts with zzzq`, naming what was typed; `Escape` closes it and does **not**
          print that sentence; the next keystroke brings it back. `filter_suggest` answers
          `{ rows, typing }` (`SuggestAnswer`) for exactly this, because a row list cannot tell
          "no such word" from "not asked".
        - **What a keystroke costs, measured rather than assumed.** The read runs once per
          keystroke, so cost is part of the answer. Every line is p50 / slowest of the runs it
          names, on the 100 000-item fixture (930 162 tag links, 20 012 tag words) in plaintext
          SQLite — the floor item 42 carries. Shipped shape: `tools/filter-scale-20261221f.log`;
          the same read **without** the family cap: `tools/filter-scale-20261221e.log`; the re-run
          for **#100**, which times the lone `-` as its own line and prints `EXPLAIN QUERY PLAN` for
          **both** bases instead of only the empty box: `tools/filter-scale-20261221g.log`.

          | typed in the box | on top of | families the prefix reaches | families ranked | rows | p50 | slowest |
          | --- | --- | --- | --- | --- | --- | --- |
          | `zzz` | empty box | 0 | 0 | 0 | 2 ms | 2 ms (5 runs) |
          | `fixture_tag_00012` | empty box | 1 | 1 | 1 | 3 ms | 3 ms (5 runs) |
          | `fixture_tag_0000` | empty box | 10 | 10 | 10 | 6 ms | 7 ms (5 runs) |
          | `fixture_tag_0` | empty box | 10 000 | 200 (capped) | 12 | 43 ms | 43 ms (5 runs) |
          | `female:big` | empty box | colon arm: no family cap | — | 1 | 99 ms | 100 ms (5 runs) |
          | `fem` | empty box | 1 | 1 | 1 | 178 ms | 178 ms (5 runs) |
          | `big` | empty box | 1 | 1 | 1 | 177 ms | 180 ms (5 runs) |
          | nothing typed — the pool the old code read every keystroke | empty box | all | — | 12 | 4 859 ms | 4 882 ms (5 runs) |
          | `-` — every candidate on offer (#89), an empty value so no `LIKE` is built | empty box | all | — | 12 | 4 952 ms | 4 968 ms (5 runs) |
          | `zzz` | `big_breasts` | 0 | 0 | 0 | 2 ms | 2 ms (5 runs) |
          | `fixture_tag_00012` | `big_breasts` | 1 | 1 | 1 | 102 ms | 102 ms (5 runs) |
          | `fixture_tag_0000` | `big_breasts` | 10 | 10 | 10 | 546 ms | 551 ms (5 runs) |
          | `fixture_tag_0` | `big_breasts` | 10 000 | 200 (capped) | 12 | 9 897 ms | 9 897 ms (**1 run**) |
          | `female:big` | `big_breasts` | colon arm: no family cap | — | 1 | 413 ms | 413 ms (5 runs) |
          | `fem` | `big_breasts` | 1 | 1 | 1 | 377 ms | 379 ms (5 runs) |
          | `big` | `big_breasts` | 1 | 1 | 1 | 377 ms | 379 ms (5 runs) |
          | nothing typed — the pool the old code read every keystroke | `big_breasts` | all | — | 12 | 1 369 ms | 1 377 ms (5 runs) |
          | `-` — the same statement, no `LIKE`, on the dense base | `big_breasts` | all | — | 12 | 1 336 ms | 1 364 ms (5 runs) |

          Three points on the same dense base, all measured, say a keystroke costs what it counts:
          **10** families 546 ms, **200** families 9 897 ms, uncapped **10 000** families 497 s —
          about 50 ms a family, which is where the cliff is and why the cap sits at 200. That
          50 ms is the **dense base's** rate, not a constant: the same capped read ranks the same
          **200** families in **44 ms** on an empty box, and reaches 10 families in **6 ms** against
          **546 ms** on the dense base — 220× apart at the same cap and the same twelve rows. So the
          cap bounds the **count** a keystroke considers, never the time it spends, which is what
          #100's budget option is about. The pre-cap
          log names its columns p50 and p95 but carries no run-count column, so only its p50 is
          quoted: `fixture_tag_0` on `big_breasts` **497 s**, on an empty box **2 188 ms**, against
          **43 ms** capped.
        - **What the fix saves, and the one case where it costs more.** Both shapes measured on the
          same fixture and both bases, so the comparison is apples to apples. Empty box — the shape
          a person sees first: the old read cost **4 859 ms** for every keystroke whatever was
          typed; the new one costs **177 ms** for a word and **43 ms** for a prefix ten thousand
          families share. Dense base (`big_breasts`, 64 092 matches): the old read cost
          **1 369 ms**; the new one costs **377 ms** for a word and **102 ms** for one exact tag.
          The one case that got **worse** is named, not hidden: a prefix broader than the cap on a
          dense base costs **9.9 s** for one keystroke where the old read cost **1.4 s** on that
          base (`9 731 ms` for its one run in `20261221g.log`, against `9 897 ms` in `20261221f.log`,
          so the shape reproduces between runs). A lone `-`, which asks for every candidate on offer
          (#89), reaches that same statement with **no `LIKE` in it** — the parser makes the token's
          value empty — so it is the pool line above, and it is now timed as its own line instead of
          inferred from it: **4 952 ms** against the pool's **5 027 ms** on an empty box, **1 336 ms**
          against **1 344 ms** on the dense base. What the inference could not see is named rather
          than smoothed over: the dash is **cheaper** on the dense base than on an empty box, and its
          two printed plans are not the same plan — the empty-box line says `SCAN t`, the dense-base
          line drives from `sqlite_autoindex_items_1` and prints no `SCAN t`. The pool read's plan is
          printed for the empty box only, so those are one statement's two shapes, not two
          statements compared, and why the planner picks either is not measured here. Both shapes go
          to one cost card, **#100**, rather than being quietly accepted here; that card quotes
          **4 859 ms** for the dash, which is the pool line's number, so the dash's own timing is now
          in the log. Measured in the probe, not in a live page at 100k items — the probe vault holds
          903 rows.
        - **Gates.** `cargo fmt --all` exit `0`. `cargo test --workspace --all-targets` exit `0` —
          **353 passed, 0 failed, 15 ignored** (goon-core 188 + 2 ignored, desktop 159 + 13 ignored,
          vault 4, locator 2). `cargo test -p goon-core --lib` exit `0` — 188 passed, 0 failed,
          2 ignored. `node tools\query-suggest-check.js` exit `0` — **23 arithmetic cases OK**.
          `tsc --noEmit`, `vite build` and `svelte-check --threshold warning` each exit `0`; getting
          there needed two pre-existing errors cleared first, both `'companion' is possibly 'null'`
          in `SettingsPanel.svelte`, fixed by narrowing once with `{@const}` rather than by loosening
          a check. `cargo build -p goonflow-desktop` exit `0`. `node tools\char-audit.js` —
          **CLEAN, 139 files**. `node tools\probe-guard-check.js` — **6/6 OK**.
          `node tools\filter-ui-probe.js --write-report` exit `0` — **74 cases, 0 problems**, report
          written to `docs/probes/filter-ui-probe.md`. `node tools\plan-refs.js` exit `1` —
          **354 citations: 15 definition-in-range, 16 name-in-range, 114 failed, 209 not measured**,
          the same four counts §1 records; no file under `docs/plan` was edited this round.
          `cargo clippy --workspace --all-targets` exit `0` with **5** warnings, none of them in a
          file this card touched — `media.rs`, `companion.rs`, `video.rs` and `videothumb.rs`, the
          same five the #90 round recorded. Two warnings that *were* on lines this round added (the
          scale probe's two header lines, and the six-prefix table in `db.rs`) were fixed first: a
          named `Candidate` type instead of a tuple written out six times, and header lines that
          print no format arguments. So §7's "clippy reports 0" is **not met at HEAD**, and this item
          does not claim it is.
        **Not measured, and why.** *The old build's click failure is not re-measured*: the card
        reported it, and this round measured only that a real press completes and holds focus
        going forward, so nothing here names why the old one failed. *A live vault where one fold is
        spelled under two tag types*: the dedupe row is measured by the Rust test, not in the page,
        because nothing in the probe vault spells that shape. *The over-count that is left*: a term
        also matches a **fold** equal to the word it types, so a colon-carrying word spelled both as
        a name and as another tag's fold can still read one short — no vault measured here spells
        that, and it is not measured either way. *A field read inside a locked vault*:
        `fields_matching_prefix` scans the `tags` table only, and the scale numbers are plaintext
        SQLite, the floor item 42 carries. *What the cap hides, priced*: a prefix reaching more than
        200 families ranks the first 200 in fold order, and this run did not measure how often a
        real vault's most common word sits outside the first 200 — the Rust test proves the cut
        exists, not how often it bites. *The games grid past three fixtures*, and the *Firefox* half
        of #66 and the **HEVC / VP8 / AV1** codec rows, are unchanged from items 61 and 60.

    63. **A booru post page is a lead the press resolves** (#81). Measured 2026-12-21. Item 54
        recorded that *Store selected* answered a wired booru post page with `page, not a file` and
        sent the user to Re-fetch, a door that stores a picture but records a video's bytes
        nowhere; the card asked for the clip to be storable by the press itself. It is now: the
        press makes **one** read of that site's own metadata api and stores the file the api names.
        `DESIGN.md` D26a is the decision; this item is the measurement.
        - **Where the read lives, and what stayed put.** The resolution is `run_work`'s new
          `Action::Resolve` arm, so the cancellation boundary, the `done/total` denominator and the
          per-site polite lane are the ones the stores already use rather than a second loop with
          its own. `classify_item` still asks a host for **nothing** — it answers
          `Decision::PostPage { site, remote_id }` for a wired page that names an id, and the same
          row-only `page` refusal for everything else. Nothing is scraped, no file host or mirror is
          guessed, and there is no second fetch lane: the url comes from `ingest::booru_api_paths`,
          the builder the metadata readers already use. The unwired hosts (danbooru, safebooru,
          yande.re, konachan, rule34hentai, realbooru, hypnohub, allthefallen) gained **no route**,
          which is a test, not a comment.
        - **Seven new cases and one rename; every row below is what the fixture was *asked*, not
          what the code could ask.** `asked` is the fixture's ordered list.
          | case (`bulkstore::tests`) | asked, in order | what it proves |
          | --- | --- | --- |
          | `a_post_page_press_resolves_through_the_wired_api_and_stores_the_video` | api, file | one api read names a webm, the press stores it: stored 1, video 1, refused 0, one note `no first-frame thumbnail`; the link the api named is recorded as a source; a second press is `already` and asks for **nothing** |
          | `a_post_page_press_stores_a_picture_post_without_a_second_press` | api, file | the picture half, stored by the **same** press through the same `fetch_one` the Sources button uses: stored 1, `full` row, second press `already`, two requests total |
          | `a_wired_e621_page_resolves_through_its_own_reader_shape` | api (`posts/9000008.json`), file | e621 replies in a different shape (`post.file.url`); its own reader path resolves and stores, one read plus one file |
          | `a_deleted_post_refuses_with_the_apis_own_answer_and_records_nothing` | api, api | an empty `posts: []` answers `post not found (deleted?)` and a non-json reply answers `api reply was not json`, each inside the pinned frame with code `page`; one request per page, **no** file fetch, and no source row — a file link enters the vault only when the api named one |
          | `a_booru_post_page_press_asks_the_metadata_api_and_refuses_with_what_it_answers` | `rule34.xxx:443` × 3 | production keeps the `https` api origin (the seam is test-only), so a real press asks **once**, refuses `page` with the api's own failure inside the frame, and stores nothing; Re-fetch's own sentence is unchanged by this card; a second press asks again — the api answer is never cached — and says the same words |
          | `a_post_page_on_a_host_with_no_wired_api_never_leaves_the_vault` | nothing | a danbooru page stays an offline refusal with **zero** requests even with the seam open, and the strip keeps the `nothing to store: of 1 selected…` sentence item 54 pinned |
          | `a_stopped_run_never_asks_the_metadata_api` | nothing | a job cancelled before the run reports stopped, reached 0, no refusal rows — Stop never spends a request on an api read |
          | `ingest::tests::the_api_routes_the_store_button_resolves_with_are_the_readers_own_urls` | — | the resolution's urls are the readers' own strings byte for byte, gelbooru's `pid=` and e621's `posts/<id>.json` included, and the eight unwired boorus plus ehentai / exhentai / f95 stay unwired |
          | `ingest::tests::a_posts_own_file_is_judged_by_its_bytes…ends_as_a_lead` (renamed from `…_ends_as_a_page`) | — | the re-fetch lane is untouched: a picture post still ends `Already`; a video post now answers `PostPage { site: "rule34", remote_id: "9000009" }` instead of a `page` refusal forever |
          | `the_same_post_page_becomes_storeable_when_a_source_names_the_video_file` (kept) | file only | **a file source beats the page lead**, so this item never touches the api: one request, 1 video stored. The door stays load-bearing because the live api is closed (below) |
        - **Three sentences, and which bytes are pinned.**
          | shape | the words | the pin |
          | --- | --- | --- |
          | a wired page whose api read failed | `the source is a post page, not a file — the rule34 metadata api did not name its file (the api's own answer): add the file's own link under Sources, which this button does store` | both halves compared byte for byte, the middle is the reader's own sentence, so the words change when the answer does |
          | a page on a host with no wired api, or a page url naming no post id | `the source is a post page, not a file — this app has no metadata api for that site, or the url names no post id: add the file's own link under Sources, which this button does store` | compared in full |
          | every other page (f95 thread, e-hentai gallery, a fixture page) | unchanged from item 54 | the two cases item 54 pinned still compare the whole sentence |
          What was **deleted** is named, not hidden: `… this app reaches a post page only through
          the site's metadata api: Re-fetch metadata stores the picture when that api answers … A
          video is never stored from a post page: …` — a direction item 54 had already measured
          could not store a clip. The strip line changed with it: a wired page is now `applicable`,
          so it reads `stored 0, skipped 1: 1 refused (page, not a file 1) (1 to store of 1
          selected)`, and `nothing to store: of 1 selected, 0 already in vault, 1 refused (page,
          not a file 1)` remains the shape for the pages with nothing to resolve.
        - **The seam, and what it is not.** `Inner::booru_api_base` is `None` in every real run; a
          test sets it so the api read lands on a plain-HTTP origin the loopback proxy can answer,
          because an `https` api target reaches a plain HTTP proxy only as a `CONNECT` tunnel. That
          is why the resolution is finally measured offline and why the same case still measures
          what a real press looks like when the api cannot be reached. One test process had to be
          killed on the way here: the first draft of the picture case held the vault mutex across a
          second press and deadlocked, so the run never finished; it was killed by pid (this
          session's own `cargo test` tree, nothing else), the guard is now dropped before the
          second press, and the case passes.
        - **Re-pointed pointers.** Six code pointers in the comments and test docs this card wrote
          were checked against the file and corrected: `ingest.rs:2719` → `2797`
          (`remember_candidates`), `2700` → `2778` (`apply_meta`), `2529` → `2607`
          (`media::put_full_image`), `725-734` → `761-771` and `726-729` → `757-760`
          (`post_from_json`), `lib.rs:2326` → `2899` (`add_source`). The same drift sits on **24**
          further occurrences of ten such numbers in `bulkstore.rs`, `docs/TESTING.md` and
          `docs/DEVELOPMENT.md`; every one was read at the cited line and found wrong, and **none
          was swept** — a repo-wide pointer sweep is what #80 item 2 is waiting on.
        - **Gates.**

          | check | result |
          | --- | --- |
          | `cargo fmt --all` | exit `0` |
          | `cargo test -p goonflow-desktop --lib` | exit `0` — **166 passed, 0 failed, 13 ignored** (159 before this card; +7 cases, 1 rename) |
          | `cargo test --workspace --all-targets` | exit `0` — **360 passed, 0 failed, 15 ignored** (goon-core 188 + 2, desktop 166 + 13, vault 4, locator 2) |
          | `cargo build -p goonflow-desktop` | exit `0` |
          | `cargo clippy --workspace --all-targets` | exit `0` with **5** warnings — the same five items 61 and 62 recorded (`media.rs`, `companion.rs`, `video.rs`, `videothumb.rs` × 2); this card added none. With `-D warnings` the build **fails** on `media.rs:1827`, so §7's "clippy reports 0" is **not met at HEAD** and this item does not claim it |
          | `node tools\char-audit.js` | **CLEAN, 142 files** |
          | `node tools\probe-guard-check.js` | **6/6 OK** |
          | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 16 name-in-range, 114 failed, 209 not measured**, byte-identical to the run before this card (diffed as JSON: nothing newly failed, nothing newly resolved, no citation added); no file under `docs/plan` was edited |
          | `tsc --noEmit`, `vite build`, `svelte-check`, `filter-ui-probe` | **not measured** — `git status` shows four `.rs` files and three docs, so no UI file was touched and the frontend gates were not run |
        - **Not measured, and why.** *A live resolution succeeds*: **not measured**, and it is the
          card's central caveat — rule34 and e621 answer that metadata api `403` with
          `cf-mitigated: challenge` to both client identities this app has (`ingest.rs:605-610`,
          measured 2026-11-14), so a real press on those hosts today refuses, and what the cases
          above prove is the code path against an api that answers. *gelbooru's live answer*: its
          `pid=` route is pinned as a url only, never read live. *Any real host's json shape*: the
          two bodies here are the dapi `posts[]` and e621's `post.file.url` as recorded from
          earlier rounds; no real reply was read this round. *The api read carrying a real cookie*:
          the fixture sends none, so the cookie-gating of the read is inherited from
          `http::client_for` and not measured. *A resolved clip with a real first frame*: the
          fixture webm yields no tile, so the note is measured and the tile after a real resolution
          is not. *A video post whose api answer names a non-video file, or a redirect off-site*:
          no case, and no claim. The **HEVC / VP8 / AV1** rows and the *Firefox* half of #66 are
          unchanged from items 60 and 61.

    64. **A finished run answers in words, and one action closes it** (#88 rework).
        Measured 2026-12-21. The kick-back named two defects on screen: the answer modal
        held *Dismiss* and *Close* — two buttons and nothing on screen said how they
        differed — and a finished run that refused six of nine answered
        `bulk store: done`, with only the toast's border colour saying anything went
        wrong. Both are fixed and measured live, and the round found a third door to the
        same complaint.
        - **What the screen does now.** The modal holds one action, *Close*: closing
          returns the toast to the stack and it still leaves on its own; backdrop and
          Escape close, as with every modal — dismissal was never a choice the user
          needed. A shortened report under a `warn` tone reads `done, with a warning`,
          never a bare `done` (`answerLine` takes the tone through `runAnswer`). A
          finished *Store selected* run answers with its typed counts (`storeAnswerLine`)
          and the report's own sentence leads the detail behind the click; a stopped run
          keeps the `bulk store: stopped` line and the ledger's sentence **byte for byte**
          where the tracked report pins them. Detail lines are deduped where they are
          made (`runAnswer`, and the strip's announce): the modal keys its list by the
          line itself, so the same line twice is a duplicate key, and the render dies with
          the toast hidden and nothing open — that is exactly what this round's case 1
          measured before the dedupe existed (clicking the answer made it vanish and
          opened no modal). And a job **already finished when the session first sees the
          ledger is history, not news**: the backend keeps finished rows, so after a
          reload the strip announced an old finished store run as if it had just ended —
          bare `bulk store: done`, the kick-back's complaint through the reload door, read
          off the screen this round before the fix. `docs/DEVELOPMENT.md` invariant 24
          carries the one-action rule and the words-carry-the-warning rule.
        - **The live measurement.** `bulk-store-probe` gained **case 3**: a fixture fixed
          at three rows — one vaulted by case 1, one still fetchable, one tracked path
          with no file behind it — so every count prints as a digit where the examination
          case prints `N`. Every row is what the screen was read holding; the report is
          tracked at `docs/probes/bulk-store-probe.md`.
          | what the screen said | the reading |
          | --- | --- |
          | the finished refused run's line | `bulk store: 1 stored, 1 refused, 1 already, 1 with a note`, compared byte for byte, clickable for its detail |
          | behind that click | the ledger's own sentence first, then the refused row in the store path's own words (`… a local path that is not a file … — nothing to copy …`) and the stored row's thumbnail note |
          | the answer modal's actions | exactly `Close` — one button, its label is the action |
          | the stack before the next press, after the page reloaded with the finished row still in the ledger | no bulk store answer — re-reading a finished row is not an event |
          Case 1's stopped answer passes every check byte for byte, and `filter-ui-probe`'s
          tracked report changed in exactly one line: the modal's actions read `Close`
          where the record had `Dismiss`, `Close`.
        - **Gates.**

          | check | result |
          | --- | --- |
          | `tsc --noEmit` | exit `0` |
          | `vite build` | exit `0` |
          | `svelte-check --threshold warning` | **0 errors, 0 warnings** |
          | `cargo build -p goonflow-desktop` | exit `0` — the exe re-embeds the new bundle, which the probes insist on |
          | `cargo test --workspace --all-targets` | exit `0` — **360 passed, 0 failed, 15 ignored**, the same totals item 63 recorded; no `.rs` file changed, so this is confirmation, not new coverage |
          | `bulk-store-probe --write-report` | exit `0` — **all cases OK**; 24 checks, five of them case 3's |
          | `bulk-store-probe` (plain) | exit `0` — byte-identical to the tracked report |
          | `filter-ui-probe --write-report`, then plain | both exit `0`; the tracked report's only diff is the `actions:` line, and the plain pass is byte-identical to it |
          | `node tools\char-audit.js` | **CLEAN, 142 files** |
          | `node tools\probe-guard-check.js` | **6/6 OK** |
          | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 16 name-in-range, 114 failed, 209 not measured**, byte-identical to item 63's run; no file under `docs/plan` was edited |
        - **Not measured, and why.** *The operator's six-of-nine itself*: the fixture is
          three rows — the same shape at a smaller scale — and the digits are the
          fixture's, not a sample. *A clip run that finished with a warning*: the clip
          answer path was left untouched and no live case here prints that line. *A
          strip-announced run under a warning*: the strip has no tone signal, and while
          bulk store always answers from its own view, the warn rule for kinds the strip
          does announce is untested. *The collapsed answers behind native file dialogs*
          (bookmarks, imports): not automatable here. The **HEVC / VP8 / AV1** rows and
          the *Firefox* half of #66 are unchanged from items 60 and 61.

    65. **A `sort:` over a fact reads a stored column; the card's three options were measured
        before one was chosen** (#97). Measured 2026-12-21 with
        `GOON_SCALE_ORDERS_ONLY=1 cargo run -p goon-core --release --example filter_scale_probe`
        — the same throwaway 100 k-item plaintext fixture (80 000 rows in the media scope), the same
        machine, the same shipping statements, exit `0`, every number a p50 of 21 reps. Why the gate
        exists: an ungated run of that file does not fit this box's ten-minute foreground ceiling, and
        this round's full run printed through the orders and was cut at the ceiling. The gated run
        prints the worked-example table, the fact-key section and the typed orders, and its own log
        names the sections it never ran.

        - **What the card offered, and what it chose.** Three ways to stop a fact order costing
          ~0.55 s a page: store the resolved key, index over fact-carrying items, or narrow the
          sortable facts. Storing the key won. Indexing was tried, measured, and declined — the
          reading is below, and the rule is `docs/DEVELOPMENT.md` invariant 47. Narrowing was not
          needed: all four fact fields keep their names.
        - **The page, before and after** — the same probe and the same fixture, `docs/plan` card #97's
          own table against this run:

          | typed order | page 1 + its total | page 2 | page 5 | page 10 | page 20 |
          | --- | --- | --- | --- | --- | --- |
          | `sort:size` | 327 → **46 ms** | 569 → **34 ms** | 570 → **34 ms** | 569 → **33 ms** | 568 → **33 ms** |
          | `big_breasts sort:size:asc` | 409 → **182 ms** | 538 → **96 ms** | 539 → **96 ms** | 538 → **95 ms** | 538 → **96 ms** |

          Flat with depth both before and after, as the card found: the cost was producing and sorting
          the match set, not the offset. The card's other finding held too — every walk read 19 pages
          and held **5 700 distinct items**, none twice, in all five orders. And the probe's
          worst-case line gave its seat up: the slowest grid call is `big_breasts -anal` at **382 ms**
          again, the tag negation #76 recorded at 384 ms, not a fact order at 414 ms.
        - **The keys are stored, and they are the same answer the filter gives.** The fixture's seed
          writes only `media.bytes` / `sources.bytes` and never touches a key column, so the columns
          are filled by the v12 triggers: `sort:size`'s first key is non-null on **70 000 of the
          80 000** matches, which is the share the fixture measures. After the upgrade, the rows whose
          stored column disagrees with the definition the `size>`-style filters read — read from
          `query::fact_key` itself, not paraphrased in the probe — number **0**.
        - **What one upgrade costs, and what one measurement costs.** `v11 → v12` over 100 000 items,
          one pass with the triggers created after the backfill: **692 ms** (four columns filled, six
          triggers created) — a floor, because this fixture is plaintext SQLite with `synchronous =
          OFF`; a SQLCipher vault fsyncing pays more, and that half is not measured here. The other
          side is a fact write: one facts batch (200 stored measurements, the job's own `BATCH`) costs
          **29 ms with the triggers keeping the keys and 1 ms with the columns and triggers gone** —
          **0.14 ms a row**, against item 52's tracked 27 s for 7 280 stored rows (about 3.7 ms a row), so
          about four percent of the measurement it is keeping up with. Also a floor with the wrong
          sign: these rows hold an 8-byte stub, so the row rewrite is cheaper here than in a real
          vault, which makes the trigger's share of the write larger here than it is in an app vault.
        - **The index option, measured rather than assumed** (created, `ANALYZE`d so the planner is
          not guessing, printed from `EXPLAIN QUERY PLAN`, timed, dropped again):

          | index over the key | the plan SQLite picked | `sort:size` page 1 + total | under `big_breasts` |
          | --- | --- | --- | --- |
          | none — what the app creates | `SCAN items`, `USE TEMP B-TREE FOR ORDER BY` | **46 ms** | **182 ms** |
          | plain `(fact_bytes)` | `SCAN items`, temp b-tree — the index is not used | 46 ms | 182 ms |
          | partial `(fact_bytes) WHERE fact_bytes IS NOT NULL` | `SCAN items`, temp b-tree — not used | 47 ms | 182 ms |
          | order-shaped `((fact_bytes IS NULL), fact_bytes DESC, id)` | `SCAN items USING INDEX` , no temp b-tree | **13 ms** | 182 ms — plan unchanged |

          So the only index SQLite will use for this order is one written out in the order's own
          shape, it buys an order over the whole view (46 → 13 ms) and nothing at all under a filter,
          and it costs 66 ms to build per 100 k items *plus* maintenance on every fact write on top of
          the trigger cost above — and four keys would need four of them. Declined: the shipping
          order already walks at **33-34 ms** a page, inside decision 9's ~50 ms. Every index in that
          table was dropped again and the run says so; a v12 vault carries no index on the key.
        - **The tests that came with it** (`goon-core`, 7 new: six in `db.rs`, one in
          `query.rs`): `db.rs` —
          `the_fact_key_columns_answer_the_definitions_row_by_row` (every column against its
          definition over the rich fixture, and not by both being NULL: measured rows are required),
          `the_fact_key_columns_follow_every_fact_write` (stored row added, changed, deleted; a
          thumbnail never joins the key; a source added, measured, moved to another item — both sides
          of the move — and removed; a cascading item delete leaves the survivor's keys alone),
          `a_merge_moves_fact_keys_with_the_rows` (the dedupe merge *moves* sources, and the keeper's
          key gains the moved measurement and the dropped item takes nothing),
          `v12_backfills_a_library_measured_before_the_columns_existed` (rewound to v11 with a write
          made while nothing kept the keys, then migrated, then re-run: idempotent, six triggers,
          same answers), `the_media_triggers_guard_on_the_original_media_rule` (the guard is the
          query box's own rule, and a `sources` trigger carries no guard at all),
          `a_fact_order_pages_on_the_column_not_the_definition` (the shipped page names the column in
          its key column and its `ORDER BY`, and the definition appears nowhere in it); `query.rs` —
          `the_original_media_rule_has_one_definition_in_both_spellings` pins the subquery's skip-list
          against the trigger's, and the order-clause test now reads the four column names.
        - **Gates.**

          | check | result |
          | --- | --- |
          | `cargo test -p goon-core --lib` | exit `0` — **195 passed, 0 failed, 2 ignored** (188 before this card, and the 7 more are this card’s) |
          | `cargo check -p goon-core --all-targets` | exit `0` |
          | `cargo test --workspace --all-targets` | exit `0` — **367 passed, 0 failed, 15 ignored** over 7 suites, at this card's commit; item 64 recorded 360, and the 7 more are this card's. The same command at item 66's commit reports 379, and that is #79's tests, not a regression here |
          | `cargo clean -p goon-core -p goonflow-desktop` then `cargo clippy --workspace --all-targets` | exit `0` with **5** warnings, in `media.rs`, `companion.rs`, `video.rs` and `videothumb.rs` ×2 — the same five item 63 recorded, and none in a file this card changed. DEVELOPMENT §7's "clippy reports 0" is **not met at HEAD**, so this item does not claim it |
          | `tsc` / `vite build` / `svelte-check` | **not measured** — no file under `apps\desktop` changed; the card is Rust, schema and docs |
          | scale probe, `GOON_SCALE_ORDERS_ONLY=1` | exit `0`; its log names the eight sections it skipped |
          | scale probe, ungated | **cut at the 600 s foreground ceiling** — exit `143`; it printed the worked examples, the fact-key section and the typed orders, and those readings agree with the gated run within 1 ms. The folder that run left behind is the probe's own and was removed. |
          | `node tools\char-audit.js` | **CLEAN, 142 files** |
          | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**. Item 64 recorded 15/16/114/209: two citations that read *failed* now read *name-in-range*, because the v12 step and the new tests moved the lines those pointers name — the same drift item 80 records, running the other way, and no file under `docs/plan` was edited. |
        - **Not measured, and why.** *The eight sections the gated run skipped* — the index and cursor
          forms, the descending pair, the tag predicate shape, the typed prefix read, paging and the
          delete shift, the cardinality crossover and the shape choice; the probe says this in its own
          log so a partial run cannot read as a full one. *`sort:length`, `sort:width` and
          `sort:source` at scale*: the orders section times the five shapes the dropdown is measured
          with and `size` is the only fact key walked; the other three columns are pinned for
          correctness, not for milliseconds. *Whether an order-shaped index would serve those keys*:
          only the bytes key was tried. *A locked vault*: the fixture is plaintext SQLite with
          `synchronous = OFF`, so the 692 ms upgrade and the 0.14 ms write are floors pointing at a
          cheaper codec, not the numbers a SQLCipher vault shows. *A real library*: the fixture's ids,
          titles and tags are synthetic and its `bytes` are made-up numbers. The **HEVC / VP8 / AV1**
          rows and the *Firefox* half of #66 are unchanged from items 60 and 61.

    66. **Does the app deliver its own video in windows? `tools\webview-range-probe.js`'s app
        cases** (#79). Item 55 measured the player; this item measures the transport the app
        built on the answer, in the shipping exe, in its own scratch folder: a loopback stream
        bound to `127.0.0.1` on a port the OS picked, a 32-hex key per session, three routes
        (`/vault/{id}`, `/disk/{token}`, `/link/{token}`), one 4 MiB window per answer. The
        probe drives a `<video>` element - the type the Viewer uses - through CDP, and reads the
        stream's own stderr lines back. `VERDICT: all cases OK`, exit `0`, measured 2026-12-21:

        | round | what reached the player | what the stream served | the thing that had to be true |
        | --- | --- | --- | --- |
        | **a stored row** (180 s, 2 880 549 B) | `loadedmetadata`, `duration 180`, a jump to 144 s moved `currentTime` to 144 | 2 requests: `206 bytes 0-2880548/2880549`, then `206 bytes 2293760-2880548` - 3 467 338 B of a 2 880 549 B row, every answer inside one window | `media_frame_bytes` returned `data: null` and a `play` url: **the row's bytes no longer travel as one inline copy**, and the url carries no path |
        | **a file that stays on disk** (400 s, 6 400 549 B) | `loadedmetadata`, `duration 400`, a jump to 320 s moved | 2 requests: `206 bytes 0-4194303` (one window, 4 MiB - **the file does not fit in it**), then `206 bytes 5111808-6400548` | the served file is untouched: same 6 400 549 B, same `mtimeMs`, and one file matching `probe-clip2*` in the scratch folder - **no copy was made to play it** |
        | **a video link whose host answers `206`** | same fixture, same two windows, forwarded | 2 requests, the same two windows, forwarded from the mock host with `Accept-Encoding: identity` on every forwarded ask | the grant url carries neither the origin nor the port; the grant exists only because `probe_link` saw a `206` |
        | **a video link whose host ignores `Range`** | refused before any grant | - | `link_play_url` said: `that host ignores range requests (it sent all 6400549 bytes for a 64 KiB ask), so this player cannot seek a file it would have to take whole — store a copy instead`. The byte count in the sentence is what this host sent, not a line written in advance |
        | **Lock** | - | - | `ECONNREFUSED` on the port after Lock, the row hands out no `play` url while locked, and a re-unlock **drew a new key** on a new port; the old url answers nothing |

        The three host cases of item 55 ran in the same process and reproduced their byte counts
        exactly: `bytes=0-` answered `206` and a jump to 144 s asked `bytes=2293760-` for a
        second `206` of 573 KB, 3 466 328 B served in total against a 2 880 044 B fixture, in the
        advertising manner and in the silent one; the `no-range` manner took one `200` of
        2 880 044 B and `currentTime` stayed 0 with `seekable` `[0, 0]`. What moves between runs
        is the buffered wall-clock seconds of that last case — 78.1 s here, 73.7 s in the run
        before it, 65.8 s in item 55 — which is how much arrived while the probe waited, not what
        the server sent.

        **The fixture, and what it is not.** This box has no video encoder, so the clip is written
        from bytes: an `isom` MP4 whose one track is `sowt` PCM at 8 kHz. `goon-core`'s sniffer
        reads the brand as `video/mp4`, so the vault holds a legal video row with no encoder
        involved, and the element is a `<video>` (the probe's own tree check - `stco` lands on
        `mdat`, `stsz` pays for every sample, every box size accounted for - reports `none`).
        The container was chosen by asking the app's own webview what decodes: MP4 with `twos`,
        `sowt` or `raw ` gave `loadedmetadata`, `duration 180` and a seek that moved; MP4 `ipcm`,
        WebM `A_MS/8`, MKV `A_MS/8`, MKV `A_PCM/INT/LIT`, MKV `A_MS/ACM` with a `wfex` header and
        AVI `01wb` all gave `error:4`. That comparison was a one-off script in the scratch folder,
        not a tracked tool; what is tracked is that the container the probe ships decodes in the
        shipping webview on every run.

        **Why no route answers a body whole.** The first full run of this item's probe stopped at
        the disk round: the stream had answered `200 … len=6400549` and the round never finished;
        it was killed after 17 minutes with nothing more on the wire. Two scratch runs then asked
        that answer on purpose, from outside the app, against the same 6 400 549 B file:

        | ask, no `Range` header (a whole-body answer) | outcome |
        | --- | --- |
        | `GET` #1 | `200`, 6 400 549 B in 33 ms |
        | `GET` #2 | cut at 30 000 ms after 458 752 B |
        | `GET` #3 | cut at 30 000 ms after 1 966 080 B |
        | `GET` #4 | `200`, 6 400 549 B in 47 ms |
        | `GET` #5 | cut at 30 000 ms after 1 048 576 B |
        | `HEAD` ×3 | two cut at 20 000 ms with 3 604 480 B and 589 824 B received; one answered `200` with `Content-Length: 6400549` and no body in 26 ms |

        The same file's **windowed** asks answered every time: `bytes=100-199` in 34 ms, and after
        the whole-body answer was removed from the transport, a fresh raw-socket sequence of 9
        asks (100 B, 1 MiB, five 4 MiB windows, a `bytes=0-` open-ended ask, the tail window at
        5 MiB, and a `HEAD`) finished in **24-54 ms each**, every one carrying a `Content-Range`
        that matched the bytes that arrived, every connection closing. So the transport no longer
        has a whole-body answer to make: `clip_whole` turns a plan with no window in it into one
        window from the front on every route, and a `200` with no `Content-Range` is only what it
        says for an empty row or an empty file. Pinned by `no_route_answers_a_body_whole`, and by
        the vault, disk and link tests that used to expect a whole `200`. **The cause of the
        stalls was not measured** - what is measured is that whole-body answers stalled and
        window answers did not, on this box, in this build order.

        Gates:

        | check | result |
        | --- | --- |
        | `node tools\webview-range-probe.js` | exit `0` - `VERDICT: all cases OK`; the four app rounds above, 0 instances left after teardown |
        | `cargo test -p goon-core --lib` | exit `0` - **196 passed, 0 failed, 2 ignored** |
        | `cargo test --workspace --all-targets` | exit `0` - **379 passed, 0 failed, 15 ignored** over 7 suites (177 in the desktop lib, where the stream's tests live) |
        | `cargo clippy --workspace --all-targets` | exit `0` with **4** warnings - `companion.rs`, `video.rs`, `videothumb.rs` ×2, all pre-existing. The `media.rs` one item 65 recorded is gone: its constant assertion became a `const` check, which is what clippy asked for. DEVELOPMENT §7's "clippy reports 0" is **still not met at HEAD**, and this item does not claim it |
        | `tsc --noEmit` / `vite build` / `svelte-check --threshold warning` | exit `0` / `0` / `0` errors and 0 warnings |
        | `node --check tools\webview-range-probe.js` | exit `0` |
        | `node tools\char-audit.js` | **CLEAN, 142 files** |
        | `node tools\plan-refs.js` | exit `1` - **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, the same four numbers item 65 recorded, so nothing this card wrote moved a plan pointer; no file under `docs\plan` was edited |

        **Not measured, and said rather than assumed.** *A real codec*: no H.264, HEVC, VP8, VP9
        or AV1 row was played, because this box cannot encode one - the probe measures byte
        delivery and seeking, not a decoder. *The Viewer component itself*: the probe opens a
        `<video>` element directly, so the component's own state machine was not walked - not its
        note buttons, not the cache readout that now counts stills only, not the grant it drops
        when the cache is wiped under it (Lock, Nuke, panic-hide). *Why a whole-body answer stalls*:
        not measured. *Whether WebView2 keeps any window on disk*: the answers carry
        `Cache-Control: no-store` and `Pragma: no-cache`, which is what this app controls; the
        browser's own cache files were not examined, so the vault's "one directory to shred"
        promise is asserted for the app's writes and **not** for the webview's. *A real remote
        host*: the mock answers `206`, and the live hosts this card could reach answer
        `403` / `cf-mitigated: challenge`, so a link grant against a real site stays **not
        measured** (item 64's rule34/e621 finding is unchanged). *Concurrency*: one player, one
        window at a time; many simultaneous windows, and what a slow reader costs the vault, were
        not measured. *A locked vault mid-round*: Lock and re-unlock were measured before and
        after a round, never during one. *Firefox*: the browser half of #66 is a different card.

    67. **Can the sentence the viewer prints move the thing it is describing?**
        `tools\viewer-layout-probe.js`'s chrome cases (#71). The card reported a Fit percentage that
        moved between presses. Measured in the app's own exe, in the probe's scratch folder, three
        generated PNGs in a throwaway vault. The first two rows are the run **before** the edit; the
        injected round further down reproduces them in the run after it.

        | one 600×400 picture, a 1380×860 window | bar | stage | the bar's line says | what Fit then prints |
        | --- | --- | --- | --- | --- |
        | **before the change**, at 1:1 | 63 px | 755 px | `· Fit would be 181%` | - |
        | **before**, after pressing Fit | **116 px** | **702 px** | `· Fit is enlarging it to fill the window` | **168%** |
        | **after the change**, at 1:1 | 63 px | 755 px | `· Fit would be 181%` | **181%** |
        | **after**, after pressing Fit | 63 px | 755 px | `· Fit is enlarging it to fill the window` | 181% |

        The cause is the second row. The fact line and the button row share one flex bar, and that bar
        was allowed to wrap: a longer sentence made the bar 53 px taller, so the stage became 53 px
        shorter, so Fit - which measures the stage - laid the picture out at a different size. The
        words about the number moved the number. The wide (2400×1600) and tall (1200×3000) frames never
        wrapped, because their sentences are shorter; that is why this read as a small-picture quirk
        rather than as a bar that can move.

        The fix is that the bar is one line and nothing else. It does not wrap; the fact line clips to
        the room it has, with an ellipsis; the buttons keep their own width (`flex: 0 0 auto`), so the
        text yields to them and never the other way round. The clipped sentence is the tooltip, and it
        is the *same string*: `infoLine` in `Viewer.svelte` builds the line once and the markup uses it
        as both text and tooltip, because a line and its tooltip written twice are two sentences that
        can disagree. The card's other question - whether `Fit would be N%` should be computed against
        the box as it would be **with Fit selected** - needed no second computation: with the bar fixed
        both states measure the same box, so the promise is now the button's own number.

        What the probe asserts now, and both widths it asserts it at:

        | check | 1380×860 (the app's default window) | 1100×640 (its own `minWidth`/`minHeight` floor) |
        | --- | --- | --- |
        | the bar has one height across on-open / 1:1 / Fit | 63 px in every state of all three pictures | 63 px in every state |
        | the stage does not move across those states | 755 px throughout | 535 px throughout |
        | what the line says Fit would do is what Fit prints | `Fit would be 181%` → printed `181%` | `Fit would be 126%` → printed `126%` |
        | clipping may cost text, not buttons | nothing clipped: 669 px of text in 669 px | clipped: 741 px of text in 389 px, and the tooltip carries the whole line; buttons at 421…1084 of 1100 px |

        A check that cannot fail proves nothing, so the probe puts the old rule back on purpose - one
        injected `<style>` with `.viewer-bar { flex-wrap: wrap }` - and runs the same round on the small
        picture first. It reproduces the card: bar `116 → 63 → 116 px`, stage `702 → 755 → 702`, the
        line promising `181%` and Fit printing `168%`, and all three chrome notes fire. The style is
        removed before the floor pass. A baseline round that did **not** reproduce would fail the probe
        with a line saying the check was not exercised, rather than blaming the app.

        The probe also prints the stage's *visible* box beside the app's own number and the two differ
        on purpose: at 1:1 on the 2400×1600 frame the probe's frame box read `1338×713` with scrollbars
        up while the app's Fit stayed `45%`, because the app measures the stage's border box - a
        scrollbar is not a smaller window (that is the 2026-11-22 rule, unchanged here).

        | gate | result |
        | --- | --- |
        | `node tools\viewer-layout-probe.js` | exit `0` - `VERDICT: all cases OK`: three picture rounds, the injected old rule, the floor pass; 0 instances left after teardown |
        | `node tools\view-zoom-check.js` | exit `0` - `view-zoom: ALL PASS`. `lib/view-zoom.ts` is untouched by this card: the arithmetic was never the bug |
        | `tsc --noEmit` / `vite build` / `svelte-check --threshold warning` | exit `0` / `0` / 0 errors, 0 warnings |
        | `node --check tools\viewer-layout-probe.js` | exit `0` |
        | `cargo test --workspace --all-targets` | exit `0` - **379 passed, 0 failed, 15 ignored**, item 66's numbers; no Rust changed in this card |
        | `cargo clean -p goon-core -p goonflow-desktop` then `cargo clippy --workspace --all-targets` | exit `0` with the same **4** pre-existing warnings item 66 listed (`companion.rs`, `video.rs`, `videothumb.rs` ×2). §7's "clippy reports 0" is **still not met at HEAD** |
        | `node tools\char-audit.js` | **CLEAN, 143 files** - 142 in item 66's run, and the 143rd is `media_serve.rs`, which `bd7e1e2` made a tracked file |
        | `node tools\plan-refs.js` | exit `1` - **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, item 65's four numbers again, so nothing this card wrote moved a plan pointer; no file under `docs\plan` was edited |

        **Not measured, and said rather than assumed.** *A window narrower than 1100 px*: the app
        refuses to shrink below it, so the bar's behaviour past that floor is not measured. *Manual
        zoom at the floor*: the probe clicks 1:1 and Fit, never − / + there. *Fullscreen*: there the bar
        is absolutely positioned and takes no part in the stage's height - read from `app.css`, not
        measured. *A long item title*: the fixtures import the title `media`, so the title's own clip is
        unexercised. *Another DPI or font*: where the line starts to clip is pixel-dependent and only
        this box was measured. *The filmstrip appearing and disappearing* between a one-frame and a
        three-frame item still changes the stage's height - that is content changing the layout, and
        this card makes no claim against it and measured no stability there. *The user's own material*:
        `tools\viewer-real-media-probe.js` was not run (it needs `GOON_PROBE_CASES` and host cookies),
        so real library items at two window sizes stay not measured, as in item 61.

    68. **Can a running window say which bytes it is?** `tools\build-identity-probe.js` (#99). The
        card came from the operator testing #22: "cannot tell which build was being run", and the
        files agreed — `app_status` answered no version at all, the only version on screen was
        `paired · GoonFlow Clip {version}`, which is the **browser extension's** version, and the
        title bar carries the decoy name. So a report about a window had nothing to point at.

        The three things the card had to decide, and what was decided:

        | the card's question | the answer in the code |
        | --- | --- |
        | where build identity goes | a `build_info` command and one block at the bottom of Settings: a chip, a tooltip, and the same facts as a selectable line. It is not bolted onto `app_status`, which the lock screen and the activity strip poll, because this reads the whole exe |
        | what identity is safe to show | the decoy holds: nothing in the title bar, and the panel never prints the project's name — the chip reads `build 0405787 · sha 36233f73`. A string naming a commit and a hash of bytes is the shape that keeps #27 intact |
        | what a record may claim | it says which question it answered: `dirty 6` is printed beside the commit, so a sha taken from a tree that disagreed with its commit is labelled as naming a folder (#80). The count is `git diff --name-only HEAD`, the same measure `tools\run-release.ps1` records |

        Measured in the app's exe — a byte copy in `%TEMP%\goon-build-identity-probe`, its own
        throwaway vault, its `flow.cfg` and `chrome.cfg` removed first, and the sha computed here in
        node from the bytes that were launched:

        | what the app says about itself | value |
        | --- | --- |
        | sha256 of the running file | `36233f73…87ba3490`, equal to the node hash of the 38,308,864 B copy that was launched |
        | its size | 38,308,864 B, equal to the file's size |
        | commit at build time | `0405787` |
        | tracked files that disagreed with it | 6 (this folder differs by 7 now — one of them was added after the build, and untracked files count for neither) |
        | compiled at | 2026-12-21T20:11:35Z |
        | what Settings prints | chip `build 0405787 · sha 36233f73`, a 280-char tooltip carrying the whole sha, and `sha256 36233f73… · 38308864 B · commit 0405787 · dirty 6 · built 2026-12-21T20:11:35.000Z` as text |
        | the window chrome | `main` titled `Flow` (1396×899), `document.title` `Flow` — no sha, commit or app name anywhere in it |

        The two rounds that make those lines worth anything, both run before the clean round is
        reported:

        | round | what was doctored | result |
        | --- | --- | --- |
        | A | a second file, the same exe with one byte appended, is presented as the subject | 5 notes fired: sha mismatch (`36233f73…` vs `d4bc0677…`), size mismatch (`38308864` vs `38308865`), the chip and tooltip do not carry that sha, and the on-page record is missing it |
        | C | the app's own `set_chrome` set the title to `Flow build 0405787 36233f73` | the decoy note fired on `36233f73`; clearing it returned the title to `Flow` |
        | B | nothing | no notes, `VERDICT: all cases OK`, exit `0`, 0 instances left after teardown |

        A baseline note that does **not** fire stops the run as "a check that cannot fail", and that
        rule earned its keep while this probe was being written. The first draft patched
        `window.__TAURI_INTERNALS__.invoke` inside the page to fake a wrong sha and a leaky title; the
        assignment is silently refused — the probe now prints the descriptor,
        `writable: false, configurable: false` — and the draft reported `all cases OK` from a round
        that had changed nothing. So the baseline swaps the **subject** instead, which is a file with
        real bytes rather than a fabricated number.

        What the probe found on its first green-looking run, and what it changed: the Copy button
        answered its own honest `copy failed — select it by hand`, and **nothing on screen carried the
        full sha** — the tooltip was the only place it existed. The panel now prints the record as a
        selectable line, so the clipboard is a convenience and not the only path. Measured on the same
        button afterwards: a synthetic `.click()` got `copy failed`, and a real pointer event at the
        button's rect (`214,765 63×37` inside a 1380×860 viewport) got `build id copied`. Why the two
        answers differ is not measured here; that the two answers differ is.

        | gate | result |
        | --- | --- |
        | `node tools\build-identity-probe.js` | exit `0` — `VERDICT: all cases OK`: round A (5 notes fired), round C (decoy note fired), clean round (no notes), 0 instances left after teardown |
        | `node --check tools\build-identity-probe.js` | exit `0` |
        | `cargo test -p goonflow-desktop --lib build_identity_tests` | exit `0` — 3 passed: `a_build_can_name_its_own_bytes`, `an_unknown_dirty_count_stays_unknown`, `the_dirty_count_follows_a_real_repository` |
        | `cargo test --workspace --all-targets` | exit `0` — **382 passed, 0 failed, 15 ignored**: item 67's 379 plus these 3 |
        | `cargo clean -p goonflow-desktop` then `cargo clippy --workspace --all-targets` | exit `0` with the same **4** warnings item 66 and item 67 listed (`companion.rs`, `video.rs`, `videothumb.rs` ×2) — no warning from `build.rs`, `gitstamp.rs` or the new tests. §7's "clippy reports 0" is **still not met at HEAD**. Only `goonflow-desktop` was cleaned this time, because only that crate changed |
        | `tsc --noEmit` / `vite build` / `svelte-check --threshold warning` | exit `0` / `0` / 0 errors, 0 warnings |
        | `node tools\char-audit.js` | **CLEAN, 143 files**, plus **CLEAN** on the two new files (`src-tauri\src\gitstamp.rs`, `tools\build-identity-probe.js`) and the rewritten `build.rs` audited by name — they are untracked at audit time, so the bare run cannot see them. Once they are tracked the bare run sees them too: **CLEAN, 145 files** |
        | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, item 65's four numbers unchanged; no file under `docs\plan` was edited |

        **Not measured, and said rather than assumed.** *A shipped exe that printed `dirty 0`*: this
        checkout was dirty at every build in this session, so the clean-tree branch is measured only in
        the real-repository test (a throwaway `%TEMP%\goon-gitstamp-*` repo whose count went 0 → 1 → 1 →
        2 as its files changed) and in `parse_dirty`, never against a built binary. *Which file the app
        hashed*: the copy that was launched and the original are byte-identical, so a matching sha shows
        the answer is true of these bytes, not that the app read this particular path. *A release
        build*: everything above ran against `target/debug/GoonFlow.exe`; the release artifact and
        `tools\run-release.ps1`'s own record were never compared. *Two builds of one commit*: whether
        they hash alike was not measured, and `run-release.ps1` already says they need not, which is why
        commit, count and sha are printed together rather than the sha alone. *A person's hand at the
        keyboard*: the clipboard write was driven by an input event from DevTools, not by a person.
        *A second window's title*: `list_windows` answered one window, so the extra windows #22 opened
        are unmeasured for this rule. *A decoy name that happens to contain the app's name*: the check
        flags any title containing `goon`, the sha or the commit, and only the stock `Flow` and the
        doctored title were exercised — an operator-chosen name that collides was not tried.

    69. **Do the two clip extension trees still ship the same program?** `tools\extension-check.js`
        (#70). `extensions\goonflow-clip` (Chromium, MV3) and
        `extensions\goonflow-clip-firefox` are two folders kept in step by hand, and nothing in the
        build failed when they drifted: the only guard was
        `companion.rs::extension_sends_to_loopback_only_and_its_cookie_hosts_match_the_app`, which
        reads the manifests and the `fetch` lines but never compares the two trees to each other. So a
        fix could land in one browser and silently not the other.

        What the tool counts, measured on the trees as shipped (exit `0`):

        | what is compared | result |
        | --- | --- |
        | files in either tree | 8 names, 7 in both, 1 legitimately one-sided (`README.md`, chromium only); every shared pair either byte-identical or covered by a named delta |
        | byte-identical pairs | `background.js`, `pair.js`, `options.html`, `popup.html`, `icon48.png` |
        | documented deltas that fired | 5 — `manifest.json: background` (service_worker vs scripts), `manifest.json: browser_specific_settings` (gecko id equal, `strict_min_version` 121 vs 109), `popup.js` api shim, `popup.js` api→chrome namespace (1 line), `popup.js` "add-on" vs "extension" wording (1 line) |
        | the contract, both sides | 4 context-menu ids, 5 route names, 6 `fetch` call sites, 5 host grants — equal on both sides |
        | cross-language membership | all 5 routes and all 3 cookie hosts appear in `companion.rs`, which is the only file that knows what the app serves |
        | totals | **50 parity case(s), 5 documented delta(s), 0 failure(s)**, `VERDICT: all cases OK` |

        A parity check that has never failed is worth nothing, so the tool runs its own rounds
        (`--self-check`) against doctored copies it makes in `%TEMP%\goon-ext-check-*` and removes
        afterwards. **8/8 guard cases OK**, exit `0`, and each note names what it saw:

        | the round | what was doctored | what the check said |
        | --- | --- | --- |
        | control | copies of both trees, untouched | clean, as expected |
        | a fix in one tree only | one title string changed in the chromium `background.js` | fired: first difference at `background.js:14`, the two title strings quoted |
        | a context-menu id renamed | `gf-clip-selection` → `gf-clip-select` in the firefox copy | fired: the same line, plus `context-menu ids match` naming both lists |
        | a fetch to a remote host | `fetch("https://example.invalid/x")` appended to the firefox `background.js` | fired: the file delta, plus `the fetch call sites … match: chromium 6 / firefox 7` |
        | a cookie host swapped | `exhentai.org` → `exhentai.example` in the firefox manifest | fired: both host arrays printed, so the grant and the parity note both name it |
        | a route only one tree calls | a `fetch` of `/api/brand-new` added to the chromium `popup.js` | fired: the code line, plus `the routes each tree calls match` |
        | a file in one tree only | `extra.js` added to the firefox copy | fired: `extra.js one-sided: only in firefox, and the allowlist says nobody` |
        | a documented delta taken away | the `api` shim line deleted from the firefox `popup.js`, its `api.cookies` call left behind | fired by refusing to apply the delta: "expected the line … exactly once, found 0" |

        That last round is the rule that keeps an allowlist honest: a documented delta that stops
        happening is reported, so the list cannot quietly grow wider than the two trees.

        Three install sentences did not match the vendor's own documentation, and all three were in
        front of a person trying to load the Firefox copy:

        | the sentence said | what the vendor page says | what the doc says now |
        | --- | --- | --- |
        | Firefox: `about:add-ons` → gear → **Load Temporary Add-on…** (USER-GUIDE) | temporary loading is `about:debugging` → **This Firefox** → **Load Temporary Add-on…**, choosing any file inside the extension; `about:add-ons` only offers *Install Add-on From File*, which wants a signed package | the `about:debugging` route, and why `about:add-ons` is the wrong page |
        | "temporary Firefox add-ons never pick up manifest changes on their own", so remove and re-load (USER-GUIDE, troubleshooting) | **Reload** on the add-on's card re-parses `manifest.json`, so a permission or manifest-key change takes effect | press **Reload**; the restart rule stays, because a temporary add-on is still dropped when Firefox closes |
        | "Chrome/Edge/Firefox show a scarier install prompt" for the `cookies` grant (USER-GUIDE) and "Firefox lists the same two things in its add-on permission prompt" (README) | a temporary install "doesn't fully mimic the behavior of a signed extension" — install-time permission requests are **not displayed** | the Firefox temporary route shows no prompt, so the four grants must be read in `manifest.json`; Chrome, Edge and a signed install do show them |

        The README also now states the other limitation the same page lists: local storage survives a
        temporary add-on's removal and a browser restart. For this extension the only thing kept there
        is the pairing port and token, and the app rotates the token on every start, so what survives is
        refused rather than trusted.

        | gate | result |
        | --- | --- |
        | `node --check tools\extension-check.js` | exit `0` |
        | `node tools\extension-check.js` | exit `0` — 50 parity cases, 5 deltas, 0 failures (the run above) |
        | `node tools\extension-check.js --self-check` | exit `0` — **8/8 guard cases OK**, scratch folder removed afterwards |
        | `cargo test -p goonflow-desktop --lib extension_sends_to_loopback` | exit `0` — `companion::tests::extension_sends_to_loopback_only_and_its_cookie_hosts_match_the_app ... ok`, 1 passed, 0 failed, 192 filtered out: the Rust guard for the host list and the loopback rule, still green beside the new JS one |
        | `cargo test --workspace --all-targets` | **not re-run**: this increment changes no Rust and no frontend code (one JS tool, the README, three sentences in the USER-GUIDE), and the only Rust check that speaks for it is the host test above. HEAD was 382 passed, 0 failed, 15 ignored before this increment |
        | `node tools\char-audit.js` | **CLEAN, 146 files** — measured with the new tool staged, so the bare run counts it; before staging it reported **CLEAN, 145 files** and the tool was audited by name |
        | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, item 65's four numbers unchanged; no file under `docs\plan` was edited |

        **Not measured, and said rather than assumed.** No browser of any kind was run for this card:
        there is no browser on this box, and the app's own exe is the only browser here. So the install
        sentences above are corrected **against Mozilla's own pages** (the temporary-installation page,
        last updated 2026-10-18, and the Chrome-incompatibilities page, last updated 2026-11-27), not
        against a browser someone watched. *Whether a clean Chrome, Edge or Firefox really ends with a
        working clip* — the card's third acceptance bullet — is unmeasured and needs a person. *Whether
        Firefox's `chrome.*` alias returns promises*: the Firefox tree uses `api.*` (its own `browser`
        namespace) in `popup.js` and plain `chrome.*` in `options.js` and `background.js`, Mozilla's page
        calls the namespace and promise difference historical and names Chrome as the late side, and
        nothing here settles whether the shared `background.js` behaves the same in Firefox. *The
        service-worker claim behind the two folders* (`dom.serviceWorkers.enabled=false` on hardened
        profiles) is the README's, not re-measured.

    70. **Does an archive in the library show what is inside it, and does reading one touch the
        disk?** `apps\desktop\src-tauri\src\archive.rs` (#94). The app could already unpack an archive
        beside itself (`extract.rs`, #17), which is what a game's launcher needs and nothing else: an
        art pack in a `.zip` holds a hundred pictures, and the only way to look at one of them was to
        write all hundred out next to the archive. This module reads the container instead of unpacking
        it — its index for the listing, one entry's bytes in memory when a picture is opened, windows of
        one entry for a player that seeks a video — and the editor shows the result in an **Archive
        contents** section that works for a game and for a media item alike.

        The card's two rules are each pinned by a test rather than by review:

        | the rule | where it holds | what the test does |
        | --- | --- | --- |
        | never overwrite a game's own files | the module has **no write path**: it opens the container read-only and never joins an entry name to a folder, so a zip-slip name has nothing to escape *into* | `listing_and_reading_write_no_file_anywhere` takes a census of its scratch folder (`name\tsize`, sorted), lists and reads every entry of an archive holding `../outside.png`, and requires the census back unchanged, with no `outside.png` beside the archive. `a_zip_slip_entry_is_listed_flagged_and_never_written` adds that the entry is still listed, still flagged, and still readable — refusing its bytes would hide what the archive holds |
        | a corrupt entry is reported by name, not skipped | a listing reads only the central directory (`by_index_raw`), which never decompresses, so one bad entry cannot hide the other ninety | `a_corrupt_entry_is_reported_by_name_when_it_is_read` breaks one entry's data and leaves its index intact: both entries are still listed (`problems: 0`, because a listing cannot know a CRC it has not read), the healthy entry still reads, and the broken one answers `"bad.png": the archive could not unpack it (…)` |

        Listing is cheap enough to run whenever the dialog opens, and it is the whole listing:
        `listing_sees_pictures_videos_and_names_the_rest` counts a **120-entry** archive and requires
        all 120 pictures back, so a container that lists only part of itself is caught.

        **Listed is not readable**, and that distinction is what makes a damaged or unreadable archive
        answer something instead of an empty list. Every refusal names its entry:

        | the sentence | when it is said | test |
        | --- | --- | --- |
        | `"art.png" is packed with method 12, which this build cannot decode` | the index's method number has no decoder linked here (`deflate` only), so the entry is listed, named, and the number tells a person which reader would have to be added | `an_unsupported_method_is_named_not_guessed` |
        | `"page.png" is password-protected` | general-purpose bit 0 set; the entry is still listed as a picture and a read repeats the reason | `an_encrypted_entry_is_refused_by_name_not_by_empty_list` |
        | `"../escape.png" names a path outside the archive` | a traversal name, flagged on the listing | `a_zip_slip_entry_is_listed_flagged_and_never_written` |
        | `"empty.png" has no size in the archive's own index` | a streamed zip that recorded no size, where the read ceiling is the only number there is | `a_zero_sized_entry_is_named_and_the_read_cap_is_named` |
        | `no 7z reader in this build — the contents are not listed` | `.7z` / `.cb7`: the container is named, the note says what is missing, no entry is invented. `container_of` maps the extension, and the comic-book spellings are the same containers under another name, so answering "not an archive" for a `.cbz` would be a lie | `a_rar_or_7z_says_what_it_is_instead_of_an_empty_list`, `a_cbz_is_a_zip_and_a_cb7_is_not` |
        | `the rar lists no entries — it may be truncated` | a fake or truncated `.rar`: `open_for_listing` on header garbage answers **zero entries and no error** (measured with the crate before the sentence was written), and an empty list must not read the same as an answer | `a_rar_or_7z_says_what_it_is_instead_of_an_empty_list` |
        | `unreadable zip: …` / `cannot open: …` / `this file is not an archive format this app knows` | an index that will not parse, an archive deleted after the item was added, and a file that is no container at all — three different facts, three sentences | `an_unreadable_index_and_a_missing_file_both_say_so` |
        | `"link.png" is a symlink entry — never followed` | a symlink entry in the index: listed, named, and never followed | **no test** — no archive with a symlink entry was built here (see below) |
        | an entry called `lies.jpg` reads back as `image/png` | a name is a claim and the bytes decide (#46). The listing's mime is labelled as the name's claim; `read_entry` and `head_mime` re-sniff magic | `a_picture_is_named_by_its_bytes_not_its_name` |

        **Windows, because a player seeks.** An entry streams over the same loopback media stream as a
        vault row or a loose file (#79), and the numbers it answers with are the entry's **unpacked**
        size: `an_archive_entry_answers_ranges_over_the_session_stream` puts a 60 000-byte entry inside
        an archive file bigger than the entry, requires `bytes 1000-2047/60000`, requires 416 with
        `bytes */60000` past the *entry* (the file has bytes at that offset and they are not the
        player's bytes), requires the same token again when the same entry is re-granted, and requires
        that an entry the archive does not hold answers `422` with a sentence naming it instead of a 404
        that hides the reason. `an_archive_grant_is_not_a_way_to_read_a_whole_archive` keeps one request
        inside `media::RANGE_CHUNK`, so a token for one entry cannot be made to allocate a container.

        A **stored** entry's window is a positioned read inside the container; a **deflated** entry's
        window is a walk from the start of its stream, because a deflate stream cannot be entered in the
        middle. Both paths return the same bytes — `windows_of_a_deflated_entry_are_the_same_bytes_as_the_whole`
        and `windows_of_a_stored_entry_are_the_bytes_at_that_offset` reassemble the entry from windows and
        compare it with the whole read — and the cost asymmetry is measured, not assumed. It is printed by
        `a_deflated_window_costs_a_walk_and_the_walk_is_measured` (debug test binary, one run, this box)
        and **printed rather than asserted**, because a duration in the assertion list would make a
        slower disk fail the suite for a reason that is not the fact being measured (#49):

        | what was measured | result |
        | --- | --- |
        | the fixture | a 32 MiB entry, 32 MiB packed — an incompressible body, because a video is already compressed and deflate buys it nothing; pricing the walk on bytes that squash 100:1 would be a number nobody could use |
        | worst **stored** seek (the last window) | 6 ms |
        | worst **deflated** seek (walks the whole stream) | 111 ms |
        | first deflated window (offset 0) | 0 ms |
        | eight seeks spread over the entry | stored 0 ms, deflated 386 ms |
        | the whole entry, read straight through in eight 4 MiB windows (the transport chunk) | stored 12 ms, deflated 503 ms |

        A 111 ms walk covers 32 MiB, so a walk costs roughly 3.5 ms per MiB here, and it is linear in the
        offset by construction: reaching an offset means reading everything before it. That is where the
        third ceiling comes from, and the three are three different facts:

        | ceiling | value | why this number | test |
        | --- | --- | --- | --- |
        | `MAX_ENTRY_BYTES` — a picture read whole | 96 MiB | `media::MAX_MEDIA_BYTES`: a picture inside an archive is held to the ceiling a picture in the vault is | `a_picture_entry_uses_the_ceilings_the_vault_already_has` |
        | `MAX_DEFLATED_VIDEO_ENTRY_BYTES` | 64 MiB | at ~3.5 ms per MiB a worst seek is a fifth of a second; past this every seek costs more than the window it fetches, so the entry is refused with a sentence pointing at extraction | `a_video_entry_past_a_ceiling_is_refused_by_name_before_anything_is_walked` |
        | `MAX_VIDEO_ENTRY_BYTES` — a stored entry, a positioned read | 512 MiB | `video::STORE_CAP`, and still inside `media::RANGE_ADDRESS_LIMIT`, which is what a window offset can address at all | the same test, plus `the_entry_ceilings_stay_behind_the_addressing_wall` |

        The ceiling tests hand the writer a **declared** size — a central-directory field set by hand
        over tiny data — instead of building a 70 MiB file: the listing and the ceilings read that field,
        so it is the same evidence the shipping path reads, and the number in the refusal is the number
        the archive really declared. The ordering of the three (the walk ceiling bites first, and nothing
        exceeds the addressing wall) is pinned with `const _: () = assert!(…)`, the form
        `media::the_addressing_wall_is_behind_every_ceiling_we_set` already uses: a guard the compiler
        answers cannot be skipped by a test that never ran.

        **The rar half** (operator ruling 2026-12-21: a rar should be readable, so `unrar` 0.5.8 was
        added; the reader is read-only and the licence forbids re-creating the compressor, which this
        module never does). The library is a different shape from `zip`, and every difference below was
        measured against the crate before the branch was written:

        | the measured fact | what it does to the branch | test |
        | --- | --- | --- |
        | **there is no partial read** — one call returns one whole entry | a rar picture is read whole inside the inline ceiling; a rar **video is refused at the listing** with `… cannot seek one; extract the archive to play it`, at any size, because every seek would cost the whole entry. No stream grant is ever minted for a rar video, and `read_window` answers `does not stream windows out of a rar entry` rather than unpacking a body to serve a range | `no_rar_video_gets_a_window_or_a_mime_at_any_size` (a 4 GiB declared entry gets the same sentence as a 17-byte one) |
        | the header exposes its **unpacked size** and no packed size | `packed` stays 0, which is what the zip path already prints when the index does not say; the ceiling is answered from the declared size **before** any unpacking starts, and the byte count answers again after, in case the header lied | `a_handrolled_old_generation_rar_lists_and_reads` refuses a declared-100 MiB entry with `over the 1024 B` while the file holds nothing |
        | listing reads **headers only**, and a mid-listing error is an item of its own | a split archive keeps the part-1 entries it managed and stops with `another volume of this set is not beside it`; an entry that crosses the boundary is named by `… continues in another volume of this rar` | `a_missing_rar_volume_answers_a_note_not_an_empty_list` |
        | a truncated rar answers **zero entries and no error** | the quiet zero gets the `lists no entries — it may be truncated` sentence, so an empty list and an unreadable archive stay different facts | `a_rar_or_7z_says_what_it_is_instead_of_an_empty_list` |
        | an encrypted entry is listed, and reading it answers `MissingPassword` | the refusal is on the listing (`"…" is password-protected`) and repeated at the read, since this build holds no rar password | `a_password_rar_entry_is_named_at_listing_and_at_read` |

        The cost of the only read shape there is, is printed rather than asserted, same rule as the zip
        numbers: `a_whole_rar_entry_is_read_whole_and_the_cost_is_printed` reads a **32 MiB** stored entry
        and printed **27 ms** on this box (debug test binary, one run). That is a whole entry in one
        allocation, so it prices the 96 MiB inline ceiling at roughly the same multiple — about 80 ms for
        a body at the cap — which is why the picture ceiling could stay `media::MAX_MEDIA_BYTES` unchanged
        rather than needing a rar-specific number.

        **Fixtures, and why half of them are vendored.** RAR5 headers are checked with BLAKE2sp and the
        library is read-only, so nothing this repository can synthesise parses as RAR5; the four real
        archives under `apps\desktop\src-tauri\tests\data\rar` (from the `unrar` crate's own published
        `data/`, byte-for-byte, provenance and licence in `PROVENANCE.md` beside them) carry the RAR5
        listing, a Unicode name, a password entry and a missing second volume. Everything else is a
        hand-rolled **old-generation** archive, which the vendored reader does accept — proven by
        `a_handrolled_old_generation_rar_lists_and_reads` listing *and* reading one, not assumed. Building
        those by hand cost three findings, each recorded where the code reads it:

        | finding | the rule |
        | --- | --- |
        | the old-format block CRC is `CRC32` over the block **with the two CRC bytes skipped**, low 16 bits (`rawread.cpp` `GetCRC15`) | with a whole-block rule the entries still list and only the end block answers `BadData@Read (File header damaged)` — which is what the first version of the test builder did |
        | a directory is the **window mask** in the entry's flags (`(Flags & 0x00e0) == 0x00e0`, `arcread.cpp:263`) | neither the 0x10 attribute (which only counts below unpack version 20) nor a flags bit makes the reader call an entry a directory; the first two attempts came back as `other` |
        | `cargo check` **never links**, so a dependency whose C objects need a library the bindings do not name passes every check until something links | `unrar_sys` emits no directive for `advapi32`, and a build of the app failed with 13 unresolved externals (`CryptAcquireContextW` and friends). `#[link(name = "advapi32")] extern "C" {}` at the top of `archive.rs` names it; the finding is in the comment there and the probe is this row |

        | gate | result |
        | --- | --- |
        | `cargo test -p goonflow-desktop --lib archive::` | exit `0` — **30 passed, 0 failed**, 195 filtered out, the 8 new ones being the rar rows above plus the rewritten container-sentence test (`%TEMP%\goon-dev\rartest8.log`) |
        | `tools\run-test.ps1 -tag m94e` (`cargo test --workspace`) | exit `0` — **414 passed, 0 failed, 15 ignored** over 7 suites (`tools\cargo-test-m94e.log`), against the 406 baseline before the branch, so **+8 tests** |
        | `cargo build -p goonflow-desktop` | exit `0`, `Finished` — this is the check that caught the `advapi32` finding, which `cargo check` could not see. The only linker output is the pre-existing openssl PDB noise |
        | `tools\run-clippy.ps1 -tag c94e` | exit `0` — **4 warnings, the same four already on `main`** (`companion.rs:58`, `video.rs:463`, `videothumb.rs:231`/`245`). Nothing new from the rar branch |
        | `npx svelte-check` | **0 errors, 0 warnings** — the webview is untouched: `archive_entry` routes a rar video to the listing's sentence, so no grant is minted there, and the picture path is the same inline-bytes shape zip already used |
        | `node tools\char-audit.js` | **CLEAN, 147 files** — the fixtures are binary, and the audit answers for `PROVENANCE.md` on its own too: **CLEAN, 1 file** |
        | the new rar checks, **shown able to fail** — not injections, the failures this branch really produced while the fixture builder was being written | `a_handrolled_old_generation_rar_lists_and_reads` failed with `notes: ["the listing stops here: the archive disagrees with itself (BadData@Read (File header damaged))"]` until the block-CRC rule was fixed (`%TEMP%\goon-dev\rartest1.log`); the same test failed with `left: (3, 1, 1, 3)` while the directory entry was being spelled wrong (`rartest3.log`, `rartest4.log`); and it failed on `left: ("picture", 16, 0)` against a hand-written `17` (`rartest5.log`) — the third one is the shape of every size claim here, the archive's declared number, not the one a test remembered |


        **The gap that comes with the window, written down.** A whole-entry read checks the index's CRC;
        a positioned window does not, because checking it would mean re-reading the whole entry on every
        seek. `a_stored_window_answers_bytes_even_from_a_corrupt_entry` pins it as it is: the same broken
        entry answers an error to `read_entry` and answers its damaged bytes to `read_window`. A corrupt
        stored video therefore plays garbage instead of failing at the first seek — which is what a
        player gets from the same corrupt file loose on disk.

        **What crosses to the webview.** The listing carries the container's **file name** and has no
        path field at all, and `archive_entry` takes an **archive index** rather than a path, so a page
        can say which entry it wants without ever learning the folder the container lives in (#79's
        rule, inherited rather than restated).
        `the_listing_names_a_file_and_not_the_folder_it_lives_in` checks that on the
        serialised shape, and both halves of it were shown able to fail: with the label pointed at
        `path.display()` it fails on the name assertion with the whole scratch path on the left, and with
        a folder pushed into `notes` it fails on `the folder crossed: {…}`. The second half searches for
        the **escaped** separator, because JSON escapes a Windows `\` and a check that looks for the raw
        path is a check that cannot fail. A *read* that cannot open its container is the one place a full
        path is said out loud ("cannot open \…\box.zip": the why), because that is the answer a
        person needs in order to go and look at the file; the listing's own missing-file note stays
        at `cannot open: the system cannot find the file specified`, which says what happened and names no
        folder.
        `an_archive_number_answers_the_archive_that_number_was_listed_for` pins the address the entry read
        uses: the number answers the very path the listing printed it for, a non-archive source takes no
        number, a number past the end answers `this item has no archive number 2`, a missing item answers
        `item not found`, and a locked vault answers `vault is locked` rather than pretending the file is
        unreadable.
        `contents_for_an_item_answers_per_archive_and_refuses_no_archive` covers the listing's own two
        refusals — an item with no archive source, and an item that does not exist — and
        `archives_in_reads_the_items_own_sources_and_skips_the_rest` keeps source order and de-duplicates
        a path an item carries twice.

        | gate | result |
        | --- | --- |
        | `cargo test -p goonflow-desktop --lib archive:: -- --nocapture` | exit `0` — **22 passed, 0 failed**,
          195 filtered out, including the two `MEASURED` lines above (`%TEMP%\goon-dev\arch20.log`) |
        | the new listing check, run twice on purpose to show it fires | label pointed at `path.display()`: **1
          failed**, `assertion left == right failed: the name labels the row` with the whole scratch path on
          the left (`%TEMP%\goon-dev\leak1.log`); a folder pushed into `notes`: **1 failed**,
          `the folder crossed: {…}` (`%TEMP%\goon-dev\leak2.log`). Both injections were taken back
          out, and the row above is the tree as committed |
        | `cargo test -p goonflow-desktop --lib` (the whole desktop binary) | exit `0` — **203 passed, 0 failed**,
          13 ignored, 1 filtered out — that one is the timing test, left out of that run so it stayed
          short; it is in every other row here |
        | `cargo test -p goonflow-desktop --lib media_serve` | exit `0` — **13 passed, 0 failed**, 204 filtered
          out: the two new ones are the entry answering ranges, and one grant not being a way to read a
          whole archive (`%TEMP%\goon-dev\serve4.log`) |
        | `cargo test --workspace --all-targets` (`tools\run-test.ps1 -tag m94d`) | exit `0` — **406 passed, 0 failed, 15 ignored** over 7 suites (`tools\cargo-test-m94d.log`); the same run at HEAD before this increment printed **382 passed, 0 failed, 15 ignored**, so **+24 tests** |
        | `tools\run-clippy.ps1 -tag c94d`, after `cargo clean -p goon-core -p goonflow-desktop` | exit `0` — **4 warnings, all four already on `main`**: the empty line after a doc comment in `companion.rs`, the constant `assert!` in `video.rs`, and the two in `videothumb.rs`. The first run of this code reported five more and they were **fixed, not allowed**: two fields nothing read (`EntryBytes::name`, a copy of a name the caller already had, and `EntryWindow::offset`, a copy of an offset the caller already had) and three `assert!`s on constants, which are `const _` pins now |
        | `rustfmt --edition 2021 --config skip_children=true apps\desktop\src-tauri\src\archive.rs` | exit `0` |
        | `npm.cmd run build`; `npm.cmd exec --yes svelte-check` | build exit `0`; **0 errors and 0 warnings**. The one a11y warning the new panel raised (`<video>` with no caption track) carries the same `svelte-ignore a11y_media_has_caption` comment `Viewer.svelte` uses, for the same reason: the bytes come off the session stream and there is no caption track to point at |
        | `node tools\char-audit.js`; the same tool pointed at the new file alone | **CLEAN, 147 files**; and
        CLEAN, 1 file for `archive.rs`. The 147th file is this increment's own: the baseline
        before it was 146 — a byte-odd character in a new file would fail the audit, so the
        count going up by one is this file being read, not the audit widening itself |
        | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18
          name-in-range, 112 failed, 209 not measured**. Identical to the baseline before this increment,
          which is what it should be: item 70 cites test names, log file names and measured numbers, and
          no `path:line` claim — every number in it came out of a run printed above, not out of a
          source line someone remembered |

        **Not measured, and said rather than assumed.** *The panel was never opened in a window.*
        `archive_contents` and `archive_entry` are measured at the command and at the stream route; what
        the section looks like on screen is not, because there is no display here and no run of the app's
        own window. *7z stays unread*: this build still has no reader for it, and adopting
        `sevenz-rust` is a separate ruling. *The rar measurements are all on small, known archives*: the
        vendored fixtures are the crate's own few-kilobyte files and the hand-rolled ones are stored
        entries this repository wrote — **no archive from a real library was read here**, so nothing has
        measured a 2 GB multi-volume RAR5 set from a download, or a rar whose **headers** are encrypted
        (the library refuses the whole archive at open, and the sentence it gets has only been run
        against `MissingPassword` and `EOpen`). *A rar with every volume present* is not measured either:
        the fixture set is part 1 alone, so the listing's stop-with-a-note is proven and the full list is
        not. *RAR videos were never tried*: they are refused at the listing, so no run ever asked the
        library whether a seekable read was possible — the refusal follows from the library's shape (no
        partial read), it is not a measurement of what a player would do. *A container whose extension
        disagrees with its bytes* is not exercised: `container_of` answers from the extension, so a zip
        renamed `.rar` is refused as a rar rather than tried as a zip, and nothing here measures which
        answer a person would rather have. *The symlink entry* is a sentence in the code with no archive
        behind it. *The walk numbers* are a debug test binary, an incompressible synthetic fixture, one
        machine, one run; the release build was not measured, and a real `.mp4` inside a real `.zip` has
        its own magic and its own ratio. *The extraction advice in the deflated-video sentence is only a
        button for game items*: `ItemEditor.svelte` loads `extractPlan` and shows **Extract zip…** under
        `if (isGame)`, so a gallery item whose huge deflated clip is refused is told to extract the
        archive while its dialog offers no such button — the command itself works from any item's sources
        whatever the kind, which is why the sentence is not a lie, but the button gap is open work.
        *Whether one 4 MiB window is the right size for a deflated entry* is `media::RANGE_CHUNK`'s
        existing number, untouched here. *A `.zip` that lies about its method* — declared stored, actually
        deflated — is not exercised either: `read_window` branches on the index, and the stored path would
        hand back still-compressed bytes, which is the same trust `zip` itself puts in the central
        directory.

    71. **A fact filter reads the stored column, and only where a maximum can answer the
        question** (#104). `size>100mb`, `length>2m` and `width>1200` used to re-evaluate
        `query::fact_key`'s two-arm `MAX` once per row of the match set — the same definition
        schema v12 already stores in `items.fact_bytes` / `fact_duration_ms` / `fact_width`
        (item 65, #97). Since #104 a `>` or `>=` fact comparison reads that column; every other
        comparison still walks `media` and `sources`. Measured 2026-12-23 with
        `GOON_SCALE_FACT_FILTERS_ONLY=1 cargo run -p goon-core --release --example
        filter_scale_probe` on the same throwaway 100 k-item plaintext fixture (80 000 rows in
        the media scope), the same machine, p50 of 21 reps, exit `0`
        (`%TEMP%\goon-dev\factfilters97.log`; an earlier run of the same section,
        `%TEMP%\goon-dev\factfilters96.log`, agreed to a few ms on every line — the second is
        the tree as committed, the first was before a clippy fix that changed no SQL).

        **The rule, stated once in the code that ships** (`query::fact_pair`). The stored value
        is the `MAX` of exactly the two arms the predicate asks about, so "is any side at or
        above this bound" is the same question twice — the column answers it once per row
        instead of once per query per row. A maximum answers nothing else: `size<100mb` asks
        whether *any* side is under the bound (a 2 GiB side and a 500 MB side match, and the
        stored 2 GiB does not), `size:1gb` asks for an exact side, and a negated `-size>1gb`
        plans the contrary "some side is at most" measurement. `height` and `ratio` have no
        stored column at all, so even their far end walks. `query::fact_pair_walk` is public
        only so the probe can time both spellings out of the shipping code rather than out of a
        paraphrase of it.

        | query | items that answer | paired total — column vs walk | page 1 | page at 20 000 |
        | --- | --- | --- | --- | --- |
        | `size>100mb` | 66 274 | **16 ms** (p95 16) vs 124 ms (p95 126) | 0 ms vs 0 ms | **30 ms** (p95 31) vs 62 ms (p95 63) |
        | `size>=1mb` | 69 965 | **15 ms** (p95 16) vs 119 ms (p95 119) | 0 ms vs 0 ms (p95 1) | **30 ms** (p95 31) vs 60 ms (p95 62) |
        | `width>1200` | 42 867 | **15 ms** (p95 17) vs 138 ms (p95 139) | 0 ms vs 2 ms | **37 ms** vs 96 ms (p95 97) |
        | `length>2m` | 48 268 | **15 ms** (p95 16) vs 151 ms (p95 152) | 1 ms vs 5 ms | **35 ms** (p95 36) vs 92 ms (p95 94) |
        | `size<100mb` | 9 198 | one spelling — 152 ms (p95 154) | 25 ms | 164 ms at 4 599 (p95 166) |
        | `height>800` | 45 450 | one spelling — 137 ms (p95 142) | 1 ms | 90 ms at 20 000 (p95 91) |

        Why three shapes, when the page is the thing the grid runs: a page off the newest-first
        scan stops at 300 rows, so it answers the filter a few hundred times either way and
        prints `0 ms` for both spellings — the shape that hides the difference. The **paired
        total** `search_items` runs beside every page answers it once per row of the library,
        and a **deep page** answers it once per row it skips on the way in; those are where the
        per-row definition was actually paid, and they are the numbers the card was about.
        `EXPLAIN QUERY PLAN` prints the same split: the column's total is `SCAN items` with no
        subquery at all, the walk's is `SCAN items` plus a `CORRELATED SCALAR SUBQUERY` into
        `media_hash_idx` and a second into `sources_item_idx`. The two bottom rows are the cases
        where nothing was chosen — one spelling, so there is nothing to compare — and their cost
        is printed anyway, because "unchanged" without a number beside it reads as an assumption.

        **The two forms have to answer the same items, and that is a row test, not a
        paragraph.** `the_far_end_of_a_fact_pair_answers_the_rows_the_walk_answers` runs both
        spellings over every fact, every comparison and eight bounds on the seeded library and
        asserts the id lists are identical; the probe makes the same comparison at 100 k and
        panics rather than timing two different answers. The seeded library gained a seventh
        item, `i_two_sides`, for exactly this: 1 200 bytes in its vault row and 4 096 on the
        cached link side, no pixels and no duration anywhere. It is the shape a maximum cannot
        answer, and adding it moved one existing expectation — `-size>1gb` now selects it too,
        because *both* of its sides are under 1 GB, which is what "measured, and at most" means.
        The same test prints the pair's asymmetry instead of hiding it: that item answers
        `size>2000` **and** `size<2000`, because each query names a measurement of a side and
        neither claims a size the item as a whole has.

        **Shown able to fail**, four injections, each taken back out afterwards:

        | injection | what fired |
        | --- | --- |
        | `<` allowed to read the column (`fact_pair`'s far-end test widened) | first run, before the new fixture row: `which_fact_filters_read_the_column_and_which_still_walk` — `assertion left == right failed: "size<100mb" planned as items.fact_bytes < ?` — plus `an_unprobed_fact_is_left_to_never_match` (**2 failed**, `%TEMP%\goon-dev\inject104a.log`). After `i_two_sides` existed the same injection also broke the row loop — `bytes < 2000: the column ([Int(2000)]) answered ["i_small"], the walk answered ["i_small", "i_two_sides"]` — and the `-size>1gb` expectation (**4 failed**, `%TEMP%\goon-dev\inject104b.log`). The second run is the one that proves the **row** test, not the shape test, is doing the work |
        | `ORIGINAL_MEDIA` dropped from `query::fact_key` — the definition drift invariant 47 forbids | the v12 trigger changed with it, because it calls the same function: `db::tests::the_fact_key_columns_follow_every_fact_write` failed with `left: Some(9999), right: Some(300)`, and `query::tests::the_column_definition_is_the_pairs_definition` failed with `bytes: a thumb row could fill the stored column: (SELECT MAX(v) FROM (SELECT m.bytes AS v FROM media AS m WHERE m.item_id = items.id UNION ALL …))` (**2 failed**, `%TEMP%\goon-dev\inject104c.log`) |
        | the same drift, against the strengthened tile test | `a_thumbnail_row_never_fills_the_stored_column` failed with `left: Some(5000000000), right: Some(1024)` (**2 failed**, `%TEMP%\goon-dev\inject104d.log`) |
        | a page builder that bound its offset as text instead of as a parameter | not injected: clippy found the other half of it, an `offset` parameter nothing read, and it is gone rather than silenced (`tools\cargo-clippy-c104b.log`) |

        Two older checks were **rewritten, not deleted**, because they asserted a substring that
        moved. `a_fact_never_measures_a_thumbnail` required every fact predicate to contain
        `m.kind IN ('full','video')`; on a column read that guard is no longer in the fragment,
        so the test now follows it to where it lives — the definition, checked as a string in
        `the_column_definition_is_the_pairs_definition` and as rows in
        `a_thumbnail_row_never_fills_the_stored_column`. That row test has two cases: an item
        whose only `media` row is a 5 GB tile stores `NULL` and answers nothing, and an item that
        has an original *and* a tile keeps its own 1 024 when the next facts pass rewrites the
        original — the case a trigger's own `WHEN` guard cannot cover on its own, which is why
        the guard in the definition and the guard in the trigger are both pinned. The
        negated-pair check (`width>1200` / `-width>1200` read the same two places) accepts either
        spelling and says why: the column's definition *is* the two places.

        | gate | result |
        | --- | --- |
        | `cargo test -p goon-core --lib query::` | exit `0` — **82 passed, 0 failed**, 120 filtered out (`%TEMP%\goon-dev\q104e.log`) |
        | `cargo test -p goon-core --lib` | exit `0` — **200 passed, 0 failed**, 2 ignored (`%TEMP%\goon-dev\core104b.log`) |
        | `cargo test --workspace --all-targets` (`tools\run-test.ps1 -tag m104b`) | exit `0` — **418 passed, 0 failed, 15 ignored** over 7 suites (`tools\cargo-test-m104b.log`); the same tree minus this increment printed **414 passed**, so **+4 tests**, all four of them this card's |
        | `GOON_SCALE_FACT_FILTERS_ONLY=1 cargo run -p goon-core --release --example filter_scale_probe` | exit `0`, the table above; the run names in its own log the sections it skipped, because a full run of that file does not fit this box's foreground ceiling |
        | `tools\run-clippy.ps1 -tag c104b` | exit `0` — **4 lint warnings, all four already on `main`** (the empty line after a doc comment in `companion.rs`, the constant `assert!` in `video.rs`, and the two in `videothumb.rs`). The first run of this code printed a fifth, an unused `offset` in the new probe code, and it was **fixed, not allowed**: the depth is a bind, so the builder takes no offset at all (`tools\cargo-clippy-c104a.log` is the run that said so) |
        | `cargo build -p goonflow-desktop` | exit `0` (`tools\cargo-build-m104.log`) — only the pre-existing `LNK4099` PDB noise from `openssl_sys`. The desktop crate did not change in this increment, and it was built after the clippy fix confirmed it |
        | `rustfmt --edition 2021 --config skip_children=true` on both touched files | exit `0`, and `--check` after it prints nothing |
        | `node tools\char-audit.js`; the same tool pointed at `PROVENANCE.md` alone | **CLEAN, 148 files**, and CLEAN, 1 file for `PROVENANCE.md`. The count is one above item 70's 147 and **this increment added no file** (`git status` shows four modified files and nothing added): the extra file is `apps/desktop\src-tauri\tests\data\rar\PROVENANCE.md`, which `221c1f9` added and `git ls-files` tracks, so that row's 147 was a count taken before it existed |
        | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, identical to the baseline. It was **not** identical on the first run: 14/112 had moved to 14/113, because this increment's four-line header edit in `query.rs` pushed `Scope::parse_wire` from line 71 to line 75 and a stale citation in `docs/plan\76-progress.md` was pointing at 71. The pointer was updated to `query.rs:75`, which is the repair, not the number being waved away. Item 71 cites test names, log names and measured numbers and no `path:line` claim |

        **Not measured, and said rather than assumed.** *A locked vault was never timed*: the
        fixture is plaintext SQLite with synthetic facts, so every number above is a floor and
        SQLCipher's per-page cost sits on top of all of them. *A real 100 k-item vault was never
        opened*: the counts in the table (66 274 of 80 000 match `size>100mb`) describe the
        probe's synthetic bytes, not anybody's library. *`height` and `ratio` are still per-row
        walks* — v12 stored no column for them, and giving them one is a migration step under
        invariant 47, not an edit to v12 — so nothing here measures what they would cost after
        one. *No index on the key* was created or used: item 65 measured three index shapes and
        the shipping schema carries none, so the column read above is a column read out of a
        scan. *`<`, `<=` and `=` still pay the walk* — 152 ms for the paired total in this
        fixture — so the card is **half** closed: making a near-end question cheap needs a stored
        **minimum** beside the maximum, which is a migration and a backfill, not a planner
        change. *The page-1 numbers are `0`–`1 ms` read off a 21-rep p50*, so what they say is
        "no change", not "faster". *The tile and two-sided fixtures are hand-written rows*: no
        facts job, no store writer and no dedupe merge ran to produce them, so the trigger
        behaviour they pin is pinned at the SQL level, not at the level of the writers that
        normally call it. *One sentence here has since been overtaken*: this row first read
        "*No index on the key* was created or used … the shipping schema carries none", which was
        true of the schema #104 shipped in and is **not** true of today's — item 72 (schema v13)
        gives every fact order its own index. The numbers in the table above were measured on the
        un-indexed schema and were not re-run after it.

    72. **Every typed fact order gets its own index, in both directions** (#97, schema v13).
        The operator's ruling of 2026-12-23 overruled item 65's decision not to index — *"we
        *should* be indexing"*, and *"search should not be this slow either way"* — so v13
        creates **eight** indexes: `items_fact_bytes_*`, `items_fact_duration_ms_*`,
        `items_fact_width_*`, `items_fact_source_*`, one `_asc_idx` and one `_desc_idx` over each
        key. Each index holds one typed order's own term list, so `sort:size` is
        `((fact_bytes IS NULL), fact_bytes DESC, id)` and not a bare column. The list comes from
        `query::Sort::index_terms`, the same list `Sort::order_clause` joins with `", "`, and
        `db::fact_index_ddl` turns it into DDL, so an index cannot drift from the order it was
        built for and nothing here types a column list by hand.

        **Where the numbers come from.** `GOON_SCALE_FACT_INDEXES_ONLY=1 cargo run -p goon-core
        --release --example filter_scale_probe`, exit `0`, `%TEMP%\goon-dev\factindexes108.log` —
        the same throwaway 100 k-item plaintext fixture as items 65 and 71 (80 000 rows in the
        media scope, `ANALYZE` run at seed), the same machine, p50 of **9 reps**: this section
        reads each order in several index states, so it uses fewer reps than the file's 21 and
        prints the rep count on every line. An earlier run of the same section,
        `%TEMP%\goon-dev\factindexes105.log`, agreed on every line the two runs share. The
        baseline is `init_schema`'s schema with the eight shipped indexes dropped for the
        baseline and put back after, which is why it lands on the same numbers item 65 measured
        before any index existed (51–52 ms, not 15).

        | typed order, page + its paired total | before v13 | with its own index |
        | --- | --- | --- |
        | `sort:size` | 51 ms page 1, 50 ms at page 20 | **15 ms**, and **15 ms at page 20** |
        | `sort:size:asc` | 37 ms, 38 ms at 20 | **16 ms**, **16 ms at 20** |
        | `sort:length` | 52 ms | **15 ms** |
        | `sort:width` | 42 ms | **15 ms** |
        | `sort:source:desc` | 39 ms | **15 ms** |
        | `big_breasts sort:size` | 203 ms, 201 ms at 20 | **201 ms**, **202 ms at 20** — no change, and the reason is below |

        `EXPLAIN QUERY PLAN` prints the same switch: `SCAN items ; USE TEMP B-TREE FOR ORDER BY`
        becomes `SCAN items USING INDEX items_fact_bytes_desc_idx ; no sort step`, and the depth
        column is the point — a page 20 000 rows in no longer re-gathers the match set, so it
        costs the same as page 1.

        **Both directions of every key, because an index answers one direction only — and the
        wrong-direction index is worse than no index.** An index scan reverses *every* term,
        including the unmeasured-last term `(fact_bytes IS NULL)`, so walking `DESC` backwards
        would put the unmeasured rows **first** and answer a different question. SQLite still
        reaches for the wrong-direction index, plans `SCAN items USING INDEX
        items_fact_bytes_desc_idx ; USE TEMP B-TREE FOR LAST 2 TERMS OF ORDER BY`, and pays:

        | state of the index set | `sort:size:asc` | `sort:source:desc` |
        | --- | --- | --- |
        | no fact index at all | 37 ms | 39 ms |
        | only the other direction indexed | **180 ms** | **152 ms** |
        | its own index | 16 ms | 15 ms |

        A four-index set — one per key, the direction `sort:` means by default — would have been
        a **regression** for the four reversed orders: 180 ms against the 37 ms those orders paid
        with nothing indexed at all. That is measured, and it is why the set is eight.

        **Whole table, not a partial index on the grid's own view, and no `ANALYZE` in the step.**
        One facts batch of 200 stored measurements, the way `apps/desktop/src-tauri/src/facts.rs`
        writes them, p50 of 9:

        | index set present | batch p50 | against no index |
        | --- | --- | --- |
        | none | 31 ms | — |
        | whole table, 4 indexes | 41 ms | +10 ms |
        | whole table, 8 indexes | 52 ms | **+21 ms** — +0.11 ms per stored measurement |
        | partial on the media view, 4 | 48 ms | +17 ms |
        | partial on the media view, 8 | 59 ms | +28 ms |
        | dropped again | 30 ms | nothing that shipped changed |

        | question the ruling left open | measured answer |
        | --- | --- |
        | Does the planner need statistics before it will use these? | **No.** With no `sqlite_stat1` row for the index — printed as `items_fact_bytes_desc_idx=NO STAT ROW`, and the probe prints that line rather than asserting it — the plan already names the index and has no sort step, and the read is 15 ms. After an `ANALYZE` (495 ms here) it is the same 15 ms. So the migration runs no `ANALYZE`, and a vault that has statistics for its older indexes and none for a new one — which is every vault that has been opened, since SQLite's automatic `ANALYZE` only runs when `sqlite_stat1` is *empty* — still gets the index |
        | Which shape? | The partial shape was **faster while its statistics were absent** (4 ms: it doubles as a covering index for the paired total) and the same 15 ms once `ANALYZE` had run, while costing more to keep current (+28 ms a batch against +21 ms). The whole-table shape shipped because its read does not depend on whether this vault has ever been analysed |
        | What does one index cost? | 65–90 ms to build at 100 k items, 1 988–2 412 KiB each; **17 216 KiB (16.8 MiB) for all eight**, on a fixture whose database file is ~124 MB |
        | What does the upgrade cost? | **607 ms** v12 → v13 over 100 k items — the eight DDLs and the version stamp in one transaction. Size is `page_count - freelist_count` around one create: a bare page-count delta on a file with a free list reads as noise, because a dropped index's pages are handed to the next one |

        **The indexes are derived state, which is a claim about answers, so it is a row test.**
        Four tests, and each one says something a plan line cannot:

        | test | what it pins |
        | --- | --- |
        | `every_fact_order_has_an_index_in_its_own_shape` | eight indexes exist, one `_asc_idx` and one `_desc_idx` per sortable key, and the text stored in `sqlite_master` **is** the DDL `Sort::index_terms` produced — whitespace-insensitive, and with `IF NOT EXISTS` taken off the expected string, because SQLite does not keep that phrase and the test found so by failing |
        | `a_fact_order_reads_its_index_and_sorts_nothing` | on a 1 000-row library big enough that the planner has a choice, seven typed orders each name their own index and have **no** `TEMP B-TREE` line at all. An index nobody uses is write cost with no read, and this is the check that they are not decoration |
        | `the_fact_indexes_change_nothing_a_reader_sees` | six typed orders over a library with every key shape a reader can meet — a tie the id has to break, an item with no original row, a link-side-only measurement, a game — answer the **same ids in the same order** with the indexes and with all eight dropped, on two separate connections so no cached statement of one run is read as the other |
        | `a_fact_write_moves_an_item_within_the_indexed_order` | a facts write moves an item *inside* the order (4 000 → 40 000 bytes puts it first) and the rows behind it stay in order. Nothing refreshes an index entry by hand: the chain is fact write → trigger → stored column → index entry |

        `v13_adds_the_indexes_to_a_vault_that_predates_them` rewinds a stamped-13 vault to 12 by
        dropping the eight indexes and stamping the version, runs `init_schema`, and asserts the
        eight came back, that a second `init_schema` changes nothing, and that the order answers
        the same ids. The same rewind taught something the plan did not predict, and it is now a
        comment in the v12 test: **a fact column cannot be dropped while its index exists** —
        `ALTER TABLE items DROP COLUMN fact_bytes` answered `error in index
        items_fact_bytes_asc_idx after drop column: no such column: fact_bytes`, so any migration
        that removes or rebuilds a fact column takes its indexes down first, exactly as it drops
        the triggers first.

        **What this does not fix, printed rather than assumed.** A fact order **under a tag** is
        unchanged: 203 → 201 ms for `big_breasts sort:size`, and the plan is
        `SEARCH items USING INDEX sqlite_autoindex_items_1 (id=?) ; USE TEMP B-TREE FOR ORDER BY`
        in both states — the planner drives from the tag postings and sorts what it finds, so an
        index on the sort key is not the thing that half of #97's complaint needs. That half is
        filed as #104's sibling work and stays open.

        **Shown able to fail.** Three injections, each run over the whole `goon-core` lib suite
        and taken back out afterwards:

        | injection | what fired |
        | --- | --- |
        | ship only the direction `sort:` means by default — `fact_index_ddls` returns one DDL per key (`field.default_dir()`) | **3 failed** (`%TEMP%\goon-dev\inject105a.log`): `every_fact_order_has_an_index_in_its_own_shape` — `left: 4, right: 8` against "four sortable facts, two directions each"; `v13_adds_the_indexes_to_a_vault_that_predates_them` — "v13 did not bring every fact-order index back", `left: 4, right: 8`; and `a_fact_order_reads_its_index_and_sorts_nothing` — `sort:size:asc: the plan never names items_fact_bytes_asc_idx`, and the plan it printed is the 180 ms shape: `SCAN items USING INDEX items_fact_bytes_desc_idx` plus `USE TEMP B-TREE FOR LAST 2 TERMS OF ORDER BY` |
        | an index whose column list is **not** the order's term list — `Sort::index_terms` reversed | **2 failed** (`%TEMP%\goon-dev\inject105b.log`): `the_index_terms_are_the_order_terms_unqualified` — `left: ["id", "updated_at DESC"], right: ["updated_at DESC", "id"]`; `a_fact_order_reads_its_index_and_sorts_nothing` — `sort:size: the plan never names items_fact_bytes_desc_idx`, printing `SCAN items … USE TEMP B-TREE FOR ORDER BY`. **What did *not* fail is the finding**: `every_fact_order_has_an_index_in_its_own_shape` passed, because it compares the stored `sqlite_master` text against DDL the same drifted function produced — eight indexes, all of them the wrong shape. The `sqlite_master` comparison cannot catch a term-list drift on its own; the order-equality test and the plan test are what catch it |
        | the fact-key guard that never fires — `fact_keys_media_au`'s `WHEN` widened to `(…) AND 0`, so the trigger exists and does nothing | **2 failed** (`%TEMP%\goon-dev\inject105d.log`): `a_fact_write_moves_an_item_within_the_indexed_order` — "the page still shows the old biggest", `left: "k_big", right: "k_tie_b"`; and the v12 test `the_fact_key_columns_follow_every_fact_write` — `left: Some(100), right: Some(300)`. The index goes stale through the **column**, which is the whole reason nothing here refreshes an index entry by hand |
        | the same guard made a constant `WHEN 0` instead | not measured — it did not compile: `error: multiple unused formatting arguments`, because the string no longer used `{new}` or `{old}` (`%TEMP%\goon-dev\inject105c.log`). The row above is the injection that ran; this one is named so the gap is visible rather than tidy |

        | gate | result |
        | --- | --- |
        | `rustfmt --edition 2021 --config skip_children=true --check`, four touched files | exit `0`, prints nothing |
        | `cargo test -p goon-core --lib`, the tree with every injection taken back out | exit `0` — **207 passed, 0 failed**, 2 ignored (`%TEMP%\goon-dev\core105c.log`). Item 71 left this suite at 200, so **+7**, all seven written for this card: two in `query::` (the column spelling, the index terms) and five in `db::` |
        | `tools\run-test.ps1 -tag m105a` | exit `0` — **425 passed, 0 failed, 15 ignored** over 7 suites (`tools\cargo-test-m105a.log`). The same tree without this increment printed 418, so **+7** — the same seven tests, nothing else moved |
        | `tools\run-clippy.ps1 -tag c105a` | exit `0` — **4 lint warnings, all four already on `main`**: the empty line after a doc comment in `companion.rs`, the constant `assert!` in `video.rs`, and the `div_ceil` and same-item-`Vec`-push in `videothumb.rs` (`tools\cargo-clippy-c105a.log`). None of the four is in a file this increment touched |
        | `cargo build -p goonflow-desktop` | exit `0`, ending `Finished dev profile [unoptimized + debuginfo] target(s) in 21.89s`, no `error` line in 247 233 bytes of output, only the pre-existing `LNK4099` PDB noise from `openssl_sys` (`%TEMP%\goon-dev\build105.log`). Worth naming: the wrapper printed `The input line is too long.` and `The syntax of the command is incorrect.` around that call, so the exit code alone would not have shown whether the build ran — the log is the measurement, and it says it did |
        | `node tools\char-audit.js` | **CLEAN, 148 files** — the same count as item 71, and this increment adds no file |
        | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, identical to the baseline. Item 72 cites test names, log names and measured numbers, and no `path:line` claim |

        **Not measured, and said rather than assumed.** *A locked vault was never timed*: the
        fixture is plaintext SQLite with synthetic facts, so every number above — the 15 ms page,
        the 607 ms upgrade and the +21 ms batch — is a floor with SQLCipher's per-page cost on top
        of it. *A real library was never opened*: 100 k items and 80 000 media rows are the probe's
        own. *Only two of the four reversed orders were measured in the wrong-direction state*
        (`sort:size:asc`, `sort:source:desc`); `sort:length:asc` and `sort:width:asc` ship for the
        same reason and were not timed that way. *The games scope was never timed*: the study reads
        media-scope pages, so "the whole-table shape covers game rows too" is read off a `CREATE
        INDEX` with no `WHERE` clause, not measured. *Whether SQLite ever writes statistics for
        these indexes on a real vault was not measured*: the probe prints `NO STAT ROW` for each
        shipped index on a fixture that was `ANALYZE`d at seed and whose dropped-index rows are
        gone (the count printed before the shipped-set read was `0`), which is what a migrated
        vault looks like but is not the same as a vault that has been used for a year. *The 607 ms
        upgrade is one run of a one-shot step*; the interrupted case is only covered as an
        idempotent re-run over a stamped-12 vault, not as a killed process. *The 16.8 MiB of
        indexes is measured on the probe's fixture*; a real vault's rows are wider (titles, tags,
        source urls), so the same eight indexes will not be 16.8 MiB there. *Nothing measured what
        eight indexes do at a million items* — the fixture stops at 100 k.

    73. **Does every point inside the candidate list take the option it is drawn on, and is the
        list on that option before the button is released** (#95, the half the card carried).
        The card was kicked back on 2026-12-23: *"clicked suggestions still do not complete the
        search in the real app, despite the probe's synthetic press passing. So the gap is between
        `Input.dispatchMouseEvent` and how a real pointer press reaches the panel; reproducing that
        difference is the first step, not re-running the probe that already says OK."* The same
        message carried the UI half with it: *"the dropdown-style suggestion UI … There is no
        separate issue — searched open and closed — so the requirement lives here."*

        **The tool the card asked for.** `tools\real-pointer-press.ps1` makes one press the way a
        hand does: `SetCursorPos`, then `SendInput` down, hold 120 ms, up — through the window
        manager, into the WebView2 window, cursor put back afterwards and the put-back verified.
        It refuses rather than clicking blind: exactly one titled top-level window of that pid,
        that window foreground after `SetForegroundWindow`, and the window `WindowFromPoint` names
        at the aimed point hanging off it (`GetAncestor(GA_ROOT)` — a WebView2 child window's pid
        is the browser process, measured `pid 8500` for an app at `pid 3440`, so a same-pid test
        would refuse every press into a Tauri page). A refusal exits `4`: a machine where the press
        could not be made is not an app result. What it prints, and the DevTools pipe cannot:
        `window_dpi=96 scale=1 page_dpr=1`, `input_struct_bytes=40`, `down_inputs=1 up_inputs=1`,
        `cursor_restored=1311,456 wanted=1311,456`. Its own self-test pressed a Notepad window it
        started (`%TEMP%\goon-dev\press-selftest.js`): `state=measured`, one down and one up, the
        cursor back where it was found, and a point outside every window refused at exit `4`. Its
        resize path (`-ResizeClientH … -ResizeOnly`, then `-RestoreBounds x,y,w,h`) runs through the same
        self-test: asked for 500×260 CSS px it printed the size Windows actually allowed, a move inside
        the resized window re-read the client origin, the put-back verified at exit `0`, and a put-back
        that did not match the window it was handed exited `1` (`%TEMP%\goon-dev\press-selftest2.log`).

        **Shapes 1 to 14, one session** (`tools\suggest-real-press-probe.js`, throwaway vault
        `%TEMP%\goon-suggest-press`, two items tagged `paizuri`, `paizuri_plus` and `lactation` so
        one prefix offers two rows — a list of one cannot show a strip between rows or a second row
        to press — plus twelve more tags on those same items, so another prefix offers a list taller
        than the panel. Three shapes press through the DevTools pipe: what case 20 does, the same
        press after a hover, and `Element.click()` as the control. Twelve press through the operating
        system: row centre, two pixels inside the row's corner, the count beside a row, the strip
        between two rows, a point the browser's own hit test calls dead, the second row, two presses
        at one point inside the double-click time, a point inside the list's own top-left corner, the
        line where the list cuts its last row off, that row again after the list has been scrolled to
        the end, the scrollbar band, and the lowest option a short window still shows in full, in two
        windows — the app's own minimum and one under it. Four press nothing and read: 11 samples every
        CSS point inside the list through `document.elementFromPoint` — the hit test a press uses —
        12 parks the real cursor on a row and asks which row the list is on, 13 reads the list long
        enough to scroll, and 14 reads it inside a window made shorter through the window manager.

        **What the build on `main` did** (exe sha `B9D072FE…`, `%TEMP%\goon-dev\realpress4.log`).
        Every press that reached a row completed — `box "paizuri "`, one chip, one tile — including
        the real ones, which is why case 20 kept saying OK: it aims at the centre of a row and
        never misses. Shape 8, aimed at a point the hit test calls not-an-option, blurred the box,
        closed the list and left `box "pai"`, no chip, **0 tiles**: the card's symptom, reproduced.
        Shape 11 said where it lives — **2 322 of the 13 365 points inside the list (17%) hit
        nothing but the panel**: its own `3.2px` padding, the `1px` gap between rows, and the
        corners its `8px` radius rounds off. The pointer had no choice either: in that trace every
        pointer press names `BUTTON.suggest`, never `BUTTON.suggest.is-active`, while the arrow-key
        path that does set `active` is arithmetic covered by 23 cases in
        `tools\query-suggest-check.js` — a keyboard selection and no pointer one, so a hand could
        not see which word its click would take before releasing it.

        **What changed.** The rows tile the list: no padding of its own, no gap, square row
        corners, so the only thing between two options is each row's own 1 px ring, which belongs
        to the option; `onpointerenter` sets `active`, with touch excluded because a tap
        answers on the press it is already making; and the panel's height is the room the window has
        under the box, `min(16rem, …)`, instead of a fixed `16rem` — shape 14. All three are in
        `apps\desktop\src\app.css` and `apps\desktop\src\components\QuerySuggest.svelte`; the panel's
        place, surface and content are untouched, which is why `docs\probes\filter-ui-probe.md` still
        reproduces byte for byte on the fixed build.

        **The same probe on the fixed build** (exe sha `3555A380…`, exit `0`, no `PROBLEM` and no
        `NOT MEASURED` line — shape 8 reports *nothing to aim at*, because the point it pressed no
        longer exists):

        | read | before, `main` | after |
        | --- | --- | --- |
        | points inside the list that hit no option | **2 322 of 13 365** | **0 of 11 664** |
        | the class under a pointer press | `BUTTON.suggest`, never `.is-active` | `BUTTON.suggest.is-active` |
        | where the list is while the real pointer sits on a row | not measured — that shape was written after the run; the class line above is the evidence from it | `paizuri` → `paizuri`, `paizuri_plus` → `paizuri_plus` |
        | a press on the dead band | `box "pai"`, no chip, 0 tiles, box blurred | nothing to aim at |
        | a press two pixels inside the row's corner, and on its count | completed | completed |
        | two presses at one point | completed; the second lands on the chip row the panel left behind | same |
        | shapes 1, 2, 4 — pipe, pipe after a hover, real OS press | agree | agree |

        **A list long enough to scroll, and a window short enough to cut it** (shapes 13 and 14,
        `%TEMP%\goon-dev\realpress16.log`, exit `0`: no `PROBLEM` line, one `NOT MEASURED` — shape 8
        still has no dead point to aim at). Twelve more tags on those same two items give a prefix
        (`paizuri_`) offering 12 rows in a 254 px box: `scrolls true`, a 10 px scrollbar, 273 px of
        content, 19 px of travel.

        | shape | what the hand did | what came back |
        | --- | --- | --- |
        | 13, read | — | 58 886 points on an option, **0 inside the list on no option**, 2 797 on the scrollbar band, 472 hairline edge, 53 outside the drawn shape, 0 outside the window |
        | 13a | pressed 4 px inside the list's own top-left corner | `paizuri_plus`, one chip, one tile |
        | 13b | pressed the line where the list cuts its last row off | the option the hit test names there, `paizuri_long_11` — the probe's own row arithmetic called that point `paizuri_long_10`, so an edge aim carries no expected word, only the hit test's |
        | 13c | pressed the same place after the list had been scrolled to the end | `paizuri_long_11`, one tile |
        | 13d | pressed the scrollbar band | nothing taken, nothing closed: `pointerdown DIV.query-suggest`, box still `"paizuri_"`, list still open with its 12 rows. The band is the list's own and is the one part of a dropdown that is not an option |
        | 14a | pressed the lowest option a 600 px window shows in full | `paizuri_long_10`, one tile |
        | 14b | pressed the lowest option a 420 px window shows in full | `paizuri_long_08`, one tile |

        **The one defect these two shapes found.** At 420 px of window the list kept its fixed
        `16rem` and hung past the bottom: `list 203..459` in a 420 px window, 3 options drawn where the
        window is not, and **9 087** of the sampled points outside the window it hangs in — measured on
        the build before this increment's clamp (exe sha `3555A380…`, `%TEMP%\goon-dev\realpress14.log`).
        A hand cannot drag the app that far: `minHeight: 640` in
        `apps\desktop\src-tauri\tauri.conf.json` is about 601 px of client under this 39 px frame, and
        the state was reached with `MoveWindow`, which ignores a window's own minimum. A list drawn
        outside the window is still a list drawn outside the window, so the panel now takes the room the
        window has under the box — `min(16rem, …)`, measured from the input's own bottom edge in
        `apps\desktop\src\components\QuerySuggest.svelte`. Measured again at both heights: at 600 px the
        clamp is not binding and `max-height` still computes to 256 px; at 420 px the list is `203..415`
        with **0** points outside the window, still 12 rows, still scrolling.

        **Two errors the probe made in this round, and said so rather than hiding them.** An early
        shape-14 run aimed at "the lowest row wholly inside the window" and pressed `NAV.sidebar`: the
        row was inside the window but outside the list's own box, clipped by its scroll
        (`%TEMP%\goon-dev\realpress15.log`, three `PROBLEM` lines). An aim now has to be shown by the
        list as well as inside the window. That run also counted the three scrolled-out options as
        "drawn past the bottom of the window, so no hand can reach them", which is wrong of a scrollable
        list: a row the list hides is revealable, and 13c presses one after scrolling. One number became
        two — `notShown`, and `outsideWindow` — and only `notShown` with `scrolls false` is a problem.

        | gate | result |
        | --- | --- |
        | `node --check tools\suggest-real-press-probe.js` | exit `0` |
        | `node tools\suggest-real-press-probe.js` | exit `0` — fourteen shapes: twelve real presses through the operating system, three through the DevTools pipe, four reads, no `PROBLEM` line (`%TEMP%\goon-dev\realpress16.log`). The same tool printed four against the build that was on `main` (`realpress4.log`) and three against the build before the height clamp (`realpress14.log`), so every line it now prints green is a line that has printed red |
        | `node tools\filter-ui-probe.js --tracked` | exit `0`, all cases OK, report reproduces `docs\probes\filter-ui-probe.md` byte for byte (1 500 lines, 56 492 chars) (`%TEMP%\goon-dev\filterui108.log`) — worth naming: the panel now carries an inline `max-height`, and the report does not print it, which is why it still matches |
        | `node tools\query-suggest-check.js` | exit `0` — **23 arithmetic cases OK** (`%TEMP%\goon-dev\qs108.log`) |
        | `npm run build` in `apps\desktop` | exit `0`, `built in 1.13s`, `dist` css 17.75 kB, js 174.05 kB |
        | `cargo build -p goonflow-desktop` | exit `0`, `Finished dev profile … in 10.74s` (`%TEMP%\goon-dev\build108.log`) — the exe embeds the bundle, and the probe's freshness guard refuses an exe older than `apps\desktop\src` or `dist`; that guard is what caught an unfinished edit to `QuerySuggest.svelte` and stopped a probe run (`%TEMP%\goon-dev\realpress13.log`) |
        | `node tools\char-audit.js` | **CLEAN, 150 files** — the 148 item 72 recorded, plus the two tools this item adds (`tools\real-pointer-press.ps1`, `tools\suggest-real-press-probe.js`), which the audit only sees once they are in the index (`git ls-files`) |
        | `node tools\plan-refs.js` | exit `1` — **354 citations: 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured**, identical to the baseline |
        | `tools\run-test.ps1 -tag m108` | exit `0` — **425 passed, 0 failed, 15 ignored** over 7 suites (`tools\cargo-test-m108.log`), the same counts item 72 recorded, which is what this increment should print: it touches no Rust file |
        | `node %TEMP%\goon-dev\press-selftest.js` (the press tool against a Notepad window it started) | exit `0` — `state=measured`, one down and one up, cursor back where it found it, a point outside every window refused at exit `4`; and the resize path: asked for 500×260 CSS px it printed what Windows allowed, re-read the client origin after the resize, verified its own put-back, and a put-back that did not match exited `1` (`%TEMP%\goon-dev\press-selftest2.log`) |

        **Shown able to fail.** Run against the build that was on `main` (exe sha `B9D072FE…`), the
        probe printed four `PROBLEM` lines: the dead-band press, the 2 322-point count, and two that
        were the probe being wrong rather than the app — a press on the count `span` *inside* a row
        counted as a press not on a row, and the dead-band press reported a box mismatch on top of
        the press it had already named. Both of those were fixed the same day, so what the probe
        reports now is the app's failure and not its own. The two checks that came after that run —
        the highlight at the press, and the pointer-travel shape — have no before-state of their
        own: the class named in the same trace, `BUTTON.suggest` and never `.is-active`, is what
        they are measured against. Then, on the fixed build, an early run left **10 points** of the
        list's rounded corners still counted inside the padding box: the probe's own analytic corner
        test disagreed with Chromium's border clip by about half a pixel, and the run said so rather
        than hiding it (`%TEMP%\goon-dev\realpress5.log`). The corner test now follows the drawn
        band, and those 10 points are counted as the hairline edge they are.

        **Not measured, and said rather than assumed.** *The operator's own window was never
        measured*: the probe starts its own throwaway exe, and there is no published release to
        compare an installed build against (`gh api …releases` returns zero). *The list was scrolled by
        setting `scrollTop` from the page*, never by a wheel over it or a drag of its band — 13d presses
        the band and does not move it. *The room the list takes under the box was measured at two
        heights, not at the edge of it*: a window so short the box sits against its bottom (the room
        goes to 0) was never measured, and neither was a window resized **while** the list was open,
        which is what the `resize` listener is there for. *A real vault was never opened*: two items and
        fifteen tags. *Every event in every trace reported `pointerType: "mouse"`*: a touch tap and a pen
        were not measured, which is also why `pointerenter` skips `pointerType === "touch"` on read
        rather than on measurement. *The scale was never anything but 1*: `window_dpi=96 scale=1
        page_dpr=1` on this box, so the CSS-to-screen mapping is verified at 1:1 and not at 125% or 150%,
        and the same is true of the resize the window manager made. *`Tab` into a row was not measured*:
        `Element.click()` was run as the control for the `detail === 0` path, which is not the same as a
        focus that arrives by keyboard. *A press outside the list still blurs the box and closes the
        panel* — measured, and left alone: nothing was clicked. *The line the list shows when nothing
        starts with the prefix was not sampled*: the coverage read needs rows to measure, and that state
        has none, so whether a press on that line should do something is a question this item does not
        answer.

74. **Does the app's own data stay in the app folder, and does a folder that cannot hold it say so**
        (#61, on the operator's ruling **(a)** — *"the app points WebView2's `data_directory` at its own
        folder, so DESIGN.md, DEVELOPMENT.md and USER-GUIDE all become true as written"*).

        **The lever the card named does not reach the exe folder.** `app.windows[].data_directory` is
        resolved by `WebviewBuilder::from_config`: a **relative** path is joined onto
        `dirs::data_local_dir()/<label>/`, and an absolute one is answered
        `data_directory … is not a relative path, ignoring config` (tauri 2.12.5
        `src/webview/mod.rs:398-430`). That is read out of the crate source and not measured at runtime,
        and it does not need measuring, because the same code's default is `path().app_local_data_dir()`
        — the value tauri's own manager hands to WebView2 (`manager/webview.rs:561-569`). So the
        override that moves the profile is `app > appDirectoriesOverride` in its `Root` shape: config,
        data and local data resolve at the folder itself, `caches` under `caches`, logs under `logs`
        (`tauri-utils-2.10.2 src/config.rs:3233-3237`), an absolute path is taken as is and a relative
        one resolves against the exe directory (`tauri-2.12.5 src/path/mod.rs:440-470`). Unlike
        `data_directory`, that override is validated while the config is parsed rather than logged and
        dropped at webview build time, which is the silent-fallback risk the card named.

        **The decision is made by writing, before any window exists.** `app_dirs::decide` creates
        `<exe dir>\app-data`, writes a file into it, removes that file, and only then sets the override.
        When it cannot, the override is left unset and `AppData` carries `inside: false`, the folder it
        fell back to, and the OS's own words — tauri's own answer to a path it does not like is a log
        line and a silent default, and a silent move out of the app folder is the thing this card was
        raised about. Two tests:

        | test | what it pins |
        | --- | --- |
        | `a_folder_the_app_can_write_is_taken_and_asks_for_nothing_back` | the folder beside the exe is taken, the override offered is exactly that folder, it exists before the app is built, and **nothing the probe wrote is left in it** (the directory listing comes back empty) |
        | `a_folder_the_app_cannot_write_is_refused_and_says_why` | a path that is already a file is refused: no override is offered, the reason names the folder that failed, and the fallback it names is `%LOCALAPPDATA%\<identifier>` — the folder tauri would have used, which is the folder the card complains about |

        **Why a write and not an attribute**: on Windows a directory's read-only attribute does not stop
        files being created inside it, so an attribute test answers "yes" to a folder the OS then
        refuses. That is why the refusal test blocks the *path* instead of marking a folder read-only,
        and why a read-only install is named as unmeasured below rather than claimed from an attribute.

        **What the window says.** One component (`AppDataNote.svelte`) holds the sentence —
        *browser data is not staying in the app folder* — and the reason/path sit in its tooltip;
        `app_status.appData` carries `inside`, `path`, `reason` to every screen. It shows as a line on
        the create/reconnect screen and on the lock screen, and as a red pill in the top bar (the same
        shape the panic-key pill uses, and the same rule: said out loud for as long as it is true).
        *Settings → Where the app writes* names the folder in both states — `hint` when the data stayed, `error` when it did not.

        **The measurement is on the filesystem, and the app's own claim is compared with it.**
        `tools\app-data-probe.js` runs two throwaway copies of the exe from two scratch folders and
        reads the folders, the running page and `%LOCALAPPDATA%\<identifier>` around each run, and it reads four
        surfaces for the sentence — create screen, lock screen, top bar, Settings — rather than one. The
        folder name, the identifier and the sentence are read out of `app_dirs.rs`, `tauri.conf.json`
        and `AppDataNote.svelte` rather than typed into the probe, so the probe cannot check a folder or
        a sentence the app no longer uses.

        | shape | what the app claimed | what was on disk | what the window showed |
        | --- | --- | --- | --- |
        | **A** — the app folder can be written | `inside: true`, path `<scratch>\exe-writable\app-data`, `reason: null` | `app-data\EBWebView` **166 files / 6 261 398 bytes**; `app-data` itself holds the same **166 files**, so nothing but the profile was written there; no `caches`, no `logs` — nothing asked for them this run | Settings line `hint` naming that folder, top-bar pill absent, no line on the create screen |
        | **B** — `app-data` blocked by a file of the same name | `inside: false`, path `%LOCALAPPDATA%\dev.goonflow.desktop`, reason `…\exe-blocked\app-data cannot be written, so the app's own data is not staying with it` | `app-data` is still a file; the system folder moved during the run — newest write `17:06:46` before it and `17:08:02` after, 516 files / 92 500 779 → 514 files / 92 508 040 bytes | the line on the **create screen** before there was a vault, with the failed folder and the folder it landed in in its tip; then Settings line `error` naming the system folder, its tip naming the folder that failed; pill in the top bar **and** the line on the lock screen, both with the reason in the tooltip |

        The other half of shape A is the one the card's title is about: the same system folder read
        **516 files / 92 500 779 bytes with newest write `17:06:46` before the run and the identical
        count and identical newest write after it** — a fixed build does not open that folder at all.
        It is still there, and this increment does not delete it: a browser profile that was on the
        machine first is not the probe's or the app's to destroy, and removing it is #101's call, not
        this card's.

        **A brand-new profile is part of what shape A proves.** The copied exe has never seen this
        machine's browser data, and the window still rendered: title `Flow`, `#app` with children, the
        create screen, then the library (`Games 0`, `Media 0`, `Settings`) after the scratch vault
        opened. Shape B's lock screen was reached **without a reload** — the page noticed a lock it did
        not ask for, the same notice path the panic key uses (#44).

        **Shown able to fail.** Three ways, all measured against the shipped tree:

        | what was changed | what fired |
        | --- | --- |
        | `INJECT-61`: the override is decided and reported but **not applied** (`ctx.config_mut()` line removed), which is tauri's silent fallback as an everyday bug | exit `1`, two `PROBLEM` lines (`%TEMP%\goon-dev\appdata-inject2.log`, exe sha `4EE2291B…`): *no EBWebView under …\exe-writable\app-data, so the profile did not move into the app folder* (that folder held **0 files**), and *`%LOCALAPPDATA%\dev.goonflow.desktop` was written during the run (newest `17:04:32`, run started `17:04:01`), so the app still used the system folder* — 516 files / 92 471 386 bytes became 515 / 92 495 319. **And the window said nothing**: `app_status.appData` still answered `inside: true` with the app-folder path, the Settings line was `hint`, the pill was absent, and the create screen showed no line either (a run fails if that line appears while `inside` is true, so its absence is a check, not a guess). The card's sentence about a silent fallback, reproduced, with only the disk read catching it |
        | the probe's own attach path, before `tools\cdp-page.js` existed: `t[0]` from the DevTools target list | `tools\filter-ui-probe.js` exited `3` with `{"code":-32000,"message":"Execution context was destroyed."}` and a page titled `about:blank` (`%TEMP%\goon-dev\filterui61.log`). This is #61's own side effect, not a pre-existing bug: now that the app's data lives beside the exe, a probe's throwaway copy builds a **new** profile in its scratch folder, the first paint is slower, and WebView2 lists its first page target **before it has navigated**. The three probes that attached this way now share one helper that waits for a page whose `location.href` is not `about:blank` and whose execution context answers |
        | `tools\cdp-page.js` made to take whatever the target list answers (`const real = list`) | `node tools\cdp-page-check.js` went from **5/5** to **3/5** and exited `1`: *FAIL an unnavigated target is never attached: attached to a page that was never navigated*, and *FAIL the first live page is attached, and its url is reported: attached to about:blank* (`%TEMP%\goon-dev\cdpcheck61-inject.log`). The helper is what decides which page every UI probe measures, so it has a stubbed self-check of its own (`tools\cdp-page-check.js`, no vault, no exe, no window), and the retry path it adds is checked in both directions: a context destroyed under `ev` is retried, a page error that is not a lost context is **not** |

        **One run, cited as one run.** The numbers above are `%TEMP%\goon-dev\appdata9.log` (exe
        `C7A9136F…`, exit `0`). Two earlier runs of that same build read 166 files / 6 438 107 bytes and
        166 files / 6 454 591 bytes — the file count held, the byte count did not, and nothing here
        treats a byte count as a constant.

        **The create screen was a hole the probe found.** The first shape-B run read the window before any
        vault existed and printed `window before the vault: … failure line shown false`: the sentence was
        on the lock screen, in the top bar and in Settings, and not on the one screen a fresh install
        actually shows. `SetupView.svelte` takes `status` from `App.svelte` and renders the same
        `AppDataNote` now; shape B reads it back as shown, with the folder that failed and the folder the
        data landed in inside its tip, and the run fails if the line is missing. Shape A shows nothing
        there, and the run fails if it appears.

        **Three mistakes this increment's own tooling made, kept in the record.**

        | mistake | what it looked like |
        | --- | --- |
        | the probe's first run exited `1` with three `PROBLEM` lines (`%TEMP%\goon-dev\appdata1.log`, exe `3BA57903…`): the disk half was right — 157 files / 4 942 060 bytes under `app-data\EBWebView`, the system folder untouched — while the window half read `Settings line: class null` and `lock screen: failure line shown false` | the same exe sha passed four minutes later (`%TEMP%\goon-dev\appdata2.log`, exit `0`) once the probe's own read was fixed, so the failure belonged to the probe: it looked for a Settings group and a lock-screen line on screens it had not opened. An empty answer from a window is not evidence the window is silent; it is evidence the probe asked in the wrong place |
        | a run that exited `1` was reported as `exit=0`, because `cmd /c "node … & echo exit=%ERRORLEVEL%"` expands `%ERRORLEVEL%` **before** the command runs | the exit is taken afterwards instead, in PowerShell (`$LASTEXITCODE` after `cmd /c`), and every exit code named in this item was taken that way |
        | restoring `lib.rs` from a backup after `INJECT-61` kept the backup's older mtime, so `cargo build` called the crate fresh and left the injected binary in place; the next run exited `1` on a tree that looked restored (`%TEMP%\goon-dev\appdata8.log`, exe still `4EE2291B…`) | the log's own exe sha is what caught it — a clean run whose sha is the injected build's sha is not a clean run. Touching the file and rebuilding gave `C7A9136F…`, and `appdata9.log` is that binary's measurement |

        **Gates on the tree that shipped.**

        | check | result |
        | --- | --- |
        | `cargo test -p goonflow-desktop --lib app_dirs` | exit `0` — 2 passed (`%TEMP%\goon-dev\test61final.log`) |
        | `tools\run-test.ps1 -tag m1xx` | exit `0` — 427 passed, 0 failed, 15 ignored (`%TEMP%\goon-dev\m1xx61.log`). The same suite read 425 passed, 0 failed, 15 ignored before these two tests existed |
        | `cargo clippy --workspace --all-targets` | exit `0`, 4 warnings, every one of them a pre-existing line in `companion.rs`, `video.rs` or `videothumb.rs` — none in a file this card touched (`%TEMP%\goon-dev\clippy61.log`) |
        | `cargo build -p goonflow-desktop` | exit `0` (`%TEMP%\goon-dev\build61final3.log`), the exe `C7A9136F…` the probe measured |
        | `npm run build` in `apps\desktop`, then `npx svelte-check` | exit `0` both; svelte-check reports **141 files, 0 errors, 0 warnings** (`%TEMP%\goon-dev\check61c.log`) |
        | `rustfmt --edition 2021 --check` | `app_dirs.rs` clean, exit `0`. On `lib.rs` it answers 7 hunks — lines 446, 453, 511, 518, 525, 1966, 2099 — and this card's diff touches 1, 301-302, 374-376, 406, 3526-3537, 3569, 3749, 3954-3961: none of the seven is a line that was written here, and reformatting them is not this card's call, because `docs/` cites `lib.rs` by line number |
        | `node tools\cdp-page-check.js` | exit `0` — 5/5 attach cases (`%TEMP%\goon-dev\cdpcheck61b.log`) |
        | `node tools\app-data-probe.js` | exit `0` (`%TEMP%\goon-dev\appdata9.log`) |
        | `node tools\filter-ui-probe.js --tracked` | exit `0` (`%TEMP%\goon-dev\filterui61b.log`) — what the app renders still matches `docs/probes/filter-ui-probe.md`, now that the probe attaches through `tools\cdp-page.js` |
        | `node tools\suggest-real-press-probe.js` | exit `0` (`%TEMP%\goon-dev\realpress17.log`) |
        | `node tools\char-audit.js` | exit `0` — **155 file(s) audited, CLEAN** (`%TEMP%\goon-dev\char61c.log`): the 153 before this card plus the two attach helpers, which only become visible to it once `git add -N` names them |
        | `node tools\query-suggest-check.js` | exit `0` — 23 arithmetic cases OK (`%TEMP%\goon-dev\qs61.log`) |
        | `node tools\probe-guard-check.js` | exit `0` — 6/6 guard cases OK (`%TEMP%\goon-dev\guard61.log`) |
        | `node tools\plan-refs.js` | exit `1`, unchanged from before this card: 354 citations — 15 definition-in-range, 18 name-in-range, 112 failed, 209 not measured (`%TEMP%\goon-dev\plan61b.log`). It fails on the plan files' pre-existing stale citations; the totals are the same as they were, so nothing written here added one |

        **Not measured, said out loud.**

        | not measured | why it stays open |
        | --- | --- |
        | an install that really is read-only — Program Files, or a read-only stick | both need elevation or media this machine does not have. The refusal is measured through the *path* (a file where the folder should be), not through an attribute, and an attribute would not be the test: Windows lets a file be created inside a folder marked read-only |
        | how big the profile gets | a profile built from nothing measured 6.3 MB. The old build left 75 MB in `%LOCALAPPDATA%`, and whether a stick carries a comparable pile after months of use is not measured |
        | `caches` and `logs` under `app-data` | neither run wrote a cache file or a log line, so neither folder was ever created. Their routes are read out of the source and cited as that |
        | the browser profile that was on the machine first | `%LOCALAPPDATA%\dev.goonflow.desktop` is still there — 516 files / 92 500 779 bytes at the start of the measured run. The app stopped writing it, and `Scrub now` clears the browsing data of the profile the app is using now — not that leftover folder; deleting a browser profile nobody asked to delete is #101's call, not this card's |
        | tauri refusing a bad override at runtime | the override is validated while the config is parsed (`tauri-utils-2.10.2 src/config.rs:3233-3237`), which is why a wrong value is loud instead of the silent default `data_directory` takes; no run here hands it a wrong value to watch |

75. **Does a bulk import leave every item its own place in a date order** (#106, the operator's
         P0: *"102 bookmarks, one timestamp, `sort:added` reads them back in hash order"*).

         **The cause, and the size of it.** `now_epoch_text()` read `as_secs()` — whole seconds — and
         a bulk action writes faster than the clock ticks: `store_one` stamps per bookmark
         (`bookmarks.rs:372`), the folder scan stamps one per game (`importer.rs:342`), the video
         batch one per file (`importer.rs:533`). Ties then fall to `order_terms`' last term, the item
         id, which is ten random bytes in hex (`lib.rs::new_id`) and holds no time. Measured on the
         code path that shipped: **500 calls to the clock-only stamp gave 1 distinct stamp**
         (`%TEMP%\goon-dev\stamp-inject2.log`, exit `101`) — 500 items, one time, order by hash.

         **The shape now: `seconds.microseconds`, seventeen characters, `1766700000.250123`.** Two
         guards keep it strictly increasing, and they are independent layers:

         | guard | what it covers | what it costs |
         | --- | --- | --- |
         | a process-wide floor in `stamp_us` — every stamp is at least one unit after the last | callers that stamp one item at a time in a loop (`+ zip`, `+Images`, the clip path), which is where the tie actually came from | a stamp ahead of the wall clock, one unit per write |
         | `StampBatch`, held by the three bulk writers | a **clock adjustment** mid-import: the floor's `max(clock, last+1)` hands two items the same stamp again if the clock jumps backwards, the batch's own counter does not | the same, per batch |

         **The unit is the microsecond because the cost was measured, not because it was asked for.**
         The operator asked for a millisecond, and at millisecond width the floor costs a
         millisecond a write: a tight 100 000-write run ended **99 965 ms ahead of the clock** — nearly
         two minutes in the future (`%TEMP%\goon-dev\stamp-drift.log`). A stamp ahead of the clock is a
         stamp that can name the wrong day under `added:` near midnight, so the unit was widened to
         the microsecond before shipping. The same run at microsecond width, on the tree that
         shipped (`%TEMP%\goon-dev\stamp-us-final.log`):

         | run | distinct out of 100 000 | last stamp ahead of the clock |
         | --- | --- | --- |
         | one stamp per call (the floor) | **100 000** | 70 046 microseconds |
         | one batch (the batch guard) | **100 000** | 108 630 microseconds |
         | floor removed — what an app that trusts the clock does (`%TEMP%\goon-dev\stamp-us-inject2.log`) | **28 473** | 0 microseconds |

         So the floor buys 71 527 items their own place in the order, and pays 70 ms of clock. Both
         halves are printed by one ignored measurement, `stamp_drift_at_import_scale`
         (`cargo test -p goon-core stamp_drift_at_import_scale -- --ignored --nocapture`); a skipped
         test is not reported as green, which is why its numbers come from the named run.

         **The migration is schema v14** (`SCHEMA_VERSION` 13 → 14): `UPDATE … printf('%s.000000', …)
         WHERE created_at NOT LIKE '%.%'` on both stamps, so an existing vault gets one shape. It
         rewrites only the whole-second shape, because every build of this app has written whole
         seconds or this shape — read out of the source, not measured against somebody's vault.
         Padding is not as load-bearing as it first looks, and that was measured: a scratch run
         against SQLite's own order (`%TEMP%\goon-dev\mixed-width3.log`) found a 14-character
         `.999999` row and a 10-character whole-second row **do** stay in time order, because `.`
         sorts before every digit and the seconds part is the same length. What breaks text order is
         a stamp with a different number of *seconds* digits — the nine-digit legacy row landed last
         of seven, out of time order — and that was true before this card. Padding is done anyway, so
         the vault answers one shape and the width rule stays one test.

         **The order's cost, read out of the plan rather than argued.** `a_fractional_stamp_still_walks_the_updated_index`
         prints the grid's own statement over 200 app-shaped stamps:

         | plan line | meaning |
         | --- | --- |
         | `SCAN items USING INDEX items_updated_idx` | the stamp term is read in index order |
         | `USE TEMP B-TREE FOR LAST TERM OF ORDER BY` | the `items.id` tie-break is sorted — the shape `GRID_ORDER` has always had |

         The check is in two halves on purpose: an order that stops being text-sortable moves that
         second line to `USE TEMP B-TREE FOR ORDER BY`, which is the cost this card must not add. The
         same two lines come back for the old ten-character shape (`%TEMP%\goon-dev\plan-shape.js`,
         `plan-shape.log`), so the width changed and the plan did not.

         **Ten checks, nine of them new.**

         | check | what it pins |
         | --- | --- |
         | `now_epoch_text_is_seconds_dot_microseconds` | ten digits of seconds, a dot, six of microseconds, nothing else |
         | `fast_single_stamps_never_tie` | 500 one-at-a-time stamps, 500 distinct, none out of order — **the check that fires on the inject** |
         | `a_bulk_batch_never_gives_two_items_the_same_stamp` | 300 stamps from one batch: 300 distinct, strictly increasing text order, all seventeen wide |
         | `a_batch_of_items_keeps_its_import_order_under_sort_added` | 40 items inserted by one batch read back through `page_items` in import order under `sort:added:asc`, reversed under `sort:added:desc` — the operator's 102-bookmark complaint, in 40 rows |
         | `a_microsecond_stamp_keeps_its_day` | `added:2026-12-24` still answers the row stamped `1798156799.999999`, and `added:2026-12-25` answers `1798156800.000000` — the fraction must not cross the second `CAST(… AS INTEGER)` names |
         | `an_old_vaults_stamps_are_padded_into_the_new_shape` | a version-13 vault with two ten-character stamps and one fractional row: after `init_schema` the version is 14, every stamp is seventeen wide, and the row order is the time order |
         | `a_stamp_run_drifts_by_at_most_one_unit_a_write` | the floor's drift, bounded: 200 stamps end no more than 200 microseconds ahead of the clock, and no stamp goes backwards |
         | `stamp_drift_at_import_scale` | prints the table above. Ignored — it measures, so the suite neither counts it as green nor pays 100 000 stamps on every run |
         | `a_fractional_stamp_still_walks_the_updated_index` | the plan table above |
         | `the_stamp_is_one_width_so_the_text_order_and_the_numeric_order_agree` | amended, not new: it asked for a 10-character stamp and would have failed the moment the fraction existed. It now asks for seventeen, and keeps its nine-digit counter-example |

         **Shown able to fail.** Two injections, both against the tree that shipped, both restored
         afterwards with `git diff` as the proof rather than a rebuilt exe hash:

         | injected | what fired |
         | --- | --- |
         | the floor removed, **millisecond** width (the old code path) | exit `101`: `fast_single_stamps_never_tie` — *500 stamps, 1 distinct — two writes got the same time, so a date order has nothing to sort on* (`%TEMP%\goon-dev\stamp-inject2.log`) |
         | the floor removed, **microsecond** width | exit `101`: the same test, *500 stamps, **201** distinct* (`%TEMP%\goon-dev\stamp-us-inject.log`), and the 100 000-write run answered **28 473** distinct (`stamp-us-inject2.log`). This is the record of why the microsecond alone is not the fix and the floor is still needed |

         One of the card's own claims was wrong and the check caught it: the first version of the plan
         test asserted no temp B-tree at all. It failed on the tree that shipped
         (`%TEMP%\goon-dev\stamp-core-test4.log`) with `USE TEMP B-TREE FOR LAST TERM OF ORDER BY` —
         the `items.id` tie-break, which was always sorted and never was the thing at stake. The
         assertion now pins which term is sorted instead of the claim that none is.

         **Gates on the tree that shipped.**

         | check | result |
         | --- | --- |
         | `cargo test -p goon-core --lib` | exit `0` — 215 passed, 0 failed, 3 ignored (`%TEMP%\goon-dev\stamp-us-test2.log`). 207 passed before the eight new checks |
         | `tools\run-test.ps1 -tag m106b` | exit `0` — **435 passed, 0 failed, 16 ignored** (`%TEMP%\goon-dev\stamp-m106b.log`); the same suite read 427 / 0 / 15 at `0051c0c` |
         | `cargo clippy --workspace --all-targets` | exit `0`, 4 warnings, all of them the pre-existing lines in `companion.rs`, `video.rs`, `videothumb.rs` (`%TEMP%\goon-dev\stamp-us-clippy.log`). One new warning did fire — `StampBatch::next` "can be confused for `Iterator::next`" — and the method is `next_stamp` now (`%TEMP%\goon-dev\stamp-clippy.log` is that run) |
         | `rustfmt --edition 2021 --check` on `db.rs`, `goon-core/src/lib.rs`, `importer.rs`, `bookmarks.rs` | exit `0`, no hunks |
         | the same on `apps/desktop/src-tauri/src/lib.rs` | 7 hunks — 450, 457, 515, 522, 529, 1970, 2103 — the seven item 74 already recorded, moved +4 by this card's insert; none of them is a line written here |
         | `npm run build` in `apps\desktop`, then `npx svelte-check` | exit `0` both, **0 errors, 0 warnings**. This card touches no frontend file; the run is the untouched-state check, not a claim about a change (`%TEMP%\goon-dev\stamp-svelte.log`) |
         | `node tools\char-audit.js` | exit `0` — 155 file(s) audited, **CLEAN** |
         | `node tools\plan-refs.js` | exit `1`, as it was at `0051c0c`: **15 definition-in-range, 16 name-in-range, 114 failed, 209 not measured** against **15 / 18 / 112 / 209** at `0051c0c` (`%TEMP%\goon-dev\planrefs-final106.log`). Two of the plan documents' citations moved out of range because this card added 414 lines to the file they point into; a shift-search over every failed citation found none of them correct at the shifted line either, so they were already wrong for another reason and `docs/plan/*` is a historical record — left alone, not repaired here |

         **Not measured, said out loud.**

         | not measured | why it stays open |
         | --- | --- |
         | how many rows in the operator's own vault share a stamp | their library, on their machine. The claim that the tie is common is theirs, and the code path that makes it certain is measured here |
         | a window showing a date from a fractional stamp | the three readers of a stamp in the frontend (`GamesView.svelte:593`, `ItemEditor.svelte:706`, `SettingsPanel.svelte:217`) all go through `Number(stamp) * 1000`, which takes a decimal — read out of the source. No window was opened to watch one render |
         | an app **downgrade** writing 10-character stamps into a migrated vault | the mixed-width scratch run says the order holds; no run actually installed an older build over a v14 vault |
         | the drift inside a real import | the 70 ms figure is a tight loop of `now_epoch_text()` calls. A real import does disk work per item, which is slower than the floor needs, so the real drift is expected to be smaller — expected, not measured |
         | `added:` crossing midnight under drift | the bound is measured (1 unit a write), the consequence at the day boundary is arithmetic, not a run |
         | the nine-digit legacy stamp | it is out of order as text and was before this card. `the_stamp_is_one_width_…` pins that it *stays* pinned; nothing here fixes stamps from before 2001-09-09 |

76. **Does `sort:source` order a library by where things came from, or by what they came from**
         (#107: *"sort:source orders by site name; it should order by the item's source URL"*).

         **The rule that shipped.** The key is the item's **first non-empty source URL** — the
         source the vault was given first (`sources.id`), skipping a row whose URL is empty — and
         the order is alphabetical on that URL. An item with no source answers NULL and sorts last
         in both directions, the same rule every other fact order follows when nobody measured it.

         | piece | where | what changed |
         | --- | --- | --- |
         | the definition | `query.rs::source_key` | `MIN(s.site)` → `SELECT s.url … AND s.url IS NOT NULL AND s.url <> '' ORDER BY s.id LIMIT 1` |
         | the kept column | `items.fact_source` | same column, now holding a URL. Still what the trigger stores, so a sort reads a column and costs what a column costs (#97's rule, unchanged) |
         | the triggers | the six `fact_keys_*` | `sources.url` joins the watched list — the key *is* a URL now, so editing one moves the item's place. Bodies come from one builder (`fact_key_trigger_ddls`), so a body cannot hold an older definition than the column it fills |
         | the step | schema **v15** | re-derives every `fact_source` from the new definition, drops and rebuilds the six triggers, `REINDEX`es the two `fact_source` indexes. Both builders (`fact_key_set_clause`, `fact_key_trigger_ddls`) are shared with v12, so one definition serves both |

         **One consequence worth knowing, and it is not a bug.** This is a text order on URLs, so a
         `file:///` path sorts before every `http://` one (`f` < `h`): a folder-imported item now
         leads a `sort:source` page. That is what the card asked for, read off the shipped order —
         `the_fact_indexes_change_nothing_a_reader_sees` names it in its own fixture, where
         `k_unprobed` (a local path) moved from last to first.

         **One claim on the card that the tree does not support.** It says "the rule printed in
         *how this query ran* changes with it". Read from source: that `<details>` block prints the
         query's postings shapes (`MediaView.svelte:607-613`, `GamesView.svelte:675`) and nothing
         else; no sort rule is printed anywhere, before or after this card. There was nothing to
         update, and no window was opened to watch it.

         **Checks: five new, five amended.** The amended count includes
         `the_source_key_is_the_first_source_the_vault_was_given`, renamed from
         `…_alphabetically_first_slug`; five new checks is also what the goon-core count shows —
         215 → 220.

         | check | what it pins |
         | --- | --- |
         | `the_source_key_is_the_first_non_empty_source_url` | an empty URL is skipped and the first real one wins whatever its text; the stored column equals the live definition row by row |
         | `editing_a_sources_url_moves_the_items_place` | an edit to `sources.url` moves the item's place; clearing the only URL makes the key NULL rather than leaving the last real URL in it |
         | `an_old_vaults_source_keys_are_re_derived_from_urls` | a v14 vault holding `ehentai` comes out holding `https://e-hentai/g/1`, and the rebuilt triggers still follow a later insert and a later delete |
         | `a_migrated_vault_still_walks_the_source_index` | 1 000-item library rewound to v14 with slugs: after the step, both directions name the shipped index and sort nothing — the card's "rebuild the indexes" half, measured |
         | `sort_source_orders_items_by_their_source_url` | URL order in both directions, and the source-less item last in both |
         | `the_source_key_is_the_first_source_the_vault_was_given` | was `…_alphabetically_first_slug`. The fixture carries a `file:///…/again` URL that arrived second: under a smallest-URL rule `q_big` would lead the page, under the shipped rule it does not |
         | `a_merge_moves_fact_keys_with_the_rows` | amended: the keeper keeps the URL it was given first, the merged-in one sorts after it |
         | `v12_backfills_a_library_measured_before_the_columns_existed` | amended: the backfill derives a URL, not a site |
         | `the_fact_indexes_change_nothing_a_reader_sees` | amended: the two `sort:source` expectations are URL order, with the local path first |
         | `a_fact_order_pages_on_the_column_not_the_definition` | amended: its source arm now asserts the **new** subquery's text is absent from the page statement. The old `MIN(s.site)` spelling is gone from every shipped definition but it is **not** gone from the file — `a_migrated_vault_still_walks_the_source_index` writes it on purpose, to build the stale v14 shape an upgrade arrives in |

         **Shown able to fail.** Four injections against this card's tree, each reverted afterwards;
         the proof of the revert is a code-only `git grep INJECT -- "*.rs" "*.svelte" "*.ts" "*.js"`,
         which returns exit `1` (nothing). The grep is scoped to code because the word still appears
         in this file's own prose about older cards, and an unscoped grep would be a check that
         cannot fail:

         | injected | what fired |
         | --- | --- |
         | `source_key()` back to `MIN(s.site)` — the definition this card replaces | **6 of the source checks fail**, exit `101` (`%TEMP%\goon-dev\src107-inject-a.log`) |
         | `url` dropped from the `sources` update trigger's watched list | `editing_a_sources_url_moves_the_items_place` — *the kept key still holds a URL the vault no longer has*: `http://old/1` where the row says `http://new/1` (`src107-inject-b.log`) |
         | `migrate_v15` not called | both migration checks fail, exit `101` (`src107-inject-c.log`). They fail at the **version** assertion (14 where 15 was asked), so the stale-slug and plan assertions below it are not reached — they are not claimed as having fired |
         | the `REINDEX` removed | **not shown able to fail, and it is not presented as a guard.** An `UPDATE` maintains the index as it goes, so removing the rebuild changes no answer and no plan line. It is the card's request, it costs one pass, and the honest statement is that nothing here proves it |
         | the probe's drop-index loop emptied, which is what HEAD does | the probe run exits `1`: `error in index items_fact_bytes_asc_idx after drop column: no such column: fact_bytes` (`src107-inject-d.log`). What fails is the probe's own rewind-to-v11 step, not a shipped answer, and that is the point of the row — it shows the collision is older than this card |

         **Gates on this card's tree.** Every row ran twice: once with the card's code in it, and
         again after the last documentation edit, so the figures below are the second pass
         (`m107b-*`). Both passes agree.

         | check | result |
         | --- | --- |
         | `cargo test -p goon-core --lib` | exit `0` — **220 passed, 0 failed, 3 ignored** (`src107-test3.log`, `m107b-core.log`). 215 before this card's five new checks |
         | `tools\run-test.ps1 -tag m107` | exit `0` — **440 passed, 0 failed, 16 ignored** (`src107-suite.log`, `m107b-suite.log`); 435 / 0 / 16 on #106's tree |
         | `cargo clippy --workspace --all-targets` | exit `0`, 4 warnings — all of them the pre-existing lines in `companion.rs:58`, `video.rs:463`, `videothumb.rs:231` and `:245` (`src107-clippy.log`, `m107b-clippy.log`) |
         | `rustfmt --edition 2021 --check` over every `crates/goon-core/src/*.rs` plus `examples/filter_scale_probe.rs` | exit `0` (`m107b-fmt3.log`). One hunk fired first — a long `conn.execute` in the new v15 test — and was formatted; the run that caught it printed it directly, it is not in a log. **A row written earlier in this item listed `importer.rs` and `bookmarks.rs` in the same command: neither file exists in `goon-core/src` — there is no git history for either — so that command cannot have exited `0`, and the row is corrected here rather than repeated** |
         | `npm run build`, then `npx svelte-check` in `apps\desktop` | exit `0` both, **0 errors, 0 warnings** (`src107-build.log`, `src107-check.log`). This card touches no frontend file; the run is the untouched-state check, not a claim |
         | `node tools\char-audit.js` | exit `0` — 155 file(s), **CLEAN** |
         | `node tools\plan-refs.js` | exit `1`, as it was at `0051c0c`: **15 definition-in-range, 17 name-in-range, 113 failed, 209 not measured** against **15 / 18 / 112 / 209** there (`planrefs-107.log`). One citation landed back inside its range because this card moved lines in the file it points into; nothing was repaired here, and `docs/plan/*` stays a historical record |
         | the probe's index study — `GOON_SCALE_FACT_INDEXES_ONLY=1` | exit `0` (`src107-scale-indexes.log`). The numbers are below |
         | the probe's key-and-upgrade section — `GOON_SCALE_ORDERS_ONLY=1` | exit `0` (`src107-scale-orders.log`). The numbers are below |
         | the probe with no flag, every section in one run | **failed** — it stopped in the key-and-upgrade section, see the probe bug below. It was **not re-run as a whole after the fix**; the two sections this card needed each ran under its own flag, and each printed its own `NOT MEASURED in this run` banner, so neither reads as a full scale record |

         **What the card asked to be measured, now measured.** 100 000 items, 140 MiB, same fixture
         and machine as item 72's run, every number a p50 of 9 reps.

         | the open line | the number |
         | --- | --- |
         | the upgrade over a big vault | **v11 → v15 over 100 000 items in one pass: 3 917 ms** — four columns backfilled, six triggers created, and every step since v12 in the same pass (`src107-scale-orders.log`) |
         | and did the re-derive get it right at that size | **0 rows** whose kept column disagrees with its definition after the upgrade. That is the v15 re-derive measured against the live definition row by row, not sampled |
         | what the URL key's index costs | `items_fact_source_asc_idx` **96 ms to build, 5 456 KiB** on disk; `items_fact_source_desc_idx` **99 ms, 5 456 KiB**. The numeric keys beside them: 67–71 ms and 1 988–2 156 KiB. A URL in the column makes the index about **2.7× the size** of a number's, and ~40 % slower to build |
         | what the order costs, with and without the index | no index over a fact key: `sort:source:desc` **68 ms** (p95 70), plan `SCAN items ; USE TEMP B-TREE FOR ORDER BY`. With the eight indexes the app ships: **16 ms** (p95 18), plan `SCAN items USING INDEX items_fact_source_desc_idx ; no sort step`. Item 72 recorded 39 ms for the same no-index read when the column held a slug — two different runs, so 39 → 68 is **not** an isolated cost of the wider key and is not claimed as one |
         | keeping a key current on a write | **48 ms a 200-row facts batch, 240.0 microseconds a row** (p95 50 vs 1 ms), the same all-four-keys delta item 72 measured. The URL's share of it is inside that number, not split out of it |
         | a shape that would have hurt | one index per key in the **default direction only** — a shape #97 tried and did not ship — makes the shipped descending order *worse than no index*: **256 ms**, because the plan takes `items_fact_source_asc_idx` and then re-sorts the tail (`USE TEMP B-TREE FOR LAST 2 TERMS OF ORDER BY`). The app ships both directions, and that is the 16 ms row above |

         **A probe bug this run hit, and what it does not prove.** The no-flag run stopped in the
         key-and-upgrade section: `error in index items_fact_bytes_asc_idx after drop column: no
         such column: fact_bytes` (`src107-scale.log`, exit `1`). That section rewinds a fixture to
         v11 by dropping the four kept columns, and since v13 an index names every one of them —
         SQLite refuses to drop a column an index still names. The section now drops the indexes
         first, which is the order `db.rs`'s own v12-backfill test already uses. Whether the
         collision belongs to this card or to the probe: with that loop's body emptied — which is
         what HEAD does, since HEAD has no such loop — the same tree exits `1` with that same error
         (`src107-inject-d.log`); with it restored the section runs and exits `0`. So the failure is
         the probe's, at HEAD, and the fix rides in this commit. What it does **not** show: a
         passing no-flag run on the fixed tree. Both runs removed their own scratch (`probe scratch
         … removed` in each log) and no `goon-filter-scale-*` folder is left in `%TEMP%`.

         **Not measured, said out loud.**

         | not measured | why it stays open |
         | --- | --- |
         | your library's mix of URL shapes | your machine. What a real vault's `sort:source` page looks like under the new key is arithmetic on your rows, not a run here |
         | a window showing the new order | every order in this item is read through `page_items` / `search_items`. No window was opened |
         | whether the local-path group leading the order is what a person wants | a rule choice. The card asked for URL order; a `file://` path sorting before `https://` is what that means, and nobody has asked for host-first spelling |
         | an item whose first source row has an empty URL, in a real vault | the skip is measured on a fixture. Whether that state ever occurs in your data was not |
         | `sort:source` under a tag at 100 k items | the probe measures the bare order at page 1; the tagged shape is #97's open line and is still open |
         | the write cost of the wider key on its own | the probe's *keeping a key current* line times all four keys in one `UPDATE`, so the URL's share is inside that number, not separated from it |
         | the probe's whole run, every section, on the fixed tree | the two sections this card needed each ran under its own flag and printed what it skipped. No no-flag run has been made since the drop-index fix, so item 72's full scale record is not re-confirmed end to end by this card |
         | an item that gains a source with a *lower* id later | `sources.id` order is insertion order; a merge moves rows with their ids, so a keeper can inherit a dropped item's URL as its first. `a_merge_moves_fact_keys_with_the_rows` pins the case where it does not; nobody measured the case where it does |

77. **Does a clip play the way the vault was told to, and does that survive a restart**
          (#108: *"remember mute / loop / show-controls per vault. Measuring autoplay is the
          first thing this card does"*).

          **What shipped.** Three switches kept with the vault, one record inside the app, and a
          viewer that reads them instead of deciding for itself.

          | piece | where | what |
          | --- | --- | --- |
          | the keys | `meta`: `playback.loop`, `playback.controls`, `playback.muted` | `1` / `0`, **not** row-or-nothing. A switch whose default is *on* has to be able to say *off* and have that survive, and "no row means off" cannot say it. A vault that was never asked plays loop on, controls on, with sound (`lib.rs:1210-1252`) |
          | the commands | `get_playback_settings`, `set_playback_settings` (`lib.rs:1254-1282`) | the write takes all three and answers with what the vault holds, read back through the same function a later open uses, so the panel cannot end up wearing a value the vault never agreed to |
          | the shared record | `apps\desktop\src\lib\playback.svelte.ts` | one module, written by the panel and read by the viewer; the viewer and the panel are not parent and child, so a prop chain would put a copy of the answer in each. `resetPlayback()` runs from `endVaultSession()`, so the next vault's own copy is read again |
          | the element | `Viewer.svelte:802-823` | `controls`, `loop`, `autoplay`, `muted` from the record, behind `playbackReady` so no clip is ever opened before the vault has answered |
          | the panel | `SettingsPanel.svelte:404-432` | one *Player* group, three rows: loop / show controls / mute |

          **Autoplay first, as the card asked** (`tools\playback-autoplay-probe.js`, section A: a
          30 s PCM WAV served by a loopback host the run starts, five hand-built `<video>` cases).

          | what this runtime was asked | what it answered |
          | --- | --- |
          | an `autoplay` clip **with sound** | **started.** The card's premise — that an unmuted clip will not start on its own, so mute is needed — is not supported by this runtime |
          | the same clip muted before it is attached | started |
          | mute moved while a clip was open | started |
          | `play()` called by code, no gesture at all | started (`play` resolved). Sound and gesture are not gated here the way the web's usual rules say |
          | `play()` after a trusted click | started |

          So what the mute switch buys is measured, and what it does not buy is measured: a clip the
          app opens plays whether or not it is muted, and muting it does not make it start.

          **The switch, in the viewer the app itself opens, under a real mouse** (section B: the
          probe's own scratch vault, the page proven to be this run's by its own data folder *and*
          its app identifier, real `Input.dispatchMouseEvent` clicks, the element the app built).

          | case | what the vault answered | what the app's own `<video>` answered | the clock |
          | --- | --- | --- | --- |
          | defaults, nobody asked | `{loop:true, controls:true, muted:false}` | `muted=false loop=true controls=true` | moved 0.31 → 2.31 s, readyState 4 |
          | a real click on the *mute* box | **`muted:true`** — on the **second** read, 854 ms and 2 reads after the click | not asked in this case; the click's case ends at the vault | — |
          | mute in the vault, page reloaded so the record was loaded rather than clicked | `{loop:true, controls:true, muted:true}` | `muted=true loop=true controls=true` | moved 0.22 → 2.22 s |
          | controls off | `showControls:false` | `controls=false` | moved |
          | loop off | `loopVideo:false` | `loop=false` | moved |
          | after Lock + Unlock + a reload | `{loopVideo:false, showControls:true, muted:true}` | `muted=true loop=false controls=true` | moved 0.18 → 2.19 s |

          The bytes came from the app's own stream every time: `media stream 206 …/vault/1
          range=bytes 0-480548/480549` in the run's kept `app-stderr.log`. The full run was made
          twice and both passed (`m108-beside10.log`, `m108-keep.log`, exit `0`); the `--self-check`
          is 25 canned cases, exit `0`.

          **Three probe faults this card found, each of which had reported a working app as
          broken.** None of them was in the shipped code, and all three are recorded because the
          alternative — quietly deleting the rows they produced — loses the reason.

          | what the probe did | what it printed | what was actually true |
          | --- | --- | --- |
          | read the vault **once**, the instant the click landed | `B/mute-on: a real mouse click moved the checkbox … and the vault still answers muted=false`, in three runs running | the write was there on the next read. A switch write is a command the page sends and an answer that comes back later; the read was faster than the app. `waitForVault` now reads until the vault answers or a bounded wait runs out, and prints the read count and the milliseconds beside the answer |
          | three synthetic routes through the same box in a row, each of which **toggles** it | `B/muted: the vault holds mute on and the element says muted=false` | the last route had flipped the in-memory record back before the element was read. The element case now sets the vault through the command and **reloads the page**, so the value the viewer answers was loaded from the vault |
          | a play-url leak rule that matched the word `vault` | four "leaks" a run | the app's own route is `http://127.0.0.1:<port>/<key>/vault/<id>` (`media_serve.rs:294-295`), so that word is in every play url this app ever makes. One owner (`LEAK_RE`) now, and 8 self-check cases pin both directions: the app's route is not a leak, a `file:` url / a traversal / a drive path / the fixture's own name are |

          **A call-list instrument this runtime will not allow — measured, not assumed.** The idea
          was to watch the page's own `invoke` calls, so that "the panel never wrote" could be told
          apart from "the panel asked and the backend refused". It cannot be done on this build, and
          the page said so in the run's own line:

          | the page's answer | value |
          | --- | --- |
          | `Object.getOwnPropertyDescriptor(window.__TAURI_INTERNALS__, 'invoke')` | own property, **`writable: false`** |
          | the same property on `window` | `writable: false`, `configurable: false`, not an accessor |
          | writing a function onto `invoke` | did not take. The object is not frozen, so a sibling flag **does** stick — and a check that trusts that flag reports itself as watching when it is not |
          | `Object.defineProperty(window, '__TAURI_INTERNALS__', …)` | refused: `Cannot redefine property: __TAURI_INTERNALS__` |

          So this run reads the vault as its ground truth and says plainly that the *path* a write
          took is not measured. What that leaves open is in the last table; it does not touch any
          answer above, because each of those is read out of the vault or out of the element.

          **The backend checks, shown able to fail** (`%TEMP%\goon-dev\m108-inject2.log`). Each row
          is one edit to the shipped code and the check that noticed it; every restore came back
          byte-identical, and `git grep INJECT` over the code ends at exit `1`.

          | injected | what fired |
          | --- | --- |
          | `PLAYBACK_DEFAULTS` flipped (mute on, loop off) | `a_vault_never_asked_answers_what_the_markup_used_to_do` fails at `lib.rs:4507` — *nothing ever asked for a silent clip* — exit `101` |
          | row-or-nothing storage instead of `1` / `0` | `each_switch_keeps_the_answer_whatever_its_default_is` fails at `:4529` — *loop off came back on, which is the default re-answering* — and again at `:4576` |
          | `muted` dropped from the write | the same check fails at `:4533`, and `the_player_record_survives_reopening_the_file` at `:4579` |
          | the runner itself, twice | two faults of the harness, not of the app: `cargo test -- --exact <name>` matched nothing, and `on ? Some("1") : None` is not Rust. Both are fixed in the runner; they are listed because a green run that asked for no test is exactly what this file exists to catch |

          **Gates on this card's tree.** The Rust rows ran twice: once with the card's code, once
          again after the last documentation edit (`m108c-*`). Both passes agree; the figures below
          are the second pass.

          | check | result |
          | --- | --- |
          | `cargo test -p goonflow-desktop --lib` | exit `0` — **217 passed, 0 failed, 13 ignored** (`m108-lib.log`, `m108c-lib.log`), 214 before this card's three checks |
          | `tools\run-test.ps1 -tag m108` | exit `0` — **443 passed, 0 failed, 16 ignored** (`m108-suite.log`, `tools\cargo-test-m108c.log`), 440 on #107's tree |
          | `cargo clippy --workspace --all-targets` | exit `0`, 4 warnings — all four the pre-existing lines in `companion.rs:58`, `video.rs:463`, `videothumb.rs:231` and `:245` (`m108c-clippy.log`) |
          | `rustfmt --edition 2021` over the files this card touched | **0 hunks on the lines this card added** (`fmt-own108.js`). The tauri crate as a whole is *not* rustfmt-clean at `51a09f4` either — 40 hunks, 7 in `lib.rs`, 33 in `media_serve.rs` — so a whole-crate check on that crate is not a gate this card can pass or fail, and it is stated instead |
          | `npm run build`, then `npx svelte-check --tsconfig ./tsconfig.json` in `apps\desktop` | exit `0` both, **0 errors, 0 warnings**. The bundle hash is the same one the autoplay run was made against (`dist/assets/index-Bxt6-chi.js`), so the page that was measured is the page that ships |
          | `node tools\svelte-muted-check.js` | exit `0` (`m108-beside10.log` printed the same line): `controls` written at 932, `loop` at 933, `muted` at 934 — all three as **property writes before `$.append` at 939**, inside a reactive block that opens at 930; `defaultMuted` seen at `-1`, which is the look-alike failing as it should |
          | `node tools\webview-range-probe.js --fixtures-only` | exit `0`: wav 2 880 044 B `00a417fa…`, mp4 2 880 549 B `3916d268…`, big 6 400 549 B `e674b71b…`, 30 s PCM `ed2fb5c4…`, `tree walks clean on both MP4s`. Same hashes as before `tools\media-fixture.js` took the writers over, which is the proof the move changed nothing |
          | `node tools\char-audit.js` | exit `0` — **159 file(s), CLEAN** |
          | `node tools\plan-refs.js` | exit `1`, as it is at HEAD by design: **15 / 17 / 113 / 209** of 354 citations. Nothing here was repaired |

          **A side effect of the route, recorded.** Running beside the instance already on the box
          is the only way this probe can start at all, and the second instance logs twice:
          `panic hotkey CommandOrControl+Alt+L unavailable: HotKey already registered` — the running
          instance holds the global hotkey, so the probe's instance does not get one. The instance
          that holds it was never touched. Whether *its* hotkey still fires was not measured.

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | whether the panel *asked* the backend when a switch is clicked | the call bridge cannot be wrapped on this runtime (table above). The vault answers either way, so the outcome is measured and the path is not |
          | a switch moved while a clip is open, in the app's own viewer | the Settings panel is never on screen while the viewer is up, and the record is a module-level `$state` nothing outside the bundle can write. The hand-built element answers the mid-flight question; the app's own element answers what a clip opened *after* the switch moved does |
          | an animated item | the app draws those through an `<img>`, where mute and controls have no meaning, and the page held 0 of them. Recorded as looked at, not claimed |
          | a real H.264 clip | the fixture is PCM audio in an MP4: `sniff_media` reads `ftyp`, this WebView2 refuses `ipcm` and PCM-in-WebM, and a WAV is no `VIDEO_EXTS` entry, so section B needs the MP4 |
          | a person's click on a real card in a real vault with real media | the card was made by this probe in a scratch vault. Your clips are the same code over different bytes; nobody measured your bytes |
          | whether a swallowed write failure should be visible | `savePlayback` catches on purpose — a locked vault is no reason to move the picture off screen — so a refused write leaves the switch as clicked and the next read corrects it. Whether a person should be *told* is a rule nobody has asked for yet |
          | a locked-screen or headless session | the page was checked for visibility, not for what a person saw |

78. **Does the grid order a library by how many tags it carries, and does the thin end come
          first** (#109: *"sort:tags — order the grid by how many tags an item has …
          `sort:tags:asc` puts the least-tagged items first"*).

          **What shipped.** A fifth sortable fact, kept the way the other four are kept, and no
          frontend change at all.

          | piece | where | what |
          | --- | --- | --- |
          | the definition | `query::tag_count_key()` | `(SELECT COUNT(*) FROM item_tags AS it WHERE it.item_id = items.id)` — one owner. The trigger bodies *are* that text, and the tests and the scale probe read the function instead of paraphrasing it, which is the #97 / #107 construction applied to a fact nobody had kept |
          | the column | `items.fact_tags INTEGER NOT NULL DEFAULT 0` (schema v16) | `NOT NULL` is the card's rule written once: `COUNT` answers `0` for an item carrying nothing, and `0` is a measurement, so a thin item sorts as itself rather than joining the "nobody measured this" group at the end |
          | the keepers | `fact_tags_item_tags_ai` / `_au` / `_ad`, on `item_tags` | deliberately **not** folded into `fact_key_set_clause()`: those triggers watch `media` / `sources`, and a thumbnail or a source row has nothing to do with a tag count. `_au` watches `item_id` **only** — handing a link to another item moves two counts, renaming or merging a tag moves none |
          | the order | `sort:tags` (biggest first, like every other magnitude) and `sort:tags:asc` (the card's use, typed) | `SortField::NAMES` is 10 words now, so the parser, the completion and the cursor all take it. No frontend file changed: there is no sort menu in the app, and the cursor rides `PageCursor.sort` |
          | the indexes | `items_fact_tags_desc_idx`, `items_fact_tags_asc_idx` | built from `Sort::index_terms` like #97's four, and counted in the ten shipped fact-order indexes |
          | the migration | `migrate_v16` | guarded `ALTER` → one recompute pass **before** the triggers exist → the three triggers → the two indexes and the stamp, in one transaction at the end. v13 keeps a **frozen** four-key list (`FACT_SORT_KEYS_V13`): a vault coming up from v12 runs v13 before v16 adds the column, so asking v13 to index `fact_tags` answers `no such column` — seen happening in the injection table below |

          **The claim, measured rather than assumed** — `filter_scale_probe`'s
          `GOON_SCALE_TAG_SORT_ONLY` section: 100 000 items, ~1 000 000 `item_tags` rows,
          20 000 tags, fixture built in 37 398 ms, db 144 MiB, plaintext SQLite
          (`t109-probe2.log`, exit `0`). The fixture's own counts are printed before any timing,
          because an order over a column that answers the same number on every row measures
          nothing: 80 000 media items, 6 distinct counts — **6 666 items at 0**, 4 at 7, 743 at 8,
          10 709 at 9, 38 967 at 10, 22 911 at 11, and none NULL.

          | what was measured | what it answered |
          | --- | --- |
          | the kept column against the one definition, over the whole vault | **0 rows disagree** — and that whole-vault check itself costs p50 **155 ms**, which is what counting every row costs when nothing keeps the answer |
          | `sort:tags`, page 1 | plan `SCAN items USING INDEX items_fact_tags_desc_idx`, **no `USE TEMP B-TREE`**; paired total p50 **15 ms**, page with its total p50 **16 ms**; page 1 holds counts 11..11 |
          | `sort:tags:asc`, page 1 | the same shape on `items_fact_tags_asc_idx`; paired total p50 **15 ms**, page with its total p50 **16 ms**; page 1 holds counts **0..0** — the thin end really is the first block, which is the card's sentence |
          | the walk in both directions | pages 2 / 5 / 25 alone: p50 0 / 0 / **1 ms**; **7 200 distinct items over 24 pages**, no id seen twice, so the tie block of 6 666 zeros does not break the cursor |
          | the same order with nothing kept — the definition spelled where the order reads, `LIMIT ? OFFSET ?`, key swapped and nothing else changed | page 1: **0 ms** with the column against **106 ms** counted per row; page at offset 6 000: **4 ms** against **115 ms** (3 reps). The counted form's plan is `SCAN items` + `CORRELATED SCALAR SUBQUERY` + `USE TEMP B-TREE FOR ORDER BY` |
          | a count order **under a tag** (`big_breasts sort:tags`) | still sorts: the plan drives the tag postings (`MULTI-INDEX OR`) and ends `USE TEMP B-TREE FOR ORDER BY`; paired total p50 **89 ms**, page with its total **185 ms**, page alone **97 ms** at pages 2, 5 and 25. The index does not fix that half, exactly as #97 found for the other facts — said here so nobody reads this card as "search got faster" |
          | the one statement v16 runs over an existing vault | `UPDATE items SET fact_tags = <one definition>` over **100 000 rows: p50 376 ms**, once per upgrade |
          | what keeping the count costs the write side | a batch of **500 links added and the same 500 removed**, 7 reps: p50 **23 ms** with the three triggers up, p50 **4 ms** with them down — about **+19 ms per 1 000 link writes** |
          | the restore after that experiment | the three triggers came back **byte for byte** identical to `tag_count_trigger_ddls()`, and the vault still answered its links on every row (drift 0) |

          **One probe fault this card found, recorded rather than deleted.** The first
          `GOON_SCALE_TAG_SORT_ONLY` run exited `1` on its own line
          `Wrong number of parameters passed to query. Got 1, needed 3`: the "where does this page
          sit in the count" statement takes the plan's binds for its tag term *and* its own
          `LIMIT`, and the probe passed one value. Nothing in the shipped code was wrong; the
          second run (`t109-probe2.log`) is the one above. Both runs removed the scratch folder
          they made. The gated section also prints the sections it never ran, so a one-section run
          cannot be read as a full-probe pass.

          **Gates.**

          | check | state |
          | --- | --- |
          | `cargo test -p goon-core --lib` | **passed** — exit `0`, **229 passed / 0 failed / 3 ignored** (`t109-lib3.log`), and the same after the formatting pass (`t109-lib4.log`). The tree went 220 → 229 with this card's nine new checks (`count-new109.js` out of the diff), all nine named in the table below |
          | `tools\run-test.ps1 -tag m109` (workspace) | **passed** — exit `0`, **452 passed / 0 failed / 16 ignored** (`tools\cargo-test-m109.log`), and **452 / 0 / 16** again after the formatting pass (`t109-suite2.log`). 443 on #108's tree, so **+9**, all nine in `goon-core` |
          | `cargo clippy --workspace --all-targets` | **passed** — exit `0`, **4 warnings**, all four the pre-existing lines in `companion.rs:58`, `video.rs:463`, `videothumb.rs:231` and `:245` (`t109-clippy.log`, `t109-clippy3.log`). No new warning |
          | `rustfmt --edition 2021` over the four files this card touched | first pass: **18 hunks sat on lines this card added** (`t109-fmt.log`) — 13 in `db.rs`, 5 in the probe. The same four files taken from HEAD print **0 hunks** (`t109-fmt-head.log`), so those 18 were this card's and not the crate's shape. Applied with `--config newline_style=Unix` so the LF files stayed LF (CRLF 0 → 0), and rustfmt now prints **0 hunks** for all four (`t109-fmt2.log`), then both suites were run again against that tree |
          | `node tools\char-audit.js` | **passed** — exit `0`, 159 file(s), CLEAN, before and after the formatting pass |
          | `node tools\plan-refs.js` | exit `1`, as it is at HEAD by design: **354** citations — 15 definition-in-range, 17 name-in-range, 113 failed, 209 not measured. Nothing here was repaired |
          | `npm run build`, then `npx svelte-check` | **not measured** — `git diff --name-only` for this card names no file under `apps\`, so the bundle a clip plays is still the one #108 measured. Nothing was rebuilt for this card, and this row says that rather than calling it green |

          **Every new check, shown able to fail.** Each line changes one shipped rule on purpose,
          runs `cargo test -p goon-core --lib`, and puts the file back; the harness compared a
          SHA-256 of each file before and after and every restore is **byte for byte**
          (`t109-inj-*.log`, table in `t109-injections.txt`). Cargo's own
          `error: test failed, to rerun pass -p goon-core --lib` line is in each log, so a failure
          is cargo's and not the harness's. The tree after the run is the tree before it.

          | the rule broken on purpose | what the suite answered |
          | --- | --- |
          | `nullable()` says a tag count can be missing | **1 failed** (228 passed) — `query::a_tag_count_order_carries_no_unmeasured_term`, which pins the order at exactly two terms and keeps the `IS NULL` arm where it belongs |
          | `default_dir()` flips the bare spelling to smallest-first | **9 failed** (220 passed) — `a_sort_spec_spells_keys_and_directions_in_order`, `a_sort_without_a_direction_means_the_fields_own`, `a_tag_count_order_reads_its_index_and_sorts_nothing`, `the_thin_end_of_the_library_comes_first`, and five of #97's fact-order checks, which read the same default |
          | v13 indexes v16's column (live five-key list instead of the frozen four) | **110 failed** (119 passed) — every test that opens a vault, on `no such column: fact_tags` inside the v13 statement batch. This is the failure the frozen `FACT_SORT_KEYS_V13` exists to prevent, seen happening |
          | the trigger stops holding the one definition (`SET fact_tags = 0`) | **5 failed** (224 passed) — `the_tag_count_triggers_hold_the_one_definition`, `the_kept_tag_count_follows_every_way_a_link_moves`, `the_fact_key_columns_answer_the_definitions_row_by_row`, `the_thin_end_of_the_library_comes_first`, `a_vault_that_predates_the_tag_count_ends_up_fully_indexed` |
          | the two count indexes are never created (`fact_index_ddls()` reads v13's four) | **1 failed** (228 passed) — `every_fact_order_has_an_index_in_its_own_shape`, which counts the ten shipped indexes |
          | v16 keeps the column but skips **its own** pair (`fact_index_ddls_for(&[])`) | **6 failed** (223 passed) — `a_tag_count_order_reads_its_index_and_sorts_nothing`, `a_vault_that_predates_the_tag_count_ends_up_fully_indexed`, `dropping_the_tag_pair_moves_no_answer`, `every_fact_order_has_an_index_in_its_own_shape`, `the_fact_indexes_change_nothing_a_reader_sees`, `v13_adds_the_indexes_to_a_vault_that_predates_them` |
          | the update trigger watches `tag_id` instead of `item_id` | **2 failed** (227 passed) — `the_kept_tag_count_follows_every_way_a_link_moves` (a link handed to another item keeps a stale count on both items) and `the_tag_count_triggers_hold_the_one_definition` |

          The nine new checks themselves, in one line each: the order is two terms and reads its
          index (`a_tag_count_order_reads_its_index_and_sorts_nothing`,
          `a_tag_count_order_carries_no_unmeasured_term`); the thin end is the first block and the
          walk is monotone at three page limits (`the_thin_end_of_the_library_comes_first`); every
          way a link moves is followed, with foreign keys on (`the_kept_tag_count_follows_every_way_a_link_moves`);
          the trigger bodies *are* the one definition (`the_tag_count_triggers_hold_the_one_definition`);
          a vault rewound to before the column ends up with all ten indexes, idempotently, and uses
          its own new one (`a_vault_that_predates_the_tag_count_ends_up_fully_indexed`); a raw row
          with no writer still answers 0 and refuses NULL
          (`the_tag_count_column_cannot_answer_missing`); dropping the pair moves no answer
          (`dropping_the_tag_pair_moves_no_answer`); and the box takes the word in both views
          (`the_box_takes_sort_tags_in_both_views`).

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | that a person finds the thin items faster | there is no sort menu; the word exists in the box and the order works, and nobody measured a hand reaching for it |
          | a real vault's count distribution | the numbers above are the fixture's. A scraped library has a longer tail of 1-tag and 2-tag items, and a bigger tie block is where a cursor is most likely to be wrong |
          | SQLCipher | the probe is plaintext SQLite; every number here is a floor |
          | a dedupe that re-homes thousands of links at once | the write study moves 500 links in and back out. A merge of 20 000 links pays the same per-link cost 20 000 times, and nobody timed that shape |
          | the tag rail and `has:tags` against the new column | both still count the links themselves. They agree with the column at 100 k rows (drift 0) and do not read it, so a drift would show up in the count check, not in the rail |
          | `sort:tags` under a tag on a live site | the order still sorts there (table above), and #97's live-page note stands: rule34 and e621 answers were not measurable from this box |
          | whether the order should be offered as a chip next to the tag rail | a rule nobody has asked for |

79. **Does a length filter cost what a name search costs, and does typing it stop the app**
          (#111: *"`length:>1s` on a normal library stops the app for several seconds … Want: a
          duration filter costs about what a name search costs"*).

          **What was measured.** Two halves, kept apart because they are two claims — slow SQL and
          a frozen app are different failures, and one can be true while the other is not.

          | half | where | state |
          | --- | --- | --- |
          | the SQL under the term, on the card's own fixture | `filter_scale_probe`'s `GOON_SCALE_LENGTH_FILTER_ONLY` section (`t111-probe1.log`, `t111-probe4.log`, exit `0`) | **measured** |
          | the running app, typed into the real box | `tools\length-filter-probe.js`, app identifier `dev.goonflow.probe`, started beside the instance already on this box (`t111-app5.log`, exit `0`) | **measured** |

          **The fixture's own duration shape, printed before any timing** — 100 000 items,
          1 000 000 `item_tags` rows, built in 37 791 ms, db 144 MiB, plaintext SQLite: of
          80 000 media items, **62 501 answer a length** and 17 499 answer nothing at all;
          62 500 answer more than 1 s, and one row sits at exactly 1000 ms, so it answers
          neither end. The kept value is the larger of 10 001 `media` rows and 80 000 `sources` rows.

          **What the term compiles to** — and this is the part the card did not guess:

          | spelling | the statement that ships | matches | page p50 | total p50 | page+total p50 |
          | --- | --- | --- | --- | --- | --- |
          | `length:>1s` | `items.fact_duration_ms > ?`, one bind (`1000`) | 62 500 | **0 ms** | **17 ms** | **18 ms** |
          | `type:video length:>1s` | the same column, plus the extension term | 14 193 | 7 ms | 69 ms | 77 ms |
          | `length:<1s` | `EXISTS (… FROM media …) OR EXISTS (… FROM sources …)`, two binds | 0 | 177 ms | 154 ms | **327 ms** |
          | `big_breasts` (the name search the card prices against) | `MULTI-INDEX OR` over the tag postings | 64 092 | 206 ms | 91 ms | **297 ms** |

          So the term the report names costs **18 ms** where the name search costs **297 ms**: on this
          machine, on the card's fixture, the duration filter is already inside the card's "want", and
          the SQL half does not account for a freeze measured in seconds.

          **The asymmetry, found by the check rather than by reading.** The two ends of one fact do
          not compile the same way. `>1s` reads the kept column; `<1s` walks `media` and `sources`,
          because "is **any** copy shorter than a second" is not a question a column that keeps one
          copy can answer — the fixture proves it, because its one 1000 ms row is under the kept
          column's count and under neither end's answer. The walk is 18 times the price of the
          column read and it is paid whether or not anything matches, so the expensive spelling is
          not the one the report typed.

          **Six sentences the numbers rest on, printed before them and shown able to fail**
          (`length_filter_ship_shape`): the far end reads `items.fact_duration_ms` and no other
          table; one second binds as 1000 ms; the two ends compile differently, with two binds on the
          walk; `length:` reports `FactKey::Duration` as unmeasured, so a zero total is never an
          answer; `length:>1s` answers exactly the items whose kept duration is over one second
          (62 500 against 62 500); `length:<1s` answers nothing here because no copy is that short,
          and it walks both tables to find that out. Each one was broken on purpose in turn — the
          column read aimed at a column that does not exist, the bind aimed at two values, the walk
          aimed at a third bind, the duration fact read as `Pixels`, the far end expected to answer
          one item more, the near end expected to answer one item — and **all six broke the run**
          (each `t111-inj-*.log` exited `101` with its own printed `failed` line naming the exact
          check, e.g. `one second binds as 1000 ms — bound values: 1000`); after every break the
          file was restored byte for byte and its SHA-256 is the digest it started with
          (`a5a6fe21…`), and the clean gated section re-ran from the restored bytes to exit `0`
          (`t111-probe4.log`).

          **The app half, in the shipping runtime.** A copy of the release exe (commit `df87870`)
          with app identifier `dev.goonflow.probe`, started beside the instance already on this box
          and **proved to be this run's window before anything was typed**: the page named
          `dev.goonflow.probe` and an `appData` folder inside the probe's own scratch. It built a
          throwaway vault of 600 real files — 300 written 30 s MP4s and 300 real 320×200 PNGs —
          through the app's own import commands, then ran *Measure my files*: `measure_files`
          answered in **2 850 ms** (2 830 of it reading 300 on-disk originals), and `facts_status`
          said nothing pending 2 ms later. With facts in, the app's own statements answer
          `length:>1s` 300, `length:<1s` 0, `type:video` 300, `ext:png` 300, `width:>1` 300,
          `has:thumb` 300, `needsFacts` false everywhere.

          The page was then timed two ways. As the commands the view calls (one page of 300 rows,
          the same page paired with its total, *Select all*, and the tiles that page asks for):

          | case | page | page+total | select-all | the tiles that page asks for |
          | --- | --- | --- | --- | --- |
          | `length:>1s` | 7 ms | **7 ms** | 8 ms | none — these rows carry no thumb (see *Not measured*) |
          | `type:video length:>1s` | 10 ms | 10 ms | 8 ms | none |
          | `length:<1s` | 13 ms | 15 ms | 7 ms | none (0 rows) |
          | `width:>1` / `ext:png` / `has:thumb` | 7–10 ms | 7–9 ms | 7–13 ms | **1598 / 1606 / 1612 ms for 300 tiles, 27 001 328 B** |

          And typed into the real box, with the view's own 300 ms debounce, while a 20 ms heartbeat
          ran in the page and `FREEZE_MS = 500` was stated before any number was taken: the debounce
          ticked 423–437 ms after the last keystroke, Enter answered in 11–24 ms, the count line read
          *"300 matches · 600 in the library"*, the empty line read *"Nothing matches
          `length:<1s`."* — and the **worst gap across every typed case was 13 ms** (baseline before
          typing: 2 ms), with the page reporting itself visible the whole time and the
          `requestAnimationFrame` arm kept separate from the timer arm (worst frame 18 ms). The
          verdict *"no case stopped the page's main thread for 500 ms or more"* **passed**, and the
          run exited `0`. **The reported freeze did not reproduce** in the shipping runtime at 600
          items on this machine — which is a measurement, not a refutation of the report: see below.

          **Not measured, said out loud.**

          | what | why |
          | --- | --- |
          | the reporter's own machine and library | one report, no access. The card's fixture is 100 k items and the app half is 600; neither is theirs, and nothing here names a cause for the seconds they saw |
          | a big library **inside the running app** | the 100 k shape was measured in the database only. The app half is 600 items because a 100 k vault would spend most of the run building the vault, not measuring the page |
          | the tile path under `length:` itself | the fixture's 300 video rows are path-tracked originals with no thumb (the import reported `withThumb` 0), so the length cases had nothing to fetch; the 300-tile batch over the real command bridge was measured on the image cases instead |
          | the tile *paint* | printed, not judged: the grid's `<img loading="lazy">` means "300 of 300 show a tile" is not what the view promises |
          | `length:` under a tag (`big_breasts length:>1s`) | not asked in this run |

          **Gates.**

          | check | state |
          | --- | --- |
          | `filter_scale_probe`'s gated section | **passed** — `GOON_SCALE_LENGTH_FILTER_ONLY` exited `0` re-run *from the restored bytes* after the injection pass (`t111-probe4.log`), and its six shape checks were each broken on purpose and **all six broke the run** (above); every restore byte for byte, digest `a5a6fe21…` unchanged |
          | `tools\length-filter-probe.js` | **passed** — exit `0`, four verdicts (`t111-app5.log`); its eleven rendered page-side strings are separately proven to parse as the page sees them (`pageparse111.js`), and the freeze verdict is **shown able to fail**: a deliberate 700 ms block recorded a **681 ms** gap and printed `failed` against the same 500 ms line (`t111-hbfail3.log`) |
          | `tools\run-test.ps1 -tag m111` (workspace) | **passed** — exit `0`, **453 passed / 0 failed / 16 ignored** (`tools\cargo-test-m111.log`). 452 on #109's tree plus one test, and that one is #82's card, recorded there — this card adds **no** cargo test: its checks are the probe's own shape section and the node probe |
          | `cargo clippy --workspace --all-targets` | **passed** — exit `0`, **4 warnings**, all four the pre-existing lines in `companion.rs:58`, `video.rs:463`, `videothumb.rs:231` and `:245` (`m111-clippy.log`). No new warning |
          | `rustfmt --edition 2021 --check` over `filter_scale_probe.rs` | **passed** — exit `0`, 0 hunks (same run as #82's two files) |
          | `node tools\char-audit.js` | **passed** — exit `0`, CLEAN both over this card's exact tree (160 file(s), `char-audit-m111b.log`, `char-audit-m111c.log`) and before it (159, `char-audit-post.log`); after this card's commit the probe script counts as tracked and the tree re-audits 161 file(s), CLEAN (`char-audit-m82.log`) |
          | `node tools\plan-refs.js` | exit `1`, as it is at HEAD by design: **354** citations — 15 definition-in-range, 17 name-in-range, 113 failed, 209 not measured (`m111-planrefs.log`). Nothing here was repaired |
          | `npm run build`, then `npx svelte-check` | **not measured** — this card touches no file under `apps\`: the probe is `crates\goon-core\examples\` and the live probe is a node script, so the bundle a clip plays is untouched |

80. **Does an enriched bookmark keep the pictures the page named, so there is something to
          store later** (#82: *"An enriched bookmark gets a tile and tags, but never the pictures
          the page offered"*).

          **What shipped.** One line on the bookmark import's enrichment path
          (`bookmarks.rs:347`): after `apply_meta` writes the tile, the tags and the item row,
          `ingest::remember_candidates(conn, &p.item_id, &meta.images)` puts the page's named
          picture urls on the item's Sources list — the third production call site, after the clip
          path and #73's Re-fetch door. Names only: nothing is downloaded, no bytes move, and #53's
          one-deliberate-download rule is untouched. Two derives came with the line
          (`Debug` on `BookmarkReport` and `FailureDetail`) because the new test's first assert
          prints the report; no behavior rides on them.

          **The check, and what it pins** (`an_enriched_bookmark_keeps_the_pictures_the_page_named`,
          in `bulkstore.rs`'s tests — the same fixture host and the same real f95 adapter #73's
          tests use, so the route under test is the shipped import, not a hand-built call):

          | what it asserts | what that means |
          | --- | --- |
          | the two pictures the page named are on the item, **in the order it named them** | the list survives the import — the whole card |
          | both candidates answer `stored_at` NULL | candidates are names, not downloads |
          | the item holds no original (`vaulted` false) | the import named pictures; it did not bring their bytes |
          | `classify_item` answers `Action::Picture` for the row | a *Store selected* press has something to act on, instead of refusing that the item offers nothing |
          | the fixture's request log: the thread was asked **exactly once**, and every url asked was the thread or one of the two pictures it named | remembering the list costs one page read for one bookmark, and no request wandered outside the page's own names |

          **Shown able to fail.** The pinned line was deleted on purpose and the test re-run: it
          panicked on exactly the first assertion — `assertion left == right failed: the two
          pictures the page named are on the item, in the order it named them`
          (`bulkstore.rs:3774`, `FAILED`, exit `101`, `t82-break.log`). The file went back **byte
          for byte** — SHA-256 `d8fb160f…` identical before the break and after the restore — and
          the same test then answered `1 passed; 0 failed`, exit `0` (`t82-good.log`,
          `t82-fixed.log`). An earlier attempt died on its own compile error instead
          (`BookmarkReport` had no `Debug` for the assert's `{report:?}`): the good tree must build
          before a break means anything, which is why the derives ship with the line.

          **Gates.**

          | check | state |
          | --- | --- |
          | | the test on the good tree | **passed** — `cargo test -p goonflow-desktop --lib an_enriched_bookmark_keeps` answered `1 passed; 0 failed`, exit `0` (`t82-good.log`) — after an earlier attempt died on its own compile error (`BookmarkReport` had no `Debug` for the assert's `{report:?}`), which is why the derives ship with the line |
          | the break and the restore | **passed** — pinned line deleted: the test panicked on exactly the first assertion, `FAILED`, exit `101` (`t82-break.log`); file back **byte for byte** (SHA-256 `d8fb160f…` identical before the break and after the restore): `1 passed; 0 failed`, exit `0` (`t82-fixed.log`) |
          | `tools\run-test.ps1 -tag m111` (workspace) | **passed** — exit `0`, **453 passed / 0 failed / 16 ignored** (`tools\cargo-test-m111.log`): 452 on #109's tree plus this card's one test |
          | `cargo clippy --workspace --all-targets` | **passed** — exit `0`, **4 warnings**, all four the pre-existing lines (`companion.rs:58`, `video.rs:463`, `videothumb.rs:231`, `:245`) — `m111-clippy.log`. The test and the two derives add none |
          | `rustfmt --edition 2021 --check` over `bookmarks.rs` and `bulkstore.rs` | **passed** — exit `0`, 0 hunks |
          | `node tools\char-audit.js` | **passed** — exit `0`, 161 file(s), CLEAN, run twice over this card's tree (`char-audit-m82.log`, `char-audit-m82b.log`); the 161st file is `tools\length-filter-probe.js`, #111's probe script now counted as tracked |
          | `node tools\plan-refs.js` | exit `1`, as it is at HEAD by design: **354** citations — 15 definition-in-range, 17 name-in-range, 113 failed, 209 not measured (`m111-planrefs.log`). Nothing here was repaired |
          | `npm run build`, then `npx svelte-check` | **not measured** — this card changes no `.svelte` or `.ts` file; the Rust it changes under `apps\desktop\src-tauri\src\` is compiled by the suite and clippy rows above | |

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | how many items in a real library arrive by bookmark import rather than by clip | the card's P1-or-P2 question; nobody has measured it, and this fix does not make the number measurable |
          | *Store selected* actually getting the picture faster or cheaper for an imported row | the card's promise is that Store has something to act on; the acting is #73's download path, unchanged here |
          | a live f95 page | the adapter runs against the fixture host, as every test in this module does; a live page's attachment shape is not measurable from this box |

81. **Do the meta tags show as named predicates with real numbers, at a measured cost**
          (#110: *"a meta-tag surface — the same computed predicates shown where tags are
          shown, each with the number of items it matches, each clickable into the query
          box"*).

          **What shipped.** No new spelling and no new wire: every row is a term the query box
          already parses, and every number rides the same `filter_suggest` path the tag rows
          ride — the standing ruling at `lib.rs:1741-1746` (*"a second wire carrying the same
          five numbers would be a facet badge under another name"*) is why there is no chips
          panel and no rail.

          | piece | what it is |
          | --- | --- |
          | `query::computed_bands` | the fixed bands `size:>100mb` `size:<1mb` `length:>1m` `length:<10s` `width:>1920` — Media view only; the Games view has no originals to size, length or widen |
          | `query::COMPUTED_SET` | the whole offered set in one list: the nine closed values of `type:`/`has:`/`stored:` plus the five bands. The scale probe prices **this** list and a unit test pins its agreement with `closed_values` and `computed_bands`, so the probe cannot quietly price a set the box stopped offering |
          | `db::count_candidates` | the whole box in **one grouped read** — `SUM(CASE WHEN (candidate) THEN 1 ELSE 0 END)` over the same `planned_where` fragments the grid runs, `status_counts_matching`'s shipped pattern applied to the parser's own fragments. Enter runs `WHERE scope AND (base) AND (candidate)`; this runs `CASE WHEN (candidate)` over exactly those rows, so the row's number is Enter's number by construction (invariant 27) |
          | `db::suggest` arms | `type:`/`has:`/`stored:` values and the three band keywords count while the value is still untyped; a half-typed number keeps its owner's digits (#76's ruling stands — bands complete nothing); a zero-answer row drops (the dead-end-chip rule); minus keeps every row through the grammar's contrary arm |
          | the dropdown | `Suggestion` kind `"computed"`; a caption "computed — facts of this vault" before the first group row; click and keyboard rules unchanged (`completeToken` closes the token with a space, like every other kind) |

          **The cost story is why the read is grouped.** The first probe run priced the honest
          but naive shape — one `count_matches` per row — and said `big_breasts type:` opened
          the dropdown at **1 087 ms**: the base query scanned three times for three rows. The
          grouped read does the same agreement in one scan; the before/after table is under the
          cost heading below, both halves measured on the same 100 k fixture and machine.

          **The checks, and what they pin** (`db.rs` tests; the fixture answers
          `type:video`=1 `type:image`=1 `type:gif`=1 `size:>100mb`=1 `size:<1mb`=2 `length:>1m`=1
          `has:tags`=2 `width:>1920`=0):

          | test | what that means |
          | --- | --- |
          | `the_meta_tag_bands_are_whole_predicates_named_once` | every band parses to a selecting term with no sort attached; `height:` and `ratio:` get **no** band because no fact column backs them — inventing a band would be inventing a fact; the Games view gets none |
          | `the_computed_set_is_what_the_box_offers_and_nothing_else` | `COMPUTED_SET` equals `closed_values` plus `computed_bands` both ways — nothing measured that the box never offers, nothing offered that the probe never measured |
          | `a_box_with_no_value_typed_offers_the_facts_with_real_numbers` | every row wears the fixture's real number; `width:` answers **none** here, so the honest list is empty, not a row wearing a 0 |
          | `every_number_on_the_candidate_list_is_the_number_enter_prints` | nine boxes, every counted row retyped as base+token and counted through `count_matches` — two code paths, one agreement per row (invariant 27 run, not promised) |
          | `a_band_counts_the_query_typed_and_not_the_library` | under `female:big_breasts` only `size:>100mb` survives at its scoped 1; `size:<1mb` is gone because its scoped count is 0 |
          | `the_games_view_gets_no_bands_and_only_facts_it_can_answer` | the media boxes are empty in Games; `stored:link` answers a real 1 there — the same honesty rule, applied to the facts that view actually holds |
          | `minus_keeps_the_meta_tags_and_their_numbers_countable` | `-type:` offers all three values with the minus and a number each, through the grammar's contrary arm |

          Three first-run assertions were **failed** by measured reality and then fixed *to* the
          measurement: `size:<1mb` answers 2, not 1 (the clip's 900 KB container is a measured
          size and the band counts it like any other row); `Plan::sort` always carries the
          grid's newest-first order, so the band test dropped its "`plan.sort` is empty" assert
          as testing the API rather than the band; and `stored:link` honestly answers 1 in the
          Games view, so the empty-Games assertion shrank to the facts that view cannot answer.

          **Scale probe** — `filter_scale_probe.rs` has a gated section,
          `GOON_SCALE_META_TAG_ONLY`, whose honesty checks run **before** any cost is quoted,
          each printing its own `passed`/`failed` line: 27 counted rows across 13 boxes equal
          Enter's own answer; no row wears a 0; every set member is on the list with its own
          number when it answers and absent when it answers none; four scoped bands wear the
          scoped number; a half-typed value is left alone; the Games view offers no media band.
          All **passed** on the 100 k fixture (80 000 media items: 70 000 with a size,
          62 501 with a duration, 65 000 with a width). Cost, p50 (p95) over 5 reps:

          | box | one read per row | grouped | rows |
          | --- | --- | --- | --- |
          | `sort:` — grammar, no number | 0 ms | 0 ms | 9 |
          | `width:` | 30 ms (36) | 31 ms (31) | 1 |
          | `has:` | 209 ms (219) | 180 ms (183) | 2 |
          | `size:` | 338 ms (339) | 320 ms (324) | 2 |
          | `length:` | 338 ms (362) | 320 ms (344) | 2 |
          | `-size:` | 331 ms (358) | 310 ms (312) | 2 |
          | `type:` | 432 ms (462) | 356 ms (357) | 3 |
          | `-type:` | 473 ms (485) | 350 ms (353) | 3 |
          | `stored:` | 570 ms (597) | 468 ms (483) | 4 |
          | `big_br` — #95's prefix read, the box's old bill | 320 ms (326) | 326 ms (331) | 1 |
          | `big_breasts size:` | 762 ms (767) | 572 ms (577) | 2 |
          | `type:video length:` | 326 ms (338) | 207 ms (215) | 2 |
          | `big_breasts type:` | **1 087 ms (1 092)** | **592 ms (647)** | 3 |

          p50, p95 in brackets; 5 reps per box, the same budget #95's section uses
          (`m110-metaprobe.log`, `m110-metaprobe2.log`). The grouped read did **not** reach the
          `sort:`/`width:` floor — the `EXISTS` walk over `media` is the same work either way,
          one pass instead of three — so the worst box open on a 100 k-item library is
          **592 ms**, of the same size as the 326 ms the box already pays for `big_br` today.
          Any call that a real vault feels fast is a different claim: see *Not measured*.

          The keystroke ladder keeps the bill honest about *when* it is paid: typing `size:`
          costs **11 ms** for `s`, `si`, `siz` and `size`, and **336 ms** on the colon — the box
          open — where the grouped read lives. The running app is **not** measured in this
          section and says so in its own log.

          **Shown able to fail.** Three buffer-level breaks, each restored byte for byte:

          | break | what fired |
          | --- | --- |
          | A — the grouped read replaced by `vec![None; …]` (no numbers) | `a_box_with_no_value_typed…`, `minus_keeps…`, `the_games_view…` **failed**, exit `101` (`m110-injA.log`); file restored byte for byte, digest `289204f1bd8f` identical before and after (the doc-comment fix to 592 ms landed after this round, so the file's digest moved once, on purpose, after the restore) |
          | B — `size` bands emptied in `query.rs` | `the_meta_tag_bands…`, `the_computed_set…`, `a_box…`, `a_band_counts…` **failed**, exit `101` (`m110-injB.log`); digest `5d65877e9c65` identical before and after |
          | C — the grouped sum off by one (`Some(n + 1)`) | `every_number_on_the_candidate_list_is_the_number_enter_prints` **failed** with three others, exit `101` (`m110-injC.log`) — the invariant-27 equality fires on a *lying* number, not just a missing one; digest `289204f1bd8f` identical before and after |
          | C again, under the gated probe | the honesty check's **first** line printed its own `failed` — `type: → type:video shows 15605, Enter answers 15604` — and the run stopped before quoting any cost, exit `101` (`m110-metaprobe-inj.log`) |

          **Gates.**

          | check | state |
          | --- | --- |
          | `cargo test -p goon-core --lib` | **passed** — 236 passed / 0 failed / 3 ignored (`m110-core3.log`), the seven #110 tests among them, re-run after the clippy fix and the formatting pass |
          | `tools\run-test.ps1 -tag m110` (workspace) | **passed** — exit `0`, **460 passed / 0 failed / 16 ignored** (`tools\cargo-test-m110.log`): #111's tree had 453, plus exactly this card's seven tests |
          | `cargo clippy --workspace --all-targets` | **passed** — exit `0`; the only warnings are the **pre-existing four** desktop lines (`m110-clippy2.log`). The first gate run caught **one new warning in this card's code** (a collapsible `if`); it was fixed by folding the guard into the match arm, and `goon-core` then answered warning-free |
          | `rustfmt --edition 2021 --check` over `query.rs`, `db.rs` and `filter_scale_probe.rs` | **passed** — exit `0`, **0 hunks** (`m110-fmt2.log`). The first run found 10 hunks, all in this card's new code; they were formatted, and the suite above re-run over the formatted tree |
          | `npm run build`, then `npx svelte-check` | **passed** — build exit `0`; svelte-check **0 errors and 0 warnings** (`m110-webbuild.log`, `m110-sveltecheck.log`) |
          | `node tools\char-audit.js` | **passed at the moment it was run** — exit `0`, **161 file(s), CLEAN** (`m110-charaudit.log`). That run predates the doc insert, and it should not have been the last one: item 81 as committed carried a set-union sign (U+222A) outside the allow-list, so `629768e` landed with char-audit **failing**. Item 82 caught and fixed it — char-audit is a gate on the commit, not on the code alone |
          | `node tools\plan-refs.js` | exit `1`, as it is at HEAD by design: **354** citations — 15 definition-in-range, 17 name-in-range, 113 failed, 209 not measured (`m110-planrefs.log`). Nothing here was repaired |

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | the dropdown in the running app (keystroke feel, caption pixels, click path on screen) | this card measured the SQL and the wire halves; the screen half needs the live build, and saying "the box feels fast" without measuring it is the claim this repo refuses |
          | real-vault fact density | the fixture answers every fact on most rows; a vault where 90 % of items are unprobed will answer the same *honest* numbers (NULLs match neither end, #111's shape), but the p50 table is the fixture's, not that vault's |
          | `circle:` and `rating:` counts | not in the shipped set — `circle:` is an open set discoverable by typing and `rating:` has no fixed band the card named; neither got an invented row |

82. **Does a panic-key check know its own keystroke arrived?**
          (#113: *"four checks decide panic-key behaviour by watching the app's window or
          its stderr, and not one of them proves the keystroke actually arrived"*).

          **What shipped.** One shared landing check, `tools/panic-key-landing.ps1`, dot-sourced
          by the four injectors instead of four copies of the rule (#70's drift lesson). The
          witness is the app itself: its hotkey handler writes `panic hotkey event:` to stderr
          for every real event, tap or hold. No such line means the injected key never reached
          that instance, so the only honest state is **not measured** (exit `4`) — never a fail
          about the app, and never a pass.

          | check | what it printed before | what it prints now |
          | --- | --- | --- |
          | `panic-tap-test.ps1` | `PANIC TAP FAIL: tap hides = False`, exit `1`, on a run where no key arrived | `NOT MEASURED: the keystroke never reached the app, so the hide path was never asked - this is not a statement about the app`, exit `4`; FAIL is kept for a tap that did land and did not hide |
          | `close-exit-test.ps1` Q2 | `Q2 verdict : fail` → `verify-artifact` step 2 FAIL → whole run `VERDICT: FAILED` | `Q2 verdict : not measured`, and **Q3 with it** — Q3 asks whether the *hidden* window comes back, and a window that was never hidden cannot come back. Before #113 that same run printed `Q3=pass`, a green for a reveal that never happened |
          | `panic-stale-test.ps1` | `STALE-WATCHER PASS` with **no exit statement at all**, so a locked session read green about a nuke that was never attempted | `STALE-WATCHER NOT MEASURED`, exit `4`; `PASS`/`FAIL` now carry exit `0`/`1` |
          | `panic-hold-test.ps1` | `PANIC HOLD INCONCLUSIVE`, exit `0` | `PANIC HOLD NOT MEASURED`, exit `4`; with the key landed, a missing `crypto-erasing` line is a real `FAIL`, exit `1` |

          **Both paths measured, in the same hour, on the same exe (`298A37D9…`, tip `629768e`).**
          The session changed state in the middle of the round, so both halves are real
          measurements rather than a simulation:

          | run | keystroke (measured from the app's own log) | `seen now` (an observation, not a cause) | verdicts |
          | --- | --- | --- | --- |
          | all four checks, 20:2x | **no `panic hotkey event` line at all** | `LockApp (pid 3804), LogonUI (pid 2148)` | tap/stale/hold `NOT MEASURED` exit `4`; close-exit `Q1=pass Q2=not measured Q3=not measured`, exit `4` |
          | all four checks, 20:4x | `landed` — `Pressed`/`Released` pairs, `panic tap: locking + hiding` | `LockApp (pid 3804)` | `PANIC TAP OK` exit `0`; `Q1/Q2/Q3 = pass` exit `0`; `STALE-WATCHER PASS` exit `0`; `PANIC HOLD OK (escalation observed…)` with `panic hold: crypto-erasing vault` in the log, exit `0` (no vault beside the scratch copy, so the nuke is a no-op) |

          **Shown able to fail.** Two buffer-level breaks, each restored byte for byte
          (digests `1115f7cbc363`, `e58c3307ad49`, `a0ed5535a001`, `1a2de75e89ac` identical before
          and after):

          | break | what fired |
          | --- | --- |
          | A — all four landing guards told to ignore their evidence (`$landed = $true`) | panic-tap went back to `FAIL` exit `1`; close-exit to `Q2=fail` exit `1`; **panic-stale went back to `PASS` exit `0`** — the false green restored on demand, which is what proves the guard was the only thing refusing to call it; panic-hold to `FAIL` exit `1` (`m113-*-inj.log`) |
          | B — only close-exit's Q3 gate disabled | `Q1=pass Q2=pass Q3=pass`, **exit `0`** — the exact false green #113 closed (`m113-closeexit-injB.log`). The landing check still reported `landed`, so the green came from Q3 asking no question |

          **Gates.**

          | check | state |
          | --- | --- |
          | PowerShell parse of all five files (`System.Management.Automation.Language.Parser`) | **passed** — 0 parse errors in `panic-key-landing.ps1`, `panic-tap-test.ps1`, `close-exit-test.ps1`, `panic-stale-test.ps1`, `panic-hold-test.ps1` |
          | working-copy line endings of the same five | **passed** — CR bytes = 0 in all five; `verify-artifact` step 4c agrees (no tracked working copy is CRLF or mixed) |
          | `node tools\char-audit.js` | **passed** — exit `0`, **161 file(s), CLEAN** (`m113-charaudit3.log`), after the fix. And this is the gate that caught item 81's set-union sign (U+222A): #110 ran the audit **before** its doc insert, so `629768e` shipped with the audit failing on one doc line (`m113-charaudit.log` is that failing run, exit `1`) |
          | `tools\run-test.ps1 -tag m113` (workspace) | **passed** — exit `0`, **460 passed / 0 failed / 16 ignored** (`tools\cargo-test-m113.log`). The first attempt at this gate was killed by the caller's own 300 s timeout and is reported as not measured, not as a pass |
          | the four checks, honest run with the keystroke landing | **passed** — exit `0` ×4, lines quoted above (`m113-tap.log`, `m113-closeexit.log`, `m113-stale.log`, `m113-hold.log`) |
          | the four checks, honest run with no keystroke | **not measured** — exit `4` ×4, as designed; the checks refused to answer (`m113-*.log` first round) |
          | `tools\verify-artifact.ps1` on the artifact | **failed, and it was the measurement that started this card** — before #113, a locked session produced `checks: 9 passed, 2 failed` / `VERDICT: FAILED`, exit `1`, both failures the panic-key steps. After #113, the same exe (`298A37D9…`) in a session where the key landed: **9 passed, 0 failed, 2 not measured** — steps 0/1/2/3a/3b/4a/4b/4c/4e passed, and the two not-measured rows are the attribution rows, dirty only because these five tool files were uncommitted at that run |

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | *why* the keystroke stopped arriving | measured: the session's foreground window was `LockApp`, `LogonUI` was running, and the app logged no hotkey event. The mechanism between those two was not observed, and the checks now refuse to guess |
          | whether a locked session can ever be measured for hide behaviour | the checks report `not measured` there; nobody has measured a way to inject a global hotkey that survives it |
          | a real-vault panic tap | every run here used a scratch copy with no `flow.cfg` beside it, so `nuke_core` is a no-op; the erase path is never exercised against a real vault by these checks |

83. **Does the panic-tap check refuse a real vault the way its siblings do?**
          (#115: *"the tap path is not a cosmetic hide - it ends the vault session, and can
          scrub"*).

          **What shipped.** `tools\panic-tap-test.ps1` gained the guard the other two panic
          checks already had, placed before it starts anything:

          ```
          ABORT: a vault is attached beside <exe>. Copy the exe somewhere without
          flow.cfg and pass that with -Exe.
          ```

          | why the tap is not harmless | measured from |
          | --- | --- |
          | the bare default target is the shipping exe (`-Exe` defaults to `target\release\GoonFlow.exe`) | `panic-tap-test.ps1:20` |
          | that exe really does carry a library (`flow.cfg` beside it) | measured: `present: C:\Source\TheGoonFlow\target\release\flow.cfg` |
          | the tap calls `lock_core`, which ends the vault session, then `do_scrub` when the flag is on — hiding is only the visible half | `lib.rs:1498-1509`: `panic tap: locking + hiding`, then *"lock_core ends the vault session, and that is what closes the extra windows: their pages hold decrypted bytes"* |
          | the two sibling checks refuse the same situation already | `panic-hold-test.ps1:17-20`, `panic-stale-test.ps1:18-20` |

          **Shown able to fail, both halves measured, nothing real touched.** The fixture is a
          scratch folder holding a copy of the exe **plus** a `flow.cfg` file whose contents are
          `fixture - never opened`; the guard runs before any process starts, so nothing ever
          reads it.

          | demo | result |
          | --- | --- |
          | honest guard, fixture attached | **fired** — exit `1`, one line printed, no process started (`instances after: 8024`, unchanged from before) (`m115-guard.log`) |
          | guard injected away (`if ($false)`) | the same invocation **walked past it** into the next refusal: `NOT MEASURED: GoonFlow already running (pid 8024) …`, exit `4` — so the guard, not luck, was what stopped demo 1 (`m115-inj.log`). Restored byte for byte, digest `e9a9848db4b2` identical before and after |
          | guard not over-firing on a clean scratch copy | **measured 2026-12-30, passed** — a session with no GoonFlow instance up, a copy of the release exe in `%TEMP%\goon-115-tap` with no `flow.cfg` and no `goonflow-vault` beside it: `PANIC TAP OK (tap hides the window, second tap shows it again)`, exit `0`, and `hotkey : landed`. Its stderr is the part worth keeping: `panic tap: locking + hiding` then `panic tap: revealing 1 window(s)` — the lock path ran in full against a folder holding no vault, which is why the guard sits in front of it |

          **Gates.**

          | check | state |
          | --- | --- |
          | PowerShell parse + working-copy LF of the five panic-check files | **passed** — 0 parse errors, CR bytes 0 in all five |
          | `node tools\char-audit.js` after the doc insert | **passed** — exit `0`, **162 file(s), CLEAN** (`m115-charaudit.log`) |
          | `tools\run-test.ps1 -tag m115` (workspace) | **passed** — exit `0`, **460 passed / 0 failed / 16 ignored** (`tools\cargo-test-m115.log`) |

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | a bare run against the real vault | deliberately not performed: it would end the real vault session to prove that it ends the real vault session |
          | whether scrub-on-lock is on in this build | read from code paths (`scrub_on_lock_flag` → `do_scrub`), never observed at runtime |

84. **Does the smoke step measure the process it launched, or whichever GoonFlow it
          happens to find?** (#116: *"a check that certifies somebody else's process is not a
          check"*).

          **What shipped** (`tools\smoke-release.ps1`). The launched process is kept
          (`$p = Start-Process $Exe -PassThru`), the listener lookup and the stop both use
          **its** pid, and a pid that vanishes right after launch stops the run:

          ```
          NOT MEASURED: pid 8500 exited right after launching - a GoonFlow instance was
          already running, so this copy handed off to it. Anything answered from here on
          comes from a process this run did not start.
          ```

          The reason this matters is the app's own single-instance rule: it is single-instance
          **by identifier, not by folder**, so a copy launched while an instance is already up
          hands off and exits. The old code threw the launched pid away and then asked the OS
          for *"a GoonFlow"*.

          **Shown able to fail — all three runs measured today, with someone's real instance
          (pid 8024) as the foreign one, and that instance never contacted or stopped.** The
          target was a scratch copy in `%TEMP%\goon-116-smoke` with no `flow.cfg` beside it, so
          no library folder was attached. Its HTTP request and both stop calls were replaced by
          prints in the injected run only, so the injection could not read or kill a process it
          did not start.

          | run | result |
          | --- | --- |
          | honest script, an instance already up | **refused** — `NOT MEASURED: GoonFlow already running (pid 8024) …`, exit `4` (`m116-honest2.log`) |
          | start-time refusal disabled, the new pid check honest | **fired** — `NOT MEASURED: pid 8500 exited right after launching …`, exit `4`. The copy really did hand off and disappear, so the check was answering a real hand-off, not an imagined one (`m116-pid.log`) |
          | the old image-name selection, request and stops neutered | **the defect, measured**: `launched pid: 3868; still alive: no - it handed off`, `pid chosen by image name: 8024`, `companion port: 63030`, `WOULD STOP pid 8024 - it was not started here`. The old code had found a foreign instance's listener and was one line from stopping that instance. It printed `SMOKE FAIL` only because the injection replaced the request with a print; the real old code would have read that instance's handshake, and on `TheGoonFlow` + `locked: true` printed **SMOKE OK** for a process it never started (`m116-old.log`) |
          | the foreign instance | `instances before: 8024` … `instances after : 8024` — nothing in any run touched or stopped it |
          | the file after both injections | digest `0f21c824c057` identical before and after; the `.keep116b` / `.keep116c` backups are deleted on restore |

          **Gates.**

          | check | state |
          | --- | --- |
          | PowerShell parse + working-copy LF of the six check files | **passed** — 0 parse errors, CR bytes 0 in all six |
          | `node tools\char-audit.js` after this doc insert | **passed** — exit `0`, **162 file(s), CLEAN** (`m116-charaudit2.log`), and this one ran *after* the insert, which is the rule #110 learned the hard way: its audit ran before its doc edit and the commit shipped one bad doc line. The re-run after filling this row is also clean (`m116-charaudit3.log`) |
          | `tools\run-test.ps1 -tag m116` (workspace) | **passed** — exit `0`, **460 passed / 0 failed / 16 ignored** (`tools\cargo-test-m116.log`) |

          **Not measured, said out loud.**

          | not measured | why it stays open |
          | --- | --- |
          | a full `SMOKE OK` on a clean session | **measured 2026-12-30, passed** — `smoke-release.ps1` bare with nothing up: `companion port: 62616`, `handshake: {"app":"TheGoonFlow","companion":1,"locked":true,…}`, `SMOKE OK`, exit `0` |
          | a real `SMOKE OK` crediting the right process, side by side with a foreign instance | **not measurable, and the row was wrong to ask** — with any instance up this run's copy hands off and exits, so there is no process of the run's to measure. What *was* measured instead, and is the point: with a scratch instance F up and the start-time refusal cut, the shipped code printed `NOT MEASURED: pid 8108 exited right after launching` and left **F alive** (exit `4`); the pre-#116 pid choice, same conditions, printed `SMOKE OK` exit `0` off **F's** listener (63055) and then **stopped F** (pid 12444). Two earlier attempts at that second half are **not measured** — one injection had a `-replace` parse bug, one left a stray brace, and neither printed a verdict |

85. **Does the close-and-exit check stop only the processes it started?** (#114: *"a green
          reading may not be bought by closing a process the check never opened"*).

          **What shipped** (`tools\close-exit-test.ps1`).

          | change | what it does |
          | --- | --- |
          | `$script:mine` filled inside `StartOne` | every pid this run launches is recorded at launch time |
          | the end of the run | stops those pids by number and prints `cleanup: stopped <n> of <m> process(es) this script started`; anything else still running is printed as `left alone (not started here): pid <n> <path>` and survives |
          | the line that used to be there | `Get-Process GoonFlow \| Stop-Process` — GoonFlow **by image name**, which `tools\probe-guard.js` forbids and which `verify-artifact.ps1` already refuses |
          | Q3's verdict | judged on this run's own pids. A foreign instance no longer makes `exactly one process left` this run's question, and the row prints `not measured` with the hand-off observations kept as observations |
          | Q1's no-window branch | was `Stop-Process -Id $p.Id -Force` unguarded; it now tests the pid first and prints `NO titled window - Q1 not measured (the copy handed off to an instance already running, then exited)` and carries on |

          **Why the start-time refusal is not enough.** It runs once, before anything launches.
          An instance that appears after it is alive when the cleanup runs — and `verify-artifact`
          has printed foreign pids in the middle of a verification round (`not started here:
          5424`, `7604`, `3184`), which is exactly when step 2 runs this script.

          **Measured, and it corrected this card's own claim.** The card body said an instance
          that appears after the refusal "is alive when line 251 executes, and dies". Measured
          instead of assumed, and it does not work that way: the app is single-instance **by
          identifier, not by folder**, so a scratch copy launched next to a running instance hands
          off and exits on its own. That run instead died at line 185 —

          ```
          Stop-Process : Cannot find a process with the process identifier 8076.
          ```

          with `$ErrorActionPreference = Stop`, **exit `1`, and not one verdict line printed**. So
          the exposure is narrower than the body claimed, and a second defect came out of the same
          test: with an instance already up, the check did not report `not measured`, it crashed.
          That crash is what Q1's branch above fixes, and it is the measured half of this card.

          **Gates.**

          | check | state |
          | --- | --- |
          | PowerShell parse + working-copy LF | **passed** — 0 parse errors, CR bytes 0 |
          | the start-time refusal | **passed** — refuses while an instance it did not start is up, exit `4` (`m114-refusal2.log`). And its message was **a lie after this fix**: it still said *"this test stops every GoonFlow process it finds at the end"*, which is the line this card deleted. It now states the real reason — single-instance hand-off, plus the panic key being global — and the header note above it is marked as history instead of a promise |
          | `node tools\char-audit.js` after this doc insert | **passed** — exit `0`, **162 file(s), CLEAN** (`m114-charaudit2.log`), run after the insert rather than before it, which is the rule #110 had to learn; the re-run after this row was filled is clean too (`m114-charaudit3.log`) |
          | `tools\run-test.ps1 -tag m114` (workspace) | **passed** — exit `0`, **460 passed / 0 failed / 16 ignored** (`tools\cargo-test-m114.log`) |

          **Not measured, said out loud — and all of it needs a session with no GoonFlow
          instance running**, because a scratch copy only becomes a real second instance when
          nothing is already up.

          | not measured | why |
          | --- | --- |
          | a foreign instance surviving the honest cleanup | **measured 2026-12-30, passed** — a session with nothing up, so the demo could start its own scratch instance F (`%TEMP%\goon-114-own\f`, no `flow.cfg`, pid 2640) and then run the check with its start-time refusal cut. `cleanup: stopped 0 of 3 process(es) this script started` and `left alone (not started here): pid 2640 …`. F was alive afterwards and only the demo stopped it |
          | the ownership filter injected away killing that instance — the proof the filter is load-bearing | **measured 2026-12-30, fired** — the same loop fed by image names instead of `$script:mine`, same conditions: **F was dead afterwards**. What was tried and is **not measured**: the first injection put the check copy in %TEMP% without the helper it dot-sources, so both halves exited `1` on `The term '…\panic-key-landing.ps1' is not recognized` and printed no verdict |
          | Q1's new `not measured` path, end to end | **measured 2026-12-30, passed** — `NO titled window - Q1 not measured (the copy handed off to an instance already running, then exited)`, printed and the run carried on instead of crashing. The global-hotkey risk below is real, which is why this ran only against an instance the demo started itself, never against a person's |
          | Q3's foreign-instance gate shown able to fail | **measured 2026-12-30, passed** — `Q3 verdict : not measured - an instance this script did not start is running, so 'exactly one process left' is not this run's question`, plus `Q3 not started here : pid 2640 … - counted, never stopped`. In the same conditions Q2 read `not measured - the keystroke never reached the app`, which is #113's rule doing its job |
          | the honest run end to end, with nothing else up | **measured 2026-12-30, passed** — `close-exit checks: 3 passed, 0 failed, 0 not measured`, exit `0`, `cleanup: stopped 1 of 3 process(es) this script started` |

86. **Does the MTool recipe hand the game to the tool, or just open the tool?** (#118:
          *"a recipe that opens the tool and hands it nothing reads as success while starting
          nothing"*).

          **What shipped** (`apps\desktop\src-tauri\src\mods.rs`,
          `apps\desktop\src\components\ItemEditor.svelte`, `apps\desktop\src\app.css`).

          | change | what it does |
          | --- | --- |
          | `MtoolHandoff` + `write_pending_cli_launch` | writes the quoted game path + CRLF into `loaders\pendingCliLaunch.tmp`, then renames it onto `pendingCliLaunch.txt` — the order MTool's own bat uses, so the tool never reads a half-written path. The write runs **before** the spawn, and a failed write is an error rather than an empty tool |
          | the NW.js branch of `recipe` | starts `MTool.exe <tool dir> --launch=<game exe>` — the same two arguments, in the same order, as the bat MTool generates for a game it knows |
          | the clipboard path | kept only for a game with no resolvable launcher exe, and its note now says that instead of claiming the tool takes no command line at all |
          | `is_nwjs_build`'s doc comment | #33's conclusion is recorded as **wrong**, with the evidence that corrected it, so the next reader does not re-derive it |
          | `KIND_HINT.mtool` | said *"this game's exe passed to it (MTool's inject flow)"* while the code passed nothing. Now: *"starts MTool with this game; MTool does the injecting"* |
          | `.mod-row + .mod-row { margin-top: 0.45rem }` | `.row` (`app.css:121`) carries only a horizontal `gap`, so stacked recipe rows sat flush against each other |

          **Why the earlier fix was the regression, measured rather than argued.**

          | measurement | value |
          | --- | --- |
          | the installed tool | `…\Documents\Software\MTool\Tool` — `nw.dll` **present**, `package.json` **present**, so `is_nwjs_build` is true and the shipped branch ran |
          | the shipped branch, before this card | `args: Vec::new()`, `clipboard: Some(game_exe)` — the tool opened, the path went to the clipboard, and nothing was handed over |
          | the tool's own generated launcher | `StartWithTool.bat`, **1 251 bytes**, written next to a game MTool has started: `@> "…\Tool\loaders\pendingCliLaunch.tmp" echo "%~dp0Game.exe"`, then `@move /y … pendingCliLaunch.txt`, then `@start "" "…\Tool\MTool.exe" "…\Tool" --launch="%~dp0Game.exe"` |
          | why #33 could not see it | it inspected `package.json` and searched for `process.argv` / `App.argv`. The tool reads a **file**, not argv, so argv inspection could not find the flow |
          | its game list | `Tool\gameLib` — **114** `.gljson` entries. Across the game folders those entries name, exactly two tool-named scripts exist: `StartWithTool.bat`, which the app's matcher finds, and `Remove Tool files from game.bat`, which it does not — correctly, since that one removes rather than launches |
          | the tool's own record | `gameLib\00fa3110….launchdiag.json` — `stage: "connected"`, `launchSource: "ui"`, `dllPath: "loaders\mzHook.dll"`, `2026-12-25T06:10:46Z`. That game does start under this tool |

          **Falsification — the new test must be able to fail.** (`inj118.js`, log
          `m118-modstest.log`)

          | injection | state |
          | --- | --- |
          | none (the shipped code) | **passed** — `cargo test -p goonflow-desktop --lib mods::`: **9 passed / 0 failed**, exit `0` |
          | the shipped behaviour put back: no arguments, `handoff: None` | **fired** — `FAILED. 8 passed; 1 failed`, exit `101`, `assertion left == right failed` at `mods.rs:682` |
          | the hand-off file written unquoted | **fired** — `FAILED. 8 passed; 1 failed`, exit `101`, at `mods.rs:709`. So the file's exact shape is pinned too, not just its existence |
          | the file after both injections | digest `a34e67b96846` identical before and after; `.keep118a` / `.keep118b` deleted on restore, no `.keep*` left in the tree |

          **Does the tool take the hand-off?** Measured against a mirror of the install in
          `%TEMP%` (8 898 files, 1 359 299 695 B, `robocopy /E /MT:16`), so nothing of the
          installed tool was started or written. The target is a stand-in game: a 154 624 B C
          program that appends its own `pid`, `cwd` and `cmdline` to a log beside itself, sleeps
          6 s, then appends `EXIT`. Each run starts `MTool.exe` with the same two arguments the
          recipe builds, in the same order, with the tool folder as its working directory, waits
          up to 50 s, then stops only the pids that run started.

          | run | handed over | library entry for the target | the target started? | what the tool did |
          | --- | --- | --- | --- | --- |
          | A | the file + `--launch=`, target inside `%TEMP%` | no | **no** | its own modal: *"The game you have chosen appears to be in a temporary path. Please make sure to exit the game before using it."* The file was left where it was |
          | E | same as A | no | **no** | the same modal. Two runs, the same inputs, a different `lastPath` outcome - the row below does not rest on that |
          | G | the file + `--launch=`, target in `%LOCALAPPDATA%` (not a temp path) | no | **no** | consumed `pendingCliLaunch.txt`, recorded the target as `lastPath`, logged its own argv `["…\Tool","--launch=C:…DummyGame.exe"]`, then its modal: *"The file you currently have selected does not seem supported, do you want the tool to start other files in the directory automatically?"* |
          | H | the file + `--launch=` | **yes** | **passed - it started** | `launches.log`: `START pid=10308 cwd=[…\game dir] cmdline=["…\DummyGame.exe"]`, then `EXIT pid=10308 after 6 s`. Its own record for the run: `stage: "launchDone"`, `launchSource: "lib"`, `launchError: null`; UI log `Checking to make sure "inject.exe" is executable...` |
          | I | **nothing** - no file, no `--launch=` | yes | **no** - the falsification | the tool opened, logged no argv line, left `lastPath` at the sentinel. Run H's launch came from the hand-off, not from the tool remembering the game |
          | J | `--launch=` alone, no file | yes | **passed - it started** | `START pid=4584`, same launchdiag (`launchDone` / `lib` / `launchError: null`) |
          | K | the file alone, no `--launch=` | yes | **passed - it started** | consumed the file, then `START pid=7036`, same launchdiag |

          So the question this card was raised about has an answer: **the tool reads both
          channels, and either one on its own is enough.** What is not enough is the hand-off by
          itself for a game MTool has never seen - it stops on its own dialogs until the target is
          something it recognises (A, E, G). That is why the recipe still prefers the game-side
          `StartWithTool.bat` first: a game MTool has started once has that bat *and* a library
          entry, and `launchSource: "lib"` is that entry reading.

          | the installed tool, checked before and after the five probe runs | value |
          | --- | --- |
          | library entries | 114 `.gljson` |
          | entries whose game folder still exists on disk | **3** |
          | of those three, a `StartWithTool.bat` beside the game (the recipe's first layer) | **3 of 3** - every game that can start here is reached by layer 1 |
          | the tool's own state in the install | `Tool\fakeLocalStorage.json`, `gameLib\`, `errorReportNewTMP\logs\*.ring` - newest mtime 21:42:34, before the probe window, so the install was **not written** |
          | the NW.js profile under `%LOCALAPPDATA%\MToolClient_1798597683262734160` | **written by the probe** - `Preferences`, `History`, `Network Persistent State` carry mtimes inside the probe window. `%LOCALAPPDATA%` and `%APPDATA%` were redirected for the child process, and they did hold for the tool's own files, but Chromium resolves that folder through the shell rather than the environment, so the profile was not isolated. `Network\Cookies` was not among the files touched, and no entry was added to the install's library |
          | scratch afterwards | the mirror, the copied profile and the stand-in target folder are deleted; the run logs and the two screenshots stay in `%TEMP%\goon-dev\` (`m118-e2e-A.txt`, `…-I/J/K.txt`, `m118-e2e-G-14s.png`) |

          **Gates.**

          | check | state |
          | --- | --- |
          | `cargo test -p goonflow-desktop --lib mods::` | **passed** — 9 passed / 0 failed, exit `0` |
          | `npx svelte-check --tsconfig ./tsconfig.json --output human` | **passed** — 0 errors, 0 warnings, exit `0` |
          | `cargo fmt --all -- --check` | **passed** — exit `0`. It was **exit `1` at HEAD**, in `lib.rs` and `media_serve.rs`, both unmodified by this card; the drive-by is 382 lines of wrapping and no behaviour, committed on its own so the fix stays readable |
          | `cargo clippy --workspace --all-targets -- -D warnings` | **failed, and not from this change** — exit `101`, **5 errors in 4 files**: `companion.rs:58`, `video.rs:463`, `videothumb.rs:231`, `videothumb.rs:245`. `git status` shows all four **unmodified**, so HEAD is red on the gate `docs/DEVELOPMENT.md:2198-2199` asks for. Raised as a card rather than quietly folded in |
          | `cargo test --workspace` (the workspace suite) | **passed** — exit `0`, **460 passed / 0 failed / 16 ignored**, the same totals every earlier run reports. Logged to `%TEMP%\goon-dev\m118-suite.log` rather than a new 235 MB file in `tools\`, because that cost is what #117 is about. It took two tries to get a verdict at all: the first run was killed at the 10-minute command limit mid-compile and printed nothing, which is **not measured**, not a pass |
          | PowerShell parse + working-copy LF of the check scripts | **not measured** — no `.ps1` file is touched by this change |
          | `node tools\char-audit.js` after this insert | **passed** — exit `0`, **162 file(s), CLEAN** (`m118-charaudit6.log`). It ran *after* the insert rather than before it, which is the rule #110 had to learn the hard way; the re-run after filling that row was clean too (`m118-charaudit7.log`), as was the one after the MTool probe block landed (`m118-charaudit9.log`) and the one after filling this row (`m118-charaudit10.log`) |

          **Not measured, said out loud.**

          | not measured | why |
          | --- | --- |
          | this app starting one of the operator's real games through the recipe | the probe used a stand-in target, not a real game with a real loader. The hand-off being honoured is measured (`launchSource: "lib"`, `launchError: null`, a process that logged itself and exited); a real game started by *this* app here is not |
          | what a person's answer to *"does not seem supported"* does | the modal was measured; its OK button was deliberately not pressed, because pressing it asks the tool to rescan a folder - that is the operator's decision, not a probe's |
          | a second launch while MTool is already running | untested. The tool may focus its own window and not re-read the file |
          | how long the launch took | the harness printed `first at:` blank: `[int]$t.TotalSeconds.ToString()` is a cast bug of mine (`InvalidCastFromStringToInteger`). The launch landed inside the 50 s window and after the 14 s screenshot, so no number is claimed |
          | why runs A and E disagree | same inputs, and A recorded `lastPath` as the target while E left the sentinel. Unexplained, so no claim above rests on `lastPath` - they rest on `launches.log` and on the tool's own launchdiag |
          | that the Mods block now reads well, and the new note text | svelte-check proves it compiles, not that it reads |

87. **Can a census of leftover scratch tell old residue from fresh?** (#128: the age
          rule dated nothing, and the pile read as fresh for as long as it had been read)

          `tools\scratch-census.js` dated every entry by `Math.max(mtime, atime, ctime)`.
          Access time moves when anything lists a folder, and the census walks every folder
          it counts — so each reading re-freshens the thing it is measuring, and the age
          columns could only read one way. `ctimeMs` is no backup: on Windows it is the
          creation time. Measured on one leftover folder with `agetrip.js` — stat, one
          `fs.readdirSync`, stat again:

          | time | before the listing | after the listing | moved? |
          | --- | --- | --- | --- |
          | atime | `2026-12-30T05:16:02` | `2026-12-30T05:27:23` | **yes** |
          | mtime | `2026-12-21T01:29:38` | `2026-12-21T01:29:38` | no |
          | ctime | `2026-12-21T01:29:38` | unchanged | no |

          The fix ages by write time and keeps access time only as a reported fact, with
          the reason beside it (`scratch-census.js:20-25`, `:139-140`). Same `%TEMP%`, same
          tree, two code states (`census-new.log`, `census-inj.log`):

          | `node tools\scratch-census.js` | the code as it was | the code as shipped |
          | --- | --- | --- |
          | entries / files / bytes | 3 255 / 3 246 / 3 106.1 MiB | 3 255 / 3 247 / 3 106.1 MiB |
          | oldest | `0.2 d` | **52.2 d** |
          | older than 1 d | `0` | **3 215** |
          | older than 7 d | `0` | **3 101** |
          | newest access time among them | not printed | `0.0 d`, with `(3255 of 3255 touched
          within 1 d — access time moves when anything lists the folder, including this walk,
          so it is not used to age an entry)` |

          **Falsification — the new numbers have to be able to fall.** `inj-census.js` put
          the old formula back into the committed file and re-ran the census on the same
          tree: `oldest by write time: 0.2 d  older than 1 d: 0  older than 7 d: 0`. Restoring
          left the file's digest `f6b78f6ad5ab` identical to before it and
          `git status --porcelain tools/scratch-census.js` empty. `node --check` exit `0`
          before and after; the empty-prefix path still prints `entries: 0` and
          `nothing with that prefix`, exit `0`.

          **What the residue costs, now that it can be aged** (`residue-before.log`,
          `oldbytes.log`). Item 57 counted 3 188 entries on 2026-12-20 and said none of it
          reclaimed itself; this is the same pile ten days later:

          | | value |
          | --- | --- |
          | `goon*` top-level entries | 3 255 |
          | older than 7 d by write time | **3 101** |
          | oldest | **52.2 d** — `goonflow-bm-15464`, `goonflow-bm-mirror-11552`,
          `goonflow-it-11552`, all of them printed as `0 d` before the fix |
          | top-level directories holding nothing at all | 580 |
          | bytes in the 3 101 old entries | **245.5 MiB**, and one folder is all of it:
          `goon-rarprobe` at 245.5 MiB over 332 files. The other **3 100 hold no file at all** |
          | bytes in all of `%TEMP%` | 3 106.1 MiB, of which `%TEMP%\goon-dev` is 2 510.7 MiB —
          this session's run logs, which this file cites, so they stay |

          **The leak is not growing — measured, not assumed.** Item 57 counted 596 folders
          from the `extract` helper (`docs\TESTING.md:2398`); there are still 596:

          | check | state |
          | --- | --- |
          | name shape the current helper makes — `goon-extract-<tag>-<pid>-<n>`
          (`extract.rs:255` → `lib.rs:171-175`) | **0 of 596** carry a sequence number. All
          596 are `<tag>-<pid>`, the shape from before that rule (`names.log`) |
          | `cargo test -p goonflow-desktop --lib extract::` — folders before / after |
          596 / **596**, delta **0**, `5 passed; 0 failed`, exit `0` |
          | the same tests with `-- --nocapture` | 596 / **596**, delta 0, 5 passed, exit `0` |
          | `left scratch behind` lines in either log | 0 — and nothing leaked, so that 0 is an
          honest reading, not a pass for the reporting |

          So the folders are residue from before #83's guard, and ten days of runs since have
          added none. What is still open is the ruling, not the measurement: nothing here
          reclaims the old entries, and the census will not, because a kept folder, a leaked
          folder and another run's live folder look identical from outside
          (`scratch-census.js:8-18`).

          **Not measured, said out loud.**

          | not measured | why |
          | --- | --- |
          | whether a leak from a **passing** test reaches the run log | both runs leaked
          nothing, so there was no report to see. `Drop` prints with `eprintln!`
          (`lib.rs:259`); whether that survives into a normal `cargo test` log is untested, and
          anything that gates on it needs that test first |
          | that all 3 101 old entries are safe to delete | the name-shape evidence covers
          `goon-extract-*`. Other families carry sequence numbers — the shape the current
          helper makes — so their age alone does not prove they are residue |
          | whether the same age rule hides age anywhere outside `%TEMP%` | only `%TEMP%` was
          read |
          | a JS formatter over `tools\*.js` | none exists: no prettier or eslint config
          anywhere outside `node_modules`, and the only `package.json` is `apps\desktop`, whose
          scripts are `dev` / `build` / `preview` / `tauri`. The gates that cover a change here
          are `node --check`, `node tools\char-audit.js` and running the tool |

          **Gates.**

          | check | state |
          | --- | --- |
          | `node --check tools\scratch-census.js` | **passed** — exit `0` |
          | `node tools\scratch-census.js` (and `--prefix` on a name with nothing behind it) |
          **passed** — exit `0` both times |
          | `node tools\char-audit.js` after this insert | **passed** — exit `0`, **162 file(s),
          CLEAN** (`census-charaudit.log`, re-run after this row was filled) |
          | the injection above | **fired** — 3 101 → 0 and 52.2 d → 0.2 d, file restored
          byte-identical |
          | commit | `63d2ce4` `Census: age by write time`, pushed, tree clean |

88. **Does the documented clippy gate pass, and can it still go red?** (#127: it was red at
           HEAD in files no commit had touched, and nothing in this repo runs it)

           `docs\DEVELOPMENT.md:2198-2201` says clippy must report **0** warnings. The strict
           form of that gate, `cargo clippy --workspace --all-targets -- -D warnings`, was
           **exit `101`** with **5 errors in 4 files** at `87fab03` (`m118-clippy.log`) in
           `companion.rs`, `video.rs` and `videothumb.rs` — three files byte-identical to
           HEAD, so the lints fire on committed code. It stayed quiet because no script runs
           it: `run-release.ps1:132` builds, `run-test.ps1` tests, and `run-clippy.ps1:12`
           runs clippy **without** `-D warnings`, which is why that wrapper's own last
           recorded run (`c105a`) reports `exit: 0` next to **6 warning lines** naming these
           same lints.

           | site | what it was | what it is now |
           | --- | --- | --- |
           | `companion.rs:44-58` | the #66 pairing prose as a `///` block with a blank line
           after it, so it documented nothing and clippy said so | the same prose as `//`
           notes under the section rule. No code changed |
           | `video.rs:463` | `assert!(STORE_CAP < RANGE_ADDRESS_LIMIT, …)` over two
           constants — the assertion cannot be false at run time, which is what clippy said
           (`this assertion has a constant value`) | `const _: () = assert!(…)`, the shape
           `archive.rs:1929` and `media.rs:1876` already use for their own ceilings. The test
           row still prints both MiB figures, so it reports the margin it is holding |
           | `videothumb.rs:231` | `((w * 3 + 3) / 4) * 4` | `(w * 3).div_ceil(4) * 4` — the
           same bitmap row stride, written once |
           | `videothumb.rs:244-246` | a loop pushing one `0` per padding byte |
           `px.resize(px.len() + (stride - w * 3) as usize, 0)` — the same bytes appended |

           **Measured at `3d70160`.**

           | check | state |
           | --- | --- |
           | `cargo clippy --workspace --all-targets -- -D warnings` | **passed** — exit `0`,
           **0 error lines and 0 warning lines** (`t127-clippy-d.log`). The log carries
           `Compiling goonflow-desktop` and `Finished … in 7m 45s`, so it re-checked the crate
           instead of reporting a warm cache, which is the condition
           `docs\DEVELOPMENT.md:2199-2201` puts on a clean clippy run |
           | `cargo clippy --workspace --all-targets` — the command `run-clippy.ps1` runs |
           **passed** — exit `0`, 0 warning lines (`t127-clippy-plain.log`). The same
           command's own summary from the last run that recorded it (`c105a`, 2026-12-24, with
           these same four lints present) read `exit: 0` with `warning lines: 6`
           (`tools\last-clippy-summary.txt`) |
           | `cargo fmt --all -- --check` | **passed** — exit `0`, empty log (`t127-fmt.log`) |
           | `cargo test -p goonflow-desktop` | **passed** — exit `0`,
           `218 passed; 0 failed; 13 ignored` plus two `0 passed` rows (`t127-test.log`) |
           | the workspace suite over this commit | **not measured** — the next card's
           workspace run covers it at a later HEAD, and no claim above rests on it |

           **Falsification — the gate still goes red.** Each row patches the committed file
           back to the shape that was wrong, runs the gate, restores from git
           (`t127inj.ps1`, `inj127b.js`, `inj127c.js`, `inj127d.js`):

           | what was put back | exit | what the gate printed |
           | --- | --- | --- |
           | the runtime assert over two constants | `101` | `error: this assertion has a
           constant value` |
           | `STORE_CAP = 4 * 1024 * 1024 * 1024` | `101` | `error[E0080]: evaluation
           panicked: STORE_CAP has to stay inside SQLite's positioned-read wall` — the ceiling
           now fails the **build**, which is what moving it into a `const` buys |
           | `((w * 3 + 3) / 4) * 4` | `101` | `error: manually reimplementing div_ceil` |

           The harness also ran the gate with nothing injected, on the committed tree, and got
           exit `0` with no error line — **that row is not the green measurement**, because a
           clippy run with no file changed answers from the cache and checks nothing
           (`docs\DEVELOPMENT.md:2199-2201`). The green measurement is the workspace run above,
           whose log shows the crate being compiled.

           Each case restored its file with `git checkout --` before the next one ran. The
           harness's own dirty-tree count at the end read **4**, and none of those four is
           `video.rs`, `videothumb.rs` or `companion.rs` — they are another card's work in
           flight while this one was being measured, so the count is quoted rather than read as
           a clean tree.

           **Which clippy "0 warnings" means** (#127 step 2, the half that is a fact): with
           `tools\dev-env.ps1` sourced on this box, `cargo clippy --version` = **0.1.99** and
           `rustc -vV` = **1.99.1 (58cf8f9c3 2026-10-13)**, LLVM 23.1.1. That is written beside
           the gate in `docs\DEVELOPMENT.md`. The toolchain is **not pinned** — there is no
           `rust-toolchain.toml` — which is exactly how a newer clippy turned committed code
           red without anyone touching it.

           **Not measured, said out loud.**

           | not measured | why |
           | --- | --- |
           | which clippy version introduced each of the four lints | only the current version
           was read. The claim is that this version rejects committed HEAD, not that an older
           one accepted it |
           | when HEAD stopped being clippy-clean | `git bisect` was not run |
           | that the `videothumb.rs` rewrite emits the same AVI bytes | arithmetic-preserving
           by construction, and the crate's tests pass, but the fixture was not diffed byte for
           byte before and after |
           | whether `run-release.ps1` should run clippy at all (#127 step 3) | a ruling. The
           release path still builds without clippy, so the invariant still lives only in
           whoever reads the docs |
           | pinning the toolchain (#127 step 2's other half) | a ruling. `rust-toolchain.toml`
           changes what every machine downloads and builds, so it is not a drive-by |

           **Gates.**

           | check | state |
           | --- | --- |
           | `node tools\char-audit.js` after this insert | **passed** — exit `0`, **162 file(s), CLEAN** |
           | `node tools\issue-hygiene.js` | **passed** — 30 open issues: no body names a person, no body opens with provenance |
           | commit | `3d70160` `Clippy gate clean again`, this record in the commit after it, pushed |
           | the release artifact at this HEAD | **not measured here** — it is rebuilt and re-verified at the end of the round, at whichever HEAD the round ends on |

89. **Can a test log be read, and does the filter that makes it readable still go red?** (#117:
            one workspace run writes about 248 MB, and 99.79 % of it is one line)

            Every `run-test.ps1` tag used to keep its own copy of cargo's whole stream. On the
            standing evidence file (`tools\cargo-test-m116.log`) that is **2 583 321 lines /
            248 027 387 bytes**, and **2 577 943** of those lines — **99.79 %** — are the scratch
            vault's `ERROR MEMORY sqlcipher_mlock: VirtualLock() returned 0 LastError=1453`, which
            `docs\TESTING.md:2077-2078` had already recorded as noise while nothing dropped it. A
            person reading a tagged log had to search 2.58 million lines for **7** `test result:`
            rows.

            | what exists now | what it is |
            | --- | --- |
            | `tools\test-noise.txt` | **the** rule: two lines, the two printed shapes of the mlock refusal. One file, so nobody writes a third or fourth copy of it |
            | `tools\test-noise.js` | reads that file and exports `isNoise`, so probes and harness share one rule. `tools\playback-autoplay-probe.js` now imports it instead of carrying its own copy |
            | `tools\test-log-filter.js` | raw stream in, verdict log out: the verdict rows, the indented block under an `error` heading (capped at 40 lines), and the last 200 stream lines **minus what the verdict half already printed**. Names how many lines it dropped, and whether the result fits the size budget. exit `0` inside budget, `3` over, `2` nothing to read |
            | `tools\run-test.ps1` | the untouched stream goes to `tools\cargo-test-raw.log`, which the next run overwrites, so the full answer costs disk **once** instead of once per tag; the tagged file is the verdict log. `-tag raw` is refused with exit `2` **before** cargo starts, because that tag would overwrite the raw stream with its own verdict log |
            | `tools\test-log-prune.js` | names the old `tools\*.log` files a doc no longer cites. `--delete` refuses with exit `2` unless the citation scan ran; without it, nothing is deleted |

            **Measured on the standing log, and on a fresh run of the same size.**

            | check | state |
            | --- | --- |
            | rows the m116 run really printed | **7** `test result:` rows, at raw lines 5095, 5101, 5109, 5122, 5128, 2583313, 2583319 |
            | filter over that log | **passed** — dropped **2 577 943** lines of 2 583 321 (**99.79 %**), verdict log **1 822 bytes**, header reads `kept 15 verdict lines and 3 tail lines of 2 583 321`, budget line `1 822 bytes of 5 242 880 — passed`, exit `0` |
            | a fresh workspace run end to end (`run-test.ps1 -tag m120h`, 2026-12-30) | **passed** — raw **2 706 697 lines / 259 870 462 bytes** in, **2 701 295** noise lines dropped (**99.80 %**), verdict log **1 823 bytes**, `cargo exit=0 filter exit=0`. Its 7 rows: `236 passed; 0 failed; 3 ignored`, `0 passed`, `2 passed`, `4 passed`, `0 passed`, `225 passed; 0 failed; 13 ignored`, `0 passed` |
            | what a tag log costs now | **1 823 B** against the **248 MB** the raw stream costs, and the raw stream is overwritten by the next run instead of accumulating one copy per tag |
            | the earlier "9 rows kept" count | **was wrong**: 7 rows, plus 2 tail copies of rows that also sit in the last 200 lines. The dedupe below is what makes the count honest, and the check found it — reading the code did not |

            **Falsification — every case asserts a number. 14 checks, 0 failures**
            (`%TEMP%\goon-dev\filt117c.js`). Three of them read **FAIL** on the first run, and all
            three are recorded because two were bugs in the check itself and one was a real defect
            in the tool:

            | case | what it forces | measured | what the first run said, and what it turned out to be |
            | --- | --- | --- | --- |
            | E — budget **1 024 B** against a 1 819 B log | the budget answers both ways, not just "small enough" | **passed** — exit `3`, log **1 819 B**, stdout `log budget: 1819 bytes of 1024 — failed`, 7 rows still in the log, header names the drop | printed `NOT 3` — the check compared `'label: ' + run(…) === 3`, a string against a number. The tool's exit was right; the check was lying |
            | F — raw log does not exist | nothing is invented, and no log is written from nothing | **passed** — exit `2`, **no output file** | printed `NOT 2`, and had read the **previous** case's log because both shared an output path. Each case gets its own file now |
            | BOM — an `Out-File -Encoding utf8` file whose **line 1** is a verdict row | a BOM must not defeat a `^` rule | **passed** — 2 rows kept, 0 noise lines, exit `0` | **failed before the fix**: the row on line 1 was not counted, so a run whose only verdict row is line 1 would have answered "no verdict rows". `test-log-filter.js` now strips the BOM after reading |
            | G — one `error:` heading with 60 indented lines, then 300 filler lines so the block sits outside the tail window | the 40-line block ceiling bites | **passed** — **39** of 60 indented lines kept, heading kept | 99 kept: the tail was re-adding the other 21 |
            | H — the mlock line inside an error block | the block rule cannot pull noise back in | **passed** — 0 noise lines, the real block line kept | passed first time |
            | no overlap between the two halves | a log meant to be read once prints each line once | **passed** — 0 lines in both halves | the real defect: kept rows and tail come from one stream, so a row inside the last 200 lines printed twice. The filter now drops a tail line the verdict half already printed |

            **The rule file is what is tested, not only the code that reads it.** Adding
            `^test result:` to `tools\test-noise.txt` emptied the verdict rows to **0** and changed
            the log's digest from `68154a4a6465` to `cfb0e32d3830`; removing it brought them back. A
            rule nothing can break is not a control.

            **`tools\test-log-prune.js`, on a fixture it made and deleted.** Names the old uncited
            file, keeps one a doc cites, keeps one under 14 days old, ignores the rolling
            `cargo-test-raw.log`, refuses `--delete` with exit `2` when the citation scan did not
            run, and with the scan deletes only the one old uncited file. On the real `tools\` tree
            it named **68** logs (**4 966.2 MiB**): **32** would go (**84.7 MiB**), **4** were kept
            because a doc cites them, **32** because they are under 14 days old. That run named
            only — nothing was deleted, and #130 keeps deletion behind a ruling.

            **Gates.**

            | check | state |
            | --- | --- |
            | `run-test.ps1` parses, and `-tag raw` refuses | **passed** — exit `2` before cargo is reached |
            | the raw stream is not committed | **passed** — `tools\cargo-test-raw.log` matches `\.gitignore:20` (`tools/*.log`) |
            | one workspace run end to end through the new harness | **passed** — the `m120h` row above, which is also #120's test gate |
            | no second copy of the mlock rule | **passed** — `git grep` finds the pattern only in `tools\test-noise.txt` and in this file's prose |
            | `node --check` on each new tool | **passed** — exit `0` |
            | `node tools\char-audit.js` after this insert | **passed** — **166** files audited, `CLEAN`, exit `0`. The run that counts is the one after these rows were filled in, at the end of item 90 |
            | commit | `e35d044` `Filter cargo test logs`, this record in the commit after it, pushed |

            **Not measured, said out loud.**

            | not measured | why |
            | --- | --- |
            | that the verdict log is enough to debug a failure | it keeps an error block of up to 40 lines and 200 tail lines. A failure whose reason sits past both lives only in the raw log, which the next run overwrites. That is the cost of the 248 MB this card complained about — chosen, not unnoticed |
            | the prune tool's `--delete` on real logs | it ran against a fixture it created. On the real `tools\` tree it named files only |
            | that **5 MiB** is the right ceiling | it is the default because the filtered log is 1 822 B and the case that must fail is 1 024 B. Nothing measured that 5 MiB is right for a log carrying a real error block |

90. **Does the import door read a rar, and does its name still say zip?** (#120: the door read
            only `.zip`, and a rar owner was told to extract a file this build can open)

            The door was one name and one reader. It is now one set of rules and two readers, and
            the name says what it does.

            | what changed | before | after |
            | --- | --- | --- |
            | the engine rules | written inside `zip_engine_info`, over a `zip::ZipArchive` | `probe_engine` runs the same rules over an `Entries` list and a `read` closure (`importer.rs:644-808`). `zip_engine_info` and `rar_engine_info` differ **only** in what they hand it — one reader each, no second copy of the rules to drift |
            | the door | `import_game_zip`, which read a zip and refused everything else | `import_game_archive` (`:266`), which asks `archive::container_of` and routes: zip → zip reader, rar → rar reader, anything else → `archive.rs`'s own sentence. The tauri command is `import_game_archive` with `archive_path`, `api.ts` exports `importGameArchive`, the toolbar button reads **+ archive**, the empty-state hint reads `+ folder, + archive, or + .exe`, and the picker offers `.zip` and `.rar` |
            | a rar cover and title | not read at all | names from `archive::contents`, bytes from `archive::read_entry` inside that module's caps: the cover cap is **20 MiB** and a cover above it is no cover. `www/data/System.json` gives an RPG Maker title, `game.ini` an XP/VX/Ace one, `X_Data/` a Unity name — the same rules a zip gets |
            | what a refusal says | `zip file does not exist`; a hint that told a rar owner to extract "a 7z or rar archive" | `archive file does not exist`; the hint names only what this build truly cannot read (**7z, and a rar split across volumes**), and `describe_empty_scan` no longer tells a rar owner to extract the thing the app can open |
            | a comment naming the button | `db.rs` said `+ zip` | says **+ archive** |
            | the rar fixture provenance | `archive::tests` only | also records that `importer::tests` imports `crypted.rar` and `archive.part1.rar` through the door. The test builder is shared (`archive::tests::rar4_declared` is now `pub(crate)`), so there is **one** rar builder, not a second that rots alone |

            **Measured — the seven new rar tests, and the gates.**

            | check | state |
            | --- | --- |
            | a rar game through the same door as a zip | **passed** — `imported 1, skipped 0, with_thumb 1`, title `Pumpkin Days Deluxe` from `System.json` (a title the file name does not say, so the read is proven, not guessed), version `1.02` from the file name, tile from the cover **inside** the archive, tags `rpg-maker` and `rar`. The rar is hand-built old-generation with the backslash separators a Windows rar writes, and the listing answers `/` |
            | the same rar twice | **passed** — `imported 1`, then `imported 0, skipped 1`, and `SELECT count(*) FROM items` still says **1** |
            | `crypted.rar` at the door | **passed** — nothing imported, one failure, and it contains `".gitignore" is password-protected`: the archive's own sentence, not "there is nothing in here" |
            | `archive.part1.rar` alone | **passed** — the failure names a **volume**, and asserts it does **not** say "no recognizable", because a set with a volume missing is not a container with no game in it |
            | a `.7z` at the door | **passed** — refused with `no 7z reader in this build`, nothing invented |
            | a rar game holding a video this build cannot stream | **passed** — `imported 1`, title `Cinema Night`: the play-time refusal does not sink the import |
            | a rar with files but no game | **passed** — the sentence names the **rar**, names **7z** as the dead end, and asserts it no longer says "or rar archive" |
            | `cargo test --workspace --all-targets` (`run-test.ps1 -tag m120h`) | **passed** — exit `0`, 7 rows, **467 passed / 0 failed / 16 ignored**: `236 passed; 3 ignored`, `0`, `2`, `4`, `0`, `225 passed; 13 ignored`, `0`. The 16 ignored are the standing `--ignored` cost probes, not skipped halves |
            | the importer module alone (`-tag i120b -filter importer::`) | **passed** — exit `0`, **`16 passed; 0 failed; 0 ignored; 222 filtered out`** in 10.81 s. 16 = the 9 zip-era import tests and the 7 rar ones, so the new path did not displace the old |
            | `cargo clippy --workspace --all-targets -- -D warnings` | **passed** — exit `0`, **0 error lines and 0 warning lines**, and the log shows `Compiling goonflow-desktop`, so it re-checked the crate rather than answering from a warm cache (`docs\DEVELOPMENT.md:2199-2201`) |
            | `cargo fmt --all -- --check` | **passed** — exit `0` |
            | `npx svelte-check` | **passed** — `found 0 errors and 0 warnings` |
            | `npm run build` | **passed** — exit `0`, `dist/assets/index-EjwE0orL.js` 177.47 kB |

            **The rename, and what still says zip.** `grep` over the tree for
            `import_game_zip|importGameZip|zip_path|zipPath|+ zip|doImportZip` returns **3** hits,
            all records rather than surfaces: `PLAN.md:188` (the M2.6 stage row),
            `docs\TESTING.md:4356` (a measurement row that names the button as it was called when
            the measurement was taken) and `docs\plan\76-progress.md:244` (a stage row, whose line
            numbers were already stale — it now also says the function is
            `import_game_archive` since #120, so the pointer does not silently die). Every live
            surface — command, argument, api helper, button, hint, tooltip, failure sentence,
            USER-GUIDE — says archive, and the picker's filter is named `Zip / RAR archive`.

            **Gates.**

            | check | state |
            | --- | --- |
            | `node tools\char-audit.js` after items 89 and 90 | **passed** — **166** files audited, `CLEAN`, exit `0` |
            | `node tools\issue-hygiene.js` | **passed** — **30** open issues, no body names a person and none opens with provenance, exit `0` |
            | commit | `637e101` `Import rar games`, this record in the commit after it, pushed |
            | the release artifact at this HEAD | **not measured here** — rebuilt and re-verified at the end of the round |

            **Not measured, said out loud.**

            | not measured | why |
            | --- | --- |
            | a **RAR5** game archive | the real RAR5 fixtures hold no game layout, and RAR5 headers are BLAKE2sp-checked so nothing this build can synthesise parses as RAR5 (`tests\data\rar\PROVENANCE.md`). The rar import path is proven on the shared old-generation builder. A real RAR5 repack is the operator's step, in the review |
            | a rar cover above the 20 MiB cap | the code path refuses the read and imports without a tile. No fixture exercises it |
            | `.cbr` / `.cb7` through the door | `container_of` maps them; the picker does not offer them, so the path was never driven |
            | a rar game from disk end to end | the tests build archives in scratch. Nothing imported a downloaded repack, because nothing here has one |
            | 7z reading, split-volume joining, sniffing a container by its bytes | out of scope for #120. Both refusals are named answers, which is what the card asked for |

91. **Does a scratch wipe stay inside scratch, and what does it actually free?** (#130: 3 182
            entries older than 7 days, and the ruling was "wipe anything older than 7 days… as long
            as it doesn't affect prod")

            `tools\scratch-census.js` counts scratch and never touches it (#128). The ruling opened
            the delete, so `tools\scratch-wipe.js` is the half that removes — with the "doesn't
            affect prod" half written as guards rather than left as intent.

            | guard | what it does |
            | --- | --- |
            | the root | the root must be the temp folder or something inside it, checked on the **resolved** path. `--root %APPDATA%`, `--root C:\Windows\Temp` and `--root C:\` are refused before a single entry is read |
            | the name | only top-level entries starting with `goon`, the prefix the `Scratch` guard uses and the prefix the census counts, so one number is the same number in both tools |
            | the clock | the entry's **write** time, the same clock as the census. Access time is moved by looking, which is the mistake item 87 records |
            | the switch | naming only unless `--delete` is given |
            | a hole in the scan | `--delete` refuses with exit `2` while any entry could not be read. The same rule `tools\test-log-prune.js` applies to its citation scan |
            | out of scope | `tools\*.log`. Those are evidence under #117's citation rule and live in the repo tree, which this tool never reads |

            **Falsification on a fixture the check made and deleted** — 12 checks, 0 failures
            (`%TEMP%\goon-dev\wipe130.js`, exit `0`):

            | case | what it forces | state |
            | --- | --- | --- |
            | one old folder holding a 5 KiB file, one empty old folder, one folder aged 1 d, one old folder named `other-old` | the delete set is exactly the old `goon*` entries | **passed** — 2 candidates of 3 scanned, `other-old` never scanned, 5 120 B named |
            | naming only | finding candidates does not imply deleting | **passed** — `deleted: 0`, fixture unchanged |
            | `--delete` | the old ones go, the fresh one and the other prefix stay | **passed** — `deleted: 2 of 2`, fixture left as `goon-new,other-old` |
            | a second `--delete` | an empty answer is not a failure | **passed** — `candidates: 0`, exit `0`, digest `5e5e2a3da05d` → `c97869115f79` |
            | `--root %APPDATA%` | the prod guard, on a folder that matters | **passed** — exit `1`, refused by name, the folder holds the same **39** entries after the attempt |
            | `--root C:\Windows\Temp` and `--root C:\` | the guard does not care that one of them is also a temp folder | **passed** — both refused, exit `1` |
            | an entry that resolves outside the root | a link out of the scratch tree is refused, not followed | **not measured** — `symlinkSync` failed with `EPERM` on this box (no developer mode), so the refusal path was never driven. Reported as not measured rather than skipped |

            **Measured on the real tree.** The naming run and the delete run are separate runs, and
            the census runs on both sides of the delete.

            | run | what it printed | state |
            | --- | --- | --- |
            | `scratch-wipe.js` naming only | **3 284** entries scanned, **3 182** candidates, **247.1 MiB**, name-set digest `469996248d93`, `deleted: 0 — naming only`, exit `0` | **passed** |
            | `scratch-census.js` before the delete | **3 277** entries, **3 181** older than 7 d, oldest **53 d**, total **3 201 444 068 B** | **passed** |
            | `scratch-wipe.js --delete` | **3 277** scanned, **3 181** candidates, `candidateBytes: 0`, **`deleted: 3181`**, `failed: 0`, `refused: 0`, `unreadable: 0`, `freedBytes: 0`, digest `edbd4fcdd50e`, exit `0` | **passed** — 3 181 gone, none refused |
            | `scratch-census.js` after the delete | **96** entries, **0** older than 7 d, oldest **6.8 d**, total **3 201 472 134 B** — **28 KB larger**, because this session's own scratch was being written while the runs ran | **passed** — the acceptance row #130 asked for: 0 entries older than 7 d |
            | a second `--delete` | **96** scanned, **0** candidates, `deleted: 0`, digest `6d72b7443291`, exit `0` | **passed** — nothing to do, and that is not a failure |
            | the census and the wipe agree on the number | census `olderThan7d: 3 181` at the same moment as the wipe's `candidates: 3181` | **passed** |

            **The 245 MiB the naming run pointed at did not get freed, and the wipe is not what took
            it.** `goon-rarprobe` was **9.0 d / 245.5 MiB / 332 files** in item 87's record and in
            the naming run above. By the time the delete ran it held **0 files and 0 B** and its own
            write time was **0.013 d** old, so it was not a candidate — the delete never touched it.
            Measured around that: the census total barely moved (3 201 444 068 → 3 201 472 134 B),
            which is why `freedBytes: 0` is the honest number for 3 181 folders rather than a broken
            counter; and `git grep -I --untracked rarprobe` finds only prose in `docs\TESTING.md`, so
            **no code in this repo names that folder**. **What emptied it is not identified.** The
            folder is still there, holding empty `.git`, `src` and `target` directories, and the
            cause of the disappearance is left as not measured.

            **Gates.**

            | check | state |
            | --- | --- |
            | `node --check tools\scratch-wipe.js` | **passed** — exit `0` |
            | the 12-check falsification run | **passed** — exit `0`, 0 failures. The two rows that matter most assert a **state on disk**, not a message: naming only re-reads the fixture and requires it unchanged, and the `%APPDATA%` guard counts the folder's entries before and after the attempt (39 and 39), so a refusal that printed the right words and still deleted would have failed |
            | a repeat naming run after the delete | **passed** — `candidates: 0`, digest `6d72b7443291` unchanged, exit `0` |
            | the tool deletes nothing it did not name | **passed** — `deleted` is counted from the candidate list the same run printed, and every delete is followed by an `existsSync` check (`still there after rm` would be reported as a failure, `failed: 0` here) |
            | `node tools\char-audit.js` after this insert | **passed** — **167** files audited (one more than item 90's row, which counted before `tools\scratch-wipe.js` existed), `CLEAN`, exit `0` |
            | `node tools\issue-hygiene.js` | **passed** — **30** open issues, no body names a person and none opens with provenance, exit `0` |
            | commit | `4d6b4cc` `Add scratch wipe tool`, this record in the commit after it, both pushed |

            **Not measured, said out loud.**

            | not measured | why |
            | --- | --- |
            | the link-escape refusal | `EPERM` creating the link, above. The refusal is read in code and never driven |
            | the incomplete-scan refusal (exit `2`) | nothing on this box could be made unreadable to `lstat`/`realpath` on purpose |
            | what removed 245 MiB from `goon-rarprobe` | the wipe is ruled out by measurement (0 files at scan time, not a candidate); the writer is not named by anything in this repo |
            | that wiping breaks nothing | nothing in the repo reads `%TEMP%\goon-*` across runs — `facts.rs`'s `stale_temp_dirs` is tag-scoped (`goonflow-facts-<tag>-`) by design and `Scratch` cleans its own folder, so a sweep of other families is not something the suite does. That is a reading of the tree, not a measurement of the wipe's effect on a later run |

92. **Can the release path stop at a lint, and does the pin pick the toolchain?** (#129: "clippy
            must report 0 warnings" was prose, the release path never ran clippy, and nothing pinned
            a toolchain)

            | what changed | before | after |
            | --- | --- | --- |
            | the lint gate | `run-release.ps1` built a release without ever running clippy; the rule lived only in `docs\DEVELOPMENT.md:2198-2201` | `cargo clippy --workspace --all-targets -- -D warnings` runs **first**, before the frontend build, and a non-zero exit aborts the release with exit `1` |
            | what the release record says | no lint, no toolchain | `tools\last-build-summary.txt` gains two lines: the lint exit, its seconds, its error and warning line counts and **how many crates that pass actually checked** ("0 means a warm cache answered"), and the `rustc -vV` / `cargo clippy --version` answer plus the pin's `channel` line |
            | the toolchain | whatever `stable` happens to be on each machine, so a newer clippy can turn committed code red with nobody having touched it | `rust-toolchain.toml` pins **1.99.1** and asks for the `clippy` and `rustfmt` components |
            | how the lint log is written | a PowerShell pipeline puts a BOM on line 1 **and** decorates merged stderr lines (`cargo :    Compiling …`), and both defeat a count anchored at `^` | the log is written by `cmd /c "… > log 2>&1"` so the bytes in it are cargo's own. A BOM strip stays as a guard, not as the mechanism (#117 hit the same shape reading a test log written by `Out-File`) |

            **Measured - the gate goes red, and going red costs nothing but the lint.**

            | check | state |
            | --- | --- |
            | put the lint back and run a release | **passed** - item 88's one-line patch (`const _: () = assert!(` to `assert!(` in `video.rs`) and `run-release.ps1 -tag i129` answered **exit `1` in 15 s**: `ABORT: clippy exit=101 with 2 error lines and 0 warning lines`, with the toolchain line `rustc 1.99.1 (58cf8f9c3 2026-10-13) / clippy 0.1.99 (58cf8f9c35 2026-10-13)`. The lint log (**41** lines) names `assertions_on_constants` twice, so the failure is the injected lint and not something else in the workspace |
            | the abort stops before the expensive work | **passed** - `target\release\GoonFlow.exe` mtime **2026-12-30T00:46:24 on both sides**, `tools\last-build-summary.txt` unchanged, `apps\desktop\dist` mtime and both asset file names unchanged, and the running app kept **PID 9404** before and after: the kill step sits after the frontend build, so an aborted release never closes someone's app. `tools\last-build.lock` was released |
            | the restore is proven by git, not by the script's own print | **passed** - after `git checkout`, `git status --porcelain -- apps/desktop/src-tauri/src/video.rs` prints **nothing**. The script's own `injected form present=true` line means nothing: `assert!(` is a substring of the clean `const _: () = assert!(`. Reading the code would not have caught that; the git check does |

            **Measured - the pin.**

            | check | state |
            | --- | --- |
            | the pin selects a toolchain | **passed** - inside the repo `rustup show active-toolchain` answers `1.99.1-x86_64-pc-windows-msvc (overridden by 'C:\Source\TheGoonFlow\rust-toolchain.toml')`; outside the repo, in the user profile and in `%TEMP%`, it answers `stable-x86_64-pc-windows-msvc (default)`. The file changes what the repo means, and nothing else |
            | a machine that does not have it | **passed** - measured first in a throwaway folder, so the repo was never touched: rustup refused with `error: toolchain '1.99.1-x86_64-pc-windows-msvc' is not installed`, then answered the next `cargo --version` by auto-installing it in **32 s**, and `.rustup` went **1 330.0 to 2 660.1 MiB**. That **+1 330 MiB** is the price of a pin on a box that only has `stable`. Under the pin: `clippy 0.1.99 (58cf8f9c35)` and `rustfmt 1.10.0-stable` |
            | the gate passes on clean code | **passed** - with `tools\dev-env.ps1` loaded: **exit `0`**, **0 error lines and 0 warning lines**, **465 s**, **21** crates checked, `goonflow` among them, so the answer came from compiling the crate rather than from a cache |
            | and what a warm cache costs | **passed** - the same command again: **exit `0` in 1 s**, log **1 line**, **0** crates checked. That is exactly the answer `docs\DEVELOPMENT.md:2199-2201` warns about, and it is why the release record now prints the checked-crate count instead of only the exit |
            | the dev env is not optional | **passed** - the same command **without** the dev env died in `dav1d-sys`: **exit `101`, 1 error line**, 0 crates checked. That is not a lint result, and a release path that skipped the dev env would print it as one. `run-release.ps1:21` loads it before the lint |

            **Gates.**

            | check | state |
            | --- | --- |
            | `run-release.ps1` and `run-test.ps1` parse | **passed** - `[ScriptBlock]::Create((Get-Content -Raw …))` on both, exit `0` |
            | `rust-toolchain.toml` is ASCII with no BOM | **passed** - non-ASCII count **0**, BOM **false** |
            | a full release run through the new gate | **passed** - `run-release.ps1 -tag m129b` at `ea6e490`: release **exit `0`**, `build ran to completion: yes`, `cargo build --release exit: 0`, and the record's new lines read `clippy … exit=0 in 3s, 0 error lines, 0 warning lines, **1 crates checked**` and `toolchain that answered: rustc 1.99.1 (58cf8f9c3 2026-10-13) / clippy 0.1.99 (58cf8f9c35 2026-10-13); rust-toolchain.toml present: yes - channel = "1.99.1"` |
            | `tools\verify-artifact.ps1` at that HEAD | **passed** - **11 passed / 0 failed / 0 not measured**, exit `0`, `VERDICT: all checks passed`. exe sha256 `35D09C287B0B6FED735FDA147B13A8E6334B28948A29BFFE89C2E5F93615F32B`; steps 4a-4e tie those bytes to the record, the record's frontend digest to the tree, and the record to `ea6e490`. Step 2's three questions (close exits, panic tap hides and survives, a second launch hands off) all **pass**, and the run leaves **0** processes behind |
            | the crate count printed `0` on the first release run, and that was a defect | **found and fixed** - the first gate was written as `cargo clippy … 2>&1 | Out-File`. PowerShell merges stderr into the pipeline **decorated** (`cargo :    Compiling goonflow-desktop v0.1.0 …`), and every count in the step is anchored at `^`, so the m129 release record said `0 crates checked` while the lint log held the crate line. Fixed by redirecting through `cmd /c` (`ea6e490`); the same command after the fix counts **1** crate in a 16-line red log and **1** in this green run. The BOM strip stays as a guard, not as the mechanism |
            | `node tools\char-audit.js` after this insert | **passed** — **168** files audited (`rust-toolchain.toml` is the one more than item 91's count), `CLEAN`, exit `0` |
            | `node tools\issue-hygiene.js` | **passed** — **30** open issues, no body names a person and none opens with provenance, exit `0` |
            | commit | `f881184` `Gate release lint, pin toolchain` and `ea6e490` `Redirect the lint log raw`; this record rides in the commit after them, all pushed |

            **Not measured, said out loud.**

            | not measured | why |
            | --- | --- |
            | deleting the pin lets the release report a different version | `stable` on this box **is** 1.99.1, so both answers print the same `rustc -vV`. What was measured is which toolchain rustup selects, above. The card's version-drift case cannot be manufactured here without installing a second, different toolchain on purpose |
            | that every machine pays the first-run re-check | the 21-crate re-check after the switch is **one run on one box**, and there is no second fresh machine to compare it with. Recorded as one measurement, not as a rule |
            | that a pinned clippy stays clean | pinning does not make code clean. It stops a *newer* clippy re-deciding committed code; it proves nothing about code that has not been written yet |
            | that the lint gate makes the release faster or slower overall | the lint pass is **1 s** warm and **465 s** cold; what that adds to a full release run is the release row above, which names one run, not an average |

93. **Does a control that could never work leave anything behind, and does its replacement
            open the right folder?** (#119: *Link folder…* was refused by its own gate for every
            folder; the ruling deleted it. #122's ruling: **Open Folder** takes the slot, goes
            through the plugin, and for an archive source opens the folder **containing** the
            archive, with the permission named in the capability list)

            #119's own body is the measurement of the broken control (one button, one call, one
            gate that only accepts a media file), so it is not repeated here. What this item
            records is what the replacement is made of, and what stops it from quietly becoming
            a dead wire entry like the thing it replaced.

            | part | what it is |
            | --- | --- |
            | `launcher::folder_to_open` | the one place that decides **which** folder. It takes the same two values `launcher::resolve` takes (`local_source_path` and `launch_path`), so the button and **▶ Launch** cannot disagree about where the game is. It returns the folder and a one-line `why` |
            | a folder source | the folder itself |
            | an archive source (#120) | the folder **holding** the archive. Nothing here reaches inside a container, and it writes nothing next to one |
            | a saved launcher override | the folder its `.exe` sits in. A **dead** override falls back to the source folder instead of answering "no folder" — `resolve` already names the dead override in its own note |
            | nothing on disk | `None`. The button is not drawn, rather than drawn and refusing (#119 is the button that was always drawn) |
            | the commands | `game_folder` (where it would go, asked before the button is drawn) and `open_game_folder` (resolve and open). Both take only an `item_id`; the path comes from the vault, never from the page |
            | the opening | `tauri-plugin-opener`'s Rust API (`OpenerExt::open_path`), not a spawned `explorer.exe` of ours. #122's body measured that this app had no path-opening door at all before this |
            | the capability | `capabilities\default.json` now names `opener:default` and `opener:allow-open-path` beside `core:default` and `dialog:default` |
            | the hint at the old site | *"Nothing on disk yet — add the game's folder or archive with + folder / + archive."* The old sentence pointed at the control that could not work |
            | the updates chip | `GamesView.svelte`'s *⚠ mods on this game* chip was a `span` describing the folder a new build lands on top of. It is now a button that opens that folder — #122 asked for the mentions to reach the folder, not describe it |

            **The permission is load-bearing, not decoration** — `capabilities\default.json` names
            `opener:default` and `opener:allow-open-path`. Changing the second one to
            `opener:allow-totally-made-up` in a scratch edit makes the build stop: `cargo build -p
            goonflow-desktop` **exit `101`**, `Permission opener:allow-totally-made-up not found,
            expected one of …`, and that list names `opener:default`, `opener:allow-open-path`,
            `opener:allow-open-url`, `opener:allow-reveal-item-in-dir` — so the two names this
            capability uses are the plugin's own, and a wrong one aborts the build rather than
            being ignored. The file was restored **byte-exact** (sha256 `1FD36CE70AA17A59A10FB77FBC2672DDB438B145E94ABAA81F34B81B00133ECC`, identical to the backup) and the same build then answered **exit `0`**, 0 error lines. **passed**

            **Unit measurements** — `cargo test -p goonflow-desktop --lib launcher::`, exit `0`,
            **10 passed / 0 failed** (5 of them new, `launcher.rs:317-385`):

            | test | what it forces | state |
            | --- | --- | --- |
            | `a_folder_source_opens_its_own_folder` | a folder on disk answers itself | **passed** |
            | `an_archive_source_opens_the_folder_holding_it` | the ruling's answer for a game still inside an archive, and it asserts the path does **not** end in `.zip`, so the container itself can never be the answer | **passed** |
            | `an_override_opens_the_folder_its_exe_sits_in` | a hand-picked launcher opens the folder around that `.exe`, not the `.exe` | **passed** |
            | `a_dead_override_falls_back_to_the_source_folder` | a saved launcher that has gone missing does not hide a folder that still exists | **passed** |
            | `nothing_on_disk_answers_no_folder` | no source at all, a source whose path is gone, and a dead override with no source all answer `None` — the shape that hides the button | **passed** |

            **The seam tests found a real defect, not a test-shape problem.** Their first run
            failed two of three:

            | what happened | what it means | state |
            | --- | --- | --- |
            | `assertion left == right failed`, left `D:/games/Foo`, right `D:\games\Foo` (in the scratch folder's own shape) | a `local` source row stores `file:///D:/games/Foo` and `local_source_path` decodes it **without touching the separators**. `std::fs` and `CreateProcess` take either, which is why **▶ Launch** never noticed — but `Open Folder` hands that string to the Windows shell, which is not either | **found and fixed** — `folder_target` now normalises to `\` on Windows. The assertion that caught it stays in the test, with the reason in its comment |
            | the tests did not compile at first: `error[E0277]: FolderTarget doesn't implement Debug`, twice | the new tests were written before the type could satisfy them | **fixed** by deriving `Debug`, not by deleting the prints |

            **The seam above it** — `lib.rs`'s own `open_folder_tests`, 3 more, because
            `local_source_path` is what picks **one** of an item's `local` sources and the button
            has to follow the pick **▶ Launch** makes. A test aimed at `folder_to_open` alone cannot
            catch a wrong pick: whatever it is handed is still a valid path.

            | test | what it forces | state |
            | --- | --- | --- |
            | `an_archive_only_game_opens_the_folder_holding_the_archive` | a game whose only local source is a `.zip` opens the folder around the zip, and the `why` the tooltip shows names the archive. It also asserts the path contains no `/` on Windows, which is the assertion that caught the separator defect above | **passed** |
            | `an_extracted_folder_wins_over_the_archive_it_came_from` | a game unpacked by #17 still has its archive attached as a source too. The folder is the answer **in both row orders**, so row order is not what decides it | **passed** |
            | `a_game_with_only_a_site_page_opens_nothing` | a page is not a folder, and no local source at all answers `None` — the case where the button is never drawn | **passed** |

            **No orphan command left behind** — the rule #119's ruling states. #119's button called
            `add_source`, and `add_source` keeps a reader: `ItemEditor.svelte:375` still attaches a
            site page with it. So the button went and the command stayed, which is the allowed
            answer, and `tools\command-readers.js` is the machine version of that check.

            | run | what it asks | state |
            | --- | --- | --- |
            | `node tools\command-readers.js` | every command the UI `invoke()`s is registered; every registered command has a caller in `apps\desktop\src` or in a `tools\*.js` probe | **passed** — **95** registered commands, **0** broken. It names two: `close_window` is reached only from `tools\multiwindow-probe.js` (#22 drives window commands over DevTools, which is the app's own test surface), and `preview_mod` has **no caller at all** — a dead wire entry that predates this change and is not touched by it |
            | the same tool against HEAD's `lib.rs`, with the new UI in place | can it still go red | **passed** — exit `1`, `BROKEN game_folder` and `BROKEN open_game_folder`. A command with a reader and no wire entry is caught, and this is also where the **93 → 95** count was measured |
            | a copy of `lib.rs` with one invented command added | can it name an orphan | **passed** — `--strict` exit `4`, `unreached bogus_orphan_command` |
            | a copy of `api.ts` calling an invented name | can it name a ghost | **passed** — exit `1`, `BROKEN no_such_command` with its file and line |
            | a `lib.rs` with no `generate_handler![]` block at all | a missing list is not a pass | **passed** — exit `2`, *"the command list was not found, so nothing here is measured"* |

            **The gates that cover this change**

            | check | state |
            | --- | --- |
            | `cargo fmt --all --check` | **passed** — exit `0` |
            | `cargo clippy --workspace --all-targets -- -D warnings` | **passed** — exit `0` in **469 s**, 0 error lines, 0 warning lines, **19 crates checked** (a run before the seam tests answered the same verdict in 34 s over **15** crates, so neither answer is a warm cache). The gate is also in the release path now (#129), which is where it will be re-run at the next release |
            | `cargo test -p goonflow-desktop --lib launcher::` | **passed** — exit `0`, 10 passed / 0 failed |
            | `cargo test -p goonflow-desktop --lib open_folder_tests` | **passed** — exit `0`, 3 passed / 0 failed. It failed twice before that, both times for a real reason: no `Debug` on the type, then the separator defect |
            | the full workspace suite | **passed** — `run-test.ps1 -tag m119c` at `c6ce8da`: cargo **exit `0`**, **475 passed / 0 failed / 16 ignored** over 7 rows. The verdict log kept 15 verdict lines and 3 tail lines of **2 610 655** raw (#117's filter dropped 2 605 244 noise lines, 99.79 %). It ran with this change's doc edits in the tree, so `audit::` read them too. An earlier run of the same suite **failed** over a real user folder path written into item 92 — see the row above the seam tests |
            | `npx svelte-check --threshold error` | **passed** — exit `0`, *"svelte-check found 0 errors and 0 warnings"* over 26 UI files |
            | `npm run build` | **passed** — exit `0`, `dist/assets/index-CdPc8GDq.js` 177.91 kB (the hash moved from `index-EjwE0orL`, which is what a UI change looks like) |
            | `node --check tools\command-readers.js` | **passed** — exit `0` |
            | `node tools\lost-calls.js … ItemEditor.svelte HEAD~1 HEAD` | **passed, and it went red first** — the run as shipped printed `lost: (none)` for a file in which a button had just been deleted. The reason: `onclick={linkGameFolder}` is a bare handler reference, and the extractor only matched a name followed by `(`. Fixed in `326bc9b` (the file's own header always promised it counted `onclick={handler}`), and the same run now prints `buttons 24 → 24, lost: linkGameFolder, new: doOpenFolder` and exits non-zero asking for an explanation. The explanation is #119's ruling: that button was removed on purpose. `GamesView.svelte` on the same pair reads `buttons 21 → 22, new: openFolderOf`, nothing lost |
            | `node tools\char-audit.js` | **passed** — **169** files audited (`command-readers.js` is the one more than item 92's count), `CLEAN`, exit `0` |
            | `node tools\issue-hygiene.js` | **passed** — **31** open issues (#137 is the new one), no body names a person and none opens with provenance, exit `0` |
            | `cargo test -p goon-core --lib audit::` after this item was inserted | **passed** — exit `0`, **4 passed / 0 failed**, `fixture_urls_in_the_repo_are_never_real` included, so this item's own text reads the same way item 92's did when it failed. That is the reason this row is measured after the insert rather than before it |
            | commits | `c6ce8da` *Swap Link folder for Open Folder*, `326bc9b` *Count bare click handlers*, this record rides in the doc commit after them |

            **Read from the plugin's source, not measured at runtime**

            | fact | how it is known |
            | --- | --- |
            | `open_path` as a **Rust** call does no scope check | `plugins-workspace` v2 `plugins/opener/src/open.rs`: the free function calls `::open::that_detached`. The scope check lives only in the `#[tauri::command]` wrapper in `commands.rs`. So the button's path is chosen by the backend, and no page-supplied path reaches the shell |
            | what `opener:default` grants a page | `plugins/opener/permissions/default.toml` (fetched, HTTP `200`): `allow-open-url`, `allow-reveal-item-in-dir`, `allow-default-urls`. It does **not** include `allow-open-path` |
            | a page cannot open a path today | `scope.rs::is_path_allowed` builds an fs scope from the capability's allowed path entries and returns false when none match. This capability grants **no** path entries, so the plugin's `open_path` **command** stays refused for the webview even though `allow-open-path` is listed |

            **Not measured**

            | not measured | why |
            | --- | --- |
            | an Explorer window appearing on screen | the check that would name it has to drive a native shell window; nothing here started Explorer. What was measured is the command's return value path and that the plugin call type-checks and links into the binary |
            | **Open Folder** through a real vault item, end to end in the dialog | needs a running app on a real vault with an archive-sourced game; the folder rule itself is measured in the unit tests above |
            | that `preview_mod` is dead in the sense of having no future caller | the tool names it as a wire entry with no caller **today**. Whether the card that added it wanted it for a future surface is not something the tool can know |
            | the plugin's JS command being refused | read from `scope.rs`, not driven. Nothing in this app calls it |

94. **Can a constant become a setting that takes effect mid-run, and can a field sit in a bar where every key is a shortcut?** (#123: the slide show ran at a hardcoded 4 s; the ruling is per session, nothing stored, `> 0` and `<= 300`, 4 s still the default, pictures and videos paced the same)

            #123's body already measured the old line (`Viewer.svelte` held
            `setInterval(() => step(1), 4000)` with no stored key, no command and no field anywhere),
            so this item records the replacement and the two things about it that are not obvious from
            the diff.

            | part | what it is |
            | --- | --- |
            | `apps\desktop\src\lib\slide-pace.ts` | the bounds in one pure function. `SLIDE_DEFAULT_SECONDS = 4`, `SLIDE_MAX_SECONDS = 300`, `slidePace(raw)` answers `{ok, seconds}` or `{ok: false, note}`, and `slideIntervalMs(4)` is the old `4000` |
            | refused, not clamped | `0`, `301`, `-3`, `0.5`, `""`, `"1e9"`, `"0x10"`, `"12s"`, `NaN`, `Infinity` each come back refused **with a message**, and the pace that was running stays where it was. A clamp would give somebody who typed 600 five seconds with no sign the app disagreed |
            | spelling checked before the range | `Number("1e9")` is a number and `Number("0x10")` is 16, so a range test alone would accept both while the field still shows the spelling typed. Digits and nothing else is accepted; `"007"` becomes `7`, so what is on screen is what runs |
            | nothing stored | the ruling says the pace belongs to the run in hand. The module has no import to write through, unlike `playback.svelte.ts`, which keeps the three player switches in the vault |
            | where the field is | the **viewer bar**, next to **▶▶ Slideshow**, drawn only while a run is going. Not the media toolbar the card asked for: `MediaView.svelte:736` mounts `Viewer` as a `role="dialog"` over the page, so a toolbar field would sit behind the modal for the whole run. The Settings half is not built because the ruling stores nothing |
            | one value, two readers | the field writes `paceSec`; the slide show's `$effect` reads `paceSec` **inside itself**. Svelte 5 tracks `$effect` reads at run time, so that read's location is what makes a pace changed mid-run take effect at once — the old timer is cleared and a new one starts |
            | pictures and videos alike | unchanged behaviour, now stated: `step(1)` walks both, so one interval paces both |

            **A field in that bar made the keymap a hazard, and the guard is the fix.** `Viewer.svelte`
            is the only component in the app with `svelte:window onkeydown` (measured across
            `apps\desktop\src\components` and `apps\desktop\src\views`), and it answers `0` as Fit,
            space as the slide show, `←`/`→` as step, `i` as edit, `f` as fullscreen. Typing `300`
            into a pace field would have run Fit twice. `onkey` now returns for a focused
            `input`/`textarea`/`select`/contenteditable target, with **Escape excluded** — it is not a
            character anybody types into a number, and a dialog you cannot leave is worse than the bug
            the guard fixes. The same guard also covers the case that already existed: `MediaView.svelte`
            can hold the editor and the viewer open at once (two separate `{#if}` blocks), and the
            viewer's keymap was answering keys typed into the editor's title field.

            **The check** — `node tools\slide-pace-check.js`, no vault and no window: **47 assertions
            OK**, exit `0`. It compiles the shipped `Viewer.svelte` with the project's own compiler
            (svelte 5.57.3) and reads the emit for the timer line as
            `const t = setInterval(() => step(1), slideIntervalMs($.get(paceSec)));` — not a literal,
            a state read, inside a 7-line `$.user_effect` — plus the guard sitting before the
            `switch (e.key)` and letting `Escape` through. Three look-alike fixtures stay red: the
            hardcoded `4000` with no guard (the shape before this card), the pace read **outside** the
            effect, and a guard deleted.

            The fixture trap from item 77 repeated itself and was caught: the first version of the
            good fixture held `let paceSec = $state(SLIDE_DEFAULT_SECONDS)` that nothing ever wrote, the
            compiler folded it to a plain read (`slideIntervalMs(paceSec)`, no `$.get`), and the fixture
            failed its own predicate. It now writes the pace from a field, the way the component does.

            | falsification on the real file | check | restore |
            | --- | --- | --- |
            | the field-focused guard deleted | **exit `1`** — `keymap guard before the shortcut switch=false`, `guard at -1` | byte-exact |
            | the delay hardcoded back to `4000` | **exit `1`** — `delay="4000" literal=true`, and a second line, *the literal 4000 is back in Viewer.svelte* | byte-exact |
            | the pace read once, outside the effect | **exit `1`** — `delay="ms"`, `reads a state=false` | byte-exact |

            Each restore was compared by hash: `Viewer.svelte` sha256
            `BB6AACEE1EC4632A465C5F8D7353E228D14FC8BAE62D5297200E15FCBE0DA9B7`, identical before and
            after all three, and the check after the last restore answered exit `0`.

            **The gates that cover this change**

            | check | state |
            | --- | --- |
            | `node --check tools\slide-pace-check.js` | **passed** — exit `0` |
            | `node tools\slide-pace-check.js` | **passed** — exit `0`, 47 assertions OK, three fixtures still negative |
            | `npx svelte-check --tsconfig ./tsconfig.json --threshold error` | **passed** — exit `0`, *0 errors and 0 warnings* |
            | `npm run build` | **passed** — exit `0`; `index-CdPc8GDq.js` → `index-ChnJegPQ.js` (179.26 kB) and `index-DNqmm-Rr.css` → `index-CxDroCQS.css`, which is what a UI change looks like |
            | `node tools\char-audit.js` | **passed** — **169** tracked files audited, `CLEAN`, exit `0`. It lists files with `git ls-files`, so the two new files were not in that count while they were untracked; they were audited by name as well — **2 file(s) audited / `CLEAN`**. After both commits the same command prints **171 file(s) audited / `CLEAN`** |
            | `cargo test -p goon-core --lib audit::` after this item was inserted | **passed** — exit `0`, **4 passed / 0 failed**, `fixture_urls_in_the_repo_are_never_real` included, so item 94's own text reads the same way item 92's did when it failed |
            | `node tools\issue-hygiene.js` | **passed** — **31** open issues, no body names a person and none opens with provenance, exit `0` |
            | the cargo workspace suite | **not measured for this change** — no Rust file is touched by it. The standing green run is `tools\cargo-test-m119c.log` (475 passed / 0 failed / 16 ignored at `c6ce8da`) |
            | commits | `05e10b6` *Add the slide-pace field* — the module, the viewer, the bar's CSS, the check. This record rides in the doc commit after it |

            **Not measured, said out loud**

            | thing | why |
            | --- | --- |
            | a pace change observed in a running app | no browser run here. The claim *"takes effect at once"* rests on where the read sits in the compiled effect, which is what the check reads, not on a stopwatch |
            | the field's shape on screen | no screenshot was taken; the CSS states a 3.2 rem field and the bar's own row rules, and nobody looked at it |
            | whether 4 s is too fast or too slow | no timing was captured for anyone, same caveat #123's body states |
            | that `Esc` still closes the viewer while the caret is in the field | reasoned from the guard's shape and asserted by the check (`Escape let through=true`), not driven with a keyboard |

95. **Can a second process be let into an encrypted vault without weakening it, and can a tool list be generated so it cannot lie?** (#134: the MCP sidecar — a separate exe the client spawns, a pointer file the app writes, `tools/list` from `tauri::generate_handler!`, every failure named in words)

             The approved plan is #126 (transport **C** — a separate binary the **MCP client**
             spawns; auth **2** — a per-run token; `tools/list` = **everything enabled in Settings**,
             all enabled by default; the test client is the OpenCode instance driving this repo). Part
             1 is the transport, the pointer file, the generated list and the named refusals. The
             read/write tools are #131/#132 — so every `tools/call` today answers *"the app has no
             door for X yet"*, which is a named reason, not an empty result.

             **The pointer file lives where the app says data lives, not where the card said.** The
             card names `%APPDATA%\goonflow\mcp.json`. Ruling #61 (`app_dirs.rs`) roots the app's data
             beside the exe in `app-data\`, and `app_dirs.rs`'s own note says an app-named folder in
             the user profile is a marker that survives a decoy title and a renamed exe. The sidecar
             reads the folder's **name** out of `app_dirs.rs` in `build.rs`, so the two crates cannot
             name different folders, and `the_data_folder_is_a_folder_name_and_not_the_apps_name`
             refuses a name containing `goon`/`goonflow`. Measured with no app running:

             | command | exit | what it printed |
             | --- | --- | --- |
             | `goonflow-mcp.exe --where` | `1` | `pointer file: …\target\debug\app-data\mcp.json — no GoonFlow pointer file at … The sidecar cannot tell which of these it is: the app is not running, the MCP setting is off, or the vault is locked.` |
             | `goonflow-mcp.exe --pointer <a folder holding an app-shaped pointer> --where` | `0` | `pointer file: …\app-data\mcp.json port 45123 pid 4242 written 1767225600 — 96 of 97 commands allowed` |

             | piece | what it is |
             | --- | --- |
             | `crates\goonflow-mcp\src\server.rs` | one JSON-RPC line in on stdin, one out on stdout, **stdout is protocol bytes only** — `--where`, `--help`, `--version` and every log line go to stderr. Five methods; a `notifications/*` message is owed no bytes at all; JSON-RPC `-32700`/`-32600`/`-32601`/`-32602` |
             | `src\session.rs` | pointer → live listener → one named answer. One handshake per run, not per call. Dial 750 ms, handshake 3 s, a call 120 s — a call is the app's own work, so cancellation ends it, not the network. A stale pointer gets one attempt and one sentence; it is never retried in a loop |
             | `src\client.rs` | four lines of HTTP to `127.0.0.1` and nothing else — no HTTP client crate, no keep-alive, `Connection: close`, chunked framing taken back out. `Refused` and `DialTimeout` are the same **fact** (nothing holds that port) with different wording, because a dead loopback port on this machine takes **2.02 s** to refuse (measured twice) and the sidecar's own dial budget runs out first |
             | `build.rs` + `command-kinds.txt` | `tools/list` is generated from `tauri::generate_handler!`, and the build **fails** when this crate's read/write table and the macro disagree **in either direction**. The measured count is **97**, not the card's 93 — 95 commands already existed (`tools\command-readers.js` counts 95) plus `get_mcp_settings` and `set_mcp_enabled` |
             | `src\refuse.rs` | 18 failure kinds, one sentence each, and the only place those sentences are written. A refusal is a tool result with `isError`, not a JSON-RPC error: the client asked a question and the answer happens to be *no* |
             | `apps\desktop\src-tauri\src\mcp_pointer.rs` | the app's half: `mcp.enabled` / `mcp.deny` in vault meta (default off), the write, the delete, and `refresh` as the single function that decides whether the file exists |
             | `apps\desktop\src-tauri\src\lib.rs` | `refresh` on unlock and create; `clear_for` on `end_vault_session` — the one lock path the Lock button, the panic tap, the hold-erase, `nuke_vault` and `reset_pointer` all reach — and on `ExitRequested`/`Exit`. No second lock path |
             | `apps\desktop\src-tauri\src\companion.rs` | the handshake answers `pid`, which is what makes a borrowed or stale pointer visible: the pointer's pid is checked against the process that actually answered |

             `goonflow-mcp` is a **dev**-dependency of the desktop crate, so the release binary carries
             no MCP code, and the only thing that needs the sidecar's parser is the test that meets it:
             `the_pointer_the_app_writes_is_the_one_the_sidecar_reads` hands the sidecar the app's real
             bytes and reads them back with the sidecar's real parser, then asserts both crates name
             the same file and folder. `Cargo.lock` grows by one workspace member and **zero new
             registry crates** — the wire is hand-rolled over `serde_json` + `tokio`, all already in the
             lock.

             **The measured drift check.** The card's "93 commands" is wrong and the check is what
             caught it: with `command-kinds.txt` matched to the macro the count is 97, and the two new
             commands added to `generate_handler!` made `build.rs` panic until they were classified —

             ```
             command-kinds.txt and tauri::generate_handler! disagree.
               in the app but not classified (add one `name read|write` line): []
               classified but not in the app (remove it): ["get_mcp_settings", "set_mcp_enabled"]
             ```

             exit `101`. The same check goes the other way: a command row **dropped** from the table, or
             classified `sometimes` instead of `read`/`write`, also fails the build.

             **What a client sees.** `initialize` answers protocol version `2025-06-18` (a version the
             client names is echoed when this sidecar speaks it), `tools/list` answers 97 entries,
             sorted, each with `readOnlyHint` and a description that says *read* or *write*:

             ```json
             {"name":"app_status","title":"app_status",
              "description":"GoonFlow command app_status (read). Runs in the running GoonFlow app over its loopback companion API; a call that cannot run says why.",
              "inputSchema":{"type":"object","properties":{},"additionalProperties":true},
              "annotations":{"readOnlyHint":true,"openWorldHint":false}}
             ```

             `inputSchema` is deliberately open: a schema written here would be a second, wrong copy of
             the app's signatures, and #131/#132 give the commands their doors. A command the app has
             switched off is **not listed**, and calling it by name anyway answers *"the app refused
             this command: X is switched off in GoonFlow's Settings"* — not *"no such tool"*, which an
             agent would retry forever.

             | named answer | when it is the answer |
             | --- | --- |
             | `no GoonFlow pointer file at … The sidecar cannot tell which of these it is: the app is not running, the MCP setting is off, or the vault is locked.` | no file, and this sidecar never had a session. Three causes, none picked, because the file's absence genuinely cannot say which |
             | `stale GoonFlow pointer at …: nothing is listening on 127.0.0.1:<port>, which it names as pid <pid>. … the sidecar does not retry a stale pointer.` | file present, port holds nothing. A second sentence says *nothing answered within 750 ms* when that is what the dial actually saw |
             | `GoonFlow restarted: its pointer now names 127.0.0.1:<new_port> pid <new_pid>, not … This call is refused — its token died with the older run. The next call uses the new pointer.` | the file changed under the session. This call is refused by name; the next recovers |
             | `the GoonFlow pointer file at … names pid <a>, but the listener on 127.0.0.1:<port> answers as pid <b>` | the file and the answering process disagree — the handshake's `pid` is what makes that visible |
             | `vault locked — unlock the app` | a `423` from the app, or the handshake says locked. Deliberately **not** the companion API's `423`, which an agent reads as an empty answer |
             | `GoonFlow is running on 127.0.0.1:<port> with its vault open, but it is not writing a pointer file: the MCP setting is off, or the pointer file was deleted.` | the file vanished and the port still answers **unlocked** — the one case where the sidecar *can* name the cause |

             | gate | state |
             | --- | --- |
             | `cargo fmt --all --check` | **passed** — exit `0`, log 0 bytes |
             | `cargo test -p goonflow-mcp` | **passed** — exit `0`, **31 lib + 12 stdio** passed, 0 failed |
             | `powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -tag m134rev` | **passed** — exit `0` in 799 s, **525 passed / 0 failed / 16 ignored**, compile errors: none (goon-core 236, the desktop lib 240, the sidecar 31 lib + 12 stdio, 6 in two smaller crates); log budget passed at 6 020 bytes of 5 MB |
             | `cargo clippy --workspace --all-targets -- -D warnings` | **passed** — exit `0` in 459 s, **20 crates checked**, `0` error lines, `0` warning lines — a fresh check, not a warm cache answering. Toolchain that answered: rustc 1.99.1 / clippy 0.1.99, the channel pinned in `rust-toolchain.toml` (#129) |
             | `node tools\char-audit.js` on the new files | **passed** — exit `0`, `13 file(s) audited` (`crates\goonflow-mcp\` plus `mcp_pointer.rs`), `CLEAN`; and `28 file(s) audited`, `CLEAN` over every path #134 and #121 touched. `char-audit` and `audit::fixture_urls_in_the_repo_are_never_real` both enumerate `git ls-files`, so neither can see an untracked file; the audit test covers them once committed, and it is green in the run above |
             | the two crates meet on one file | **passed** — `the_pointer_the_app_writes_is_the_one_the_sidecar_reads` (desktop crate test), asserting file name, folder name, field names and version both ways |

             **Shown able to fail.** Two were re-run from scratch in the reviewing session, not taken on
             report: deleting the deny clause in `pointer.rs::permits` -
             `allowed && !self.deny.iter().any(|n| n == name)` back to plain `allowed` - answered
             **exit `101`**, 28 passed / **3 failed**:
             `commands::tests::a_switched_off_command_is_not_listed_but_still_a_command`,
             `pointer::tests::the_allow_list_and_the_deny_list_both_decide_what_a_call_may_do`, and
             `server::tests::a_command_the_app_switched_off_is_not_listed_at_all`. Dropping the deny list
             the app is told to write - `deny: deny.to_vec()` became `deny: Vec::new()` in
             `mcp_pointer::write` - answered **exit `101`** in the cross-crate test
             `mcp_pointer::tests::the_pointer_the_app_writes_is_the_one_the_sidecar_reads`. Both files came
             back byte-identical (sha-256 `932E6701…` and `CC588800…`, before and after) and their tests
             went back to exit `0`: 31 lib + 12 stdio in the sidecar, 7 in the desktop module. The child run falsified 23 ways
             in total, each exit `101`, the tree byte-identical afterwards — including the pointer
             `version` unchecked, a `423` unmapped, the handshake's `locked` unmapped, a notification
             answered with bytes, a refusal marked `isError:false`, **a log line written to stdout**
             (caught by 11 of the 12 stdio cases), the locked sentence reworded, a `command-kinds.txt`
             row dropped, a row classified `sometimes`, `APP_DATA_DIR_NAME` renamed in the app, the
             sidecar's default path dropping the data folder, `clear_for` removed from the lock path and
             from the exit arm, `refresh` removed from unlock and from create, the app renaming its own
             `written` field, the pointer file name changed in one crate only, the pointer written while
             the setting is off, and the handshake stops reporting `pid`.

             **Measured through a real MCP client.** OpenCode **v2.2.7** in a scratch project:
             `opencode mcp add goonflow -- …\goonflow-mcp.exe` writes it under `mcp.servers` (V2 keeps
             servers there, and uses `disabled`, never `enabled`); `opencode mcp list` answers
             `✓ goonflow connected`; one agent turn called `tools.goonflow.app_status()` and printed the
             no-pointer sentence verbatim, exit `0`. That is the card's "a client that starts it while
             the app is closed gets a named reason", measured with the real client rather than a stub.

             **Not measured, said out loud**

             | thing | why |
             | --- | --- |
             | a real GUI app writing or clearing the pointer file | no app run here. The delete hangs off `end_vault_session` and the exit arm, which a unit test can only pin as a **call site** (`the_one_lock_path_and_the_exit_path_clear_the_pointer_file` reads `lib.rs`'s own source). `tools\panic-tap-test.ps1` and `tools\close-exit-test.ps1` measure the real lock and exit paths and were **not** re-run on this change |
             | a successful `tools/call` | no door exists yet; #131/#132 build `POST /api/mcp/<command>`. Every call path is measured against a stub listener the test starts, not against the app |
             | `tools/list` through the client | the client connected and one call was made; nobody counted 97 tools from the client side |
             | who else can read the pointer file | it holds **this run's companion token**, so a reader holds the whole companion API, not only MCP. The plan accepts this until named-pipe hardening (#126 option 3); nothing here measured the file's ACL |
             | shipping the sidecar | `cargo build --release --workspace` builds `goonflow-mcp.exe`, but nothing installs it beside the app, and the sidecar's default path assumes it sits there. Packaging is #133's surface |

96. **Can a button that never lights up be proved from source, and can a key list drift from the code that requires the key?** (#121: the extension reports it read the cookies and the app takes none that work — the F95 half; the ruling deletes the options-page **Check** button, arms the store button on open, and makes the pairing page dark)

             The card measured the network chain (`cookies.getAll` → `POST /api/cookie` →
             `save_cookie` → `cookies.rs::required`). Three more facts were measured here, all of
             them in the UI rather than the wire:

             | what was wrong | where | how it reads today |
             | --- | --- | --- |
             | the store button ships dead and nothing ever clears it | `popup.html:45` is `<button id="cookie" disabled>`, and `init()`'s paired branch set only `clipBtn.disabled` — the two failure paths set `cookieBtn.disabled = true`, nothing ever set it `false` on open | a browser holding a real `xf_session` showed a grey button over a row that looked exactly like an empty one. The card's "reports it read the cookies, the app takes none that work" has a UI half: the cookie was never offered |
             | three places name a key the app never required | `cookies.rs::required("f95")` is `(&["xf_session"], &["cf_clearance"])` — `xf_user` appears in neither half. Both `popup.js` trees, both `options.html` tables, and the app's own `SettingsPanel.svelte` said `xf_session and xf_user` | the popup tells a person to go hunting for a cookie the app would ignore. `docs\USER-GUIDE.md` was already right (`xf_session`, `cf_clearance` wanted-not-required), which is how a copied sentence outlives its source |
             | the pairing page is white | it is not the extension's page at all: `companion.rs:304-308` writes the HTML in Rust — `color:#111;background:#fff` — while the popup beside it is `#171a21` | the page a person looks at to pair is the one page of this app that ignores the dark ruling |

             **The fix in the popup** is one read of that one host's jar when the popup opens, on the
             paired path only:

             ```js
             async function primeCookie(login, btn, out) {
               let jar;
               try { jar = await readCookieHeader(login.host); }
               catch { say(out, "bad", noCookieAccess(login.host)); return; }
               if (jar.count === 0) {
                 say(out, "muted", `This browser holds no cookies for ${login.host}.`);
                 return;
               }
               btn.disabled = false;
               say(out, "muted", `${jar.count} cookie(s) for ${login.host} - ready to send.`);
             }
             ```

             Zero is answered **as zero** — the ruling's ask 3 — and the button stays dead on zero, so
             a page with nothing to send never invites a click that can only fail. Nothing is ever
             *sent* without a click; the open-time read is the whole of the new behaviour, and the
             extension README says so in those words, replacing the older sentence ("nothing happens on
             its own: no page load, no startup") that the read now makes untrue if left alone.
             `noCookieAccess(host)` is one function per tree so the click path and the open path say the
             same sentence; the Firefox tree keeps its `add-on` wording, which is already a documented
             delta, so the delta count stays at 5.

             **The Check button is deleted** — `options.html`'s three `<button data-check>` cells, the
             `td.cookie-action` column and its CSS, the paragraph that explained it, and in `options.js`
             the `recheck()` function and its `querySelectorAll("button[data-check]")` wiring. The
             ruling's reason is measured: the page already calls `refreshCookies()` on load, so the
             button re-asked a question the page had just asked, and it could not be pressed without
             leaving the tab. `readState()` stays — it is the load-time read.

             **What lost its caller, said rather than left.** `POST /api/cookie` with an empty `cookie`
             field *meant* "re-probe what the vault holds", and the button was its only caller. The route
             stays — a route with no caller is a fact about the wire, the way `preview_mod` is — and
             `companion.rs:508`'s comment now names that instead of naming a button that no longer
             exists. Asking for a fresh probe is the app's own `check_site_cookie` command, which the
             *Settings* panel calls. `node tools\command-readers.js` still answers 95 commands with
             nothing newly unreached.

             **The pairing page went dark in Rust**, not in the extension: `#171a21` background,
             `#e7e9ee` text, `#9aa3b2` for the secondary line — the popup's own palette. The test
             `pairing_page_shows_no_token_and_looking_spends_nothing` now also answers for it:

             ```rust
             assert!(
                 html.contains("background:#171a21") && !html.contains("#fff"),
                 "the pairing page is still light: {html}"
             );
             ```

             | gate | state |
             | --- | --- |
             | `node tools\extension-check.js` | **passed** — exit `0`, **66 parity cases, 5 documented deltas, 0 failures** (was 50 cases before this card's 16 new ones) |
             | `node tools\extension-check.js --self-check` | **passed** — exit `0`, **11/11 guard cases fire**, three of them new, see below |
             | `node --check` on `popup.js` and `options.js` in both trees | **passed** — exit `0` ×4 |
             | `cargo test -p goonflow-desktop --lib companion::` | **passed** — exit `0`, **9 passed / 0 failed / 1 ignored** (243 filtered out), twice: once after the falsification below, once before |
             | `npx svelte-check --threshold error` | **passed** — exit `0`, "found 0 errors and 0 warnings" |
             | `npm run build` (in `apps\desktop`) | **passed** — exit `0`, `dist/assets/index-D_nf4vH4.js` 179.24 kB, `index-CxDroCQS.css` 18.17 kB |
             | `node tools\command-readers.js` | **passed** — exit `0`, no command newly unreached |
             | `node tools\char-audit.js` on the changed files | **passed** — exit `0`, `28 file(s) audited`, `CLEAN`. Every path this card and #134 touched is named as an argument: `char-audit` enumerates `git ls-files`, so it cannot see a file that is not committed yet |

             **Shown able to fail.** The three new `--self-check` guards doctor both trees and each one
             fires — and each mutates **both** trees, so the parity half stays green and only the new
             case can answer:

             | guard | what it breaks | what fired |
             | --- | --- | --- |
             | a paired popup that never arms the cookie button | the `primeCookie` call deleted from the paired branch | `chromium: a paired popup arms the cookie button: a paired popup leaves #cookie disabled, so a page with a real cookie reads as one with none` (same for firefox) |
             | the popup advertising a key the app never requires | `needs: "xf_session"` → `"xf_session and xf_user"`, the exact bug this card fixes | `f95zone.to asks for exactly what the app requires (f95): the app requires xf_session; the popup says xf_session and xf_user` |
             | the options page growing a re-probe button back | `recheck(` re-added to both `options.js` | `the options page holds no re-probe control: a Check button is back` |

             The middle guard is the one worth keeping: it reads the required-key list out of
             `cookies.rs::required` and compares it with what `LOGIN_SITES` claims, so the drift between
             a copied sentence and the code that decides a cookie is real cannot come back quietly. The
             dark-page assertion was falsified in the file itself — `background:#171a21` put back to
             `background:#fff` — and answered **exit `101`**: `pairing_page_shows_no_token_and_looking_spends_nothing`
             failed and printed the white bytes (`color:#111;background:#fff`) at the assertion. The file
             came back byte-exact and the same command answered 9 passed / 0 failed.

             **Not measured, said out loud**

             | thing | why |
             | --- | --- |
             | a real F95 cookie reaching the vault | no browser was opened here, in either tree. That is the card's own live step and it stays a live step: load the add-on in Firefox, log into f95, and watch the row say `N cookie(s) for f95zone.to - ready to send`, then click it |
             | the button's shape and the sentence on screen | no screenshot. The strings are asserted from the source, not seen |
             | the pairing page rendered | the bytes are asserted by the Rust test; nobody looked at the page in a browser |
             | whether reading one host's jar on popup open costs anything | no timing measured. One `cookies.getAll` for a single host is the whole of it |
             | the Firefox-only root cause, if there is one | this card's fixes are in both trees. If Firefox's cookie store was the real culprit (`cookies.sqlite`, same-user access, no DPAPI), nothing here measured it, and the live run is what will say whether the chain now works |

97. **Can a grid answer "what did I open last" when nothing ever recorded an opening?** (#125:
             the Games view gets a *Last launched* value and sorts newest-launch-first by default.
             The ruling: a game nobody launched is **never** first and never a made-up date; the new
             order is the **Games** view's alone; only a spawn this app started counts; one date, no
             count; a child that dies at once still counts)

             The card asked for a value the vault did not hold. Nothing anywhere recorded that a game
             had been started: `launcher::launch` took the child's pid, returned it, and forgot the
             moment. Four things were in the way, and the `where` column below is what the code said,
             not what the card said:

             | what was wrong | where | how it reads today |
             | --- | --- | --- |
             | an opening was never a fact | `launcher.rs::launch` returned the plan and its pid and forgot the rest; `items` had `launch_path` (v4, *what* to run) but no record of a run | `db::mark_launched` writes the one column; `launch` now takes `on_spawn: impl FnOnce(i64)` and calls it on the line after `spawn()` returns |
             | the card's version was stale | it says "schema v8"; `lib.rs::SCHEMA_VERSION` was **v16** | the new step is **v17**, and the version the migration tests call "the one before" moved from 16 to 17 — see the failing run below |
             | "nothing was typed" and "the default was typed" were the same value | `Sort::for_query` answered an empty `sort:` box with `Sort::grid()`, so `Plan::sort` was never empty and no reader could tell the two states apart | `for_query` returns **only what was typed**; `Plan::order()` keeps its `GRID` fallback so every existing reader reads the same value it always read |
             | the media view would have been moved too | one order served every view: `db::GRID_ORDER`, read directly by the page, the cursor and the select-all id list | the view's default now lives in `db::view_order(scope, plan)`; `GRID_ORDER` is what every non-Games view runs, byte for byte |

             **The migration is the shape v4 used**, guarded `ALTER`, no `DEFAULT` — the last part is
             the ruling's first sentence in SQL. A `DEFAULT 0` would have made every game in an
             existing vault *launched on 1 January 1970*, and `sort:launched` would have ranked them
             above nothing at all:

             ```rust
             fn migrate_v17(conn: &Connection) -> rusqlite::Result<()> {
                 if !has_column(conn, "items", "last_launched") {
                     conn.execute_batch(
                         "BEGIN;
                         ALTER TABLE items ADD COLUMN last_launched INTEGER;
                         COMMIT;",
                     )?;
                 }
                 conn.execute_batch(
                     "BEGIN;
                     UPDATE meta SET value = '17' WHERE key = 'schema_version';
                     COMMIT;",
                 )?;
             ```

             **No index ships for the new order.** `db::fact_index_ddls` builds indexes over
             `FACT_SORT_KEYS` only, and its pin asserts the **10** indexes that ship today; a
             launch-key index would be a new shipped index, not a side effect of this step.
             Invariant 46 in `docs/DEVELOPMENT.md` holds the reason, including #97's measured
             per-direction cost. The measurement that would settle it here (`filter_scale_probe`,
             100 k items) was not run, which is in the not-measured table below rather than hidden.

             **The order has two keys, and the second one is the whole point:**

             ```rust
             pub const GAMES_ORDER: &str = " ORDER BY items.last_launched IS NULL, items.last_launched DESC, \
                                            items.updated_at DESC, items.id";
             ```

             `IS NULL` is what puts the never-launched group **last going either direction** — not
             first, not zero (invariant 27). `updated_at DESC` behind the launch means a vault nobody
             has launched through this app reads exactly as it read yesterday; ordered by the launch
             alone, that same first run would fall through to the `id` tie-break, which is a hash and
             holds no time, so a library would look shuffled by the very feature meant to organise it.
             It is also what marks the key **nullable** (`SortField::nullable`), which is what puts
             the `expr IS NULL` term in front of it in the generated clause — the term #97 calls
             "unmeasured-last".

             **The stamp is one write and one call site.** `launcher::launch` has no `Connection` —
             `on_spawn` is a callback, because giving that file the vault would mean every spawn it
             ever grows inherits a write nobody asked for. It fires on the line after `spawn()`
             returns, so a child that dies at once is recorded and a plan that said no before
             spawning records nothing:

             ```rust
                 let child = cmd.spawn().map_err(|e| format!("could not start {exe}: {e}"))?;
                 let mut out = plan.clone();
                 out.pid = Some(child.id());
                 on_spawn(launch_secs());
             ```

             `db::mark_launched` writes **only** `last_launched` — never `updated_at` — because an
             opening is not an edit: the moment `launch` also stamped `updated_at`, `sort:updated` and
             every `updated:` predicate would start reporting games as changed because they were
             played. Its falsification case is below. `launch_secs()` is whole wall-clock seconds, so
             two launches inside one second read as one value; the ruling asks for one date, not a
             count, so that is the accepted shape. The one writer is `launch_item`, the Games launch
             command; a game started by hand outside the app, and a game started *through MTool*
             (`mods.rs` spawns the tool, not the exe), stay `never`.

             **`launched` is a Games word, and the refusal is one list.** Nothing but a game is ever
             spawned, so a media grid ordered by launches is every row tied on a column that view
             never writes — the same reason `status:` is refused there (D14). The two refused words
             live in `query::GAMES_ONLY_SORT_FIELDS`, read by the parser (`sort_term` refuses it),
             by the error's word list (`sort_words`) and by the dropdown (`db::suggestions`), so no
             list offers a term the same box refuses two keystrokes later. The per-view skip is
             what the existing pin counts: the media dropdown is **9** sort words (the nine it offered
             before this card) and the Games dropdown **11**.

             **The UI is one row** in the game editor's Launch block — `Last launched`, the date or
             `never` with a tooltip naming why a hand-opened game says `never` — plus one behaviour
             change: `doLaunch` re-reads the item and calls `onChanged()`, so the row and the grid
             show the launch instead of the second before it. `TileGrid.svelte` is untouched: it is
             shared with media, and the card rules that media order does not move.

             | gate | state |
             | --- | --- |
             | `powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -tag m125` | **passed** — `cargo test --workspace` exit `0`, **536 passed / 0 failed / 16 ignored** across the ten test binaries (goon-core 245, goonflow-desktop 242, the rest 49), log filter exit `0` (6 101 bytes kept of 3 097 796 lines, the rest standing noise). Verdict log `tools\cargo-test-m125.log`, counts in `tools\last-test-summary.txt`; both are gitignored artifacts. The review round ran the same gate twice more — `-tag m125rev` on the tree after the falsification restores (exit `0`, 824 s) and `-tag m125ship` on the bytes this item describes (exit `0`, **816 s**) — both **536 / 0 / 16**, `compile errors: none`, verdict logs `tools\cargo-test-m125rev.log` and `tools\cargo-test-m125ship.log` |
             | `cargo test -p goon-core --lib` | **passed** — exit `0`, **245 passed / 0 failed / 3 ignored** in 6.65 s. 7 new tests; the run before the two fixes below was exit `101` with 16 failures |
             | `cargo test -p goonflow-desktop --lib` | **passed** — exit `0`, **242 passed / 0 failed / 13 ignored** in 96.86 s. 2 new tests, both in `launcher::tests` |
             | `cargo clippy --workspace --all-targets -- -D warnings` | **passed** — exit `0` in **459 s** on the shipped bytes, **0 error lines, 0 warning lines**, 19 `Checking`/`Compiling` lines; `goon-core` and `goon-vault` are `Checking`, `goonflow-desktop` is `Compiling` (it has a build script), so both crates this card changed were linted. A warm run answered in 3.2 s re-checking only the touched files, which says nothing about the workspace, so the whole-workspace runs are the numbers to read. The only build warnings in the test logs are the standing `LNK4099 ossl_static.pdb` linker noise named in `tools\test-noise.txt` |
             | `cargo fmt --all --check` | **passed** — exit `0`, 1 s. It did **not** pass first: exit `1` on two wrapped lines in the new launcher tests and the new `db.rs` import list. `cargo fmt --all` was applied, the check re-run green, and the diff after it is the shipped one |
             | `npx.cmd svelte-check --threshold error` (in `apps\desktop`) | **passed** — exit `0`, "found 0 errors and 0 warnings" |
             | `npm.cmd run build` (in `apps\desktop`) | **passed** — exit `0`, 140 modules, `index-CFXvh6o0.js` 179.81 kB, `index-CxDroCQS.css` 18.17 kB, 1.11 s |
             | `node tools\char-audit.js` on the changed files | **passed** — exit `0`, `10 file(s) audited`, `CLEAN`. Every path this card touched is named as an argument: `char-audit` enumerates `git ls-files`, so a modified-but-uncommitted file is visible but a *new* one would not be. A full tracked run (`184 file(s)`, `CLEAN`) also answered exit `0` |
             | `node tools\command-readers.js` | **passed** — exit `0`, 95 registered commands, `invoke()` naming an unregistered command: **0**. No command was added or removed by this card, so it ran for the record: the same two known rows as before (`probe-only close_window`, `unreached preview_mod`) |
             | `node tools\query-suggest-check.js` | **passed** — exit `0`, 23 arithmetic cases OK. The suggestion lists changed size, so the box's own walk-and-highlight arithmetic was re-checked |

             **Two failures that were the card, not the tests.** The first core run answered exit
             `101` with **16 failed / 229 passed**, and the 16 split into two measured shapes:

             ```text
             db::tests::a_games_cursor_names_...  assertion `left == right` failed
                 left: "updated:desc"            right: "launched:desc,updated:desc"
             db::tests::schema_initializes_and_is_idempotent  assertion `left == right` failed
                 left: 17                        right: 16
             ```

             **Twelve** asserted `17` against `16` — every test that names the version a vault
             *predates*, eleven that already existed plus this card's own
             `a_vault_that_predates_the_launch_gets_an_empty_one`. Bumping `SCHEMA_VERSION` moves that
             number everywhere it is spelled, which is the pin doing its job rather than a test in the
             way. **Four** asserted the order instead: the sort string above, and three tests where the
             rows came back in the old order — `a_vault_nobody_has_launched_reads_the_way_it_read` got
             `["b2", "c3", "a1"]` where it wanted `["a1", "b2", "c3"]`. That is the `for_query` bug: the
             box's filled-in default reached the page, so no number of new tests about the Games default
             could pass until the parse-time fill was removed. The media pin
             `the_grid_order_is_the_generated_sort_clause` never failed in either run — the media clause
             really did stay the same bytes.

             **Shown able to fail.** Eleven deliberate breaks, each one run, each file put back
             byte-for-byte with its SHA-256 compared before and after (`restored=True` in every row):

             | case | what it breaks | what fired |
             | --- | --- | --- |
             | `default-0` | the new column gets `DEFAULT 0` | 3 failed, exit `101`: `a_vault_that_predates_the_launch_gets_an_empty_one`, `the_games_grid_leads_with_the_newest_launch_and_never_with_a_never_launched_one`, `a_games_cursor_names_...` |
             | `stamp-updated` | `mark_launched` also writes `updated_at` | 2 failed, exit `101`: `a_launch_records_one_second_and_moves_nothing_else`, `a_games_cursor_names_...` |
             | `launched-not-null` | `launched` is declared not nullable | 6 failed, exit `101`, incl. `the_games_grid_order_is_the_generated_sort_clause` and `a_launch_order_puts_the_never_launched_group_last_either_way` |
             | `default-every-view` | the Games default is applied to every view | 2 failed, exit `101`: `the_games_grid_order_is_the_generated_sort_clause` and the media cursor test — the **media** pins are what catch this |
             | `default-wrong-view` | the Games default is wired to the media scope | 6 failed, exit `101`, incl. `a_vault_nobody_has_launched_reads_the_way_it_read` |
             | `launched-not-games-only` | `GAMES_ONLY_SORT_FIELDS` drops `"launched"` | 3 failed, exit `101`: `the_media_box_offers_only_the_sorts_it_accepts`, `a_launch_orders_the_games_view_and_is_refused_by_the_media_view`, `a_sort_without_a_direction_means_the_fields_own` |
             | `plan-fills-grid` | `for_query` fills `Sort::grid()` in again (the bug this card hit) | 4 failed, exit `101`: every test about the Games default, incl. `the_games_grid_walks_every_row_once_by_cursor` |
             | `games-one-key` | `Sort::GAMES` drops its `updated_at` second key | 5 failed, exit `101`, incl. `a_vault_nobody_has_launched_reads_the_way_it_read` — a day-one vault falls to the `id` hash |
             | `games-order-string` | the `IS NULL` term is removed from `GAMES_ORDER` | 1 failed, exit `101`: `the_games_grid_order_is_the_generated_sort_clause` — the shipped string and the generator come apart |
             | `stamp-before-spawn` | the stamp fires before `spawn()` is checked | exit `101`: `a_launch_that_never_spawned_records_nothing` at `launcher.rs:490` — `assert_eq!(stamped, 0, "a failed spawn still recorded a launch")` |
             | `stamp-is-not-a-second` | the stamp fires with a placeholder instead of the spawn's own second | exit `101`: `a_spawn_that_dies_at_once_is_still_recorded` at `launcher.rs:469` — the stamp must sit inside the seconds measured around the spawn |

             The first desktop attempt at `stamp-before-spawn` moved the `FnOnce` call into the
             function's error paths and **did not compile**, which is not an answer; run 2 keeps one
             call site and moves *when* it fires, which is what the test reads.

             Three of the eleven were run a second time during review, from separate backups, on the
             restored tree — and each file came back byte-identical to the hash it had before:

             | case | what fired | file hash, before the break and after the restore |
             | --- | --- | --- |
             | the Games default reaches every view | exit `101`, 2 failed: `a_row_value_cursor_is_the_wrong_comparison_for_a_mixed_direction_order`, `the_games_grid_order_is_the_generated_sort_clause` | `db.rs` `47CDB8775A86…FE8DD3465` |
             | `mark_launched` also writes `updated_at` | exit `101`, 2 failed: `a_launch_records_one_second_and_moves_nothing_else`, `a_games_cursor_names_the_launch_order_and_says_when_it_has_no_launch` | same `db.rs` hash |
             | `for_query` fills the grid default back in | exit `101`, 4 failed, incl. `a_vault_nobody_has_launched_reads_the_way_it_read` and `the_games_grid_walks_every_row_once_by_cursor` | `query.rs` `DFC150651215…410FF46650` |

             **Review round.** The reviewer read the diff line by line and re-ran the gates above on
             the tree after the restores; no code changed in review. Four doc fixes came out of it:
             the `last_launched` fact had been pasted twice into `docs/DEVELOPMENT.md`, the no-index
             reason appeared in four places and now has one home (invariant 46), this item's clippy
             row rested on a warm 3.2 s run until the whole-workspace run above replaced it, and two
             stale schema-version numbers in `docs/DEVELOPMENT.md` headings (v8 and v12) were dropped
             in favour of pointing at `SCHEMA_VERSION`, which is where the number lives.

             **Not measured, said out loud**

             | thing | why |
             | --- | --- |
             | a real launch through the running app | no app was started here. `launcher::launch` is tested against a real `whoami.exe` spawn and a real `Command`, and `mark_launched` against a real vault, but nothing wired the two together in a running window |
             | the column rendered on screen, and the grid sorted by it | no screenshot, no browser. `svelte-check` type-checks `ItemEditor.svelte`; it does not read the markup, and no test asserts the row's text |
             | v17 against a real vault that predates it | the migration tests build an old-schema vault in a scratch folder. Nobody ran v17 over the operator's own vault file, and no timing was taken on a large one |
             | the cost of the new order at 100 k items | `filter_scale_probe` was not run. It reads `db::GRID_ORDER` as "the grid order", so even running it would not measure the Games default |
             | whether the Games grid wants an index | not run, so none shipped. This is the one open decision on the card |
             | `sort:launched` typed by a person in the box | the parser, the refusal and the suggestion lists are tested in code; nobody typed it |
             | a game opened outside the app staying `never` | that is the NULL path, and it is the path the migration tests exercise — but no external process was started to check it end to end |
             | a failed stamp write | `launch_item` prints to stderr and still returns the launch. No test drives a write that fails |
             | two launches inside the same second | `launch_secs()` is whole seconds; the ruling wants one date and not a count, so the collision is the accepted shape rather than a measured one |

             Nothing was committed by the author of this item: the tree was left dirty with the files
             this item names, on top of `d1cefed`, and the review round above is what committed and
             pushed them. The commit hash is in the card's comment.

98. **Can four wire fields that nothing reads be deleted without losing anything a person
              can see?** (#60: `JobInfo.label`, the nested `sub_done`/`sub_total`/`sub_current`,
              `ClipReport.images_found` and the site-settings copy of the login fact come out of
              the wire with their `api.ts` mirrors; the operator's ruling of 2026-12-31 — "a
              field nothing reads gets deleted, not wired up to look used" — overrules the
              2026-12-22 comment that asked for the nested counts to be drawn)

              The card was written against a tree that no longer exists. It names
              `crates\goon-core\src\jobs.rs` and `ingest.rs`; both files have lived under
              `apps\desktop\src-tauri\src\` since the desktop crate absorbed the core, and the
              line numbers it quotes for the clip path and the settings commands are four to
              eight hundred lines off. Two of its names are wrong in the other direction too: the Rust row
              behind `get_site_settings` is `SiteRow`, not `SiteSetting`, and `ClipReport` never
              had an `imagesFound` mirror in `api.ts` at all — so the clip count was already
              invisible to the UI before this card, and deleting it took no type away. Every
              claim below was measured on the tree this card changed, not on the card's copy of
              it.

              **Each deleted field was a second copy of a fact the screen already drew.** The
              first column is the field, the second is what a `git grep` over the whole tree found
              reading it, the third is the carrier that stays:

              | field | who read it | where that fact still reaches a person |
              | --- | --- | --- |
              | `JobInfo.label` ("20 selected", "bookmarks.html") | nothing in `apps\desktop\src` — `ActivityBar.svelte` builds the row's words in `jobLabel`, never from a wire label. Its two test readers (`assert_eq!(label, "600 selected")`) were re-pointed at `total` | `done`/`total`: the strip prints `bulk store 0/600`, so the size of the selection is on screen as the denominator. The *name of the thing the run was started on* is what `current` says once the run starts |
              | `JobInfo.sub_done` / `sub_total` | nothing; the pair existed for #49 and no reader ever drew it | the batch's own `done`/`total`. The nested pair was the #49 bug's shape, not its fix |
              | `JobInfo.sub_current` | nothing | `current`, which `ActivityBar.svelte` draws as the item line — the same "which item" fact |
              | `ClipReport.images_found` | nothing in the app; `api.ts` never declared the key, so the UI could not have read it. Only the two `#[ignore]`d live rehearsals asserted on it | the sentence in `note`: `keep_f95_cover` writes "…{n} attachment image(s) on the page…" and the e-hentai fetcher writes "{n} page(s) listed under Sources", and `LibraryView.svelte::announceClip` prints that sentence as the clip's detail line |
              | `SiteRow.needs_cookie` (the card's `SiteSetting.needs_cookie`) | nothing. `SettingsPanel.svelte` gates the cookie box on `SiteInfo.needsCookie`, which comes from `known_sites`, and it does that in both places it draws a site row | `SiteInfo.needsCookie`, untouched, is the one carrier. The box and its tooltip behave exactly as they did |

              **The nested handle writes nothing at all now.** `JobHandle::child()` shares the
              cancel flag and stops there: `set_progress` and `set_note` on a nested handle return
              without touching the row. The card's 2026-12-22 wording ("draw `sub_done`/`total`")
              is overridden by the newer ruling; the alternative reading — route the nested detail
              into `note` instead — was rejected, and this is the one place this card does not do
              what the card's prose says. Why: `note` and `current` are the **two lines the strip
              draws**, and three workers take a child handle today —
              `bulkstore.rs::run_work` (the video branch), `bulkstore.rs:869` (one source's hold)
              and `lib.rs::re_enrich_items` (`let scope = job.child()`). Any one of them writing
              `note` would replace the batch's sentence mid-run and `current` would name whichever
              source a worker happened to be reading, which is #49 again in a smaller shape. A
              nested write is therefore ignored rather than moved, and the surviving carriers are
              the owner's `current` and `note`. The no-op is asserted, not assumed:
              `a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs` runs the
              `re_enrich_items` shape (item 2 of 85, a worker inside it) and reads back the item
              line, the sentence and the counts.

              `Jobs::start` lost the argument with the field: `start(kind)` instead of
              `start(kind, label)`, because an unused parameter is a `-D warnings` failure and a
              parameter nobody passes is a second copy of the same dead fact. Counted by script
              rather than by eye: the crate now holds **52** `.start("<kind>")` calls (**53**
              counting the one inside a doc comment), all 13 kinds among them, and a grep for a
              call that still passes a second argument answers **0** across the whole workspace.
              `cargo check -p goonflow-desktop --all-targets` is what proved no call site was
              missed, and the row itself is unchanged in every other respect.

              **The job-kind half of the card (#5) had already shipped** in `b5042bb`; this card
              verified it and made it a check. Every kind this app starts was listed by reading
              each `.start("<kind>"` call in `apps\desktop\src-tauri\src`: **13** —
              `bookmarks, clip, enrich, extract, facts, games, image, images, matches, store,
              updates, video, videos` — and `JOB_LABELS` has **13** rows, so nothing falls through
              to a borrowed word. `tools\job-kind-check.js` is new and owns two things that rot
              without a compile error: a kind added in Rust with no row, and the fallback
              (`JOB_LABELS[kind] ?? kind`) replaced by a quoted default, which is the original
              #60 bug wearing a hat — an extension clip printed as `updates: clipped …` because
              the ternary chain ended in "updates". `activity.svelte.ts` cannot be imported in
              node (module-level `$state`, and it imports `@tauri-apps/api/core`), so the check
              cuts the pure helpers out of the shipped file, strips their type annotations,
              refuses to run if the strip changed a body, and **calls** the result.

              | gate | state |
              | --- | --- |
              | `powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -tag m60` | **passed** — `cargo test --workspace --all-targets` exit `0`, **540 passed / 0 failed / 16 ignored** across the ten test binaries (goon-core **245**, goonflow-desktop **246**, the other eight **49**), `compile errors: none`. The log filter answered exit `0` too: **3 113 480** raw lines / 298 920 423 bytes, **3 108 000** standing-noise lines dropped, **6 016 bytes** kept of a 5 242 880 budget. Verdict log `tools\cargo-test-m60.log`, counts copied into `tools\last-test-summary.txt`; both are gitignored artifacts. The desktop binary alone ran **211.79 s** under `--all-targets`; its 13 ignored tests are the live rehearsals, so nothing on the network ran. The run's wall clock was not timed as one number, so none is quoted. Re-run as **`-tag m60ship`** once this item's text was in the tree — the privacy guard reads tracked `.md` files, so a doc round has to be gated too — and it answered the same: cargo exit `0`, filter exit `0`, **540 / 0 / 16**, `compile errors: none`, desktop binary **215.23 s**, verdict log `tools\cargo-test-m60ship.log` |
              | `cargo test -p goonflow-desktop --lib` | **passed** — exit `0`, **246 passed / 0 failed / 13 ignored** in 91.27 s. Four tests are new (`jobs::tests::a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs`, `jobs::tests::the_job_row_carries_no_second_copy_of_a_fact`, `ingest::tests::the_clip_row_sends_the_sentence_and_not_a_second_count`, `integration_tests::the_cookie_box_gates_on_one_row_and_not_two`); 242 → 246 is those four. The `sqlcipher_mlock: VirtualLock() … LastError=1453` lines between test names are the standing noise in `tools\test-noise.txt`, not failures |
              | `cargo test -p goon-core --lib` | **passed** — exit `0`, **245 passed / 0 failed / 3 ignored** in 6.64 s. Nothing in this crate changed; it ran because the card's field names live in its history |
              | `cargo clippy --workspace --all-targets -- -D warnings` | **passed twice**, and both runs are named because a warm cache is not evidence. First run on these bytes: exit `0`, **4.18 s**, three log lines — one `Compiling goonflow-mcp`, one `Compiling goonflow-desktop`, `Finished` — and **0 error / 0 warning** lines, so the one crate this card changed was linted. Forced run: the eight touched `.rs` files had their mtimes set forward and the same command re-ran — exit `0`, **2.47 s**, `Checking goonflow-desktop`, again **0 / 0**. Neither run is whole-workspace-fresh: `goon-core` and `goon-vault` answered from cache because nothing in them changed |
              | `cargo fmt --all --check` | **passed** — exit `0`. It did **not** pass first: exit `1`, **9** diffs in **6** files, all of them this card's own new or rewritten lines. `cargo fmt --all` was applied, the check re-run green, and the diff after it is the shipped one |
              | `npx.cmd svelte-check --threshold error` (in `apps\desktop`) | **passed** — exit `0`, "found 0 errors and 0 warnings". `api.ts` lost `JobInfo.label` and `SiteSetting.needsCookie`, and no component was reading either |
              | `npm.cmd run build` (in `apps\desktop`) | **passed** — exit `0`, 140 modules, `index-CFXvh6o0.js` 179.81 kB, `index-CxDroCQS.css` 18.17 kB, 1.10 s. Both output names are the same digest item 97 recorded, which is the measured proof that two type-only deletions changed nothing in what ships |
              | `node tools\job-kind-check.js` | **passed** — exit `0`, **51 assertions OK**: 26 for the 13 kinds (a row, and a row that says something), 13 for a row naming a job the app never starts, and the unknown-kind cases run for real |
              | `node tools\job-kind-check.js --self-check` | **passed** — exit `0`, **5/5 breaks fired**, each naming its own line: the fallback replaced by `"updates"`, the fallback emptied, a kind with no row, a row for a job nothing starts, and `jobLabel` printing a fixed word. `%TEMP%\goon-job-kind-check` removed afterwards (`removed: true`), and the shipped tree answered `0` in the same run |
              | `node tools\char-audit.js` | **passed** — exit `0` twice: `12 file(s) audited, CLEAN` with every path this card touched named as an argument (eight `.rs`, `api.ts`, the two docs, and `job-kind-check.js` — which is new and untracked, and `char-audit` enumerates `git ls-files`, so a new file is invisible to a bare run), and `184 file(s) audited, CLEAN` for the full tracked tree. Every file here is UTF-8 without a BOM and holds no CR byte; the deltas are em dashes, ellipses and one `·`, all characters the rest of the repo already uses |
              | `cmd /c "cargo test -p goon-core audit -- --nocapture"` | **passed** — exit `0`, **4 passed / 0 failed** with the coverage line `fixture audit: 181 tracked text files, 141 content-shaped urls, 0 not obviously fake`. This is the guard that reads every tracked `.md` too, so the text of this item is itself what was scanned for real ids and real local paths — including the four sha-256 fragments in the table below, which are truncated with an ellipsis rather than written whole |
              | `node tools\plan-refs.js` | **failed, and unchanged by this card** — exit `1`, **354 citations: 14 definition-in-range, 16 name-in-range, 115 failed, 209 not measured**. The same tool in a clean worktree of `2edd63f` answered the same four numbers, so nothing this card wrote moved a citation and none of the 115 names a file this card edited; they are the plan documents quoting line numbers from before the files moved into the desktop crate |
              | `node tools\command-readers.js` | **passed** — exit `0`, 95 registered commands, `invoke()` naming an unregistered command: **0**. No command was added, renamed or removed — #60 deleted *fields*, not commands — so the same two known rows are all it names (`probe-only close_window`, `unreached preview_mod`) |
              | `node tools\extension-check.js` | **passed** — exit `0`, "all cases OK"; `--self-check` **passed**, exit `0`, **11/11 guard cases OK**. It needed no edit: it compares the two extension trees with each other and against `cookies.rs` keys, and the deleted `SiteRow.needs_cookie` is not a cookie *key*. `extension-check.js` also never reads `api.ts` shapes, so the TS mirror deletions are outside its reach — that is why the wire key lists below are in Rust instead |

              **Every new assertion was shown able to fail.** Seven breaks, each one a byte edit
              made and undone outside the shell (Node reads the file as a buffer and writes the
              buffer back), each checked by sha-256 before and after, each re-run green afterwards.
              The hash is the whole file, so "restored" means byte-identical rather than "looks
              the same":

              | break | what it pretends | broken | the assertion that fired | restore |
              | --- | --- | --- | --- | --- |
              | drop the `if self.nested { return; }` guard from `set_progress` | a child handle is back on the batch counts (#49) | exit `101` | `nested_worker_cannot_destroy_the_owner_counts` **and** `a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs` | byte-exact, `9525f0f3e79da410…bc5ae237`, then exit `0` |
              | `set_progress` stops writing `current` | the run stops saying which item it is on | exit `101` | `a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs` (plus the two #49 tests that also read the item line) | byte-exact, same hash, then exit `0` |
              | put `sub_total` back on `JobInfo` | the deleted nested count returns to the wire | exit `101` | `the_job_row_carries_no_second_copy_of_a_fact` — the key list comes back holding `subTotal` | byte-exact, same hash, then exit `0` |
              | remove "…{n} attachment image(s) on the page…" from the f95 sentence | the surviving prose loses the number the deleted field carried | exit `101` | `f95_covers_keep_the_original_and_the_tile` | byte-exact, `d81f61808da3b627…b9364faf`, then exit `0` |
              | put `images_found` back on `ClipReport` | the same fact in the row twice | exit `101` | `the_clip_row_sends_the_sentence_and_not_a_second_count` — the key list comes back holding `imagesFound` | byte-exact, same hash, then exit `0` |
              | put `needs_cookie` back on `SiteRow` | the settings row carries the login fact a second time | exit `101` | `the_cookie_box_gates_on_one_row_and_not_two` | byte-exact, `c07f34a278fbbe50…9ab7181e`, then exit `0` |
              | `JOB_LABELS[kind] ?? "updates"` | the shipped #60 bug: an unknown kind borrows the update check's word | exit `1` | `an unknown kind prints its own name`, and three more lines with it | byte-exact, `87d7c0838b52f8ac…9191de7b`, then exit `0` |

              **The key lists are the wire half.** `the_job_row_carries_no_second_copy_of_a_fact`,
              `the_clip_row_sends_the_sentence_and_not_a_second_count` and
              `the_cookie_box_gates_on_one_row_and_not_two` serialise the real rows with
              `serde_json` and assert the **whole sorted key set**, so a re-added field is a failed
              assertion and not a silent return; the cookie one asserts both sides — `SiteInfo`
              still sends `needsCookie` (the box needs it) and `SiteRow` does not. Grepped the
              same way, the tree after this card:

              | name searched | where | hits |
              | --- | --- | --- |
              | `sub_done`, `sub_total`, `sub_current` | `apps\desktop\src-tauri\src` | **0** code lines — the only two hits are this card's own doc comment and the test that names the four deleted fields |
              | `subDone`, `subTotal`, `subCurrent`, `imagesFound` | `apps\desktop\src`, `extensions\` | **0** |
              | `.label` on a job row | `apps\desktop\src` | **0**. The `.label` hits that remain are other shapes: window labels (`lib.rs`, `LibraryView.svelte`), a mod's attachment label (`ItemEditor.svelte`), and suggestion rows (`api.ts`, `QuerySuggest.svelte`) |
              | `images_found` | `apps\desktop\src-tauri\src` | **3** production lines, all `EnrichReport`, which this card does not touch (see below), plus this card's comments |
              | `needs_cookie` | `apps\desktop\src-tauri\src` | the function in `cookies.rs`, its uses in the paste guards and in `companion.rs`, and `SiteInfo.needs_cookie` — one carrier, read twice by the panel |
              | `.start("<kind>", …)` | the whole workspace | **0** — every call passes the kind alone |

              **What this card deliberately left alone.** `EnrichReport.images_found`
              (`ingest.rs`) is a *different* field that the card's name matches loosely; it is
              still written by the re-enrich loop (`report.images_found += meta.images.len()`) and
              still asserted by four tests, and it is **not read by any screen either**. Deleting
              it is the same ruling applied to a field the card does not name, so it stays, named
              here rather than quietly kept: a sweep for unread wire fields has found more. The
              dated live transcript at the top of this file (`images_found 15`, 2026-11-11) is
              history and is not rewritten — the field it names no longer exists, and this item is
              where that is recorded. `SiteInfo.needsCookie`, `cookies::needs_cookie`, the
              SourcesPanel and SettingsPanel cookie box, and the two live `#[ignore]`d clip
              rehearsals' *behaviour* are untouched; the rehearsals now read the picture count out
              of the sentence (`named_picture_count`) instead of out of a number that is gone.

              | not measured | why |
              | --- | --- |
              | the strip, on screen, during a real 85-item re-fetch | no probe ran against a live batch this round. `a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs` measures the row the strip would draw, and `tools\bulk-store-probe.js` is the tool that would watch a real run — it was not run |
              | a real clip through the browser extension | the companion clip path still starts a `clip` job and the note still carries the sentence, but no live clip was made; both rehearsals that fetch f95 and e-hentai stay `#[ignore]`d, and 13 ignored tests are reported as 13 ignored, not as green |
              | the settings and pairing pages rendering | `svelte-check` proves the types and `npm run build` the bundle; nobody opened the panel to watch the cookie box appear for f95 and stay away for dlsite |
              | whether one carrier is enough for "which source" inside an item | the fact is gone from the wire. If it turns out someone needs it back, it comes through `current` from the owner, and that is a new card, not a leftover of this one |
              | whether the strip looks right, not just reads right | the row's `current`/`note`/counts are asserted in Rust, and `ActivityBar.svelte` is unchanged, so the drawing code is the one that shipped before this card. No live session was opened to look at it |

              **Review round.** The reviewer read the diff line by line and re-ran the gates on the
              restored tree: the whole workspace again as `-tag m60rev` (exit `0`, 823 s, the same
              **540 / 0 / 16**, `compile errors: none`), a fresh whole-workspace clippy (exit `0`,
              461 s, 0 error and 0 warning lines, 19 `Checking`/`Compiling` lines), `goon-core` and
              `goonflow-desktop` separately (245 / 0 / 3 and 246 / 0 / 13), `audit::` (4 / 0),
              `svelte-check`, the build, `char-audit` and the control-byte scan. Three of the seven
              falsifications were re-run there from separate backups, each file back byte-identical:
              the `if self.nested { return; }` guard gone (exit `101`, 2 failed —
              `nested_worker_cannot_destroy_the_owner_counts` and
              `a_batch_re_fetch_names_the_item_it_is_on_while_its_worker_runs`; `jobs.rs`
              `9525F0F3E79D…DBC5AE237` before and after), the f95 sentence losing its count (exit
              `101`, 1 failed — `ingest::tests::f95_covers_keep_the_original_and_the_tile` at
              `ingest.rs:3857`; `ingest.rs` `D81F61808DA3…B9364FAF`), and `JOB_LABELS[kind] ?? kind`
              replaced by `"updates"` (the new check answered exit `1` with 5 of its 51 assertions
              failing; `activity.svelte.ts` `87D7C0838B52…9191DE7B`). The counted claims were also
              verified by a second script rather than trusted: **53** `.start("<kind>")` call sites
              across **13** kinds, **0** of them passing a second argument, **13** `JOB_LABELS` rows
              with none missing and none naming a job nothing starts. No code changed in review; four
              doc fixes did — the `start(kind)` sentence was missing its second half, two rows of the
              grep table had been joined onto one line, the closing line counted nine files where the
              tree holds twelve, and §4 had lost its blank line.

              Nothing was committed by the author of this item: the tree was left dirty on top of
              `2edd63f` ("Games remember their last launch") with the **twelve** files this item
              names — nine under `apps\desktop\` (eight `.rs` and `api.ts`), the two docs, and the new
              `tools\job-kind-check.js` — and the review round above is what committed and pushed
              them. The commit hash is in the card's comment.

99. **Can a `.rar` be unpacked by the door that already unpacks a `.zip`, without
              inventing a folder or a number that is not there?** (#137: **Extract…** takes a
              single-volume `.rar` apart next to the archive, attaches the folder as a
              `local` source so **▶ Launch** answers for it, and answers a `.7z` and a
              split `.rar` with a sentence that names the archive. The `.zip` half of #17 is
              unchanged except for two entry-name spellings both containers now refuse.)

              **The reader decides the shape, and #94 had already measured it.** A rar entry
              has no partial read: one call returns the entry's whole bytes in one `Vec<u8>`.
              So the rar half of `extract.rs` unpacks each entry into memory and writes it
              out itself, and never calls the library's own extract — which would hand the
              vendored C reader a destination and let it create folders this module has not
              screened. That is also why the size question is answered from the *header*,
              before the read: `extract::MAX_RAR_EXTRACT_ENTRY_BYTES` (**536 870 912 B**) is
              where holding one entry stops being a copy and starts being the machine's
              memory, and an entry over it is refused by name and size rather than attempted.
              The zip path needs no such ceiling because a zip entry streams (`io::copy` off
              the deflate reader), and it keeps no ceiling of its own — the two numbers are
              separate facts, so moving one cannot silently move the other.

              **Four things the reader does that a zip does not, each measured rather than
              assumed.** They are the reason the rar half is not a copy of the zip half:

              | what was measured | how | what it means for extraction |
              | --- | --- | --- |
              | An entry name containing `:` arrives with the `:` already gone — `evil:x.txt` lists as `evil_x.txt`, `C:\abs.txt` lists as `C_/abs.txt` | `a_colon_in_a_rar_entry_name_never_reaches_the_disk_as_a_colon`; the reader replaces `:` inside `Archive::ConvertFileHeader` (`arcread.cpp:1426-1427`), which the old-header read calls at `arcread.cpp:361` | a rar cannot open an NTFS alternate data stream and cannot name a drive: both spellings land **inside** the game folder as ordinary names. `safe_join`'s `:` rule is therefore a zip rule in practice — the `zip` crate hands entry names over untouched, and that is where the refusal fires (`the_zip_path_refuses_the_same_windows_spellings`) |
              | A part ending in a space or a dot survives the reader (`.. \evil.txt` lists with the space) | `a_name_windows_would_resolve_differently_is_refused_too` | Windows strips a trailing space or dot when it resolves a path, so `".. \evil.txt"` *is* traversal by the time a file is created, and `"x.txt."` would land under a name the archive never spelled. Both abort the whole run |
              | `0xffffffff` in the old header's unpacked-size field is **not** 4 GiB — it means "no size recorded", and the reader reports its not-defined marker `INT64NDF` = **9 223 372 034 707 292 159** | `an_entry_whose_size_the_header_never_recorded_is_refused_too` prints the listing's own number; `rartypes.hpp:30` (`INT32TO64(0x7fffffff,0x7fffffff)`) and `arcread.cpp:327-335` | an unrecorded size is the worst case for a whole-entry read: the reader unpacks until the compressed data runs out, so nothing bounds what lands in memory. The refusal names the number the reader reports, which is the only size this build is ever given |
              | The library's `FileHeader` exposes split, encrypted, solid and directory flags and **no redirect type** — so nothing here can ask "is this entry a link" while screening names | the wrapper's own `FileHeader` fields, and `a_link_entry_in_a_rar_cannot_become_a_link` | the protection is structural instead of a flag test: this module writes plain files with its own `fs::write` calls and never asks the library to extract, so no link, junction or reparse point can appear on this path. Measured on the header shape the vendored reader itself calls a Unix link (`HostOS == HOST_UNIX`, `FileAttr & 0xF000 == 0xA000`, `arcread.cpp:307`): the entry lists as an ordinary entry, the reader hands back **zero bytes** for it, and what lands is a regular file of length 0 — the link's target text never reaches the disk |

              **The fixtures split the same way #94 left them.** The builders in
              `archive::tests` write the **old generation** (their signature is
              `Rar!\x1a\x07\x00`, which the reader's `archive.cpp:112` calls `RARFMT15`), and
              that is all this repository can synthesise: RAR5 headers are BLAKE2sp-checked
              and the vendored library is reader-only, so no RAR5 repack can be written here
              at any size. The real archives under `tests\data\rar` carry the RAR5 half —
              `comment.rar` and `unicode-entry.rar` (signature `Rar!\x1a\x07\x01\x00`,
              `archive.cpp:116` → `RARFMT50`), which is what proves the real unpacker rather
              than a stored passthrough, since both hold a compressed entry. `crypted.rar` and
              `archive.part1.rar` are old generation, as `tests\data\rar\PROVENANCE.md` says.
              Every test that touches a real fixture **copies** it into a `%TEMP%\goon-*`
              folder first, so nothing can ever write beside a checked-in archive.

              **What each refusal says, word for word.** Every one names the thing it refused,
              and each is pinned by a test that asserts the words, not just the failure:

              | asked | the sentence | the test |
              | --- | --- | --- |
              | a `.7z` | `D:\games\pack.7z is a 7z, and this build has no 7z reader — nothing was extracted; unpack it with your own archiver and add that folder` | `a_7z_answered_by_name_rather_than_by_an_empty_folder` (and `plan` gives a 7z no plan at all, so the editor draws no button that could only fail) |
              | volume 1 of a split set | `D:\games\Game.part1.rar is volume 1 of a split rar — this build extracts a single-volume archive, so join the volumes first or unpack the set with your own archiver` | `a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself` (a) |
              | an entry that runs on into another volume | `"big.bin" continues in another volume of this rar — this build extracts a single-volume archive, so join the volumes first or unpack the set with your own archiver` | the same test, (b), on a header with `SPLIT_AFTER` set under a name that says nothing |
              | a real part-1 lying on its own | `the listing stops here: another volume of this set is not beside it (…)`, in `archive::rar_listing_says` | the same test, (c): the fixture is renamed to `renamed-volume-one.rar`, so the file-name guard cannot be what answers, and the census over the scratch folder is unchanged afterwards |
              | an entry over the ceiling | `"video.big.wmv" is 2000000000 B, over the 536870912 B this build can hold for one rar entry — a rar entry is read whole into memory, so an entry that big has to be unpacked by a tool that streams it` | `an_over_cap_rar_entry_refuses_by_name_and_size_before_anything_is_read`, and `cap_problem` answers `None` exactly at the ceiling — a wall, not a worry that fires early |
              | an entry whose size was never recorded | `"mystery.bin" is 9223372034707292159 B, over the 536870912 B this build can hold for one rar entry — a rar entry is read whole into memory, so an entry that big has to be unpacked by a tool that streams it` — the same sentence, with the reader's marker where a real size would have been | `an_entry_whose_size_the_header_never_recorded_is_refused_too` |
              | a password-protected entry | `archive entry ".gitignore" is password-protected and this build holds no rar password — nothing extracted` | `a_password_rar_is_refused_by_name_before_a_folder_exists`, on the real `crypted.rar` |
              | an entry that escapes the folder | `archive entry "../evil.txt" tries to escape the game folder — nothing extracted` | `a_rar_zip_slip_aborts_the_extract_and_leaves_no_folder`, which also asserts the escaped name is named, that `dest` does not exist afterwards, that the census over the archive's own folder is unchanged, and that **no entry was ever announced to the progress line** — a rar refused from its headers never gets as far as announcing work, which is the one fact that tells the pre-flight apart from the guard in the write loop |
              | a destination that already exists | `D:\games\Foo already exists — nothing was extracted or overwritten; delete that folder to extract again, or add it as a source` | `extracting_a_rar_twice_is_refused_and_stacks_no_second_copy` and `a_second_extract_of_the_same_rar_is_refused_and_stacks_nothing` |
              | a rar that lists nothing (empty, truncated, or a fake header) | `D:\games\fake.rar lists no entries — nothing was extracted; the rar is empty or truncated` | `an_empty_rar_and_a_fake_rar_say_so_and_invent_no_folder` — the fake header (`Rar!\x1a\x07\x01\x00` plus junk) is the shape #94 measured as *no entries and no error*, which is exactly the quiet zero that must not become an empty game folder |
              | a rar asked of the launcher | `D:\games\Foo.rar is a rar — press Extract… below to extract it into a launchable folder (the archive is never touched)`; a 7z answered the same way answers `D:\games\pack.7z is a 7z, and this build has no 7z reader — unpack it with your own archiver and add that folder` instead — a different sentence from the extractor's, because it is a different door and promises nothing | `zip_and_missing_paths_explain_themselves`, extended this round: the 7z sentence is also asserted **not** to point at **Extract…**, because `plan` shows no such button for a 7z |

              **The two doors still differ on purpose.** A zip destination that already exists
              is adopted and linked — that is what #17 was tested to do, and it is left alone.
              A rar destination that already exists is **refused**: adopting a folder means the
              folder's contents agree with the archive, and a rar cannot be checked against a
              folder without unpacking every entry again to find out, so the honest answer is
              the sentence above. The asymmetry is said in a comment at the rar branch of
              `extract_for_item` and it is the one place this card does not make the two
              containers behave alike.

              **What "the game can now be launched" was measured against.** No app window was
              opened, so the claim is carried by the row and the resolver, which is what
              **▶ Launch** reads: `extract_for_item` writes exactly one `site='local'`
              `file:///<folder>` row beside the archive's own row, `game_folder` unwraps the
              single top-level folder a repack wraps everything in, `local_source_path` then
              hands the **folder** to `launcher::resolve` rather than the archive, and the
              plan comes back `ok` naming the exe at that folder's top level with the folder as
              cwd. Two measured details sit under that: `game_folder` returns `dest` itself
              when the archive left a loose file beside its wrapper (there is nothing to
              unwrap), and `launcher::top_level_exes` looks at a folder's top level **only** —
              which is exactly why linking the inner folder is what lights Launch up. A second
              extract cannot stack a second row either way: `extract_rar` refuses the folder,
              `Jobs::start("extract")` answers `None` while an extract job runs, and
              `db::insert_source` is `INSERT OR IGNORE`.

              **The wire moved, and only where the name was a lie.** `ExtractPlan.zip` became
              `ExtractPlan.archive` — the field could hold a rar, so leaving the old name in the
              type would have been a comment waiting to be believed. Its `api.ts` mirror followed,
              with a one-line note that it is a zip or a rar. `ExtractReport` gained a
              `#[derive(Debug)]` and nothing else (its five fields are the ones #17 shipped, and
              no `api.ts` mirror reads them: the editor reloads the item instead). The button reads
              **Extract…** instead of **Extract zip…**, the confirm sentence no longer promises
              that an existing folder is linked — that half is true of a zip and false of a rar —
              and the editor's "Unpacks to" row now says *that folder is already there* rather than
              *already unpacked*, which is the state `already_extracted` actually reports for both
              containers. The job kind is still `extract`, so `tools\job-kind-check.js` needed no
              new row. Outside `extract.rs`, a word changed in `launcher.rs` (the answer for a
              loose archive), in `lib.rs` (three comments and a command doc), in `archive.rs` (five
              `pub(crate)`s and nothing else), in `api.ts`, in `ItemEditor.svelte`, and in the three
              docs that told a person to unpack a `.rar` with their own archiver.

              **Every gate this card could run was run, and each row says what its number
              covers.** A row that was not run says **not measured** rather than borrowing a
              neighbour's green, and a gate that failed on the way is recorded failing — three of
              them did fail on the way, and each one is what found a real bug: the desktop lib
              caught the loose-archive sentence losing the word it has to say, clippy caught a lint
              `cargo test` walks straight past, and `svelte-check` caught the UI still reading the
              wire field the rename deleted.

              | gate | state |
              | --- | --- |
              | `powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -tag m137` | **passed**, exit `0`, **815.6 s**, **559 passed / 0 failed / 16 ignored** across **10** test binaries on `cargo test --workspace --all-targets`; log filter exit `0` (within budget), compile errors: none. Verdict log `tools\cargo-test-m137.log`, counts copied straight to `tools\last-test-summary.txt`. The `audit` tests were green with the docs of the previous round in place; the splice itself is covered by the `m137ship` row below. |
              | `cargo test -p goonflow-desktop --lib extract::` | **passed**, exit `0`, **4.5 s**, **24 passed / 0 failed / 0 ignored**, 0 `error` / 2 `warning` lines, the 2 `warning` lines are cargo's linker note **LNK4099** about `libopenssl_sys-0dcc0dc53488a108` — a missing `.pdb` for a prebuilt dependency, a line that names nothing this card touched — plus cargo's summary of that one line. `tools\test-noise.txt` does not list it, so the verdict log keeps it, 0 `Checking`/`Compiling` lines, nothing was recompiled — the crate answered from cache, last line: `test result: ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in`, The seconds on this row are a warm answer: the crate answered from cache. The rebuilds this card did cause are in the falsification table, where every run carries its own seconds, and none of these numbers is offered as a build benchmark. |
              | `cargo test -p goonflow-desktop --lib` | **passed**, exit `0`, **160.3 s**, **265 passed / 0 failed / 13 ignored**, 0 `error` / 2 `warning` lines, the 2 `warning` lines are cargo's linker note **LNK4099** about `libopenssl_sys-0dcc0dc53488a108` — a missing `.pdb` for a prebuilt dependency, a line that names nothing this card touched — plus cargo's summary of that one line. `tools\test-noise.txt` does not list it, so the verdict log keeps it, 0 `Checking`/`Compiling` lines, nothing was recompiled — the crate answered from cache, last line: `test result: ok. 265 passed; 0 failed; 13 ignored; 0 measured; 0 filtered out; finished in`, It did **not** pass first: on the first run of this gate the exit was `101` with one failure — `launcher::tests::zip_and_missing_paths_explain_themselves`, because the new loose-archive sentence had lost the word `extract` the shipped test asserts. The wording was fixed rather than the assertion loosened, and that test now carries the rar and 7z cases as well. The ignored tests are the live rehearsals: nothing on the network ran. These are the numbers on the bytes restored after all 26 breaks. Re-measured once more after the last three breaks, on bytes that hashed back identical: exit `undefined` in **undefined s**, null. |
              | `cargo test -p goon-core --lib` | **passed**, exit `0`, **10.1 s**, **245 passed / 0 failed / 3 ignored**, 0 `error` / 2 `warning` lines, the 2 `warning` lines are cargo's linker note **LNK4099** about `libopenssl_sys-0dcc0dc53488a108` — a missing `.pdb` for a prebuilt dependency, a line that names nothing this card touched — plus cargo's summary of that one line. `tools\test-noise.txt` does not list it, so the verdict log keeps it, 2 `Checking`/`Compiling` lines, **2** crates were re-checked — the cache was cold for everything downstream of the three files the falsification round rewrote 26 times, so this is not a warm run and the seconds are not a warm-run number, last line: `test result: ok. 245 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out; finished in `. |
              | `cargo clippy --workspace --all-targets -- -D warnings` | **passed**, exit `0`, **9 s**, 0 `error` / 0 `warning` lines, 19 `Checking`/`Compiling` lines, **19** crates were re-checked — the cache was cold for everything downstream of the three files the falsification round rewrote 26 times, so this is not a warm run and the seconds are not a warm-run number, last line: `Finished `dev` profile [unoptimized + debuginfo] target(s) in 8.82s`, It did **not** pass first: exit `101`, `clippy::needless_borrows_for_generic_args` on the new sha-256 helper (`h.update(&fs::read(path).unwrap())`) plus the `could not compile` line under it — a lint only clippy bites, which is why `cargo test` had already gone green over it. No whole-workspace-fresh clippy was run this round. |
              | `cargo fmt --all --check` | **passed**, exit `0`, **0.8 s**, 0 `error` / 0 `warning` lines, 0 `Checking`/`Compiling` lines, nothing was recompiled — the crate answered from cache, `cargo fmt --all` (exit `0`) was applied *before* this check, so this row does not claim the new code arrived formatted — it claims the shipped tree formats clean. |
              | `npx.cmd svelte-check --threshold error (in apps\desktop)` | **passed**, exit `0`, **5 s**, last line: `svelte-check found 0 errors and 0 warnings`, It did **not** pass first: exit `1`, one error — `Property 'zip' does not exist on type 'ExtractPlan'` on the "Archive" fact row, which the rename missed. Found by the gate, not by the eye. |
              | `npm.cmd run build (in apps\desktop)` | **passed**, exit `0`, **2.3 s**, last line: `✓ built in 1.09s`, bundle `index-BoZHhe2Z.js` — 179.82 kB (63.79 kB gzipped), css 18.17 kB. The css digest is the file item 98 shipped; the js digest moved, which is the measured proof that a wire rename and three UI sentences reached what ships. |
              | `cargo test -p goon-core --lib audit` | **passed**, exit `0`, **3.6 s**, **4 passed / 0 failed / 0 ignored**, 0 `error` / 2 `warning` lines, the 2 `warning` lines are cargo's linker note **LNK4099** about `libopenssl_sys-0dcc0dc53488a108` — a missing `.pdb` for a prebuilt dependency, a line that names nothing this card touched — plus cargo's summary of that one line. `tools\test-noise.txt` does not list it, so the verdict log keeps it, 2 `Checking`/`Compiling` lines, **2** crates were re-checked — the cache was cold for everything downstream of the three files the falsification round rewrote 26 times, so this is not a warm run and the seconds are not a warm-run number, last line: `test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 244 filtered out; finished in `, This is the check that reads the **tracked tree** for real-shaped local paths, so it is run again after item 99 landed: item 99 names `D:\games`, `C:\Users\example` and `tests\data\rar` only. The same test on the first spliced tree, with the cache cold, was exit `0` in **468.3 s** with 4 crates re-checked. The row above is the run on the final bytes of this file. A closing run of this test on the final bytes of this file cannot be recorded in this table: this table is what that run reads, so any row it added would move the file past the run that produced it. That run, and its exit, are in the card's reply to the operator. |
              | `node tools\char-audit.js` | **passed**, exit `0`, **0.2 s**, last line: `CLEAN`, The tool enumerates `git ls-files`, so this row covers the dirty tree as it is read by `crates\goon-core\src\audit.rs`. |
              | `node tools\command-readers.js` | **passed**, exit `0`, **0.6 s**, last line: `VERDICT: pass — every command the UI calls exists`. |
              | `node tools\job-kind-check.js` | **passed**, exit `0`, **0.1 s**, last line: `VERDICT: pass — 51 assertions OK`, No job kind was added, so no new row was needed. |
              | `node tools\extension-check.js --self-check` | **passed**, exit `0`, **0.3 s**, last line: `VERDICT: all cases OK`. |
              | `node tools\svelte-muted-check.js` | **passed**, exit `0`, **0.2 s**, last line: `VERDICT: measured — the mute is on the element before the page asks it to load, it keeps f`. |
              | `node tools\plan-refs.js` | **failed**, exit `1`, **0.7 s**, last line: `354 citation(s): 14 definition-in-range, 16 name-in-range, 115 failed, 209 not measured`, A standing failure, unchanged by this card: every `FAILED` citation is in `docs\plan\76-*.md`, a plan map #137 did not touch. Measured before item 99 was spliced in: exit `1`, 115 FAILED rows and 209 not measured out of 354 citations — the same counts as the run after the splice, so the splice changed nothing here. (The run log's JSON summary says 116 and 210: a case-insensitive `Select-String 'FAILED'` also matches plan-refs' own summary line, which is one row too many. The counts here come from that summary line itself, read by node.). The `arcread.cpp`/`rartypes.hpp`/`archive.cpp` line numbers item 99 quotes are not scanned — this tool reads `docs\plan\*.md` only — so those citations are carried by the measured facts in #94, not by this check. |
              | `powershell -ExecutionPolicy Bypass -File tools\run-test.ps1 -tag m137ship` | **passed** — exit `0` on `cargo test --workspace --all-targets` in **841.1 s**, **559 passed / 0 failed / 16 ignored** across 10 test binaries, log filter exit `0` (within budget); verdict log `tools\cargo-test-m137ship.log` (git-ignored, like every `tools\*.log`). This is the run that covers the docs splice: the core `audit` tests read the tracked tree for machine-local paths, and item 99 names `D:\games`, `C:\Users\example` and `tests\data\rar` only. |
              | `#[test]` count in `extract.rs` | 5 in `extract.rs` at `HEAD` → **24** now (19 added, and the rewritten `archive_source_…` case is one of them) |

              **Every behaviour was shown able to fail.** 26 breaks across 3 files — `extract.rs`, `archive.rs`, `launcher.rs` — each one a text edit made and undone outside the shell: Node reads the file as a buffer and writes the buffer back, because a PowerShell round-trip would rewrite the em dashes in this tree. Each break is applied to pristine bytes (the file is hashed and copied to %TEMP%\goon-m137\bk\ first), each broken run is recorded with its exit and the test names that fired, each file is put back and proved byte-identical by sha-256 (26 of 26 byte-exact), and each pair is followed by a green re-run of the same test filter on the restored bytes (26 of 26 green at exit `0`). After the round the shipped files hash back to what they were before it started: `extract.rs` = `sha256 db995135418a43c50ee1f9ff2c6b6a876e1c3d5982941acbebb762630a773048`, `archive.rs` = `sha256 c3af27442ace77a1fd60c996f11a7014171b4ed63830b18773f882c2f9e59d80`, `launcher.rs` = `sha256 8b33dca2f49af6265985ff93e4b882dd21bd378d3ae3ce364f1180e6de7d0704` — every broken run above is listed under the hash it was restored away from. The broken runs are not a build benchmark: 2 of 26 took over a minute (**466.1 s** and **473.7 s**) because the crate had to be rebuilt after the rewrite, and the other 24 answered in **5.5–11.2 s**. Every row states its own seconds.

              Four things about the method belong in the record rather than under it. The first pass counted cargo's `test result: FAILED.` summary line as if it were a test, which inflated every row's count by one; the numbers here come from the `test result` line and from `test <name> ... FAILED` rows only. And **no break in this round failed to compile**, which is worth saying because an earlier round of the same card did exactly that. The first pass broke the 7z sentence by deleting its `{}` and its `archive.display()` argument, which Rust refuses as `error: argument never used` — exit `101` from the compiler, reported as if a refusal had fired. The version measured here compiles, and fires on the assertion that the refusal names the archive it was asked about. A break that cannot build is not a falsification. One round was stopped by its own command timeout in the middle of a break, so the file it was editing was left holding that break's broken bytes; the harness kept its pristine copy of the file and put it back byte-exact, every anchor matched again, and the whole round was measured again from the start. An interrupted round is recoverable, and it says so instead of leaving a broken file behind. And the round was not finished when it looked finished: after it, a count of which of this card's own tests **no break had ever tripped** still left five, so three more breaks were written — **B24**, **B25** (`game_folder`'s two answers: unwrap a single wrapper, do not unwrap a mixed top level) and **B26** (the zip write loop's cancel check, whose rar twin **B8** already breaks) — and all three fired. Two tests are still never tripped by any break, and both are named in the *not measured* table below with the reason a text edit cannot reach them. And this table arrived carrying damage of its own: six cells held `U+7B28 U+30FB` where vite had printed `✓` and `U+7AB6 U+30FB` where a tool had printed an em dash, because the generator copied those strings out of PowerShell and this console's codepage destroys anything outside ASCII. `char-audit` calls that **CLEAN** — a mangled glyph is still a perfectly legal character — so the check that catches it compares this file's non-ASCII codepoint inventory with the same file at `HEAD` and refuses anything new; it reports **0 new codepoints** in all three docs this card touched. Both generators now read the tools' own log files with node instead of trusting a shell-captured summary. A rule against round-tripping non-ASCII through a shell applies to *reading* as much as to writing, and the same off-by-one family bit twice: a case-insensitive `Select-String 'FAILED'` counts a tool's own summary line as a row, which is how the standing `plan-refs` failure got recorded as 116 rows where its log says 115.

              **26 of 26 breaks fired at least one test.** The four the card's own acceptance list asks for are behaviour breaks, not message breaks: the traversal arm of `safe_join` accepting `..` (**B1**), the ceiling moved above every size a header can declare so nothing is ever refused (**B3**), a destination that already exists being written into (**B5**), and the item being handed the archive as its source instead of the unpacked folder (**B13**). The message breaks (**B4**, **B17**, **B22**, **B23**) answer the other half of the wording — a refusal that no longer names the entry's size, or no longer names the archive, or points at a door this build never shows, is a refusal nobody can act on — and each is asserted away. Three breaks found assertions that were too loose to fail, and the assertions were tightened rather than the row written off as fine: **B18** accepted any message containing "volume", which a read that stops halfway into a spanning entry also says; **B15** never fed the one source order where its matcher is the only thing that answers; and **B16**, the headers-only pass stopping screening entry names, changed nothing at all on the first round because the write loop refuses the same name a moment before writing it, so the end state — the same sentence, no file outside the folder, no folder left — is identical either way. What does differ is what a person is told while it runs: a refusal answered from the headers announces **nothing**, while one caught in the loop announces the good entries before it gives up. Both escape tests now record every `tick` name and assert the list is empty, which is the observable the pre-flight owns; **B16** fires on it, and the whole 23-break round was run again over the new bytes so the table below is measured on the shipped file. The write-loop guard stays where it is — two guards for one path is the point, and the negative result of the first round is the measurement that says so.

              | break | what it pretends | the broken run | the tests that fired | put back, and the green re-run |
              | --- | --- | --- | --- | --- |
              | **B1-traversal-arm-accepts** (`extract.rs`, filter `extract::`) | the arm of `safe_join` that refuses `..`, a root and a drive prefix stops refusing | exit `101` in 466.1 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.66s | `a_rar_zip_slip_aborts_the_extract_and_leaves_no_folder`, `zip_slip_is_rejected_and_nothing_is_written` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.72s) |
              | **B2-windows-spellings-accepted** (`extract.rs`, filter `extract::`) | the `:` / trailing-dot / trailing-space rule is dropped | exit `101` in 8.9 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.52s | `a_name_windows_would_resolve_differently_is_refused_too`, `the_zip_path_refuses_the_same_windows_spellings` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.67s) |
              | **B3-ceiling-raised-past-everything** (`extract.rs`, filter `extract::`) | the ceiling moves above every size a header can declare, so nothing is ever over it | exit `101` in 9.1 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.61s | `an_entry_whose_size_the_header_never_recorded_is_refused_too`, `an_over_cap_rar_entry_refuses_by_name_and_size_before_anything_is_read` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.60s) |
              | **B4-refusal-stops-naming-the-size** (`extract.rs`, filter `extract::`) | the over-cap sentence keeps refusing but stops naming the size it is refusing | exit `101` in 9 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.62s | `an_over_cap_rar_entry_refuses_by_name_and_size_before_anything_is_read`, `an_entry_whose_size_the_header_never_recorded_is_refused_too` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.96s) |
              | **B5-existing-folder-accepted** (`extract.rs`, filter `extract::`) | a destination that already exists is written into instead of refused | exit `101` in 9 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.58s | `extracting_a_rar_twice_is_refused_and_stacks_no_second_copy`, `a_second_extract_of_the_same_rar_is_refused_and_stacks_nothing` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.69s) |
              | **B6-volume-name-ignored** (`extract.rs`, filter `extract::`) | the `.part1.rar` file-name guard is gone; the header-only screening is left in place | exit `101` in 11.2 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.14s | `a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.28s) |
              | **B7-empty-rar-makes-a-folder** (`extract.rs`, filter `extract::`) | an archive that lists nothing is allowed to make an empty game folder | exit `101` in 9.6 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.16s | `an_empty_rar_and_a_fake_rar_say_so_and_invent_no_folder` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.22s) |
              | **B8-cancel-not-checked** (`extract.rs`, filter `extract::`) | the rar read loop stops asking whether the run was cancelled | exit `101` in 9.8 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.29s | `cancel_mid_rar_extract_discards_the_folder` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.21s) |
              | **B9-partial-folder-kept** (`extract.rs`, filter `extract::`) | a failed run keeps the folder it half-filled | exit `101` in 9.6 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.12s | `cancel_mid_rar_extract_discards_the_folder` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.30s) |
              | **B10-entry-bytes-never-written** (`extract.rs`, filter `extract::`) | each entry is written as an empty file — the bytes the reader returned are thrown away | exit `101` in 9.7 s — FAILED. 21 passed; 3 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.27s | `a_real_rar5_archive_extracts_and_its_bytes_land`, `a_real_rar5_unicode_entry_lands_under_its_own_name`, `a_rar_extracts_beside_itself_and_leaves_the_archive_alone` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.26s) |
              | **B11-folder-entry-becomes-a-file** (`extract.rs`, filter `extract::`) | a folder entry is written as a file, so the tree under it cannot be written | exit `101` in 9.6 s — FAILED. 19 passed; 5 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.08s | `a_rar_extracts_beside_itself_and_leaves_the_archive_alone`, `extracting_a_rar_twice_is_refused_and_stacks_no_second_copy`, `the_extracted_folder_holds_exactly_the_archives_own_entry_list`, `the_command_path_links_the_extracted_folder_so_the_launcher_answers`, `a_second_extract_of_the_same_rar_is_refused_and_stacks_nothing` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.23s) |
              | **B12-7z-gets-a-plan** (`extract.rs`, filter `extract::`) | `plan` stops hiding the button for a container this build has no reader for | exit `101` in 9.6 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.20s | `archive_source_prefers_a_container_it_can_read_and_names_the_rest`, `a_7z_answered_by_name_rather_than_by_an_empty_folder` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.27s) |
              | **B13-links-the-archive** (`extract.rs`, filter `extract::`) | the item is given the archive as its source instead of the unpacked folder | exit `101` in 9.6 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.12s | `the_command_path_links_the_extracted_folder_so_the_launcher_answers` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.25s) |
              | **B14-source-row-wrong-shape** (`extract.rs`, filter `extract::`) | the row is written under a site nothing reads back as a local source | exit `101` in 9.8 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.32s | `the_command_path_links_the_extracted_folder_so_the_launcher_answers` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.23s) |
              | **B15-rar-not-counted-readable** (`extract.rs`, filter `extract::`) | the source finder stops treating a rar as a container this build can read | exit `101` in 9.8 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.34s | `archive_source_prefers_a_container_it_can_read_and_names_the_rest` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.27s) |
              | **B16-preflight-stops-screening** (`extract.rs`, filter `extract::`) | the headers-only pass stops screening entry names, leaving the guard in the write loop | exit `101` in 9.8 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.32s | `a_name_windows_would_resolve_differently_is_refused_too`, `a_rar_zip_slip_aborts_the_extract_and_leaves_no_folder` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.46s) |
              | **B17-7z-refusal-stops-naming-it** (`extract.rs`, filter `extract::`) | the 7z sentence keeps refusing but stops naming the archive it was asked about | exit `101` in 10 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.27s | `a_7z_answered_by_name_rather_than_by_an_empty_folder` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.23s) |
              | **B18-split-entry-guard-gone** (`extract.rs`, filter `extract::`) | the pre-flight stops refusing an entry whose header says it runs on into another volume | exit `101` in 9.9 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.50s | `a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.25s) |
              | **B19-encrypted-guard-gone** (`extract.rs`, filter `extract::`) | the pre-flight stops refusing a password-protected entry by name | exit `101` in 9.7 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.25s | `a_password_rar_is_refused_by_name_before_a_folder_exists` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.34s) |
              | **B20-tick-loses-the-size** (`extract.rs`, filter `extract::`) | the progress line stops carrying the declared size of the entry it is about to read | exit `101` in 9.7 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.23s | `a_rar_extracts_beside_itself_and_leaves_the_archive_alone` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.24s) |
              | **B21-invents-a-file** (`extract.rs`, filter `extract::`) | the run writes one file the archive never named | exit `101` in 10.1 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.43s | `the_extracted_folder_holds_exactly_the_archives_own_entry_list`, `the_command_path_links_the_extracted_folder_so_the_launcher_answers` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.25s) |
              | **B22-listing-stop-stops-saying-why** (`archive.rs`, filter `extract::`) | the listing-stop sentence stops saying that a second volume is missing | exit `101` in 9.7 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.25s | `a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself` | byte-exact yes, c3af27442ace…f9e59d80, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 4.41s) |
              | **B23-loose-archive-stops-pointing-at-the-door** (`launcher.rs`, filter `launcher::tests::zip_and_missing`) | the answer for a loose zip/rar stops pointing at the button that unpacks it | exit `101` in 5.5 s — FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 277 filtered out; finished in 0.00s | `zip_and_missing_paths_explain_themselves` | byte-exact yes, 8b33dca2f49a…de7d0704, then exit `0` (ok. 1 passed; 0 failed; 0 ignored; 0 measured; 277 filtered out; finished in 0.00s) |
              | **B24-unwrap-never-happens** (`extract.rs`, filter `extract::`) | `game_folder` stops unwrapping the single wrapper folder, so the link points one level too high | exit `101` in 473.7 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.80s | `dest_is_sibling_and_single_wrap_is_unwrapped`, `the_command_path_links_the_extracted_folder_so_the_launcher_answers` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.76s) |
              | **B25-a-mixed-top-level-gets-unwrapped** (`extract.rs`, filter `extract::`) | `game_folder` unwraps whenever it sees one folder, ignoring the files beside it | exit `101` in 9.3 s — FAILED. 22 passed; 2 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.81s | `a_rar_extracts_beside_itself_and_leaves_the_archive_alone`, `flat_archive_links_dest_itself` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.72s) |
              | **B26-zip-loop-stops-checking-cancel** (`extract.rs`, filter `extract::`) | the zip write loop stops asking whether the run was cancelled | exit `101` in 9.1 s — FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.62s | `cancel_mid_extract_leaves_nothing` | byte-exact yes, db995135418a…0a773048, then exit `0` (ok. 24 passed; 0 failed; 0 ignored; 0 measured; 254 filtered out; finished in 3.65s) |

              **What this card deliberately left alone.** The zip path's habit of adopting a
              folder that is already there is untouched, and so is everything #17 was tested to
              do; the rar refusal of the same situation is the asymmetry, named in a comment at
              the rar branch rather than smoothed over. `archive.rs` gained visibility, not
              behaviour: `rar_name`, `rar_says` and `rar_listing_says`, plus the two test helpers
              `crc32` and `census`, became `pub(crate)` — five lines, with the builders
              (`rar4`, `rar4_declared`, `rar_fixture`) already visible — so `extract.rs` could
              reuse one spelling of "which name is this" and one census instead of growing copies.
              Invariant 52 still holds: the listing module writes nothing, and no write call was
              added to it for either container. `launcher::resolve` still refuses to run any loose
              archive, and `local_source_path` still prefers a folder over an archive; only the
              sentence each of them says about a rar changed. No job kind was added, and
              `unrar`'s own extract/`extract_with_base` is still never called from this tree.

              | not measured | why |
              | --- | --- |
              | a real multi-gigabyte RAR5 game repack | none exists in this repository and none can be written here: RAR5 headers are BLAKE2sp-checked and the vendored library is reader-only (`tests\data\rar\PROVENANCE.md`). The RAR5 half is proven on the two real RAR5 fixtures the repo carries, one compressed entry each; a 2 GB RAR5 entry is refused by its header number and that path was never fed a real one |
              | a link or junction entry written by a real archiver | WinRAR was not run to make one. `a_link_entry_in_a_rar_cannot_become_a_link` patches a hand-spelled old-generation link header (the reader's own rule, `arcread.cpp:307`) onto the builder's bytes; what is proven is that this module's write path cannot create a link, and what is assumed is that a real archiver's link entry is the same shape |
              | **▶ Launch** actually pressed | `the_command_path_links_the_extracted_folder_so_the_launcher_answers` asserts the source row, the path `local_source_path` hands over, and the plan `launcher::resolve` returns. Nothing was spawned and no app window was opened, so "the game would run" stops at "the launcher names the exe and the cwd" |
              | the **Extract…** button on screen | `svelte-check` proves the types and the build proves the bundle; nobody opened the game editor to watch the button read **Extract…** or the confirm sentence render, and `ExtractPlan`'s `archive` field is asserted only in Rust (`plan()`), not in a browser |
              | the operator's own archives | nothing outside `tests\data\rar` and a hand-made fixture was read |
              | how long a large extraction takes | the only timed number in this area is #94's 32 MiB stored whole-entry read. `MAX_RAR_EXTRACT_ENTRY_BYTES` (512 MiB) is a memory ceiling, not a measured throughput, and no archive near that size was unpacked here |
              | cancelling a real long extraction | `cancel_mid_rar_extract_discards_the_folder` cancels on the first entry of a 32-entry synthetic archive. The strip's cancel path (`Jobs`/`JobHandle`) is unchanged, but no extraction long enough to interrupt by hand was ever run |
              | a `.7z` reader, and joining split volumes | both still do not exist. A 7z and a split rar answer a sentence; nothing in this card makes either container openable |
              | the volume-flag half against a set whose volumes are all present | `archive.part1.rar` sits alone, so (c) measures a missing volume. A complete three-volume set — where part 1 must still be refused even though every entry in it reads cleanly — exists nowhere in the repo; that half is carried by the file-name guard alone (`Game.part1.rar`), not by a real set |
               | `a_colon_in_a_rar_entry_name_never_reaches_the_disk_as_a_colon`, **never tripped by any break** | dropping the `:` rule (**B2**) changes nothing on the rar path, because the reader folds `:` to `_` before this module ever sees the name (`arcread.cpp:1426-1427`). The assertion is a spare wall, and the falsification that exists for the same rule is the zip one, which **B2** did fire (`the_zip_path_refuses_the_same_windows_spellings`). What is assumed here is the library's folding, not this module's guard |
               | `a_link_entry_in_a_rar_cannot_become_a_link`, **never tripped by any break** | nothing in this tree can create a link, so there is no line to delete: tripping this test means *adding* a link-creating call — `unrar`'s `extract_with_base`, or a `symlink_file` — which is writing the bug, not removing a guard. The write path that test sits on is falsified by **B10** and **B11**, and the protection is structural: plain `fs::write`, never the library's extractor |

              Nothing was committed by the author of this item: the tree was left dirty on top of
              `c4e9972` ("Delete the fields nobody reads") with the **nine** files this item
              names — `extract.rs`, `archive.rs`, `launcher.rs`, `lib.rs` under
              `apps\desktop\src-tauri\src`, `api.ts` and `ItemEditor.svelte` under
              `apps\desktop\src`, and `docs\TESTING.md`, `docs\DEVELOPMENT.md`,
              `docs\USER-GUIDE.md`.

100. **Can a gate say honestly when it did not run?** (the flow itself — `docs\GATES.md`,
              `tools\gate.ps1`, `tools\mutate.js` — measured on this push; no product code changed)

              Tier 1 per change, Tier 2 per card, Tier 3 **once per push**, `-Tier mutate` per push
              for the standing falsifications. It replaced a baseline measured on #125 and #60:
              45-50 machine minutes a card, three whole-workspace runs and three whole-workspace
              clippy runs across two cards, 501 s of falsification runs on one card, two thirds of it
              re-running a gate that had already answered.

              | tier | measured | what the row carries |
              | --- | --- | --- |
              | 1 | `flow6`: 10 rows, every exit `0` — `fmt 1 s`, `char-audit data=189 CLEAN`, `command-readers data=95`, `core-audit data=4 0 0`. `-Audit <files>` adds an 11th row (`flow4`) | the program's exit, what was wanted, seconds, and a number pulled from that program's own log by an ASCII-only pattern |
              | 2 | `flow5`: 13 rows, every exit `0` — `test-goon-core data=245 0 3` in 7 s, `clippy-goon-core data=3.15s` | the same, plus `crates-checked=` so a 3 s clippy run says out loud that it is warm |
              | 3 | `flow7` at `0e9bb35`: exit `0`, **15 rows, every one answered** — workspace **838 s** `data=559 0 16`, workspace clippy **465 s** `data=7m 44s`, svelte-check `0 0`, bundle `index-BoZHhe2Z.js 179.82 kB`, `plan-refs exit=1 want=1 passed data=115 209`, `tier-3-measured-head=0e9bb35ff29c…` | the same, plus the SHA it measured: a card quoting a SHA that does not contain its commits proves nothing |
              | mutate | `m137mut3` exit `0`: **12 fired, 12 measured, 12 in this run**, 265 s. Desktop baseline 114 s (cargo: 265 passed, 0 failed, 13 ignored), broken run exit `101` with 12 failing names read; core baseline 10 s (245/0/3), broken run 9 s with 4; the node case fired and restored byte-exact (`activity.svelte.ts 87D7C083…9191DE7B`) | one build per group, a green baseline before any break, and **not measured** for anything else |

              The 16 ignored tests inside the workspace row are **not green** — they are skipped, and
              a skipped half is never reported as a pass. `plan-refs` exit `1` is standing: 115
              citations failed and 209 were not measured, all of it in `docs\plan\76-*.md`, and Tier 3
              asks for `want=1` rather than pretending it is clean.

              **Tier 3 answered exit `4` on its first full run, and it was right to.** Every test row
              had passed, but two rows could not read their own numbers: `run-test.ps1` prints four
              lines and puts the counts in `tools\last-test-summary.txt`, and cargo prints a long
              clippy duration as `in 7m 44s`, not `in 465.12s`. Both rows printed `data=NONE-FOUND`
              and the tier refused to claim a verdict. Both patterns were fixed and re-measured —
              `flow5` above, and `flow7`'s `data-from=tools\last-test-summary.txt` and `data=7m 44s` —
              and a number that still cannot be read pulls the tier to `4`, never to `0`.

              **The harness was broken on purpose, eight times.** Each row is a measured exit.

              | break | what had to happen | measured |
              | --- | --- | --- |
              | `char-audit.js` named a path that cannot be opened | the row must fail, so the tier answers `1` | `char-audit-named exit=2 want=0 failed`, tier exit `1` (`f4bogus`). **Before the fix** the same run read `exit=2 want=0 NOT-MEASURED` and the tier answered `4` (`f1bogus`): the tool's own honest `ENOENT` text matched the shell's "program missing" test, so a row that had genuinely failed was filed as unmeasured |
              | `char-audit.js tools\does-not-exist.js` printed `1 file(s) audited / CLEAN` and exit `0` having read nothing | count what was opened, and say so | measured before and after: now `0 file(s) audited`, `NOT MEASURED - nothing was read`, one `UNREADABLE` line naming the path, exit `2`. A directory and a comma-joined argument did the same thing before |
              | a check whose script is gone (`tools\ctrl-scan.js` moved aside) | it must not be green | `ctrl-scan exit=1 want=0 failed`, tier exit `1`; restored byte-exact, sha `dd962e97…16ebae` before and after (`f6gone`) |
              | a gate lock left by a killed run | refused, not silently taken over | exit `2` naming the owner; `-Force` takes it over, runs (`f3force` exit `0`) and releases it |
              | `mutate --run` outside the dev env | a suite that never built cannot falsify anything | **both cargo groups answered `NOT MEASURED`** with the cause read from the log (`error: failed to run custom build command`, `dav1d-sys` / `pkg-config`), exit `4`, and the one node case still fired and restored byte-exact |
              | `cargo` taken off `PATH` before `mutate --run` | a program that cannot start must not leave a row to read | exit `4`: `desktop group NOT MEASURED — the baseline produced nothing to read: the log is empty`, the same for core, 11 cases not measured, 1 fired. A row with no bytes to read is a verdict, not a crash |
              | a stale `mutate-desktop.log` left from an earlier round | a run that never happened must not be read as one | found by running it: `-Tier mutate` once answered in **0 s** with `ENOENT: … baseline-mutate-desktop.log`, because `cmd /c "prog > "C:\path" 2>&1"` dies on cmd's quote stripping and never creates the file the tool then read. The child writes its own log through an open descriptor now, the previous log is deleted before the run, and an empty one is what the row above measures |
              | `mutate.js --self-check` | each of its own honesty guards must fire | **16/16 guards OK**, exit `0` (6 before this round). Its own fixtures broke twice over: the "absent anchor" string was sitting inside the file it was meant to be absent from, and one guard's **comment quoted the anchor it tested**, so that anchor hit twice in the same file — the exact trap the guard exists for. Fixture anchors are built at runtime now |

              **Two false sentences the tool was printing, both found by running it for real.**

              * `mutate --run` outside the dev env ran a baseline that died in `dav1d-sys` with exit
                `101` and printed *"every named test passes before a break"* — its build-failure list
                missed `error: failed to run custom build command`. A baseline is now called green
                only if its own exit is `0`, cargo's `test result:` rows report no failure, and **each
                named test appears in that run**. Both halves are guarded in `--self-check`, and the
                live run above is what showed them working.
              * A test's answer was being read off the line that names the test. The scratch vault's
                `sqlcipher_mlock` refusal is written by the C library straight to the process's
                stderr, so it lands **inside** cargo's own line: measured on a 319 MB desktop
                baseline, 280 lines start with `test ` and only **234** end in `ok` / `FAILED` /
                `ignored`, and one `ok` went out on a line of its own (that log, line 2538724). Three
                catalogue cases were reported as "not passing before anything was broken" **in a run
                whose own summary row said 265 passed, 0 failed**. A test's answer now comes from
                cargo's rows: `test result:` totals decide green, a name starting a `test ` line
                proves it ran, and a failure is named by `---- <name> stdout ----` and by the list
                under cargo's last `failures:` header — checked against `tools\mutate-core.log`, where
                that list is exactly the 4 names that failed. `-Tier mutate` then fired **12 of 12**,
                the six desktop cases among them, in 265 s.
              * Same round, same reading, one stale case: the cookie case named
                `tests::the_cookie_box_gates_on_one_row_and_not_two` while the test sits in
                `mod integration_tests` (`apps\desktop\src-tauri\src\lib.rs:3959`), so it could never
                fire. The name is fixed and `--verify` now greps the tracked tree for `fn <name>`, so
                a case naming a test that does not exist is stale before anything is built. The exact
                module path is confirmed at run time by the baseline, because only cargo knows it.

              **One falsification did not fire, and stays not measured.** Removing
              `C:\Program Files\nodejs` from `PATH` before a Tier-1 run was meant to make the gate's
              node rows print `NOT-MEASURED` and the tier answer `4` (`f5nonode`); every row still ran
              and the tier answered `0`, so the PATH edit did not take effect and the gate's own "a
              program cannot be started" path is still untested. The same experiment run against
              `mutate --run` did fire (the row above), so the shape is proven in one place and not the
              other. What is measured twice over is the exit-4 path: a row whose number could not be
              read pulled the tier to `4` in `f1bogus` and in `m137ship`.

              **A `.ps1` file's own bytes are a measurement, not a style choice.** Windows PowerShell
              reads a script with no BOM as ANSI, so a literal em dash in the source arrives in the
              output as mojibake: `tools\gate-f1bogus.log` carried `窶・where the source said `—`. Every
              **output** string in `gate.ps1` is ASCII now. The scan that measured it found non-ASCII
              in three other `tools\*.ps1`, all of it in **comments**, where it never reaches a record;
              left as it is, and named.

              **A log is local evidence; the doc is the record.** One Tier-2 row had written a 303 MB
              log and `tools\` held 323 log files / 5.9 GB. A gate row's stream now goes through the
              noise filter #117 shipped (measured on `gate-flow4-core-audit.log`: 246 951 B in,
              69 890 B out, the row says `log-filtered`), the raw stream lives in one rolling
              `%TEMP%` file that the next check replaces instead of one copy per check, and every
              row's numbers are taken from the **raw** bytes before filtering — a `crates-checked=`
              count read from a filtered log would be wrong. `test-log-prune.js --delete` removed 32 uncited
              logs / 84.7 MiB (exit `0`). Its blind spot is named rather than fixed here: it globs
              only `cargo-test-*.log`, so `gate-*.log`, `baseline-mutate-*.log` and the rest sit
              outside its policy.

              | not measured | why |
              | --- | --- |
              | the gate's "program cannot be started" row | `f5nonode` did not fire; see above |
              | machine minutes per card under the new flow | this push held no product card, and #137's round was measured against the old flow. The next product push is where that number gets written |
              | review minutes per card | not measured on either flow |
              | a real app launch writing `last_launched`, a successful MCP `tools/call`, the pairing page re-photographed, a real RAR5 repack | unchanged from #125, #126, #121 and #137 — none of them became measurable in a harness round |

101. **Can a typed `*` mean "the set of tags this matches", and can `~` mean OR, without
              inventing a precedence table?** (#96: the ruling — *"mid-word globs are allowed, `~`
              means OR, composition follows SQL with `-` as NOT, and no expansion is reported"*)

              What shipped, in one file (`crates\goon-core\src\query.rs`, +461/-17):

              | piece | shape |
              | --- | --- |
              | a glob is LIKE, not a hand-rolled matcher | `is_glob` is one line (`name.contains('*')`); `glob_to_like` turns every `*` into `%` and escapes what LIKE would otherwise read as a wildcard (`%`, `_`, `\`), so `big_rock*` still matches the underscore the tag really spells. Both `tag:` and a bare tag use it, with `ESCAPE '\'` |
              | `~` is a token, not a term | `tokenize` splits on `~` wherever it sits outside quotes, so `a~b` and `a ~ b` are the same three tokens. It earns no chip and no row-filter: an OR joins terms, it is not itself a term |
              | the cut lives beside the flat list | `Query.or_before` holds the term indices where an OR starts, ascending, never containing 0. `terms` stays what the chip row and every existing reader walks, so nothing that reads a query today had to change |
              | composition is SQL's | `plan_with` joins the branches as `((a AND b) OR (c))` — AND binds tighter, so `a b ~ c` is `(a AND b) OR c` and `a ~ b c` is `a OR (b AND c)`. Each branch is parenthesised and the whole thing wrapped, so a caller splicing it into a wider `WHERE` keeps the precedence |
              | an OR with an empty side is refused | a leading `~`, two in a row, a trailing one, and a branch holding only a `sort:` are all the same shape to the parser. One sentence names the token left hanging, and no advice is added — the box assumes the person knows what they typed |
              | the fullwidth lookalikes are refused | U+FF5E and U+FF0A join the dash and colon cases: the term reads right and parses wrong. Named by codepoint, never spelled, because this file is audited for the glyphs it carries |

              **Every test asserts what SQLite answers, not what a table of precedence says.**
              `the_precedence_a_mixed_query_produces_is_sqls_and_binds_tighter` pins the row sets in
              both directions — a grammar that OR-folded right would answer `i_huge` only, and a
              left-grouped one would answer the empty set — and the same claim in the text, so the
              rows and the SQL shape cannot drift apart behind a reviewer. `LIKE` folds ASCII case
              and the exact term does not; that is asserted as what SQL gives, next to the existing
              `keywords_are_case_insensitive_and_tag_names_are_not`.

              | check | exit | what it answered |
              | --- | --- | --- |
              | `cargo test -p goon-core --lib query::` before the change | `0` | 88 passed; 0 failed |
              | the same run after | `0` | **97 passed; 0 failed** — 9 new tests, the ruling's seven plus the pattern-level ones. Review added a tenth the card had asked for and the worker had not written: `a_glob_that_matches_no_tag_answers_nothing_and_invents_nothing` — a glob that names no tag answers the empty set, an OR with one empty side still answers the side that matched, and the plan is still written as LIKE. That run measures **98 passed; 0 failed** |
              | `gate.ps1 -Tier 2 -Tag c96rev -Crates goon-core` (re-run here) | `0` | 14 rows, every exit `0`; `test-goon-core data=254 0 3` in 7 s; `clippy-goon-core data=0.23s` with **`crates-checked=0`**, so that clippy row is a cached no-op, not a fresh verdict |
              | `gate.ps1 -Tier 3 -Tag c96t3` at `51083c6`, once for this push | `0` | 15 rows, every one answered: workspace **845 s** `data=568 0 16` (the 16 ignored are **skipped, not green**), workspace clippy **469 s** `data=7m 48s`, svelte-check `0 0`, bundle `BoZHhe2Z 179.82`, `plan-refs exit=1 want=1` standing, `tier-3-measured-head=51083c6fded1…` |
              | `gate.ps1 -Tier 1 -Tag c96t1`, the worker's first run | `1` | `char-audit exit=1` — the card's own comment carried U+FF5E and U+FF0A, the two characters it exists to refuse. Named by codepoint in the comment (`c96t1b`), exit `0`, 11 rows |
              | `control, nothing broken` (review harness) | `0` | 97 passed; 0 failed — the checker says "did not fire" on clean bytes, which is what makes the two rows below mean something |
              | `r1-or-join-becomes-and` | `1` | **FIRED**: 94 passed; 3 failed — `a_tilde_between_terms_is_an_or_and_cuts_the_plan_into_branches`, `a_tilde_inside_a_field_term_ors_predicates`, `the_precedence_a_mixed_query_produces_is_sqls_and_binds_tighter`. Restored byte-exact `d008f12b…0e613` |
              | `r2-the-star-stops-being-a-glob` | `1` | **FIRED**: 92 passed; 5 failed, including `a_glob_matches_mid_word_at_either_end_and_both` and `the_dash_negates_a_glob`. Restored byte-exact, same sha |

              **The review harness was wrong before it was right, and that is in the record.** The
              first run of the two breaks above printed `exit=1 DID NOT FIRE` for runs that had just
              named the right failing tests: the predicate keyed on `101`, which is what a bare cargo
              answers, but a cargo run wrapped in `powershell -Command` answers **`1`**. The predicate
              is now "the suite names failing tests and the crate still built", and the clean-bytes
              control run is what proves it can still say *did not fire*.

              The worker ran seven breaks of its own on the same bytes (`d008f12b…0e613`), each
              restored byte-exact: LIKE→`=` on a bare tag, on the `tag:` side, the branch join
              ` OR `→` AND `, phrase `*` no longer becoming `%`, each of the two dangling-`~` refusals
              turned off separately, and the fullwidth guards off. All seven exited `101` with the
              expected test failing.

              **Three of the card's rules are standing cases in `tools\mutate.js` now**, so they get
              re-broken on every push instead of re-proved by hand: `a-star-stops-matching-a-set-of-tags`,
              `a-tilde-stops-joining-branches-with-or`, `a-dangling-tilde-stops-being-refused`. Measured
              as one core group against the bytes as shipped: baseline **255 passed, 0 failed,
              3 ignored** in 7 s with all three named tests present in that green run, broken run exit
              `101` in 10 s with **8 failing names read**, `query.rs` restored byte-exact
              `F8E799F1…CB11B`.

              | not measured | why |
              | --- | --- |
              | what a glob costs on a 100 k base | the card's own unmeasured half. The numbers already on the card are quoted, not re-taken: typed prefix seek 173/172 ms p50, filtered base 96 ms, 200-family-capped wide prefix 43 ms, lone `-` 4 859 ms p50, over-cap prefix on 64 092 items 9 897 ms, grouped count 1 087→592 ms. None of them moved, because none of them is what a `*` in the **middle** of a term does — that path is new and its cost is unknown |
              | tags whose real names contain `*` or `~` | they now read as grammar. There is no vault on this machine to count them against (`%APPDATA%\goonflow` and `%LOCALAPPDATA%\goonflow` are absent), so the only place that number exists is the operator's vault |
              | typing mid-OR (`a ~ ta`) | the suggestion path returns none, as it already does for a lone `-` and an open quote; nothing pins that behaviour |
              | the chip row rendering an OR | client-side, outside this card, and nothing changed there |

102. **Can the character audit read bytes as well as glyph classes, so a mangled dash stops
              reading as clean?** (#138: the ruling was one more rule in the same tool, not a new
              tool - `ctrl-scan.js` stays, and the gap between the two gets named)

              `tools\char-audit.js` (+220/-12). The old code forgave every codepoint at or below 127,
              so U+0000-U+001F and U+007F were never findings: a file mangled by a codepage round-trip
              - which is how a stray control byte got into a doc once - printed `CLEAN`.

              | rule as shipped | what it prints |
              | --- | --- |
              | every C0 except TAB, LF and CR, plus DEL, is a finding | `<file>: 1 line(s) with control bytes  U+0014x1`, counted red, exit `1` |
              | a CR with no LF after it is reported but not counted | `<file>: LONE CR x1 at line 38 - a CR outside a CRLF pair; reported, not counted`, plus one total line, verdict `CLEAN`, exit `0` |
              | `--self-check` is a flag, not a file to audit | before #138 it fell through as an argument, was refused as "not a text file", and the run exited `2` having read nothing - the wrong answer to the right question |
              | a named file that cannot be opened | exit `2` with `NOT MEASURED - nothing was read` (unchanged from the round that fixed that, still guarded) |

              A lone CR is reported and not counted because it is damage that is real and harmless at
              once: it says a file was written by something that did not follow the repo's CRLF rule,
              and it does not make any reader in this repo misbehave. Making it red would put a
              verdict-change in the same breath as a note, so the note is a note.

              | check | exit | what it answered |
              | --- | --- | --- |
              | `node tools\char-audit.js` (bare, tracked tree) | `0` | `189 file(s) audited` / `CLEAN` - so the tree holds **0** C0/DEL bytes and **0** lone CRs today, measured rather than assumed |
              | `node tools\char-audit.js --self-check` | `0` | **10/10 guard cases OK**, each one a child audit of a doctored copy under `%TEMP%\goon-ctrl-*`; that folder is gone after the run (re-checked from here: 0 `goon-ctrl-*` entries left) |
              | `gate.ps1 -Tier 1 -Tag c138t3` | `0` | 10 rows, every exit `0`, `char-audit data=189 CLEAN` |
              | `gate.ps1 -Tier 1 -Tag flow9 -Audit tools/doc-headings.js` (after this card) | `0` | 14 rows, every exit `0`. The card's `--self-check` is now a gate row of its own — `char-self exit=0 want=0 data=10 10` — because a guard nobody runs is a guard that rots |
| planted in a scratch copy of `docs\TESTING.md`: U+0014, NUL, DEL (re-run here, not on the worker's say-so) | `1` each | each named its own byte, `1 line(s) to inspect in 1 file(s)` |
              | scratch copy of the same file, untouched; tabs + CRLF pairs; one lone CR; one lone CR **plus** one legal CRLF pair | `0` each | the CR cases print `LONE CR x1 at line N` and still answer `CLEAN`; the CRLF pair is not reported |
              | a named file that was never opened | `2` | `NOT MEASURED - nothing was read` |
              | `node tools\mutate.js --verify` then `--self-check`, both after this card | `0`, `0` | **17/17 cases anchorable, 0 stale** and **16/16 guards OK**. The byte rule is a standing case in that catalogue now, and it fired - see item 101 for what else grew |
              | break the shipped tool 6 ways (`--self-check` as the narrow filter) | `1`, `1`, `1`, `1`, `2`, `1` | control-byte branch off, TAB exemption removed, lone CR counted red, per-file CR wording changed, `--self-check` no longer a flag, the pre-existing glyph rule off. Each restored byte-exact; the guard that covers the break is the one that stops firing |

              Both files the audit reads are byte-clean under the new rule and the worker's own first
              Tier-1 run caught real damage in the card: `-Tag c96t1` answered `char-audit exit=1`
              because a comment carried U+FF5E and U+FF0A - the two glyphs the grammar refuses - and
              the fix names them by codepoint. That is #96's row, and the same tool caught it.

              **Where the two byte checkers now stand, in one line:** `char-audit` covers the whole
              tracked tree by glyph class and by C0/DEL byte; `ctrl-scan` covers bytes in **changed**
              files only, so on a clean tree it audits nothing - which is why it stays in Tier 1 as a
              pre-commit check and cannot be retired.

              | not measured | why |
              | --- | --- |
              | C1 controls (U+0080-U+009F) under the byte rule | they fall to the pre-existing glyph rule, which does catch them; no guard case was written for C1 as a byte, so the byte half is C0 + DEL only |
              | committed lone-CR hits | measured `0` across 189 files, so the reporting half is proven only by the planted case |
              | whether `ctrl-scan.js` can be retired | not evaluated; nothing was deleted |
              | a self-check child killed by a signal | `spawnSync` would report `status: null`; that path was never exercised |
              | the gate row's own ability to fail | measured: the standing mutate case `a-control-byte-reads-clean-again` turns the byte branch off and `--self-check` answers short (exit `1`, want `1`, **FIRED**), then the restored tool answers `0` and the file is byte-exact (`6EACB3C5…95A2F`) |

103. **Can a section of the standing rules sit empty for eleven days and nobody notice?** (the
              house rules in §4 went missing; found while inserting item 102)

              `docs\TESTING.md` §4 - *"House rules that prevent whole classes of damage"* - was the
              **last line of the file**, with nothing under it. The body is back, and the finding is
              measured rather than remembered.

              | step | how it was measured | what it answered |
              | --- | --- | --- |
              | is the heading really empty | read the file's own structure: every `## ` heading and the file length | §4 at line 6 935 of a 6 936-line file - a heading and an EOF |
              | when did it happen | `git log -S'Never edit non-ASCII docs/UI text through PowerShell' -- docs/TESTING.md` | one deleting commit: `d776aea` (2026-12-21, "Records for the prefix round") |
              | was it a move or a loss | `git show d776aea^:docs/TESTING.md` and `git show d776aea:…` side by side | before: the heading at line 2 797 with **37 lines** under it. After: the heading as the file's last line. Nothing in that commit re-added the rules anywhere, so it was a loss |
              | is the restored text still true | each line re-checked, not copied | `git check-ignore -v` lands on all eight vault-shaped patterns (`flow.cfg`, `chrome.cfg`, `goonflow-vault/`, `*.db`, `*.db-wal`, `*-journal`, `tools/*.log`, `tools/last-build.lock`), exit `0`; the codepage is 932 (`chcp`, registry `ACP`, .NET `Encoding.Default` = `shift_jis`); `tools\restore-nonascii.js` and `tools\scratch-census.js` both still exist; `tools\fixture-url-audit.js` is gone, exactly as the rule says it was in 2026-11-27 |
              | what is **not** true any more | same check | the old line "`npx` only works through `cmd /c`" is wrong now: this box's policy refuses the `.ps1` shims, so `npm.cmd` / `npx.cmd` inside `apps\desktop`. `git` still resolves to `C:\Program Files\Git\cmd\git.exe`, and `cargo` still needs `tools\dev-env.ps1` |

              The rules that have a home elsewhere point at it instead of repeating it: invariant 43
              for scratch ownership, §4 item 30 and invariant 33 for fixture urls, `docs\GATES.md` for
              the increment's shape. What lived **only** here and is therefore restored in full: the
              vault-shaped list and the `git check-ignore` habit, the codepage and `restore-nonascii.js`,
              `GOON_KEEP_SCRATCH=1`, and the ownership half of the fixture rule - a branch fixes the
              fixture lines it added, pre-existing urls on `main` are the board's cleanup, and a
              history rewrite is the board's call, not the finder's.

              **The check that would have caught it is in the gate now.** `tools\doc-headings.js` (new
              file): every tracked markdown file is audited, and a heading with nothing of its own
              between it and the next heading at its level or above is a finding. A parent heading
              whose content is its own `###` children is **not** empty - the first pass reported five
              plan-doc headings that are fine, and that over-count is the false positive this rule
              exists to avoid. A line inside a fenced block is not a heading, because docs quote
              commands that start with `#`.

              | check | exit | what it answered |
              | --- | --- | --- |
              | bare run, before the §4 body went back in | `1` | `17 file(s) audited`, and it named `docs\TESTING.md:6935 ## 4. House rules…` as the heading with nothing under it |
              | the same run after the body went back in | `0` | `17 file(s) audited` / `CLEAN` |
              | `--self-check` (child audits of doctored copies under `%TEMP%\goon-doc-head-*`, folder deleted on the way out) | `0` | **7/7 guard cases OK**, and 0 `goon-doc-head-*` folders left behind |
              | Tier 1 `-Tag flow9` | `0` | two new rows: `doc-headings exit=0 want=0 data=17` and `doc-headings-self exit=0 want=0 data=7 7` |
              | standing mutate case `a-lost-doc-body-reads-clean-again` (the empty-body rule off) | `1` | **FIRED** - `--self-check` answers short; restored byte-exact |
              | fence tracking broken | `1` | **FIRED** - the fence guard case answers `1` where it wants `0`; restored byte-exact `09D57061…D4B3` |
              | heading pattern broken so nothing reads as a heading | `1` | **FIRED** - the lost-body case answers `CLEAN`; restored byte-exact |

              It caught my own edit before it reached the gate. The insert wrote the §4 heading **twice**
              (the body draft began with the heading), and the tool named line 7067 as an empty heading
              while the duplicate sat at 7069 - the same class of damage that section describes, made by
              the round that was writing it.

              **One of my own guard cases could not fail, and breaking the rule is what found that.** The
              first fence fixture was a block holding a heading with text after it: with fence tracking
              broken the tool still answered `CLEAN`, exit `0`, so the case proved nothing either way.
              Rewritten so the block holds two headings in a row, the broken tool answers `1` where the
              case wants `0`. That is the exact failure this doc is about, caught in the round that wrote
              it, and it is why a guard ships with a run that shows it can fail.

              | not measured | why |
              | --- | --- |
              | whether anything **else** that commit lost | measured as far as a heading comparison reaches: `d776aea` removed 46 headings in `docs\probes\filter-ui-probe.md`, and **0 of the 46** have wording that is absent from that file today - they came back renumbered, and the file grew from 52 headings to 75. Its other three files added far more than they took (15/3, 7/2, 172/38). What this cannot see is a lost paragraph under a heading that stayed: that is a line-by-line read of the commit against its parent, and nobody ran one |
              | whether the same damage sits in another section | measured across every tracked doc: **12 files, one heading with nothing under it** - `docs\TESTING.md:6 935`, this one. A parent heading whose content is its own `###` children is not counted, which is what the first pass got wrong: it reported five plan-doc headings that are fine |
              | whether the lost rules were broken during the eleven days | no measurement would mean anything here: several of them describe things that did not happen, and an absence cannot be proven from a clean tree |

104. **Can the app be shown to send keys that nobody reads?** (#139: a wire sweep that prints
              findings rather than deleting them; the gate row carries the guard run, not the
              sweep)

              `tools\wire-readers.js` (new file, 1 570 lines, 80 008 bytes). One sweep: the 95 commands
              `tauri::generate_handler!` registers -> 95 command fns read -> 67 rows on the wire
              (66 structs, 1 enum) -> **356 keys counted**, 111 renamed by serde, 0 silently
              skipped, 1 field whose keys are dynamic. **291 keys have a reader, 65 do not**, across
              20 rows. The sweep answers exit `4` by design - a key with no reader is the finding
              this card exists to print, and every one of them is a ruling for you, not an action
              for the tool. Nothing was deleted.

              Three findings were checked by hand here rather than taken on the tool's word:

              | finding | what `git grep` answers |
              | --- | --- |
              | `FactsReport` - 31 keys, **30 with no reader** (`facts.rs:46`) | `GamesView.svelte:299` and `MediaView.svelte:279` call `await measureFiles()` and drop the report; the only client line naming any of the row is the `api.ts` type |
              | `imagesFound` (`EnrichReport`, `ingest.rs:2671`, sent by `re_enrich_item`) | **zero hits** in `apps` or `extensions` - the one place it appears is a Rust comment saying the mirror never declared it |
              | `BookmarkReport.tagsAdded`, `FactsReport.diskChanged` | one hit each, both in `apps/desktop/src/lib/api.ts` - named only where it is declared, and a mirror is not a reader |

              **Why the gate row runs `--self-check` and not the sweep**: while any key has no
              reader the sweep answers `4`, so a `want=4` row would be red on every run until you
              ruled on all 65 and green the moment the list emptied, which proves nothing either way.
              The guard count is the stable quantity. Tier 1 is 15 rows now.

              | check | exit | what it answered |
              | --- | --- | --- |
              | `node tools\wire-readers.js` (bare sweep, re-run here on the reviewed bytes) | `4` | `65 wire key(s) have no reader` (keys not measured: 2, rows never read: 0) |
              | `node tools\wire-readers.js --self-check` | `0` | **21/21 guard cases OK** - 20 fixture crates plus the missing-reader-tree case, which is counted outside the loop; 0 `goon-wire-readers-*` folders left behind |
              | `gate.ps1 -Tier 1 -Tag w139rev -Audit tools/wire-readers.js,tools/gate.ps1` | `0` | 15 rows, every exit `0`, **6 s of row seconds**; `wire-readers exit=0 want=0 data=21 21` |
              | `gate.ps1 -Tier 2 -Tag w139t2 -Crates goonflow-desktop` (the worker's run, at the bytes before review) | `0` | 17 rows, **104 s** of row time: `test-goonflow-desktop data=265 0 13` in 98 s - the 13 are **skipped, not green** - and `clippy-goonflow-desktop` with `crates-checked=3` |
              | `cargo test -p goon-core --lib` | `0` | 255 passed; 0 failed; 3 ignored |
              | `cargo test -p goon-core --lib audit::` with the new tool staged | `0` | 4 passed; 0 failed - the fixture audit reads the **tracked** tree, so this is the row that says the new file carries no real path or URL |
              | `node tools\char-audit.js` (bare) | `0` | `190 file(s) audited` / `CLEAN` (189 at `1e905c3` plus this file) |
              | `gate.ps1 -Tier 3 -Tag w139t3` at `999eab5`, once for this push | `0` | 19 rows, every one answered: workspace **819 s** `569 passed / 0 failed / 16 ignored` (the 16 **skipped, not green**), workspace clippy **459 s** (`in 7m 39s`), svelte-check `0 0`, bundle `BoZHhe2Z 179.82`, `plan-refs exit=1 want=1` standing, `tier-3-measured-head=999eab53c4746acdc60e1795b27d75f1b5475fbb` |
              | `node tools\mutate.js --verify` / `--self-check` after the new tracked file | `0` / `0` | 17/17 anchorable, 0 stale; 16/16 guards OK |

              Four real bugs were found and fixed while the tool was being written, each now a guard
              case: a blanker that appended instead of blanking in place (it lost 640 bytes over
              `lib.rs`, so every `rename_all` read as none); a helper fn of the same name as a
              command taken as a second wire row (30 of 95 commands read as ambiguous); an attribute
              walk that stopped at `async` (24 of the 95 commands looked unattributed); and a prose
              apostrophe that opened a string frame to the next quote in the file (it blanked
              `GamesView.svelte` lines 201-303 and printed five read keys as findings).

              **The falsification re-run here, with the tool's own `--self-check` as the narrow
              filter and a control run on clean bytes.** The first pass broke the wrong place three
              times and printed `DID NOT FIRE` - see `docs\GATES.md` section 2: the tool has two blankers
              whose prose sounds the same and whose rules are not, and the fixtures test the client
              one. The table is what the anchors do on the lines the fixtures actually read
              (`A651638C…C478`, every restore byte-exact):

              | break | exit | what failed |
              | --- | --- | --- |
              | control, nothing broken | `0` | 21/21 guard cases OK - the run can say *did not fire*, which is what makes the rows below mean something |
              | `rename_all` never applied | `1` | **FIRED** - 7/21 OK |
              | an explicit `#[serde(rename = "…")]` never applied | `1` | **FIRED** - 20/21 |
              | a client comment counts as a read | `1` | **FIRED** - 20/21 |
              | a prose apostrophe runs to the next quote | `1` | **FIRED** - 20/21 |
              | a string spanning the file is not a gap | `1` | **FIRED** - 20/21, but only **after review added the case**; see below |
              | a reader tree never opened still answers | `1` | **FIRED** - 18/21 |

              **A shipped rule with no fixture reaching it, found by trying to break it.** The rule
              "a string spanning more lines than any real string here spans is a mangle, so the file
              is unread" was in the tool and guarded nothing: with the span check disabled the guard
              run still answered `20/20`, exit `0` - a mangled reader file would have printed findings
              from half the file without naming what it had skipped. Case 21 was written in review
              (a 36-line template in a fixture view), the guard run answers `21/21`, and breaking the
              rule now fires it. No file in this repo trips the rule today, so it is dormant on the
              real tree and proven only by the fixture - that is stated rather than glossed.

              | not measured | why |
              | --- | --- |
              | whether those 65 keys are dead weight | the tool can show that no client code names a key; only you can rule on whether it should be deleted, wired up, or left as a wire the companion or an MCP caller reads. **Nothing here deletes a field** |
              | shared key names | 52 names are carried by more than one row and 48 are read somewhere: a read in one row is credited to every row carrying the name, so a finding could hide. The tool prints this as a blind spot rather than resolving it; it cannot invent a finding either |
              | `BookmarkReport.by_site` and `CursorValue` | a `BTreeMap<String, usize>` field's keys are named by data at run time, and an untagged enum carries variant tags, not a key set. Both printed as **not measured**, and they are why the sweep cannot answer `0` for those rows |
              | the gate's own exit-2 path | the Tier-1 row runs the guard case, so a reader tree that cannot be opened never reaches the gate row; proven only by `--self-check` |
              | the `--readers` flag with other trees | the default trees and the fixtures are what was measured |
              | the row-graph walk stopping at a skipped field | the worker's break of that line printed no change in any fixture output, so it is **not measured** - that line only stops recursion, it is not the rule that decides what is a wire key |
              | the app in a window | not opened; this is a source-level sweep, and 13 ignored desktop tests are **skipped, not green** |

              ## Try it

              `node tools\wire-readers.js` prints the 67-row table and the 65 findings (exit `4`).
              `node tools\wire-readers.js --self-check` prints `21/21 guard cases OK`. Pick one
              finding and check it yourself: `git grep tagsAdded apps extensions` answers one hit,
              in `apps/desktop/src/lib/api.ts`, which is the declaration. Evidence:
              `tools/gate-w139rev.log`, `tools/gate-w139t1.log`, `tools/gate-w139t2.log`, and this
              item.

105. **Do big clips really live as plain files in a folder you pick, with the rest still sealed?**
              (#75 + #102: the storage class, the Settings pair, v18)

              Ruling (2026-12-31): bytes go in the vault, and on disk for games and animated content
              over a size the user sets, in a folder the user picks, default stated. The shape that
              shipped: `storage_class` (`media.rs`) is the only place family and size meet, decided
              **inside the store** at store time, over-not-at (`len == threshold` stays in the vault).
              A video row is animated content; a `full` image row only when its own container says it
              moves; a `thumb` - always a re-encoded still - never, and a still picture never lands on
              disk. A file row's `data` is a **zero-length BLOB** and its `path` holds a **bare name**
              inside the app's own `goon-media/` subfolder - the database carries no location and leaks
              nothing viewable - with the existing `bytes` fact as its size (`IFNULL(bytes, length(data))`
              is now every size read). `SCHEMA_VERSION` **17 -> 18**: guarded `ALTER`, no `DEFAULT`, no
              index (`docs/DEVELOPMENT.md` invariant 53).

              | gate | exit | what the program answered |
              | --- | --- | --- |
              | `gate.ps1 -Tier 2 -Tag w75102c -Crates goon-core,goonflow-desktop -Ui` | `0` | 20 rows: `test-goon-core` **266 / 0 / 3** (+11 new, 8 s), `test-goonflow-desktop` **268 / 0 / 13** (+3 new, 172 s - the 13 **skipped, not green**), clippy clean both crates, svelte `0 0`, bundle `index-CMulaEv4.js` 182.59 kB; `core-audit` answered `0` at **466 s**, over its 300 s budget - a cold rebuild, 4 s warm at Tier 3 |
              | the first Tier-2 attempt `w75102b` | `1` | `fmt` plus four clippy findings (`obfuscated_if_else`, `err_expect` x2, `collapsible_if`), all in the new code, all fixed - reported red, not quietly re-run until green |
              | `gate.ps1 -Tier 3 -Tag w75102t3` at `16caf5f`, once for this push | `0` | 19 rows, every one answered: workspace **865 s** `583 passed / 0 failed / 16 ignored` (the 16 **skipped, not green**), workspace clippy **459 s**, svelte `0 0`, `plan-refs exit=1 want=1` standing (FAILED count 116 where `w139t3` printed 115 - cause not measured), `tier-3-measured-head=16caf5f17eaf8fc0374c5a3f4776bdcd858de916` |
              | `node tools\command-readers.js` | `0` | **98** commands (95 + the three Settings ones), `invoke()` naming a command that is not registered: 0, forgiven list unchanged |
              | `node tools\wire-readers.js` | `4` | 68 rows, **363 keys**; all six new `MediaStoreSettings` keys have a reader; findings unchanged at **65** - nothing was deleted to silence this |
              | `wire-readers --self-check`, `char-audit`, `doc-headings`, `mutate --verify` / `--self-check` | all `0` | 21/21 guards; `191 file(s) audited CLEAN`; `17 file(s) audited CLEAN`; 17/17 anchorable, 0 stale; 16/16 guards |
| `gate.ps1 -Tier mutate -Tag w75102mut` at `c7321cf`, once for this push | `0` | verify `17 17 0`, self-check `16 16`, run **17 fired / 17 measured / 17 in this run** in 270 s - the standing catalogue still fires over the new media code |

              **Fifteen falsifications in shipping code, each with a green baseline on the same
              filter first** - and the baseline was not ceremony. The first batch **measured
              nothing**: `--exact` with a bare test name matches zero tests, so all fifteen runs
              printed `0 passed; 269 filtered out` and read as fires. Rebuilt with full
              `module::tests::name` paths, all fifteen fired, every restore byte-exact (`media.rs`
              `af14d313...`, `db.rs` `991e3c0a...`, desktop `lib.rs` `9b928ce8...`); the reviewing
              session re-ran three of them independently (`file-row-keeps-a-copy`,
              `v18-adds-a-default`, `nuke-skips-the-media-folder`) and they fired again. One break
              did not fire for a real reason - a guard that was **unreachable-by-construction**,
              because `put_video` stamps `probed_at` on every file row it writes; the test now
              plants the unmeasured file row the guard exists for (the shape a folder restored from
              a copy leaves). Both lessons are rules in `docs/GATES.md` section 2.

              | not measured | why |
              | --- | --- |
              | a file-class read against a BLOB read | no cost measurement ran, so the **32 MiB default is an estimate** - stated in Settings and named in `DEFAULT_SPILL_MB`, not measured |
              | real Explorer in the picked folder | the test **plants** a `Thumbs.db`; it never drives Explorer |
              | a store killed by a real process death between the file write and the row insert | the half-write case plants a `.part`, it kills nothing |
              | `media_serve` streaming a file-class clip into a live player | the unit path is measured; no live webview run |
              | `disk_usage` on a real vault | the Settings figures read `IFNULL(bytes, length(data))` over rows this suite wrote |
              | a sweep of orphans on unlock | **not implemented** - `sweep_orphans` has exactly one caller, `set_media_store_folder`; residue lives until a folder is set again or until Nuke, which the nuke test measures destroys it |
              | moving the picked folder later | neither implemented nor ruled; a bare name means a moved folder stops playing - #101's move rule was never extended to media |

              ## Try it

              Settings -> Local files -> **Media on disk**: the chip says `no folder - everything
              stays in the vault` until you pick one; the MB box answers the printed default when
              blank; **Clear** sends new items back to the vault, and files already out there stop
              playing until a folder is picked again - the button says so. Evidence:
              `tools/gate-w75102c.log`, `tools/gate-w75102t3.log`, the baseline and break logs under
              `%TEMP%\goon-75102\falsify\`, and invariant 53.

106. **Can a gallery's clipped pages be one tile without the list forgetting it is a list of rows?**
              (#112: grouping, the toolbar switch, v19)

              The shape that shipped: `items.group_key` (`<site>:<gallery id>`) and `items.group_page`
              (the page the slideshow URL names) are stamped at clip time for e-hentai only - a booru
              `remote_id` is a post id, and a key made from it would state two posts as two pages of one
              gallery. `SCHEMA_VERSION` **19**: guarded `ALTER`, two NULL columns, no `DEFAULT` (a `''`
              would name a gallery a row never named - pinned), no index (invariant 46 again), no
              backfill (old clipped pages do not group until re-clipped; the card's claim covers new
              clips). The grouped read is one window pass: `GROUP_PAGES` = `SUM(group_page IS NOT NULL)`
              over the gallery's partition, `_rn = 1` picks the group's entry, and a row naming no page
              **leads** its group - a deliberate exception to invariant 46's nulls-last, since nothing
              sorts by `group_page`. **The OFF position reads the untouched pre-grouping statement:
              `git diff --numstat` shows 0 deletions in both Rust crates**, and a test pins the exact
              pre-switch row order. Totals and *Select all* count rows in both positions, pinned; the
              tile's ` · N pages` counts clipped pages only, and `EhShow.pages` is deliberately not used.

              | gate | exit | what the program answered |
              | --- | --- | --- |
              | `gate.ps1 -Tier 2 -Tag g112c -Crates goon-core,goonflow-desktop` | `0` | 18 rows: `test-goon-core` **272 / 0 / 3** (+6 new), `test-goonflow-desktop` **270 / 0 / 13** (+2 new, the 13 **skipped, not green**), clippy both clean, svelte `0 0`, bundle `index-CAPx94cW.js` 182.94 kB, `core-audit` 458 s OVER-BUDGET - cold rebuild, a gate-budget note not a grouping measurement |
              | the two intermediate passes `g112` / `g112b` | `1` | reported red, not re-run until quiet: the repo's own `audit::fixture_urls_in_the_repo_are_never_real` refused three fixtures shaped like real content (a three-part `nl` page tail, a `post/show` id, and a drive-letter path whose folder name read as real content - fixed to placeholder names with the same structure; the audit line named only the drive path), `fmt` wanted five lines reformatted, clippy wanted a `type GroupRow` alias, and `-Crates a,b` passed through `-File` flattens to one fake package name, so that pass's `test-*` rows are **not measured** |
              | `gate.ps1 -Tier 3 -Tag g112t3` at `627c4f7`, once for this push | `0` | 19 rows, every one answered: workspace **904 s** `591 passed / 0 failed / 16 ignored` (the 16 **skipped, not green**), workspace clippy **468 s** (`in 7m 48s`), `core-audit` 4 s warm, svelte `0 0`, bundle `index-CAPx94cW.js` 182.94 kB, `plan-refs exit=1 want=1` standing, `tier-3-measured-head=627c4f7772f0573b97188e049a4c9a1f51a82753` |
              | `gate.ps1 -Tier mutate -Tag g112mut` at the same SHA | `0` | verify `17 17 0`, self-check `16 16`, run **17 fired / 17 measured / 17 in this run** in **747 s** - the slowest yet, and the shape is in the log: the desktop baseline cost 576 s (270 / 0 / 13 with all 9 named tests green before any break) and the broken run 139 s with 12 named failures; why that baseline did not reuse the tier before it is **not measured** |
              | `command-readers` / `wire-readers` | `0` / `4` | 98 commands, 0 broken (the `grouped` parameter rides `search_items`); the new `pages` key has a reader, findings unchanged at 65 |

              **Seventeen falsifications, each with a green baseline on the same `--exact` filter: 16
              fired**, every restore byte-exact (`db.rs a43bf9d0...`, `ingest.rs a3ff5123...`,
              `bookmarks.rs 00fe8d65...`). Two of them had to be re-planted to fire for the **right**
              reason: F9's first form broke SQL syntax, and the runner's first pass mislabelled all
              sixteen fires as `CARGO-COMPILE-ERROR` because it read cargo's `error: test failed`
              summary line as a build break - only `error[Exxx]` / `could not compile` is one, and both
              readings are now rules in `docs/GATES.md` section 2. The reviewing session re-ran four
              independently: migration-ships-a-`DEFAULT`, the page-count CASE, the site gate, and after
              one malformed break of its own (reported not-measured, retried) all four **FIRED**.

              | not measured | why |
              | --- | --- |
              | grouped read at 100 k rows | no such vault built; the window runs over the whole match set - one pass over the result, not an early-stopping index walk. Same debt #125 and #75 carry |
              | the stamp in the clip path | `clip()` needs `classify` + `fetch_meta`, the network; the bookmark stamp is the offline half that was measured |
              | the tile text and the checkbox in a real DOM | `svelte-check` and `vite-build` only |
              | the `eh_is_show` guard inside `eh_page_index` | its break did not fire: no non-`/s/` e-hentai URL in the repo's evidence ends its last segment in `-<digits>`, so the state may be unconstructible. Kept as insurance pending an operator ruling on whether such a URL exists |
              | the gallery's own page count on the tile | `EhShow.pages` read at clip time, not used; whether the tile should wear the site's count looks like its own card |
              | merging a gallery across e-hentai and exhentai | not assumed: the key keeps the site, two hosts are two groups today |
              | grouping off in the games grid | no keys stamped there, so no switch - a global switch would offer a control that does nothing |

              ## Try it

              Clip two or more slideshow pages of one e-hentai gallery: one tile, ` - 2 pages`, the count
              line never moves. Untick **group galleries** and every page is back in the old order -
              older clips do not group, there is no backfill. Evidence: `tools/gate-g112c.log`,
              `tools/gate-g112t3.log`, the baseline and break logs, and this item.


107. **Can the browser profile move to a folder the user picks without the app ever
              lying about where it is?** (#101: first-run *Advanced*, Settings, the deferred move)

              The shape that shipped: `browser.cfg` — a plaintext file beside `flow.cfg`, `chrome.cfg`, and
              `mcp.json` — holds the chosen folder, a waiting move, and the reason a move failed, and nothing
              else; a test reads the JSON keys to pin exactly that shape. `webprofile::settle` runs in `run()`
              **before any window exists**: copy the `EBWebView` subtree, verify every file at its exact byte
              size, write the switch, and only then delete the old copy — a leftover from a switch that landed
              but a delete that did not keeps `pending` + `failed` and the next start sweeps it. A chosen
              folder this start cannot write is not used **in silence**: `usable_for_start` returns the OS's
              words and the screen prints them (#61's rule applied to the moved profile). Every window is
              rooted at one folder — startup windows through `point_windows` over the app's own
              `tauri.conf.json`, later windows through `open_extra_window` reading `AppState.web_data_dir` —
              because the scrub clears the session through every window and a window browsing elsewhere is a
              session the scrub would miss. The default run writes nothing into the config: tauri's own answer
              (#61's folder) stands untouched. The move mechanism is **defer to the next start**, with the
              reason measured rather than assumed: `share_mode(0x3)` — how a live webview holds its files —
              refuses `remove_dir_all` with os error 32, `share_mode(0)` blocks the *copy* instead, and a plain
              `File::open` blocks nothing (std asks for delete sharing), so a "complete copy" verified over a
              live profile is worth nothing. No `SCHEMA_VERSION` bump: the answer is machine-local, next to the
              other plaintext pointers, because the setup screen is itself a webview and exists before any vault.

              | gate | exit | what the program answered |
              | --- | --- | --- |
              | `gate.ps1 -Tier 2 -Tag card101t -Crates goon-core,goonflow-desktop -Ui -Audit webprofile.rs,ProfileLocation.svelte -Force`, invoked through `-Command` | `0` | every row answered: `test-goon-core` **272 / 0 / 3**, `test-goonflow-desktop` **285 / 0 / 13** (+15 new — the 13 **skipped, not green**), clippy clean both crates (after two real findings fixed, not silenced), svelte `0 0`, bundle `index-Bku4z2yz.js` 185.68 kB, `command-readers` **100** (the two new commands ride `command-kinds.txt`: `get_profile_location` read, `set_profile_location` write), `core-audit` `0` with its own row answering `4 / 0` in 0.20 s — the row still printed `OVER-BUDGET(300s)` at **495 s**, all of it **test-profile build**, three consecutive tier rows each paying it; why those artifacts do not reuse is **not measured** |
              | `gate.ps1 -Tier 3 -Tag c101t3` at `c573785`, once for this push | `0` | 19 rows, every one answered: workspace **963 s** `606 passed / 0 failed / 16 ignored` (+15 from this card; the 16 **skipped, not green**), workspace clippy **472 s**, `core-audit` **4 s warm** - the 495 s test-profile build Tier 2 had paid was already amortized inside Tier 3's workspace row, and why those artifacts do not cross tier rows is **not measured** - svelte `0 0`, bundle `index-Bku4z2yz.js` 185.68 kB unchanged, `tier-3-measured-head=c57378527da2b98d8e764d33f072e622bf5144c5` |
              | `gate.ps1 -Tier mutate -Tag c101mut` at the same SHA | `0` | verify `17 17 0`, self-check `16 16`, run **17 fired / 17 measured / 17 in this run** in **778 s** - the standing catalogue cleared the new module without one anchor moving |
              | `command-readers` / bare `wire-readers` | `0` / `4` | 100 commands, 0 broken; findings unchanged at **65** — none of the nine new wire keys (`path`, `defaultPath`, `isDefault`, `pending`, `failed`, `note`, `from`, `to`, `reason`) is flagged; **no field deleted to silence a finding** |

              **Eleven falsifications by the worker, each with a green baseline on the same `--exact` filter,
              all re-run on the final bytes** (`webprofile.rs ee958df6ef31a578…`): every baseline `ok. 1
              passed`, every break `exit=101` with no `error[Exxx]`, 11/11 restores byte-exact. The promises
              they fire on: resolve from the setting not a constant (F1), delete only after the verify (F2),
              verify as the sole switch gate (F3), every shipped window rooted (F4), an unwriteable chosen
              folder unused and saying why (F5), the intent file refusing a secret (F6), an unfinished move
              keeping `pending`+`failed` (F7), the next start sweeping the leftover (F8), a relative name
              refused on read (F9) and at the ask before the OS is touched (F11), nested folders refused both
              directions (F10). F11's residue was measured *before* its break: `create_dir_all` on the typed
              name answers `InvalidFilename` (os 123) and leaves nothing in the tree. The reviewing session
              re-ran three independently — the verify-gate, the no-secret shape, and the rooted-windows wiring:
              all three **fired**: the verify-gate bypass lands the short-copy test on `expect("the move must answer that it failed")`; the injected `token` prints `["dir","failed","pending","token"]` against the pinned triple; the unrooted windows print `left: 0, right: 1` against the window count this app ships. Baselines green on the same `--exact` filter (`1 passed; 297 filtered out`), three restores byte-exact (`ee958df6ef31a578…`). Break rows answered exit `1` through the reviewing session's powershell wrapper carrying cargo's `test result: FAILED` row - the worker's direct cargo runs answered `101` for the same failures; the number depends on the wrapper, the green-to-red transition does not

              Two findings this round earned their own records: **`gate.ps1 -File` binds `-Crates a,b` as one
              string** — cargo's own line `error: invalid character ',' in package name:
              'goon-core,goonflow-desktop'`, exit `101`, the same trap #112's `g112b` hit from the other side —
              which is why the green Tier 2 above is invoked through `-Command`; now **#143**, with both
              incidents and the note that the `crates=a,b` log line cannot distinguish one fake element from
              two real ones. And #117's `VirtualLock` line reached a new scale: one desktop `--lib` stream
              measured **393,861,068 bytes / 4,099,899 lines**, enough that a node `spawnSync` runner with a
              256 MB `maxBuffer` died of ENOBUFS, killed cargo, and answered `exit=null` with no `test result:`
              row — two runs read *not measured* before it was diagnosed; the numbers are on **#117**. The
              reviewing session's own first runner attempt died to a cousin of a known trap: `--exact` is a
              libtest flag and belongs **after** `--` — cargo answered `unexpected argument` in 209 bytes six
              times and all six rows said *not measured* until fixed.

              | not measured | why |
              | --- | --- |
              | a live WebView2 really rooting at the chosen folder | no live-app run; the wiring is proven against tauri-2.12.5's own source (an absolute `data_directory` passes through unchanged) and the app's shipped window list, which is static evidence, not a running window |
              | a real scrub against a window pointed at a moved profile | F1/F4 pin the answer path; `do_scrub` is pre-existing and untouched, and no break was planted against its `ws.iter().all(…)` line |
              | why `core-audit` pays ~495 s of test-profile build in each tier row | the filtered log keeps only verdict rows; the invalidation mechanism is not measured |
              | whether the nuke should erase the profile folder too | nuke never claimed it and this card changed nothing it claims — its drills pass in the 285-test green; whether it *should* reach here is an operator question |
              | the 13 skipped desktop tests | **skipped, not green** |

              ## Try it

              Settings — beside *Where the app writes* — or first-run **Advanced**: the **Browser profile**
              line names the folder this run uses. Press **Move…**, pick a folder, and it says
              `moves to X on the next start`; restart and the session is under `X\EBWebView`, the old copy is
              gone, the line says nothing more. **Default** walks it home the same way. Pick a folder inside
              the current one and the ask refuses it; unplug the target drive before the next start and the
              app runs from the default with a one-line reason, your choice intact.

108. **Can a pasted e-hentai gallery link hand over the whole gallery - real metadata, a
              full-res picture, every page - without inventing one url?** (#140: the base clip, the grid
              pager, the honest short list)

              The shape that shipped: the base `/g/<gid>/<token>/` clip stores the gallery's **own first page**,
              full-size, through the same `eh_page_art` slideshow read a Sources button already used (#46) -
              the cover sprite box still parses (`EhGallery.cover`, its own tests green) but its sheet is
              **never fetched again**, because the box is a smaller copy of that same first page. The `1 - 20`
              Sources list is fixed by **walking the gallery's own grid pagination**: `eh_pager_pages` reads
              only `?page=`/`&page=` query links (a `var startpage=1` script and a `jump_to_page=9` form field
              are not the pager talking), drops page 1 and duplicates, and `eh_all_pages` fetches
              `{gallery}?page=N` per numbered page, reading each with the same `eh_slides` reader. Deriving
              `<gid>-N` was **rejected with evidence**: the grid hands out a different image key per grid page
              (fixture: `aaaaaaaaaa` on pages 1-3, `bbbbbbbbbb` on 4-6), so a derived link is a guess at a key
              only the page could state - the standing rule is the key comes from the page. The walk is paid
              for like every other fetch: one lane slot per grid page read (the per-request counting #57's
              comment named as closing its compromise), room computed from the site's **own** rate
              (`eh_grid_room`: e-hentai's default 10.5 s lane buys 6 grid pages out of the 60 s
              `EH_GRID_BUDGET_MS`; rate 0 means only the `EH_GRID_PAGE_CAP` of 25 grid pages - 500 links -
              binds), and a walk that stops short says `the first N of M page(s) are listed under Sources`
              instead of letting a short list look complete (#60's one-carrier rule holds: the count still
              rides in the sentence, not a second number field). A refused or unanswered grid page shortens
              the list and keeps the clip; a Stop or vault lock part-way keeps what was read.

              | the card's ask | what shipped | status |
              | --- | --- | --- |
              | "ignore the thumbnail" | the cover sheet is never fetched: the loopback case asserts the request log **never touches** the sheet url | pinned |
              | "nothing else populating" | title and tags populate end-to-end (the loopback case asserts `report.title` and `report.tags`, not just parser units); the picture is page 1's own art, hash and byte length asserted | pinned - **except category**, which no `Meta`/`ClipReport` field carries today: not invented, so that half of the symptom stays open and reads as its own small card |
              | "sources shows only 1 - 20" | every page of the gallery is listed, capped by lane and 25 grid pages, the short case honest in its sentence | pinned offline |
              | how much a base clip downloads | **one** picture; downloading a gallery stays Store/select's job | **a named default, not a ruling** - the card asked nothing about it |

              | gate | exit | what the program answered |
              | --- | --- | --- |
              | Tier 2 `card140c` (final state; `card140`/`card140b` answered all-rows-wanted on intermediate states) | `0` | `test-goon-core` **272 / 0 / 3** baseline unchanged, `test-goonflow-desktop` **290 / 0 / 13** (+5 new; the 13 **skipped, not green**), clippy both crates clean, svelte `0 0`, bundle unchanged, `command-readers` 100, `core-audit` `0` at **468 s OVER-BUDGET** - the same test-profile build #101's round measured at 495 s; the mechanism is still **not measured**, only the repetition |
              | `gate.ps1 -Tier 3 -Tag c140t3` at `eff9fc7`, once for this push | `0` | 19 rows, every one answered: workspace **921 s** `611 passed / 0 failed / 16 ignored` (+5 from this card; the 16 **skipped, not green**), workspace clippy **467 s**, `core-audit` **4 s warm** (the 468 s test-profile build this card's Tier 2 paid was already amortized inside Tier 3's workspace row), svelte `0 0`, bundle `index-Bku4z2yz.js` 185.68 kB unchanged, `tier-3-measured-head=eff9fc7063ac1e7b5264d3e3d2fa8aa1e019efc0` |
              | `gate.ps1 -Tier mutate -Tag c140mut` at the same SHA | `0` | verify `17 17 0`, self-check `16 16`, run **17 fired / 17 measured / 17 in this run** in **770 s** - the standing catalogue cleared the pager code without one anchor moving |

              **Four falsifications by the worker on `ingest.rs`, one shared green baseline** (`6 passed;
              0 failed` over `the_grid both_source_sentences a_base_gallery_clip
              a_gallery_pages_candidate`), each break `exit=101` with no `error[Exxx]`, each restore
              byte-exact (`ingest.rs 1bb5fd1a…4537d`): the grid walk contributing no later links, the base
              link taking the cover sheet again, the pager reader stopping requiring a query parameter, and
              the note always claiming the whole list. The reviewing session re-ran three of them
              independently: all three **fired** - the pager break lets a `jump_to_page=9` form field read as a
              page link, the cover break trips the loopback case's request log (which must never touch the
              sheet), and the always-complete note breaks the short-sentence check. One shared baseline green
              before each break (`6 passed; 0 failed`), three restores byte-exact (`1bb5fd1a…4537d`); this
              session's wrapper answered exit `1` where the worker's direct cargo runs answered `101` - the
              green-to-red transition, not the number, is the falsification

              **One existing case changed truth and the worker rewrote it to the new truth instead of
              deleting the claim:** `a_gallery_pages_candidate_stores_because_its_page_names_its_own_art` -
              a gallery re-fetch now vaults page 1, so `classify_item` answers `Already` and the request log
              grows to gallery → page → art. The **list-only** half the case was written for stays measured
              as a real state, not a fixture: the test deletes the media row it just caused (the state every
              pre-#140 gallery clip is actually in) and re-runs Store selected through the same `eh` door
              the Sources button uses.

              | not measured | why |
              | --- | --- |
              | a live e-hentai fetch | no network this session; parse, paginate, store and note measured on the loopback stand-in (`meta.proxy_url`, 127.0.0.1). `eh_live_clip_rehearsal` is that half - still `#[ignore]`d, so **skipped, not green**; its wording was updated to the new truth |
              | the real pager markup and the `&nl=` jump-to-last tail | the fixture carries the shape the code's earlier live evidence recorded, not a fresh capture |
              | a nonzero-lane walk's wall-clock cost | the loopback runs with the polite box at 0, so no wait happens; `eh_grid_room`'s arithmetic is measured, waiting is not |
              | category populating | no `Meta`/`ClipReport` category field exists; not invented. The operator's "nothing else populating" is met for title/tags/picture/pages; category reads as its own card |
              | `media::crop_tile` has **no production caller** left (only its own tests in `media.rs`), and `eh_cover_tile` still runs inside `parse_eh_gallery` but **nothing consumes** the box it parses, so the sheet is never fetched | kept: parse and tests stay green (a lib `pub` fn cannot trip `-D warnings`), deleting them is its own decision - recorded here so the dead edge is on the map, and the stale doc lines that described the crop were fixed in this round's docs pass |

              ## Try it

              Paste a gallery link with more pages than one grid page holds: the item arrives with the real
              title and tags and a full-size page 1, Sources lists the gallery's pages (with a lane-paced huge
              gallery, the sentence says which part it managed), and the request never asks for the cover sheet.
              A `/s/` page link behaves exactly as before. Live acceptance: paste the operator's own gallery url.
## 4. House rules that prevent whole classes of damage

These rules were missing for eleven days. `d776aea` (2026-12-21, "Records for the
prefix round") deleted the 37 lines under this heading while it was writing a §3 item,
and left the heading as the last line of the file; nothing in that commit put them
anywhere else, so this was a loss, not a move. Restored from
`git show d776aea^:docs/TESTING.md`, and each line checked against what is true today
rather than copied. Where a rule has a home in another doc, this points at it instead
of repeating it.

- **Nothing vault-shaped may be committed.** `.gitignore` covers `flow.cfg` (the
  plaintext pointer beside the exe), `chrome.cfg` (the plaintext decoy title, also
  beside the exe), `goonflow-vault/`, `*.db` / `*.db-wal` / `*.db-shm`, `*-journal`,
  `*.log`, `tools/*.log` and `tools/last-build.lock`. Check
  `git check-ignore -v <path>` rather than trusting this sentence — measured on this
  round, all eight land. Never print a cookie or passphrase value into a log or a
  comment.
- **Never edit non-ASCII docs or UI text through PowerShell, in either direction.**
  The machine's ANSI codepage is 932 (`chcp` = 932, registry `ACP` = 932, .NET
  `Encoding.Default` = `shift_jis`), so `Get-Content -Raw` / `Set-Content` mangles
  BOM-less UTF-8: an em dash arrives as mojibake (this round measured `—` arriving as
  three bytes that render as one CJK glyph), and newlines get swallowed. Use node or the
  editor's tools. `node tools\char-audit.js` audits the tracked tree — glyph classes,
  and C0/DEL bytes since #138; `node tools\restore-nonascii.js` repairs damage a
  round-trip already did, and is still in the tree.
- **A folder a test makes belongs to a value that removes it** (`DEVELOPMENT.md`
  invariant 43): close the vault before deleting the folder, give the guard to whoever
  keeps the folder usable, name it per call, and never sweep `%TEMP%` for someone
  else's scratch. `node tools\scratch-census.js` measures the residue;
  `GOON_KEEP_SCRATCH=1` keeps one on purpose and says where it is.
- **No committed url may name a real item** (`DEVELOPMENT.md` §4 item 30): fixtures use
  placeholder ids, live probes read theirs from `GOON_PROBE_*`. The audit is a test
  (`crates\goon-core\src\audit.rs`), and it prints how much it read. There is no second
  scanner on purpose: two checks of one rule that disagree is how
  `tools\fixture-url-audit.js` came to be deleted on 2026-11-27.
- **Fake is a shape, not an intention** (`DEVELOPMENT.md` invariant 33), and ownership
  is part of the rule: a branch fixes the fixture lines **it** added, and pre-existing
  content urls on `main` are the board's forward-only cleanup, not something a feature
  branch edits under someone else's commits. Whether a leaked string gets a history
  rewrite is the board's call, not the finder's (the ruling, 2026-11-27: an
  account-tied content url is not worth rewriting history for); when it is ordered, it
  is a branch rewrite plus a report, never a follow-up commit that leaves the string
  behind.
- **A finished increment means:** tests green → commit → push → comment on the card with
  what was measured → move the board card. The tiers, the falsification catalogue and
  the record format are in `docs\GATES.md`.

The one line of the old §4 that is no longer true: `npx` does not work through `cmd /c`
any more either — this box's policy refuses the `.ps1` shims, so `npm.cmd` and
`npx.cmd` run inside `apps\desktop`. `gh` still needs `C:\Program Files\Git\cmd` on
`PATH` (`where.exe git` answers `C:\Program Files\Git\cmd\git.exe`), and `cargo` still
needs `tools\dev-env.ps1` or it dies in `dav1d-sys`.
