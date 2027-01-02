# The Goon Flow — Developer Guide

Milestone plan, architecture rationale, and the decision log all live in
[DESIGN.md](DESIGN.md) and the [project board](https://github.com/MoonerGan/TheGoonFlow/projects/1). This doc is the practical "how to build, where the code
is, what invariants matter" companion.

## 1. Prerequisites (Windows)

| Tool | Why | Install |
|---|---|---|
| Rust (MSVC toolchain) | everything native | `winget install Rustlang.Rustup` |
| VS 2022 Build Tools, C++ workload | linking + C builds (SQLCipher, OpenSSL) | `winget install Microsoft.VisualStudio.2022.BuildTools` + `--add Microsoft.VisualStudio.Workload.VCTools --includeRecommended` |
| Strawberry Perl + NASM | vendored OpenSSL build (SQLCipher backend) | `winget install StrawberryPerl.StrawberryPerl` `winget install NASM.NASM` |
| Node 18+ | frontend toolchain | `winget install OpenJS.NodeJS.LTS` |
| WebView2 runtime | Tauri webview | preinstalled on Win 11 |
| dav1d, **static** build | AVIF decoding (#52) — a C library linked into the exe | `vcpkg install dav1d:x64-windows-static` + copy into `%LOCALAPPDATA%\goonflow-build\dav1d-x64-static` (see "dav1d, the AVIF decoder" below) |

### The dev-env wrapper
Plain `cargo` in a bare shell **fails for the C deps** (they need the MSVC
env, not just `cl` on PATH — and since #52 also the static dav1d, so
`dav1d-sys` dies in its build script with a pkg-config stack trace). For the
everyday commands there is a wrapper per job; each one sources `dev-env.ps1`
itself, writes a log under `tools\`, and leaves a summary file whose numbers any
claim in a report can be checked against:

```powershell
powershell -ExecutionPolicy Bypass -File tools\run-test.ps1   -tag mNN   # cargo test --workspace
powershell -ExecutionPolicy Bypass -File tools\run-clippy.ps1 -tag cN    # cargo clippy --workspace --all-targets
powershell -ExecutionPolicy Bypass -File tools\run-release.ps1 -tag mNN  # release build + sha256
```

Anything else that needs cargo imports the environment first. Dot-sourcing needs
a bypassed policy (`powershell -ExecutionPolicy Bypass -Command ". tools\dev-env.ps1; …"`),
and then the cargo call goes through `cmd /c`:

```powershell
cmd /c "cargo test --workspace > tools\cargo-test.log 2>&1"
```

`cmd /c "... > log 2>&1"` is deliberate: PowerShell 5.1 mangles native-command
stderr progress into `NativeCommandError` records — cargo works, but the log
capture gets noisy/abort-prone without the redirection wrapper.

**Never round-trip source files through PowerShell 5 text cmdlets.** The system
ANSI codepage here is Shift_JIS, so `Get-Content -Raw` (no `-Encoding`) decodes
BOM-less UTF-8 as Shift_JIS and `Set-Content`/`WriteAllText` writes the mojibake
back — `—` becomes `窶・`, an em dash at end of line even swallows the newline.
Source edits go through the editor; if a scripted rewrite is unavoidable, use
`[System.IO.File]::ReadAllText($f, [Text.Encoding]::UTF8)`. Damage is repaired
with `node tools/restore-nonascii.js <path>` (aligns each damaged line to its
HEAD version and takes HEAD's exact bytes), and `node tools/char-audit.js
<path>...` reports any remaining unexpected code points.

First full build compiles vendored OpenSSL + SQLCipher amalgamation + Tauri —
expect several minutes. Incremental afterwards is fast.

Known harmless noise: linking emits hundreds of `LNK4099: PDB 'ossl_static.pdb'
was not found` lines from the vendored OpenSSL objects (no debug info shipped).
`LNK4098: defaultlib 'LIBCMT' conflicts with use of other libs` appears twice per
workspace test run, on the `goon-core` example/test link against the same static
OpenSSL — measured pre-existing: 23 occurrences across 23 main-tree build logs from
2026-11-11 to 2026-11-15 (`tools/cargo-test-m77.log` … `cargo-test-t27.log`), against
3 208 `LNK4099` lines in the same run, in a crate no current card edits. Ignore both;
they do not affect the build. A gate that says "0 warnings" means **0 non-linker**
warning lines, and a clippy number is only trustworthy after
`cargo clean -p goon-core -p goonflow-desktop`. Grep test runs with e.g.
`Select-String -Pattern 'test result|error'` instead of reading raw tails.

A plan document ages by line number. `docs/plan/*.md` cite code as
`file.rs:1200–1219`, and any merge that inserts lines turns those into claims
that are quietly wrong, so the drift is measured rather than guessed at:
`node tools/plan-refs.js [file…]` reads every `path:line[-line]` citation in a
markdown file, resolves the file, opens the cited range, and reports each
citation in four **counted** states — definition in range, name in range only,
**FAILED** (the file and range are real but the symbol is not there, and where
it really lives is printed), and NOT MEASURED (file unresolvable or ambiguous,
range past the end of the file, or no symbol claim attached to the citation) —
exiting `0`/`1`/`4` on the same convention as `tools/check-report.ps1`.
Measured at `main` `342dcde`: **354 citations across `docs/plan` — 19
definition-in-range, 16 name-in-range, 110 FAILED, 209 NOT MEASURED**; the
FAILED ones are mostly the pre-#76 filter world (`db::list_items`,
`db::ListQuery`, `db::source_stats`, `db::top_tags`, `db::counts_by_status`
have no definition anywhere in the tree). A plan document records the state it
surveyed, so the honest fix is to say **which** state that was rather than
repaint the numbers onto the current tree — see the banner on
`docs/plan/76-map.md`.

### dav1d, the AVIF decoder (#52)

`crates/goon-core/Cargo.toml` turns on `image`'s `avif-native` feature, so an
AVIF cover stops being "stored verbatim, no thumbnail" and gets a real tile.
That matters more than it sounds: #46/#50 measured f95zone answering
`content-type: image/avif` for a URL that ends in `.jpg` (see §6), and a live
f95 cover is 59 478 bytes of AVIF. The booru CDNs measured in #52 all answered
`image/jpeg` (e621 and yande.re have **zero** AVIF originals today), so f95 is
where AVIF comes from - which is also why asking the source for a sized variant
could not fix this. `image` 0.25.10 splits AVIF into two features and only one
of them reads files:

- `avif = ["dep:ravif", "dep:rgb"]` — **encode only**: ravif writes AV1/AVIF, it
  cannot decode them. Enabling `avif` alone buys nothing at import time.
- `avif-native = ["dep:mp4parse", "dep:dav1d"]` — **the decoder**: mp4parse reads
  the ISOBMFF/AVIF container, dav1d (C, VideoLAN) decodes the AV1 frame.

So there is now a C library in the link, and it has to be the *static* one.
`goon_core::media::thumbnailable` is the single place that says what this build
can decode; keep it truthful. HEIF/HEIC is **still not decodable** — this path is
AV1-in-AVIF, HEVC-in-HEIF is a different container and codec, and dav1d has no
HEVC decoder — so `image/heif` must stay out of `thumbnailable` and the ingest
report must keep its "stored as-is, this type cannot be decoded" line.

**Why the environment variables exist.** `dav1d-sys` 0.8.3 contains no C source;
it is a `system-deps` binding whose `build.rs` probes `dav1d >= 1.3.0` with
pkg-config, and only falls back to cloning dav1d (its `build.rs` pins tag 1.5.0)
and building it with meson + ninja. Both routes fail here: the only `pkg-config`
on PATH is Strawberry Perl's (`C:\Strawberry\perl\bin\pkg-config.bat`, plus a
shebang-perl `pkg-config` beside it) — neither is a Win32 executable, so Rust's
`Command`/CreateProcess cannot exec it — and meson is not installed. So the
library is handed to the build explicitly, with exactly these five variables:

| Variable | What it does |
|---|---|
| `SYSTEM_DEPS_DAV1D_NO_PKG_CONFIG=1` | skips the pkg-config probe that cannot work here |
| `SYSTEM_DEPS_DAV1D_LIB=dav1d` | names the library to link (bare name, so `dav1d.lib`) |
| `SYSTEM_DEPS_DAV1D_SEARCH_NATIVE=<root>\lib` | folder holding `dav1d.lib` |
| `SYSTEM_DEPS_DAV1D_SEARCH_INCLUDE=<root>\include` | folder holding `include\dav1d\*.h` |
| `SYSTEM_DEPS_DAV1D_LINK=static` | forces a static link — import lib + DLL is not an option |

**Getting dav1d (pick one):**

1. `vcpkg install dav1d:x64-windows-static` (**static triplet, not the default
   `x64-windows`**), then copy `installed\x64-windows-static\include\dav1d` and
   `installed\x64-windows-static\lib\dav1d.lib` into
   `%LOCALAPPDATA%\goonflow-build\dav1d-x64-static`, keeping the `include\` +
   `lib\` layout. That is what this machine holds: dav1d 1.5.4, `lib\dav1d.lib`
   8 110 908 bytes.
2. Any prebuilt static dav1d `>= 1.3` — set `GOON_DAV1D_DIR` to its root (the
   folder with `include\` and `lib\` in it).

**What `tools\dev-env.ps1` does for you.** It resolves the dav1d root as
`GOON_DAV1D_DIR` when set, and otherwise uses
`%LOCALAPPDATA%\goonflow-build\dav1d-x64-static`; if `lib\dav1d.lib` **and**
`include\dav1d\dav1d.h` both exist it sets the five variables above from that
root (never overwriting one you exported yourself) and reports on its ready
line:

```
dev env ready: cl.exe=yes, perl=yes, nasm=yes, dav1d=static
```

When the two files are missing it does not go quiet: the ready line says
`dav1d=missing` and an `!!!` block prints where it looked and the three fixes
(vcpkg static copy, `GOON_DAV1D_DIR`, or the five variables by hand). It sets
nothing in that case, so the next `cargo build` dies with dav1d-sys' own probe
error — read the `!!!` block rather than re-deriving the cause from cargo.

**Static, or the artifact is wrong.** The shipping rule is one portable exe with
no DLLs beside it (§8), so a shared dav1d — the `x64-windows` triplet, or someone
dropping `dav1d.dll` next to the exe — is not acceptable even if it links and
runs. Prove it after every release build:

```powershell
dumpbin /dependents target\release\GoonFlow.exe
```

Expected: only Windows system DLLs. Measured on `m14` (2026-11-11, AVIF
on): **31 distinct dependent DLLs, every one a Windows system DLL, no
`dav1d*.dll`**. A dav1d entry there means the build picked up a shared library
and the exe is no longer carryable.

**Measured cost** (2026-11, release build, so nobody re-measures it):

- `target\release\GoonFlow.exe` grows **+2 273 792 bytes** (m13 → m14:
  21 108 224 → 23 382 016);
- `cargo tree -p goon-core`: **57 → 85 packages** (the toml/system-deps half is
  build-time only);
- dav1d decode alone: **2.5 ms** for a 706 B / 360x240 AVIF, **11.6 ms** for a
  50 101 B / 1600x1067 one;
- the whole `put_thumbnail` path on those files: **~7-21 ms**, output ~**14 KB**;
- what it bought, end to end: the live f95 probe's cover is 59 478 bytes of AVIF
  and now yields a thumbnail instead of a "cannot decode" note (TESTING §1).

**Licences for the new code.** DESIGN D5 keeps the project MIT; there is no
NOTICE file in the repo yet, so README's *Privacy & legal* section names dav1d
(BSD-2-Clause), dav1d-sys (MIT) and mp4parse (MPL-2.0) as the statically linked
parts. When a NOTICE lands, these are the lines it needs.
The crate licences were read off the vendored manifests under
`%USERPROFILE%\.cargo\registry\src\index.crates.io-*\<crate>\Cargo.toml`
(dav1d-sys-0.8.3, dav1d-0.11.1, mp4parse-0.17.0, av-data-0.4.4,
bitreader-0.3.11); dav1d's own BSD-2-Clause terms were read from the copyright
block in the installed `include\dav1d\version.h` rather than from the web:

| Component | Licence |
|---|---|
| dav1d 1.5.4 (C library, statically linked) | BSD-2-Clause |
| dav1d-sys 0.8.3, dav1d 0.11.1 (rust-av FFI bindings) | MIT |
| mp4parse 0.17.0 (ISOBMFF/AVIF container parser) | MPL-2.0 |
| av-data 0.4.4 (shared codec data types) | MIT |
| bitreader 0.3.11 | MIT OR Apache-2.0 |

MPL-2.0 is file-level copyleft, which is fine as long as mp4parse stays an
unmodified dependency — another reason not to vendor-patch it into `goon-core`.

### Frontend
```powershell
cd apps\desktop
npm install
npm install-scripts approve esbuild   # npm ≥ 12 blocks postinstall by default
npm run dev          # vite only (http://localhost:1420)
npm run tauri dev    # full app, hot reload
npm run build        # production bundle to dist/
npm run tauri build  # release exe + installers (see §8)
```

### Formatting: this tree is not rustfmt-2021-canonical

The workspace is `edition = "2021"` (`Cargo.toml:12`) and has no `rustfmt.toml`, but
`cookies.rs`, `http.rs`, `ingest.rs`, `media.rs` and `video.rs` are hand-flowed wider than
rustfmt's default **on purpose**, and test modules are left flowed by the same choice — so
`cargo fmt --all -- --check` is not clean on `main` and is not expected to become clean.
The gate is `rustfmt --edition 2021 --config skip_children=true` over **the files a change
touches** (settled as ruling 2 of the S6 acceptance, which considered and rejected a
whole-tree style commit: a 470-line reflow in a query-box stage's push is exactly the noise
that hides the change a reviewer came to read). See TESTING §"the gate list" for the trap
this creates — rustfmt on the crate root rewrites its siblings.

## 2. Repo layout

```
crates/
  vault/        crypto core: Argon2id KDF → XChaCha20-Poly1305-wrapped data key
                → SQLCipher PRAGMA key; nuke = shred keyfile first, then files
  locator/      flow.cfg pointer + volume-label resolution (drive-letter agnostic)
  goon-core/    domain model, SQLite schema, media pipeline (thumbnail gen,
                sha256 dedup, BLOB storage)
  goonflow-mcp/ #134: the MCP sidecar as its own exe — stdio MCP, a pointer file,
                tools/list generated from tauri::generate_handler!, every failure
                named in words. A dev-dependency of the desktop crate, never in
                the release binary
apps/desktop/
  src/          Svelte 5 (runes) + Vite frontend
    views/      LibraryView (tab shell) + GamesView / MediaView (separate views)
    components/ TileGrid, ItemEditor, Viewer (#21 full-res viewer + slideshow),
                ActivityBar, ClipDialog, SettingsPanel, ConfirmDialog, Toasts
    lib/        api.ts (command bindings), activity.svelte.ts (job polling store)
  src-tauri/
    src/
      lib.rs        AppState, vault lifecycle commands, all tauri commands
      jobs.rs       job registry: progress, cancellation, one job per kind
      queue.rs      #15: per-site rate lanes shared by every network fetch
      http.rs       #24: single reqwest client policy (vault proxy_url)
      extract.rs    #17, #137: zip or rar → launchable game folder (safe_join guards)
      mods.rs       #25: tool launch recipes (mtool/cheat/other, {game} arg)
      launcher.rs   #18: engine-aware game-launch resolution + spawn
      video.rs      #16: opt-in vault video storage (cap, job, first-frame)
      videothumb.rs #16: first-frame grabs via the Windows Shell thumbnail handler
      companion.rs  127.0.0.1 axum API: handshake + ping + real /api/clip (#19)
      mcp_pointer.rs #134: the MCP pointer file — written while the vault is open
                and the MCP setting is on, deleted on lock, panic key, toggle off,
                exit
      ingest.rs     DESIGN §6: one clip pipeline — classify(url) → fetch_meta → store
      importer.rs   D13: game-folder scan, engine fingerprinting, image import
      bookmarks.rs  D13: Netscape bookmark parse + polite per-site enrichment
    capabilities/   Tauri 2 permission sets (core + dialog + opener)
extensions/
  goonflow-clip/    #19 MV3 browser extension (manifest, background, options)
tools/
  dev-env.ps1       MSVC/toolchain env import (+ the static dav1d vars for #52)
  run-test.ps1      dev-env + cargo test --workspace, log + summary file
  run-clippy.ps1    dev-env + cargo clippy --workspace --all-targets
  run-release.ps1   dev-env + release build, writes size/sha256 evidence, plus a
                    sha256 per embedded frontend asset (tools\last-build-assets.txt,
                    `path bytes sha256`, LF) and an aggregate digest, so an artifact's
                    UI is named by digest and not only by bundle filename (#80)
  verify-artifact.ps1  runs the live checks against the built exe as a set, reporting
                    every check PASS / FAIL / NOT MEASURED and counting the three
                    separately - a check that did not run is never a green line
  smoke-release.ps1 launches the exe (-Exe to choose it), checks the companion
                    handshake, closes it (run after every tauri build); fails unless
                    the handshake names the app and reports the vault locked, and will
                    not run beside a GoonFlow instance it did not start
  close-exit-test.ps1 live check for #41: close exits, panic tap hides, a second
                    launch hands off to the running instance (sandboxed exe copy);
                    per-question verdicts, and it will not run beside a foreign instance
  window-probe.ps1  every top-level window of a running instance with size +
                    WS_EX styles — for "is there a phantom/hidden window?" bugs
  make-icon.ps1     regenerates src-tauri/icons
```

## 3. Data model cheat sheet (`goon-core/src/db.rs`)

- `items` — one row per tracked thing. `kind`: game/gallery/post. `status`:
  pipeline stage (seen/tracking/wishlist/downloaded/played). `version` is a
  first-class column. **Completion is NOT a status** — it's a `user_status`
  tag (D9): exactly one per item, e.g. `complete` (green, priority 100).
  Media items never get it (D16 — enforced in the editor UI). `launch_path`
  (v4) is the optional per-game launcher override for #18. `last_launched` (v17, #125) is the
  whole second **this app** last spawned that game, NULL until it does. `db::mark_launched` is
  its only writer, called on the line after `spawn()` returns: a child that dies at once counts,
  a plan that never spawned records nothing, and a game opened by hand outside the app stays
  NULL. A launch never moves `updated_at` — openings are not edits, so `sort:updated` and the
  `updated:` predicate keep reporting edits. What the column does to the grid's order, and why
  it has no index, is invariant 46's.
  `match_suggestions` (v5) stores proposed online matches per item:
  `(item_id, site, url)` unique, title + confidence + found_at; rows cascade
  with the item.
- `sources` — many→one to items; `UNIQUE(site, url)`; `site='local'` +
  `file:///…` url for imported games, **local media bookmarks and `+ Video`
   entries**; the `raw` column exists in the table but **no code writes it**, so the
   selector-rot snapshot recovery is planned (M3), not available.
  that unique key, `merge_items` moves sources with `UPDATE OR IGNORE` (a copy
  would collide with the keeper's own rows). `delete_source(item_id, row_id)`
  detaches one link from the item editor.
- `tags`/`tag_types`/`item_tags` — types 1 `user_status`, 2 `site_flag`,
  3 `content`, 4 `extension` (v10, #76: what the file calls itself). A tag row
  is *(site, name)* with `ns` and `fold` derived from the name (v10): e-hentai's
  `female:big_breasts` and gelbooru's `big_breasts` are two rows whose `fold` is
  the same, which is what one bare token matches. `site = ''` means "the user
  typed it / provenance unknown" — the backfill never guesses a site.
  `tag_get_or_create_site` is the write path (`tag_get_or_create` is the `''`
  case); `add_item_tag` / `remove_item_tag` are the editor's paths and
  `top_tags_matching` is the read behind the candidate rows the query box offers —
  counted through the query already typed, never vault-wide (invariant 37).
- `media` — thumbnails (`kind='thumb'`, one per item, replaced on update) and
  originals (`kind='full'`, `kind='video'`), content-hash deduped BLOBs. Keeping
  them in the DB keeps the wipe story to "shred one directory". Media dupe suggestions
  (`pairing_suggestions(conn, Some("media"))`) pair *different items sharing
  one stored hash* — titles are useless for `1000000000000.jpg`.
  v10 adds the **facts** the filter's meta predicates read: `bytes` (written by
  every writer, backfilled as `length(data)` — measured exact under SQLCipher,
  TESTING item 40), `duration_ms` (NULL until the facts probe measures it),
  `animated` (read from the container: gif frame count, PNG `acTL`, WebP
  `ANMF`) and `probed_at` — the marker that says a container has already been
  asked about this row, including when it answered nothing. A thumb row gets
  `bytes` but never `animated`: a re-encoded tile says nothing about the
  original. `db::refine_stored_facts(conn, limit)` is the bounded, resumable
  pass that measures those facts: a `full` row is read whole (its animation
  answer is not in its header — a head-capped gif can misreport motion, which is
  inventing a fact), a `video` row in **at most two `substr` slices**, the second
  one the tail when `moov` sits after `mdat`. v11 adds `probe_note`: the
  one-sentence reason a row's facts are still NULL ("read the stored bytes; the
  container answered nothing"), stored because the job's own note is gone the
  moment the job ends. Nothing about this runs inside the migration: it is the
  *Measure my files* job, with progress, Stop, and a resume marker (D15).
  Measured at 1 000 rows in the S1 follow-up (0.014-0.19 ms/row) and at
  7 280 rows in stage S7, where the same pass costs **27 s** while an identical
  one-update-per-row loop in autocommit costs 74.6 s and the same updates inside one
  transaction cost 133 ms — the pass is dominated by per-row statement and commit work,
  not by container parsing (360 ms of slice reads). The three numbers do not add up to
  each other, and TESTING item 52 says so out loud rather than quoting one of them as
  the truth: a batch transaction is the next stage's performance work, and it is
  recorded, not guessed.
  A `video` row reaches the player as windows over the session media stream
  (`media_serve::Session`, invariant 48), not as one inline body: the page gets the row's
  size and a loopback url, and the stream answers one 4 MiB window per request.
- `sources` v10 fact columns — `bytes`, `duration_ms`, `width`, `height`,
  `probed_at`, and v11's `probe_note`: the same facts for a file the vault does
  **not** hold (a `file:///` path `stat`ed and cached, or a link measured by at
  most two `Range:` reads). Written by the facts job's disk and link passes;
  NULL means unprobed and never matches. `probed_at` is stamped even when nothing
  was answered, which is what makes "asked and refused" different from "never
  asked" and what keeps a cancelled sweep from re-asking a refusing host.
- v11 partial indexes `media_pending_probe_idx` / `sources_pending_probe_idx` —
  `WHERE probed_at IS NULL`, so `facts_pending` / `pending_sources` are a seek
  into the un-measured rows rather than a scan of a library that was measured
  long ago.
- **v12 fact-key columns** (#97) — `items.fact_bytes`, `fact_duration_ms`, `fact_width`,
  `fact_source`: the four keys a typed `sort:` orders by, stored instead of re-evaluated
  per row. Each holds exactly what `query::fact_key` / `query::source_key` spell (the
  two-arm `MAX`/`MIN` over the `media` originals and the `sources` measurements), and the
  `fact_keys_media_*` / `fact_keys_sources_*` triggers re-evaluate that same string
  whenever a fact row is written, so no write site has to remember a refresh and a
  thumbnail write is skipped by the same original-row rule the definition uses. They are
  derived state, not a second source of truth: the trigger body *is* the definition (a
  test pins the column against it row by row), a sort reads the column, and a filter
  reads it only for the comparison a maximum can answer — `>` and `>=`, since #104 — with
  every other comparison still reading the definition. NULL still means "nobody measured
  this" (invariant 27).
- **v13 fact-order indexes** (#97) — eight of them: `items_fact_bytes_*`,
  `fact_duration_ms_*`, `fact_width_*`, `fact_source_*`, one `_asc_idx` and one `_desc_idx`
  over each. Each index is one typed order's own term list, built by
  `query::Sort::index_terms` — the same list `Sort::order_clause` joins with `", "` — so an
  index cannot drift from the order it was made for. Both directions of every key, because
  an index answers one direction only: with just the default one present, the reversed order
  plans onto the wrong-direction index and sorts anyway
  (`USE TEMP B-TREE FOR LAST 2 TERMS OF ORDER BY`, 186 ms against 37 ms with no index at
  100 k). Like the columns they cover, they are derived state: dropping all eight answers
  the same rows in the same order, which is a test rather than a claim, and the migration
  runs no `ANALYZE` because the planner uses these indexes with no statistics at all.
- `site_settings` (v2) — per site: `enabled`, `cookie`, `rate_ms`. Read with
  `site_enabled(conn, site, default)` — the default differs per site (repack
  mirrors ship **off**, D8), so never assume `true`.
- `updates` (v2) — the change feed: `record_update` + `list_updates`;
  `update_targets` picks the game rows worth re-visiting (dlsite/f95 sources,
  non-DNF statuses).
- `mods` (v6, +`status`/`manifest` in v7) — per-game launch/deploy recipes
  (#25): `kind` mtool/cheat/dll/other, `path`, `args` (`{game}` placeholder),
  `status` linked/applied, `manifest` = deployed files as JSON (path + sha256).
  Cascades with the item.
- `pair_dismissals` (v8) — "Keep both" (#31): `a_id`/`b_id` + `dismissed_at`,
  stored canonically (smaller id first) so `dismiss_pair` is symmetric and
  `pairing_suggestions` can skip a pair the user already judged. Deleting/
  merging either item drops the row; the items themselves are never touched.
- `source_images` (v9, #53) — the pictures a source page **offered**, one row per
  url: `item_id`, `url` (unique per item), `found_at`, `stored_at`. They are
  candidates, never downloads: the fetch remembers urls, the user stores one at a
  time (`store_picture` sets `stored_at`). A site's art host gives out a
  per-request url (e-hentai's `keystamp`, f95's signed attachment link), so the
  **page or attachment link** is the thing worth keeping and re-resolving.
- **Game dupe suggestions** are `pairing_key(title)` equality (brackets and
  punctuation stripped, so `Summer Witch` matches `Summer Witch [v0.12] [renpy]`)
  with two guards from #47: `title_is_placeholder` skips titles that name the
  *tool* rather than the game (`mmnz-game` — what RPG Maker's `System.json`
  `gameTitle` and repack installers leave behind — plus `game`, `demo`, `sample`,
  `untitled`, `new folder`), and a bucket emits cross-site pairs before same-site
  ones and stops at 12 rows, so one shared title cannot produce N·(N-1)/2 noise.
  If you really do have more than a dozen games under one title, the rest are
  paired by hand from the item editor.
- **The query box's grammar** is `goon-core/src/query.rs` (#76 stage S2): a pure
  parser (`parse(text, Scope::Media|Games)` → `Query` of `Term`s, each keeping the
  exact text it came from, which is what the chip row shows) plus a planner
  (`Query::plan()` → `Plan { sql, params, unmeasured }` — one `WHERE` body of
  AND-ed fragments with `?` marks and the values for them, never a string-built
  query). The module holds no connection and writes nothing: the box's text is
  session state (invariant 28).
  Keywords are a **closed, code-owned set** (`KEYWORDS`), reserved whatever the
  value is, because that is the anti-import guarantee: a tag whose name really
  starts with a keyword is reached with `tag:"ext:something"`. Closed value sets
  are `type:` (video/image/gif), `has:` (thumb/tags), `stored:`
  (vault/disk/**local-only**/link — `local-only` is the old #40 "local only" queue
  one to one: a local source *and* no source from any other site, because a
  preset that silently widened that queue is what the rulings forbid) and
  `status:` (the five `model::Status` stages, and the **only** Games-only word:
  `circle:`/`rating:` are valid in both views, as plan §4's table says, since the
  columns are on the shared `items` row). `source:` and `ext:` take any slug,
  since their vocabulary is the vault's (invariant 10), and `id:` takes an id in
  the shape the app mints (`new_id`: `c-`/`g-`/`i-`/`v-`/`b-` plus 20 hex digits —
  the plan's `id:<ulid>` sketch was corrected against the code, since every real
  id contains a hyphen). A quoted token on its own is the free-text search over
  `title` or `circle` — the same pair the old search box read, so replacing that
  box costs no capability. Every spelling of a comparison parses (`size>100mb`,
  `size:>100mb`, plan §4's colon-free `rating=3`), while `size-ish` and `id#3`
  stay literal tags. Six things the SQL has to get right:

  * timestamps are TEXT epoch seconds, so date predicates compare
    `CAST(created_at AS INTEGER)` against an epoch the **parser** computed
    (`'999999999' > '1000000000'` is true as text, false as numbers). The `CAST`
    defeats any index on the stamps, so a date window is a scan of `items` —
    measured by `filter_scale_probe`, and cheap enough at 100k to accept;
  * **a day is a UTC day**: `added:2026-11-01` is `[1793491200, 1793577600)`,
    because the same query text has to select the same rows on every machine (a
    per-machine day boundary would make the tests machine-dependent and a
    restore-from-export answer differently). The words the user sees say "UTC
    day"; there is no timezone database in this crate and none is wanted. Years
    are four digits and the epoch arithmetic is `checked_*`, because a 12-digit
    year used to overflow — a panic under `cargo test`, a wrapped epoch in
    release;
  * sizes are **1024-based**, so `size>100mb` is `size>104857600`: the number the
    grid and Explorer print beside the same file is the number the filter must
    agree with;
  * every fact predicate reads `media.kind IN ('full','video')`, never a `thumb`
    row, so a 360 px tile is never what `width>1200` measured (invariant 27), and
    every media predicate is `EXISTS`-shaped rather than a `JOIN media`: one item
    has `thumb`/`full`/`video` rows, and a join would multiply both the grid page
    and the paired `COUNT(*)`;
  * **a negated fact is not `NOT (…)`**: `-size>1gb` plans the contrary
    measurement (`bytes <= ?`), because `NOT (bytes > ?)` is true for a fact
    nobody ever measured — "un-measured" is not the same fact as "small". Tag,
    source, `has:`, `stored:` and date negations *are* plain complements, because
    there is no unknown behind them;
  * the `Plan` reports which probe-only columns its own fragments read
    (`Plan::unmeasured`, `Plan::needs_facts()`), and `FACTS_PENDING_SQL`,
    `SOURCE_FACTS_SEEN_SQL` and `EXTENSION_TAGS_SEEN_SQL` ask the vault in one
    cheap read whether it holds them — so stage S5 can answer "not measured yet ·
    measure my files" instead of a `0 matches` that reads like an answer. The
    same rule as #38's three-state verdict and #65's `? px`.

  A bad query is a `ParseError` value (inline form state, never a toast): bad
  units, a negative pixel count, a length that would overflow, more than
  `MAX_TERMS` terms or `MAX_INPUT_CHARS` characters (past which SQLite would
  answer with a prepare error instead), an empty `""`, and control, bidi or
  invisible-format characters inside a term — including a dash or colon
  lookalike, because an en dash is not the `-` that negates a term. Inside quotes
  the text is data, so a scraped title's soft hyphen stays reachable. Tags stay
  **binary and case-sensitive** (`t.fold = ?`, so `Big_Breasts` finds nothing)
  while the title `LIKE` is not: deliberate, and stage S5's placeholder has to
  say so. `ingest::VIDEO_EXTS` **is** this module's `VIDEO_EXTS` — one list, or
  `type:video` would miss what the importer accepted.
- **Running the query box** (stage S3) has exactly one place where a query-shaped
  read builds SQL: `db::planned_where(scope, plan)`, which ANDs the **view's** own
  `kind` scope with the planned body in parentheses. Every reader goes through it:
  `search_items` (a page plus its paired total), `count_matches` (the total alone),
  `search_item_ids` (every matching id, no `LIMIT` — what "select all" means once
  the grid is a query), `top_tags_matching`, `counts_by_site_matching` and
  `status_counts_matching` (the tag cloud, the site counts and the five pipeline stages
  **of the current result**, so a candidate row can never offer a term the query already
  excluded and a stage count can never describe a grid it is not counting). Two reasons
  that one function matters. The
  library kept three hand-written copies of the same sentence — `list_items`,
  `source_stats`, `games_needing_match` — and they had already drifted; stage S6
  deleted the first two, and the third is left alone on purpose: it is the online
  matching job choosing its own candidates, not a grid showing someone's query. And the
  **scope is SQL, not a UI convention**: a games plan run through the media scope
  matches nothing, so D14 cannot be bypassed by a caller that forgot to check.

  `SearchPage { items, total, needs_facts }` is what the grid gets. `total` is the
  whole result, never the page — the old grid capped both numbers at `limit`
  without saying so, which is what plan §9 meant by "there is no server-side
  *everything matching this query*" (rulings C). `needs_facts` is
  `Plan::needs_facts()` riding along, so a `0 matches` from `size>1gb` renders as
  "not measured yet · measure my files" (invariant 27) instead of as an answer.

  Ordering is `db::GRID_ORDER` = `updated_at DESC, items.id`, which #90 made the
  **default**: a `sort:` term asks for another order, and `Plan::order()` answers which
  one it is. The `id` is not decoration: an importer stamps a batch of items with the
  same second, and with no tie-break the page-1 and page-2 sorts are independent, so a
  paged read repeats one row and silently drops another — and no cursor could name a
  position to resume after. That order is one string used by the page, by
  `search_item_ids` and by `filter_scale_probe`, so the three cannot drift into three
  different orders, and `db::AFTER_CURSOR` is its cursor form: `<` on the stamp (DESC),
  `>` on the id inside the tie (ASC). Compare in any other way and paging skips or
  repeats rows at exactly the ties the tie-break exists for. SQLite's row-value form —
  `(updated_at, id) < (?, ?)` — is the tempting shorthand and it is **wrong** for this
  order, because a row value compares every component in the same direction while the
  grid runs its two halves opposite ways;
  `a_row_value_cursor_is_the_wrong_comparison_for_a_mixed_direction_order` shows it
  dropping a row out of a batch stamped in one second.

  #90 made the order something the box can say — `sort:title sort:size:asc`. The plan
  carries it (`Plan::sort`) and three readers take that one value: the page, the
  select-all id list and `filter_scale_probe`'s counter-example, so a typed order cannot
  leave one of them behind. `Sort::order_clause(Sort::GRID)` is `GRID_ORDER`, pinned by
  `the_grid_order_is_the_generated_sort_clause` so the default cannot drift from the
  generated clause, and `AFTER_CURSOR` is the generated cursor for that same default —
  byte for byte, binds in the same order — pinned by
  `the_default_cursor_is_what_after_clause_builds`. #125 added a second order beside these two:
  `db::GAMES_ORDER`, which the games grid runs. `the_games_grid_order_is_the_generated_sort_clause`
  pins that string, the media view's unchanged `GRID_ORDER`, and the page statements production runs;
  which order a view runs is one function's decision (`db::view_order`, invariant 46).

  The grid orders the stamp **as stored** (TEXT), the `added:` / `updated:` predicates
  compare `CAST(updated_at AS INTEGER)`, and the cursor compares the same TEXT the
  `ORDER BY` sorts. Those are one and the same order only while every stamp has one
  width, which is what `now_epoch_text()` writes: epoch seconds, ten digits from 2001
  to 2286. If a stamp format ever changes, the `ORDER BY`, the cursor and the date
  predicates change **together**, or paging sorts rows into an order the next page
  cannot resume from; `the_stamp_is_one_width_so_the_text_order_and_the_numeric_order_agree`
  is the check that notices, and it demonstrates the disagreement on a mixed-width
  fixture. That is also why the page may not `CAST` inside the `ORDER BY` the way the
  predicate does: it would trade `items_updated_idx`, the index the page walks, for a
  sort of the whole table.

  Both are gone as of stage S6, in one commit: `list_items`, `source_stats`,
  `counts_by_status`, `SourceStats`, `ListQuery` and the `tag`/`site`/`source` facet
  arguments were deleted in the same change that put `search_items("games", …)` and
  `status:` where the games rails were, because a facet that silently stops filtering
  is worse than one that is still there. What survives of them is a **frozen copy of
  their SQL** behind `#[cfg(test)]` — `db::legacy_grid_rows` and `db::legacy_ids` —
  whose only job is to pin that the grammar answers the rows those rails and the old
  client-side `filtered` hack answered, including the status value the hack did not
  know. A frozen copy inside the test module cannot start serving a view; a second live
  reader can, which is the thing that went wrong in the first place.

- **The query box on the wire** (stage S4) is three commands and two new arguments:
  `search_items(view, query, limit, after, with_count)` → `SearchPage`,
  `search_item_ids(view, query)` → `Vec<String>`, and
  `filter_suggest(view, text, limit)` → `SuggestAnswer { rows, typing }`, all in `lib.rs`
  behind `planned_query(view, text)`, which is deliberately the **only** place a command
  may turn a view word and box text into a plan. `typing` is whether the box is holding a
  token being typed, and it is what lets the answer say *nothing starts with X* instead of
  going silent (#95): a row list cannot tell "no candidates" from "not asked". They are the
  only grid reads now: the
  media view came onto them in stage S5 and the games view in S6, each in the commit
  that deleted the read path it replaced (plan §5: one wire shape, no legacy branch).
  There is deliberately **no** stage-count or facet-count command beside them: those
  numbers live inside `filter_suggest`'s rows, counted over the query minus the token
  being typed (invariant 37), because a second wire carrying the same numbers is a
  badge above a filtered grid under another name.

  One keystroke of the tag read considers at most `SUGGEST_FAMILY_CAP` (**200**) fold
  families, taken in fold order. That number is measured, not taste: a prefix half the
  fixture's tag pool shares, typed on a base that already holds 64 092 items, cost a
  **p50 of 497 s** for one keystroke uncapped, against 4 912 ms for the whole-pool read
  this replaced (TESTING item 62). The cap bounds which families get ranked, never the
  count printed beside one, and `docs/USER-GUIDE.md` says out loud that a very broad
  prefix completes only part of the vocabulary.

  `with_count` defaults to `true`, and `false` answers with `total: null` instead of a
  number. That is a measured split, not a taste: the count is a second statement over
  the **whole** result, so at 100k items it costs 46-151 ms, against a page that is
  3 ms for a fact query and 196 ms for a dense tag (`filter_scale_probe`, TESTING item
  45).
  A box that re-runs per keystroke spends most of its time on the number the user has
  not asked for yet. `null` is the only honest spelling of "not counted" — as `0` it
  would read as an empty library, which is the same lie as a capped count (invariant
  27, pinned by `a_page_without_a_count_crosses_as_null_and_never_as_zero`).

  `after` is a `PageCursor { sort, keys, id }` — the sort keys of the last row the grid
  actually showed — and there is **no offset anywhere in the codebase**. An offset is
  a position in a list that a bulk action keeps changing: at 100k items, deleting
  20 000 matched rows and then reading "page 5" by offset lands **1 200 surviving
  rows past** where the user was, so those rows are never shown, while the cursor
  read lands on the first survivor after it (measured in `filter_scale_probe`,
  pinned by `a_bulk_delete_cannot_make_a_paged_grid_skip_rows`; open decision 10 is
  closed on those numbers, not on preference). A stamp crosses as the stored TEXT because
  that is what the grid orders by; a cursor that cast it would compare in one order and
  sort in another. #90 made that key a **list** and named the order it
  belongs to: `sort` is the order the keys were read from (`updated:desc`,
  `size:desc,title:asc`), and the backend mints the whole cursor from the row its own
  page ended on (`SearchPage.nextCursor`), because a `sort:` term can order the grid by a
  column the tile never prints. A cursor whose `sort` is not the order being read is not a
  position in it, so the read answers page 1.

  The view travels as a **word**, parsed by `query::Scope::parse_wire`: exactly
  `media` and `games` are legal and anything else is refused *naming both*, so a
  frontend typo fails loudly instead of quietly defaulting to one library. A
  `ParseError` crosses as its `message` string, because stage S5 shows it inline
  under the box as form state (invariant 24) — the offending token stays inside
  `ParseError` for a frontend that wants to underline it.

  Autocomplete is split the way the rest of the query path is: `query.rs` reads the
  half-typed token (`parse_suggestion` → `SuggestCtx`: the query without that token,
  the negated flag, the keyword, the value — no DB handle, invariant 28) and
  `db::suggest` counts the candidates **through the same readers the query itself
  runs** (`counts_by_site_matching` for `source:`, `top_tags_matching` for a bare
  word and for `ext:`). So the number beside a row is the number pressing Enter
  prints. A candidate that would leave the result empty is dropped — that is the
  dead-end chip the old rails were known for — while a grammar row keeps
  `count: null`, meaning "no honest number", never zero. `tag:`, `circle:` and every
  numeric keyword get **no** value completion at all: inventing a number or an id is
  invariant 27's lie. The one known cut is `ext:`, which reads the top-tag window
  and keeps the extension rows, so a rare extension may not surface until the
  prefix narrows.

  `add_item_tag` gained a `site` argument — the site that **spells this tag's name**
  (schema v10 `tags.site`). `tag_site_slug` normalises it and refuses anything not in
  `ingest::KNOWN_SITES`, because a made-up slug would become a `tags.site` row that
  `source:` can never reach (invariants 10 and 21); the write goes through
  `db::tag_get_or_create_site`. Keep the two provenances distinct: `tags.site` says
  who spells the **name**, the `sources` table says where the **item** came from, and
  `source:ehentai tag:"female:big_breasts"` only matches when both are true — the
  desktop test asserts a recorded tag site never fabricates an item source.

  `api.ts` mirrors all of it (`SearchPage`, `Suggestion`,
  `searchItems`/`searchItemIds`/`filterSuggest`, `addItemTag(…, site)`), camelCase
  fields over snake_case wire arguments (invariant 6).

- **Migrations**: `init_schema` seeds at v1 then runs ordered, idempotent
  `if v < N` steps up to `SCHEMA_VERSION` (in `goon-core/src/lib.rs`). v3 renames hosts-labeled sites
  from early field reports (`i` → `4chan`, `wimg` → `rule34`, `booru` →
  `allthefallen`); v4 adds `items.launch_path`; v5 `match_suggestions`; v6/v7
  the `mods` table and its deploy columns; v8 `pair_dismissals`; v9
  `source_images`; v10 (#76) rebuilds `tags` with provenance, adds the media and
  source fact columns (plus `media.probed_at`, the marker of which rows a
  container has answered for), seeds the `extension` tag type and creates the
  planner's indexes. v10 deliberately never reads a stored file: the facts that
  need the bytes come from `refine_stored_facts` as a background job (stage S7),
  so upgrading stays instant whatever the library size. v11 (#78) adds the probe
  note columns; v12 (#97) stores the four typed sort keys as `items` columns
  filled from `media` and `sources`, with the triggers that keep them current;
  v13 (#97) indexes each of those keys in both directions — the one step whose
  cost scales with the library (661 ms at 100 k items, `docs/TESTING.md` item 72),
  and it runs no `ANALYZE`, because the planner uses those indexes without
  statistics. v14 (#106) pads every stamp to `seconds.microseconds`; v15 (#107) re-derives
  `items.fact_source` as the item's first non-empty source URL; v16 (#109) keeps the tag count in
  `items.fact_tags`, with the triggers that hold it and the two indexes for its order; v17 (#125)
  adds `items.last_launched` — guarded `ALTER`, no `DEFAULT`, no index, so a game already in the
  vault is *never launched* rather than launched on 1 January 1970 and the step costs the migration
  nothing at any library size. v18 (#75) adds
   `media.path` — the bare name a file-class row's bytes are filed under inside the folder the user
   picked, NULL for a vault row whose `data` still holds the bytes: guarded `ALTER`, no `DEFAULT`
   (absent is the honest answer for a row that never left the vault, the same trick as v17), no
   index, and the step costs the migration nothing at any library size. Invariant 53 is the rule
   that ships with it. v19 (#112) adds `items.group_key` / `items.group_page` — the gallery a
   clipped e-hentai page belongs to and the page its link names, NULL for every row that is not
   one page of a gallery: guarded `ALTER`, no `DEFAULT` (a `''` would name a gallery the row
   never named), no index, no backfill, and the step again costs nothing at any library size.
   Invariant 46 says why that order ships without an index. The v10 tag
  rebuild is
  the one structural migration: it reuses every old tag id so `item_tags` never
  off for exactly the `DROP`/`RENAME` swap (a `DROP TABLE tags` would otherwise
  cascade every tag link away), followed by `PRAGMA foreign_key_check` to prove
  it did not. Any new schema change is a new numbered step — never edit the
  `CREATE TABLE` batch for existing columns.

## 4. Invariants (do not break without updating DESIGN.md)

1. **`PRAGMA key` before any query** on a SQLCipher connection (see
   `vault::open_db`); wrong key must surface as `InvalidPassphrase`, never as
   a silently-open empty DB. **Zeroize the PRAGMA string only after
   `execute_batch` returns** — wiping it first sends a degenerate key and
   silently disables real encryption (this exact bug happened during M0;
   `cargo run -p goon-vault --example sqlcipher_probe` is the fast check that
   the linked engine is genuinely SQLCipher and rejects wrong keys).
2. **Key hygiene**: `DataKey` is `Zeroize + ZeroizeOnDrop`; locking drops the
   `OpenedVault`, which closes the DB (WAL checkpoint) and wipes the key.
3. **Nuke order**: keyfile shredded first, then every file overwritten with
   random bytes and deleted, then pointer cleared. Never parallel with an open
   DB connection — close it first (Windows file locks).
4. **Companion API**: 127.0.0.1 only, random port, bearer token per session;
   `handshake` is the only unauthenticated route and returns no secrets.
5. **Portable state**: content stays in the vault folder; the only other write is
   `flow.cfg` beside the exe. No registry, no `%APPDATA%`. Since #61 the app's own directories are
   rooted beside the exe as well: `app_dirs::decide` probes `<exe dir>\app-data` **by writing a
   file in it** (a directory's read-only attribute does not stop writes, so the attribute is not the
   test), and when that succeeds sets `app > appDirectoriesOverride` (`Root`), which makes config,
   data and local data resolve there. Tauri's webview data dir *is* `path().app_local_data_dir()`
   (`manager/webview.rs:561-569`), so the WebView2 profile becomes `<exe dir>\app-data\EBWebView`
   — measured 166 files / 6 261 398 bytes on a scratch run (`%TEMP%\goon-dev\appdata9.log`) while
   `%LOCALAPPDATA%\<identifier>` stayed byte-identical and unwritten (516 files / 92 500 779 bytes
   and newest write `17:06:46` before that run, the same count and the same newest write after it).
   Afterwards the app folder held `GoonFlow.exe`, `app-data\`, `flow.cfg` and the vault, and nothing
   else. A folder that cannot be written is refused **visibly**: the override is left unset,
   `app_status.appData` answers `inside: false` with the OS's own reason, and the one sentence is on
   the create/reconnect screen, on the lock screen and in the top bar, with the folder named under
   *Settings → Where the app writes* (`tools\app-data-probe.js` measures both shapes, and shape B
   says the reason appears with the path in every one of those four places). The window's own `data_directory` config is not
   the lever: `WebviewBuilder::from_config` (tauri 2.12.5 `src/webview/mod.rs:398-430`) resolves it
   under `dirs::data_local_dir()/<label>/` and ignores an absolute path, so it cannot point at the
   app folder at all. The smoke test still finds the window as `dev.goonflow.desktop-siw`: that
   name comes from the identifier, not from where the bytes live.
6. **Frontend types mirror Rust serde** (`rename_all = "camelCase"`) — keep
   `src/lib/api.ts` in sync with command structs.
7. Importers are **best-effort, user-correctable**: never overwrite user edits
   on re-import; re-imports key off `source_exists(site, url)`.
8. **Jobs, not modal blocking**: anything that can outlive a click (bookmark /
   game / image import, update check) runs as a job (`jobs.rs`) — the command
   grabs a `JobHandle` via `Jobs::start(kind)` (refuses a second job of
   the same kind), the work loop calls `set_progress(done, total, current)` and
   checks `job.cancelled()` **per item**, and the command calls `job.finish()`.
   Long loops take the vault `Mutex` **per item, never for the whole batch**, so
   the grid keeps answering while an import is mid-flight, and re-check
   `inner.opened` each iteration — Lock/Nuke closes the vault underneath a
   running job and the loop must stop, not panic. Lock / Nuke / forget-pointer
   call `jobs.cancel_all()` **before** touching the vault; Nuke also
   `jobs.clear()` because job history contains URLs and paths.
9. **Views stay separate**: GamesView and MediaView share only components where
   it genuinely helps (`TileGrid`, `ItemEditor`, which hides the pipeline fields
   for media) and exactly one copy of the query-bar CSS, which lives in `app.css`
   rather than in a `<style>` block per view. `status:` is games-only grammar
   (`GAMES_ONLY_KEYWORDS`) and the update/dupe/match panels exist only in the
   Games view; the separation is enforced by `query::Scope` inside
   `planned_where`, so no helper can be shown the other view's rows by forgetting
   an argument — which is what `list_items(…, kind, site)` used to depend on, and that
   function is gone. `counts_by_site` still takes a `kind`, because the Settings panel
   asks a vault-wide question outside any query; the counts beside a grid are the
   query-shaped ones (`top_tags_matching`, `counts_by_site_matching`,
   `status_counts_matching`). `top_tags` is **gone** (ruling 1 of the S6 acceptance): it
   had no caller once S6 deleted the games tag cloud, and an unscoped tag-count command
   on the wire is exactly the thing invariant 37 exists to end. It survived S6 only so
   that commit stayed readable; its `TagCount` wire type went with it, and nothing may
   re-add a vault-wide tag count as a command. The tag rows the box offers carry their
   own counts, computed through `planned_where`.
10. **Site names come from `HOST_SUFFIXES`, never from a host label.** Early
    field reports got site "i" (from `i.4cdn.org`) and "wimg". Unknown hosts
    fall back to the *registrable domain*, and booru-CDN file links carrying a
    numeric query id (`?9000004`) route through the site API (`Mode::BooruId`)
    — pulling bytes from a CDN with the CDN as referer is what hotlink
    protection kills. `JobInfo.finished_at` exists so the ActivityBar can
    expire finished rows; don't remove it.
11. **One politeness ledger (`queue::SiteQueue`, #15).** Every network fetch —
    bookmark enrich, **clips** (#57), re-fetch, update checks, match search, the cookie
    probe, and the future M3 downloader -
    claims its slot with `state.queue.reserve(site, rate_ms, cancel).await`
    One slot covers a whole clip, not one request per clip (an f95 clip fetches its page
    plus up to three cover candidates) - the same compromise as enrich, and closing it
    means counting requests inside the fetchers.
    instead of tracking a private "last request per site" and sleeping inline.
    That guarantees spacing *across* concurrent jobs (two jobs hammering one
    booru was the old bug), keeps different sites progressing in parallel, and
    bails within ~100 ms of Stop. A cancelled wait leaves the lane advanced by
    at most one slot — harmless politeness, not rolled back. Lock/Nuke/
    forget-pointer also `queue.clear()`.
12. **Match suggestions are proposals, never actions (#14).** `match_suggestions`
    rows come from `ingest::find_matches`: DLsite full-text search is a POST to
    `www.dlsite.com/maniax/fs` (no public API; result anchors carry
    `product_id/RJ…` + `title="…"`), f95's XenForo `/search/search` is login-
    gated (403 without the saved cookie — say so, don't retry). Scoring is
    char-bigram Dice over bracket-stripped titles: floor 0.6, top 3 per game.
    Attaching = `add_source` + re-enrich, decided by the user in the Online
    matches panel. If live markup drifts, re-check with the ignored
    `match_live_search_smoke` test (`-- --ignored match_live`).
13. **Videos: link by default, BLOB only on explicit opt-in (D17/D18).** A
    stored video is one `media` row with kind='video' (hash-deduped), capped at
    512 MiB — enforced pre-download and again mid-stream. First frames come
    from the OS: `IShellItem.BindToHandler(BHID_ThumbnailHandler)` →
    `IThumbnailProvider.GetThumbnail` → `GetDIBits` into RGBA (the `windows`
    crate, gated `cfg(windows)`); never shell out to ffmpeg and never store
    raw frames. Shell handlers are COM — `first_frame` CoInitializes per call
    and tears down only what it initialized. A video item's thumbnail must
    never overwrite an existing site cover tile (only set when thumb is absent).
14. **Every networked path builds its client via `http::client_for(state, secs)`
    (#24).** The vault `meta` key `proxy_url` (plain KV — no schema bump) is
    read at client-build time, so a proxy change takes effect on the next
    job/command without a restart. Schemes accepted: http/https/socks4/
    socks5/socks5h (`set_proxy` validates before saving; the proxy travels
    with the vault, not the machine). reqwest's `socks` feature is what makes
    `socks5://127.0.0.1:9150` (Tor Browser) work. Never construct a bare
    `reqwest::Client` in a command path — that silently bypasses the proxy.
    `http::wiring_tests` proves the route with a local stub proxy (no network).
15. **Extraction (#17, rar added by #137) writes only inside the destination
    folder.** Entry names are pre-screened (`safe_join`: no `..`, no root, no
    drive prefix, no `:` and no trailing dot or space) *before* any byte is
    written, cancel/partial runs delete the folder they created, and the archive
    itself is never modified. A rar entry is read whole into memory, so its
    declared size is answered against `extract::MAX_RAR_EXTRACT_ENTRY_BYTES`
    before the read; a 7z (no reader in this build) and a split rar (volumes not
    joined) answer a refusal that names the archive instead of a partial folder.
    The extracted folder is attached as a `local` source; `local_source_path`
    prefers a folder/exe over a loose archive so the launcher sees the playable
    copy.
16. **One vault, one job ledger, one politeness ledger (#19).** The shareable
    `Core { inner, jobs, queue }` (Deref'd by `AppState`) is handed to both
    the tauri commands and the companion HTTP API, so a browser clip runs
    through the *exact* same `ingest::clip` path, the same single-vault lock,
    and the same site rate lanes as the `+ Clip URL` button. Never spin a
    second vault/job/queue inside a companion handler — take the shared `Core`
    clone. The companion token is per-run (rotates each launch). Every request the
    extension *makes* goes to `127.0.0.1`/`localhost`; its `host_permissions` also
    name the three cookie hand-off hosts (`f95zone.to`, `e-hentai.org`,
    `exhentai.org`) so the popup can read that browser's own jar on one deliberate
    click — no code in the extension sends anything to those hosts.
17. **Mods are thin launch recipes (D10, #25).** `mods.rs::recipe` only
    resolves what to *spawn* — the app never injects, wraps or patches a
    game, and never runs anything that isn't a user-registered `.exe` path.
    Kind semantics are fixed: `mtool` = tool exe + game exe as its one
    argument, `cheat` = start the tool (attaching stays the tool's job),
    `other` = stored args with `{game}` expansion. DLL deploy (`apply`) is
    the one file-writing path and it is guarded: entry names pre-screened
    (no escapes, no directory overwrites), originals moved to `*.flowbak`
    (never overwrite an existing flowbak), the manifest (paths + sha256)
    recorded on the row, mid-run failures roll back, `revert` restores, and
    an applied row can't be deleted until reverted. It lives in the same
    `mods` table (v7 columns) — no forked state.
18. **One lock path, one nuke path, armed before anything else (#23).** The
    panic hotkey handler calls `lock_core` — the exact Lock-button path
    (cancel jobs → clear lanes → drop conn+key → locked=true). The default
    key is registered right after the app is built, before vault/network code
    can fail; a stored custom key is added on unlock, validated by parsing
    before it is ever saved, and the default always stays armed. Hold ≥
    `PANIC_HOLD_MS` escalates via `nuke_core` — the same function the typed
    NUKE command uses, never a re-implementation — then scrubs and hides.
    Tap vs hold is a press/release state machine (`panic_hold` + `nuked`
    flags, OS auto-repeat must not fork a second episode). Escalation must
    *re-verify the physical key state* at the deadline (`GetAsyncKeyState`
    on the modifiers): global-hotkey synthesizes Windows Release events
    from a poll thread, so a dropped Release must never nuke by itself.
    Every episode bumps `panic_gen` and a watcher escalates only while it
    still owns the live generation — stale watchers cannot fire.
    `tools\panic-tap-test.ps1` / `panic-hold-test.ps1` / `panic-stale-test.ps1`
    prove the tap, hold and stale-watcher paths live against the release exe.
    The drill (`run_nuke_drill`) goes through `goon_vault::nuke` — the real
    path, not a mock — so a green drill means the real nuke works.
19. **Decoy chrome is exe-local plaintext that never holds a secret
    (#27).** `chrome.cfg` beside the exe = one sanitized line (control chars
    stripped, ≤64, re-checked on every read — `sanitize_chrome`). It may be
    read while locked (dressing the *locked* window is the point), so it must
    never gain anything but a display title. Renaming the exe/folder must
    keep working: everything resolves relative to `exe_dir`.
    `browser.cfg` (#101) joins that class of sibling plaintext: the chosen browser-profile folder, a
    waiting move, and the reason — three JSON keys a test pins, so no field can grow a secret.
20. **A launch recipe may only use an interface the tool really has (#33).**
    Probe, don't assume: NW.js `MToolClient` builds ship `nw.dll` +
    `package.json` next to `MTool.exe` and have no `argv` handling, so passing
    the game as an argument is a promise that cannot be kept. The recipe layer
    is therefore *game-side launcher → (NW.js) open tool + clipboard hand-off →
    native builds get the argument*, and the note says which branch ran. The
    app never writes into a third-party tool's own state (`gameLib/*.gljson`)
    to fake a capability: reverse-engineered side files break on the tool's
    next update and hide the real workflow from the user.
21. **Never resolve identity from a hash you cannot verify (#39).** A
    file-link → post upgrade is accepted only when the site's answer carries
    the same md5 *and* the same byte size as what was downloaded. Anything
    less stays "stored as-is, no post could be identified", which the user can
    see and fix — a confidently wrong source link is worse than an admitted
    empty one.
22. **A capability that failed to register must be visible, not assumed
    (#41).** The panic hotkey is the app's safety path; measured in the field,
    a second instance silently failed to register it (`HotKey already
    registered`) while the user believed they were protected. So
    `register_panic_keys` records the failure in `AppState::panic_fault`,
    `panic_status`/`panic_info` report `armed` + `fault`, and the library top
    bar shows a red *panic key NOT armed* pill plus an explainer strip. Pair
    this with single-instance (`tauri-plugin-single-instance`, first plugin in
    the chain): a second launch **reveals** the running instance — including a
    window hidden by a panic tap, which is the only way back if you forgot the
    hotkey — instead of forking a second app that could never own the key. Once
    a vault is open it also opens **one more window** on that core (#22),
    because re-running the exe is how a person reaches for a second window; with
    no vault open it stops at the reveal, since a second setup box or lock screen
    answers nothing. The window is built on a worker thread, not inside the
    callback: the callback runs in the event loop, and `build()` there is the
    wedge item 59 measured for `open_window`.
    Closing the window does quit the process (verified live,
    `tools/close-exit-test.ps1`); there is no tray icon on purpose, because
    permanent chrome contradicts DESIGN §9 deniability.

23. **The release exe must carry its own UI — measured, not assumed.** tauri's own
    build script sets `dev = !custom_protocol` (tauri-2.12.5 `build.rs:253`), and a
    window built in `dev` mode loads `build.devUrl` (`http://localhost:1420`) instead
    of the embedded assets. A `cargo build --release` of an app that never declares the
    `custom-protocol` feature therefore starts, gets its window, answers the companion
    API and still reacts to the panic key, while the screen shows WebView2's "Hmmm...
    can't reach this page / ERR_CONNECTION_REFUSED" — it only looks alive while a vite
    dev server happens to listen. So `apps/desktop/src-tauri/Cargo.toml` declares
    `default = ["custom-protocol"]`; `tools\run-release.ps1` builds the frontend before
    cargo (cargo never runs tauri's `beforeBuildCommand`) and touches
    `apps\desktop\dist` so cargo re-runs its codegen and re-embeds those bytes; and
    `tools\webview-embedded-test.ps1` (= `verify-artifact.ps1` step 0) opens a WebView2
    DevTools port, fails the artifact unless the page url is `http://tauri.localhost/`
    with the app's title, and fails it again if the hashed asset names in
    `dist\index.html` are not inside the binary.

24. **A message about something that just happened is a toast; only state stays in
    the panel (#62 and #38, 2026-11-15 review; the line and its click are #88,
    2026-12-20; the rework — one action, words that carry the warning — is #88
    again on 2026-12-21, measured in TESTING item 64).** The two bugs the report named were
    one structural mistake: a sentence sharing layout space with the thing it
    described. In the viewer the frame note was a flex sibling of the picture, so a
    stage showing a 6000 px frame spent its right third on the words "this build has
    no decoder for it" — and it showed for *every* picture, because that branch
    tested `shown`, the frame's metadata row, which is always present. On Settings the
    cookie verdict was a flex sibling of the paste box and its three buttons, so the
    box shrank to a stub and the text painted across Set/Check/Clear. Rules:

      * one-shot results (an image stored, a cookie forgotten, a merge, a scrub
        report, a refused launch, a frame this build cannot decode or a video too big
        for the player) go through `lib/toast.svelte.ts` — `info` / `warn` / `bad`,
        and `sticky()` for a result with numbers worth reading. They never live in a
        `*Msg` state var rendered as `<p class="report-inline">`.
      * **a toast's line is one line.** A run's report — a sentence carrying counts, or
        a list of per-item reasons — is not the line. The line names the outcome
        (`bulk store: stopped`, never `stored 1 — stopped after 1 of 2 …`), and the long
        text goes in `detail`, which is on screen only while that line is clicked. A
        detail is never appended to another run's detail: two runs of one kind answer
        separately, because the second run's numbers are not the first one's. And the
        shortened word never claims a clean finish it did not earn (#88's kick-back,
        2026-12-21: `bulk store: done` on screen for a run that refused six of nine,
        with only the border colour saying otherwise): a report shortened under a `warn`
        tone reads `done, with a warning`, and a view holding typed counts makes them
        the line (`bulk store: 1 stored, 1 refused, …`), the full sentence behind the
        click. The colour then decorates words that already say it.
      * **the answer modal holds one action, and its label is the action.** #88's other
        kick-back: *Dismiss* and *Close* were two buttons and nothing on screen said how
        they differed. Closing returns the toast to the stack and it leaves on its own;
        dismissal was never a choice the user needed. Backdrop and Escape close, as with
        every modal.
      * **the activity strip keeps unfinished work only.** A finished job is not a row
        that lingers and then expires; it is one answer in the stack. A view whose own
        command returns the run's sentence prints that answer and claims the job with
        `noteJobStart(kind, true)`. The claim marks that *job* as told on the snapshot
        where it first appears, and dies when it is seen finished, so a run of the same
        kind the app did not start - a clip from the browser extension - is still
        announced by the strip, and an action that started no job (a refusal, a dedup)
        leaves no claim behind to hush a later one. One answer per action also means no
        view prints a "this has begun" toast beside the strip row that already says the
        run is going on: what the pre-flight toast used to explain goes into the
        button's tooltip instead. Measured: the bulk store's single answer is pinned by
        `tools\bulk-store-probe.js` (*one answer in the stack, not two*), and a claimed
        run started elsewhere is pinned by `tools\filter-ui-probe.js` (*a claimed run
        answers once, in the stack*: two tiles, *Re-fetch*, and the stack gained the
        view's own `re-fetched …` line with no `re-fetching: done` beside it). The kinds
        behind a native file dialog (+ Images, + Video, + Bookmarks, + Game) and the two
        that reach the network (update check, match search) cannot be pressed offline, so
        those are **not measured**.
      * persistent **state** stays inline and un-dismissed: a site switched off, the
        panic key not armed, a per-site cookie verdict, a value a form refuses
        (`ClipDialog`'s `error`, `ItemEditor`'s field validation). State must still
        be readable a minute later, a toast does not have to be.
      * `endVaultSession()` calls `clearToasts()` next to `clearMediaCache()`: a
        toast can name an item, a site or a path, so it dies with the session like
        every other decrypted string. Nothing here is persisted anywhere. A toast's
        detail is never written to a file or a log either.
25. **A file request carries the referer of the origin that **names the file**,
    never the app's site key (#64, measured 2026-11-25).**
`store_video` used to send `REFERER: https://{site}` where `site` is
    the **key** the `sources` row stores (`rule34`), which is not a hostname. Replay
    with this app's own client (`http::live_probe`):

      ```text
      referer https://rule34                403 text/html 77 684 B  (Rule34.xxx CAPTCHA)
      referer https://ahri2mp4.rule34.xxx   200 video/mp4 59 083 373 B
      referer https://rule34.xxx            200 video/mp4 59 083 373 B
      referer (none)                        200 video/mp4 59 083 373 B
      ```

    rule34's hotlink check answers the site-key shape with `302 ->
    hl.rule34.xxx/public/hotlink.php`, and following that hop lands on a
    CAPTCHA page whose status is 403 - the `http 403 Forbidden` the report
    named, for a file that plays in a browser. Note this does **not** reverse
    item 10 for images (`wimg.rule34.xxx` answers `200 image/jpeg` to both the
    CDN and the site referer); hosts validate differently per route, so re-measure
    rather than generalise. Two rules follow: a download error must name the host
    that answered, the status, and where a redirect took the request (never a bare
`http {}`); and a `200` whose `Content-Type` is HTML is a web page, not a
    file, so it is refused instead of being stored as a video row.

26. **Two size ceilings, and the message always says which one it applied
    (#72, measured 2026-11-25).** There are two different budgets and they were
    conflated: `MAX_COVER_BYTES` (16 MiB) is the budget for **game cover art**
    scraped off a post page, and `media::MAX_MEDIA_BYTES` (96 MiB, deliberately
    equal to `INLINE_MAX` in `apps/desktop/src-tauri/src/lib.rs`) is the budget for
    **the artwork itself** - a booru original, a direct file link, a gallery page,
    a file the user pointed at. Clipping a rule34/hypnohub gif of 19 185 473 bytes
    hit the cover budget and was refused, so the item kept no bytes *and* no tile.
    Anything that stores media bytes takes the ceiling as an argument, chosen by
    what the bytes **are**, and the refusal states the size, the limit and the way
    out (`+ Images` has no such ceiling) in MB, never a bare byte count. A ceiling
    may never silently truncate. If #64's range delivery changes what the delivery
    path can carry, `INLINE_MAX` and `MAX_MEDIA_BYTES` move together — storing more
    than the viewer can be shown is not allowed.

27. **An unprobed fact is NULL and never matches (#76, schema v10).** Every
    computed media/source fact column — `media.bytes` / `duration_ms` /
    `animated`, `sources.bytes` / `duration_ms` / `width` / `height` — means
    *measured* when it holds a value and *never measured* when it is NULL, and
    NULL never satisfies a filter predicate (`size>10mb`, `length<1:30`,
    `type:gif` all miss an un-probed item). Nothing may invent a value to make a
    query return rows:
    `bytes` is written by every media writer and backfilled as `length(data)`
    (measured exact through SQLCipher, TESTING item 40); `animated` is read from
    the container's own chunks (gif frame count, PNG `acTL`, WebP `ANIM`/`ANMF`),
    never from the file name or from a thumbnail — a re-encoded tile says nothing
    about the original, so thumb rows keep `animated` NULL; durations and the
    dimensions of a link or a disk file exist only once the facts probe measured
    them, stamped in `sources.probed_at`. `media.probed_at` is the same marker
    for the vault's own rows — and the facts job's resume point, so a row whose
    container answered nothing is not read again. A merge or a re-store must
    carry the
    facts it already had — a row may never become un-probed. And the UI says
    *not measured* (`?`), never a pixel size, for the same reason (#65).
    **The negation of a fact is the contrary measurement, never `NOT (…)`**:
    `NOT (bytes > ?)` is *true* of an item nobody ever measured, so `-size>1gb`
    plans `bytes <= ?` instead — "un-measured" is not the fact "small". Tag,
    source, `has:`, `stored:` and date negations stay plain complements, because
    there is no unknown behind them; `Term::self_negates` is the single place
    that rule lives, and `a_negated_fact_never_counts_an_unmeasured_item` runs a
    never-probed item through every fact predicate and its negation. A query
    that reads a probe-only column also says so (`Plan::needs_facts`), so the UI
    can offer *measure my files* rather than print a `0 matches` that reads like
    an answer.

28. **The query string is session state, never persisted (#76).** What the user
    types into the filter box lives in the view's state for the length of the
    session and nowhere else: `goon-core::query` holds no connection and writes
    nothing, the `Plan` is rebuilt per request, and `endVaultSession` drops the
    view with the vault. It must not gain a home — not in `meta`, not in a
    settings file, not as a "last search" or a default filter — because a query
    is what the user was looking for while the vault was decrypted, and plan §5
    is explicit that nothing decrypted survives a lock. Preset chips are not
    saved state either: they insert grammar text (`-has:tags`, `stored:disk`)
    into the box, so what is active stays visible in the query. A real
    saved-search feature is a separate card with its own storage story, not a
    one-line addition here.

29. **A check that cannot fail is worse than no check** (found 2026-11-26 while
    reviewing #76). `tools/char-audit.js` read only its file arguments, so
    `node tools\char-audit.js` with no arguments audited **nothing** and printed
    `CLEAN`. Several commit messages, including ones written by this repo's
    reviewer, quoted that `CLEAN` as evidence. The tool now audits every
    git-tracked text file by default, reports how many files it examined, treats a
    BOM or U+FFFD as a finding on its own (the signature of a text round-trip
    through PowerShell), and exits non-zero when anything needs inspection. The
    general rule: when quoting a green check, know what the command actually
    looked at — a pass line with no coverage count is a red flag, and audit tools
    must state their coverage.
30. **Nothing in this repository may name a real item on a content site**
    (found 2026-11-26 while reviewing #76, when the branch's leak scan flagged a
    fixture url that nobody could prove was synthetic). The repository is public,
    and a committed url that addresses one specific post, gallery, thread or file
    is a fact about somebody's library: it stays there whatever happens to the
    account, and "the item is public anyway" is not the point. The sweep found 33
    such urls in files that had already been reviewed and merged - among them one
    gallery's real gid **and its real showkey**, which is nearer a credential
    than a link, and one real f95 poster's avatar id. So:

    - a committed fixture url must be **self-evidently fake**: placeholder ids
      (`9000001`), placeholder hashes (`1111...aaaa`), `example.org`, `x.to`. Its
      *shape* has to stay valid for whatever parses it, or the fixture has stopped
      testing the thing while looking clean;
    - a **live probe** may not use a fake url - it would "succeed" by being
      refused and then argue from a policy no host holds - so it reads its target
      from the environment (`probe_url` in the desktop crate: `GOON_PROBE_BOORU_API`,
      `GOON_PROBE_BOORU_FILE`, `GOON_PROBE_BOORU_MP4`, `GOON_PROBE_EH_GALLERY`,
      `GOON_PROBE_F95_THREAD`) and says out loud which one it wanted. A print-only
      probe skips visibly; the two *rehearsals* that assert a capability panic
      instead, because a rehearsal that skips quietly is how #46 hid for a release;
    - the rule runs on every `cargo test` (`fixture_urls_in_the_repo_are_never_real`
      plus `the_audit_refuses_a_real_shaped_url`, which proves the check still
      catches what it is for) and prints its coverage, for the reason in item 29.

    **A committed local path is the same disclosure wearing different clothes** (found
    2026-12-14, by a scan that was looking for something else). Six fixtures in `ingest.rs`
    and `bookmarks.rs` were `file:///` paths out of the operator's real `Videos` and
    `Documents\New folder\Media`
    folders, copied from the M1 field report into a `#[cfg(test)]` array and a bookmark-HTML
    string. A path like that names the machine, the folder layout and the specific item — the
    disclosure is worse than a url's, because a url at least addresses a public post. They
    survived because the check above looks for `http`, and a local path has no host and no id
    token: **the folder and file names are themselves the identifiers**. So the same rule, in
    the same one test, now covers them:

    - a fake local path keeps every **shape** its test depends on — a drive letter, a `%20`
      nesting, a bracketed group tag, percent-encoded non-ASCII — and changes only the names:
      a user folder called `example` (or `you`, `u`, `op`), files called `clip-one` or
      `fix one`, folder names like `ExampleGroup`, or the word "sample" in any script. That is
      the whole exemption, and it is a declared one: `FAKE_MARKERS` in the audit stays short so
      that a fixture has to *say* it is fake;
    - a path the app genuinely uses (its own data dir, a probe's scratch folder, this checkout's
      own tree, the release build output) is exempt by root, with the reason beside it — not by
      loosening the rule. That list (`declared_root`) is kept as short as `FAKE_MARKERS` for the
      same reason: an exemption list that grows is a rule quietly stopping;
    - **the check does not stop at a username** (widened 2026-12-14, the day after the fix above,
      on the same reasoning). A media file on a second drive — which is where a media library
      actually lives — names the drive layout and the item with no username anywhere in it, and
      before this the rule never even *collected* such a path: only a path containing a `Users`
      folder was looked at, so the bracket test and the percent test could not run on it. A path
      is now collected when it carries any tell-tale — a `Users` folder, a media file extension,
      a `%XX` run, or a bracketed group tag. The scheme-less scan also requires the drive letter
      to **stand alone** before its colon: read the last letter of `https` followed by `:/` as a
      drive root and every CDN link in the repository comes back reported as a local path, and a
      rule with that many false positives gets switched off rather than obeyed;
    - one exemption was **removed rather than added**. The marker word `placeholder` was matching
      the HTML attribute `placeholder=` on the clip box's own example line, so that line passed
      the rule by accident and not because the fixture declared itself. Deleting the word left
      the tree green with nothing flagged, which is the measurement that says the exemption was
      never load-bearing; the example path now declares itself in the path instead;
    - **a known hole, written down instead of smoothed over**: the fake-name exemption is
      line-scoped, so a line carrying one declared fixture exempts every path on that line. One
      run of the plant test put nine paths on one line and reported nine collected, none refused;
      the same nine paths one per line refuse eight of them. So fixture files carry one path per
      line, and a real path sharing a line with a declared fixture is a path this rule cannot
      see — a limitation of a check that is not allowed to guess, not a strength to restate;
    - `fixture_urls_in_the_repo_are_never_real` prints **two** coverage lines for the two
      halves — `fixture audit: … content-shaped urls, … not obviously fake` and
      `local-path audit: … local path mentions, … not obviously fake` — and
      `the_audit_refuses_a_real_shaped_local_path` proves the second half can fail, built the
      same way as the url half: the real-shaped strings are assembled at run time, so this
      check cannot itself carry the thing it is looking for. Measured 2026-12-14 with the
      widening in: 126 tracked text files, 124 content-shaped urls, 0 not obviously fake; **70
      local path mentions**, 0 not obviously fake. The first line is byte-for-byte the number
      quoted before the widening; the second went *down* from 81 only because a `file:///` path
      used to be collected twice — once by its scheme, once again as a bare drive path — while the
      coverage grew to media files on any drive. Planting the removed fixtures back into a tracked
      file, one path per line, fails the test (exit 101) with **8 refused of 9**: the ninth is a
      media file on another drive under a folder called `example`, which passes because it declares
      itself, and **3** of the 8 are no-username paths on a second, third and fourth drive — the
      class this widening exists for, and the class the pushed rule never collected at all.
      Removing the plant returns it to 70 mentions, 0 refused, exit 0.

    A real url belongs in an **untracked** file on the machine that uses it. A real local path
    belongs there too, and so does a real bookmark export.

31. **A grid page resumes on its own sort key, never on a row count** (#76, plan
    open decision 10, closed by measurement rather than preference). `search_items`
    takes `after: PageCursor { sort, keys, id }` and there is **no `OFFSET` anywhere in
    the query path**. The reason is a measured one. `filter_scale_probe` at 100k items
    reads four pages of `big_breasts` (64 092 matches), deletes 20 000 of the matched
    rows in grid order — the shape of #73's *Delete selected* — and continues the walk
    both ways: the offset read resumes at **survivor #1200**, so 1 200 rows the user
    was never shown leave the walk, while the cursor read resumes at survivor #0 and
    passes nothing over. Depth is the other half: on the last page of a 5 000-match
    fact query the offset page costs 187 ms p50 and the cursor page 7 ms. Both halves
    are pinned — `a_bulk_delete_cannot_make_a_paged_grid_skip_rows` in `goon-core` and
    the probe's `delete shift` section (TESTING item 45). A cursor is only correct
    while it compares on exactly the key the `ORDER BY` sorts by, so the order lives
    in one string (`db::GRID_ORDER`), its cursor form in the const beside it
    (`db::AFTER_CURSOR`), and the two are never written out separately again. #125 added a second
    order (`db::GAMES_ORDER`) for the games grid without breaking that: the orders sit beside each
    other, each pinned as its generator's output, and which one a view runs is one function's
    decision (`db::view_order`, invariant 46).

32. **Three readers treat the stamp as one order, and only its width keeps them in
    step** (#76 review). `items.updated_at` is TEXT. `db::GRID_ORDER` sorts that TEXT,
    `db::AFTER_CURSOR` compares that TEXT, and the `added:` / `updated:` predicates
    compare `CAST(updated_at AS INTEGER)`. Those are one order only while every stamp
    has the same digit count — epoch seconds, ten digits, 2001-09-09 to 2286-11-20.
    On a mixed-width vault the two orders disagree (`'999999999'` ranks **above**
    `'1000000000'` as text and below it as a number), and that is not a cosmetic
    problem: a grid that sorts one way while its predicate and its cursor read the
    other can resume page 2 from a row its own order never placed there.
    `the_stamp_is_one_width_so_the_text_order_and_the_numeric_order_agree` pins both
    halves — the width of what `now_epoch_text()` writes, and the disagreement on a
    mixed fixture, so the test can actually fail. Do not repair a mixed vault by
    putting a `CAST` in the `ORDER BY`: that moves the whole table into a temporary
    B-tree and throws away `items_updated_idx`, the index the page walks (the same
    probe measures the sort's cost: 196 ms on a 64 092-row result). If the stamp
    format ever changes — ISO dates, milliseconds, anything — the order, the cursor
    and the date predicates change in the **same** commit, together with that test.

33. **A fake fixture identifier has to stay the shape it stands in for** (the #76
   review, 2026-11-27). The principle — no committed url may name a real item, and
   the test that enforces it, is §4 item 30; this invariant is only the half a
   reviewer can check on a diff, and it deliberately does not restate that rule.

   **Fake must not mean unparseable.** A placeholder the parser under test no longer
   recognises looks clean and stops testing the thing. The gallery fixture is still a
   gallery to `ingest::classify` and the CDN fixture is still a file link,
   `the_placeholder_fixture_urls_are_still_the_shapes_they_stand_in_for`
   (`apps/desktop/src-tauri/src/lib.rs`) asserts both, and the same care covers ids,
   file names and hashes (never a value copied from a real clip— a fake value is a
   placeholder-shaped one, `9999999` and 32 zeros, not a real one with the digits
   shuffled).

   A second implementation of item 30's rule, `tools/fixture-url-audit.js`, was
   deleted on 2026-11-27 because it duplicated a rule that already had a check, and
   the two disagreed: on one branch's own strings it reported six findings, every one
   a placeholder, plus a hit on the word *cookie*, while the guard every `cargo test`
   already runs reports 0 (its own coverage line, measured on this tree: 114 tracked
   text files, 73 content-shaped urls, 0 not obviously fake). Two checks of one rule
   that disagree are worse than one, and the one that stays is the one that
   runs whether or not anyone remembers to invoke it.

34. **A tag term’s SQL shape is chosen per token from what the vault says it holds, and a
    negated token never gets the shape that drives the plan** (#76 plan §9, decision 13,
    closed by measurement rather than preference). `items.id IN (SELECT …)` from the tag
    side is right for a token a handful of items carry (0 ms at 6 postings) and wrong for
    one 60 164 items carry (148 ms, because the id list is gathered and sorted before
    `LIMIT` can apply); the row-side `EXISTS` probe is the mirror image (101 ms for a token
    six items carry, 15 ms for one 60 164 carry). So `Query::plan_with` asks
    `db::VaultStats` two cheap questions — items carrying the
    token, counted `DISTINCT` and the way the predicate matches it, and the library’s row
    count — and picks per token at `query::PROBE_MIN_RATIO`, a quarter of the library,
    inside the measured crossing (20 % of the library: semi-join 44 ms, probe 73 ms; 30 %:
    66 against 55). Four rules ride on it:

    * **unknown means the semi-join.** A caller with no connection (`Query::plan()`) keeps
      the shape every earlier stage measured; the estimate failing must cost a slower
      query and never the search itself.
    * **a negated tag term is always the probe**, whatever its own count says, because its
      complement is the bulk of the library (measured: 34 ms as an anti-join against 1 ms
      as a `NOT EXISTS` probe, and 30 ms against 0 ms inside an AND). This is what
      keeps the rarest *positive* term the thing the planner keys on.
    * **the shapes are only interchangeable if they answer identically**, which is what
      `db::tests::both_tag_shapes_answer_the_same_rows` pins, and the probe repeats the
      check id-for-id at 100 000 items.
    * **the decision is printed, not implied**: `Plan::shapes` carries a `ShapeNote` per
      tag term (`big_breasts: 60 164 of 80 000 items -> row probe`), and the scale probe
      and the S5 query diagnostic print it, so "the plan changed" is readable in a log
      instead of inferred from a timing that moved.

    `PRAGMA analyze` is deliberately **not** in this app: with statistics absent, stale
    (taken before the postings existed) or fresh, SQLite chose the same plan at the same
    speed at all eight cardinalities, while `ANALYZE` itself cost 366-405 ms per run —
    those numbers are a floor, since the probe runs plaintext SQLite and a real vault reads
    every page through the codec. The 2 ms question that does move the plan is what runs.

35. **The query box is the only filter state a view has (#76 stage S5).** The text in
    the box *is* the query: chips, preset buttons and autocomplete rows all edit that
    text (`rewrite`, `removeTerm`, `insertTerm`), and nothing beside it may hold a
    predicate of its own. That is not tidiness — the four rails this replaced each kept
    a selected-facet state, which is how a rail goes stale against its own grid:
    offering a chip that produces an empty page, or quietly still filtering after the
    rows behind it changed. The old games view showed the same failure from the other
    side, filtering the fetched page in JS (`filtered`), which breaks paging and the
    paired total at once, because it filters a *page* and not the result. Two pins:
    `query::tests::the_old_source_queues_are_the_same_predicate_in_grammar_text` (the
    #40 queues are grammar text and the grammar answers them) and
    `tools\filter-ui-probe.js` (one preset click writes `-has:tags` into the box; one
    chip click deletes a term from the box and the grid follows the text left behind).
    Stage S6 deletes that client-side filter instead of teaching it a second predicate.
    And the box stays session state, never persisted: invariant 28.

36. **A number on the grid belongs to the query on screen (#76 stage S5).** A keystroke
    page and a committed page are different statements, so three rules hold together:

    * a debounce tick re-runs the **page** with `withCount: false`  — the count is a
      second statement over the whole result (46-151 ms at 100k items, TESTING item 46),
      and it belongs to the query the user commits to with Enter or blur;
    * an uncounted page renders `… matches`  — not a spinner, not the previous query's
      number, not `0 matches`. `total` is cleared exactly when the query changes, and a
      page or an append may **not** overwrite a known total with the `null` that
      `withCount: false` answers;
    * `total = 0` together with `needs_facts` renders *not measured yet*, never
      `0 matches` (invariant 27), while a term that parses and matches nothing gets the
      plain "Nothing matches" state, so "nobody looked" and "there is nothing" stay two
      different sentences on screen.

    The probe broke the second rule by itself on its first run: *Load more* re-ran an
    uncounted page, and `showing 303 of 303` went back to "(press Enter for the total)"
    for a number the view had already paid for. A control that offers a page the known
    total says does not exist is the same class of lie, so *Load more* is disabled once
    the loaded count reaches a known `total` (invariant 31 is why there are no page
    numbers to distrust instead).

37. **A value's count is the answer the term for that value gives, and it lives in the
    row that offers it (#76 stage S6).** The sidebars this replaced each counted on
    their own SQL: `counts_by_status` computed the five pipeline stages, `source_stats`
    the three #40 queues and `top_tags` the tag cloud — every one of them over the whole
    library, worn above a grid the same rails had narrowed some other way. The fix is
    not a better-placed number. A count for a value is now **what the term for that
    value answers on top of the query already typed**, computed inside `db::suggest`
    (`status_counts_matching`, `counts_by_site_matching`, `top_tags_matching`, each
    through `planned_where`) and shown in that candidate row and nowhere else. Three
    consequences, all pinned: there is no stage-count or facet-count command on the
    wire at all (a second wire carrying the same five numbers is a facet badge under
    another name); a stage holding nothing is still offered, as `0`, because "nothing is
    on this stage" is an answer and not a missing word; and the games view's pipeline is
    `status:` and nothing else, which is why `status:wishlist renpy` composes while a
    stage the grammar does not have is a parse error rather than a filter that quietly
    matches nothing. The pins are `db::tests::status_terms_answer_what_the_old_client_filter_answered`,
    `db::tests::the_source_queues_are_grammar_and_their_counts_come_from_the_query` and
    the games cases of `tools\filter-ui-probe.js` (TESTING item 50).

38. **A fact is read off a file, once, and a refusal is an answer (#76 stage S7).**
    `media.bytes` / `duration_ms` / `width` / `height` / `animated` and `sources.bytes` /
    `duration_ms` / `width` / `height` may hold only something a **file said about
    itself**: container atoms (`mvhd`, EBML `Duration`, AVI `avih`), the chunk table for
    motion (`acTL` / `ANMF` / gif's frame descriptors), or a `stat`. Never a decode, never
    a name, never an average. Three shapes, three honest paths: bytes the vault holds are
    sliced inside SQLCipher (`substr`, so no decrypted copy is ever written), a file on
    disk is `stat`ed and read in at most two bounded slices (head, then the index slice
    when the atom table says the index sits at the end), and a bare link gets **at most
    two `Range:` reads** — a host that ignores `Range` is refused *before* its body is
    read, so size can come from `Content-Length` while duration stays NULL. What pins
    this is `probed_at`: it is stamped **even when nothing was answered**, so a run neither
    re-asks a refusing host nor skips a row. `probe_note` is narrower than that stamp: it is
    written only when **no fact at all** came back — the image arm of `refine_stored_facts`
    writes it under `w.is_none() && animated.is_none()`, and `probe_note()` returns `None`
    as soon as the probe `answered_any()` — so a row that found a size and no duration
    carries a NULL note, and `probe_note IS NULL` is **not** evidence that nothing was
    refused. A partial refusal is recorded in the job's refusal tally, not in the row. And
    `IFNULL` writers mean a failed probe can never erase a fact an earlier path measured:
    the two columns answer different questions, `probed_at` says somebody looked and
    `probe_note` says the look came back completely empty.
    A truncated container answers `None`, not `0`; a host that answers 404, a file that
    is gone, a folder where a file was expected and a container with no atoms are four
    different sentences, each named in its row's note and in the job's refusal tally. And
    the UI says the three states apart — "not measured yet", "measuring now", and the
    measured zero — because `facts_missing` is vault-aware (`SearchPage::needs_facts`) and
    a grid re-reads itself when the job ends (TESTING item 51, probe cases 9 and 18-25).
    The strip is polled, not pushed, so starting a job also asks the strip to look right
    now (`noteJobStart`): a sweep over a few thousand disk rows can begin and finish inside
    one idle poll interval, and a job whose **Stop** button never reached the screen is not
    a cancellable job, whatever the backend's registry says.

39. **`ext:` is the name a file carries, and an untagged item matches neither
    polarity (#76 stage S7).** The evidence order is fixed: a name the writers recorded
    at import, then a path the facts job `stat`ed **as a file**, then the mime of bytes
    the vault actually holds — and then nothing. A `sources.url` whose site is `local` is
    **never** read for an extension, because a local url is a path and a path may be a
    folder: `Games\Doctor.Who` would produce `ext:who`, a fact nobody measured
    (`backfill_extension_tags` orders `site = 'local'` last and skips it; `probe_disk` is
    what tags a local item, from the file it proved exists). Consequence, pinned in both
    directions: `ext:` self-negates, so in a vault with no extension tags `ext:gif` and
    `-ext:gif` both answer nothing — the same honesty as a NULL size, and the reason the
    tag backfill is a resumable pass inside the facts job rather than a migration step
    that blocks opening the vault (invariant 27). One item can carry several `extension`
    tags when one import made one item out of several files, so `ext:gif ext:mp4` is not
    empty by construction any more; the unsatisfiable-conjunction warning that assumed one
    value per item was deleted with that assumption.

40. **Motion has three answers, and the rows an older build left mute are read once, not
    forever (#76 stage S7 review).** `media.animated` holds `1` or `0` only when a
    container spoke: a gif's frame descriptors, png's `acTL`, webp's `ANIM`/`ANMF` — and,
    since this review, a recognised format with **no animation mechanism at all**, where the
    magic bytes are the whole evidence: jpeg, bmp, a one-page TIFF, a one-entry icon. `NULL`
    means nobody read the file, or the container could not say: magic this reader does not
    know, a walk that ran out part-way, a multi-page TIFF, a multi-entry icon, a video
    container. `NULL` matches neither `type:image` nor `-type:gif`, and the grid keeps its
    *Not measured yet* card for it (invariant 27) — which is why the UI's three states stay
    three, and why a format that cannot animate must be answered `0` rather than left mute.
    Fixing the reader does not fix the rows it already wrote: `refine_stored_facts` reads
    only rows where `probed_at IS NULL`, so a jpeg the old build stamped stays mute behind
    the very stamp that hides it. So the facts job calls `backfill_motion_facts`, which reads
    exactly those rows — bounded (`BATCH`, one row's bytes at a time, taken inside SQLCipher
    the way every other stored-byte read takes them, so no decrypted copy is ever written —
    invariant 38), resumable (the
    `meta` cursor `motion_backfill_cursor` is written **after** the batch it stands for, so an
    interrupt re-reads that batch instead of skipping it, and a corrupt cursor restarts the
    sweep rather than declaring it finished), and **one-time per reader version**: the marker
    ends as `done:<version>`, every later run reads one `meta` row and does no work, and only
    a bump of `MOTION_READER_VERSION` — the reader learning a format it could not name —
    reopens it. It writes `animated` and nothing else: never `probed_at`, so a row it touches
    cannot lose the stamp the stored pass depends on; never `probe_note`, which belongs to
    invariant 38 and a refusal this pass is not making; and a row whose container still
    cannot answer is left exactly as it was, counted as mute rather than retried forever.
    It runs **before** the stored pass, because otherwise the pass re-reads rows this same
    job just read and just found mute. Pins:
    `media::tests::a_container_that_cannot_animate_says_so`,
    `media::tests::a_stored_jpeg_answers_motion_on_the_row_that_holds_it`,
    `db::tests::stamped_stills_that_never_answered_motion_are_read_once`,
    `db::tests::the_motion_sweep_is_bounded_and_never_runs_its_cursor_ahead_of_its_writes`,
    `db::tests::the_motion_marker_reopens_only_for_a_reader_that_has_learned_a_format`, and
    the two job-level cases named in TESTING item 53.
41. **A bulk *Store selected* is a classification before it is a loop, and it reuses the
    per-item store paths instead of inventing one** (#73). "Pull the bytes in for
    whatever is applicable" is only honest if *whatever* is decided from the vault's own
    rows before a single byte is asked for: `bulkstore::classify_item` partitions the
    selection into already-in-the-vault (a `('full','video')` media row — word-for-word
    the `stored:vault` predicate, so the grid badge and the action can never disagree),
    fetchable (a video link or local file, a source that is itself an image file, a
    remembered page candidate), and refused with a named reason (page-not-a-file, local
    picture, dead source, exhentai without a cookie, entry gone). Zero applicable is its
    own sentence and starts **no fetch job** — the examination pass that found it *is* a job
    row and reads as one, finishing with the zero-applicable sentence as its note. A press
    that looked at every selected row and stored nothing is work the user can see; a run that
    goes quiet again is the before-the-first-hold gap wearing a smaller hat. Every refusal is
    counted in the tally and only the per-item detail list is capped. The sentence this used
    to carry ("zero applicable starts **no job**") predates the examination becoming a job and
    is the shape the paragraph below now contradicts: the jobless case left is an **empty
    selection**, refused as `nothing selected`, which opens no row at all. The fetching itself is *the existing paths* —
    `video::store_video` and `ingest::fetch_one` (the one-thing fetch `ingest::store_picture` is a
    report over) — so the politeness lanes
    (#15/#57), the byte ceilings (#72) and the fact rules (invariants 27/38/39) are
    inherited, not re-implemented; a parallel downloader would silently fork all four.
    The id set comes from `db::search_item_ids`, the same predicate the grid page and
    its paired total read, so the "250 selected" the user saw and the 250 rows acted on
    cannot drift apart (rulings C). A cancelled run keeps what it stored and names its
    boundary (`reached`/`remaining`), and a Stop mid-fetch leaves no half-written row
    because the reused paths are all-or-nothing. Two things this action deliberately
    does *not* do: resolve a booru post page into the file its API names — that is
    Re-fetch metadata's job (#36), so a bare post page is refused as `page`, not chased
    over the network mid-batch — and merge anything: a fetched duplicate belongs in
    *Possible dupes*, which is that panel's purpose, and nothing here calls
    `db::merge_items`. Pinned by the `bulkstore::tests` cases named in TESTING item 54.
    Its *busy* state is a **now** reading, not a ledger reading: a job that was cancelled
    and finished stays in `list_jobs` (the backend keeps `KEEP_FINISHED` rows until some
    later job prunes them) and the strip shows it for `SHOW_FINISHED_MS`, so deriving
    "busy" from `jobState("store") === "cancelled"` cost the user the button for the rest
    of the session while the label read `Storing…` with nothing running — a lockout and a
    wrong verdict at once. `activity.svelte.ts` therefore answers `jobRunning(kind)` and
    `jobStopping(kind)` from `!finished`, which is what both views' *Store selected*
    buttons and their guards read; `jobState` keeps its old contract for its other callers,
    with a comment saying it can answer for a row that has already finished. The strip's
    unfinished-only list is the thing being mirrored, and the real protection against two
    runs at once is the backend's ("already running — see the activity strip", `jobs.rs`),
    never the disabled attribute. Measured live before, during and after a Stop by
    `tools\bulk-store-probe.js`. And a run that was stopped **re-arms**: once its row has
    finished and the view has the answer in hand, the label is `Store selected` and the button
    is clickable again, measured at that instant (`after-stop`, `after-run`, `after-strip-expiry`
    and the examination case's `exam-armed`) rather than asserted. A bulk action may hold the
    vault mutex only for work bounded per item; a whole-library pass is chunked, and **the
    chunk boundary is where a lock or a nuke can land** — an operator who presses Lock or Nuke
    while a 100 000-row classification is running is asking a question the pass has to be able
    to say it was asked. So the boundary is reported, not papered over:
    `bulkstore::Examination::next_hold` checks the vault-open flag and the cancel flag **inside**
    every hold, and a pass that loses either reports the selection as **not examined** —
    `stopped while examining the selection (N of M selected were examined, and that part is not
    the selection's answer) — nothing was fetched, R not examined` — and carries **no** bucket
    table, because a part of a selection is not its answer. `stored 0 — nothing to store` is the
    sentence an examination that never finished must never print, and `zero applicable` stays
    reserved for a pass that really did look at every row. The examination is also a **job**:
    `store_selected` opens its strip row and publishes a real `done/total` **before** the first
    hold, so the seconds between a press and the first byte have a visible pass and a reachable
    Stop instead of a silent gap; the button reads `Examining…` for that phase off the same note
    the strip prints (`bulkstore::PHASE_EXAMINING`, mirrored as `STORE_PHASE_EXAMINING`), so a
    label can only ever say what the strip is already saying. A press while the vault is already
    locked is refused by name — `vault is locked` — from inside that same loop, instead of being
    reported as an empty answer. This action learned its number rather than guessing it:
    one hold over 100 000 ids costs **about two minutes** (118 s debug, 104 s release, the
    same 100 000-row selection), which stops the whole app because every other command waits
    on that mutex, so
    `bulkstore::classify_in_chunks` runs the same per-item predicate in holds of
    `CLASSIFY_CHUNK` ids — worst hold 125 ms debug / 126 ms release, about a thousand times
    smaller — and the scale test asserts the **hold**, never the pass total (119 s / 105 s
    either way: chunking bounds the hold, it does not shrink the library) — a
    ceiling on the total would be a ceiling on how many rows the action may cover, which is
    the paging bug rulings C closed. And a host that answers nothing is named for what it
    is: `http::timeout_note` reads the request error's own `is_timeout()`, because reqwest's
    `Display` line for a timeout says only `error sending request for url (…)`, which reads
    exactly like a connection failure; `bulkstore::runtime_code` can then file a stall under
    `timeout` instead of a generic fetch bucket. What a stall costs is stated with it: the
    video path runs on a 600 s client timeout and `store_video` checks the cancel flag
    **between chunks**, and a stalled send produces no chunks, so one hung item can hold the
    batch for about ten minutes and Stop cannot cut that short. And a refusal **sentence** that
    names another part of the app is part of the interface, so it may only name a door that
    delivers the state it promises — and it gets measured as one. The `page` sentence ("Re-fetch
    metadata names its file, then store that file per item") sent the user to a Re-fetch that kept
    **nothing**: `apply_meta` writes the tile, the extension tag, the tags and the title,
    `report.images_found` only *counted* the names the page had listed, and the only production
    caller of `remember_candidates` was `clip()` — so the case written before the fix measured an
    empty candidate list and the next press printed the same refusal. Re-fetch now hands its names
    to `remember_candidates` (`ingest.rs:2719`) beside `apply_meta` as **candidates only**: no
    byte is fetched there, which keeps #53's one-download-stays-a-deliberate-act rule and the
    polite lanes (#15/#57) untouched. It is deliberately **not** lifted into `apply_meta`, because
    a version sweep asks for no images (`fetch_meta_with(..., false)` from `check_updates`,
    `ingest.rs:2456`) and would otherwise write candidate rows for pages it was told not to read
    images from; `clip()` keeps its own call, and remembering twice is a no-op because
    `db::remember_source_images` is `INSERT OR IGNORE` over `UNIQUE (item_id, url)` (`db.rs:2058`).
    Both doors then fetch through `ingest::fetch_one` (`ingest.rs:1768`), pulled out of
    `store_picture` with its body unchanged, so the examination and the Sources button cannot
    disagree about what a candidate is — which is also why an e-hentai `/s/` slideshow candidate
    reads as **applicable** instead of `page`: that page names its own art and the shared fetch
    stores it, and a gallery's candidates are its slideshow page links for the same reason
    (`eh_gallery`, `ingest.rs:1146`, keeps `g.slides` `:1185`). The sentences that failed the
    audit now name a door that works: `dead` no longer offers a re-fetch, because nothing in this
    app ever clears `sources.dead` and the Sources door's `db::insert_source` row (`db.rs:1999`) is
    live; the local-picture sentence says the importer's copy lands **as its own entry**
    (`importer.rs:443-446`), which is where its bytes actually go; and the two path/folder
    sentences no longer send the user to *+ Video* / *+ Images* for a file that is not there.
    A **success** path's sentence is part of that interface too. When the bytes arrive and the
    tile does not, the store path already says so in one sentence — `ingest::fetch_one` writes
    one for a picture whose bytes would not decode (`ingest.rs:1842`) and another for a format
    this build has no decoder for (`ingest.rs:1851`), and `video::store_video` writes its own
    when Windows returns no first frame (`video.rs:335`). The batch used to throw all three
    away: its picture and video arms were `Ok(_) => Outcome::Stored`, so a run could print
    `stored 3` while two of those items had nothing to draw, and the sentence only existed in
    the single-item Sources report. A bulk run carries them now as `BulkStoreReport::notes`
    (`StoreNoteRow` — id, title, and the store path's sentence **verbatim**, because a
    paraphrase of a store path's sentence is a second sentence to keep honest), the strip's
    one-line summary counts them (`; 2 are in the vault with no tile (see details)`) so the
    hole is visible with the details list closed, and the view prints them in their own
    details block. A note is **not** a refusal: those bytes are in the vault, so folding the
    row into `refused`/`reasons` would report a failure that did not happen and would make the
    tally lie about why nothing arrived. `note_clause` is written so a run with no notes
    renders the old sentence byte for byte. TESTING item 54 carries the measurements,
    including the claim it did **not** measure.
    And the `page` sentence is now **per shape**, because one sentence was covering two
    different doors. A page that *lists* files — an f95 thread, an e-hentai gallery — keeps the
    old words, and both are now compared byte for byte rather than with a `contains`. A
    danbooru-family **post page** reaches its file only through the site's metadata api
    (`ingest::classify` answers `Mode::BooruId`, `fetch_meta_with`'s `BooruId` arms,
    `ingest.rs:601-641`), and for that shape the old promise was a lie: a post names exactly
    **one** file, `post_from_json` (`ingest.rs:740`) keeps `Meta { tags, ..Default }` and
    records no candidate (`:757-760`), and what becomes of the bytes is decided by sniffing them
    (`store_bytes_in`, `ingest.rs:546-578`) — a picture lands in the vault inside that same pass,
    so the next press answers `already`, while a video yields one sentence
    (`video (video/webm) — kept as a link, not stored in the vault`, `ingest.rs:563-568`), no
    media row, and its url kept nowhere: `video_source` (`video.rs:43-46`) reads `sources` and
    never `source_images`. The post-page sentence therefore states the api door,
    states what a video means, and names the one door that does store it — the file's own link
    added under Sources (`add_source`, `src-tauri/src/lib.rs:2326`), measured flipping the same item from
    `page` to `Applicable(Action::Video)` and fetching it in one request. That was a copy change
    over a measured split, not page-to-file resolution: **a booru post page whose file is a video
    could not be stored by this app as it then stood**, and closing it meant resolving the page
    inside the pass — which **#81 did**, in `run_work`'s `Action::Resolve` arm, one read of that
    same api on the site's own polite lane (`DESIGN.md` D26a, TESTING item 63). The paragraph
    above is what was true before that card and is kept because it is what was measured then; the
    Sources door stays measured and load-bearing because the live api is still closed to this
    client. TESTING item 54 carries the two cases of that round,
    the fixture limit that forced the measurement to be split in two (the api url is `https` and
    the loopback `proxy_url` fixture is a plain HTTP proxy, so no route there can answer it), and
    the real host's own answer (`403` with `cf-mitigated: challenge`, measured 2026-11-14).

42. **A message about a failure names what was observed, not a cause that was never
    measured** (#74). `stored, but no first-frame thumbnail — Windows has no codec for that
    format` shipped on a rule nobody checked: what the code sees is one thing, *the Shell's
    thumbnail handler gave back no bitmap*, which covers a missing decoder, a decoder that
    refused this file, and a handler that is not installed at all. The note now says that,
    plus the one fact about the bytes that is measured — what they sniff as. Both variants are
    pinned: the crate's unit case stores a complete `ftyp isom` box and answers
    `… Windows gave no frame for this mp4`, while the live bulk-store probe's body is three
    8-byte `ftyp` headers whose brand never parses, so it answers `… for these bytes`.
    `videothumb::first_frame_matrix` is the check
    under it, and it prints a codec row as **not measured** unless a supplied file really
    carried it. Measured 2026-12-20 over files Windows and Visual Studio ship: three `avc1`
    mp4s gave a frame, three `V_VP9` mkv files gave a frame for one and nothing for two, and
    HEVC, VP8 and AV1 stay not measured because no file supplied carried them — the codec
    column comes from `tools\codec-id.js`, which reads the identifier the container itself
    declares, while the row prints only the container the app sniffed, because that is all
    this code path can ever observe. Saying less is what keeps the real question visible: the
    same card carries an open invariant hole — the tile path writes decrypted vault bytes to
    `%TEMP%` because the handler takes a path — and a confident cause is how a hole like that
    stays unasked about. What is guaranteed today, and pinned by a test, is that the spill is
    removed again on every way out of the call.

    A build record is such a message too, and it went wrong the same way (measured at m103):
    `tools\run-release.ps1` printed `tracked files whose working copy is not their blob: 0` while
    `git status` listed 6 changed files, because `git ls-files --eol` reads **line endings** and
    never looks at content — the #80 finding, read backwards, turning a measurement into a claim.
    `run-release.ps1` and `verify-artifact.ps1` now answer the two questions on separate lines
    (line endings; content against `HEAD`, as `step 4c2`) and neither line may report the other, so
    a sha built in a changed tree says it names the folder, not the commit.

43. **A folder a test makes belongs to a value that removes it** (#83). Deleting scratch at
    the end of a test body deletes it only on a run where nothing went wrong, and the run that
    leaks is the run whose author walked off to fix something: a census of `%TEMP%` on
    2026-12-20 found 3 188 `goon*` entries, and the #76 review had already counted eight
    ~24 MB vault folders still sitting there weeks after the runs that made them. So the
    folder is owned by a guard — `Scratch` in the desktop crate, the same
    rule written again in `vault` and `locator`, whose tests cannot reach it — which removes
    the folder on every way out of scope: normal end, early `?`, panic. Two things it has to
    get right, both measured this round and both previously wrong in this suite:

    - **Close the vault before deleting the folder.** Windows refuses to delete a directory
      holding an open file, so a guard that only deletes is a guard that silently fails on
      exactly the vault folders that matter (`holding_vault(&core)` is what makes one
      removable; `facts.rs` wrote this down during the #76 review, and #83 moved the lesson
      into one place instead of letting each module re-invent it).
    - **Do not die before the thing you guard.** Handing `companion::serve` a guard that
      dropped when `serve` returned deleted a vault the server task was still using, and every
      request after the first answered `423` — the two `left == right … 423 / 200` failures
      were the new code, not the product. A guard travels with whoever keeps the folder
      usable, which is why the helpers return it instead of swallowing it.

    A guard removes **only the folder its own call created**, and a name carrying the pid and
    a sequence number is what makes that true: a fixed name (`goon-mods-mtool`) is one folder
    two tests in one process can both be handed. Sweeping `%TEMP%` for anything that looks
    like scratch is the forbidden half — it deletes a concurrent run's work, which is the
    worse bug. Where a sweep is allowed it is by one test's own prefix, which is what
    `facts.rs`'s scale test does and then asserts empty. `GOON_KEEP_SCRATCH=1` keeps a folder
    on purpose and prints where it is, the same escape the live probes have.
    `node tools\scratch-census.js` is the outside measurement: it counts what is on disk now,
    by family, and is deliberately not a gate, because a kept folder, a leaked folder and
    another run's folder look identical from the outside.

44. **Every window the app has is one app** (#22). A second window is another *page* on the same
    vault core, job queue and companion port — so it may not be treated as a second app, and it
    may not be forgotten either:

    - **Anything that hides, clears or re-titles "the window" loops over all of them.** The
      panic tap, the crypto-erase, the WebView2 scrub and the decoy title all named the label
      `main`; a second window left visible after a panic tap is the deniability design undone,
      and a second window the scrub never cleared is a window still holding cookies. The loop
      is `app_windows(app)`; a command that reaches for one window by name is the bug.
    - **A locked vault leaves no page behind.** The configured window stays and wipes its own
      media cache the way the measured lock and panic flows already checked. Every other window
      goes away with the session, because `vault-session-ended` is only trustworthy to a page
      that is awake and a hidden page may not run its handler before the bytes matter. With no
      configured window left, a visible one is reloaded instead — a new page, so the old page's
      decrypted objects go with it — because closing the last window would quit the app on a
      lock. That is one decision in one place (`close_extra_windows`, called only from
      `end_vault_session`), so no lock route can leave a page behind.
    - **View state lives in the page.** Nothing here is written to `localStorage` or to a file,
      so two pages cannot clobber each other's filter, scroll or selection; and nothing that
      should not be shared is shared — an extra window's decrypted media cache is its own,
      which is the same reason it goes away on lock.

    - **A command that touches the window layer is `async`.** A plain command runs on the thread
      that owns the event loop, and building or querying a window from there waits on that loop.
      Measured before the change: `open_window` left the app answering nothing (the next command
      from the page got no reply in 8 s) and its window sat on `about:blank` with an empty body
      (`docs/TESTING.md` item 59). `open_window`, `list_windows` and `close_window` are `async`
      for that reason, the way `clip_url` and `store_source_image` already were.

    `node tools\multiwindow-probe.js` is the tool that asks these questions of the shipping
    runtime; `docs/TESTING.md` carries what it answered, in the three states, including anything
    it could not answer.

45. **A pairing code is a door that closes itself** (#66). One press of *Pair a browser* is the whole
    setup, so the thing that walks through that press has to be worth less than the token it is
    carrying for a minute. In `companion.rs` and the two extension copies:

    - **Sixty seconds, one spend, loopback only.** `Pairing::mint` turns 16 random bytes into a hex
      code and hands back exactly one thing — `PairOffer { url }`, the code as the address's last
      path segment. Nothing else holds a copy, so a test reads the code back out of the address, and
      the app never has to remember it in order to hand out *its* session token to whoever spends a
      live code. `redeem` removes the entry while it checks it, `PAIR_OFFER_LIMIT` (six) caps how many
      doors are open at once, expired offers are swept on every mint, and `peer_is_loopback` is checked
      on the spend route, not only on the page. A spent code, an expired one and one that never existed
      get the same 404 and the same bytes: "was that code ever real" is deliberately unanswerable.
    - **Looking costs nothing and shows nothing.** `GET /pair/<code>` serves a page with no script, no
      token and no code in it, and it does **not** spend the offer — a browser may prefetch, retry or
      restore that tab, and a person who reloads a pairing page is not asking to pair a second time.
    - **The token never passes through the page.** `pair.js` reads the code off the URL of its own page
      and asks the worker to spend it; the worker is the only thing that talks to the app, because that
      call comes from the extension's own origin, and what comes back goes to `chrome.storage.local`
      and nowhere else — never on a page, never sent on again, gone with the app's next start.
    - **The press asks for no new host permission.** The extension talks to `http://127.0.0.1/*` and
      nothing else, which is the origin the manual port-and-token route already needed (invariant 4),
      and pairing went through `content_scripts` + `sendMessage` rather than `externally_connectable`,
      which would have been a permission grant and a Chromium-only half.
    - **What the browser says about itself is a label, not a credential.** `POST /api/pair/report` sits
      behind the session bearer token and stores the string it is handed, trimmed to 64 characters
      (`"?"` when empty). It says which build of the extension is out there; nothing in the app trusts
      it, and it is not read as proof anywhere — a browser that already holds the token can write any
      string there, which is exactly why it is a label.
    - **The manual route stays.** Settings still shows the port and the token to copy by hand. Pairing
      is a convenience over the same credential, never the only way in: a browser that cannot load an
      unpacked extension still has a route.

    `node tools\pairing-probe.js` asks these questions of the shipping runtime — the release exe, a
    throwaway vault, a headless Chromium holding `extensions\goonflow-clip` — and `docs/TESTING.md`
    item 60 carries what it answered, including the halves this machine could not drive.

46. **The grid's order is a term you type, and the cursor carries the keys that term used** (#90).
    One order, one spelling, three readers:

    - `sort:` is a keyword whose value is a field, not a predicate. It travels as `Plan::sort` and
      never reaches the `WHERE` builder, so `sort:title` is the whole library in title order and the
      count line keeps its number. Repeatable, left to right is precedence (`sort:status sort:title`);
      the direction rides the value (`sort:size:asc`); no direction means that field's own (A→Z for a
      name, biggest first for a magnitude, newest first for a stamp). An unknown field is a parse
      error naming the words — a box reading `sort:tile` that showed the usual order would read as a
      sort that failed quietly.
    - The fields are a closed set of what this vault can already read (title, circle, status, added,
      updated, launched, size, length, width, source), and **one fact, one name**: duration is `length`, the
      filter's word, so `sort:length` and `length>1:30` cannot be two measurements. `status:` is a
      Games word (D14), so the media view neither offers it in the dropdown nor lets the parser take it.
      `sort:launched` is refused for the same reason (#125): nothing but a game is ever spawned, so a
      media grid ordered by launches is every row tied on a column the view never writes. The two
      refused words are **one list** — `query::GAMES_ONLY_SORT_FIELDS` — read by the parser, by the
      dropdown and by the near-miss hint, so a hint cannot offer a term the same box refuses two
      keystrokes later (#90's rule, applied to the second word).
    - **A `sort:` typed with no direction means that field's own default, and a box that typed no
      `sort:` at all means the view's default** — which is two different facts, so `Plan::sort` carries
      only what was typed and leaves the list empty otherwise (#125). Filling the grid order in at
      parse time, the old shape, made those two states read the same and left the games grid with no
      way to have its own default at all; `a_vault_nobody_has_launched_reads_the_way_it_read` is what
      catches it, because that vault is exactly the state where the two look alike.
    - The **view** decides its own default order (D14 again), in one function: `db::view_order` gives
      the games grid `Sort::GAMES` — `items.last_launched` newest first, `items.updated_at` behind it,
      the id last (`db::GAMES_ORDER`) — and every other view `Sort::GRID`, whose clause, cursor and
      page statement are the ones that shipped before this card, byte for byte. The page, the cursor
      that walks it, and the select-all id list all ask that one function, because the way three
      readers drift is three different questions. `launched` is nullable, so the never-launched group
      carries the `expr IS NULL` term and sorts **last going either way** — never first, never zero
      (invariant 27), which is the ruling's first sentence in SQL. No index ships for this order:
      #97 measured that a nullable order needs one index **per direction**, and the 100 k-item
      measurement that would say whether the games grid wants one was not run.
    - A fact nobody measured sorts **last, in both directions** — the absence of a
      measurement is not a zero — and `Plan::unmeasured` names which fact. The apology
      keeps the shipped rule: the count line says "not measured yet" only when a fact
      query comes back **empty**, so a grid ordered by a fact every row is missing shows
      its rows in the id tie-break's order instead of refusing to answer — 903 un-timed
      rows under `sort:length` is 903 matches, and the page still walks. The
      size/length/width keys answer exactly what `size>`/`length>`/`width>` compare —
      since #97 the sort reads a stored column whose triggers fill in those same
      subqueries (invariant 47) — so ordering and filtering cannot disagree about one
      item's size; `source:` is the alphabetically first slug of an item's sources, so
      the order does not depend on whichever row SQLite happened to reach first.
    - The cursor is a key list plus the order it was read from — `PageCursor { sort, keys, id }` —
      minted by `page_rows` from the `_keyN` columns the page statement ordered by, so no view
      rebuilds it from a printed column. A cursor whose `sort` is not the current order is not a
      position in it and answers page 1: that is what changing the sort does to the page you were on.
      `db::GRID_ORDER` is the default, not the only order, and both it and `db::AFTER_CURSOR` are
      pinned against the generator, so paging keeps the statement — and the index — it always had.

    `docs/TESTING.md` item 61 carries what was measured, including the halves this machine could not.

47. **A fact the grid sorts by or filters by reads one stored column, and that column has
    exactly one definition** (#97, #104). Schema v12 put `sort:`'s four fact keys in
    `items.fact_bytes` / `fact_duration_ms` / `fact_width` / `fact_source`, and
    `SortField::expr` names the column: re-evaluating the two-arm `MAX` per row of the match
    set cost ~0.55 s a page at 100 k items against a 20 ms column order, and the key is
    spelled again in the `ORDER BY` and in every keyset-cursor arm, so a subquery key is paid
    three times a page. Since #104 a **`>` / `>=` filter reads that column too**: the stored
    value is the `MAX` of the same two arms the predicate asks about, so "is any side at or
    above this bound" is a question the column answered once per row already. On the same
    100 k fixture the paired total behind such a filter went from ~119-151 ms to ~15-16 ms, and
    a page 20 000 rows into the answer set from ~60-96 ms to ~30-37 ms
    (`docs/TESTING.md` item 71).

    - **Never refresh a key at a write site.** The `fact_keys_media_*` / `fact_keys_sources_*`
      triggers re-evaluate the stored definition whenever a fact row is written. A list of write
      sites is a list that can miss one — the facts job, both store writers, a source added or
      removed, the dedupe merge, and raw fixture inserts in tests and probes are already five
      lists — and a missed refresh is a grid whose order lies, which no test notices until
      someone reads a number off it.
    - **Never spell the key a second time.** `query::fact_key` / `query::source_key` are the
      one definition, and the migration, the tests and the scale probe read those functions
      instead of paraphrasing them; `db.rs` pins the stored column against the definition row by
      row, and `ORIGINAL_MEDIA` / `ORIGINAL_MEDIA_ROW` pin that the subquery and the trigger skip
      exactly the same media rows (a thumbnail is not an item's size).
    - **A column answers only the comparison its aggregate can answer.** The stored value is a
      **maximum**, so it answers `>` and `>=` and nothing else. `size<100mb` asks whether *any*
      side is under the bound, which a maximum cannot say (a 2 GiB side and a 500 MB side match
      the question, and the stored 2 GiB does not); `size:1gb` asks for an exact side, and a
      negated `>` plans the contrary "some side is at most" measurement, which a maximum also
      cannot say. Those keep the two `EXISTS` arms; so do `height` and `ratio`, because v12
      stored no column for them. A swap that ignores this changes which rows a query answers,
      which is why `the_far_end_of_a_fact_pair_answers_the_rows_the_walk_answers` runs both
      forms over every fact, comparison and bound on real rows instead of trusting this rule —
      and it does fail when one is swapped (`docs/TESTING.md` item 71).
    - **The columns are derived state, not a second source of truth.** Every reading of one is
      checked against the definition it came from, so an item's size has one answer however it is
      read. NULL keeps meaning "nobody measured this" (invariant 27): a stored key is NULL exactly
      when the subquery is.
    - **An index over a stored key is derived state as well** (#97, v13). `query::Sort::index_terms`
      is the one spelling of an order, `db::fact_index_ddl` turns that list into DDL, and a test
      asserts the stored `sqlite_master` text is that DDL and that dropping every shipped index
      answers the same rows in the same order. Both directions of every key ship, because an index
      answers one direction only: with just the default one present, the reversed order plans onto
      it and sorts anyway, which measured **slower than no index at all** (186 ms against 37 ms at
      100 k items).
    - **Another sortable fact needs its own migration step**, with the same shape — column,
      backfill before the triggers, guard, and a row-by-row check against the definition — plus its
      two indexes, created from `index_terms` and not from a hand-typed column list. Not an edit to
      v12 or v13, because a vault already stamped there never runs it again.
    - **A counted key is kept the same way, from a different table** (#109, v16).
      `items.fact_tags` is `sort:tags`'s key and `query::tag_count_key` is its only definition; the
      `fact_tags_item_tags_*` triggers hold that text, on `item_tags` rather than on
      `media` / `sources`, because that is where a tag link lives — folded into the fact-key clause
      it would make every thumbnail and source row pay for a count it has nothing to do with. The
      update trigger watches `item_id` **only**: handing a link to another item moves two counts,
      renaming or merging a tag moves none. `COUNT` answers `0` for an item carrying nothing, so
      the column is `NOT NULL DEFAULT 0` and a thin item sorts as itself instead of joining the
      unmeasured group.

    `docs/TESTING.md` item 65 carries the sort half, item 71 the filter half, item 72 the index
    half and item 78 the counted half, each with what was not measured.

48. **Media that streams is delivered in windows over a session stream, never as a whole body
    in the page** (#79). A stored video row, a file that stays on disk, and a video link all
    reach the player through one loopback stream the app owns (`media_serve::Session`):
    `127.0.0.1`, a port the OS picked, a 32-hex key per session, routes `/{key}/vault/{id}`,
    `/{key}/disk/{token}`, `/{key}/link/{token}`, and one 4 MiB `RANGE_CHUNK` window per
    answer. It replaced the whole-file base64 `data:` url, and it replaced the plan to reuse
    the companion's port: that token is shared with paired browsers and does not die with a
    lock, so it cannot be the thing that gates decrypted bytes.

    - **Nothing decrypted is written to a file.** The stream reads the vault row or the disk
      file and writes socket bytes. A `Blob` or an object URL for decrypted vault bytes is the
      same leak under another name: the webview's storage, cache and crash dumps live in the app's
      own `app-data` folder (#61), which the one-directory wipe the vault's whole promise rests on
      never reaches.
    - **The grant list is the scope, and it dies with the session.** The stream is born at
      `create_vault` / `unlock` and is torn down at the top of `end_vault_session` — grants
      cleared first, then the accept loop joined. `Cache-Control: no-store` and
      `Pragma: no-cache` ride every answer; a wrong key, a wrong token, or a peer that is not
      loopback answers 404; Lock closes the port, and a re-unlock draws a new key so the last
      session's urls answer nothing. A handler, scheme or scope that outlives a lock is the
      same leak wearing a different hat.
    - **A `Content-Range` number describes the bytes this answer actually read.** A disk grant
      re-stats its file per request and fills its window until it is whole; a link grant
      forwards the exact window with `Accept-Encoding: identity`, because a gzip-decoded body
      is not the bytes the window names.
    - **No route answers a body whole.** A request with no usable `Range:` — a plain `GET` — is
      answered with one window from the front (`clip_whole`), on the vault route, the disk route
      and the link route alike, so the `206` always names the bytes that arrived; a `200` with no
      `Content-Range` is only what the stream says when it has no bytes to name (an empty row, an
      empty file). Two measured reasons: the player never asks for a whole body (item 55 — it
      always sends `Range: bytes=0-`), and on this box a whole-body answer over this stream was
      unreliable — of five `GET`s of a 6 400 549 B file, three never finished (item 66), while
      every one-window answer finished in tens of milliseconds. The cause of the stalls was not
      measured; the shape that does not stall is the one that shipped.
    - **A link is granted only after the host has answered a range request**: `GET Range:
      bytes=0-65535` has to come back `206` with a length. `Accept-Ranges` takes no part,
      because `http::live_probe` and item 55 both measured hosts honouring ranges while
      advertising nothing. A host that answers `200` is refused with the byte count the probe
      measured and the alternative named ("store a copy instead"), because item 55 measured
      this player leaving `currentTime` at 0 and `seekable` empty while it buffers what it
      cannot range. The verdict and the delivery share one proxy-aware client, so they cannot
      drift onto different transports.

    `docs/TESTING.md` item 66 carries what was measured, and the codecs this box cannot make.

49. **A number the interface prints must not change the thing it measures** (#71). The viewer's
    control bar is the stage's leftover, and the stage is what Fit measures the picture against — so a
    bar that grows when its own sentence gets longer moves the number that sentence is describing.
    Measured: a 600×400 frame at 1:1 printed `Fit would be 181%`, pressing Fit printed the longer
    `Fit is enlarging it to fill the window`, the bar grew 63 px → 116 px, the stage fell
    755 px → 702 px, and Fit drew 168%. So the bar is **one line**: it does not wrap, the fact line
    clips with an ellipsis and its full text is the tooltip, and the buttons keep their width so the
    text yields to them. The same test applies to anything printed beside a measurement — a count that
    wraps, a label that gains a word: if the layout can react to the text, the number it quotes is not
    stable. `tools\viewer-layout-probe.js` asserts one bar height across on-open / 1:1 / Fit at the
    default window and at the app's own `minWidth` floor, that what the line promises Fit is what Fit
    prints, and that clipping may cost text and never buttons — and it can put the old wrapping rule
    back with an injected `<style>`, so the notes are shown to be able to fail.

50. **A running window has to be able to name its own bytes, and that identity is a build-time
    fact** (#99). Which commit the binary came from, and how many tracked files disagreed with it at
    that moment, only exist while the tree is being compiled: `build.rs` captures them through
    `src\gitstamp.rs` and bakes them in with `cargo:rustc-env`, `build_info` reads them back with
    `env!`, and the sha256 of the running file is taken at runtime because that is the one fact a
    moving tree cannot answer. Two of its rules are the #80 rule wearing a different hat. An unknown
    count is **unknown**, never `0`: a sha taken where tracked files disagreed with their commit names
    a folder, not the commit, so `parse_dirty("")` returning a number would be that mistake inside the
    app. And the same measure `tools\run-release.ps1` records is the one used here — two implementations
    of a count is two numbers, which is why the counting lives in one file that `build.rs` includes and
    a test runs against a real throwaway repository. The other rule is the decoy (#27): this identity
    lives in the settings panel, and a window title that carries the sha, the commit or the app's name
    is a leak — `tools\build-identity-probe.js` fails a run for it, and shows that check firing by
    pointing the app's own `set_chrome` at a title quoting them. A fact a person may have to hand over
    also has to be **text on the page**, not only a clipboard payload: the first measured run of that
    probe caught the Copy button answering its own honest "copy failed" with nothing on screen that
    carried the full sha. `docs/TESTING.md` item 68 carries what was measured.

51. **Two copies of one program need a mechanical parity check, and its allowlist has to fail when
    it goes stale** (#70). The clip extension ships twice — a Chromium tree and a Firefox tree — and
    the only thing keeping them in step was someone remembering, so a fix landing in one browser was
    invisible to every gate in the repo. Parity is therefore a check, `tools\extension-check.js`, and
    it has to fail in **both** directions: a difference nobody wrote down is a failure, and a
    difference that was written down and has *stopped* happening is a failure too. An allowlist that
    can only shrink silently is a drift detector with a memory hole, and the drift it would have hid
    is one that already happened here — the Firefox copy of `popup.js` grew an `api` shim for its own
    namespace while `options.js` and the shared `background.js` kept calling `chrome.*`. The other
    rule every check in this repo follows and this one states out loud: a check that has never
    reported anything cannot be told apart from a check that cannot see, so the tool ships with rounds
    that doctor copies of both trees in `%TEMP%` (`--self-check`) and print that each note fired. One
    thing stays in one place: the policy about where the extension may send bytes belongs to
    `companion.rs`'s host test, and the JS tool compares the two trees to each other instead of
    inventing a second answer to "which hosts are allowed". `docs/TESTING.md` item 69 carries what was
    measured.

52. **A container is read, not unpacked; and listed is not readable** (#94). An archive in the
    library used to have one story: `extract.rs` writes the whole thing beside itself, which is
    what a game's cwd needs and nothing else. Reading what is inside is a second thing, and it has
    to stay a second thing — `archive.rs` has **no write path**, so a zip-slip entry has no
    folder to escape into, a listing never decompresses (it reads the central directory), and an
    entry's bytes reach the viewer in memory. That structure is what makes the rule true without
    anyone having to remember it: nothing here can overwrite a game's own files, because nothing
    here can create a file. The other half is that an answer and an empty answer are different
    facts: a container this build cannot read, an archive whose index will not parse, an archive
    that has been deleted, and an archive with nothing in it each say which one they are, and every
    entry that cannot be read carries a sentence naming itself — password-protected, method 12,
    a path outside the archive, no size in the index, bigger than the size this app will walk per
    seek. Those ceilings are measured, not assumed: a stored entry's window is a positioned read
    and a deflated entry's window is a walk from the start of its stream, so the two are not allowed
    the same size. **The shape belongs to the container, not to the rule**: a zip entry can be
    windowed and a rar entry cannot be read partially at all, so a rar video is refused where it is
    listed rather than streamed at a ceiling, and a rar picture is read whole inside the inline
    ceiling. Both still mean the module writes nothing: the rar branch has no write call in it either,
    and a census over a folder holding a rar stays unchanged after listing and reading. #137 put the
    rar *unpacking* in `extract.rs`, which is the one module allowed to create a file; `archive.rs`
    gained no write call for either container.
    `docs/TESTING.md` item 70 carries the measurements and the numbers they set.

53. **Big clips may live as plain files in a folder the user picked; the vault keeps only a
    name** (#75, #102). Ruling 2026-12-31: bytes go in the vault, and on disk for games and animated
    content over a size the user sets, in a folder the user picks, default stated. What keeps the
    must-stay-true rules true without anyone having to remember them: `storage_class` is the only
    place family and size meet, inside the store, over-not-at, so no caller can forget a parameter;
    a still picture and a thumb never land there and the stream still writes only socket bytes
    (invariant 48 unchanged); the row holds a bare name inside the app's own `goon-media/` subfolder
    and `data` stays a zero-length BLOB, so the database carries no location and leaks nothing
    viewable (v18); the store's `.part`-then-rename is the only write, every failure path deletes
    its `.part`, and what no row names is swept when the folder is set — the only sweep, not one
    per unlock; Nuke destroys the folder through the one `erase_everything` the crypto-erase drill
    proves, never a second implementation; scrub-on-lock removes only `Thumbs.db` inside the
    subfolder — Explorer's copy of what the user looked at, never the originals; and a missing file
    names itself rather than answering empty. Not measured: real Explorer behaviour (the test
    plants the file), a store killed between write and insert, and a file-row read against a
    BLOB-row read — so the 32 MiB default is an estimate, printed as such in Settings and named in
    `DEFAULT_SPILL_MB`. Moving the picked folder later is neither implemented nor ruled (#101's
    move rule was never extended here); a row's bare name means a moved folder simply stops
    playing. `docs/TESTING.md` item 105 carries the fifteen falsifications behind each rule.

## 5. Testing

**Which gate runs when is `docs/GATES.md`** — Tier 1 per change (the row seconds sum to **6 s**,
measured as `w139rev`: 15 rows; the 14-row tier before it took 3-5 s as `flow9` and `flow10`), Tier 2
per card (the crates that changed), Tier 3 once per push, `-Tier mutate` for the standing
falsifications. The list below is the whole set; a tier is a subset
of it, and one push produces one Tier-3 verdict. What each node check asserts is written **once**, in
`docs/TESTING.md` §1 — that list is where a new check gets its line, and
`tools\doc-headings.js` (a markdown heading with nothing under it is a lost section body) and
`tools\wire-readers.js` (#139: a wire key with no reader is a finding, printed and ruled on, never
deleted) joined it on 2027-01-01.

```powershell
. tools\dev-env.ps1
cmd /c "cargo test --workspace > tools\cargo-test.log 2>&1"
```

- `vault` — keyfile roundtrip, wrong-passphrase rejection (AEAD + SQLite
  header checks), passphrase change keeps data key, nuke removes files.
- `locator` — pointer roundtrip + resolve against a real temp vault.
- `goon-core` — schema idempotency, media put/replace/dedup.
- `importer` — version/title parsing, engine fingerprints (Ren'Py, RPGM w/
  System.json title, non-game rejection).
- `bookmarks` — Netscape parser (entity decoding, including entity-escaped
  `file:///…` links), and a real-vault roundtrip proving local `file:///…mp4`
  / `.png` bookmarks and direct booru CDN links import as **media** (the M1
  field report said they landed in "unrecognized").
- `ingest` — classify() for every supported shape (post pages, `…/file.gif?9000001`
  CDN links, `file:///C:/…`, UNC, mirrors), `local_path` Windows path handling,
  and the HTML parsers (e-hentai gate vs gallery, DLsite og:*, f95 og:title →
  title + version + engine tags). All parse-only: no network in tests.
- live probes (`http.rs`, `ingest.rs`) stay `#[ignore]`d and read their target url
  from the environment (`GOON_PROBE_*` via `probe_url`): no url naming a real item is
  committed, so a probe without a target names the variable it wanted.
- `jobs` — one job per kind, progress visible in the snapshot, `cancel` /
  `cancel_all` reach the work loop, finished list bounded.
- `bookmarks` (job path) — a pre-cancelled import stops early and reports
  `stopped: true`; the finished job's snapshot shows the full total.
- `archive` (#94) — a container is listed from its own index, one entry is read in memory, and
  every refusal names its entry. What a seek costs and where the ceilings sit are **printed**, not
  asserted; `docs/TESTING.md` item 70 carries the numbers.

When M3 site-packs land: save HTML/JSON **fixtures** per site and test
parsers against them (site redesigns must become failing tests, not silent
breakage). Network tests stay opt-in; the enrichment path is exercised
manually.

Frontend (Svelte 5 — there is no JS test runner in this repo):

```powershell
Set-Location apps\desktop
& "$env:ProgramFiles\nodejs\node.exe" ..\..\tools\view-zoom-check.js  # viewer zoom arithmetic
& "$env:ProgramFiles\nodejs\node.exe" ..\..\tools\query-suggest-check.js  # query box completion arithmetic
& "$env:ProgramFiles\nodejs\node.exe" ..\..\tools\slide-pace-check.js     # #123: the slide pace is a value the field writes, read inside the timer's own effect, and the bar's keymap yields to a focused field
& "$env:ProgramFiles\nodejs\node.exe" ..\..\tools\command-readers.js      # #119: every command the page calls exists, and every command that exists has a reader
& "$env:ProgramFiles\nodejs\node.exe" ..\..\tools\job-kind-check.js       # #60: every job kind the crate starts has its own strip label, and an unknown kind prints its own name
& "$env:ProgramFiles\nodejs\node.exe" ..\..\tools\extension-check.js      # the two clip trees are still one program (#70)
& "$env:ProgramFiles\nodejs\npm.cmd" run build                        # vite: types + bundle
& "$env:ProgramFiles\nodejs\npm.cmd" exec --yes svelte-check -- --threshold warning
```

- `tools\view-zoom-check.js` imports `apps/desktop/src/lib/view-zoom.ts` directly
  (node ≥23 strips the types), so the numbers the viewer prints are asserted rather
  than eyeballed. Anything in the UI that can produce `NaN` — a scale, a percentage,
  a byte count — belongs in a pure module with a check like this one: the reported
  `NaN%` came from `mediaEl` written without its `()`, i.e. dividing by a function
  reference (`undefined`).
- `tools\job-kind-check.js` (#60) owns the activity strip's job words: every kind the crate starts
  has a row in `JOB_LABELS`, no row names a job nothing starts, and an unknown kind prints **its
  own name** rather than another job's label. It reads the shipped `activity.svelte.ts` instead of
  importing it — that module holds module-level `$state` and imports `@tauri-apps/api/core`, so
  node cannot load it — cuts the pure helpers out, strips their type annotations and calls them,
  so the table under test is the one that ships.
- `tools\extension-check.js` (#70) owns the two clip extension trees: every shared file is
  byte-identical or differs only by a delta the tool names, both sides must call the same
  context-menu ids, route names, `fetch` call sites and host grants, and every route and cookie
  host has to appear in `companion.rs` as well — the one file that knows what the app serves. The
  policy that only loopback may be fetched, and that the cookie hosts are exactly the sites the
  app accepts cookies for, stays in
  `companion.rs::extension_sends_to_loopback_only_and_its_cookie_hosts_match_the_app`: this tool is
  the parity half, and it repeats the loopback rule on purpose, because that test only runs under
  `cargo test` and a gate that cannot fail on its own is not a gate. `--self-check` doctores eight
  copies of both trees under `%TEMP%` and prints that every note fired — including the one that
  keeps an allowlist honest: a documented delta that stops happening is reported, so the list
  cannot widen by forgetting.
- `svelte-check` is **not** a devDependency (nothing is vendored for the frontend), so
  it runs through `npm exec --yes`. It must print 0 errors **and** 0 warnings: that is
  what catches a `currentTarget` typed as `Element`, a possibly-null ref, and the
  leftover of a deleted `*Msg` variable.
- No browser is installed on this box, but **the app's own exe is one**: the WebView2
  runtime answers the DevTools protocol on a loopback port, so a real session can be
  measured. `tools\viewer-layout-probe.js` (run it through `tools\webview-layout-test.ps1`) starts
  a *copy* of the **debug** exe of the checkout that owns the script — as
  `tools\filter-ui-probe.js` does, with `GOON_PROBE_EXE` as the override — in
  `%TEMP%\goon-viewer-probe` with its own throwaway vault, imports generated PNGs of exact pixel
  size, clicks the real card and then the real **Fit** / **1:1** buttons, and prints the box the
  stage really got, what the app claimed, and what the engine drew. Both viewer probes used to
  name `C:/Source/TheGoonFlow` and its **release** build outright, which measures a binary with
  no particular relation to the tree whose view is under review; the real-material probe takes
  its gitignored link list from `GOON_PROBE_CASES` for the same reason.
  `GOON_PROBE_EXE` on the query-box probe (#76) is how the **shipped artifact** gets measured by
  the same 37 cases instead of a hand-copied exe over `target/debug/GoonFlow.exe`: mtime cannot
  judge a binary built elsewhere, so an override turns that guard off and the run prints the
  build's sha256 and size as its identity. And because the probe closes GoonFlow **by image
  name**, it first refuses to run while an instance outside its own scratch folder is up —
  a release artifact and a debug build share that image name, so "kill any GoonFlow" would
  otherwise close a session that is not the probe's, including one under a field round.
  Since #73 that refusal is **one implementation**, `tools\probe-guard.js`, which the
  query-box probe, `tools\bulk-store-probe.js`, `tools\viewer-layout-probe.js` and
  `tools\viewer-real-media-probe.js` all call: two copies of a safety rule
  drift, and the copy that fires is the one nobody read. It has two halves, and the second is
  the one that was missing at first: a foreign path is refused, **and a process list that
  cannot be read is refused too** — the query prints a sentinel after its rows, and a reply
  without it is "I could not find out", never "nothing is running". A check that cannot fail
  reports success, which is the same mistake #80 removed from `verify-artifact.ps1`. Both
  refusals exit `4` (*not measured*, the house vocabulary of `tools\check-report.ps1`), not
  `1`, because a probe that declines to run says nothing about the app.
  `tools\probe-guard-check.js` is the guard's own no-vault self-check.
  It is how the 2026-11-22 Fit / 1:1 report was found: the arithmetic test and the CSS
  contract were both green while the live app printed `0×0 px, shown at ?%` and disabled
  1:1. It asserts the app's own words — contained at Fit, 1:1 drawing the frame's own
  pixel count, the whole picture inside the stage's scroll area, and no `?` or `0×0` in
  the readout or the info line. Since #71 it asserts the chrome's geometry
  too: one bar height across on-open / 1:1 / Fit at the default window **and** at the app's own
  `minWidth` floor, the `Fit would be N%` promise equal to the number Fit then prints, and no
  button row pushed past the window. It can also put the pre-fix rule back — one injected
  `<style>` with `.viewer-bar { flex-wrap: wrap }` — and reports whether those notes fired, since
  a chrome check that cannot fail reports success (the same mistake #73 took out of the guard).
  The copy has no `flow.cfg`, so no real vault is ever
  attached, and like the other live tools it stops running instances first because the
  single-instance plugin would otherwise hand off.
- `tools\build-identity-probe.js` measures the other direction of the same honesty: a window
  saying **what it is**. It launches a byte copy of the debug exe in
  `%TEMP%\goon-build-identity-probe` with its own throwaway vault, hashes those bytes in node, and
  requires that `build_info` names them — sha, size, commit, compile moment — that the settings
  panel shows them as a chip, a tooltip and a selectable line, and that no window title carries any
  of it. Two rounds make that worth something: one presents a **second file** (the same exe with one
  byte appended) as the subject, so the sha, size and chip notes must fire; the other points the
  app's own `set_chrome` at a title quoting the commit and the sha prefix, so the decoy note must
  fire. A note that fails to fire ends the run as a failed check, never as a pass. Patching the
  answer from inside the page is not available — `__TAURI_INTERNALS__.invoke` is
  `writable: false, configurable: false`, and the probe prints that — which is why the baseline
  swaps the subject instead: an earlier draft of this probe patched `invoke`, the assignment was
  silently refused, and it reported `all cases OK` from a round that had changed nothing at all. The
  Copy button is clicked with real input events for the same family of reason: measured on the same
  button, a synthetic `.click()` got the app's "copy failed" answer while a real pointer event got
  its "copied" one. And the toast stack is cleared before that click, because `toast()` re-times an
  identical line instead of stacking it (#88), so a second identical toast is no new node to count.
- **A press sent through the DevTools pipe is not a press** (#95). `Input.dispatchMouseEvent` is
  injected *inside* the browser: it never crosses the window manager, the DPI scale or the window on
  top, and it lands exactly where it is told. `tools\real-pointer-press.ps1` makes the other kind —
  `SetCursorPos`, then `SendInput` down, hold, up, cursor put back and the put-back verified — and
  refuses at exit `4` rather than clicking blind: one titled top-level window of that pid, that
  window foreground, and the window `WindowFromPoint` names at the aimed point hanging off it by
  `GetAncestor(GA_ROOT)`. That last test is by ancestry, not pid, because the *child* WebView2
  window's pid is the browser process — measured `pid 8500` for an app at `pid 3440` — so a
  same-pid test would refuse every press into a Tauri page. It moves the **real cursor**, so it
  presses only inside the window it started and puts the cursor back where it found it;
  `-LeaveCursor` is the one case where the caller keeps the cursor there (so the page can be read
  while the pointer is still on it) and is then expected to put it home with `-RestoreX/-RestoreY`.
  A **resize** has to be made the same way: `Browser.setWindowBounds` resized the *web contents*
  without moving the native window, so the page reported a 420 px viewport while this tool still read
  the old client origin and the press that followed reached nothing — the page logged no pointer
  event at all (measured 2026-12-24, `%TEMP%\goon-dev\realpress11.log`). `-ResizeClientH …
  -ResizeOnly` goes through `MoveWindow` instead, prints the size Windows actually allowed rather
  than the one asked for, and `-RestoreBounds x,y,w,h` puts the window back and verifies it.
  `tools\suggest-real-press-probe.js` is what that tool was written for: one candidate panel,
  pressed and hovered fourteen ways, with the page's own event trace and every CSS point inside the
  list classified by `elementFromPoint`. It found the card: 2 322 of 13 365 points inside the panel
  — its padding, its row gap, its rounded corners — took no option, and no pointer press put any row
  on, so the list had a keyboard choice and no pointer one. The same tool found a third thing: under
  the app's own minimum window height the list kept its fixed `16rem` and drew 9 087 of its own
  points outside the window, so the panel takes the room the window has under the box. All three are
  fixed and re-measured; `docs/TESTING.md` item 73 holds the numbers.
- Generated fixtures pass for arithmetic the engine agrees with, which is not the same
  as the library. `tools\viewer-real-media-probe.js` is the probe for **the material
  users actually keep**: it clips the links in
  `tools\viewer-real-media-cases.json` (a booru file link, an animated gif, a
  cookie-gated gallery page, an mp4 it imports and then stores) and measures every
  item at two window sizes in a throwaway vault
  (`%TEMP%\goon-viewer-probe-real`). That cases file is **gitignored on purpose** —
  the links come out of someone's real library and this repository is public; copy
  `tools\viewer-real-media-cases.example.json` to it. Cookie-gated hosts read their
  cookie from `GOON_F95_COOKIE` / `GOON_EH_COOKIE`, which are never printed or
  committed. What the probe asserts: the info line
  describes the frame that is on screen (not the tile that stood in for it), that **Fit
  fills the box whatever the picture's size**, that 1:1 draws the frame's own pixels,
  that ± and 1:1 are usable for a video and a gif, and that nothing spills out of the
  stage at Fit. That is how the 2026-11-23 report was pinned: the generated PNGs were
  still green while a real 1200×850 jpeg was drawn at 77% of the box, a 176×256 gif at
  23%, and a stored clip was laid out past the bottom of the stage. `--reuse` re-measures
  the vault an earlier run filled.

## 6. Adding things (patterns)

- **New command**: add to `lib.rs` (mirror the scoped `inner.opened` lock
  pattern — never hold the `MutexGuard` across `.await`), register in
  `generate_handler!`, mirror the type in `api.ts`.
- **New site support**: add it in `ingest::classify` (host → `SiteRef` with a
  `Mode`) and, if it has an API or scrapeable page, `ingest::fetch_meta`
  (return a `Meta`: title / store_bytes / thumb_bytes / tags / version / note).
  Also list it in `ingest::KNOWN_SITES` so the Settings panel can enable/disable
  it, set its cookie and its `rate_ms`. Bookmark import and "+ Clip URL" both
  go through this one path — that's deliberate, so the M4 extension needs no new
  logic. DESIGN §6 keeps the split: Rust ingestors for API-backed sites,
  declarative site-packs (M3) for selector-based ones.
- **Media policy**: images get stored in the vault (`put_full_image` +
  `put_thumbnail`); **videos stay links** (note on the item), because a 400 MB
  BLOB would make the one-action nuke slow and the DB unwieldy.
- **New site support, gated**: check `db::site_enabled(conn, site, !is_mirror_site(site))`
  before any fetch; disabled sites must produce a visible "site off" line in the
  report, never a silent skip.
- **Async commands + DB**: do all DB writes in sync scopes before/after the
  network phase (see `bookmarks::import_bookmarks` two-phase flow).
- **Long-running commands**: mark the tauri command `async fn` (runs off the
  main thread), start a job, pass `&JobHandle` into the importer, and
  `job.finish(note)` on both paths. Reports carry `stopped: bool` so the UI can
  say "stopped early — what came in is kept".
- **Progress: polling, not events**: the frontend (`lib/activity.svelte.ts`)
  polls `list_jobs()` — 800 ms while a job is live, ~4 s idle — instead of
  receiving tauri events. Fewer moving parts, and a late-loading webview still
  sees what happened. Job *state changes* fan out through `onActivityChange()`,
  which is what makes the grid re-read while items are still arriving.
  Buttons consult `jobState(kind)`: only a second job **of the same kind** is
  disabled — a running bookmark import must never grey out Lock, clip, or the
  game importers.
  **One writer per job.** `JobHandle::set_progress` overwrites `done`/`total`
  unconditionally, so a nested worker that reuses the parent's handle destroys the
  parent's counts (#49: batch re-enrich showed `0/1` forever because
  `ingest::reenrich_item` set progress per *source*). The job's owner is the only
  caller of `set_progress`; anything working *inside* the current item takes
  `job.child()`, which shares the cancel flag and writes **nothing else**. What it
  used to publish — `sub_done`/`sub_total`/`sub_current` — is out of the wire (#60:
  no reader drew it), so a nested `set_progress` and a nested `set_note` are both
  ignored rather than moved somewhere else. The strip has two lines per row,
  `current` (the item the run is on) and `note` (the sentence about it), and both
  belong to the owner; they are what carries what those three fields said twice.
- **Thumbnails**: always through `goon_core::media::put_thumbnail` (hash,
  dedup, size cap in one place).
- **Probe the site, then write the parser.** Every ingest bug so far came from
  assuming a page shape. The measurements below are what the code depends on; the
  ones marked *re-measured* were re-checked on 2026-11-14 with **this app's own
  UA** (`TheGoonFlow/0.1 (personal library; user-initiated clip/import)`), because
  a marker that only holds under a browser UA is not a marker this app has. The
  ignored tests `ingest::tests::eh_live_clip_rehearsal`,
  `ingest::tests::eh_cookie_verdicts_live` and `http::live_probe` re-run them
  against the live sites.
  - **rule34 / gelbooru: the metadata api is the bot wall, the file host is not**
    (*re-measured*; this reverses what #50 first assumed). The danbooru api
    (`index.php?page=dapi…`) **and** the post html page answer `403 text/html`
    with `cf-mitigated: challenge` to the honest UA, to a browser UA and to no UA
    at all. The CDN answers that same post's file at `200 image/jpeg 678 634 B`
    to all three. So a link that **names a file** is classified
    `Mode::DirectMedia` and never sent to the api, even when a post id can be
    read out of the query (`…jpeg?9000003`) — the id is kept so the note can name
    the post it came from, and the note says plainly that the tags could not be
    read. A link that names no file is a post page, and that still goes to the
    api. **e621 is the exception**: its api and its file host both answer 200, so
    its post pages keep the api path and keep their tags.
  - rule34 CDN file URLs carry the **post id in the query**
    (`…/9004/<md5>.png?9000016`) — free identity to verify against.
  - **f95zone without a login cookie** returns the thread with a "register to …"
    wall and **zero** post images. With a saved cookie the page grows
    (~290 KB → ~449 KB) and the art appears, **lazily**: `<img
    class="bbImage lazyload" src="data:image/svg…" data-src=
    "https://attachments.f95zone.to/…">` — 20–26 of them. Never use `og:image`
    there, it is the site logo. See #46.
  - Those attachment URLs answer `content-type: image/avif` even when the path
    ends `.jpg` → sniff the bytes, don't trust the extension.
  - **e-hentai's gallery page (2026) names no `<img>` for its previews at all**
    (*re-measured*): the cover is `<div id="gd1"><div style="width:250px;
    height:131px; background:transparent url(https://ehgt.org/…webp) 0 0
    no-repeat">` and the 20 grid tiles are boxes in **one** 4000x300 sheet on a
    per-gallery `*.hath.network` host, each written as
    `url(<sheet>) -200px 0 no-repeat`. So a preview is (sheet, x, y, w, h) and the
    only honest cover is a **crop** (`media::crop_tile`, which refuses a box that
    does not fit the sheet instead of clamping it). `gdtm` and `og:image` are gone
    from the page. **Since #140 the clip does not use this box**: the gallery's own
    page 1 is the item's picture and the sheet is never fetched; `crop_tile` has no
    production caller and the parsed cover has no consumer — both kept with green
    tests, deleting either is its own decision.
  - **`/g/<gid>/` without the gallery key is a bare apache 404 (236 B)**
    (*re-measured*) — that is exactly the `http 404 Not Found` #46 was filed with.
    The key is read **out of the page that links the gallery**
    (`eh_gallery_link(html, root)`), never guessed, and that is also how a `/s/`
    link finds its gallery.
  - **The `/s/<imgkey>/<gid>-<n>` slideshow page is worth fetching**
    (*re-measured*): `200`, 4 534 B, and it carries
    `<img id="img" src="https://<rand>.hath.network/h/<hash>-…-1200-630-jpg/keystamp=…;fileindex=…;xres=org/9000009_0.jpg">`
    — the **full art of that one page**, which answered `200 image/jpeg
    177 497 B` with our UA, referer or not, cookie or not. The host and the
    `keystamp` are handed out per request, so the *page link* is what gets
    remembered as a candidate and `store_picture` re-resolves the page for its
    bytes. (`api.e-hentai.org/api.php` with `{"method":"showpage",…}` was probed
    and answered a 32 B error — not needed.)
  - **Cookie probes are one page fetch on the polite lane**, and the marker must be
    a route that answers a guest and a member *differently*: f95's home page
    (`>Log in<` / `>Register<` = guest), e-hentai's `favorites.php` (guest `302 →
    bounce_login.php?b=d&bt=1-6`, member `200` 11 496 B, stable over three runs).
    exhentai has **no honest marker for this client**: `favorites.php` gives the
    `302 → forums remoteapi` hop to a guest and `200` with **0 bytes** to a real
    cookie, a made-up `ipb_pass_hash` and a real member id with that bad hash
    alike — so its verdict is `Live::Inconclusive`, and the UI shows "the site
    could not tell" instead of a green light. A route that answers the same thing
    to everybody is worse than none: `https://e-hentai.org/g/` is a 404 for guest
    and member both, which is how a good cookie got accused of being stale.
  - Cookies are stored and replayed verbatim as the `Cookie` header, and that
    works: a hand-pasted f95 cookie (`xf_session`, `xf_user`, `xf_csrf`,
    `cf_clearance`) unlocked the page above. When a source yields nothing, check
    the *parser* before blaming the cookie (#38, #46).

- **Never put a sentence in the same flex line as the controls it describes.** A long
  text node has an enormous max-content width, so it wins the space argument: the
  items that are allowed to shrink (`min-width: 0`) collapse to a stub and the text
  overlaps whatever is left. That is exactly how #38's "tiny text box, buttons
  vertical, text over the buttons" looked after the first `flex-wrap: wrap` attempt —
  wrapping only decided *how* the wreckage was stacked. `app.css` now gives the
  Settings site row real tracks: `.site-row` is a grid
  (`190px max-content max-content`), `.site-cookie` and `.cookie-state` each take
  `grid-column: 1 / -1`, the paste input has `min-width: 16rem` (10 rem under 900 px
  wide), and the buttons are `flex: 0 0 auto; white-space: nowrap`. The verdict is
  also the box's `title`, so it can be read as a tooltip instead of a row. Same rule
  in the viewer: `.viewer-note` is `position: absolute` over the stage, so no caption
  buys its width out of the picture.
- **A control bar that sits beside a measurement gets one line and no more** (#71). The viewer's
  bar is the stage's leftover, and the stage is the box Fit measures the picture against, so a bar
  that wraps when its own sentence grows moves the percentage that sentence is printing: measured
  `63 → 116 px` of bar, `755 → 702 px` of stage, and a promised `181%` drawn as `168%`. So
  `.viewer-bar` is `flex-wrap: nowrap`, the fact line is `min-width: 0; overflow: hidden` with an
  ellipsis whose whole text is the tooltip, and the buttons are `flex: 0 0 auto` — the same track
  rule as the site row above, applied to a bar that had grown by accident rather than by design.
- **Zoom and other on-screen arithmetic is a pure module.** `lib/view-zoom.ts` owns
  fit / scale / ceiling / percent and `tools\view-zoom-check.js` asserts it, because a
  component cannot be tested. Model (rewritten 2026-11-22, measured by
  `tools\viewer-layout-probe.js`; fit re-measured 2026-11-23 by
  `tools\viewer-real-media-probe.js`): `scale` is *screen pixels per picture pixel*, so
  **1:1 is scale 1 whatever the picture is** and the readout is `round(scale × 100)`;
  `fit = min(box.w/natural.w, box.h/natural.h)` is only the scale the **Fit** button
  picks, and picking it is a mode (`fitMode`) that any manual zoom leaves.
  - **Fit fills the stage in whichever direction that needs: it shrinks a frame bigger
    than the window and enlarges one smaller than it.** The `min(..., 1)` cap was the
    2026-11-23 bug: a 1200×850 jpeg in a 1888×1105 stage was laid out at 1200×850
    (77% of the box) and a 176×256 gif at 176×256 (23%), with Fit and 1:1 both lit and
    pressing Fit doing nothing — which is most of an imageboard library. Fit is still
    bounded by the box, so it can never lay out more pixels than the window has; the
    bar prints what it used (`278%`) and says `Fit is enlarging it to fill the window`.
    `fitIsOneToOne` is the only case where Fit and 1:1 coincide, and it needs the stage
    to be exactly the picture's own size.
  - **The frame's own pixels come from the thing that is actually on screen.** For a
    still that is the decoded `ImageBitmap`; for a gif the `<img>`'s `naturalWidth`; for
    a video the `<video>`'s `loadedmetadata` (`videoWidth`/`videoHeight`). A stand-in
    tile may not claim a size for a media kind it is not: measured live, the tile that
    stood in for a 25 MB clip set `natural` to 360×268 and nothing took it back, so the
    bar described a 1280×954 picture as `360×268 px, shown at 100%` while Fit and 1:1
    had nothing to measure against. `resetView()` clears the size on every navigation.
  - `box` is measured from the **stage's border box less its padding**, never from the
    media box. The media box used to be a flex item sized by its own content, so a
    zoomed picture raised the stage's scrollbars, which shrank the box, which changed
    the `fit` the 1:1 button had just used: measured 1:1 on a 2400 px frame drew
    2367 px while the bar read 99%.
  - `scale` is applied as the media's own `width`/`height` in CSS px, **not** as
    `transform: scale()`. A centred transform puts part of a zoomed picture outside the
    scroll container, where it cannot be scrolled to (measured: scroll width 1868 for a
    picture drawn 2367). `.frame-box` is pinned to the stage
    (`position: absolute; inset: 1rem`, `inset: 0` in fullscreen) and is a grid; the
    media takes `margin: auto`, which centres it while it fits and start-aligns it when
    it does not, so the whole frame stays reachable. The grid's single track must be a
    **definite** size (`grid-template-rows/columns: 100%`): with `auto` tracks,
    `max-height: 100%` on the child resolves against a track sized by that same child,
    so the cap is vacuous — measured 2026-11-23, a stored 1280×954 clip was laid out
    1280×954 inside a box that had 712 px of height, and Fit could not touch it.
  - `scaleCeiling` caps zoom *past* 1:1 at `MAX_DRAWN_PX` (the WebView2 texture limit),
    but 1:1 itself is never clamped away — a button that silently refuses to reach 1:1
    is worse than one that stops early.
  - Controls: **Fit** (`0`) and **1:1** (`a`) carry `class:active` / `aria-pressed`, the
    ± buttons are disabled until the frame's own pixel size is known, and the
    percentage is a separate non-clickable readout — never the label of a button. A
    size that is not known prints `?` and says so on hover; it must never print
    `0×0 px` or a fabricated 100%. (The size was read *after*
    `transferFromImageBitmap` for a while, and a detached `ImageBitmap` reports `0×0`:
    that is what made 1:1 disabled itself, the bar read `zoom 100%` for a picture drawn
    at 45%, and the info line said `0×0 px, shown at ?%`.)

## 7. Release-ish notes for contributors

- MIT licensed (DESIGN D5).
- Keep `cargo test --workspace` green (via `tools\run-test.ps1`), clippy clean of
  warnings (`tools\run-clippy.ps1` must report **0** — and only a run after
  `cargo clean -p goon-core -p goonflow-desktop` counts, because a warm cache checks
  nothing and prints nothing), if you add a warning on purpose give it
  `#[allow(...)]` with a comment saying why, exactly as `update_item` in
  `crates/goon-core/src/db.rs` does for its argument list, and keep
  `npm run build` warning-free (svelte a11y warnings count). (`list_items` in
  `src-tauri/src/lib.rs` used to be the worked example of that allow; #76 stage S6
  deleted the function, the wire and the allow together.)
- "clippy reports 0" is a claim about a version, so the version is on the record: clippy
  `0.1.99` from `rustc 1.99.1 (58cf8f9c3 2026-10-13)`, LLVM 23.1.1, read from
  `cargo clippy --version` with `tools\dev-env.ps1` sourced on 2026-12-30. Nothing pins it —
  there is no `rust-toolchain.toml` — so a clippy upgrade can turn committed code red with no
  commit behind it, which is what #127 found.
- And the gate has to be *run*: `run-release.ps1:132` builds, `run-test.ps1` tests, and
  `run-clippy.ps1:12` runs clippy without `-D warnings`, so a clean exit there can sit on top
  of warning lines. Any clippy claim needs the strict form
  (`cargo clippy --workspace --all-targets -- -D warnings`) with `tools\dev-env.ps1` sourced —
  without it the run dies in `dav1d-sys`' build script and reports `101` for the wrong reason.
- The session media stream binds `127.0.0.1` and nothing else (invariant 48). A build that
  binds another address turns decrypted vault bytes into a network service, and no test catches
  it as well as `tools\webview-range-probe.js` does: that probe reads the answers, requires
  `Cache-Control: no-store` on each, requires the port to refuse connections after Lock, and
  requires that no answer carries a body whole.
- Every build names itself (invariant 50): `build.rs` stamps the commit, the count of tracked files
  that disagreed with it at that moment, and the compile moment into the exe, and Settings prints
  those with the sha256 of the file it is running from. A build cut from a dirty tree is labelled
  dirty — the same count `tools\run-release.ps1` records — so a report can tell `commit a3485eb`
  from `this folder`. Nothing of it is written to a file: the answer is given on request, and
  `tools\build-identity-probe.js` checks it against the bytes it launched.
- Commit style: small, milestone-scoped (`M0: …`, `M1: gelbooru ingestor …`).
- Never commit vault material: `.gitignore` covers `flow.cfg`, vault dirs,
  `target/`, `node_modules/`, build logs under `tools/*.log`. Shape counts too: a
  fixture URL or id must stay the shape it stands in for (invariant 33), and the
  check is the test named in §4 item 30, not a second scanner: added lines end
  up in the tree that test already reads.

## 8. Portable release build

```powershell
. tools\dev-env.ps1
cd apps\desktop
npm run tauri build
```

or the way artifacts are actually cut and signed off here:

```powershell
powershell -ExecutionPolicy Bypass -File tools\run-release.ps1 -tag m20
powershell -ExecutionPolicy Bypass -File tools\verify-artifact.ps1
```

`run-release.ps1` runs the frontend build first, because `cargo build --release` never runs
tauri's `beforeBuildCommand`: without that step the exe embeds whatever `apps\desktop\dist`
happened to hold. It then touches `dist` so cargo re-runs tauri's codegen — the build script
watches the dist **directory** only (tauri-build-2.7.4 `codegen/context.rs:96`), not the files
inside it — and `verify-artifact.ps1` step 0 proves the result: the window must come from
`http://tauri.localhost/` and the binary must contain the hashed asset names that
`dist\index.html` references right now. Plain `cargo build --release` is fine too, but only
with `custom-protocol` on (invariant 23 in §4) — otherwise the exe loads the dev URL and shows
WebView2's "can't reach this page".

**What a release sha is allowed to claim** (#80). A sha is a fact about bytes, and those
bytes come from a commit *and* the folder that built them. `run-release.ps1` now records
`git tip at build`, whether `git status` was clean, and how many tracked working copies are
not their blobs, so the record says what it was built from instead of leaving that to
memory; `verify-artifact.ps1` step 4c asks whether the working copies equal their blobs, 4d
whether the tree is clean, and 4e whether the record's own tip is still the tree's tip. A
sign-off therefore has to be run-release + verify with nothing committed in between: after a
new commit, 4e says **not measured** rather than pretending. Whether one commit really builds
one exe has now been run at two tips —
`tools\clean-tree-build.ps1` exports HEAD with `git archive` (blob bytes, so `.gitattributes`
decides line endings, not the operator's editor), proves the export file-by-file against its
blob objects, builds the UI and the workspace there with its own `CARGO_TARGET_DIR`, and answers
its questions in the three states the house uses. The answer is **no, measured**: the export
builds the **identical frontend digest** and never the recorded exe (512 B apart, both times).
Reading the two files says where: 13 strings whose only difference is the build-folder prefix —
all OpenSSL's compiled-in paths, 34 bytes longer each — plus the linker's timestamps and OpenSSL's
`built on:` stamp, and the linker's `REPRO` entry, which differs between folders without holding
a path. Rebuilding the same commit in the same folder at a later moment moves **28 bytes and
nothing else**: four timestamp fields, 16 bytes of the CodeView identifier, four bytes of that
stamp; `.text` unchanged. So **a release sha names commit + build folder + moment**, and the
frontend digest is the part that is re-derivable from the commit alone. A card may quote "the
frontend digest" and "the exe that passed these checks"; it may not quote "this commit builds
these bytes" unless the timestamp and the build prefix are pinned, which nothing here does.

Outputs:


- `target/release/GoonFlow.exe` — the all-in-one executable (frontend +
  everything statically linked; only requirement is the WebView2 runtime,
  preinstalled on Win 10/11). Copy it anywhere — the pointer file (`flow.cfg`)
  and any vault you create live beside it.
- `target/release/bundle/msi/` and `.../nsis/` — installers for people who
  want one (we recommend just carrying the exe for the portable story).

Release builds are slow (vendored OpenSSL + full optimization). Unsigned —
SmartScreen will warn; that's expected until there's a signing identity.
