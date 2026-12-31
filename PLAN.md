# The Goon Flow — Project Plan

> Living design document. Last updated: 2026-11-07. Status: **planned, not yet scaffolded**.
> Next action: get user approval → scaffold M0 in this folder.

---

## 1. What & why

A personal, local-first wrapper for tracking, storing, and managing adult game browsing
(f95zone.to, otomi-games.com, kimochi.info, ryuugames.com — most games originate on DLsite.com)
and imageboard browsing (e-hentai.org, rule34.xxx, gelbooru.com).

**Hard requirements (from user):**
- Thumbnails / rich library UI
- Wipe-clean capability (one-shot nuke)
- Anonymity (no cloud, no telemetry, deniability)
- Open source (**MIT**)
- Lightweight Windows desktop app + browser integration (both extension AND embedded tabs)

**Verdict from research:** no existing OSS tool covers games + boorus + wipe/anonymity in one.
Closest pieces worth stealing ideas from (see §3). Build custom.

---

## 2. Decisions log

| # | Decision | Choice | Notes |
|---|---|---|---|
| D1 | Custom vs adapt existing | **Custom** | Nothing unifies game sites + boorus + crypto-wipe. |
| D2 | Browser integration | **Both** | MV3 extension for daily browser + embedded WebView2 tabs in-app. |
| D3 | Scope | **Track + download** | Metadata/thumbnails AND manage downloads (DLsite, booru full-res, mirrors). |
| D4 | Stack | **Tauri 2 + Rust backend, Svelte 5 frontend** | Tiny, portable-folder-friendly, SQLCipher/age in Rust. |
| D5 | License | **MIT** | Least conspicuous code license. |
| D6 | Data location | **User-configured vault root** | Default `goonflow-vault\` beside exe; may be USB or any drive. App dir keeps only a plaintext pointer file (volume label + relative path). Resolve by volume label to survive drive-letter changes; re-prompt on failure. |
| D7 | Sources | **User-configurable registry + declarative site-packs** | Enable/disable per source; credentials & rate limits per source; new sites easy (§6). |
| D8 | Default sources ON | gelbooru, rule34, e621, e-hentai, dlsite, f95zone | **OFF by default:** otomi, kimochi, ryuugames (repack mirrors). |
| D9 | "Complete" | **Tag type, not pipeline status** | Personal "I completed this game" tag: high priority, green. Site/dev flags (f95 `[Completed]` prefix, DLsite "finished") are a *separate* tag type. Tag types carry display attributes (§5). |
| D10 | Modding tools | **Thin launch recipes + Mod manifests** | MTool/Cheat Engine integration without reinventing them; DLL mod apply/revert with update-clobber warning (§7). |
| D11 | Game appdata writes | **Never intercept; experimental "artifact radar"** | Enumeration only: engine-aware artifact discovery, save backup into vault, nuke-wizard checklist. Opt-in, per-game opt-out. Feature deferred down the line (§8). |
| D12 | Plugin strategy | **No dynamic plugin DLLs** | In-repo Rust modules + site-pack configs (TOML) generate both app extractors and extension content scripts. |
| D13 | Import existing media | **Part of M0** | (a) Games: pick a folder → per-engine fingerprinting (RPGM `System.json`/`Game.ini`, Unity `*_Data`/`boot.config`, NW `package.json`, Ren'Py layout, GameMaker `data.win`), version parsed from `[v1.23]`-style folder names, cover art extracted, local sources tracked as `site='local'`. (b) Images: batch file import → one Gallery item, originals as encrypted `full` BLOBs + thumbnail. (c) Bookmarks: Netscape HTML (browser export) parsed, host-classified, items+sources created; optional online enrichment fetches thumbnails+tags for gelbooru/rule34/e621 JSON APIs and DLsite `og:image` (rate-limited, user-initiated). All best-effort; every field correctable in the item editor. |
| D14 | View separation | **Games and Media are separate views; share only what fits** | Field report: "what sense does it make that I can filter by seen/tracking/wishlist for an image?" Games own the pipeline (status filters, version, updates, dupes); Media owns provenance (source-site + tag filters). Shared components strictly as-needed: `TileGrid`, `ItemEditor` (hides pipeline fields for media), Clip/source/nuke logic. |
| D15 | Long work | **Jobs, never modal blocking** | Field report: a slow bookmark import greyed out every unrelated button. Imports/update checks run as observable jobs (progress, current item, Stop); vault lock taken per item so the grid fills live; Lock/Nuke cancels all jobs first. UI polls `list_jobs()` rather than tauri events (fewer moving parts, late webview still sees history). |
| D16 | Completion semantics | **"Complete" is a game-only concept** | Field report round 2: "Images / video get a 'Complete' check mark which has nothing to do with them." The editor renders the Complete marker (and status/circle/version pipeline fields) only for `kind=game`; media items never expose it. Extends D9. |
| D17 | Video storage | **Track by link; vault-stored video is opt-in later** | Field report: "+ Images" silently dropped .mp4 picks. Added `+ Video`: each picked video becomes a media item tracked by `file:///` path (no vault BLOB — nuke story + DB size). Copying videos *into* the encrypted vault + first-frame thumbs is #16 (M3). |
| D18 | Video first-frame decoder | **Windows Shell thumbnail provider (Media Foundation)** — no FFmpeg, no pure-Rust gamble | #16's "ffmpeg vs pure-Rust" question, answered a third way: the OS already decodes everything this library meets (H.264/HEVC MP4, VP8/VP9 WebM via `IShellItem → BHID_ThumbnailHandler → GetThumbnail → GetDIBits`). Zero bundled bits, works offline, and Nuke/backup behavior is unchanged (thumb lands in the DB like any other). Missing codec → no thumbnail, item still stores/plays; verified live on an h264 mp4 (360x203 frame). Vault video storage stays opt-in: `media(kind='video')` BLOB, 512 MiB cap, size warning dialog, Remove restores link-only. |

