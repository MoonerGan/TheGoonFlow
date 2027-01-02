# The Goon Flow — User Guide

A private, encrypted library for the adult games and imageboard content you
already browse and own. Everything stays on your machine. Nothing phones home.

**Current state: M1/M2** — encrypted vault, portable folder, importers, separate
Games and Media library views, URL clipping, tags, update tracking, live import
progress with Stop. Downloads and the browser extension are on the roadmap (see
[DESIGN.md](DESIGN.md)).

---

## 1. First run: create your vault

The **vault** is one folder that holds everything of yours: the encrypted database,
thumbnails, imported images. The app's own folder holds the app: the exe, a tiny
non-sensitive pointer file (`flow.cfg`) that says which drive the vault is on, and the
web engine's own profile under `app-data` (#61). What sits in that profile and how to
clear it is under **Scrubber** below.

1. Launch the app.
2. Choose the vault folder:
   - Default: beside the app (`goonflow-vault\`) — fine on a fixed PC.
   - **Recommended for portability/deniability: a USB or external drive.** The
     app finds it again even if Windows changes the drive letter (it matches
     the volume label).
3. Pick a **passphrase**. Strong and memorable — there is no recovery, and the
   app never sees it over the network because there is no network.
4. Done. The vault is encrypted with SQLCipher; the passphrase is stretched
   with Argon2id (deliberately slow — unlock takes a second, by design).

### Running from USB
Put the app executable *and* choose a vault folder on the same stick (or any
reachable drive). Carry the stick; plug into any Windows 10/11 machine; the app
asks for the passphrase and nothing else. Your **content** stays in that folder,
and so does the web engine's own profile: the app keeps everything of its own in
`app-data` **beside the exe** (#61). It writes nothing outside its folder — until a
folder cannot be written (a read-only stick, an install under Program Files). Then it
has to use that machine's `%LOCALAPPDATA%\dev.goonflow.desktop`, and it **says so**:
one line on the screen you are on — creating a vault, reconnecting one, or the lock
screen — the same line in the top bar, and the folder named under
*Settings → Where the app writes*. Nothing of yours is stored as readable art in either
place, and **Scrub now** clears the browsing data of whichever profile the app is using.
- **Browser profile location** (#101): that default is a default, not a lock-in. First-run **Advanced**,
  and the same line under *Settings → Where the app writes*, name the folder the web view uses and let
  you move it to any folder you pick. The move happens at the **next app start**, before any window
  opens: every file copied, each checked at its exact size, and only then the old copy deleted. If the
  folder is a drive that went away, the app starts on the default with a one-line reason and your choice
  stands. **Scrub now** clears whichever folder that line names.

## 2. Lock, unlock, and the nuke

- **Lock** (top-bar) closes the database and wipes the key from memory. Every running
  **job** - import, enrich, update check, batch re-fetch, extract, match search, video
  store, and a **clip** from either the app or the extension (#58) - is cancelled first,
  and a clip that is *waiting its turn* in a site's queue gives up rather than fetching
  into a closing vault (#57): nothing keeps writing after you lock. The one thing a
  request in flight still does is finish itself and then find the vault closed, which
  stores nothing and says *the vault was locked*. Reopen with the passphrase.
  default — a short press does a Lock *and* hides the window entirely; press
  again to bring the locked window back. **Hold the key down for 3 seconds
  and it escalates to a full crypto-erase** of the attached vault — exactly
  what typing `NUKE` does, but with no confirmation possible, because in a
  real panic there is no time to type. The window hides the moment the erase
  starts. Learn the difference with the **crypto-erase drill** below, and
  rehearse the tap — deliberately do this on the real vault only when you
  mean it.
  - **Lost the window?** A hidden app is still running (it holds its own exe
    file, so a rebuild or delete will fail until it is closed). Tap the panic
    key again, or simply **start the app again**: a second launch now reveals
    the existing window instead of starting a second copy.
  - **Closing the window quits the app.** It does not sit in the system tray or
    keep running in the background — the only way to be left with a running
    but invisible app is the panic hide above.
  - If the hotkey could not be registered (another program or another GoonFlow
    instance already owns that combination), the top bar shows a red
    **panic key NOT armed** pill; hovering it names the conflict, and *Settings*
    says the same under the panic key. That case is real —
    it happened during testing — and the app refuses to pretend otherwise.
- Under *Settings* you can store a custom panic key with the vault (it follows
  the drive, not the machine). The same Settings block has the
  **crypto-erase drill**: builds a throwaway vault and nukes it through the
  real nuke path, so you can verify the nuke actually destroys everything
  without gambling your real vault.
- **Nuke** (bottom of the lock screen, and on the setup/reconnect screens):
  crypto-erase. Every running import/fetch is cancelled first, then the key is
  shredded, then every vault file is
  overwritten with random bytes and deleted — and if
   *Media on disk* is on, the folder you picked goes through the same
   overwrite-then-delete; the crypto-erase drill proves that path.
   Type `NUKE` to confirm — it is
  **irreversible**. Use it if you forgot the passphrase or want a clean start.
- **Forget pointer** (reconnect screen): deletes only the app's `flow.cfg`
  pointer — touches no vault files. The escape hatch when the pointer points
  at a moved/deleted folder and you just want the app working again.
- **Scrubber** (Settings tab): the vault is encrypted, but *outside* it there are traces.
  **Scrub now** clears two things: the app's web session (its own browsing data, in `app-data`
  beside the exe — or in that machine's folder, if the app's own folder was refused; *Settings →
  Where the app writes* names which. Every picture the app downloads is fetched in Rust, never
  through that web view, so fetched art is not what sits there) and **Windows Explorer's thumbnail
  caches**, which *do* hold previews of game and video files on any drive. Files Explorer is
  actively holding are reported, not forced. When *Media on disk* is on,
the scrub also removes the `Thumbs.db` Explorer writes inside the app's subfolder in your picked
folder — that one file, never the originals. Tick *scrub on every lock* and the same
  cleanup runs whenever you Lock or hit the panic key - so "locked" really means cleared.
  Sweep of Jump Lists, Recent and Prefetch is designed but **not built**.
- Forgotten passphrase ≠ lost content forever only via backups: without it the
  vault is a brick. That's the point.
- **Making it boring (deniability):** the app is built to sit on a drive
  without announcing itself —
  - **Rename the exe and its folder freely** (`FlowNotes.exe`, anything).
    Everything resolves relative to the exe; a renamed copy was verified to
    work fully. The pointer file (`flow.cfg`) and vault never care.
  - **Decoy title** (Settings → *Privacy* → *Decoy title*): store one boring line
    ("Flow Notes", "Sync Client"…) and the window/taskbar title changes from
    the neutral *Flow* to it, on every future start as well. It lives in a
    plaintext `chrome.cfg` beside the exe — safe to read, it contains nothing
    but the decoy itself. Once set, the in-app brand follows the decoy too
    (the forgot-to-lock case).
  - Locked and setup screens already show no branding.
  - Honest limits: Explorer's *file properties* still reveal the internal
    build name until you rebuild with custom resources; what you name the
    *vault folder* and how you mount it is yours. Deniability covers casual
    looks, not a forensic examiner with your unlocked machine.

## 3. Getting things in

Three tabs across the top — **Games**, **Media**, **Settings** — and each view
carries only its own actions:

- **Games** view: *+ Game folder / + Game archive / + Game .exe*, pipeline filters
  (seen / tracking / wishlist / downloaded / played), Updates, Possible dupes,
  Online matches.
- **Media** view: *+ Clip URL / + Images / + Bookmarks*, filters by **source
  site** and **tag**. No pipeline filters — a booru post has no "wishlist"
  state, so you will never be offered one.
- **Settings**: site on/off, politeness rates, login cookies.

Everything you add becomes a normal library entry — click any card to correct it.

### Nothing blocks the app (and you can watch/stop it)

Imports run in the background as **jobs**. While one runs:

- every other button stays usable — import bookmarks and edit a game at the
  same time;
- the **activity strip** under the tabs shows what is running: item counts
  (`bookmarks 134/812`), a progress bar, and the exact URL/folder it is on
  right now — so a slow enrich phase is visible, not a frozen window;
- **Stop** on the strip halts a job at the current item; everything already
  imported is kept;
- when a job ends it answers once, in the corner: a short line, `bookmarks: done`
  or `bookmarks: stopped` if you stopped it. Click that line for what the run
  really did — its own sentence, and one row per item it could not finish.
  The line leaves on its own, and nothing about the run is written to a file.
- items appear in the grid **as they are imported**, not all at the end.

Only a *second job of the same kind* is refused (two simultaneous bookmark
imports of one file would just race each other) — the button says why.

### + Clip URL (the everyday one)
Paste a single link and it is identified, stored, and decorated where possible:

| You paste | What happens |
|---|---|
| a booru post page (gelbooru, rule34, e621) | post tracked, image + tags pulled in |
| a direct file link (`…/6ce01.gif?9000001`) | file grabbed for images; **videos stay a link** |
| `file:///D:/example/Media/clip.mp4` or `.png` | resolves as media: images are stored + thumbnailed, videos tracked by path |
| e-hentai / exhentai gallery | title + cover (if the page isn't the IP-login gate) |
| DLsite product, f95 thread | title, version, cover/engine tags |
| a repack mirror (kimochi, otomi, ryuugames…) | tracked as a DLsite mirror — **off by default**, switch it on under *Settings* |

If the link is already in the vault it is not duplicated — the app tells you
which item already holds it. If a site needs a login, the clip still stores the
link and says so; add the cookie under *Settings* and clip again to enrich it.

### + Game folder
Point it at the folder that contains your game folders (or at a single game
folder). Nested library layouts (`root/by-engine/Game A/`, `root/JP/deep/…`)
are searched up to 4 levels deep. The Goon Flow sniffs each one:

| Engine | How it's recognized | Bonus metadata |
|---|---|---|
| RPG Maker MV/MZ | `game.rmmzproject` / `game.rmvproject` | real title from `System.json`, cover from title images |
| RPG Maker XP/VX/Ace | `Game.exe` + `Game.ini` | title from `Game.ini`, cover from title graphics |
| Ren'Py | `game\` folder + `.rpy` scripts | window icon as thumbnail |
| Unity | `*_Data` folder | title from folder name |
| GameMaker | `data.win` | — |
| HTML5 / NW.js | `package.json` + `index.html` | title from `package.json` |
| Generic Windows | top-level `.exe` | — |

Versions are parsed from folder names like `My Game [v0.12] [renpy]` →
title `My Game`, version `0.12`, engine tag. The games themselves are **not
copied into the vault** — the vault stores the path (as a `local` source) so
you can launch/move them as usual. Re-running an import skips known folders,
so it's safe to point at the same folder after adding games. If anything
can't be stored, the answer says how many; click its line for the folder and
the reason.

### + Game archive
A repacked game that still lives in a `.zip` or a `.rar` (common with repack sites)
can be added without extracting: the archive's own contents are fingerprinted for
engine files and the real title/cover pulled out of the archive. The vault stores a
pointer to the archive where it is — it is never moved or copied.

Added this way the game is there to find, tag and look at; **▶ Launch stays dark**,
because a launcher needs a folder. **Extract…** unpacks a `.zip`, or a single-volume
`.rar`, into a folder beside the archive and links that folder — which is what lights
Launch up. A `.7z` has no reader in this build, and a `.rar` split across volumes has
to be joined first: unpack those two with your own archiver and **+ folder** the
result (#137).

### + Game .exe
Already know the exact game? Pick its `.exe` and its containing folder is
imported as one game entry. Handy for one-offs without browsing a whole tree.

### + Images
Pick image files. The dialog offers PNG/JPG/JPEG/WebP/GIF/BMP; what the vault *keeps* is
decided by the bytes, not the name, so an AVIF in that selection stores fine too
(`media::detect_mime` - #52 also decodes it into a tile). They are **stored inside the
encrypted vault** (every original + one thumbnail) as a single Gallery item, and a delete
in the app removes the vault copy only. One caveat worth knowing before you import 500
files: the viewer currently reaches only one of the stored originals (#62).

### + Video
Pick video files (MP4/WebM/MKV/MOV/AVI). Videos are **tracked by path, not
stored** — each file becomes its own media item pointing at `file:///…`, the
file itself stays exactly where it is. That keeps the encrypted vault small and
the nuke story simple. Whenever Windows can decode the file, the import also
grabs a **first-frame preview** so the grid shows real tiles (no extra codecs
are installed — it uses the same player Windows already has).

**Store copy in vault** (per video item, in its editor): opt-in escape hatch —
copies that one video into the encrypted database (up to 512 MB each, with a
size warning first), so it survives even if the original file goes missing.
**Remove stored copy** puts the item back to link-only; the original file was
never touched either way. Nuke destroys stored videos with everything else.

### + Bookmarks
Import a browser bookmarks export (Firefox: *Bookmarks → Export Bookmarks to
HTML*; Chrome: *Bookmarks Manager → Export*). Each bookmark is classified the
same way *+ Clip URL* classifies one link. The Sites the *Settings* tab lists come from
`ingest::KNOWN_SITES` - 21 rows, including `local` (files on this machine): gelbooru,
rule34, e621, danbooru, safebooru, yande.re, konachan, rule34hentai, realbooru, hypnohub,
e-hentai, exhentai, DLsite, f95zone, the five repack mirrors and 4chan. A separate host
table folds mirror and CDN names into those rows (e926→e621, 4cdn/4channel→4chan) and
also recognises `booru.allthefallen.moe`, which has no row to toggle yet.
**Direct image/video file URLs** and **`file:///` links to media already on this machine**
are media items, not errors - a bookmark to `file:///D:/example/Videos/clip.mp4` imports.
Being recognised is not being understood: only **gelbooru, rule34 and e621** have a
metadata API wired, and any other booru is stored as a bare link with the reason in the
answer. Anything unrecognised is counted there and named in its detail rather than
imported.

**Enrich online** (checkbox, on by default): when checked, the app politely
(one request per site at a time, honouring that site's rate) fetches
thumbnails, full images, and tags for booru posts, cover art for DLsite and
repack pages, and title/version/engine tags for f95 threads. e-hentai and
login-gated sites import title+URL unless you saved a cookie for them under
*Settings*. Unchecked = pure offline import (local files are still read and
thumbnailed — they need no network). This only decorates what you import — it
is **not** the browser integration — that's the *GoonFlow Clip* extension, below.

> Note: "enrich online" contacts those sites directly from this machine — same
> as browsing them. If that matters to you, uncheck it or run behind your
> usual proxy.

What happened arrives as one line in the corner (counts per site, thumbnails
fetched, duplicates). **A failure says so, and the line is clickable** — its
detail names which URL failed and why (deleted post, age gate, HTTP
status, network error, unrecognized site), so a failure never means silently
scanning by hand. Imported items stick even if their online art failed to
fetch.

### Browser extension (GoonFlow Clip)
Clip without leaving the page. Two builds ship with the app, because Chrome and
Firefox are not the same animal here:

- **Chrome / Edge** (`extensions/goonflow-clip`): `chrome://extensions` →
  **Developer mode** → **Load unpacked** → pick that folder.
- **Firefox** (`extensions/goonflow-clip-firefox`): **use this one, not the
  Chrome folder.** MV3 extensions run their background from a *service worker*,
  and Firefox disables service workers by default on hardened profiles
  (`dom.serviceWorkers.enabled=false`), which kills the Chrome build before it
  starts — and it does that for **every** install, temporarily loaded or
  permanently signed. Open `about:debugging` → **This Firefox** → **Load Temporary
  Add-on…** → pick any file inside that folder (`manifest.json` is the obvious
  one). Not `about:add-ons`: that page's gear only offers *Install Add-on From
  File*, which wants a signed package. Temporary add-ons are dropped **when
  Firefox restarts**, so re-load after each restart (or have the add-on signed for
  a permanent install). To pick up an edit, press **Reload** on the add-on's card —
  it re-parses `manifest.json`, so a permission change takes effect.

**Click the toolbar icon** — that's the whole UI: it shows whether the app is
reachable and whether the vault is locked, and **Clip this page** is one button.
**Pairing / options** in that popup opens the pairing form. Pair once per app
launch: the app listens on a random local port with a fresh token each start, so
open **Settings → Browser**, *Copy port* and *Copy token*, paste both in,
and press **Test connection**. The popup then tells you what it found instead of
you guessing.

Right-click any **link, image, page, or selected URL** → *Clip … to GoonFlow*.
It travels the exact same pipeline as *+ Clip URL*: classified, politely
enriched, stored in the vault, and the app answers in the corner when it lands.
A desktop notification from the extension tells you the same (or why it didn't).

**No page can make the extension do anything.** Nothing fires on page load, at
startup, or on a timer — every action is a click you made in the popup.

**One thing to be aware of since #38:** the manifest now asks for the `cookies`
permission plus read/write access to `f95zone.to`, `e-hentai.org` and
`exhentai.org`, so the install prompt is scarier than before
(*"Read your browsing history"* and *"read and change all your data on … those
three sites"*). **On Firefox's temporary route you will not see that prompt**: a
temporary add-on does not show install-time permission requests, so read the four
grants in that folder's `manifest.json` before you load it. Chrome, Edge, and a
signed Firefox install do show it. That is only there so the popup can offer **Send this page's
sign-in cookie** on those three hosts: it reads that browser's own jar (which
sees the `HttpOnly` session keys a hand-copy misses) and posts it to
`127.0.0.1:port`, into the same encrypted vault the *Settings* box writes to. The
extension never sends anything to those sites and keeps no copy — the only things
it stores are the pairing port and token. If you would rather not grant it, the
extension's README names the lines to delete - the `cookies` permission and the three
`https://…` host entries, four lines; clipping keeps working
and the cookie hand-off then simply fails, with the popup saying so.

The extension has no other network access: every request it makes goes to
`127.0.0.1`/`localhost`. Only the app reaches the content sites (and through your
proxy if you set one).

## 4. The library

- Grid of cards (thumbnail + title + kind/version/status). **Games**: click opens
  the editor. **Media**: click opens the **full viewer**. Cards arrive live
  during imports.
- **group galleries** (media toolbar): one tile per e-hentai gallery, wearing the
  number of its clipped pages. Off is one tile per page — and off is what you get
  by default. The count line and *Select all* count pages either way; pages
  clipped before this existed are not grouped (no backfill).
- **Media viewer**: the real image from the encrypted vault (full-res when it
  was stored), not a re-download. **← / →** step through the pictures *inside* one
  item first and then through the current grid (filters included). **Zoom** with
  `+` / `-`; **Fit** (`0`) puts the whole picture inside the window — shrinking a
  big one, **enlarging a small one so it actually fills the space** — **1:1** (`a`)
  puts one picture pixel on one screen pixel, and whichever of the two you are at
  is the button that is highlighted. The number next to them is the picture's scale
  **against its own pixels** — a 6000×4000 frame fitted into a normal window reads
  `20%`, not `100%` — and the bar spells it out too (`6000×4000 px, shown at 20%`).
  At 1:1 the frame is laid out at its exact pixel count, so the stage's scrollbars
  reach every edge of it rather than hiding part of the picture; `+` keeps going past
  1:1 (to eight screen pixels per picture pixel) and stops there. A picture *smaller*
  than the window is what **Fit** enlarges, so that number legitimately goes above
  100% — a 176×256 gif opens at `299%`, filling the window's height, still animating —
  and the bar says which of the two it did (`176×256 px, shown at 299% · Fit is
  enlarging it to fill the window`). Press **1:1** and the same picture is laid out at
  its true 176×256, with the bar adding `· Fit would be 299%` so the two buttons can
  always be told apart.
  **space** starts a **slideshow**
  (4 s per picture, wraps). While a run is going the bar grows an **every _n_ s** field
  (#123): type a number of seconds, press Enter, and the run changes pace at once — no
  stop and restart. It is for **this run only**: nothing is saved, so the next slideshow
  starts at 4 s again. Out of range it says so and keeps the pace it had — `0` is refused,
  `301` is refused, the ceiling is 300 s — and a value past the bound is never quietly
  clamped to fit. Pictures and videos are paced the same, so a mixed run keeps one
  interval. Typing in that field stopped being a shortcut: while the caret is in it, `0`,
  space and the arrows do what the field expects, and `Esc` still closes the viewer from
  anywhere.
  `f` (or the ⛶ button) **fullscreen** — the image fills
  the window, chrome hidden, `Esc` or `f` back out — `i` opens the item's
  editor, **Esc** closes. Stored videos play inline up to 96 MB; a bigger one
  states its size and stays in the vault (the editor's *Remove stored video*
  drops it again). A video that only exists as a link, or as a file in a folder
  on this machine, is **not played by the app yet** — the viewer says which of
  those it is instead of pointing at a source link that does not exist. The
  picture you are looking at stays put while the next one loads in the
  background; importing something else never re-flickers the current frame.
- **Warnings leave on their own.** Anything that is a message about something that
  *just happened* — a stored video too big for the player, a frame format this
  build cannot decode, "cookie forgotten", "merged into …", a scrub report —
  appears as a toast in the bottom-right corner and disappears by itself; it never
  sits on top of the picture it describes or between the buttons it belongs to.
  A toast with more behind it opens that detail when you click it; the list holds
  one button — *Close* — and closing it brings the toast back, still leaving on
  its own. What stays written in the panel is **state**, which has to be readable later: a
  site being switched off, the panic key not being armed, a cookie's verdict, a
  value the form refuses. Locking the vault clears the toasts along with the
  decrypted media cache.
- **Search box** (both views): matches title/circle as you type — the quick
  way to confirm something actually landed.
- **Select… mode** (both views): click cards to tick them, *Select all* /
  *Done* in the toolbar, then **Delete selected** removes the whole batch in
  one confirmed step, **Store selected** pulls the file behind everything the
  batch can reach (pictures, video links, and a booru post page whose file its
  site's metadata api names), or **Re-fetch metadata** re-visits every source
  of every selected item — each runs as one cancellable job (progress + current
  item in the activity strip, Stop works, locking the vault stops it too).
  Great after a messy import.
- **Editor (games):** title, circle/developer, version, pipeline **status**
  (`seen / tracking / wishlist / downloaded / played`), and the **✓ Complete**
  personal marker (green chip — it means *"I finished this"*, independent of
  status, and it survives game updates).
- **▶ Launch (game editor):** starts the game. The app finds the launcher from
  the engine layout (Unity `<Name>.exe`, RPG Maker `Game.exe`, Ren'Py, or an
  exe named after the folder) and runs it with its own folder as the working
  directory. If auto-detect picks wrong, **Set launcher…** lets you point at
  the right `.exe` (saved per game; **Clear override** reverts). A game still
  inside an archive shows **Extract…**: a `.zip`, or a single-volume `.rar`,
  unpacks into a folder next to the archive and links that folder, so
  **▶ Launch** lights up. The archive is never touched, the run is cancellable,
  and nothing is overwritten: an archive that tries to write outside the folder
  is refused whole, a rar entry bigger than this build can hold is refused by
  name and size, and a `.7z` or a split `.rar` is refused by name too.
  **Open Folder** opens the folder the game's files are in — for a game still
  inside an archive, that is the folder holding the archive. The game keeps
  running if you close the app.
  The editor shows **Last launched** (the date, or `never`), and the Games grid
  leads with the newest launch — games this app has never launched sit at the
  bottom, and one you started outside the app stays `never`.
- **Mods & tools (game editor):** register the helper tools you already use —
  **MTool**, **Cheat Engine** (started; you attach inside it), or any patcher
  with saved arguments (`{game}` expands to the game's exe). Each row gets a ▶
  button. These are *launch recipes only*: the app never injects, wraps or
  patches anything itself, and it never writes into another tool's own files.
  - **MTool builds differ**, and the recipe follows the build rather than
    pretending otherwise. Older native builds take the game's exe as an
    argument, so that's what they get. The current **NW.js MToolClient** builds
    (0.6x: `nw.dll` + `package.json` next to `MTool.exe`) have **no
    command-line target at all** — their game list is drag-and-drop — so
    passing an argument would just do nothing. For those the app (1) uses the
    **game's own MTool launcher** if the repack ships one (`StartWithTool.bat`,
    `MTool_Game.exe`, `launchGameWithMTool…`), which is the flow that actually
    starts the game under the tool; otherwise (2) it opens MTool and puts the
    game's exe path **on your clipboard** so you can drop it in, and says so in
    the message under the mod list.
  - **DLL / patch mods** go one step further: add a mod kind of *DLL / patch
    mod* pointing at its **zip, single .dll, or an unpacked folder**, then
    **Apply** deploys the files into the game folder — every file it replaces
    is first moved to `<name>.flowbak`, and the exact file list is recorded
    on the item. **Revert** restores the originals and removes what the mod
    added. A payload with entries that would escape the game folder, or that
    collide with a folder, is refused whole; a failure mid-deploy rolls
    everything back. You can't delete an applied mod before reverting it.
  - **Update-clobber warning:** when an update is recorded for a game that
    has Mods & tools registered, the updates panel flags it with
    *⚠ mods on this game* — the new build will land on top of that folder.
    Revert (or expect to re-apply) around updates.
- **Editor (media):** title and tags only — no status/version/circle and no
  Complete marker, because none of that applies to a post or gallery.
- Both editors: add or remove **tags** (booru tags arrive on their own when you
  clip/enrich; add your own, e.g. `renpy`, `dnf`).
- **Sources inside the editor:** every source link an item has, with an × to
  detach a wrong one, and a box to **paste a new source link** — for example
  the DLsite or f95 page of a game you imported as a bare folder. Press
  **Re-fetch metadata** to visit all of the item's sources and pull in cover
  art, tags, title and version it was missing. Each source reports what it
  gave (or why it failed) right in the editor.
- **Archive contents (both editors):** an item with an archive among its sources gets a section
  listing what is inside it — counts first, then entries — read from the container's own
  index, so nothing is unpacked to make the list. Press a picture or a video entry to look at it:
  a still is decoded in memory, a clip plays from the app's own local stream, and pressing the
  entry again closes it. An entry this build cannot read is still listed and says why in one line
  (password-protected, a packer with no decoder here, a name that points outside the archive,
  bigger than it will stream). A `.rar` lists its entries and opens a picture out of it; a video
  inside one answers *extract it to play it*, because a rar is read whole and cannot be seeked.
  `.7z` has no reader in this build and says that instead of an empty list.
  **Extract…** (a zip or a single-volume rar) is the way to make a game
  launchable; this section writes no file anywhere.
- **Query** (sidebar, both views): one box, one grammar. A bare word is one tag
  (`renpy`); `tag:"…"` is an exact name with its namespace; a quoted phrase
  searches titles and circles; `source:` is provenance (`source:dlsite`,
  `source:local`); `status:` is a pipeline stage (games); `has:thumb`, `has:tags`,
  `stored:disk`, `stored:local-only`, `size>` and `length>` ask the facts the app
  has already read. Any term can be negated with `-`. A `*` inside a tag stands for every tag
  whose name matches it, so `lactat*` is `lactation`, `lactating` and `lactation_cover` at once;
  there is no `?`. `~` between terms is OR, terms next to each other are AND, and AND binds first,
  so `big_breasts lactating ~ source:local` means *both tags, or local*. A `~` with nothing on one
  side is refused. The list under the box completes
  what you are typing: any word that starts with it, wearing the number pressing Enter
  would print, or the field it is naming (`sub` → `sub:`) so the value keeps typing in
  the same word; arrows walk it, Enter takes it, Escape closes it. A prefix that
  thousands of words share completes only the first words it looked at, so on a big
  library a common word can be missing from the list — every number it does print is
  the number Enter gives. The typed terms show
  as chips under the box with one *clear*, and the line under them counts the whole
  match set, not the rows on screen. The query is this session only: it is never
  written to disk. The queues that were sidebar buttons are typed now — **Local
  only** is `stored:local-only`, **No local file** is `-stored:disk`, **No tags**
  is `-has:tags`.
- **Queues** (sidebar): *Updates* (Games) and *Possible dupes*, with their counts.
  They open a panel under the grid; they never filter it.
- **Match** (Games sidebar): *Online matches* — local folders matched by title
  against DLsite and f95zone.
- **Vault** (sidebar): the vault this window has open.
- **Updates** (Games view): re-visits the DLsite pages and f95 threads of games
  you track and records version changes. A game marked Complete still surfaces
  here — completion is a tag, not a full stop.
- **Possible dupes** (both views): in Games, the same title from DLsite + f95 +
  a local folder is almost certainly one work. In Media, two entries holding
  the **exact same image bytes** (reposted across boorus, imported twice) show
  up here. Nothing merges itself; you pick which entry to keep and the other's
  sources/tags/art are folded into it.
  - Each row labels the two entries **1** and **2** and prints that entry's own
    **sites and source links/paths** underneath, so a folder import and a web
    link with the same title are tellable apart.
  - **Keep 1 / Keep 2** merge. **Keep both** means *"not a dupe — stop showing
    me this pair"*: the dismissal is stored in the vault and survives restarts
    and re-imports (nothing is deleted, both entries stay exactly as they are).
- **Online matches** (Games view): games you imported from a folder are matched
  *by title* against DLsite's and f95zone's own search (version/engine brackets
  like `[v0.12] [renpy]` are stripped first). Only confident hits (≥60%) are
  proposed, up to three per game, each with a score. **Attach + fetch** links
  that page as a source and pulls its cover/title/version; **Dismiss** throws
  the proposal away. Nothing ever links itself. f95 search runs only with your
  saved f95 cookie (Settings tab); without it, DLsite matching still works.
- **Settings** (tab): grouped, top to bottom — *Game sites*, *Repack mirrors*,
  *Imageboards*, *Local files*, *Media on disk* (big
  clips play from a folder you pick; off until you pick one), *Network* (proxy), *Privacy* (panic key, the
  crypto-erase drill, the scrubber, the decoy title) and *Browser* (the clip
  extension’s pairing). The *cookie* and *install* how-tos are collapsed rows.
  Per site: turn it on or off, set how
  polite it should be (ms between requests), paste a **cookie** for sites that
  need a login, and see how many items each site currently accounts for. The
  rate box starts at that site's own default - 10 500 ms for e-hentai and Exhentai,
  1 200 ms for the five repack mirrors, 700 ms for everything else including every
  booru -
  and enabling a site for the first time keeps that default instead of resetting
  it to one shared number.
  - **Getting a cookie** (f95 threads, E-hentai/Exhentai). Only these need one —
    DLsite and every booru work without it, so **no other site even has a cookie
    box**: a credential nothing asked for is only something to explain later.
    1. **Log in on the site first.** A cookie copied while you were logged out
       contains nothing useful and behaves like no cookie at all.
    2. On that site press **F12** → **Network** tab → reload the page.
    3. Click the **first entry** in the list (the page itself, type *document*).
    4. Under **Request Headers**, find the line starting `cookie:` and copy
       **everything after the colon** — one long line, keep the `=` and `;`,
       don't include the word `cookie:`.
    5. Settings → that site → Cookie → **Set**. The app sends exactly what you
       pasted as the `Cookie` header, so one line is what it wants.

    You no longer have to judge the paste yourself (#38):

    - the paste is **checked before it is stored**. An f95 cookie must contain
      **`xf_session`** (Cloudflare's `cf_clearance` is wanted, not required);
      e-hentai and Exhentai need the **`ipb_member_id`** + **`ipb_pass_hash`**
      pair. If a key is missing the app refuses the paste, names the key, and
      keeps the cookie it already had — no half-cookie sitting in the vault, and
      no request wasted on the site.
    - the line under the box says what the **site** answered: *the site accepted
      this cookie · <time>*, *the site refused this cookie · <time> — re-copy it
      from a logged-in window*, or *cookie saved — never checked against the
      site*. "Never checked" is shown as unknown, never as working.
       That sentence has **its own row under the box**, never beside it, and it is
       also the box's **tooltip** — hover the box to read it, so the text never
       takes space away from the paste field or from Set / Check / Clear (#38).
    - **Check** asks the site once more (one page fetch, on that site's own
      polite delay) without re-pasting — useful after you logged out in the
      browser or after a session rotation.
    - **Clear** takes the saved cookie back out of the vault. The site's rate box
      and its on/off switch stay exactly as they are, and the recorded "works"
      verdict goes away with the cookie it belonged to. Until this existed there
      was no way to get a wrong or dead paste out: the settings command treated an
      untouched cookie field as *"keep what is stored"*, so every earlier attempt
      to clear one reported success and changed nothing (#38).
    - a dead cookie announces itself: when a fetch sends your cookie and the site
      still answers with its login wall, that cookie is marked stale on the spot,
      so the Sources line goes red by itself.
    - **not every site can be checked honestly, and the app says which ones.**
      Measured 2026-11-14: e-hentai answers `favorites.php` with a bounce to its
      login page for a guest and with a real page (11 496 B, three runs in a row)
      for a member, so both sides of that verdict are exact. Exhentai answers
      `200` with an **empty page** to a good cookie, to a made-up one, and to a
      real member id with a bad hash alike — so its line reads *answered in a way
      that cannot tell a good cookie from a bad one*, and it is never painted
      green.
    - the browser extension can do steps 2-5 for you. On f95zone.to,
      e-hentai.org or exhentai.org its popup offers **Send this page's sign-in
      cookie**: one deliberate click, nothing automatic, straight to 127.0.0.1
      and into this same encrypted vault. It reads the jar through the browser's
      own cookie API, so it also picks up the `HttpOnly` keys a DevTools copy
      usually misses, and it keeps no copy of its own.

    What it buys you on f95: without it the thread page renders a *register to
    view* wall with **no** screenshots, so a clipped f95 link gives you a title
    only; with it the thread's preview art becomes reachable (measured on one
    thread: **15** attachment images with a session, **0** as a guest). The app
    keeps the cookie inside the encrypted vault, never in a plain config file,
    and it never goes looking through your browser's cookie store on its own —
    the extension hand-off is a copy you chose to make, and the extension's
    README names the lines to delete if you would rather not grant them - the
    `cookies` permission plus three `https://…` host entries, four lines. Cookies expire;
    when a session goes stale the fetch says so out loud, as a
    clickable line in the corner
    (*"f95 answered, but this page shows its art to members only — save your f95
    cookie under Settings and re-fetch this item to pull the images"*) instead of
    importing nothing quietly. Its detail also names a page that offered more
    art than was stored (*"15 attachment image(s) on the page — they stay links, only
    the cover was downloaded"*); **Sources → "N pictures this page offered"** lists
    them with a **Store** button each (#53): one picture per deliberate press, nothing
    bulk-downloaded.

    What a cookie buys you on e-hentai is **nothing for the art** — measured, the
    gallery page and each page's own picture come down with no cookie at all (a
    250x131 cover cut out of the gallery's sprite sheet, a 1200x630 page at
    177 497 B). A gallery clip keeps the page's own picture, not the cut-out: pasting
    a gallery link stores full-size page 1 and lists every page under **Sources**
    (#140) — the sprite sheet is never fetched. The cookie only matters for Exhentai, and there it buys nothing this
    app can use yet: that site answers this client with an empty page even for a
    valid session, so an Exhentai clip stays a title-and-links entry and says so.
- **Proxy** (top of the Settings tab): route *every* outbound request — clip
  fetches, enrich, update checks, match search, video downloads — through one
  proxy address, e.g. `http://127.0.0.1:7890` or a **Tor** SOCKS endpoint.
  With the Tor Browser running, `socks5://127.0.0.1:9150` hides which
  adult sites this machine visits; the setting is stored inside the encrypted
  vault (so it follows the USB drive, never this PC) and is validated before
  saving — a typo is refused, not silently trusted. **Clear** goes back to
  direct connections. The app never talks to anything except the sites you
  track; a proxy just changes *how* it reaches them.
  Repack mirrors are off by default — they are re-uploads of DLsite works, and
  their links fold into the original through *Possible dupes* rather than
  staying separate entries.
- **Remove from vault:** deletes the entry (and vault-stored images) — your
  game folders on disk are never touched. Destructive actions ask in an
  in-app dialog, not a system popup.
- The corner messages expire on their own; a running job stays in the activity
  strip until it ends. Clicking a message opens its detail, **Close** or **Esc**
  shuts it, and no report is ever written to a file or a log.
- The `:port` pill shows the companion API port (used by the future browser
  extension; it listens on 127.0.0.1 only).

## 5. Privacy notes

- No telemetry, no accounts, no cloud — the app can run fully offline.
- The only network traffic is the optional bookmark "enrich online" fetch and
  (from M1+) features you explicitly trigger.
- At rest, everything meaningful is encrypted (DB + images). The folder name
  is up to you — rename the vault folder/app exe to taste; the pointer file
  contains no secrets.
- `flow.cfg` (beside the exe) reveals only *where* a vault is. Nuke clears it.
- The one opt-in exception to the line above: *Media on disk* keeps big clips as plain
  files in a folder you picked. The database still holds no copy of them, and Nuke
  destroys those files too (§2).

## 6. Troubleshooting

| Symptom | Fix |
|---|---|
| "Reconnect your vault" screen | Plug in the drive; if the folder moved, browse to it once — the pointer updates. |
| "that folder is not a goonflow vault" | You picked the wrong folder (e.g. the parent). Pick the one containing `vault.marker`. |
| Wrong passphrase loop | No recovery — that's crypto, not a bug. Restore from a backup or nuke & restart. |
| Import found 0 games | The scan goes 5 levels deep; the game folder itself must contain the engine files. A Ren'Py game is recognized even when it ships only compiled `game/*.rpa` files — if a folder still isn't recognized, the import's answer **names the counts and its
  detail tells you exactly what it saw**: folders checked, archives found (a .zip or .rar game goes through *+ Game archive*; a 7z, or a .rar split across volumes, must be extracted first), folders that almost matched, and the picked folder's top-level contents. Selecting the game's folder directly always works. |
| Want to look inside an archive without unpacking it | Open the item: the **Archive contents** section lists what is in it and opens a picture or a clip straight out of the container, writing nothing next to the archive. |
| That section says it has no reader for the container | `.7z` and a `.rar` split across volumes have no reader in this build, so it names the container it cannot read instead of showing an empty list. Unpack it with your own archiver, then **+ folder** the result. A `.zip` or a single-volume `.rar` is read |
| Bookmark import feels slow | It's probably the *enrich online* fetch, which is deliberately polite (one request per site, several seconds apart for some sites). The activity strip shows exactly which link it's on. Hit **Stop** any time — everything imported so far is kept — and re-run with enrich off (or import again later with just the new bookmarks); duplicates are skipped automatically. |
| Clip says "…is disabled — enable it under Settings" | That site is switched off (repack mirrors ship off). Turn it on in *Settings* and clip again. |
| Clip says "can't identify that link" | It is not a media file and not a site the app knows yet. Site support grows over time; the link text itself is never lost if you keep it in your browser. |
| Local `file:///…` item has no thumbnail | The file was moved, renamed, or the drive is unplugged — the item is still tracked by path. Re-clip from the new location to store a copy. |
| Booru clip stored the link but no art | Deleted post, a video post, or the site needs a login cookie. The reason is in the answer's detail: click the line. A link that names a file (`wimg.rule34.xxx/images/…jpeg?9000003`) is fetched from the file host and the picture lands; its tags usually cannot be read, because that site's metadata api answers a Cloudflare bot check to every client identity - the item says so instead of pretending to have tags. e621 is the one booru whose api still answers, so its post pages keep their tags. Old items can be retried with **Re-fetch metadata** in the item editor. **Store selected** asks that api for the post's own file — picture or clip — and stores what it names; where the api answers a bot check, which is what rule34 does today, it refuses with that answer and the file's own link under **Sources** stays the way in. |
| e-hentai clip stored a title and no picture | A **gallery** link (`/g/<gid>/<key>/`) now stores full-size **page 1** and lists every page under **Sources** with a **Store** button each; a **page** link (`/s/<imgkey>/<gid>-<n>`) stores that page - both work, and no cookie is needed for either (measured). A title-and-links-only item means one of those fetches failed, and the item says why (a `/g/<gid>/` link with the key missing is an error the site states in words). A huge gallery whose pace ran out says **the first N of M page(s) are listed under Sources**; **Re-fetch metadata** retries. The clip itself never bulk-downloads the gallery. |
| Exhentai clip gives a title, or nothing at all | Measured: this client is answered with an empty page (HTTP 200, 0 bytes) even with a valid session cookie, and with a redirect to the forums login page without one. The item says which happened. Until that changes, an Exhentai gallery is a bookmark with its tags, not a picture, and the Settings cookie line refuses to claim the session works. |
| f95 card has no tile but the item shows real art | That item was clipped before AVIF decoding landed (#52): f95 serves its cover as AVIF, the vault kept the bytes and no thumbnail was ever made. Open the item → **Re-fetch metadata** and the card gets its tile. Newly clipped items need nothing. HEIF/HEIC is still a format this build cannot decode - those store fine and the item says the thumbnail is missing, out loud. |
| Clip stored the picture but no tags/source | The link pointed straight at a file with **no post id anywhere in it** (`img3.gelbooru.com/images/2b/34/….jpg`). The image is stored anyway and the item says *"no post could be identified"*. Where the site can look a file up by hash, the app matches it back to its post — but only when the post's md5 **and** file size both match the bytes it downloaded, so it never guesses a wrong post. Fix the rest by hand: open the item, paste the real post page into **Sources**, then **Re-fetch metadata**. Find them in bulk by typing `-has:tags` in the query box. |
| ▶ next to MTool started the tool but the game did not open | Recent MTool builds (NW.js `MToolClient`) accept **no** game on the command line — their list is drag-and-drop, so nothing was ever going to start. The app now uses the game's own `StartWithTool.bat` / `MTool_Game.exe` when the repack ships one, otherwise it opens MTool and puts the game's exe path **on your clipboard** for you to drop in (the message under the mod list says which happened and shows the path). |
| Extension icon does nothing / only *Pin · Manage* | Out of date load: press **Reload** on the add-on's card in `about:debugging` — that re-parses `manifest.json`, so a manifest or permission change lands. A temporary Firefox add-on is also gone after every restart, so load it again. The Chrome folder cannot work in Firefox — use `extensions/goonflow-clip-firefox`. The popup says what it sees: *Nothing on port N* = the app isn't running or its port changed (re-copy port + token), *vault is LOCKED* = unlock it first. |
| A *Possible dupes* pair is not actually a dupe | **Keep both**. It records a dismissal in the vault (both entries stay untouched) and that pair never comes back. |
| The window disappeared but the app is still using the exe (a rebuild or delete fails with *"failed to remove file GoonFlow.exe"*) | A hidden instance is still running — that is the panic-key state: a short press locks **and hides** the window. Run the app again: it reveals the existing window instead of starting a second copy (or press the panic key again), then close it with the window's X or **Lock**. |
| The panic key does nothing when pressed | Look at the top bar: a red **panic key NOT armed** pill means the combination could not be registered (another program, or an older GoonFlow instance, already owns it). Hover the pill for what conflicted; *Settings* says the same under the panic key, where you can set a different one. |
| An old item shows site "i" or "wimg" | Fixed automatically: on the next unlock, a schema (v3) migration renames those mislabeled sources to their real site (`4chan`, `rule34`, …). |
| White/blank window at launch | WebView2 runtime missing — install "Microsoft Edge WebView2 Runtime". |
