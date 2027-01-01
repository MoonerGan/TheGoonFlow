# Project Rules

`AGENTS.md` here holds only what is specific to this repo. Writing rules are global.

| Rule | Where it is written |
| --- | --- |
| UI text standard, worked examples | `docs/STYLE.md` |
| Gate tiers (1 per change, 2 per card, 3 per push), card batching, the falsification catalogue, the record format | `docs/GATES.md`, run by `tools\gate.ps1` and `tools\mutate.js` |
| Honest verdicts: one line per check, exit `0`/`1`/`4`, skipped is never green, no unmeasured cause named | `docs/DEVELOPMENT.md` invariant 42 |
| Dev env before any cargo command: `. tools\dev-env.ps1` | `docs/DEVELOPMENT.md` |
| Never round-trip a non-ASCII file through PowerShell | `docs/TESTING.md` §4 |
| A test deletes only the folder it made; scratch lives in `%TEMP%\goon-*` | `docs/DEVELOPMENT.md` invariant 43 |
| A probe stops only the processes it started | `tools/probe-guard.js` |
| A job past roughly 150k tokens — or a queue of board cards — goes to one subagent, then gets reviewed here | global `AGENTS.md`, Working |
