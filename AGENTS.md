# Agent Rules

## Prose

Humans do not like to read. Prefer tables, diagrams and lists over sentences.

| Place | Rule |
| --- | --- |
| Session reply | Only what is needed to know. Details on request. |
| Commit message | 5 words or fewer. |
| Code comment | Rare exception. Code documents itself; comment only when intent cannot be shown. |
| UI text | One short line. Long explanation becomes a tooltip, or is deleted. |
| GitHub comment | Same as a session reply. Long context goes in a collapsible block: `<details><summary>…</summary>…</details>`. |
| Tables / diagrams | Do not count as prose. Use them. |

## Verdicts

Every measured line says **passed**, **failed**, or **not measured**. Exit `0` / `1` / `4`.
A skipped half is never green. A note never names a cause that was not measured.
Full rule: `docs/DEVELOPMENT.md` invariant 42; text standard: `docs/STYLE.md`.
