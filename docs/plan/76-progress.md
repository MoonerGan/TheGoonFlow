# #76 progress log — filter overhaul

One dated entry per stage, with the numbers the stage actually measured.
Plan: `76-plan.md` as amended by `76-rulings.md`; seams in `76-map.md`.

---

## S1 — schema v10: tag provenance, media/source facts, indexes, backfills (2026-11-26)

**What landed.**

* `SCHEMA_VERSION` 9 → 10 (`crates/goon-core/src/lib.rs`), one new ordered
  idempotent `if v < 10` step (`migrate_v10`, `crates/goon-core/src/db.rs`) —
  the original `CREATE` batch was not edited.
* `tags` rebuilt to `id, site, ns, name, fold, type_id` with
  `UNIQUE (site, name)`, reusing every old tag id so `item_tags` needs no
  remapping. `DROP TABLE tags` would cascade every tag link away, so the
  `DROP`/`RENAME` swap runs with `PRAGMA foreign_keys = OFF` (it cannot change
  inside a transaction), restored straight after `COMMIT`, then
  `PRAGMA foreign_key_check` proves nothing was orphaned — a rebuild that lost
  links fails the migration instead of shipping a quiet empty tag cloud.
  Rollback on any error inside the swap.
* `fold` is computed in Rust against a closed, code-owned namespace list
  (`TAG_NAMESPACES`, `tag_ns_fold`): `female:big_breasts` → `big_breasts`,
  `f95-completed` → itself, `foo:bar` → itself. Backfill sets `site = ''` for
  every existing row — provenance is **not** guessed from the item's sources
  (invariant 21).
* Facts columns, all NULL-means-unprobed: `media.bytes`, `media.duration_ms`,
  `media.animated`; `sources.bytes`, `sources.duration_ms`, `sources.width`,
  `sources.height`, `sources.probed_at` (the last five are what the S7 facts
  engine will fill for disk paths and bare links — nothing writes them yet).
  Backfill in-step: `bytes = length(data)` for stored rows, and
  `animated = 1` where the stored mime is `image/gif` (rulings A: gif by mime);
  the S7 container scan refines a single-frame gif to 0.
* Extension tag type seeded: `tag_types` id 4 `extension` / label `File` /
  priority 5, plus `TYPE_EXTENSION`, `tag_get_or_create_site`,
  `set_item_extension_tag` and `extension_of` (url/path → `jpg`, refuses page
  urls and nonsense). `f95-completed` corrected from `content` to `site_flag`
  (D9, plan §9 decision 11).
* Indexes: `tags_fold_idx`, `tags_name_idx`, `tags_site_name_idx`,
  `item_tags_tag_idx`, `sources_site_item_idx`. `media(item_id,kind)` from the
  plan's list was **skipped**: `media_hash_idx (item_id,kind,hash)` already
  covers that prefix, and a second index would be pure write cost.
* Writers fill the facts they hold: `put_full_image` writes `bytes`, the
  original's `width`/`height` (header read, no decode) and `animated` read from
  the container's own chunks (gif frame count, PNG `acTL`, WebP `ANIM`/`ANMF` —
  new `is_animated` / `image_dimensions` in `media.rs`); `put_video` writes
  `bytes` and leaves duration/dimensions NULL for the probe; `set_thumbnail`
  writes `bytes` and deliberately no `animated` (a re-encoded tile says nothing
  about the original). `merge_items` carries the fact columns so a merge never
  un-probes what was measured.

**Measured.**

* `cargo test --workspace` (dev-env): **146 passed, 0 failed, 8 ignored** —
  goon-core **40** (6 new here), goonflow-desktop **100 passed + 8 ignored**
  (1 new), goon-vault **4**, goon-locator **2**. Log: `tools\cargo-test-s1.log`.
* `length(data)` under SQLCipher is exact, not an estimate: the new
  `encrypted_media_length_equals_the_plaintext_length` opens a real encrypted
  vault, stores a **1 048 613**-byte body (1 MiB + 37, many pages deep) and
  reads back `bytes = 1 048 613` from both the writer and the backfill
  statement, with the BLOB round-tripping byte for byte.
* v9 → v10 upgrade test (`v10_rebuild_keeps_links_folds_names_and_backfills_facts`):
  hand-built v9 vault (6 tags / 6 links / 2 media rows) → after two runs of
  `init_schema`: schema **10**, links **6/6** intact, `0` rows with a site,
  `female:big_breasts` fold `big_breasts`, `foo:bar` fold `foo:bar`,
  `f95-completed` type **2**, media bytes **6** and **7**, gif animated **1**,
  jpeg animated **NULL**, and the 5 indexes present.
* Container-chunk animation (`animation_comes_from_the_container_chunks`):
  encoder-written 1-frame gif → `Some(false)`, 2-frame → `Some(true)`; hand-built
  3-descriptor gif → `Some(true)`; PNG with `acTL` → `Some(true)`; WebP with
  `ANMF` → `Some(true)`, WebP without → `Some(false)`; mp4 → `None`; truncated
  gif/png/webp → `None`. Two fixture bugs the tests caught and I fixed: the
  colour-table size is `3 * 2^(n+1)` bytes (my first walk used `3^n`), and a
  graphic-control extension needs its block terminator.
* Not run in this environment: the live UI probes and the 100k scale probe
  (they belong to S3/S5/S7); nothing in S1 touched the frontend, so
  `npm run build` / `svelte-check` are unchanged this stage (they were run to
  give `cargo test --workspace` its `frontendDist`, and the build is green).

**Docs.** DESIGN §2 row **D26** (the filter model) + §5 tag/media rows;
DEVELOPMENT §3 moved to schema v10 with the new table notes and the v10
migration entry, §4 invariant **27** "an unprobed fact is NULL and never
matches"; TESTING §3 item **39** with the numbers above.

**Rebase (done at this stage boundary).** `git rebase origin/main` onto
`98ae41f fix(72)` — both #76 commits replayed on top of it. One conflict,
`docs/TESTING.md`: main's item **38** (the #72 picture-ceiling item) and my new
item now sit side by side at the list indentation the neighbouring items use
(their 5/8-space indent came out of main's own nesting, so 38 was re-indented
to 3/6 to match 36/37/39). `crates/goon-core/src/media.rs` and
`docs/DEVELOPMENT.md` auto-merged: main's `MAX_MEDIA_BYTES` (96 MiB) landed
next to the new fact writers and **no new byte ceiling is added anywhere in
this card** — anything that needs one takes it as an argument, per that commit.
Numbering after the rebase: DEVELOPMENT §4's new invariant is **27** (main
took 26), TESTING's new item is **39** (main took 38). Tests re-run after the
rebase, same numbers as above.

**Next — S2.** `crates/goon-core/src/query.rs`: the pure parser (EBNF from plan
§4 as amended: reserved keys `type ext source tag has stored status circle
rating size length width height ratio id added updated`, `-` negation, quoted
phrases, `key>` / `key:>` / `key>=` spellings, `1:30` / `90s` / `2m` durations
and `kb/mb/gb` sizes) plus the predicate planner, with a unit test per worked
example. No DB in that stage.

**Question for review.** The rulings' `ext:` key is now a reserved word in the
grammar. If an existing tag is literally named `ext` with a colon in it
(`ext:something` as a booru token), it will parse as a predicate instead of a
tag. Nothing in the repo's fixtures looks like that; I will quote-escape it in
the parser tests (`"ext:something"`) and keep the behaviour — flag it if you
would rather `ext:` only be reserved when the value is a known extension.

---

## S1 follow-up — the facts are measured, and measuring is a job (2026-11-26)

Caught while re-reading `76-map.md` §10 note 1 after the S1 commit: the plan's
`width>`/`height>` predicates were listed as if they were free, and the map's
whole point is that they were not — `media.width/height` were only ever written
on `thumb` rows, so a `width>1200` query measured the 360 px tile and lied.

**What landed.**

* `media.probed_at` (v10 column, idempotent `ALTER` guard like the rest). It
  marks that a container has been *asked* about a row — including when it
  answered nothing — which is what makes a backfill pass resumable.
* `db::refine_stored_facts(conn, limit)`: the bounded pass. For each unread
  `full` row it reads the picture's own pixels from the header (no decode) and
  `animated` from the container's chunks, writes `probed_at`, and uses `IFNULL`
  for the two measurements so a container that will not answer can never erase a
  fact some earlier path recorded. Rows already read are skipped by the marker,
  so cancellation and resume are free. Thumb rows are out of scope entirely.
  `pub` now so stage S7's job can drive it.
* **It is deliberately not in `migrate_v10`.** My first version put the scan in
  the migration; that was wrong. The scan reads every original once, so on a
  large vault it means minutes of blocking between the passphrase and the grid —
  exactly what D15 ("jobs, not modal blocking") forbids. The migration now does
  only what SQLite can prove without moving a BLOB (`bytes = length(data)`) and
  turns the old `0 px` into NULL. The version stamp moved back into the same
  batch.
* `put_full_image` writes `probed_at` as it writes the other facts (it did read
  the container), `put_video` does not (nothing probed the duration), so the job
  picks video rows up later. `merge_items` carries `probed_at` with the row.
* `db::now_epoch_text()` — the schema's epoch-seconds-as-text timestamps in one
  place, which the `added:`/`updated:` predicates will compare against in S2.

**Measured.**

* The pass costs about what reading the library once costs: **71 ms for 5 000
  tiny originals** (0.014 ms/row, header parse dominates) and **185 ms for 1 000
  rows at 200 KB** (0.19 ms/row, the BLOB read dominates ≈ 1 GB/s). A re-run over
  the same rows: **0.9 ms, scanned 0**. Extrapolated honestly, a 100k-item
  library of 2 MB originals is ~3 minutes of reading — a job with progress, not
  an unlock step.
* `cargo test -p goon-core` = **40 passed, 0 failed**. The v10 test's media
  fixtures are now **real files** bound as parameters (`media::fixtures` —
  `gif_with_frames`, `sample_png`, `gif_with_descriptors`, `png_with_chunk`,
  `webp` — now a shared `#[cfg(test)] pub mod fixtures` so `db.rs` and
  `media.rs` prove the same thing about the same bytes): after the migration
  every file-shaped fact is NULL, then `refine_stored_facts(&conn, 2)` returns
  `scanned 2, dims 2, animated 1, still 1`, writes `4x4/animated=1` and
  `8x8/animated=0`, the third call scans 0, and the tile keeps `animated NULL`.
  `stored_facts_are_written_with_the_row` also pins that a `full` row comes back
  probed and a `video` row does not.

**Process note, so the record is complete.** While timing that pass I used
`Get-Content -Raw` / `Set-Content` on `db.rs` — the exact thing `TESTING.md` §4
forbids. It wrote a BOM, mangled 43 em dashes / `§` / `…` into Shift_JIS
mojibake and swallowed three newlines. Repaired with
`node tools/restore-nonascii.js` (34 lines restored from HEAD, one merged pair)
plus a hand fix of the 9 lines that script could not resolve because they were
new this session; verified with `node tools/char-audit.js` (**CLEAN**, 0
unexpected characters) and a byte inventory against `HEAD` (`§x6 —x26→34 …x2
↔x2 ·x3` — nothing lost, 8 em dashes added by the new comments). Temporary
timing code was removed from the source; the numbers live here and in DEVELOPMENT
§3 / TESTING item 40.

---

## S2 — the grammar: `goon-core::query` (2026-11-26)

Written against the review's three requirements for this stage.

**What landed.** `crates/goon-core/src/query.rs`, new: tokenizer → AST → SQL
plan, with no database handle anywhere in the module.

* `parse(text, Scope::Media | Scope::Games) -> Result<Query, ParseError>`. A
  `Term` keeps the exact text it was typed as, because that is what stage S5's
  chip row renders and deletes; `ParseError { message, token }` is a value the
  form shows inline (invariant 24), never a toast and never a guess.
* `Query::plan() -> Plan { sql, params }` — one `WHERE` body of AND-ed fragments
  with `?` marks and the parameters produced in the same pass, so a fragment can
  never drift from its binding (the failure mode of the old `?1 IS NULL OR …`
  shape, `db.rs`'s list query). S3 joins it with the view's `kind` predicate and
  binds `Plan::bind()`.
* **Requirement 1 — `ext:` is always reserved.** Keywords are a closed,
  code-owned set and reservation never consults a table, so `ext:banana` is a
  predicate exactly like `ext:gif` (`ext_is_reserved_whatever_the_value_is`).
  The escape hatch is pinned in both directions: `tag:"ext:something"`,
  `tag:"type:video"` and `tag:size` reach a literal name that contains (or is) a
  keyword, while the `<site>:<name>` form (`ehentai:big_breasts`) stays a literal
  tag because decision 2 deliberately does not reserve that shorthand — a sugar
  added later cannot break a query that exists today. Autocomplete note for S5:
  when a keyword form matches nothing, the suggester may add "no items with
  `ext:x`; did you mean the tag literally named `ext:x`?" — that is what
  `Node::ExactTag` exists for.
* **Requirement 2 — dates are integer comparisons.** The parser converts the
  typed value itself (`2026-11-01`, `2026-11-01T14:30`, `…:14:30:15`, or a bare
  epoch) and the plan compares `CAST(items.created_at AS INTEGER)` /
  `CAST(items.updated_at AS INTEGER)` with only `Value::Int` bound — never a
  date string. Both spellings parse (`added:` and `added:>=`), and a bare
  `added:2026-11-01` is the **half-open day** `[1793491200, 1793577600)`, not an
  equality against a second-resolution stamp. `>`, `<`, `>=`, `<=` are mapped
  onto that interval so "after that day" means the next day, not 00:00:01 of it.
  `days_from_civil` is written inline (25 lines) rather than adding chrono to
  goon-core, and the day boundary is **UTC** — the only clock `now_epoch()`
  writes — which DEVELOPMENT §3 states instead of promising the user's timezone.
  The pinned trap: `('999999999' > '1000000000')` is **1**, and the same pair
  under `CAST` is **0** (`a_date_is_compared_as_a_number_never_as_text`).
* Fact predicates never read a `thumb` row (code map review note 1): every
  `size>` / `width>` / `height>` / `ratio:` / `stored:vault` arm says
  `m.kind IN ('full','video')`, and only `has:thumb` may look at the tile.
  `ratio` guards `width IS NOT NULL AND height > 0` before dividing, because an
  unmeasured fact must neither match nor divide (invariant 27).
* Negation is always SQL — `NOT (items.id IN (…))`, `NOT EXISTS (…)` — so the
  count, the grid and *Select all* act on the same whole-library set (rulings C).
* A quoted phrase's LIKE wildcards are escaped (`50%_off` → `%50\%\_off%` with
  `ESCAPE '\'`): titles in this library are full of `_`, and an unescaped LIKE
  would read it as a one-character wildcard and match the wrong items.
* `ingest::VIDEO_EXTS` **is** `goon_core::query::VIDEO_EXTS` now, one list, with
  `the_video_extension_list_is_the_one_the_grammar_reads` pinning it, so
  `type:video` cannot miss a file the importer called a video.

**Requirement 3 — #77 stays visible.** `db::set_item_extension_tag` still has no
production call site; that is what the two stages below owe it. The writers, by
name:

| stage | call site | what it writes |
|---|---|---|
| S4 | `ingest::apply_meta` (`ingest.rs:2359`) — the clip and re-enrich write loop | extension tag from the source url |
| S4 | `ingest::local_file` (`ingest.rs:1996`) and the direct-media path (`ingest.rs:1806`) | tag from the file / direct-media url |
| S4 | `importer::import_image_files` (`importer.rs:401`) — *+ Images* | tag per file (the `full` row's facts already come from S1's writer) |
| S7 | `importer::import_video_files` (`importer.rs:499`) — *+ Video* | tag, plus duration and dimensions from the OS probe |
| S7 | `importer::import_game_folder` (`:189`), `import_game_exe` (`:221`), `import_game_zip` (`:242`) — folder import | tag from the `file:///` source. The line numbers are the ones this stage recorded, not today's; `import_game_zip` is `import_game_archive` since #120 |
| S7 | bookmark enrichment (`bookmarks.rs:308`, which runs `apply_meta`) | inherits the clip row |

I will repeat that list in the S4 and S7 entries when the call sites actually
exist — that is the point at which #77 moves.

**Measured** (`tools/cargo-test-s2.log`, `tools/cargo-clippy-s2.log`):

* `cargo test --workspace` = **194 passed, 0 failed, 8 ignored** (goon-core
  **87**, desktop **101** + 8 ignored, vault 4, locator 2) — 47 new grammar tests
  plus the one drift pin in `ingest.rs`.
* `cargo clippy --workspace --all-targets` = **0 warnings**; `rustfmt` clean on
  the touched files; `node tools/char-audit.js` **CLEAN**.
* parse + plan over 20 000 rounds: **0.0032 ms** for one term, **0.0088 ms** two,
  **0.0096 ms** three, **0.0162 ms** five, **0.0199 ms** seven. Typing the longest
  worked example parses every one of its **77** prefixes in **0.62 ms** total, so
  S5's suggester can re-plan on every debounce tick with no cache.
* The **22**-query example set prepares, binds and steps against the real v10
  schema in memory (`every_example_is_sql_the_schema_can_run`).