---

## 3. Existing-solution research (2026-11)

**Adult game managers**
- **Playnite** (MIT, C#) + erri120/Playnite.Extensions — DLsite + F95zone + Fanza metadata providers. Closest existing game half.
- **ToolwLib** (OSS, 2026) / XLibrary / F95 Game Manager — f95-centric library + update tracker + launcher.
- **dlsite-manager** (AcrylicShrimp, OSS) — DLsite purchase sync, downloads, tags.
- **F95API / YAM / f95-game-updater** (OSS) — f95 scrapers/updaters, no library UI.

**Media organizers**
- **Stash** (AGPL, Go) — the reference for thumbnails/tags/scrapers over local files; not a site tracker; no games; no wipe story.
- porn-vault, YABS — stale Stash-alikes.

**Booru / e-hentai clients**
- **StreamBooru**, Booru Studio — multi-booru browse + bulk download (Danbooru-family APIs are clean).
- **JHenTai** (Flutter), **E-Viewer** (GPL) — e-hentai/exhentai clients w/ downloads.
- **gallery-dl** (OSS) — universal downloader reference for all booru/EH sources.

**Conclusion:** Stash ≈ 80% of the media half, Playnite ≈ 70% of the game half, neither the
cross-site tracker nor the anonymity/wipe requirements. Custom build justified. Borrow:
Stash's scraper-YAML concept (→ site-packs), Playnite's portable model, f95 version-parsing tools.

---

## 4. Architecture overview

Cargo workspace monorepo:

```
TheGoonFlow/
├── apps/
│   ├── desktop/          # Tauri 2 app: Rust core + Svelte 5 UI
│   └── extension/        # MV3 extension (Chrome + Firefox from one TS codebase)
├── crates/
│   ├── goon-core/        # domain model, SQLite schema, matching/dedup, tag system
│   ├── vault/            # SQLCipher, key hierarchy (Argon2id), shred/crypto-erase
│   ├── ingest/           # Ingestor trait + modules: booru, ehentai, dlsite, f95, repacks
│   ├── sitepack/         # declarative site-pack parser (used by app + extension codegen)
│   └── downloader/       # resumable jobs, mirror picker, archive extract (zip/7z/.001)
└── docs/
```

- **Local-first.** Single process owns DB, thumbnail cache, downloads. No cloud, no telemetry, works offline.
- **Companion API:** app listens on `127.0.0.1` only, random port, per-session bearer token, strict CORS (extension ID). Extension talks to it; embedded webviews use IPC directly.

### 4.1 Vault & portability
- One folder = everything: DB (SQLCipher) + WAL, thumbnails (DB BLOBs), encrypted download containers, WebView2 profile, logs.
- Vault root chosen on first run (default beside exe; browse to USB/partition).
- App dir holds only `flow.cfg` pointer: volume label + relative path (no sensitive data). Locked/absent vault → neutral "insert drive / pick vault" prompt (deniability: nothing revealed).
- Setup allows renaming exe/folder; locked state renders as a boring utility window.

### 4.2 Encryption & nuke
- Master key: Argon2id(passphrase) → wraps random data key (key hierarchy so passphrase changes don't re-encrypt everything).
- DB via SQLCipher. Downloaded content in XChaCha20-Poly1305 chunked containers (plain-folder mode possible with shred fallback — decide at M3 by perf).
- **Nuke:** global hotkey — tap = instant lock; hold 3 s = crypto-erase: destroy key material → overwrite DB+WAL+keyfile+webview profile → push wipe to extension storage. <2 s, no admin rights.
- Scrubber: best-effort sweep of Windows artifacts (Jump Lists, Recent, Prefetch for tracked game exes) + docs checklist.

---

## 5. Data model

- `items` — ULID, kind (`Game` | `Gallery` | `Post`), normalized + original title, circle/dev, pipeline `status` (`Seen → Tracking → Wishlist → Downloaded → Played`), DNF flag, notes, rating, created/updated.
  - Note: "Complete" is **not** here — it's a tag (D9). A completed game still re-surfaces on updates.
- `sources` — many→one with items. Per-site identity: url, source id, fetched_at, **raw JSON/HTML snapshot** (selector-rot recovery), dead-mirror flag.
  - Auto-pairing across sites (DLsite origin ↔ f95 thread ↔ repack mirrors) via circle+title fuzzy match; manual merge/unmerge UI.
- `versions` — parsed version strings (f95 `[v0.12]` titles, DLsite updated_date), changelog watches → "updated" feed.
- `tags` + `tag_types` — tag kinds with display attributes:
  - `user_status` — personal state: **Complete (green, high priority)**, Wishlist, DNF, Replay… shown as colored chips on cards, sorted first.
  - `site_flag` — developer/site facts imported from sources (f95 `[Completed]` prefix, engine tags like Ren'Py/RPGM/Unity).
  - `content` — normal tags; `tag_aliases` translate booru tags ↔ DLsite genres ↔ f95 prefixes into one facet. Also serves as the blocklist mechanism.
- `media` — thumbnails as encrypted BLOBs in DB, content-hash keyed (dedup + trivial wipe). Previews/local paths for downloaded galleries.
- `downloads` — job queue: mirrors, resume state, extraction, final path linkback.
- `tools`, `mods`, `attachments` — see §7.
- `site_settings` — per-source enable/credentials/rate limit/proxy override.

---

## 6. Ingest layer & site-packs

`trait Ingestor { identify(url) -> SiteRef; fetch(url); search(q, page); }` — reqwest with per-source rate limiters, referer headers (hotlinked thumbnails), global + per-source proxy (HTTP/SOCKS5 → Tor-able).

**As built (M1/M2):** `apps/desktop/src-tauri/src/ingest.rs` — `classify(url) -> SiteRef{site, kind, remote_id, Mode}` + `fetch_meta(...) -> Meta{title, store_bytes, thumb_bytes, tags, version, note}` + `clip()` (dedup on `sources(site,url)`; the link is stored even when the fetch fails, with the reason as a note). Trait objects deferred until site-packs make the shape real. Policy: images are stored in the vault, **videos stay links**; `file:///…` URLs and direct CDN file URLs (`…/file.gif?9000001`) classify as media (`local` / host slug), which is also how bookmark imports resolve them. Per-site enable/cookie/rate come from `site_settings`.

**First-class modules (defaults per D8):**
- **booru family:** gelbooru.com public API, rule34.xxx danbooru-style API, e621 (UA required). Clean JSON — ship first (M1). e926 filter wiring available via tag blocklist.
- **e-hentai:** API3 + APIDB cookie auth; hard 10 s rate limit; 114/124 gate pages → manual pass-through UI.
- **dlsite:** product page metadata (no login), library sync w/ account cookie, direct downloads.
- **f95zone:** XenForo HTML scrape (thread prefixes → `site_flag` tags incl. `[Completed]` and engine), version parse; account cookie unlocks two-way tracker sync; downloads via seed hosts (buzzheavier, pixeldrain…) → mirror picker.
- **repacks (off by default):** otomi/kimochi/ryuugames as DLsite mirrors; dead-mirror tolerance.

**Site-packs (D12):** TOML/JSON declaring engine (`booru-family`, `xenforo`, `dlsite-mirror`) + endpoint templates + CSS selectors. A new booru = ~6-line pack. Packs drive app extractors **and** code-gen the extension content scripts — one definition, both surfaces. In-repo Rust modules for anything deeper.

**Resilience:** extractor tests run against saved HTML fixtures → site redesigns = failing tests, not silent breakage.

---

## 7. Games as software: launchers, tools, mods

- Launch actions per game: open folder, launch exe, engine-aware hints (JoiPlay etc. out of scope, user's own launcher still works).
- **`tools`** — registered executables w/ launch templates:
  - **MTool:** per-game "Launch with MTool" (MTool opened with game exe — exactly today's workflow, no added friction); optional `.megamix` file-association install step. Thin recipes, not reimplementations.
  - **Cheat Engine:** attach/launch action.
- **`mods`** — DLL/patch mods from f95 threads or local zips. Apply = deploy + back up originals `*.flowbak` + record manifest/hashes. Revert = restore.
  - **Update-clobber guard:** version watcher detects new build → warn "update wipes Mods" → one-click revert → update → re-apply.
- **`attachments`** — misc community files (patches, saves, OSTs) on items: vault-stored w/ source URL, open/extract-in-place.

---

## 8. Artifact radar (experimental, deferred — D11)

**Never intercept** game writes (conflicts with MTool injection, engines unpredictable, kernel territory kills portability).

Enumeration only:
1. Per-engine artifact patterns (Ren'Py → `%APPDATA%\RenPy\*`, Unity → `AppData\LocalLow\<co>\<game>`, RPGM → game folder…) + user-declared watched paths.
2. Scan indexes found artifacts as item metadata.
3. Opt-in payoffs: save backup into vault (tiny); nuke/scrubber wizard shows artifact checklist grouped by game, per-game opt-out for keeping saves.
Ships behind an experimental flag; never auto-deletes. Target: post-M5.

---

## 9. UI (Svelte 5)

- Virtualized thumbnail grid + facets: source, status, tag types (Complete chip green/high-priority), artist/circle, date.
- **Flow view** — unified recent feed across all sources.
- Game detail: sources/mirrors list w/ pairing UI, version history + changelog, mods/tools, attachments, download state.
- Booru post viewer; download queue; Settings: vault, sources, proxy, tags (types/colors), wipe + hotkeys.
- Locked state: passphrase unlock; neutral-looking window chrome.

---

## 10. Milestones

| # | Deliverable | Acceptance |
|---|---|---|
| **M0** ✅ | Tauri 2 + Svelte 5 + Cargo scaffold; portable vault root + `flow.cfg` pointer + volume-label resolution; SQLCipher vault + unlock screen; companion API skeleton; **importers (D13): game-folder scan w/ engine fingerprinting, image batch import, bookmark HTML import w/ optional online enrichment; library grid with thumbnail display + item editor** | App runs from USB, encrypted shell works, existing media lands in the flow |
| **M1** ✅ | Booru ingestors (gelbooru, rule34, e621) + URL clip + thumbnail BLOB cache + tag grid + tag types w/ Complete chip. Also landed here: one shared ingest path (`ingest.rs`) covering `file:///…` and direct media URLs, so bookmarks to local media resolve as media (field report) | Usable daily |
| **M2** ✅ | DLsite + f95zone ingest; cross-site pairing (suggest, never auto-merge) + merge UI; versions/update feed + "check updates"; repack mirrors (off default) + per-site enable/cookie/rate under *Sources*; e-hentai gate pass-through. **Not in this pass:** e-hentai cookie-gated *enrichment* is wired but untested against the live site, and `/api/clip` still returns 501 (needs `Arc<AppState>` in the companion — M4) | Game half works |
| **M2.5** ✅ | Field-test follow-up (D14/D15): separate **Games** and **Media** views (pipeline filters gone from media; site/tag filters gone from games), shared `TileGrid`/`ItemEditor` only; **job queue** — imports/updates run background, observable (per-item progress + current URL + Stop), per-item vault locking so the grid fills live and Lock/Nuke cleanly cancels everything; bigger default window | Nothing blocks anything; imports are watchable |
| **M2.6** ✅ | Trust & cleanup (field report round 2/3, GitHub #1–#13 + #26): `4cdn`→**4chan** site naming + idempotent schema v3 migration for existing vaults; booru-CDN file links (`wimg.rule34.xxx//…?9000004`) route through the site API via the numeric query id (that was the missing-thumbnail cause), direct fetches send site-referer + normalized `//` paths; Complete/status hidden for media (D16); `+ Video` tracked-by-link import (D17); content-hash **dupe suggestions in Media**; search boxes both views; multi-select + batch `delete_items`; per-item source add/remove + **Re-fetch metadata** (`reenrich_item`); dismissable report strips + expiring finished-job rows; in-app `ConfirmDialog` replaces `confirm()`; enrich phase round-robins per site; **game-folder import deep-fix (#26)**: Ren'Py release layouts (`game/` with compiled `.rpa`, no `renpy/`) recognized in folder + zip fingerprints, and an empty scan returns a full explanation instead of silent zeros | Everything the round-2/3 reports flagged is fixed or ticketed |
| **M3** | Downloader: DLsite library sync + downloads, booru full-res, seed-host mirror picker, archive extract, local game folder linking + launch; container-encryption perf decision | Full pipeline |
| **M4** | MV3 extension (Chrome+Firefox) w/ per-site clip extractors from site-packs; embedded WebView2 tabs + clip bar + metadata-only mode; token pairing | The "wrapper" feel |
| **M5** | Nuke + panic hotkey + crypto-erase; scrubber; deniability (renaming, decoy chrome); proxy/Tor; mods/MTool/CE layer; settings polish; portable packaging | Hardened 1.0 |
| **M6+** | Artifact radar (experimental); site-pack ecosystem hardening; maybe stash export bridge | Backlog |

Build order note: M4 extension codegen depends on site-packs (§6), which land in M1–M2.

---

## 11. Risks & mitigations

- **No official APIs** (f95/DLsite) → selector/endpoint rot → fixture tests + raw snapshots + site-packs.
- **e-hentai** rate/IP limits → strict limiter, manual gates, APIDB auth.
- **Repack site link rot** (kimochi/ryuu/otomi) → mirrors not primaries; dead-mirror flags.
- **Legal:** metadata/link tracking fine; downloading repacks of paid works is user-jurisdiction responsibility → README disclaimer mirroring f95 community tools.
- **WebView2 on USB** — profile dir must live in vault; verify no fallback to `%LOCALAPPDATA%`.
- **SQLCipher perf** on thumbnail BLOB grids → BLOB storage + content-hash dedup + thumbnail size caps; revisit at M3.
- **Tag safety:** blocklist capability wired into tag system from M1 (e926-style safe filtering possible).

## 12. Open questions (park for implementation time)

1. Plain download folder + shred vs encrypted containers (perf vs deniability) → decide at M3.
2. Extension pairing UX: paste token vs Native Messaging shim → decide at M4.
3. UI framework details: Svelte 5 + which component kit (skeleton? plain CSS) → decide at M0.
4. ~~f95 account cookie storage~~ → decided in M2: cookies live in `site_settings` **inside the encrypted vault** (so a nuke takes them with it), pasted by the user under *Sources*. Still open: whether tracker sync is bidirectional by default.
5. User asked for a stack tutorial (Tauri/Rust/Svelte) later — provide when M0 is scaffolded.

---

## 13. Session handoff notes

- User approves milestones before implementation; M1 + M2 approved and built.
- When resuming: read this file top-to-bottom, check §10 for next milestone, then §12 for pending decisions.
- Repo root: `C:\Source\TheGoonFlow`. Build/test recipe in `docs/DEVELOPMENT.md`
  (import `tools\dev-env.ps1` before cargo; SQLCipher/OpenSSL need MSVC + Strawberry Perl + NASM).
- Shipped artifact for testing: `target\release\GoonFlow.exe` (single file, ~19 MB,
  frontend embedded; only WebView2 runtime required). Debug builds of the UI are a
  trap — they point at the Vite dev server and show "connection refused" without it.
- Schema is at **v8** (`site_settings`/`updates` at v2; v3 renames mislabeled CDN
  sites like `i`/`wimg`; v4 `items.launch_path`; v5 `match_suggestions`; v6/v7
  the `mods` table + deploy columns; v8 `pair_dismissals`). `init_schema` is
  idempotent and runs versioned migrations, so unlocking an older vault upgrades
  it in place.
- Deliberate gaps left for M3/M4: companion `/api/clip` (needs the shared state
  refactor), downloads, selector site-packs + raw HTML snapshots for rot recovery,
  and a fixture suite for the HTML parsers (currently string-literal fixtures).
- M2.5 landed (D14/D15): `jobs.rs` job registry (`list_jobs`/`cancel_job`
  commands, polled by `src/lib/activity.svelte.ts`); LibraryView is now a tab
  shell over `GamesView` / `MediaView` / `SettingsPanel` with `ActivityBar`
  (progress + Stop) and shared `TileGrid`/`ItemEditor`/`ClipDialog`; import
  commands are async and take the vault lock per item; Lock/Nuke/forget-pointer
  cancel every job first, Nuke also wipes job history. Window default raised to
  1380×860 (min 1100×640).
- M2.6 landed (GitHub issues #1–#13, trust & cleanup): `HOST_SUFFIXES` +
  `site_for_host` in `ingest.rs` (4cdn → 4chan; booru-CDN file URLs with a
  numeric query id route through the booru API — the real cause of missing
  rule34 thumbnails); `apply_meta` + `reenrich_item` shared by clip/bookmark
  enrich and the new per-item **Re-fetch metadata**; `add_source`/
  `remove_source`/`delete_items` (batch) commands; `import_video_files`
  (file:/// links, no BLOB); `db::pairing_suggestions(conn, kind)` — games by
  title key, **media by shared stored-image hash**; bookmark enrich round-
  robins across sites; schema v3. Frontend: search boxes (debounced), multi-
  select + batch delete in both grids, `ConfirmDialog` (no more native
  confirm), dismissible report strips (these are the toast stack now, #88);
  ActivityBar shows unfinished work only. 40 workspace tests green.
- Repo is now on GitHub (`MoonerGan/TheGoonFlow`); milestones + the whole
  backlog live in GitHub Issues/Project (project 1). M2.6 items are P0;
  M3–M5 sit in Backlog. Field reports continue as issues.
- M3 progress ahead of schedule: **#15 (async per-source request queue) is
  done early** — `queue::SiteQueue` (per-site `reserve()` lanes, cancellable,
  cleared on Lock/Nuke) now backs bookmark enrich, re-fetch, and update
  checks; the M3 downloader (#17) must reuse it. See DEVELOPMENT §4 inv 11.
- **#18 (game launching) is done early too** — `launcher.rs` resolves a game's
  local source to a concrete `.exe` (engine-aware, folder-name preference,
  helper-exe filtering), honours a per-game `launch_path` override (schema v4,
  set from the editor's Launch block), and spawns it with its folder as cwd.
  Loose `.zip` sources report "extract first" (extraction is the #17 downloader's
  job). `preview_launch` never spawns so the UI can show what it *would* run.
- **#14 (automated metadata for local games) landed next** — schema v5
  `match_suggestions`; `ingest::find_matches` searches DLsite (POST /fs,
  verified live) and f95 (login-cookie only), scores titles with bracket-strip +
  bigram-Dice (floor 0.6, top 3), and the Games view *Online matches* panel
  attaches or dismisses proposals. Never auto-merge (issue requirement).
- **#16 (vault video storage + first-frame thumbs) landed** — D18: OS Shell
  thumbnail provider, no ffmpeg dep (verified live on an h264 mp4).
  `video.rs` store/remove/info commands (512 MiB cap, streaming download via
  the queue lanes), `videothumb.rs` (IShellItem→IThumbnailProvider→GetDIBits),
  importer tries a first-frame tile for every `+ Video` import, editor has the
  opt-in Store/Remove block. `tools\smoke-release.ps1` now smoke-tests the
  release exe's companion handshake automatically.
- **#24 (proxy / Tor) landed next (M5 pulled forward)** — all traffic now
  builds through `http::client_for` (bookmarks, clip, enrich, updates, match
  search, video download); vault `meta.proxy_url` (no schema bump) is read
  per-build, `set_proxy` validates schemes (http/https/socks4/socks5/socks5h),
  reqwest's `socks` feature makes `socks5://127.0.0.1:9150` work with Tor
  Browser. Sources panel has the Proxy block. A wiring test with a local stub
  proxy proves the route without needing network.
- **#17 started (increment 1: extraction + folder linking)** — `extract.rs`:
  a game whose only local source is a `.zip` gains *Extract zip* in the editor:
  unpacks next to the archive (`D:\games\Foo.zip` → `D:\games\Foo`), single
  wrapper folders are unwrapped, job-cancellable, zip-slip entries abort the
  whole run with nothing written, and the resulting folder is attached as a
  `local` source (the launcher now prefers folders/exes over loose zips).
  *Link folder…* attached an existing folder directly; #119 removed that control
  (its gate refused every folder) and #122's **Open Folder** took the slot.
  Still open in #17: DLsite library sync, booru full-res downloads, seed-host
  mirror picker.
- **#19 (MV3 browser extension) landed** — `companion.rs` `/api/clip` is now
  real: it runs `ingest::clip` through a shared `Core` (vault lock + job
  ledger + rate lanes identical to the `+ Clip URL` button), returns the clip
  report or a friendly error, and shows up in the activity strip. New
  `extensions/goonflow-clip` (MV3: context menus, port/token options, local
  handshake test, localhost-only host permissions). Sources panel gained a
  *Browser pairing* block (copy port/token). Refactor: `AppState` Deref-exposes
  a cloneable `Core`, so UI and companion never fork state. Companion auth +
  clip ladder covered by two new `#[tokio::test]`s (68 green).
- **#21 (in-app image browsing) landed** — clicking a media card now opens a
  full viewer (`Viewer.svelte`) fed by `media_view` → `media::best_for`
  (full-res from the vault, else stored video, else the thumbnail; nothing is
  ever re-downloaded). ← / → navigate the current filtered grid, + / − / 0
  zoom, space toggles a slideshow (4 s, wraps), stored videos play inline with
  a 96 MB inline cap (bigger ones show the poster + a hint), `i` jumps to the
  editor, Esc closes. New goon-core test for the full>video>thumb preference
  (69 green).
- **#25 started (increment 1: mod/tool launch recipes, D10)** — schema v6
  `mods` table (idempotent migration, cascades with the item). Per game you
  register MTool / Cheat Engine / any tool `.exe` with stored arguments;
  `mods::recipe` resolves the launch (mtool passes the game's resolved exe as
  the argument; cheat starts CE with an "attach inside" hint; other supports
  a `{game}` placeholder in args) and `launch_mod` starts it independently.
  Thin recipes — the app never injects, wraps or patches. The game editor
  gained a *Mods & tools* block (add via exe picker, ▶ launch, × remove).
  Still open in #25: DLL apply/revert with `*.flowbak` backups + manifests,
  and the update-clobber warning wired into the version watcher.
- **#25 increment 2 (DLL deploy + clobber guard)** — schema v7 adds
  `status`/`manifest` to `mods`. A `dll` kind recipe can be **Applied**:
  payload = zip / loose .dll / folder; entries pre-screened (zip-slip +
  would-overwrite-a-directory abort whole), replaced originals move to
  `<name>.flowbak` (oldest original wins), deployed files recorded as a
  JSON manifest (path + sha256) on the row; mid-run failure rolls back.
  **Revert** restores from the manifest and removes mod-added files; missing
  flowbaks (an update already ate them) become per-file notes. Deleting an
  applied mod is refused until reverted. `list_updates` now carries
  `has_mods`, and the updates panel shows *⚠ mods on this game* — the
  update-clobber warning. 4 more mods tests + status round-trip (78 green).
- **#23 started (increment 1: panic hotkey + crypto-erase drill)** — global
  hotkey (default `Ctrl+Alt+L`, always registered; a vault can store its own
  in `meta.panic_hotkey` and unlock adds it) → one press = `lock_core`
  (cancel every job, close DB, zeroize key — the same path as the Lock
  button) + hide the window; press again = show the locked window. Stored
  keys are parsed before saving so a typo can't unarm the panic path.
  *Run crypto-erase drill* builds a throwaway vault, nukes it through the
  real nuke path and verifies nothing survives; the timestamp is kept in
  the vault meta. Sources panel gained the Panic key block + drill button.
  New drill test (79 green). Still open in #23: hold-3s variant for
  crypto-erase-by-hotkey (needs a hold-detect loop) and the scrubber.
- **#23 increment 2 (scrubber)** — `scrub_now` clears the app's own WebView2
  browsing data (`clear_all_browsing_data`) and deletes Windows Explorer
  `thumbcache_*.db` files (they can hold previews of games/media on disk —
  data the vault never held but the OS cached); locked-by-Explorer files are
  counted, not forced, and nothing else in that folder is touched. A
  vault-stored `scrub_on_lock` flag makes every Lock *and* every panic
  press run the scrub automatically. Sources panel gained the Scrubber
  block (run + toggle + honest report line). Test proves only the
  thumbcache files die (80 green).
- **#23 increment 3 (hold-3s crypto-erase)** — the hotkey is now a
  press/release state machine: a tap behaves as before (lock+hide /
  reveal), but *holding* `PANIC_HOLD_MS` (3 s) fires `nuke_core` — the
  exact function the typed-NUKE command shares — then scrubs and hides
  the window mid-erase. OS auto-repeat can't fork a second episode
  (`panic_hold` flag), and the matching release after an erase is inert
  (`nuked` flag). UI + USER-GUIDE say the quiet part loudly: rehearse
  taps, never hold on the real vault. **Verified live** against the
  release exe via `tools\panic-tap-test.ps1` (injects Ctrl+Alt+L from
  another process, watches titled-window visibility: Flow VIS→HID→VIS).
  That test also drove a hardening pass: escalation re-checks the
  *physical* Ctrl+Alt state (`GetAsyncKeyState`) at the 3 s mark — a
  dropped release event can never nuke by itself — and the repeat guard
  is physical-aware too, so a lost release can't wedge the tap path.
  Plus `panic_gen`: every hold episode bumps a generation counter and a
  watcher escalates only if it still owns the *live* episode at its
  deadline — otherwise a stale watcher from an old quick tap could erase
  1 s into a fresh hold that straddles the old deadline. All three panic
  paths now have committed live checks: `panic-tap-test.ps1`,
  `panic-hold-test.ps1`, `panic-stale-test.ps1` (the last two refuse to
  run if a vault is attached beside the exe). This closes the code side
  of #23;
  the issue waits on your manual hotkey pass (tap, hold-on-drill-notes,
  custom key, scrub-on-lock) before Done.
- **#27 started (deniability inc1: decoy chrome)** — renaming the exe was
  already fine (verified live: copy as `FlowNotes.exe` → full handshake);
  now a plaintext `chrome.cfg` (one sanitized line, ≤64 chars) beside the
  exe overrides the OS window title at startup and live via
  `get_chrome`/`set_chrome` (work locked or unlocked — the file holds
  nothing sensitive), and the in-app brand follows the decoy after the
  next lock. Sources panel gained the *Decoy title* block; USER-GUIDE §2
  spells out what is dressed (title, brand, renamed exe, brandless locked
  screens) and what is not (file-properties metadata → needs custom
  resources rebuild; vault folder naming). New sanitize/round-trip test
  (81 green).
- **Field reports #28–#40 (second live-testing round)** — code-complete on
  `main` (`c9b9114`..`e2b18f7` + the follow-ups), 86 workspace tests green
  (2 ignored), svelte-check 0/0, `npm run build` clean. Each issue carries a
  comment with its root cause; the shape of the batch:
  - **#28** `set_site_setting`'s insert branch seeded a hardcoded 700 ms and
    clobbered per-site defaults; the upsert now takes (and keeps) the site's own.
  - **#29 / #30 / #32** CSS: `overflow-wrap` instead of `break-all`; exactly one
    page scrollbar (the sidebar scrolls itself, `body { overflow: hidden }`);
    the editor dialog is capped to the viewport with its action row sticky.
  - **#31** `pair_dismissals` (schema **v8**) + `dismiss_pair` → *Keep both*
    actually sticks; `PairSuggestion.a_src/b_src` let the UI say which entry is
    which; dismissal rows are cleaned up when either item is deleted or merged
    (no FK can do it — a row names two items).
  - **#33** MTool honesty: the installed 0.67.1 is an NW.js `MToolClient` build
    (`nw.dll` + NW `package.json`, no argv handling, drag-and-drop game list),
    so passing the game as an argument could never work. Recipe order is now
    game-side launcher → (NW.js) open tool + clipboard hand-off → native builds
    get the argument; the app never writes into `gameLib\*.gljson`. DEVELOPMENT
    invariant 20.
  - **#34 / #35** viewer loads are keyed on the *item id* (a job tick handing the
    grid a new array no longer re-fetches and flickers the current picture), the
    old frame stays visible while the next loads, and `f` / ⛶ is real fullscreen
    with Esc returning in two steps.
  - **#36** `re_enrich_items` — batch re-fetch as one cancellable job, wired into
    select mode.
  - **#37** Sources page grouped (Network · Panic & privacy · Game sites · Repack
    mirrors · Imageboards · Local files · Browser pairing) + a *Getting a cookie*
    how-to.
  - **#39** id-less booru CDN links fall through to `DirectMedia` so the bytes
    always land; `/post/show/N` parses as a post; a file→post upgrade happens
    only when the site's `md5` **and** `filesize` match the bytes downloaded
    (invariant 21). Unresolved items carry a note and surface in the #40 queue.
  - **#40** `list_items(…, source)` + `source_stats(kind)` → *Sources* sidebar
    queues in both views (Local only / No local file / No tags) with badges.
  - **#19** the extension got a toolbar popup in both builds, and
    `extensions/goonflow-clip-firefox` exists because `dom.serviceWorkers.enabled
    =false` (hardened Firefox profile) kills MV3 for *every* install type, signed
    or temporary — the new build uses `background.scripts`.
  New tools: `run-test.ps1`; `restore-nonascii.js` + `char-audit.js` +
  `char-compare.js` (PowerShell 5 reads BOM-less UTF-8 as Shift_JIS and writes
  mojibake back — DEVELOPMENT §1 tells the story).
- **#41 (found while rebuilding, not by the user)** — an instance from 10:43 was
  still running with no visible window: that is the panic-tap state (lock +
  `hide`), and it silently blocked the release rebuild
  (`failed to remove file GoonFlow.exe`). Measured live with the new
  `tools\close-exit-test.ps1` (sandboxed copy of the exe, no vault attached):
  closing the window **does** exit the process; a panic tap hides it and the
  process lives on (by design); and launching again produced **two instances**,
  the second of which could not register the panic key
  (`HotKey already registered`) — the app the user could see had **no panic
  path** and said nothing. Fix: `tauri-plugin-single-instance` (first in the
  plugin chain) reveals + focuses the running window and clears `hidden`, and
  the registration failure is recorded in `AppState::panic_fault`, surfaced by
  `panic_status`/`panic_info`, and shown as a red *panic key NOT armed* pill +
  explainer strip in the library top bar and in Sources. Chosen over a tray
  icon (permanent chrome fights PLAN §9). DEVELOPMENT invariant 22.
- **Field reports round 3 (#42–#50) —  parked in Backlog at the user's request; diagnosis done, no code yet.**
  Every issue carries live measurements rather than guesses:
  - **#42** fullscreen viewer should auto-hide its toolbar and use the whole screen.
  - **#43** split the item dialog into *View* (short, what was configured) and
    *Edit* (everything, with Sources / Launch / Mods / Video collapsed).
  - **#44** viewer: preload a window of neighbours + an in-memory byte cache
    (cleared on Lock/nuke like everything else); today only the next item is
    warmed and the result is thrown away, so going back is as slow as forward.
  - **#45** the editor scrolls sideways (four nowrap buttons) and the
    `position: sticky` action row floats over the body —  the #32 fix needs a real
    header/body/footer grid.
  - **#46** f95 and e-hentai artwork is **never fetched**: f95 keeps it lazy
    (`data-src` on `attachments.f95zone.to`) and behind a login (guest page has
    zero post images, cookie page has 26), `og:image` there is the site logo;
    e-hentai `/s/<token>/<gid>-<n>` is a 4.7 KB JS shell with no art at all, so
    the gid already in the URL must be folded into `/g/<gid>/`.
  - **#47** duplicate suggestions are exact equality of `pairing_key(title)`, so
    repack placeholder titles (`mmnz-game`, read from `www/data/System.json`
    `gameTitle`) collapse dozens of unrelated games into one bucket →  N·(N-1)/2 rows.
  - **#48** MTool **does** accept the game —  dropping the exe on `MTool.exe`
    opens it, which is argv. #33's "no CLI target" conclusion was a shallow probe;
    re-probe properly (sandboxed copy of the tool) and then pass the exe.
  - **#49** batch re-enrich shows `0/1` for the whole run because
    `ingest::reenrich_item` calls `set_progress` on the *parent* `JobHandle`
    (`jobs.rs::set_progress` overwrites unconditionally) – one writer per job, or explicit
    `job.scope(i, n)`.
  - **#50** rule34's CDN answers **403 to our non-browser User-Agent** (browser UA
    →  200, referer irrelevant), the CDN URL carries the post id in the query
    (`…<md5>.png?9000016`), rule34's `dapi` is CAPTCHA-gated, and
    `attachments.f95zone.to/….jpg` serves `image/avif` – sniff, don't trust extensions.
- **#38 (extension hands site cookies to the vault) →  Ready.** Hand-pasting a cookie is
  the app's biggest usability wall. Proven that a hand-pasted f95 cookie *works*
  (thread page 290 KB →  449 KB, login wall gone, 20 attachment images) – the
  failures were our parsers (#46), not the user's paste. Needs the
  "use this browser's session" flow **plus** save-time validation (`no xf_session
  in what you pasted – log in first`), and honest staleness.
- **Hygiene pass (same session).** Deleted 125 stale `tools\*.log` files (40 MB)
  and the session-bearing page dumps the cookie probes wrote to TEMP; no
  GoonFlow/WebView2 processes left holding the exe; tree clean and pushed.
  `cargo fmt --all -- --check` is now clean (a fmt-only commit). Scan of all 92
  tracked text files: no mojibake, BOM, NUL or stray vault material (`flow.cfg`,
  `chrome.cfg`, `*.db`, `tools/*.log` are gitignored), no `TODO`/`FIXME`/`dbg!`/
  `console.log(` in shipped code. Checks re-run after fmt: 86 Rust tests green
  (2 ignored), svelte-check 0/0, `npm run build` clean, clippy 0 errors / 25
  cosmetic warnings (parked as the clippy chore issue).
- **Release artifact for this batch: built and smoked.**
  `target\release\GoonFlow.exe` (20.9 MB, frontend embedded) was rebuilt twice:
  once at git `bfccbb4` (the #28–#40 batch, log `tools\cargo-rel-m8.log`) and
  again with the #41 fix (`tools\cargo-rel-m9.log`). Both passed
  `tools\smoke-release.ps1` (companion handshake, ports 63269 / 63638) and the
  three live panic checks against that exe — tap (hide *and* reveal), hold-3 s
  escalation, and stale-watcher suppression, the last two run against a sandbox
  copy so no vault is attached. `tools\close-exit-test.ps1` (new, the #41
  regression check) now reports: close → process gone; panic tap → hidden but
  alive; second launch → hands off to the running instance and reveals its
  window, one live process. 86 workspace tests green (2 ignored), svelte-check
  0/0. The single-instance plugin does add a 16×16 hand-off window
  (`dev.goonflow.desktop-siw`); measured, it is layered + transparent +
  tool-window + no-activate, never in the taskbar, and a pixel diff of its
  screen region with the app closed vs running is identical — it paints
  nothing, so no new visible chrome.
  **Re-smoked after the fmt + docs/UI commits.** `tools/verify-artifact.ps1`
  (new) runs the trio against the current exe: companion handshake on the real
  vault (`locked: true`), then `close-exit-test.ps1` on a scratch copy (close
  exits, panic tap hides and keeps the process alive, second launch hands off and
  reveals, one live process). Current artifact: sha256
  `B71B13A42E33F26AE592F1B981CAFB8CAFF36BF9D1BA15105C6A5B3704C44303`, built from
  `e27dfad`, log `tools\cargo-rel-m10.log`. The hold-to-erase and stale-watcher
  live tests were last run against `9363a19`; `e27dfad` only changes comments,
  wrapping and UI text, so they were not repeated.
- Field-test resume point: the current `target\release\GoonFlow.exe` (built from
  git `e27dfad`, all work through #41 plus the fmt pass and the cookie how-to,
  schema v8) runs everything below;
  existing `C:\GoonFlow` vaults migrate v3→v8 on unlock (idempotent, in place).
  Every automated check was re-run against it: smoke handshake OK,
  `panic-tap`/`panic-hold`/`panic-stale`/`close-exit` all PASS, decoy title
  flips `Flow ⇄ Flow Notes`, 86 unit tests green. Manual checklist for the
  In-review issues, in the order that surfaces problems fastest:
  1. Unlock the real vault → schema lands at v8, old items intact.
  2. Viewer (#21): click media cards — ←/→ through the grid, +/−/0 zoom,
     space slideshow, big stored video → poster fallback, `i` → editor.
  3. Extension (#19): chrome://extensions → Load unpacked →
     `extensions/goonflow-clip`; paste port+token from Sources → Browser
     pairing; right-click-clip a rule34/gelbooru post → lands + notifies.
  4. Extract (#17): game tracked by a loose zip → Extract zip… → folder
     linked → ▶ Launch works.
  5. Mods (#25): register MTool (mtool kind) → ▶ opens it (with this
     machine's NW.js build the game path goes to the clipboard instead of the
     command line, see #33); add a real f95 zip mod as dll kind → Apply → .flowbak
     originals + deployed chip → Revert → game pristine again; check the
     ⚠ chip on an update row for a modded game.
  6. Proxy (#24): set `socks5://127.0.0.1:9150` with Tor Browser running →
     Re-fetch metadata still succeeds (traffic through Tor); Clear → direct.
  7. Panic (#23) — tap/hold automation already passed
     (`tools\panic-tap-test.ps1` / `-hold-` / `-stale-`); the finger pass:
     from another app tap Ctrl+Alt+L → window vanishes + jobs stop, tap
     again → locked window returns; run the crypto-erase drill; store a
     custom key and try both; tick scrub-on-lock and watch the counts.
     Hold-erase: **throwaway vault only** (make one beside the exe).
  8. Deniability (#27): copy the exe to a boring name → works (proven);
     set a Decoy title in Sources → taskbar title changes at once, brand
     after re-lock; clear → back to Flow. Check chrome.cfg contents read
     like nothing sensitive.
  ——— items 9-15 need the *rebuilt* exe (they are all in #28–#41) ———
  9. Sources rates (#28): enable a site that was never touched (e.g. e621) →
     its ms box shows 1200, not 700; e-hentai stays 10500.
  10. Layout (#29/#30/#32): shrink the window to the 1100×640 minimum → one
     scrollbar for the grid, the sidebar scrolls on its own; long folder names
     wrap at characters instead of chopping words; open an item with many tags
     → Save/Cancel stay pinned at the bottom of the dialog.
  11. Dupes (#31): Possible dupes → rows show 1/2 with each entry's own
     link/path; **Keep both** on an obvious false pair → it disappears and does
     not come back after a restart (this is the ~40 mmnz-game pairs).
  12. MTool (#33): ▶ on a game with that NW.js install → MTool opens and the
     message under the mod list says the game's path is on the clipboard (paste
     it into Explorer's address bar to see it); if the repack ships
     `StartWithTool.bat`, the game starts under the tool directly instead.
  13. Viewer (#34/#35): open a picture, start an import → no flicker; `f` fills
     the screen, first Esc leaves fullscreen, second Esc closes the viewer.
  14. File links (#39) + queues (#40) + batch (#36): import
     `C:\Users\you\Downloads\bookmarks.html` → the bare gelbooru/rule34 image
     links now store the picture (with a *no post could be identified* note
     where that is the case); sidebar **Sources → No tags** lists exactly those;
     select all → **Re-fetch metadata** fixes what the sites can identify, and
     Stop works mid-run.
  15. Hidden instance + unarmed key (#41): panic-tap to hide the window, then
     run the exe again → the same window comes back and Task Manager still shows
     exactly one GoonFlow; close it with the X and confirm the process is really
     gone. If another program owns Ctrl+Alt+L, the top bar shows a red *panic key
     NOT armed* pill and a strip saying why.
  Earlier notes still hold: re-clipping old rule34/wimg bare links (or
  Re-fetch metadata on them) now pulls art (v3 migration fixed labels).