**Two things this stage caught before a DB ever ran.** `type:video`'s extension arm
was one parenthesis short — an AST test would have passed it and SQLite would
have refused to prepare it. The paren-depth half of
`every_placeholder_has_exactly_one_parameter` is what found it, and it stays as an
invariant for every fragment S3 adds. And `id:` was first validated as a bare
alphanumeric word, which would have made the predicate useless in the field: the
plan's sketch says `id:<ulid>`, but `new_id(prefix)` writes
`c-1f9a2b7c11d4e5a6b7c8`, so every id in a real vault carries a hyphen. Checked
against the code rather than the sketch, and pinned by
`an_id_predicate_is_exact_and_knows_the_real_id_shape`.

**Not in this stage.** Nothing runs yet: `plan()` has no production caller until
S3's `db::search_items`, and there is no command, wire type or UI — the stage
order in plan §7. The query text is session state (new DEVELOPMENT §4 invariant
28): `query.rs` has no connection and no write path, so nothing about a search
can reach `meta`, disk, or a locked vault.


---

## S2 review pass — the grammar's second half: what the planned SQL **selects** (2026-11-26)

The second grammar review said *yes, with fixes*: the tokenizer, the AST and the
"never interpolate" discipline were accepted, but every predicate had only been
tested as **text**. This pass adds the other half — a synthetic library and the
planned `WHERE` run against it — and fixes the four blockers with their
should-fix list in one commit.

**B1 — `stored:` had three values where the app has four queues.**
`stored:disk` as a preset for the old *local only* badge would have silently
widened it: the badge means "a local source **and** no source from any other
site", `stored:disk` means only the first half. So `stored:` now takes
`vault | disk | local-only | link` (`closed_values("stored")` is what the error
text lists, so a wrong value is told the real vocabulary), and
`StoredShape::LocalOnly` writes the rail's SQL word for word, aliases `sl`/`so`
included, from `db.rs:763`. `the_old_source_queues_are_the_same_predicate_in_grammar_text`
proves the identity twice over: the planned rows are the badge rows, **and** the
badge count from `db::source_stats` equals the query count for all three queues
(`local_only` ≡ `stored:local-only`, `no_local` ≡ `-stored:disk`,
`no_tags` ≡ `-has:tags`). Counting the same predicate two ways is the point -
two predicates that happen to agree today are not the same predicate.

**B2 — the epoch arithmetic overflowed.** A 12-digit year parsed, multiplied and
added without checks: a panic under `cargo test`, a silently wrapped timestamp in
release, which is worse because it selects the wrong rows for 30 years and never
mentions it. Years must be four digits, a bare epoch at most 12 digits and at most
`LAST_DATE_EPOCH` (9999-12-31), and every conversion is `checked_mul`/`checked_add`
with a "too far away" error. `length>999999999999999:00` is refused for the same
reason on the milliseconds side.

**B3 — a negated fact is not `NOT (…)`.** `NOT (bytes > ?)` is *true* of an item
nobody ever measured, so `-size>1gb` used to select every un-probed item: "never
measured" is not the fact "small", and the two being confused is exactly the lie
invariant 27 exists to stop. `Cmp::opposite_sql` (`>`→`<=`, `=`→`<>`) plus
`Term::self_negates` make the contrary comparison the plan, in one place, and
`a_negated_fact_never_counts_an_unmeasured_item` runs a never-probed row through
every fact predicate **and** its negation and requires it to be missed by both.
Existence and derived predicates (`has:`, `stored:`, `source:`, `ext:`, a tag, a
date) keep the plain complement, because nothing behind them is unknown.
`type:` negation is derived the same way: `-type:video` wants a still row,
`-type:image` wants a video row *or* an animated one.

**B4 — `key=value` was read as a tag.** The plan's §4 table writes `rating=3` and
`type=video`; `split_operator` only knew the comparison characters, so those two
examples became tag names and matched nothing. `=` now splits when the left side is
a keyword — and only then, which is what keeps `size-ish`, `id#3` and `added-daily`
literal tags (`an_equals_sign_makes_a_predicate_and_a_dash_does_not`).

**Also in this pass.**

* `MAX_TERMS` **50** and `MAX_INPUT_CHARS` **2 048**. Past roughly 500 `?` marks
  SQLite stops answering with a result and starts answering with a prepare error,
  so the grammar says no first and names the limit, pointing at the term that
  crossed it. A query box that fails with "too many parameters" is a bug report;
  one that says "50 terms is the most one query can be" is a sentence.
* Invisible and lookalike characters inside a term are refused: control, bidi and
  format characters, ZWSP, an en/em dash where the negating `-` was meant, a
  fullwidth colon where the keyword separator was meant. This is grammar, so
  **quoted** text is exempt — a scraped title's soft hyphen and NBSP are data and
  stay reachable. NBSP outside quotes splits terms, because that is what it does.
* Empty `""`, `circle:` and `tag:` values are refused rather than turned into a
  `LIKE '%%'` that matches the whole library — the one place a typo could silently
  *widen* a search.
* `Plan { sql, params, unmeasured }` and `Plan::needs_facts()`: the planner
  reports which probe-only columns its own fragments read (`FactKey::Pixels`,
  `Motion`, `Duration`, `CachedBytes`, `Extension`), and `FACTS_PENDING_SQL`,
  `SOURCE_FACTS_SEEN_SQL` and `EXTENSION_TAGS_SEEN_SQL` ask the vault in one cheap
  `SELECT 1 … LIMIT 1` whether it holds them. That is the difference between a UI
  that says "not measured yet · measure my files" and one that prints
  `0 matches` for a fact nobody ever measured — which reads like an answer.
* Media predicates are `EXISTS`-shaped, never `JOIN media`, and that is now said
  in the `Plan` doc comment: one item has `thumb`, `full` and `video` rows, so a
  join multiplies the grid page *and* the paired `COUNT(*)`. `ratio` reads media
  **and** `sources` (`ratio_guard`) for the same symmetry stage S6 needs.
* `circle:` and `rating:` are valid in **both** views
  (`circle_and_rating_are_valid_in_both_views_because_items_carry_them`); only
  `status:` is Games-only. Plan §1's "Games get `status:`/`circle:`; Media never
  do" contradicted §4's own vocabulary table and the schema — `items.circle` and
  `items.rating` are columns of the shared `items` row and an e-hentai gallery
  really has a circle — so the §1 and §4 sentences are corrected here, in this
  commit. `keyword_hint(scope)` is generated from `keywords()`, so a hint string
  cannot drift from the grammar it describes.
* `ingest::VIDEO_EXTS` is an alias of `goon_core::query::VIDEO_EXTS`; the
  tautological drift test that only compared the alias to itself is gone,
  replaced by `media_ext_follows_the_grammars_video_list`, which iterates the
  grammar's list and asserts the importer classifies each one.
* The digit pin (`a_value_is_bound_and_never_written_into_the_sql`) now names its
  exceptions instead of hard-coding two replacements: `CODE_OWNED_DIGITS` lists the
  only fragments of planned SQL allowed to contain a number (`SELECT 1 FROM`,
  `animated = 0`, `animated = 1`, `height > 0`), and `CODE_OWNED_LITERALS` the only
  string (`local`, the site slug of invariant 10). A new arm that wants a literal
  has to be added to that list, which is the whole point of the test.

**Measured** (`tools/cargo-test-s2fix.log`, `tools/cargo-clippy-s2fix.log`,
`tools/filter-scale-20261126.log`):

* `cargo test --workspace` = **209 passed, 0 failed, 8 ignored** (goon-core
  **102**, desktop **101** + 8 ignored, vault 4, locator 2) — the grammar module
  now holds **62** tests, **15** of them added in this pass, all against synthetic
  fixtures except the ones that read the schema.
* `cargo clippy --workspace --all-targets` = **0 warnings**; `rustfmt` clean on the
  touched files; `node tools/char-audit.js` **CLEAN**.
* The example set that has to hold for every fragment grew from 22 to **28**
  queries, and each still prepares, binds and steps against the real v10 schema.
* **The 100k scale probe plan §8.3 owed** now exists:
  `crates/goon-core/examples/filter_scale_probe.rs`, release run logged to
  `tools/filter-scale-20261126.log`. Fixture: **100 000 items**, 10 tags each ≈
  **1 000 000** `item_tags` rows over 20 000 distinct tags, half vaulted, 70 % of
  those probed, one item in twelve untagged, one in six not knowing its extension;
  built in **13.9 s**, 104 MiB, plaintext SQLite on purpose (the plan shape is what
  is being measured, not the codec's per-page cost, so these numbers are a floor).
  Timed as the two statements stage S3 will emit — the `LIMIT 300` page and the
  paired `COUNT(*)` — p50/p95 over 21 rounds, with the matched row count printed,
  because a timing table of empty sets measures nothing.
* Slowest page: the dense tag `big_breasts` (**64 092** matches) at **197 ms p50 /
  199 ms p95**; `big_breasts -anal` **190 ms**; everything else under **80 ms**,
  several under 10 (`stored:local-only` 1 ms, `size>100mb type:image` 2 ms,
  `-size>1gb type:gif` 10 ms, a date window 0 ms).
* **The `CAST(created_at AS INTEGER)` cost, asked for by name:** `EXPLAIN QUERY
  PLAN` says `SCAN items` for `added:>=…`, `size>100mb` and `type:video`, then
  `SEARCH m USING INDEX media_hash_idx (item_id=? AND kind=?)` per item — an index
  on a TEXT stamp is useless under `CAST`, so those predicates are item-at-a-time
  scans with an index probe, and their cost tracks the **row count**, not the match
  count. A tag query is the opposite shape: `MULTI-INDEX OR` over `tags_fold_idx`
  / `tags_name_idx`, then `item_tags_tag_idx` as a covering index, then
  `SEARCH items USING INDEX sqlite_autoindex_items_1`, so it gets slower the more
  items match. At 100k rows both are comfortably under a second, so the `CAST`
  stays — it is what makes `'999999999' > '1000000000'` stop being true.
* **The paired count is the one to watch:** 86 ms for `big_breasts` and up to
  **171 ms p95** for `ratio:>2 height>800`, against a page of 197 ms and 8 ms
  respectively, because a `LIMIT 300` page can stop early on the `updated_at` order
  and a total cannot. S3's job is not to make `COUNT(*)` fast but to stop running
  it on every keystroke.
  *(Corrected in the 2026-11-26 paging-and-index entry, which measures both halves
  per query shape: "stops early" is true of the predicate that can walk
  `items_updated_idx` and false of a dense tag match, where the page (197 ms) is the
  expensive half, not the count. The bullet's conclusion survives; its reason does
  not.)*

**What the probe caught that the fixture was lying about.** Three residues
collided: the gif rule (`n % 40`) landed inside the video rule (`n % 20`), so every
animated item was a video and `type:gif` timed an empty set; the local-source rule
landed on the same residue as the `game` kind rule, so `stored:local-only` matched
nothing inside the media scope; and untagged items all landed on one site, so
`-has:tags source:ehentai` matched nothing. All three read as "0 matches" and were
only visible because the log prints the row count next to the timing. That is the
reason the count is printed, and the reason this file exists as a committed
example instead of a scratch script.

**Two findings that are stage S5's to handle, not the grammar's.**

* `ext:gif ext:mp4` — one of plan §4's worked examples — matches **0 rows by
  construction**: an item carries exactly one `extension` tag
  (`db::set_item_extension_tag`), so the conjunction can never be true. The
  grammar is right to AND them; the UI has to notice an unsatisfiable conjunction
  of same-key predicates and suggest the disjunction instead of showing an empty
  grid.
* Tags are **binary and case-sensitive** (`t.fold = ?`, so `Big_Breasts` finds
  nothing) while the title `LIKE` is not. Deliberate — a fuzzy tag match would
  invent equivalences nobody declared — but the box's placeholder and the
  "no results" row have to say so, or the difference looks like a bug.

**The backfill gap, recorded where #77 will read it.** Schema v10 seeds the
`extension` tag *type* and `set_item_extension_tag` exists, but nothing calls it,
so `ext:` and `type:video`'s extension arm find nothing for pre-v10 items today -
which also means `-type:video` currently under-excludes until B3's contrary arm and
the extension tags both exist. `EXTENSION_TAGS_SEEN_SQL` is the cheap runtime check
that says so. #77's S7 job therefore has to derive extension tags three ways, not
one: from stored `mime`, from the `sources` url suffix, and from disk paths — the
probe seeds type-4 tags for exactly that future state and leaves 1 item in 6
knowing nothing, so the "not yet backfilled" case stays measurable.

## S3 — running the plan: `db::search_items` and the four readers that must agree with it (2026-11-26)

The grammar proved what a query *means*; S3 makes it *select rows*. One new
composition point and five readers sit on it, and the point of the shape is that
the grid page, its total, the select-all list, the tag cloud and the site counts
become **one predicate seen five ways** instead of five sentences that happen to
agree. All in `crates/goon-core/src/db.rs`, still no DB handle anywhere in
`query.rs` (invariant 28).

**The one place SQL is built: `planned_where(scope, plan)` (`db.rs:813`).** It
emits ` WHERE ` + the view's own `kind` scope + ` AND (` + the plan body + `)`, and
every query-shaped read calls it. Two things that shape is deliberate about:

* the **view** decides which kinds exist and the query never does (D14). That is
  why `search_items(conn, scope, plan, limit, offset)` takes the scope as its own
  argument rather than the grammar growing a `kind:` word, and why a `status:`
  plan parsed in the games grammar and run through the media scope returns
  nothing: the scope is AND-ed in first, always. D14 stops being a UI convention
  and becomes SQL a caller cannot forget.
* `items` stays **unaliased** in every host statement, because every planned
  fragment is written against that name. An `AS i` on the grid query would break
  the plan, not the query, which is worth knowing before anyone "tidies" it.

**The five readers.** `search_items` (`db.rs:862`) returns
`SearchPage { items, total, needs_facts }` (`db.rs:838`); `count_matches`
(`db.rs:898`) is the total by itself, for callers that only want a number;
`search_item_ids` (`db.rs:909`) is every matching id in grid order with no
`LIMIT`, which is what "select all" has to mean once the grid is a query
(rulings C: plan §9's "there is no server-side *everything matching this query*"
is a description of the old code, not a decision); `top_tags_matching`
(`db.rs:930`) and `counts_by_site_matching` (`db.rs:962`) are the tag cloud and
the site counts **of the current result**, so a chip can never offer a tag or a
site the active query already excluded — the drift the whole-library rails lived on.

`total` is the whole result, never the page. `needs_facts` is
`Plan::needs_facts()` riding along on the same value, so the UI has the fact in
the same object as the count: `total = 0` **and** `needs_facts` is "not measured
yet · measure my files", not an answer (invariant 27).

**Order is `updated_at DESC, items.id`, and the `id` is not decoration.** The
fixture writes `q_big` and `q_small` with the same stamp because that is exactly
what an importer does to a batch; without the tie-break page 1 and page 2 are
independent sorts, so a paged read repeats one row and silently drops another.
`select_all_ids_are_the_whole_result_in_grid_order` walks five pages of one row
each and requires every id exactly once. The `updated_at` half is compared as
**TEXT**, with no `CAST`: correct only while every stamp the writers make
(`now_epoch_text()`) has one width, and it is what lets the page walk
`items_updated_idx` instead of sorting the table. The predicate side needs the
`CAST` for `added:`; the order side must not have one — that asymmetry is now said
out loud in the fixture doc comment and pinned in the test list.

**The scale probe stopped timing a copy of the code.** Until now
`filter_scale_probe` assembled the page and count SQL itself, so it measured
something production never ran. It now calls `db::search_items` (page **and**
paired total, the one call the grid makes) and `db::count_matches` separately,
and feeds `EXPLAIN QUERY PLAN` the string from `db::planned_where`; the hand-written
statement timer is gone, replaced by a `timed` closure that drains its result.
That rewrite also moved the conclusions, because the "grid" column used to hide
the count inside it:

| query | matches | page + total p50 / p95 | count alone p50 | page alone |
| --- | ---: | --- | ---: | ---: |
| `big_breasts` | 64 092 | 288 / 290 ms | 88 ms | 200 ms |
| `big_breasts -anal` | 29 654 | 330 / 331 ms | 137 ms | 193 ms |
| `size>100mb type:image` | 17 018 | 157 / 158 ms | 153 ms | 4 ms |
| `ratio:>2 height>800` | 6 467 | 184 / 184 ms | 174 ms | 10 ms |
| `-size>1gb type:gif` | 5 000 | 172 / 173 ms | 162 ms | 10 ms |
| `stored:local-only` | 20 000 | 92 / 92 ms | 90 ms | 2 ms |
| `added:>=2024-06-01 updated:>2023-01-15` | 7 876 | 16 / 16 ms | 15 ms | 1 ms |
| `ext:gif ext:mp4` | 0 | 24 / 25 ms | 12 ms | 12 ms |

So the earlier "everything but two queries is under 80 ms" was a page-only truth.
At 100k items the **total** is the expensive half for every fact query (153 of
157 ms, 174 of 184 ms, 90 of 92 ms) and the cheap half is the page (1 — 10 ms). That
is the number stage S5 has to design around: re-run the page on the debounce
tick, never the total per keystroke. The 0-match row is still printed with its
count, which is the honesty rule the fixture residues taught.

**Measured** (`tools/cargo-test-s3.log`, `tools/cargo-clippy-s3.log`,
`tools/filter-scale-20261126.log`):

* `cargo test --workspace` = **217 passed, 0 failed, 8 ignored** (goon-core
  **110** (was 102), desktop **101** + 8 ignored, vault 4, locator 2).
* **8 new tests** in `db::tests` against a new synthetic vault
  (`query_fixture()`, ids `q_big` / `q_small` / `q_unprobed` / `q_video` /
  `q_disk` / `q_game`, built with this module's own helpers where they reach):
  `the_page_and_the_paired_total_come_from_one_predicate`,
  `a_never_measured_item_matches_neither_a_fact_nor_its_negation`,
  `the_total_counts_the_result_and_the_page_limits_the_rows`,
  `select_all_ids_are_the_whole_result_in_grid_order`,
  `the_view_scope_is_what_keeps_kinds_apart_not_the_query`,
  `the_tag_cloud_and_the_site_counts_follow_the_query`,
  `a_query_reading_unmeasured_facts_says_so_on_the_page`,
  `the_scope_is_anded_before_the_plan_never_replaced_by_it`.
  The invariant-27 one is the reason this stage exists: `q_unprobed` has a stored
  row with every fact column NULL and is matched by **neither** `size>1gb` nor
  `-size>1gb`; `q_video` keeps `animated` NULL, because a container says nothing
  about frames and writing 0 would make `-type:gif` a lie, so that row answers
  neither `type:gif` nor `-type:gif` either.
* `cargo clippy --workspace --all-targets` = **0 warnings**; `rustfmt` clean on
  `db.rs` and the example (`cookies.rs`, `http.rs`, `ingest.rs`, `video.rs` are
  still non-clean on main, untouched here); `node tools/char-audit.js` **CLEAN**.
* Probe re-run: same fixture (**100 000 items**, ~1 000 000 `item_tags`, 104 MiB,
  built in 13.8 s), 18 queries, p50/p95 over 21 rounds, every timing printed
  beside its matched row count.

**Deliberately not replaced yet.** `list_items`, `source_stats` and
`games_needing_match` still exist and are still what the two views call, because
the rails that call them come out in S5/S6 — removing the callers and the SQL in the
same commit is how a review loses the ability to see what changed. Their three
counts were measured instead of assumed: each planned facet count costs the same
**45·90 ms** at 100k as the ones S3 now runs, so a sidebar that re-counted all three
per keystroke would cost ~200 ms per keypress for numbers that shrink to nothing
once the rails go. Nothing drifts meanwhile, because the grammar tests already
prove `stored:local-only` ≡ `local_only`, `-stored:disk` ≡ `no_local` and
`-has:tags` ≡ `no_tags` against `db::source_stats` itself.

**Docs updated in this commit.** `docs/DEVELOPMENT.md` §3 gains a
"**Running the query box**" bullet: the one-composition-point rule, the
scope-is-SQL rule, `SearchPage`, the `updated_at DESC, items.id` order and the
TEXT-stamp contract, and what is *not* replaced yet. `docs/TESTING.md` item 42 is
rewritten around the numbers above (it described the page-only probe), and item
**42** records the eight S3 predicate tests.

**For S4 (the wire).** `search_items` / `count_matches` / `search_item_ids` are
ready to wrap as commands; the `api.ts` mirror has to carry `needs_facts` across
the boundary or the front end cannot tell "0 matches" from "not measured yet".
`top_tags_matching` is the suggestion source for `filter_suggest` — it is already
result-scoped, so the suggester does not need its own filtering. The
`add_item_tag` site argument and the extension-tag writer call sites listed under
#77 stay queued for their own stage.

---

## S4 — the wire: three commands, one view word, and a suggester that counts through the same SQL (2026-11-26)

**What landed.** No new SQL shape — S3's readers are what runs — and one new column
write. S4 is the boundary: three Tauri commands, the view's **name** on the wire, a
split for reading the box while it is being typed, and a `site:` argument on
`add_item_tag`. Four files: `crates/goon-core/src/query.rs`,
`crates/goon-core/src/db.rs`, `apps/desktop/src-tauri/src/lib.rs`,
`apps/desktop/src/lib/api.ts`.

**The commands, and the one place a view can be wrong.** `planned_query(view, text)`
(`lib.rs:897`) is the only code between a wire argument and a `Plan`, and the three
commands call nothing else: `search_items(view, query, limit, offset)` →
`SearchPage` (`:913`), `search_item_ids(view, query)` → every matching id in grid
order (`:938`), `filter_suggest(view, text, limit)` → `Vec<Suggestion>` (`:954`),
registered at `:2403-2406`. `limit` defaults to **300**, which is plan §6's
"the ceiling has to become visible rather than stay silent": the page carries an
`offset`, and `total` rides along in the same object. One naming hazard for a
reviewer: `db::Suggestion` (`db.rs:1007`) is an autocomplete row, while
`db::SuggestionRow` (`db.rs:1750`) is a game *match* suggestion from an older stage.
Two things, two names; do not merge them.

**The view travels as a word.** `Scope::parse_wire` (`query.rs:75`) accepts exactly
`media` and `games` and anything else is a `ParseError` whose message names both.
A boolean, or an `Option` where `None` means "no scope", is how a frontend typo ends
up quietly searching the other library; refusing by name is invariant 10's rule
applied to the wire instead of to the database. And an error crosses as **the
sentence the user reads**: `planned_query` maps `ParseError` to its `message`,
because stage S5's job is to put that sentence inline under the box as form state
(invariant 24). The offending token stays inside `ParseError` for a frontend that
wants to underline it.

**The suggester is split where the rest of the query path is split.** `query.rs`
reads the half-typed token and touches no database (invariant 28):
`parse_suggestion` (`:538`) returns `SuggestCtx` (`:500`) — the query *without* that
token, the negated flag, the keyword, the value — and `value_completion` (`:521`)
decides what may be completed at all: `type:`, `stored:`, `source:` and `ext:` yes;
`size: length: width: height: ratio: rating: added: updated: circle: id:` no, because
the only value available would be an invented one (invariant 27). `tag:` and `circle:`
get nothing either — the bare-word path already lists the vault's tags, and asking
for an exact spelling leaves nothing to guess. `db::suggest` (`db.rs:1036`) then
counts candidates through **the same readers the query would run**
(`counts_by_site_matching` `:978` for `source:`, `top_tags_matching` `:941` for a bare
word and for `ext:`), so the number beside a row is the number pressing Enter prints.
A candidate that would leave the result **empty** is dropped — that is the dead-end
chip the old rails were known for — while a grammar row keeps `count: None`, meaning
"no honest number", never zero. The minus rides inside the token (`-has:tags`), so
clicking a row replaces the term instead of silently dropping the negation.

Two bugs the new tests caught, both worth recording:

* `keyword_of` (`query.rs:585`) first stripped one operator character with an
  `unwrap_or` fallback that restarted from the original slice, so `size:>100`
  completed as `:>100` and `type:vi` produced `":vi"`. The operator run is now
  consumed as a run (`:` and/or `>`/`<`/`=`, in either order), which is also what makes
  `size>10` and `size:>10` the same keyword: the parser and the suggester cannot
  disagree about what a token is.
* `top_tags_matching` grouped by `t.id`, which in the fixture is two chips
  (`big_breasts (1)` and `female:big_breasts (1)`) that each **deliver two rows** —
  a bare tag term matches `t.fold = ? OR t.name = ?`, so the two spellings are one
  family, which is exactly what `tag:"…"` exists to override. It now groups by
  `tt.key, t.fold`, labels the row with the family's shortest spelling, and orders
  `c DESC, length(name), name`, a real total order where `c DESC, name` over a grouped
  fold is not. That is why the line numbers in the S3 entry have drifted
  (930 → 941, 962 → 978).

**`add_item_tag` learned who spells a tag.** `tag_site_slug` (`lib.rs:1283`) trims,
lower-cases, and refuses anything outside `ingest::KNOWN_SITES` — a made-up slug would
sit in `tags.site` where `source:` can never reach it (invariants 10 and 21) — and the
write goes through `db::tag_get_or_create_site` (`db.rs:1463`) plus `link_item_tag`
(`:1526`) rather than `add_item_tag`'s site-blind path, which every importer still
uses. The desktop test is the honest version of that claim, told in both directions:
`'ehentai'` on the site-spelled row and `''` on the hand-typed one; then
`source:ehentai tag:"female:big_breasts"` matching **nothing** until the `sources`
ledger row a clip writes exists. Tag provenance is not item provenance, and a
recorded spelling must not fabricate a source (invariant 21).

**`api.ts` mirrors it** — `SearchPage` (:270), `Suggestion` (:281), `searchItems`
(:287), `searchItemIds` (:303), `filterSuggest` (:308), `addItemTag(…, site)` (:409) —
camelCase fields over snake_case wire arguments (invariant 6). `listItems` and its
`tag`/`site`/`source` arguments stay, because plan §5 removes them in the **same**
commit as the rails that call them (S5); there is never a moment where two wire
shapes are both live.

**Cost, stated honestly rather than measured twice.** The scale probe was **not**
re-run: S4 changes no plan shape and no SQL the probe times, so its numbers are the
S3 ones. What S4 does spend per keystroke-set is one facet read — the same
`counts_by_site_matching` / `top_tags_matching` shape measured at **45·90 ms** at
100k items in S3 — which is why `filter_suggest` belongs on the debounce tick next to
the page, and why each candidate pool is a `LIMIT`ed `ORDER BY count DESC` read with
the prefix filter applied in memory. That last part has a known cut, recorded here
rather than waiting to be found in the field: a bare word or `ext:` can only offer
tags inside the top-`limit` window, so a rare extension or a tag ranked 40th is not
suggested until the prefix narrows. The fix would be a prefix-filtered read through
`planned_where`, which costs more per keystroke than the window buys.

**Measured** (`tools/cargo-test-s4.log`, `tools/cargo-s4-desktop.log`,
`tools/cargo-clippy-s4.log`):

* `cargo test --workspace` = **229 passed, 0 failed, 8 ignored** (goon-core **120**
  (was 110), desktop **103** + 8 ignored (was 101), vault 4, locator 2).
* **12 new tests**: 5 in `query::tests` (the two-word view vocabulary, the mid-flight
  token split, a colon inside a tag name is not a keyword, "nothing to suggest", and
  "only values it can be honest about"); 5 in `db::tests`, against the S3
  `query_fixture()` so the candidate counts and the page counts come from one vault
  (grammar first then the vault's tags, a closed keyword is never a made-up number, a
  site completion counted through the query's own SQL, the minus surviving into the
  token, `ext:` reading the tag table the predicate reads); 2 in
  `integration_tests` (the wire's view and grammar refusals; the tag-site provenance
  identity above).
* `cargo clippy --workspace --all-targets` = **0 warnings**; `rustfmt --edition 2021
  --check` exits 0 for `query.rs` and `db.rs`, and for `lib.rs` reports **0 diff blocks
  in that file** — its 40 blocks are all in the four known non-clean siblings
  (`cookies.rs`, `http.rs`, `ingest.rs`, `video.rs`), which are left exactly as
  committed; `npm run build` clean (**135** modules); `svelte-check` **0 errors,
  0 warnings**.
* `node tools/char-audit.js` over all **seven** touched files (the eighth dropped out
  when the branch was rebased onto main, whose own `char-audit.js` rewrite took the
  allow-list change): one hit,
  `query.rs:456` **U+FF1A** — and that hit is on purpose: the line is the doc comment
  naming the fullwidth colon the grammar refuses, so it is an example of the bug, not
  the bug. Two fixes to the audit itself, because the S3 entry's "**CLEAN**" was
  **vacuous**: `char-audit.js` reads only `process.argv` file arguments, so running it
  with none prints `CLEAN` without opening anything, and `±` (the zoom buttons), `’`
  (prose) and `≡` (the predicate-identity sign S3 wrote) were missing from its
  allow-list, which buried real findings under three known-good lines in
  `TESTING.md`/`DEVELOPMENT.md`. It now reports 0 lines for six of the seven files and
  that one deliberate hit — **`U+FF1A` was deliberately not added to the allow-list**,
  since a fullwidth colon is exactly what the tool exists to find.
* Self-inflicted damage, caught before the commit: `rustfmt` follows `mod`
  declarations, so formatting `lib.rs` had also rewritten `cookies.rs`, `http.rs`,
  `ingest.rs` and `video.rs` — ~470 lines of pure reflow in files this stage never
  touches. All four are reverted to HEAD, and the trap is written down in
  `docs/TESTING.md` §1 so the next stage checks `git status --short` after formatting.

**Docs updated in this commit.** `docs/DEVELOPMENT.md` §3 gains "**The query box on
the wire**": the three commands and `planned_query`, the two-word view vocabulary,
`ParseError.message` as form state, how `db::suggest` counts through the query's own
readers and what it refuses to complete, and the tag-name-vs-item-source rule.
`docs/TESTING.md` gains item **43** (the twelve tests), loses a duplicated paragraph
item 42 picked up in S3, and §1 gains the rustfmt warning plus the note that
`char-audit.js` needs its file arguments. `tools/char-audit.js` itself gains three
allow-listed codepoints (`± ’ ≡`), documented by the comment next to them.

**For S5 (the media view).** Everything the UI needs is callable: one `searchItems`
per debounce tick — page **and** paired total in one call, 16-341 ms at 100k items, so
the tick is what protects typing and the debounce is not optional (the follow-up entry
has the split) — the suggestion rows with their counts, `searchItemIds` for select-all,
and `needs_facts` beside `total` for the "not measured yet" row. "Load more" is
`after`: the cursor `{ updatedAt, id }` of the last row on screen, taken from
`ItemSummary` fields the grid already renders — there is no page number and no offset
to keep in state (invariant 31). S5 also carries the deletions that make
this one wire shape instead of two: `list_items`, `source_stats`, the four facet rails,
and `listItems`' `tag`/`site`/`source` arguments, plus `tools/filter-ui-probe.js`.
Two facts the UI has to say out loud, both already true in the data: tags are binary
and case-sensitive while the title `LIKE` is not, and `ext:gif ext:mp4` is
unsatisfiable by construction (one `extension` tag per item).

---

## S4 follow-up — the audit's last two glyphs, and open decision 10 closed by measurement (2026-11-26)

Two pieces of work sit between S4 and S5. One closes a gate main handed this branch;
the other answers the one demand on #76 that had an argument instead of a number
attached: *is the grid paginated by row count or by a cursor?*

**The audit's last two glyphs** (commit `9753579`). Main's repo-wide
`char-audit.js` (77ba492) reported five lines in two files from this branch: `❌` ×3
and `∈` ×1 in this map's own feasibility legend — `✅` and `⚠` were already
allow-listed, so `❌` joins them with the reason stated and `∈` is element-of notation
in one state-vocabulary line — and one fullwidth colon at `query.rs:456`. That last
one is not a glyph problem: it sat inside the doc comment that *explains* the
grammar's refusal of fullwidth lookalikes, so an auditor reading the finding cannot
tell it from a PowerShell round-trip, and a gate that exits non-zero on it can never
go green. The comment names the codepoint now (`U+FF1A`) and the refusal it documents
is untouched — **still not allow-listed**, because a fullwidth colon in real text is
exactly what the tool exists to find. Bare `node tools\char-audit.js`: **115 file(s)
audited / CLEAN**, exit 0.

**The measurement.** `filter_scale_probe` grew two sections, and both are shaped to
measure the SQL production runs rather than a paraphrase of it:

* `paging` times `db::page_statement` itself (the shipping statement, cursor variant),
  against `offset_page`, the shape this stage replaced, built from the same
  `db::PAGE_COLUMNS` and `db::GRID_ORDER`. That mattered: the first version compared a
  two-column offset page against a seven-column cursor page and made the cursor look
  **60 ms slower at page 1**, which was the thumbnail `EXISTS`, not the paging. Both
  shapes now return the same seven columns, the probe asserts they return the same page
  size at every depth, and `EXPLAIN QUERY PLAN` is printed for each so the diagnosis
  sits in the log rather than being inferred from a number. Fixture: 100 000 items,
  ~1 000 000 `item_tags` rows, 20 000 tags, db 104 MiB, plaintext SQLite (a floor, not
  a locked vault's number), 21 reps, p50/p95 in ms, offset → cursor:

  | query | matches | page 1 | page 4 | last page |
  | --- | --- | --- | --- | --- |
  | `big_breasts` | 64 092 / 214 pages | 198/198 → 198/201 | 202/203 → 198/200 | 200/201 → **91/91** (page 214, 192 rows) |
  | `big_breasts -anal` | 29 654 / 99 pages | 189/190 → 188/190 | 191/192 → 188/189 | 188/190 → **136/137** (page 99, 254 rows) |
  | `-size>1gb type:gif` | 5 000 / 17 pages | 11/11 → 11/11 | 45/45 → **18/19** | 187/193 → **7/7** (page 17, 200 rows) |

  The plans explain the two shapes of the result. The tag queries end in
  `USE TEMP B-TREE FOR ORDER BY`: SQLite materialises all 64 092 matching ids and sorts
  them before `LIMIT`, so the sort dominates and the cursor only saves the walk over
  the skipped rows (0 ms at page 1, 109 ms at page 214). The fact query walks
  `items_updated_idx` and prints `USE TEMP B-TREE FOR LAST TERM OF ORDER BY`, which is
  where an offset is pure throwaway work: **180 ms to reach page 17 of a 5 000-row
  result**, 7 ms for the cursor.
* `delete shift` is the correctness half, and it is the half that decides. Four pages
  read the way the grid read them, then 20 000 of the matched rows deleted in grid
  order through the same predicate — the size and shape of #73's *Delete selected* —
  then the continuation read both ways:

  ```
  delete shift "big_breasts": 64092 matches, 20000 deleted in grid order
    (1200 of the 1200 rows on screen were among them)
      offset continuation starts at survivor #1200, so 1200 surviving rows were passed over
      cursor continuation starts at survivor #0, so 0 surviving rows were passed over
  ```

**The decision (plan §9 decision 10, closed).** The grid pages by cursor:
`search_items(view, query, limit, after)`, `after = { updatedAt, id }` — the sort key
of the last row actually on screen — and there is no `OFFSET` anywhere in the query
path. The cursor is never the slower shape at the top (198/198 against 198/201 at page
1, i.e. within noise), it is up to 180 ms cheaper at depth, and the offset shape is
simply wrong for a library where bulk actions run while a page is open: 1 200 rows
that were never shown leave the walk. "Load more" means "the next 300 after this row".
Two details that make the cursor safe rather than clever: the order is one string,
`db::GRID_ORDER`, used by the page, by `search_item_ids` and by the probe, and
`db::AFTER_CURSOR` is its cursor form (`<` on the stamp, `>` on the id inside the tie)
— a cursor that compared the pair differently would skip or repeat rows at exactly the
stamps an importer writes in one second. `updatedAt` crosses as the stored TEXT stamp,
because that is what the grid orders by; casting it would compare in one order and
sort in another.

> **This shape moved.** #90 replaced `{ updatedAt, id }` with
> `PageCursor { sort, keys, id }`, because a `sort:` term can order the grid by a column
> the tile never prints, so the backend mints the cursor instead of the view. The two
> measurements above still hold — the offset walk lost 1 200 surviving rows, and the
> cursor was no slower at page 1. DEVELOPMENT invariant 46 and `api.ts` carry the shape
> as it is now.

**What changed.** `db.rs`: `PageCursor`, `GRID_ORDER`, `PAGE_COLUMNS`, `AFTER_CURSOR`,
`page_statement`, and `search_items(…, after)` in place of `search_items(…, offset)`.
`list_items` keeps its offset and its **tie-break-less** `ORDER BY` — the same defect
in a worse form — and stage S5 deletes it. `lib.rs`/`api.ts`: the command argument and
the `PageCursor` type. Two new pins: `a_bulk_delete_cannot_make_a_paged_grid_skip_rows`
(goon-core, 5 rows, both shapes, the offset one kept as the counter-example) and
`the_page_cursor_travels_the_wire_on_the_grid_sort_key` (desktop, serde spelling plus
five rows sharing one stamp). `select_all_ids_are_the_whole_result_in_grid_order` walks
by cursor now and asserts the page past the end is empty while `total` still says 5.

**Gates.** `cargo test --workspace` = **231 passed, 0 failed, 8 ignored** (goon-core
**121**, desktop **104** + 8 ignored, vault 4, locator 2), `tools/cargo-test-s5-paging.log`;
release probe `tools/filter-scale-20261126d.log`; `cargo build -p goon-core --examples`
with no compiler warnings beyond the vendored-openssl PDB line; `rustfmt --check` 0 for
`db.rs` and the probe; `npm run build` and `svelte-check` **0/0** (`api.ts` is in this
contract); `node tools\char-audit.js` = **115 file(s) audited / CLEAN**.

**The honest budget outcome, which goes on #76 rather than staying in a log.** Plan §6
asked for the §4 worked set "under ~50 ms end-to-end" at 100k items. **The budget is
missed, and the miss is not the paging.** Same fixture, page+total p50/p95: 16/16
(`added:>=2024-06-01 updated:>2023-01-15`), 24/24 (`ext:gif ext:mp4`), 34/34
(`circle:"Red Sun" rating:>3`), 38/38 (`ext:gif`) — and 285/289 (`big_breasts`),
339/341 (`big_breasts -anal`), 227/228 (`width<400 type:image -has:thumb`), 180/181
(`ratio:>2 height>800`). Of 18 worked rows, **4 are under 50 ms**; the slowest grid
call is 341 ms. Splitting the cost: the paired count alone runs 12-171 ms, and the
`big_breasts` page by itself is 198 ms, because the plan sorts all 64 092 matching ids
in a temp B-tree before `LIMIT 300`. What follows for S5, and is now evidence rather
than a guess: the total must not be paid per keystroke — and as written `search_items`
**always** pays it, since the page and the count are one call — so the debounce tick is
what protects typing today, and a page-only read (the same `page_statement` without the
`count_matches` beside it) is one function away if S5's own measurement says it is
needed. Decision 9 (FTS5 vs `LIKE`) should be reopened on the
dense-tag-sort number rather than on a title-scan guess, and this card cannot be called
Done against the §6 budget as written — the board should either restate the budget as
"narrow predicates under 50 ms, dense tags measured and paginated" or buy the index
that removes the sort.
 **2026-12-14: the board chose the restatement, and it is written into plan §6 as four
 clauses** — every positive predicate shape under 50 ms at 100 k items; a negated
 *measured* fact stated at its measured ~250 ms instead of folded into the number; the
 count never paid per keystroke; and every one of these figures marked as a
 plaintext-SQLite floor rather than an app latency. The index that removes the dense-tag
 sort was **not** bought (S4 measured it taking its reachable plan 3 ms → 2 ms while
 leaving `big_breasts` at 196 ms). Posted on #76 as `#issuecomment-7683766893`, and
 `76-plan.md`'s Decision-13 close no longer claims a shape that S7 measured at 247 ms.

## 2026-11-26 — S3/S4 follow-up: what a page costs, measured four ways

**Why.** The review accepted the cursor and asked for the 196 ms dense-tag page to be
explained before the UI built on top of it. Three hypotheses were on the table — buy an
index on the grid’s sort key, switch the cursor to a row-value comparison, stop paying the
count per keystroke — and one sentence in the S3 entry needed correcting. All four are now
answered with numbers in `tools/filter-scale-20261126h.log` (100k items, 21 reps,
p50/p95, plaintext SQLite, so a floor), and TESTING item 46 carries the tables.

**What landed.**

* `db::page_items` and `search_items(…, with_count)`: the page and the total are one call
  or two, chosen by the caller. The count is a second statement over the whole result, and
  measured against the page it is the expensive half for every fact query (page 3 ms /
  count 151 ms for `size>100mb type:image`), so it is what a keystroke skips.
  `SearchPage.total` became `Option<i64>` — uncounted crosses as `null`, never as `0`,
  pinned on the wire as well as in the library.
* Two checks that can fail, as the review asked: the row-value cursor dropping a row of a
  same-second batch, and the stamp-width assumption (`the_stamp_is_one_width_…` shows both
  the agreement on one-width data and the disagreement on mixed widths). DEVELOPMENT gains
  invariant 32 for the second, plus the row-value warning beside the cursor bullet.
* Four probe sections, printing plan and row count beside every timing: `index options`,
  `both halves DESC`, `tag predicate shape`, and a cardinality ladder for the crossover
  (synthetic alias tags, created and dropped inside the section).

**The outcomes.** The composite index: not bought — it fixes the plan it can reach (3 ms →
2 ms, `OR` cursor → two seeks) and leaves `big_breasts` at 196 ms. The row-value cursor:
seeks, and is wrong for a mixed-direction order; the correct version wins nothing
(89/94 ms against the shipping cursor’s 90/91 ms); and the probe cannot even see the
tie — its 100k fixture stamps every row with a different second, so all three page reads
report "matches" there, which is why the fixture test rather than the probe is the pin.
64 092-row id list; the row-first probe over the same indexes pages those rows in 1 ms,
and tag-first is 100-140 ms better at the other end of the range (0 ms vs ~100 ms at 157
matches), which makes the choice a per-token one — plan open decision 13, with the
crossover measured at about a fifth of the library and the deciding query at 0-1 ms.

**Correction to the record.** The S3 entry’s claim that a `LIMIT 300` page "can stop early
on the `updated_at` order and costs 1-10 ms" is true only of predicates that walk
`items_updated_idx`. A dense tag match cannot stop early at all: SQLite collects and sorts
every matching id in a temporary B-tree before the limit, which is why its page (196 ms) is
the expensive half rather than its count (86 ms). The S3 bullet now carries the correction
inline, and `db::search_items` says the same thing where a caller would read it.

**UI consequence to carry into S5 and S6.** Keyset paging means there is no page number to
jump to: the honest controls are *load more* (cursor of the last visible row) and *back to
start*. A "page 4" button would have to re-scan to know where page 4 starts, which is the
cost this stage just measured. The games view and #73 inherit that shape rather than
reinventing offsets.

**Gates.** `cargo test --workspace` = **235 passed, 0 failed, 8 ignored** (goon-core **124**
was 123, desktop **105** + 8 ignored was 104, vault 4, locator 2) in
`tools/cargo-test-s5-count.log`; `cargo clippy --workspace --all-targets` 0 findings
(`tools/cargo-clippy-s5-count.log`); `rustfmt --check` clean on the two Rust files touched,
with the four hand-formatted siblings restored.

---

## Branch rewrite — fixture URLs that could not be proved synthetic (2026-11-27)

**What was found.** The review’s leak scan flagged a gallery URL in stage S4’s test
data: an e-hentai gallery link with a six-digit id in `src-tauri/src/lib.rs`
(`1ca918f`, `sources` fixture). It was typed as a fixture in a stage that only ever
opened in-memory SQLite, and that id appears nowhere on `main` — but "typed as a
fixture" is not proof, and a well-formed gallery link is exactly what the audit has to
refuse, because it is indistinguishable from a link out of a real library. The rule is
that a fixture must be **self-evidently** fake.

A second one, mine rather than the reviewer’s, is the same shape: a gelbooru CDN link
in `crates/goon-core/src/db.rs` (`d3f59c4`). Its filename and post id are the
repo’s long-standing synthetic tokens — the same filename is on `main` in the 4cdn
ingest fixtures — but the path shape makes it a plausible clip link, so it went too.

**What was done.** `git rebase -i d140602` with `edit` on `d3f59c4` and `1ca918f`, one
line changed in each, then `git push --force-with-lease`. Old tip `b0a6cfc`; rewritten
range `5a4402c`…`341d556`, which is the parent of this entry. `git diff b0a6cfc
341d556` is exactly two lines, and `git grep` over every tree in `origin/main..HEAD`
(12 trees) finds no trace of either string. `main` was not touched and nothing merged
was rewritten. The replacements are `…/g/9999999/0123456789abcdef/` and
`…/images/00/00000000000000000000000000000000.jpg?9999999`; no assertion referenced
either value, so the suites move unchanged (235 passed / 0 failed / 8 ignored).

**The guard.** `tools/fixture-url-audit.js` (TESTING item 47, DEVELOPMENT invariant 33) *(tool deleted 2026-11-27 at review; DEVELOPMENT §4 item 30's test is the check)*
audits the added lines of a branch range and prints its coverage. It exits 1 on the
history it was written for — 2 violations, naming both commits — and 0 on the rewritten
branch, so the check is known to be able to fail. Honest limit, recorded because it is
the interesting part: force-pushing removes the ref, not the object. The old tip may
stay reachable on the host until garbage-collected, so the string is treated as
disclosed and reported to the board, not as retracted.

---

## S3 follow-up — decision 13 closed: the predicate shape is chosen per tag token (2026-11-27)

**What was open.** S3 measured that `items.id IN (SELECT …)` from the tag side is the cheap
shape for a token a handful of items carry (0 ms at 6 postings) and the expensive one for a
token many carry (196 ms at 64 092 matches, because the id list is gathered and sorted in a
temporary B-tree before `LIMIT` can stop), while the row-side `EXISTS` probe is the mirror
image. S3 shipped the semi-join for everything, so the dense tag — the common case in this
library — was the slow case. Decision 13 asked which shape to pick, on what evidence, and
where the line sits.

**`PRAGMA analyze` was tried first and rejected.** One ladder tag at eight cardinalities
(1 to 40 000 postings), each rung measured with statistics absent, stale (taken **before**
the postings existed, which is what a vault looks like right after an import) and fresh. The
planner chose the **same** plan at the **same** speed in all three states at every rung — 1
posting 0 ms as a semi-join against 101 ms as a probe; 20 000 postings 44-46 against 76-78;
40 000 90 against 41-42 — while `ANALYZE` itself cost **366-405 ms per run** and left
`sqlite_stat1` at the same 15 rows. Those timings are floors: the probe reads plaintext
SQLite, so on a SQLCipher vault every page `ANALYZE` walks pays the codec on top, for a plan
the planner did not change even once.

**What ships instead.** `Query::plan_with(&dyn Postings)` asks two cheap questions per tag
term — items carrying the token, and the library's row count — and chooses the shape per
token at `query::PROBE_MIN_RATIO` (`db::VaultStats` answers them, memoised per plan;
`Query::plan()` is `plan_with(&())`, so a caller with no connection keeps the old shape and
a failed estimate costs a slower query rather than the search). The count is
`COUNT(DISTINCT it.item_id)` taken the way the predicate matches the token: raw postings
report 79 407 where **60 164 items** carry `big_breasts`, a 32 % over-count that would go
straight into the threshold. Counting **inside the view** instead — the exactly-right
question — costs 80-93 ms, the price of the page the estimate exists to make cheap, so it
does not run; the affordable form is 2 ms for the denominator, 0 ms for a rare token and
9-30 ms for a token 42-60 k items carry, so it scales with the postings, which is the shape
of cost that makes the question worth asking.

**Where the line is.** The crossover ladder brackets it between **20 %** of the library
(16 018 of 80 000 items: semi-join 44 ms, probe 73 ms) and **30 %** (24 004 items: 66 ms
against 55 ms). The constant is a quarter, kept as integer arithmetic (`p * 4 >= v`): a
wrong guess near the line costs tens of milliseconds and cannot change which rows match, and
the bracket is as tight as a fixture whose ladder steps are postings can make it.

**Negation is not symmetrical.** A negated tag term always takes the row-side probe,
whatever its own count says: `-big_breasts` is 34 ms as an anti-join against **1 ms** as
`NOT EXISTS`, and 30 ms against 0 ms inside an AND. That is what keeps the rarest
*positive* term the thing the planner keys on, and it is why typing order stopped mattering:
`fixture_tag_09835 big_breasts` and `big_breasts fixture_tag_09835` both come back at 0 ms,
against 30 ms and 62 ms when both terms are semi-joins.

**The shipping path, measured** — `query::parse` → `Query::plan_with` → `db::page_items`,
100 000 items, 80 000 library rows, a 300-row page, 21 reps, p50/p95, plaintext SQLite,
`tools/filter-scale-20261127k.log`:

| query | as the code shapes it | forced into the semi-join |
| --- | --- | --- |
| `big_breasts` | **15 ms** | 148 ms |
| `big_breasts anal` | **17 ms** | 149 ms |
| `big_breasts -anal` | **17 ms** | 164 ms |
| `-big_breasts` | 1 ms | 1 ms |
| `fixture_tag_09835 big_breasts` | **0 ms** | 30 ms |
| `big_breasts fixture_tag_09835` | **0 ms** | 62 ms |

Every row prints the plan's own note (`big_breasts: 60164 of 80000 items -> row probe`), the
whole `EXPLAIN QUERY PLAN`, and `same rows as the semi-join page: yes` — the claim the whole
rule rests on, checked rather than asserted. The note is `Plan::shapes`; S5's query
diagnostic prints it in the UI, so "the plan changed" is something a log says rather than
something a timing hints at.

**Pins.** `query::tests::the_shape_rule_is_the_measured_crossover_and_negation_overrides_it`
(the arithmetic, unknown statistics, an empty library);
`db::tests::both_tag_shapes_answer_the_same_rows` (same ids, same order, same paired total
from either shape); `db::tests::the_shape_rule_reads_the_counts_and_negation_overrides_them`
(the dense token probed, the rare one still a semi-join, a negated token never an anti-join,
and the note text itself). `ext:` is deliberately still a semi-join: decision 13 measured
tag terms, and guessing for a predicate that was never measured is how a "performance"
change ends up slower.

**Fixture hygiene, finished off.** `the_placeholder_fixture_urls_are_still_the_shapes_they_
stand_in_for` (`src-tauri/src/lib.rs`) feeds both rewritten fixture URLs through
`ingest::classify` and asserts the gallery one still parses as an e-hentai **gallery** with
gid `9999999` and the other as **DirectMedia** on the booru CDN with post id `9999999` — the
cheap way to obey the fake-fixture rule badly is to swap in a string that no longer parses.
The ownership ruling that came with the review is now written down (TESTING item 47,
DEVELOPMENT invariant 33): a branch fixes the fixture lines it added, `main`'s pre-existing
content URLs are the board's forward-only cleanup in one commit, and a leaked string gets a
history rewrite only when the board orders one.

**Docs.** DEVELOPMENT **invariant 34**; TESTING item **48** (new) and item **47**
(extended); plan §6's performance line and §9 decision 13, closed with the table above.

**Gates.** `cargo test --workspace` **239 passed / 0 failed / 8 ignored**
(`tools/cargo-test-76-d13.log`); `cargo clippy --workspace --all-targets` after
`cargo clean -p goon-core -p goonflow-desktop` (log proves the re-check) 0 findings
(`tools/cargo-clippy-76-d13.log`); `rustfmt` on the four Rust files touched, with the four
hand-formatted siblings restored; `node tools\char-audit.js` CLEAN over the seven files
touched; `node tools\fixture-url-audit.js --range origin/main...HEAD` 0 violations. *(tool deleted 2026-11-27 at review; DEVELOPMENT §4 item 30's test is the check)*

**Carried into S5.** The query diagnostic in the UI prints `Plan::shapes`, so a user
reporting "the grid is slow" also reports which shape ran; the count question the rule asks
is the same one the *suggest* pool already pays (148 ms → 15 ms for a base query holding a
dense tag), which is what keeps the query box responsive while typing.

---

## Merge — main's hygiene pass took the numbers this branch was using (2026-11-27)

`034545e fix(repo-hygiene): no committed url may name a real item, and the suite enforces
it` landed on `main` while decision 13 was in flight: 33 content urls replaced by
placeholders, the live probes now read their targets from `GOON_PROBE_*`, and the guard
ships as a test (`crates/goon-core/src/audit.rs`:
`fixture_urls_in_the_repo_are_never_real`, fed real-shaped urls by
`the_audit_refuses_a_real_shaped_url`). **Merged rather than rebased**, on purpose: 13
replayed commits would have met the same two numbering conflicts 13 times, and a merge
leaves the hashes the board already looked at where they are.

**The collision.** Both sides added an item 39 to TESTING §3 and an invariant 30 to
DEVELOPMENT §4 — the hygiene rule, from each direction. `main` owns both numbers, so this
branch's TESTING items 39..47 are now **40..48** and its invariants 30..33 are now
**31..34**, headings and every cross-reference moved together (docs, Rust doc comments,
`api.ts`), and main's item 39 moved back into its numbered place instead of sitting after
item 48 where the merge put it.

**Two guards, one rule, said once.** `main`'s audit reads every tracked file at release
time; `tools/fixture-url-audit.js` reads the added lines of a branch range at review time. *(tool deleted 2026-11-27 at review; DEVELOPMENT §4 item 30's test is the check)*
DEVELOPMENT invariant 33 now states only the second half (fake identifiers must stay
parseable, the guard runs on the diff, a branch owns its own lines) and points at §4 item
30 for the principle, because an invariant that restates the one above it is the start of
two rules that drift apart.

**Code effect: none.** The hygiene pass rewrote fixture urls in `http.rs`, `ingest.rs`,
`video.rs`, `bookmarks.rs`, `audit.rs`, `db.rs` and the docs; this branch's placeholders
(`…/g/9999999/0123456789abcdef/`, `…/images/00/0000…0.jpg?9999999`) pass `main`'s audit
unchanged, which is what placeholder-shaped means. `cargo test --workspace` = **242 passed
/ 0 failed / 8 ignored** (`tools/cargo-test-76-merge.log`) with main's two audit tests
among them; `node tools\fixture-url-audit.js --range origin/main..HEAD` = 0 violations *(tool deleted 2026-11-27 at review; DEVELOPMENT §4 item 30's test is the check)*
(15 commits, 13 016 added lines, 5 site urls read, the merge itself adding nothing because
its conflict resolution kept `main`'s line).

## S5 — the media query box: four rails die, one box learns to count (2026-11-27)

Plan §5 for the **media** view only. Games, the facts jobs, and the wire deletions that
would strand the games rails are S6 and S7.

### What the view is now

`MediaView.svelte` keeps one piece of filter state: the text in the box.

- The box teaches the grammar in its placeholder (`type:video source:ehentai
  big_breasts -anal`) and is what the chip row is *derived from*: a chip click deletes a
  term from the text, a preset click writes one in, an autocomplete row appends one.
  Nothing else holds a predicate (invariant 35).
- The four facet rails and their badges are gone, with every media call to `listItems`
  and `sourceStats` and the tag-list fetch that fed the Tagged rail. The sidebar is
  *Everything*, *Possible dupes*, *Vault* — plan §5 keeps exactly those.
- Counts: the header line is `N matches · M in the library`, where `M` is the kind count
  the old *Everything* rail wore and `N` is `SearchPage.total`. While the user is typing
  there is no `N`: the line reads `… matches` and the paging hint says "(press Enter for
  the total)" (invariant 36).
- Three preset chips, each writing grammar: `no tags` → `-has:tags`, `local only` →
  `stored:local-only`, `no local file` → `-stored:disk`.
- A `details` block prints `Plan::shapes`: `big_breasts: 2 of 3 items -> row probe`.
  Decision 13's fourth condition, so a shape change is readable in the page instead of
  inferred from a timing that moved.
- Paging is the cursor the wire already had: *Load more* (the next page starts after the
  last row on screen), *Back to start*, `showing X of Y`. No page numbers anywhere
  (invariant 31).
- `needs_facts` renders a *Not measured yet* panel with a **disabled** *Measure my
  files* button: that job is S7, and an enabled button that does nothing is worse than
  none.
- `ext:gif ext:mp4` is caught client-side — an item carries exactly one `extension` tag,
  so the conjunction is empty *by construction* and says so beside the box rather than
  rendering as "searched, found nothing".

### Wire

`db::SearchPage` gained `shapes` and `api.ts` mirrors it; lib.rs has a command-level test
for it, `the_page_carries_each_tag_terms_chosen_shape_printed` (the note is printed for
the token the planner shaped, and the page still answers the same rows). `list_items` and
`source_stats` are annotated *legacy, deleted in S6* in both `lib.rs` and `api.ts`.

### Measured

- `cargo test --workspace` **243 passed, 0 failed, 8 ignored** (was 242; +1 for the
  shapes wire test) — `tools/cargo-test-s5-ui.log`.
- `cargo clean -p goon-core -p goonflow-desktop` (**Removed 1 624 files, 5.5GiB**) and
  then `cargo clippy --workspace --all-targets`: the log *is* the re-check (`Checking
  goon-core …`, `Compiling goonflow-desktop …`, `Finished`, no `warning:` line, exit 0) —
  `tools/cargo-clippy-s5-ui.log`.
- `npx svelte-check --tsconfig ./tsconfig.json --output human` — **`svelte-check found 0
  errors and 0 warnings`** (`tools/svelte-check-s5-ui.log`); `npm run build` clean (136
  modules, `dist/assets/index-*.js` 168.48 kB, `tools/npm-build-s5-ui.log`).
- `cargo build -p goonflow-desktop` → `target/debug/GoonFlow.exe` (25.80 s), so the probe
  measures this tree and not last week's markup. That build log carries the usual
  environment noise (`LNK4099` about `ossl_static.pdb`: a missing debug symbol file for
  the static OpenSSL), which is not a source warning.
- `node tools/char-audit.js` over every touched file plus the probe — **`9 file(s)
  audited` / `CLEAN`**.

### The probe: `tools/filter-ui-probe.js`

A live session, not a DOM unit test. It copies the tree's own **debug** exe into
`%TEMP%\goon-filter-probe`, starts it with a DevTools port, and drives the real page
through `window.__TAURI_INTERNALS__.invoke` + `Runtime.evaluate`, the route
`viewer-layout-probe.js` already uses. It refuses to run unless the scratch folder is
exactly `%TEMP%\goon-filter-probe`, and refuses again after unlocking if
`app_status.vaultRoot` is not that folder — a probe that can open the operator's real
library is not a probe (invariant 29). It also refuses an exe older than any file under
`apps/desktop/src` or `dist`, because the frontend is baked into the binary.

The fixtures come from the app's own commands: `create_vault`; three
`import_image_files` calls, one folder each, because that command makes **one item per
call** (the first run of the probe measured one tile for three images and had to be told
so); `add_item_tag` for `big_breasts` and `anal`, the latter with `site: ehentai` so tag
provenance is real too; and 300 stub `import_video_files` paths to push the library past
the view's 300-row page.

**13 cases / 16 recorded states, `VERDICT: all cases OK`, exit 0**, exact strings in
`tools/filter-ui-probe.log` — the console codepage mangles the em dashes, so the log is
the citation. What each case claims:

1. `big_breasts` typed, no Enter: `… matches · 3 in the library` over 2 tiles, hint
   "(press Enter for the total)". No stale number, no spinner, no zero.
2. Enter: `2 matches · 3 in the library`, and the shape note is printed.
3. `type:banana`: the parser's sentence inline, identical 1.5 s later (it is state), grid
   empty, no toast (invariant 24).
4. `ext:gif ext:mp4`: the conflict line names the reason and the empty state repeats it,
   **without** the *Not measured yet* row.
5. `has:`: `has:thumb` / `has:tags` offered, plus the parse error for the bare key.
6–7. `big_breasts -anal`, then a click on the `big_breasts` chip: the box holds `-anal`,
   the chips hold `-anal`, Enter answers `2 matches`. The text is the source of truth.
8. the `no tags` preset: `-has:tags` in the box, the chip shows active, `1 match`.
9. `length>30s`: the *Not measured yet* panel, a disabled *Measure my files*, and the
   count line reads `not measured yet · 3 in the library` (invariant 27).
10. `source:ehentai`: the plain "Nothing matches" state, so an empty result and an
    unmeasured fact stay two different sentences.
11–13. 300-item paging: page 1 `showing 300 of 303` with *Load more* enabled; page 2
    `showing 303 of 303` with the count line still `303 matches`; *Back to start* brings
    the 300-row first page back. Nothing is labelled like a page number.
14. `source:local` → 300 matches, `-source:local` → 3: provenance is reachable from the
    box.
15. the sidebar: *Possible dupes* opens ("No duplicates found."), and the *Vault* section
    names the throwaway path.

### What the probe caught (all four fixed in this stage)

1. **An append wiped a total the commit had already paid for.** *Load more* re-ran the
   page with `withCount: false`; `runQuery` copied `page.total` (which is `null` then)
   over the known number, so the header fell from `303 matches` to `… matches` with
   "(press Enter for the total)". A page never changes the query, so it may not touch the
   number: only a query change clears it.
2. **A query that is impossible by construction also claimed "not measured yet".**
   `ext:gif ext:mp4` sets `needs_facts`, so both empty states rendered at once. An
   unprobed fact and an unsatisfiable conjunction are different sentences; the conflict
   now wins and the facts panel stands down.
3. **`Load more` offered a page the known total says does not exist.** With 300 rows on
   screen and `total = 300` the button was enabled; it is now disabled whenever the loaded
   count has caught a known total, and stays optimistic only for an uncounted keystroke
   page.
4. **A negated candidate's count read like a result count.** `filter_suggest` measures
   candidates against the query *without* the token being typed, so `-source:local 300`
   sat beside a grid of 3. The number was right and the label was not: a negated row now
   reads "300 items carry this, and those are the rows that leave the grid".

### One fact the probe found about the importers

`import_image_files` stores bytes in `media` and writes **no `sources` row**;
`import_video_files` writes a `local` source and no bytes. So `source:local` answers the
videos (300) while `-source:local` answers the pictures (3), and `stored:disk` is the
term that describes the disk imports. No rail ever showed this; it surfaces only once one
grammar can ask the question both ways. Worth remembering for S7 (the facts job has to
walk `media` rows *and* `sources` rows) and for #40's queues, which are `stored:`-based
for exactly this reason.

### Deviation from plan §5, and why

§5 has the old `listItems(tag/site/source)` arguments and the `list_items` /
`source_stats` wire dying "in the same commit" as the rails. **S5 deleted the media half
only**: the rails, the badges, the media callers and the facet-count fetches. The
commands, the `listItems` arguments and `SourceStats` stay, annotated *legacy, deleted in
S6*, because the **games** view still reads its grid and its queue badges through them.
Deleting them in S5 would have left the games rails rendering but inert — a facet that
silently stops filtering is the drift this card exists to end. S6 swaps GamesView
(`searchItems("games")`, `status:` in SQL) and deletes all of it in one commit, so no
view is ever left filtering on nothing.

### Carry-over for S6 and S7

- The `needs_facts` panel and its disabled button are pinned **only** by this probe (no
  Rust test renders UI), so the probe has to stay in the loop when the facts job lands.
- `ext:` is pinned client-side as a conflict only. `db::set_item_extension_tag` still has
  **no production caller**, and `add_item_tag` cannot mint an `extension` tag, so a vault
  built through the app has no extension tags yet: that is S7's backfill, and the live
  `ext:` filter is untested until then — S7 owes the caller plus a test that a real
  import grows an `ext:` row.
- There is no `add_source` command, so the probe reaches provenance through the two
  importers. A live `source:ehentai` case would need a network clip, which no probe here
  does; the SQL half is pinned by the S3 source-state tests.
- Docs: TESTING item **49** (new) plus the §2 live-suite row and the vault-guard safety
  bullet; DEVELOPMENT invariants **35** (the box is the only filter state a view has) and
  **36** (a number on the grid belongs to the query on screen); plan §5 (the deviation),
  §7 (S5 closed) and §8 item 4 (the probe, built).


## S5 review — one rule, one check; evidence you can read; and a wrong rustfmt edition (2026-11-27)

The review accepted S5 (rails gone, deferred wire deletions approved as argued) and named
three fixes. All three are in this commit, and the third one was my mistake.

### 1. `tools/fixture-url-audit.js` deleted: a rule gets one check

The tool re-implemented DEVELOPMENT §4 item 30 (no committed url may name a real item) on
a branch's added lines. On this branch's own diff it reported six findings, every one a
placeholder url that item 30 itself blesses, plus a hit on the word *cookie* inside
`apps/desktop/src-tauri/src/cookies.rs`. The guard that ships — and runs inside every
`cargo test` — reads the same strings and says 0, and it prints what it read:

```
fixture audit: 114 tracked text files, 73 content-shaped urls, 0 not obviously fake
```

(Measured today, after the deletion: 114, not the 115 the reviewer read, because the scanner
was itself one of the tracked text files. That is the whole argument for having one check:
two implementations of one rule drift, and the drifting one is usually the one someone runs
by hand at review time, where it can be skipped, argued with, or — as here — simply wrong.)

- TESTING item **47** and DEVELOPMENT invariant **33** now keep only the part that is
  genuinely extra: *a fake identifier has to stay the shape it stands in for*, pinned by
  `the_placeholder_fixture_urls_are_still_the_shapes_they_stand_in_for` against
  `ingest::classify` (the gallery fixture is still a gallery, the CDN fixture still a file
  link). Both point at item 30 for the rule and neither restates it.
- TESTING §1 gained the guard as a named gate line, because the review asked for the coverage
  line to be quotable: `cmd /c "cargo test -p goon-core audit -- --nocapture"`.
- The four mentions of the deleted tool in this file stay (progress is the record) and each
  one now says the tool is gone, so nobody runs a dead command. The house-rule paragraph in
  DEVELOPMENT §7 and the one in TESTING §4 lost the sentence describing it.

### 2. The probe now writes tracked evidence that has to reproduce

Every log this card has cited is unreadable on another machine: `.gitignore` covers `*.log`
and `tools/*.log`. So the probe renders its recorded states into
**`docs/probes/filter-ui-probe.md`** (tracked, 312 lines, 13 383 bytes) and every later run
compares itself against that file, exiting 2 with a printed line diff if the app renders
anything else. Rewriting it takes `--write-report`, so evidence cannot drift by silence.

What is left out on purpose: absolute paths (scrubbed to `<scratch>`, `<vault>`, `<repo>`),
ports, pids, timestamps, and the **pixel positions** the layout check measures — its booleans
(chips above grid, same column, parent is flex/column) are in, the numbers are not, because
window size and DPI differ between machines and a file that cannot be reproduced on another
machine cannot be reviewed there. The console log still holds the raw snapshots for the box
that ran it.

Measured both ways, 2026-11-27:

```
probe run 1 (--write-report): exit 0  report written: docs/probes/filter-ui-probe.md (312 lines, 13383 bytes)
probe run 2 (plain):          exit 0  report reproduces docs/probes/filter-ui-probe.md byte for byte (312 lines, 13383 bytes)
both: VERDICT: all cases OK
```

### 3. rustfmt: the workspace is edition 2021, and my earlier runs said 2024

`Cargo.toml:12` is `edition = "2021"` and there is no `rustfmt.toml`, so
`--edition 2024` was never this tree’s style. Measured per file at
`rustfmt --edition 2021 --config skip_children=true`:

| file | on `origin/main` | on this branch, before | after |
| --- | --- | --- | --- |
| `crates/goon-core/src/db.rs` | clean (0 hunks) | 1 hunk at 1073, all of it the S5 `shapes` wire | clean, 6 lines became 1 |
| `apps/desktop/src-tauri/src/lib.rs` | 1 hunk, its 1100-1103 (`store_source_image`’s `ok_or` chain) | 1 hunk at 2844, all of it the S5 shapes test | clean, 6 lines became 1 |

Main’s hunk is not left dirty by choice and not fixed by me either: this branch already
carries the 2021-canonical shape at that spot. `git blame` gives `1c5d088` (this card’s S4
commit) for those lines, and `git merge-base --is-ancestor 1c5d088 origin/main` exits 1, so
the shape is ours, not main’s. Which means the S4 run at 2024 reformatted a region S4 had
no business touching. It happens to be the shape 2021 wants, so nothing is dirty today — but
the habit was wrong, and it is worth saying so rather than reporting a clean check.

Sibling check: the run is one file at a time with `skip_children=true`, and `git status
--short` after it lists only those two Rust files plus the docs — `cookies.rs`, `http.rs`,
`ingest.rs`, `video.rs` did not move, and no `git checkout --` rescue was needed.

Carry-over: DEVELOPMENT §7 cites `list_items`'s `#[allow(...)]` as the worked example of a
deliberate warning. S6 deletes `list_items`, so that sentence has to name a real surviving
example in the same commit.

### Gates, as measured on this tree (all from the worktree; the frontend ones from
`apps/desktop`, which is where their `tsconfig.json` is)

- `cargo test --workspace` exit 0: **243 passed / 0 failed / 8 ignored** (130 goon-core,
  2 locator, 4 vault, 107 desktop with 8 ignored).
- `cargo test -p goon-core audit -- --nocapture` exit 0: 3 passed, coverage line quoted
  above.
- `cargo clean -p goon-core -p goonflow-desktop` (*Removed 3 024 files, 6.1 GiB*) then
  `cargo clippy --workspace --all-targets` exit 0; the log contains `Checking goon-core`,
  `Compiling goonflow-desktop`, `Finished`, and **0 lines beginning `warning:`**.
- `npm run build` exit 0: 136 modules transformed, `dist/assets/index-DDUJL-06.js`
  168.48 kB, `index-Cf-hgYy_.css` 17.22 kB, built in 1.15 s.
- `npx svelte-check --tsconfig ./tsconfig.json --output human`: **0 errors, 0 warnings**.
- `cargo build -p goonflow-desktop` exit 0 (8 m 32 s) so the probe measures this tree. Its
  log holds one warning and it is the linker’s `LNK4099 … ossl_static.pdb` noise off the
  static OpenSSL, not a source warning.
- `node tools/char-audit.js` over the eight files this entry touches (both Rust files, four
  docs, the probe and its then-untracked report): **8 file(s) audited / CLEAN**.

Numbering after this commit: DEVELOPMENT invariants run to **36** and TESTING items to
**49**, no duplicates, nothing renumbered — `main`’s items 30 and 39 were not touched, and
this stage added no new invariant or item.


## S6 — the games grid, and the last second copy of the predicate goes (2026-11-27)

### What the stage was

plan §5 and §7 item 6: GamesView reads its grid through `searchItems("games", …)` with the
paging and count discipline S5 grew, `status:` is a SQL predicate instead of a sidebar
rail, and the reads that served those rails die **in the same commit** that makes them
unreachable. Gone: `db::list_items`, `db::source_stats`, `db::counts_by_status`,
`SourceStats`, `ListQuery`, the `list_items`, `source_stats` and `vault_stats` commands,
`api.ts` and its `listItems` with the `tag`/`site`/`source` facet arguments, `getStats` and
`sourceStats`; and in the view the `filter`, `tagFilter`, `sourceFilter` and `filtered`
states, the stage rail, the sources-queue rail and the tag cloud. Kept, as plan §5 says:
*Possible dupes*, *Updates*, *Online matches* and its attach path, the *Vault* section, and
`site_stats` / `db::counts_by_site` (the Sources panel asks that question and it is not a
facet of any grid). `db::top_tags` is under "left deliberately".

### The count question plan §5 left open, answered with something that is not a badge

The five pipeline badges and the three #40 queue badges had to go somewhere. The first
attempt gave them a command — `status_stats(view, query)` over `db::status_counts_matching`, one
statement per committed query, the same shape as the paired total — and it was wrong before it
was written: plan §5 puts a per-facet count **inside an autocomplete row and nowhere else**,
and a wire carrying those five numbers is a facet badge under another name that no view
would ever have to call. It was deleted. The numbers live in the rows: `db::suggest` answers
`status:` with the five stages counted over the query minus the token being typed
(`db::status_counts_matching`, reusing `planned_where`, so it is the grid's own predicate rather
than a paraphrase of it) and re-emits an empty stage as `0`. There is no stage-count or
facet-count command on the wire, which is now DEVELOPMENT §4 item 37.

### The equivalence pin, and the row neither design could name

Deleting a read path makes its own regression test unspeakable: `status:seen` cannot be
compared against `list_items` once `list_items` does not exist, and re-implementing it to keep
the test happy is the second live copy this card exists to remove. So the rails' SQL is kept
**frozen and test-only** — `db::legacy_grid_rows`, `db::legacy_ids`, both `#[cfg(test)]`, placed above
`mod tests` so `query::tests` can reach them too. Against that,
`status_terms_answer_what_the_old_client_filter_answered` replays the old client-side
`filtered` hack (fetch the grid, then compare `items.status` in the caller) over one row per
stage, two rows in `wishlist`, and a seventh row whose status is `retired` — a value the schema
does not forbid and the old sidebar had no button for. Measured: each of the five `status:`
terms selects exactly the rows its rail selected; no term selects `retired`, because the
parser refuses the word; the unfiltered grid holds all seven in both designs; and the five
stage counts sum to 6 of 7, so a stage value nobody named is not silently folded into one of
the five. The old behaviour, written down rather than quietly improved.

### GamesView as built

One box, and the chips, presets and autocomplete rows edit its text (the four parallel filter
states are gone, invariant 35). Three presets for the #40 queues: *no tags* — `-has:tags`, *local
only* — `stored:local-only`, *no local file* — `-stored:disk`. Paging is the S5 shape: 300 rows by
cursor, *Load more* disabled once a known total is loaded, *Back to start* rather than page
numbers (invariants 31, 36), `… matches` while typing and `N matches · M in the library` on
commit, the unsatisfiable-conjunction sentence (`status:seen status:played` cannot both be
true) and the *not measured yet* empty for a `needs_facts` zero. The query bar's CSS block
moved out of `MediaView.svelte`'s `<style>` into `app.css` instead of being copied: two views render
the same rows now, and two copies of one block is how two grids start to look different
without anyone deciding that. (The CSS asset went 17.22 kB → 16.93 kB: the games view lost its
rails and pays for the box out of what the rails cost. The JS asset went the other way,
168.48 kB → 173.74 kB, which is the suggester, the paging and the chip editing, and it is worth
saying so rather than quoting only the number that went down.)

### Live evidence, because a unit pin cannot see a rendered row

plan §7 asked for the games grid to get the live check S5 got, so `tools/filter-ui-probe.js`
drives the Games tab in the same session and vault: three game folders in the RenPy shape the
round-trip test uses, through `import_game_folder`, moved by `update_item` onto three stages
(Alpha `wishlist`, Beta `played`, Gamma left where the importer files games, `downloaded`), two of
them tagged and one stripped to no tags at all. Ten more recorded states; the run is **26
states (16 media + 10 games), `VERDICT: all cases OK`, exit 0**, and the tracked report
(`docs/probes/filter-ui-probe.md`) was rewritten and then reproduced byte for byte on a second
run (512 lines; the probe says "21 041 bytes", which is a character
count — the file is 21 109 bytes on disk, 68 more, because its em dashes and middots are
multi-byte UTF-8). Out of that run: `status:wishlist` over three games → 1 tile
and `1 match · 3 in the library`; `status:tracking` → `0 matches` with the plain empty state and
**no** *not measured yet* row; `status:` alone offers `status:seen 0`, `status:tracking 0`,
`status:wishlist 1`, `status:downloaded 1`, `status:played 1`; the *no tags* preset leaves
`-has:tags` in the box and one tile; `status:played` plus a tag is 1 match, and clicking the
stage chip out of the box answers 2 matches once Enter commits what is left.

Two of the first games cases failed, and both were the probe's assumptions rather than the app:
the game importer writes the engine as a tag of its own, so all three fixture games already
carried `renpy` (the tag term answered 3, not 2) and none of them was untagged (`-has:tags`
answered 0). The fixtures changed, the app did not. The other failure asserted a committed
total for a query that had just changed, which is exactly what invariant 36 forbids, so the
assertion moved after Enter. The layout probe broke for the same class of reason: its setup
enumerated the grid through `list_items`, which this commit deletes (`Command list_items not
found`), so it reads `search_items` now.

### The two viewer probes, which could no longer run at all

`tools/viewer-layout-probe.js` and `tools/viewer-real-media-probe.js` enumerated the grid through
`list_items`, and both hard-coded `C:/Source/TheGoonFlow` and its **release** exe — a probe that
measures whatever was last released from another checkout is not measuring the tree under
review. They resolve the checkout that owns the script and run that tree's **debug** exe, with
`GOON_PROBE_EXE` as the override, and `tools/webview-layout-test.ps1` runs the probe sitting
beside it. Measured against this tree: the layout probe prints three `OK:` lines and
`VERDICT: all cases OK`, exit 0; the
real-material probe is **0 of 20 cases broken**, exit 0 — ten items (clipped links plus one
imported mp4) at two window sizes. Its links come from the gitignored
`tools/viewer-real-media-cases.json`, which this worktree does not have and never should, so it
was read from the other checkout through `GOON_PROBE_CASES`. Two of its cases sit behind a login
wall and the cookie env vars are unset on this box, so the probe printed its own
`skip … GOON_EH_COOKIE not set, and this host is a login wall` for them: they were not
measured, which is the honest report rather than a shorter list. Nothing from that file, and no
cookie, appears in this repository.

### Repaired on the way, four things this card had written

- plan §5's sentence "…removed in the same commit — one wire shape, no legacy branch." had the S5
  review note spliced into its middle, leaving "shape, no legacy branch." on the far side of a
  paragraph (c0fe4f9). Rejoined; the S6 note follows it.
- This file's S5-review char-audit bullet ended mid-sentence. Completed above, with its measured
  "8 file(s) audited / CLEAN".
- DEVELOPMENT §7 cited `list_items`'s `#[allow(...)]` as the worked example of a deliberate warning,
  the carry-over the S5 review entry flagged. It now cites `db::update_item`, whose allow had
  no comment saying why, so it has one. §7 also states what a clean clippy run means (only a
  run after `cargo clean -p goon-core -p goonflow-desktop` counts): the S5 entry measured it
  that way and the rule had stayed inside this file.
- The override names this stage gave the two viewer probes were `GON_PROBE_EXE` and
  `GON_PROBE_CASES` — a typo in the prefix, since DEVELOPMENT §5 item 29 documents the family as
  `GOON_PROBE_*`. A knob with the wrong name is a knob nobody can turn: set the name the docs
  give and the probe quietly falls back to its own default path. Both are `GOON_PROBE_*` now,
  and that is what the measurements above use.

### Left deliberately

- `db::top_tags` and the `topTags` binding have had no caller since this commit deleted the games
  tag cloud: the tag rows the box offers come from `top_tags_matching`. They stay, annotated in
  DEVELOPMENT §6 item 9. Deleting a second dead read path inside a commit that is already
  deleting one is how a review loses its thread; say the word and it goes.
- `ingest.rs` carries roughly 75 lines of reflow this stage did not touch: rustfmt at the
  workspace's edition (2021, `Cargo.toml:12` — the ruling from the S5 review) was run over a file whose
  two test callers had to be rewired. Half-formatting a file is worse, so it is kept, and
  flagged here so it can be skimmed.

### lost-calls, read rather than suppressed

The comparison needs two revisions, so it ran against this commit once it existed; its report is
quoted here as measured, and the lost names are read rather than suppressed:

```
apps/desktop/src/views/GamesView.svelte  HEAD~1 -> HEAD
  api calls  22 -> 24
    lost: getStats, listItems, topTags, sourceStats
    new:  searchItems, loadThumbs, filterSuggest, runQuery, loadLibraryCount, searchItemIds
  buttons    7 -> 15
    lost: map
    new:  preventDefault, commitQuery, selectAllMatches, tokens, includes, removeTerm,
          insertTerm, acceptSuggestion, rewrite
  renamed/moved: map
  4 call(s)/button(s) gone for good - explain each one
```

It exits 1, which is the designed answer for a rework, and the four names it wants explained are
the four this commit deletes on purpose:

- `listItems` and `sourceStats` — the grid read and the queue-count read. Their replacements are
  in the *new* list: `searchItems` for the rows, `filterSuggest` for the counts that used to sit on
  the rails, `loadLibraryCount` for the header line.
- `getStats` — the `vault_stats` wire. The header says `N matches M in the library`, and the M
  comes from the query's own paired total.
- `topTags` — the games tag cloud, one of the rails plan §5 says dies. The tag rows the box offers
  come from `filterSuggest`, which counts through the query already typed instead of vault-wide.

No *control* went with them: the button count went 7 → 15, and the one lost name, `map`, is the
tool's own renamed/moved case — the old *Select all* ran `filtered.map((i) => i.id)` inside an
inline handler and the new one is `selectAllMatches`, which selects the query's matches rather
than a client-side filtered copy of them. Everything else the old view called is still called in
the new one — `pairingSuggestions` / `mergeItems` / `dismissPair` (*Possible dupes*),
`listUpdates` / `checkUpdates` (*Updates*), `findMatches` / `listMatchSuggestions` / `addSource` /
`clearItemSuggestions` / `dismissSuggestion` / `reEnrichItem` (*Online matches* and its attach
path), `deleteItems` / `reEnrichItems` (the batch actions), `open` / `run` (the three import
entry points), `getThumbs` / `loadThumbs` / `getKindStats`.

### Gates, as measured on this tree (the frontend gates run from `apps/desktop`)

- `cargo test --workspace` exit 0: **244 passed / 0 failed / 8 ignored** (131 goon-core, 2
  locator, 4 vault, 107 desktop with 8 ignored). Net +1 against S5: three pins in
  (`the_games_grid_scopes_searches_and_pages_by_cursor`,
  `status_terms_answer_what_the_old_client_filter_answered`,
  `the_source_queues_are_grammar_and_their_counts_come_from_the_query`) against two out
  (`list_items_binds_limit_offset_without_search`, `source_state_filters_and_badges`), with
  `the_old_source_queues_are_the_same_predicate_in_grammar_text` re-pointed at the frozen rails
  read instead of `list_items`.
- `cargo test -p goon-core audit -- --nocapture` exit 0, 3 passed:
  `fixture audit: 115 tracked text files, 73 content-shaped urls, 0 not obviously fake`. The
  file count is 115 where the S5 entry measured 114, because that gate ran while
  `docs/probes/filter-ui-probe.md` was still untracked and the audit reads `git ls-files`.
- `cargo clean -p goon-core -p goonflow-desktop` then `cargo clippy --workspace --all-targets`
  exit 0: the log contains `Checking goon-core`, `Compiling goonflow-desktop`, `Finished` and **0
  lines containing `warning`**.
- `cargo build -p goonflow-desktop` exit 0, run because the clean above deleted
  `target\debug\GoonFlow.exe` and `npm run build` does not put it back: every probe here refuses to
  run against an exe older than the sources, which is the rule that keeps a probe honest about the
  tree it measured. Its log's only warning is the static-OpenSSL `LNK4099 ossl_static.pdb` linker
  noise, not a source warning.
- After the rebuild and the env-name fix, all three live probes were run again against this tree:
  `tools\filter-ui-probe.js` **26 states, `VERDICT: all cases OK`, exit 0**, and its plain (no
  `--write-report`) run prints "report reproduces docs/probes/filter-ui-probe.md byte for byte
  (512 lines, 21041 bytes)"; the layout probe 3 of 3; the real-material probe **0 of 20 cases
  broken**, exit 0, with its two login-wall cases skipped as described above.
- `npm run build` exit 0: 136 modules, `dist/assets/index-Bgxt_BmU.js` 173.74 kB,
  `index-CEKWOCfQ.css` 16.93 kB, in 1.13 s.
- `npx svelte-check --tsconfig ./tsconfig.json --output human`: **0 errors, 0 warnings**.
- `node tools/char-audit.js` over the eighteen files this commit touches: **18 file(s) audited /
  CLEAN**.
- `node tools/lost-calls.js apps/desktop/src/views/GamesView.svelte HEAD~1 HEAD` — run once the
  commit existed, and its report is the next section. A view that trades four filter states for one
  box loses API calls on purpose; the question is whether it loses a *control* as well.

Numbering after this commit: DEVELOPMENT invariants run to **37** (37 is new: a value's count is
the answer the term for that value gives) and TESTING items to **50** (50 is new: the games
grid, typed into for real). No gaps, nothing renumbered, and `main`'s items 30 and 39 are
untouched.

## S7 — the facts job: what a file will say about itself, and what it will not (2026-11-28)

### What the stage was

plan §7 item 7 was one line: "duration-probe + disk-size refresh as one cancellable job kind".
The card's two placeholders — the inert *Measure my files* button and `ext:` as a term that could
parse but never filter — were both waiting on it. What shipped is one job with **four bounded
passes**, each resumable by its own marker, plus the honest UI around it:

1. **stored originals** — `db::refine_stored_facts`: pixel size, motion, duration, read from the
   vault's own bytes by `substr`, inside SQLCipher.
2. **files on disk** — every `sources` row whose url is `file:///` gets a `stat` and, for a video,
   its container atoms; a size that changed **updates** the fact rather than being skipped.
3. **links** — at most two `Range:` reads per source row; size from `Content-Length`, duration from
   the atoms if the host honours `Range` and NULL if it does not.
4. **the extension sweep** — the `extension` tag for items the writers did not tag: a fourth pass
   inside the same job, with its own cursor in `meta.ext_backfill_cursor`, not a migration step.

Two rulings from the S6 acceptance were settled here as well (DEVELOPMENT §6 item 9,
`docs/plan/76-rulings.md`): `db::top_tags` + its command + its `api.ts` binding are deleted, and the
rustfmt question is answered with a documented rule rather than a 470-line reflow.

### Why the extension tag lives inside this job

`ext:` had grammar, a predicate, an autocomplete row and a doc entry since stage S2, and not one
writer: every `ext:` query in a real vault answered nothing, in both polarities. It could have been
a `migrate_v11` step, and that would have been the wrong shape — deriving a tag for every item means
reading every item, and unlock must not block (D15). So the sweep is a pass with a cursor: the first
click makes progress, a Stop keeps it, and the next run continues. The writers were wired in the same
commit (`ingest::Meta.file_name` + `note_extension_tag`, `importer::tag_local_extension`,
`bookmarks.rs`, `video.rs`), which is what makes the sweep's count mean *new* work rather than
"everything, again".

### What the files themselves taught (four readers, four surprises)

`crates/goon-core/src/facts.rs` is a new pure module: no decoder, no FFmpeg, no network. 13 pins, and
its fixture bytes are a **public non-test** `facts::fixtures` module so the core db tests, the desktop
job tests and the loopback-server test argue about the same bytes.

- **mp4**: `mvhd`'s `timescale` and `duration` are **u32**. Read them as u64 and the length is wrong,
  not merely bigger — the first version of the reader did exactly that and passed its own test,
  because the fixture happened to have zero bytes in the high half.
- **WebM/EBML**: an element whose **value bits are all set** has an *unknown* size, not that number as
  a size. The first reader tested the wrong bit pattern and read 1 000 ms out of a file that said
  980. `an_unknown_element_size_is_all_value_bits_set` is the pin.
- **AVI**: length and frame size come from the `avih` list — a different shape, and it needs no second read.
- **Which second read, if any**: `plan_second` says `Second::At{offset,len}` when `moov` sits after
  `mdat`, `Second::Tail{len}` when the index is at the end of the file, and **nothing** for EBML and
  AVI. A container cut before its answer returns `None`; `a_webm_cut_before_the_answer_says_nothing`
  is what stops a truncated download becoming a zero-length video.
- **A stored gif is read whole**, not head-capped. The first cut of the stored pass capped every row
  at 256 KB, which would have reported a 400 KB two-frame gif as *still* — an invented fact, and the
  exact class this card exists to close. A stored row's byte count is already known, so
  `media::MAX_MEDIA_BYTES` bounds the read honestly.

### The `local` url rule, found while measuring and not while designing

The obvious implementation of the sweep was "take the extension from `sources.url`". The first run
against the games fixture said why that is a lie: a `local` url is a **path**, and a path may be a
folder. `Games\Doctor.Who` would have produced an `extension` tag of `who` — a fact nobody measured,
on an item nobody read. So a `sources.url` whose site is `local` is **never** read for an extension;
`backfill_extension_tags` orders `site = 'local'` last and skips it; the item that gets an `ext:` tag
from a path is the one the **disk pass** tagged, from a path it `stat`'d as a file; and
`tag_local_extension` refuses unless `path.is_file()`. Evidence order, pinned in
`an_extension_tag_comes_from_the_name_then_the_mime_and_never_a_guess`: a name the writers recorded →
a path the job proved is a file → the mime of bytes the vault holds → nothing. And because `ext:`
self-negates, an untagged item answers neither `ext:gif` nor `-ext:gif` — the same honesty as a NULL
size (invariant 39).

### Three sentences, not one

The card used to have one sentence and a dead button. It has three states now, and the UI may not
reuse one for another:

| state | card | count line | control |
| --- | --- | --- | --- |
| rows exist that nobody has read | "Not measured yet." | `not measured yet · N in the library` | enabled, and its title names the byte caps |
| a job is running | "Measuring now." | `measuring now` | **not offered** |
| everything has been asked | no card | `N matches` | n/a |

`SearchPage::needs_facts` is vault-aware (`plan.needs_facts() && db::facts_missing()` — three
index-backed `LIMIT 1` reads on the new v11 partial indexes), so a grid never claims "nobody has
looked" about a vault that has been looked at. `facts_status` answers `{pending, running}` as two
fields because they are two questions. `measure_files` refuses a second run with "a measurement is
already running — see the activity strip", and the job runs through `state.jobs.start("facts", …)`, so
one-per-kind, Stop and the strip come from `jobs.rs` rather than a second mechanism invented for it.
Both views call `void load()` when the job returns rather than waiting for the activity poll: a
903-row vault can start and finish a sweep between two polls, and a card still apologising after the
sweep finished is the lie this stage exists to remove.

### What the probe caught, and one thing only a clean clippy run caught

1. **The `-has:tags` queue went empty, and that is correct.** The media image importer now records an
   `extension` tag for the file it stores, so the probe's "untagged" third picture is not tagless any
   more, and *no tags* answers **0** where the S5/S6 probe asserted 1. The assertion was rewritten to
   the true state; the games grid keeps the non-trivial version of that case (1 match), because a game
   **folder** is not a file and gets no extension tag.
2. **The `ext:gif ext:mp4` "cannot both be true" hint was deleted, not kept.** Its premise was "an
   item carries exactly one `extension` tag"; one import makes one item out of several files, so the
   premise is false and the hint contradicted the vault's own data. `status:` genuinely is one column,
   so the check stays on the games view, and case 29 pins it there.
3. **The games view's `conflict` list still carried `ext`** — copy-paste from a view whose grammar
   refuses `ext:` entirely. Now `["status"]`.
4. **The facts job has to be sampled, not snapshotted**, and its fixture has to be big enough to see.
   The three states that matter exist only while the job runs, so the probe polls the DOM every 50 ms
   across the run. Twice that was the probe's own bug before it was the app's: first it crashed on a
   card that unmounts for a frame while both views re-query mid-sweep; then a 303-row sweep finished
   inside one idle poll interval, so the strip row with its **Stop** button was never on screen. The
   fixture is 900 stub video paths now for that reason, and `noteJobStart` asks the strip to look the
   moment a job is started — a job whose Stop button never reached the screen is not cancellable,
   whatever the registry says.
5. **`npm run build` does not type-check.** The first live run of the click printed
   `ReferenceError: noteJobStart is not defined` into the report strip: `GamesView.svelte` called the
   new helper and never imported it, and vite/esbuild emitted a call to an unbound name. The Rust
   suite, `npm run build` and the app all said nothing. `npx svelte-check` is what names it, which is
   why it is in the gate list rather than treated as optional, and why the probe's *one click* case
   prints the report strip's sentence instead of trusting that a button does something.
6. **Seven clippy warnings, all in this stage's own code, and only visible after `cargo clean`.** An
   incremental clippy run said nothing; `cargo clean -p goon-core -p goonflow-desktop` followed by
   `cargo clippy --workspace --all-targets` printed seven: a needless `as u64` on a value that was
   already `u64`, a `match` doing an equality check, a `clone` used to build a one-element slice
   (`std::slice::from_ref` instead), `Default::default()` plus a field assignment where a struct
   literal says the same thing, a `///` block left floating above a blank line so clippy attached it
   to the following function, a `let`-then-return in a test, and a hand-rolled `(n + b - 1) / b`
   where `div_ceil` exists. All seven fixed; the clippy row below is the run after that. The lesson
   is the one TESTING §1 already carries in its gate list — a cached crate is an unlinted crate.

### Probe cases this stage added or rewrote

37 recorded states now (23 media, 14 games), against S6's 26. Case 4 (two `ext:` terms: an honest
zero, and **no** conflict hint), case 8 (*no tags* answers 0, with the reason), case 9 (`length>30s`
over three just-imported pictures: no card, an honest zero — the old "not measured yet" assertion
there was itself the lie, because the writers stamp `probed_at` on bytes they store), cases 11-15 (the
paging walk across **four** pages: 300 / 600 / 900 / 903 of 903, the short last page, and
"That is all of it" only at the end), case 18 (900 un-read video paths: the card, the sentence, an
enabled button whose title names the byte caps), case 19 (the games grid asks the same un-answered
question), case 20 (one click: a `measuring` row with a Stop control, "Measuring now." on the card, no
second sweep offered, the count line refusing a number, and the job's own sentence printed), case 21
(both grids afterwards: no card, the measured zero), case 22 (a folder is not a file, so it carries no
extension, in either direction), cases 23-25 (`size<10` answers 900, `ext:gif` answers 0, `-ext:gif`
answers 903), and case 29 (two stages ANDed is still named). The games-facts card case moved from the
end of the run to beside the media one, because the **one** click answers both views.

### Measured

| gate | measured |
| --- | --- |
| `cargo test --workspace` | **276 passed / 0 failed / 9 ignored** — goon-core 152, desktop 118 + 9 ignored, vault 4, locator 2. Net +32 against S6. The nine test binaries report **29.4 s** of test time between them (1.12 s / 10.69 s / 17.58 s / 0.0 s), which is the figure the ignore below is compared against |
| `cargo test -p goonflow-desktop --lib -- --ignored --skip scale` | exit **101**, and that is the designed behaviour, not a regression: **four of the eight other ignores ran and passed** with no credential set (`first_frame_live_probe`, `f95_live_art_probe`, `match_live_search_smoke`, `live_site_answers`), **four panicked naming the variable they need** (`GOON_EH_COOKIE`, `GOON_F95_COOKIE`, `GOON_PROBE_EH_GALLERY`) — a rehearsal that skips quietly is how #46 hid for a release. Run after the S7 commit, so it also shows the eight older ignores are unchanged by it and the ninth is separable from them |
| `cargo test -p goon-core audit -- --nocapture` | run **after** staging: `fixture audit: 117 tracked text files, 74 content-shaped urls, 0 not obviously fake`. The same run before `git add` said 115 / 73 / 0 — the audit's surface is `git ls-files`, and the two new `facts.rs` files were untracked until then |
| `cargo clippy --workspace --all-targets` after `cargo clean -p goon-core -p goonflow-desktop` | **0 warnings**. It was not 0 the first time: a clean run found seven, all of them in this stage's own code — a needless `as u64` on a value that was already `u64`, a `match` doing an equality check, a `clone` used to make a one-element slice, `Default::default()` plus a field assignment, a floating `///` block that clippy read as documenting the next function, a `let`-and-return in a test and a hand-rolled `(n + b - 1) / b`. All seven fixed before this table was written |
| `npm run build` then `npx svelte-check --tsconfig ./tsconfig.json --output human` | build clean in 1.18 s; JS asset 173.74 kB → **175.89 kB** (gzip 62.93), CSS unchanged at 16.93 kB — the facts card and its second sentence. svelte-check **0 errors / 0 warnings**, and it is the only gate that names case 20's missing import |
| `rustfmt --edition 2021 --config skip_children=true` over the 12 touched `.rs` files | exit 0 and no diff beyond the feature; `git status --short` after staging lists exactly **21 modified + 2 new** paths, and `cookies.rs` / `http.rs` / `ingest.rs` / `media.rs` / `video.rs` were not reflowed around their `mod` children |
| `node tools/char-audit.js` (22 files, every touched path) | **CLEAN** |
| `node tools/filter-ui-probe.js --write-report` then a plain run | 37 states, `VERDICT: all cases OK`, then "report reproduces docs/probes/filter-ui-probe.md byte for byte (**706 lines, 34 257 bytes)**" |
| `node tools/viewer-layout-probe.js` | three `OK:` lines (2400×1600, 1200×3000, 600×400 in a 1380×860 window) and `VERDICT: all cases OK`, exit 0 |
| `node tools/viewer-real-media-probe.js` | `VERDICT: 0 of 20 cases broken`, exit 0 — ten items at two window sizes, two of them skipped by the probe's own skip line (`GOON_EH_COOKIE not set, and this host is a login wall`): eighteen measured, two not measured, which is the honest report rather than a shorter list |
| the facts job, live, in the probe's vault | `0 stored, 903 on disk, 0 links measured — refused: 3 folder, 900 no container — extension tags: 0 named by url, 0 by mime, 0 by path, 3 nothing to ask` |

The probe row was measured **three** times and the third run is the one quoted: after the other
gates had passed, `cargo clean` had deleted `target\debug\GoonFlow.exe` and `npm run build` had
rewritten `dist`, so `assertFreshExe` refused to start at all. Rebuilding both and re-running
produced the byte-for-byte line, and nothing else in the tree had changed — same 706 lines, same
34 257 bytes, both of the last two runs. The two viewer probes below ran against that same rebuilt
exe, not an earlier one.

The last line is the whole stage in one sentence: the four-byte stubs have a size and no container, the
three game folders are folders, and the **writers** had already tagged every file, so the sweep had
nothing left to do. That sentence ends in a wall clock, and the clock is the one part of it that does
not reproduce: the same 903 rows, with the same counts and the same refusals, took **3.7 s** in one
run, **9.9 s** and **9.8 s** in the two reproduction runs, and **10.6 s** after a `cargo clean` and a
rebuild — nearly 3× spread. So the probe asserts the *states* and prints the seconds, and no
wall-clock figure from the live probe is quoted anywhere as this job's cost.

The 10 000-row fixture (TESTING item 52) is where the cost is studied, in the **release** profile with
`site_settings.rate_ms = 0`: measured **twice**, once as written and once after this stage's clippy
fixes. Invocation A: run 1 **77.4 s** — 27.0 s stored, 12.5 s disk, 4.1 s links, 33.8 s the extension
sweep — run 2 (the resume) **16.1 s**. Invocation B, same fixture, same code paths: run 1 **87.8 s**
(28.6 / 13.1 / 4.4 / 41.6), resume **18.1 s**. Every **count** was identical in both: 7 280 stored rows
read, 1 720 disk rows, 1 000 links asked / 850 answered, refusals `150 answered 404, 200 gone, 150
ignored Range, 500 no atoms`, extension tags `2 306 by url, 5 824 by mime, 1 520 by path, 350 nothing
to ask` (10 000 items, one answer each), the resume adding nothing while the same 350 items stay
ignorant. The whole job differed by **10.4 s** between invocations and the sweep by **7.8 s** — 13 %
and 23 % — so what this fixture supports is a *shape* of cost (which pass, how many rows, what
refused) and a range of seconds, never one number. `BATCH`: **37 calls of 200 rows in 74.2 s against
1 uncapped call in 75.3 s** in A, **78.8 s against 78.6 s** in B — the vault-lock hand-off is under
1 % either way, so the batches stay and Stop keeps landing between them.

`filter_scale_probe` was **re-run**, because this stage changed a predicate's shape: at 100 k items
`ext:gif` **40 / 40 ms** (5 524 matches) and `-ext:gif` **247 / 251 ms** (55 728 matches). The 6× gap
is the price of the self-negation rule. Everything else reproduced at its S3/S5 order of magnitude,
which is the check that v11's two partial indexes cost the old queries nothing.

**One number this stage could not explain, recorded rather than smoothed over.** The stored pass
measured 76 s in an earlier revision of the same test and **27.0 s / 28.6 s** in the two invocations
of this one, same fixture, same counts. The per-row diagnostic inside the test says **360 ms / 354 ms**
of slice reads (6 662 640 B), **74.6 s / 75.0 s** for those same updates one-per-transaction and
**133 ms / 134 ms** for them in one transaction — the diagnostic reproduces to within 2 %, while the
pass that actually does the work sits between the batched and the unbatched loop and moves 13 %
between invocations. Per-commit cost is clearly the dominant term and the fix is clearly a batch
transaction — but no single wall-clock figure from these runs should be quoted as the job's cost until
that variance is understood. TESTING item 52 carries the same caveat and DEVELOPMENT §3 says
"recorded, not guessed".

### The new `#[ignore]`, named

`cargo test --workspace` went from **8 ignored to 9**. The ninth is
`facts::tests::scale_ten_thousand_rows_three_shapes_and_refusing_hosts` in
`apps/desktop/src-tauri/src/facts.rs`, and it is the only ignore this stage added.

*Why it is ignored*: it is a measurement, not a check. It builds 10 000 rows — 7 280 stored
originals, 1 520 real files on disk, 1 000 links served by four loopback listeners — and holds the
vault lock while it does it. Against that, the gate run it would join measures **29.4 s** of test
time across its nine test binaries (goon-core 152 tests in 1.12 s, goonflow-desktop 118 in
10.69 s, goon-vault 4 in 17.58 s, goon-locator 2 in 0.0 s). One test that costs 77–88 s and prints
numbers nobody asserts is not a gate; it is a survey, and its figures go stale the moment anyone
edits the fixture.

*What has to be true for it to run*: the **release** profile (the same fixture took 214.9 s in debug
against 77.4 s and 87.8 s in the two release invocations, so debug answers the same question
2.4–2.8× slower); `--ignored` stated out
loud, and `--nocapture` to see the figures it exists to print; disk under `%TEMP%` for a throwaway
vault and its stub files — **25.4 MB of vault, 18.2 MB of stubs**, measured, and the vault folder is
usually left behind afterwards because the connection is still open when the test tries to delete it;
and the ability to bind **127.0.0.1 on an ephemeral port** — four listeners, one per host behaviour,
and no outbound network, no cookie and no real host anywhere in it.
It pins `site_settings.rate_ms = 0` for its own fixture lane, because the thing being timed is the
job and not the courtesy delay a real site is owed (#15) — that delay is accounted for in prose, in
*Left deliberately*, rather than hidden by the fixture.

*What is not skipped*: every count quoted from it in TESTING item 52 is an `assert_eq!` inside the
test — rows read per pass, durations answered, each refusal class, the extension-evidence split, and
the sum being exactly one answer per item. A fixture that drifted under the quoted numbers fails the
run. Only the wall clocks are printed rather than asserted, and that is deliberate: see the
unresolved stored-pass variance below.

### The live case list, and what real material said

`tools/viewer-real-media-probe.js` reads its links from
`tools/viewer-real-media-cases.json`, which is gitignored and does not exist in this worktree — and
never should, because that list addresses particular items on content sites and this repository is
public (DEVELOPMENT §4 item 30, and the audit that enforces it). It was read from the other checkout
through `GOON_PROBE_CASES`, so the file stayed outside the tree; the copy used for this stage's run
is a scratch file under `%TEMP%`, untracked, and nothing in it — no url, no title, no cookie —
appears in this repository, in these docs, or in the issue report.

What that run came back with, described by shape rather than by name: ten items, clipped through the
app's own `clip_url` from three image boards (two rows, six rows and one row) plus one folder the
video importer tracks, measured at two window sizes — `VERDICT: 0 of 20 cases broken`. The throwaway
vault that run leaves in `%TEMP%` was then read once with a scratch rusqlite reader (created, run,
**deleted**: it is not in the tree, and its absence is why the numbers below are described rather
than commanded):

- **schema 11, with no `ext_backfill_cursor` row** — the v11 migration ran on material that is not a
  fixture, and the facts job has never been asked in that vault.
- **all ten items already carry an `extension` tag** — three gif, two jpeg, two jpg, two mp4, one
  png. That is the **writers**, not the backfill: every one of those tags was written at clip time by
  `note_extension_tag`, from the name the fetched url carried or the mime of the bytes stored.
- **the eight stored stills answer their own pixel size and byte count** (roughly half a megabyte to
  about nineteen), four of them answer `animated`, and the two stored `video/mp4` rows carry a byte
  count and **no duration with `probed_at` NULL** — the `put_video` / `put_full_image` disagreement
  recorded below, appearing on real material rather than on a stub.
- **every `sources` row has `bytes` NULL** — the job never ran there, so `size:` against those rows
  is the *Not measured yet* state, not a zero. That is the UI claim this stage is about, holding on
  the operator's own library. Read with labels the second time, the queue that job would have had is
  exact: **ten source rows, nine links and one local file, every one of them `probed_at IS NULL` and
  `probe_note IS NULL`**, while **all eight stored stills carry `probed_at`** (the import path stamps
  what it measured itself) and **neither stored mp4 does**. Motion is answered where the container
  answers it — true on the three gifs and the one png, **NULL on all four jpegs**, not "false" — and
  the `sources` note column holds nothing because nothing has ever been asked there.

The probe notes the job writes were checked for leaks while they were being written: a note is built
from a status code, a declared size, a byte cap or a reqwest error — **never a url** — which is why
the audit of this stage's files found nothing to cut.

### Deviations from the plan, and one thing the plan said that was wrong

- plan §3 described the extension tag as something the **backfill** would produce. The order came out
  the other way: the writers tag, the sweep catches what they missed, and `db::has_extension_tag` gates
  the sweep so its count means new work. That is why the report splits `url / mime / path / nothing`:
  four different questions, and one number would hide which one is doing the work.
- plan §7 item 7 said "duration-probe + disk-size refresh". The job needed a **fourth** pass
  (extension tags) and a **tail** range read for links, because a `moov`-after-`mdat` mp4 — the shape
  most non-optimised encoders produce — cannot be measured from its head at all. A head-only duration
  probe would have answered "no atoms" for most of a real video library.
- Open decision 5 ("unknown never matches `length:` predicates") is true but incomplete in a way worth
  naming: a row that was **asked** and refused must not be re-asked, so `probed_at` is stamped even when
  the answer is nothing. Without that, a cancelled sweep re-asks every refusing host forever and the
  pending count never falls.
- `put_video` leaves `probed_at` NULL while `put_full_image` stamps it — the two stored paths disagree,
  and probe case 18 depends on that difference (the 900 stub video paths are exactly the un-read rows).
  Recorded rather than unified: a stored video's atoms are not read at import, and stamping it anyway
  would mark a fact nobody measured as measured.

### Left deliberately

- **A batch transaction for the stored pass.** The measurement above says that is where the next 60 s of
  this job lives. Not in this commit: changing the commit shape of a pass that is also required to stay
  resumable deserves its own measurement.
- **A per-site lane note in the UI.** The fixture runs at `site_settings.rate_ms = 0`. A real sweep of
  1 000 links against a real booru is minutes, not seconds: 700 ms per site by default, 10.5 s for
  e-hentai. The job respects the lane (`SiteQueue::reserve`, rate from `db::site_rate_ms`), which is
  correct behaviour and the reason its wall clock is not the fixture's.
- **`probe_note` is not surfaced per item in the UI.** Each row's refusal is in the database
  (`media.probe_note` / `sources.probe_note`) and counted in the job's report; putting it on a tile is a
  design with its own decisions, not a fact this stage owes.
- **The job's numbers live in the strip of the view that started it.** Switch tabs and the sentence goes
  away, like any report strip. The fix is a durable measurement log, which is a different card.

### Numbering after this commit

DEVELOPMENT invariants run to **39** (38: a fact is read off a file, once, and a refusal is an answer;
39: `ext:` is the name a file carries, and an untagged item matches neither polarity). TESTING items run
to **52** (51: the facts job and what a file will actually say about itself; 52: what that job costs at
10 000 rows). DEVELOPMENT §1 gained the formatting rule, §3 is now the v11 data model, and §6 item 9
records ruling 1. No gaps, nothing renumbered.

S7 was the last stage of plan §7. #77 depends on S6 and S7 landing; merging, the release rebuild,
`verify-artifact.ps1` and the field round belong to the user.

## S7 review - the mute fact class, the leak, and two prose corrections (2026-12-13)

The review accepted S7 and named one should-fix and one leak, both small enough that the stage stands
as the last stage of #76. Four things changed. Nothing here is a schema change: the vault is still
**v11**, and no migration or index was added.

### The defect, in one line

`is_animated` (`media.rs`) answered for gif, png and webp and returned `None` for everything else,
**including jpeg** - a format with no animation mechanism at all. `put_full_image` stamps `probed_at`
and writes `animated = is_animated(bytes)`, and `refine_stored_facts` selects only rows where
`probed_at IS NULL` - so a stored jpeg carried `animated = NULL` behind the very stamp that kept anyone
from reading it again, forever. `type:image` plans to `m.animated = 0` and `-type:gif` to `animated = 0`,
so such a row answered **neither polarity**, and the grid kept showing *Not measured yet* for a file that
had been measured. The reviewer's own read of a real vault is the proof: eight stored stills, all
stamped, motion answered on four (three gifs and an animated png) and NULL on all four jpegs.

### Fix 1 - a format that cannot animate is allowed to say so

`is_animated` now answers `Some(false)` for a **recognised** body whose format cannot animate: jpeg and
bmp, where the magic bytes are the whole evidence (there is no second frame anywhere in the file to
count, so this is the same evidential footing the function already accepted for a png with no `acTL`,
which it already called `Some(false)`), and a one-page TIFF or a one-entry icon, whose container *does*
count images and says one. `None` is unchanged where the answer genuinely is not knowable: unrecognised
magic, a walk that runs out part-way (`gif_frames` on a truncated gif, a TIFF whose IFD is not in the
file), a multi-page TIFF or multi-entry icon (several pages is not one still picture, and this reader
does not decide what a page means for `type:gif`), and every video container. The truncation rule from
invariant 27 is not weakened: `tiff_page_count` returns `None` when the IFD chain leaves the file or
will not terminate inside the bound, so a forged or cut file is "unknown", never "one still page".
`.ani` cursors, avif/heif and `.cur` stay `None`, and `detect_mime` was deliberately not touched: tiff
and ico cannot enter the vault today, so teaching the sniffing path about them would be a change to what
the app accepts, not a fix to what it remembers.

### Fix 2 - the rows the old reader already wrote, read once

Fixing the reader does not fix the rows it wrote. `backfill_motion_facts` (`db.rs`) reads them: `kind =
'full' AND probed_at IS NOT NULL AND animated IS NULL AND id > cursor`, bytes taken one row at a time
inside SQLCipher, the same shape every stored-byte read in this stage uses (invariant 38 - no path, no
network, no decode, no decrypted copy written anywhere). Bounded by the job's `BATCH`, Stop between
batches. Resumable: the `meta` cursor `motion_backfill_cursor` is written **after** the batch it stands
for, so an interrupt re-reads a batch rather than skipping one, and a cursor that is not a number starts
the sweep again from the front rather than declaring it finished. One-time: the marker ends as
`done:<reader version>`, every later run reads one `meta` row and does zero work, and only a bump of
`MOTION_READER_VERSION` - the reader learning a format it could not name - reopens it. That is the
difference from `ext_backfill_cursor`, which clears itself because an item can gain a tag later: a motion
sweep that repeats forever is permanent rent paid to a class of row that no longer exists.

It writes one column. Never `probed_at`, so a row it touches cannot lose the stamp the stored pass
depends on; never `probe_note`, which belongs to a refusal (invariant 38) and this pass is not refusing;
never pixels. A row whose container still cannot answer is left exactly as it was - NULL, matched by
nothing, counted as mute rather than retried on every run.

**What it costs, measured on the vault shape it was written for** (scale test, debug profile, exit 0):
after the ordinary fixture, the test wipes `animated` on the 4 000 stamped `full` rows and clears the
marker - the same state a `MOTION_READER_VERSION` bump produces - and re-sweeps at the job's own `BATCH`.

```text
motion re-derive, legacy shape: 4000 stamped mute stills, 4000 rows read in 20 batches
of 200, 4000 answered, 0 still mute, 41735 ms (10.43 ms per row)
motion re-derive: run 1 read 0 rows in 19 ms, run 2 read 0 rows, marker Some("done:1")
```

So: about 10 ms a row, once, and then 19 ms forever - one `meta` read. A few thousand stamped stills is
tens of seconds on a single run, in the same job that already spends a minute measuring the same library,
and the sweep's rows are asserted (`every stamped mute still was read once and answered`), the call count
is asserted (`div_ceil(rows / BATCH) + 1` - the last call finds nothing and writes the marker), and the
marker is asserted. The fixture's own first run reads zero rows because the sweep runs *before* the stored
pass; TESTING item 53 carries the pins and the figure.

**One thing the review's brief got wrong, in the direction of more work than needed.** The plan was to
run this as pass "1b", after the stored pass. Measured, that reads rows twice: `refine_stored_facts`
stamps every row it reads, mute ones included, so the sweep's candidate set would contain the rows this
same job had just read and just been told could not answer - a second read of a file, to ask a question
that had just been answered "I cannot tell". It runs **before** the stored pass now, which makes its
candidate set exactly the rows stamped before this job started: the legacy class, and nothing else. A row
the stored pass reads and cannot answer stays mute behind the finished marker, which is correct, and
becomes reachable again at the one moment it could matter - a reader version bump.

### Fix 3 - the test folders, and the error that was being thrown away

The scale test removed its stub folder and failed to remove its vault folder, because the SQLCipher
connection was still open: on Windows, deleting a directory that holds an open file fails, and the test
discarded that failure with `let _ =`. Six runs left six folders; the review's run made eight, and the
census taken before the first fixed run was **8 folders, 204 342 880 bytes**, 19.1-26.6 MB each, dated
2026-11-28 and 2026-12-03 - runs from two machines, which is why the sentence in TESTING said six. It now
closes the vault before deleting anything, sweeps stale `goonflow-facts-scale-*` folders at the start and
prints what it reclaimed, and deletes both of its own folders with **assertions** rather than `let _ =`,
then asserts none are left - so a regression fails the run that causes it instead of filling a disk three
weeks later. Measured on the fixed test (debug profile, 2026-12-13, exit **0**, `1 passed`, 524.28 s):
`temp cleanup: 0 stale goonflow-facts-scale folder(s), 0 bytes` at the start, because the eight had been
deleted by hand first, and `temp cleanup: 0 goonflow-facts-scale folder(s) left in %TEMP%` at the end.

The leak was bigger than the eight. `opened_core`, the harness every other facts test uses, never removed
its vault folder at all: the same census found **49** further `goonflow-facts-*` folders (`job` 14,
`one-kind` 11, `resume` 11, `seed` 7, `import*` 6). Their cost is directories, not disk - all 49 measured
**0 bytes**, each an empty `vault` subdirectory, so the database file did go and what leaked was the folder.
The scale folders were the expensive ones, because there the 24 MB vault really stayed. `opened_core` now
hands each test a `VaultDir` guard that closes the connection and deletes the folder when the test ends, and
**prints** the error rather than swallowing it if it cannot. The 49 pre-existing directories were left where
they are rather than mass-deleted, and the lib-suite run after the fix added none. None of this changed a
fixture count, which matters because the review's "every count is identical between two machines" claim rests
on them.

### Fix 4 - two sentences that were imprecise, and one pointer that pointed at the wrong rule

- DEVELOPMENT invariant 38 said `probed_at` is stamped even when nothing was answered, "with the reason in
  `probe_note`", which overstates the second column: it is written only when **no fact at all** came back
  (`refine_stored_facts`' image arm tests `w.is_none() && animated.is_none()`, and `probe_note()` returns
  `None` as soon as anything `answered_any()`). A row that found a size and no duration keeps a NULL note,
  so `probe_note IS NULL` is not evidence that nothing was refused - the job's refusal tally is where a
  partial refusal is written down. The two columns answer different questions: `probed_at` says somebody
  looked, `probe_note` says the look came back completely empty.
- TESTING item 52 gained the reviewer's run as **invocation C** - a third machine, the **debug** profile,
  2026-12-03, exit 0, `1 passed`, `finished in 482.61 s` - with its counts, its split block and the
  conclusion it carries: in C the pass timer (81.9 s) sits **above** the one-update-per-row loop (76.2 s),
  the ordering that must hold since the pass also reads, while the release runs have it inverted (27.0 s
  against 74.6 s). So the unresolved finding is a property of the release build or the split block's
  placement, not of disk caching, and the next measurement is the release build's pass timer rather than a
  fourth run of this fixture hoping for steadier seconds.
- One pointer in the brief pointed at the wrong rule, and it is worth naming because the wrong rule is
  about a different kind of leak. The re-derive's privacy sentence ("no network, no decode, no decrypted
  copy written anywhere") was to be cited as **DEVELOPMENT §4 item 30** - but item 30 is *nothing in this
  repository may name a real item on a content site*, which is about committed urls in a public repo, not
  about where a vault's bytes go. The rule the sweep actually obeys is **invariant 38**: stored bytes are
  sliced inside SQLCipher, so no decrypted copy is ever written. That is the citation used here and in
  invariant 40. Item 30 still governs this commit's fixtures: the hand-built TIFF and icon bytes are
  numbers, and the loopback servers bind `127.0.0.1` with placeholder ids, so the fixture audit's line is
  unchanged at 74 urls, 0 not obviously fake.

### The mlock flood in a scale log is not a vault bug

The scale log fills with `sqlcipher_mlock: VirtualLock() returned 0 LastError=1453` lines - **465 196** of
the **466 029** lines in this round's log, a 44.9 MB file - and the review measured **600 120** in its own.
1453 is `ERROR_QUOTA_EXCEEDED`: SQLCipher tries to lock its passphrase pages out of the swap file and the
**test process** is not allowed to. The UI probe, which runs the real executable against a real vault, logs
**zero** of them - so this is a working-set quota in a test binary holding ten thousand rows, not a vault
defect, and nobody should read that log as one. Recorded here once so the next person filtering a scale log
does not start a hunt.

### `put_video` leaving `probed_at` NULL stays as it is

The review's own conclusion, accepted: a stored video row is stamped only once something has read its
atoms, and the import path does not read them, so `probed_at IS NULL` is what makes the facts job cover
those rows correctly today. Recording duration and pixel size from the body `put_video` already holds is
a reasonable optimisation, and it is deliberately **not** in this commit: it changes what a stamp means at
import time, probe case 18's un-read stub rows depend on the present behaviour, and it would need its own
measurement rather than riding along with a should-fix.

### Numbering after this round

DEVELOPMENT invariants run to **40** (38 amended for the `probe_note` precision above; 39 is `ext:`,
taken by S7; **40** is motion's three answers and the one-time re-derive). TESTING items run to **53**
(52 amended with invocation C and the corrected leak account; **53** is the motion pins and what the
re-derive costs). No gaps, nothing renumbered; the byte-handling statements point at invariant 38 and the
fixture statements at §4 item 30, and neither is restated here.

