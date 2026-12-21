// The query box, measured in a real session: real exe, real WebView2, real (throwaway)
// vault, real keystrokes into the real box.
//
// Why: stage S5 replaces four facet rails with one grammar box, and almost everything it
// promises is a rendering claim, not a SQL claim. Unit tests prove the parser and the
// planned predicate; they cannot show that a chip row appears **above** the grid rather
// than beside it (invariant 24), that a parse error survives as form state, that an
// uncounted keystroke paints "… matches" instead of a spinner or last query's number
// (invariant 27), that the shape each tag term got is actually printed to the user, or
// that the two sidebar items plan §5 promises to keep still work. This measures all of
// that in the live page.
//
// Safety: the exe runs as a copy in %TEMP%\goon-filter-probe with its own vault folder
// and a throwaway passphrase, and the probe checks **twice** that this is the only vault
// it can reach — once in the path it builds, once against `app_status.vaultRoot` after
// unlocking. It refuses to run otherwise, because a probe that can open the operator's
// real library is not a probe: the queries it types are arbitrary and it holds the vault
// open while it does. Like the other live tools it stops running instances first, since
// the single-instance plugin would otherwise hand the copy off instead of opening its own
// window.
//
// Build: this probes the **debug** build of the tree it lives in, so the frontend assets
// baked into the exe have to be the ones under test. If the exe is older than any file
// under apps/desktop/src, it says so and stops rather than measuring last week's markup.
// `GOON_PROBE_EXE=<path>` measures a different build - e.g. the release artifact that is
// actually being shipped - and then the mtime guard cannot apply (mtime says nothing
// about a binary built elsewhere), so the run prints that build's sha256 and size as
// its identity instead.
//
// It closes GoonFlow before starting its own copy, and that is safe only because it
// first asks whether any GoonFlow on the box lives outside its scratch folder: the
// release artifact and a debug build share an image name, so closing "any GoonFlow" would
// close a session that is not the probe's - including an artifact under a field round.
// **The probe refuses to run in that case**, naming the pid and path of the instance it
// did not start; `--kill-foreign` is the operator saying out loud that it is theirs to
// close. That rule lives in one place, `tools/probe-guard.js`, which #80 wrote into this
// file inline and #73 lifted out when `tools/bulk-store-probe.js` needed the same
// protection - two copies of a safety rule drift, and the copy that fires is the one
// nobody read.
//
// House note: the page-side scripts are template literals, so a backtick inside one of
// their comments is a syntax error, not a comment — `node --check` catches it, and it is
// worth running after any edit here.
//
//   cargo build -p goonflow-desktop            # or: powershell tools\run-release.ps1
//   node tools/filter-ui-probe.js              # all cases, and checks the tracked report
//   node tools/filter-ui-probe.js --write-report   # regenerate docs/probes/filter-ui-probe.md
//   node tools/filter-ui-probe.js --keep       # leave the scratch folder alone
//   set GOON_PROBE_EXE=target\release\GoonFlow.exe && node tools/filter-ui-probe.js   # measure the artifact
//
// Exit codes: 0 every case passed and the tracked report reproduced (`byte for byte`, or
// `ok-eol-normalised` when the working copy is CRLF where the blob is LF); 1 a case broke;
// 2 the report evidence cannot be trusted; 3 the probe itself failed; 4 **not measured** -
// it refused before anything started (a foreign GoonFlow, or a process list
// `tools/probe-guard.js` could not read). 4 is the house vocabulary of
// `tools\check-report.ps1` (#80) that `verify-artifact.ps1` reads as NOT MEASURED, and it is
// the same code `tools/bulk-store-probe.js` exits for the same refusal: a refusal is not an
// app defect, so it must not arrive as this probe's 1 or 3.
const { spawn, execSync } = require('child_process');
const fs = require('fs');
const crypto = require('crypto');
const net = require('net');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');

/** sha256 of a file, hex upper case - the identity of the bytes being measured. */
function sha256File(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex').toUpperCase();
}

const REPO = path.resolve(__dirname, '..');
/** The exe under test. Default: this checkout's **debug** build, which is what the
 *  freshness guard below assumes. `GOON_PROBE_EXE` overrides it - which is what makes
 *  "measure the query box against the artifact we are actually shipping" a supported
 *  thing to do instead of a hand-copied exe over `target/debug/GoonFlow.exe`, and what
 *  DEVELOPMENT's claim about this probe now rests on. An override turns the freshness
 *  guard off, because mtime says nothing about a binary built somewhere else; the sha
 *  printed at the start of the run is the identity instead. */
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-filter-probe');
const MEDIA = path.join(SCRATCH, 'media');
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'filter-probe-throwaway-not-a-real-one';
/** The tracked evidence (`docs/`, not `tools/`, because `.gitignore` covers `*.log` and
 *  `tools/*.log`, which made every log this card cited unreadable to anyone but the
 *  machine that wrote it). The probe compares a run against this file and goes red on a
 *  difference; regenerating it takes `--write-report` on purpose, so evidence cannot
 *  drift by accident. */
const REPORT = path.join(REPO, 'docs/probes/filter-ui-probe.md');

// ---------- the vault guard, before anything else can happen ----------
/** The one scratch folder this probe may ever touch, checked at module load, so a
 *  mistyped edit to this file cannot quietly point the probe at a real library.
 *  The rule is exact equality with `<temp>/goon-filter-probe`, not a list of "looks
 *  like a profile" markers: the first version of this guard rejected its own correct
 *  path, because on Windows the temp dir *is* inside AppData. A guard that always
 *  fails is as useless as one that never fires, so the comparison is one line and
 *  the name is the whole policy. */
function guardScratch() {
  const want = path.resolve(path.join(os.tmpdir(), 'goon-filter-probe'));
  const norm = path.resolve(SCRATCH);
  if (norm.toLowerCase() !== want.toLowerCase()) {
    throw new Error(`refusing to run: scratch folder is ${norm}, expected exactly ${want}`);
  }
}

// ---------- a small solid-colour PNG encoder: exact sizes, no dependencies ----------
const crcTable = (() => {
  const t = new Int32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c >>> 0;
  }
  return t;
})();
const crc32 = (buf) => {
  let c = -1;
  for (let i = 0; i < buf.length; i += 1) c = (c >>> 8) ^ crcTable[(c ^ buf[i]) & 0xff];
  return (c ^ -1) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
};
function writePng(file, w, h) {
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  const rows = [];
  for (let y = 0; y < h; y += 1) {
    const row = Buffer.alloc(1 + w * 3);
    for (let x = 0; x < w; x += 1) {
      const i = 1 + x * 3;
      const band = ((x >> 5) + (y >> 5)) % 2;
      row[i] = band ? 0x24 : 0xc8;
      row[i + 1] = band ? 0x5f : 0x3a;
      row[i + 2] = band ? 0x9c : 0x46;
    }
    rows.push(row);
  }
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(Buffer.concat(rows), { level: 0 })),
    chunk('IEND', Buffer.alloc(0)),
  ]);
  fs.writeFileSync(file, png);
  return png.length;
}

/** Three stored pictures in three folders — `import_image_files` makes **one item per
 *  folder**, so one folder each is what gives three grid rows. Tags are then written on
 *  two of them and one stays bare, which is what typing `-has:tags` has to find.
 *  `batch_title` (`importer.rs:1085`) names a **one-file** batch from the file's own stem,
 *  not from the folder — measured, not assumed: three files all called `page-1.png` came
 *  back as three items titled `page-1`, which is why the stems differ here. A `sort:title`
 *  case cannot tell three rows apart when they carry one title. */
const FIXTURES = [
  { dir: 'summer-witch-big-breasts-anal', file: 'probe-one.png', w: 900, h: 700 },
  { dir: 'summer-witch-big-breasts', file: 'probe-two.png', w: 700, h: 500 },
  { dir: 'untagged-tile', file: 'probe-three.png', w: 500, h: 400 },
];

/** Three game folders for the games grid (stage S6). The shape is the one the
 *  round-trip test uses — a RenPy layout: a `game/` folder holding a script with
 *  a `renpy/` folder beside it — so `import_game_folder` recognises them instead
 *  of skipping them, and the title comes out of the folder name with the version
 *  bracket stripped. Stages and tags are then set through the app: the importer files
 *  every game as `downloaded`, and what the cases are about is that the five stages
 *  are terms in the box.
 */
const GAME_FIXTURES = [
  { dir: 'Alpha Game [v1.0]', title: 'Alpha Game' },
  { dir: 'Beta Game [v0.2]', title: 'Beta Game' },
  { dir: 'Gamma Game', title: 'Gamma Game' },
];
function writeGameFolders(root) {
  for (const g of GAME_FIXTURES) {
    const dir = path.join(root, g.dir);
    fs.mkdirSync(path.join(dir, 'game'), { recursive: true });
    fs.mkdirSync(path.join(dir, 'renpy'), { recursive: true });
    fs.writeFileSync(path.join(dir, 'game', 'script.rpy'), '// probe fixture, not a real game');
  }
  return GAME_FIXTURES.length;
}

// ---------- page side ----------
/** One snapshot of the query box and everything it is supposed to have rendered. The
 *  selectors are the view's own classes; if one of them is missing the probe says so
 *  rather than reporting a pass, because a renamed class is exactly how a UI "test"
 *  ends up asserting nothing. */
const SNAPSHOT = `const snap = () => {
  const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : null);
  const pick = (sel, re) => {
    const hit = [...document.querySelectorAll(sel)].find((b) => re.test(text(b)));
    return hit ? text(hit) : null;
  };
  const box = document.querySelector('.query-box');
  const grid = document.querySelector('.grid');
  const chips = document.querySelector('.query-chips');
  const sidebar = document.querySelector('.sidebar');
  const r = (el) => (el ? el.getBoundingClientRect() : null);
  const gridBox = r(grid);
  const sidebarBox = r(sidebar);
  const inNav = (el) => !!el && !!sidebar && sidebar.contains(el);
  const tiles = [...document.querySelectorAll('button.tile')].map(text);
  return {
    boxValue: box ? box.value : null,
    error: text(document.querySelector('.query-error')),
    conflict: text(document.querySelector('.query-conflict')),
    // #88: a job's or an action's answer is a toast, and its long reason is one click
    // away. The label is what this file pins; the detail lines carry this machine's
    // timings, so they are read here and masked in the report.
    toasts: [...document.querySelectorAll('.toasts .toast')].map((b) => ({
      label: text(b.querySelector('.toast-text')),
      kind: b.className.replace(/^toast\\s*/, '') || 'info',
      clickable: b.title === 'show details',
    })),
    modal: (() => {
      const m = document.querySelector('.toast-modal .modal');
      return m
        ? {
            title: text(m.querySelector('h1')),
            lines: [...m.querySelectorAll('.modal-detail li')].map(text),
            actions: [...m.querySelectorAll('.modal-actions button')].map(text),
          }
        : null;
    })(),
    // #87: the presets are gone; a queue is typed, not clicked. Measured, so a preset
    // creeping back is caught rather than assumed away.
    presetMarkup: document.querySelectorAll('.query-presets').length,
    suggest: [...document.querySelectorAll('.query-suggest .suggest')].map((b) => text(b)),
    // #95: the candidates are a panel of their own, and three things about it are the card:
    // it hangs off the box rather than the chip row, it is drawn on a different surface from
    // a chip, and the box still holds focus while a row is being pressed. No pixels here —
    // a number that moves with DPI cannot be a tracked expectation.
    panel: (() => {
      const p = document.querySelector('.query-suggest');
      if (!p) return null;
      const pb = p.getBoundingClientRect();
      const bb = box ? box.getBoundingClientRect() : null;
      const chip = document.querySelector('.query-chips .chip');
      const cs = getComputedStyle(p);
      return {
        hangsOffBox: !!bb && pb.top >= bb.bottom - 1,
        insideBoxColumn: !!bb && pb.left >= bb.left - 1 && pb.right <= bb.right + 1,
        inAnchor: !!p.closest('.query-anchor'),
        inChipRow: !!p.closest('.query-chips'),
        floating: getComputedStyle(p).position === 'absolute',
        surface: cs.backgroundColor,
        chipSurface: chip ? getComputedStyle(chip).backgroundColor : null,
        ownSurface: !!chip && cs.backgroundColor !== getComputedStyle(chip).backgroundColor,
        activeRow: text(p.querySelector('.suggest.is-active')),
        rows: p.querySelectorAll('.suggest').length,
      };
    })(),
    noMatch: text(document.querySelector('.suggest-none')),
    focusInBox: !!box && document.activeElement === box,
    chipTerms: [...document.querySelectorAll('.query-chips .chip')].map((b) => text(b).replace(/×$/, '').trim()),
    count: text(document.querySelector('.query-count')),
    diagnostic: text(document.querySelector('.query-diagnostic summary')),
    diagnosticLines: [...document.querySelectorAll('.query-diagnostic li')].map(text),
    paging: [...document.querySelectorAll('.query-paging button')].map((b) => ({
      label: text(b),
      disabled: !!b.disabled,
    })),
    pagingHint: text(document.querySelector('.query-paging .hint')),
    empty: text(document.querySelector('.empty')),
    panelTitle: text(document.querySelector('.panel-title')),
    factsRow: !!document.querySelector('.facts-row'),
    // The facts card's own control (#76 stage S7). A disabled button is a different
    // sentence from no button at all, so both are read here: the card either offers the
    // job, says the job is running, or is absent because this vault was measured.
    factsButton: (() => {
      const b = document.querySelector('.facts-row button');
      return b ? { label: text(b), disabled: !!b.disabled, title: b.title || '' } : null;
    })(),
    factsNote: text(document.querySelector('.facts-row .hint')),
    // The activity strip: what the user is shown while a job runs, including whether
    // the Stop control is there. **Live rows only**, and labels only: a finished row
    // lingers for twelve seconds and its note carries this machine's timings, so either
    // one would make the tracked report unrepeatable.
    activity: [...document.querySelectorAll('.activity-row:not(.activity-done)')].map((r) => ({
      label: text(r.querySelector('.activity-label strong')),
      stop: !!r.querySelector('button.danger'),
    })),
    tiles,
    // #85 / invariant 24: the sidebar owns the query and sits beside the grid, so the
    // chips are never a flex sibling of the thing they describe. Measured, not asserted.
    layout: gridBox && sidebarBox ? {
      sidebarRight: Math.round(sidebarBox.right),
      gridLeft: Math.round(gridBox.left),
      sidebarLeftOfGrid: sidebarBox.right <= gridBox.left + 1,
      sidebarWidth: Math.round(sidebarBox.width),
      queryInSidebar: inNav(box),
      suggestInSidebar: inNav(document.querySelector('.query-suggest')),
      chipsInSidebar: inNav(chips),
      countInSidebar: inNav(document.querySelector('.query-count')),
    } : null,
    sidebar: [...document.querySelectorAll('.sidebar .section')].map(text),
    dupesButton: pick('.sidebar .nav-item', /possible dupes/i),
    vaultLine: text(document.querySelector('.sidebar .vault-info')),
  };
};`;
const withSnap = (expr) => `(() => { ${SNAPSHOT}\n return (${expr}); })()`;

const PAGE = {
  /** Backend-side setup: throwaway vault, import the three pictures, tag two of them. */
  setup: (dir, phrase, grouped) => `(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    try { await inv('create_vault', { dir: ${JSON.stringify(dir)}, passphrase: ${JSON.stringify(phrase)} }); }
    catch (e) { /* a vault from an earlier run of this probe */ }
    try { await inv('attach_vault', { dir: ${JSON.stringify(dir)} }); } catch (e) { /* already attached */ }
    let unlocked = false;
    let lastErr = '';
    for (let i = 0; i < 20 && !unlocked; i += 1) {
      try { await inv('unlock', { passphrase: ${JSON.stringify(phrase)} }); } catch (e) { lastErr = String(e); await sleep(300); continue; }
      unlocked = (await inv('app_status', {})).unlocked;
      if (!unlocked) await sleep(300);
    }
    if (!unlocked) return { unlocked, lastErr };
    const status = await inv('app_status', {});
    // One import call per folder: 'import_image_files' makes one item per call, and the
    // probe needs three grid rows, not one item with three frames.
    const imports = [];
    for (const group of ${JSON.stringify(grouped)}) imports.push(await inv('import_image_files', { paths: group }));
    const items = await inv('search_items', { view: 'media', limit: 50, withCount: true });
    // Provenance and tags, so the grammar has something real to match. One item stays
    // untagged: that is what the "no tags" preset is supposed to find.
    const ids = items.items.map((i) => i.id);
    const titles = items.items.map((i) => i.title);
    for (const id of ids.slice(0, 2)) {
      await inv('add_item_tag', { id, name: 'big_breasts', kind: 'content' });
    }
    if (ids.length) await inv('add_item_tag', { id: ids[0], name: 'anal', kind: 'content', site: 'ehentai' });
    // #95: three words the card names, one item each. sub:tag is a colon this vault spells
    // and no keyword owns; lactation and paizuri are the rare words that used to answer
    // nothing because they ranked below the twelve rows the suggester read before it
    // filtered anything. All three are probe words.
    if (ids.length) await inv('add_item_tag', { id: ids[0], name: 'sub:tag', kind: 'content' });
    if (ids.length > 1) await inv('add_item_tag', { id: ids[1], name: 'paizuri', kind: 'content' });
    if (ids.length > 2) await inv('add_item_tag', { id: ids[2], name: 'lactation', kind: 'content' });
    const counted = await inv('search_items', { view: 'media', query: 'big_breasts', limit: 50, withCount: true });
    return { unlocked, vaultRoot: status.vaultRoot, imports, titles, taggedNow: counted.total };
  })()`,

  /** The paging fixtures: 900 video paths. Videos are the cheap bulk, because the
   *  importer records the path and its `local` source and never stores or decodes the
   *  bytes, so a second page exists without a minute of thumbnailing. */
  bulk: (paths) => `(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const report = await inv('import_video_files', { paths: ${JSON.stringify(paths)} });
    return { ok: report.imported === ${JSON.stringify(paths.length)}, report };
  })()`,

  /** Media tab, and wait for the grid to be on screen. */
  open: `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
    let tab = null;
    for (let i = 0; i < 40 && !tab; i += 1) {
      tab = [...document.querySelectorAll('.tabs button')].find((b) => /media/i.test(text(b)));
      if (!tab) await sleep(400);
    }
    if (!tab) return { err: 'still no media tab; buttons=' + [...document.querySelectorAll('button')].map(text).slice(0, 10).join('|') };
    if (!/active/.test(tab.className)) { tab.click(); await sleep(600); }
    for (let i = 0; i < 40 && !document.querySelector('.query-box'); i += 1) await sleep(300);
    if (!document.querySelector('.query-box')) return { err: 'no query box on the media view' };
    for (let i = 0; i < 40 && !document.querySelector('button.tile'); i += 1) await sleep(300);
    return { tiles: document.querySelectorAll('button.tile').length };
  })()`,

  /** The games fixtures, put through the app's own game importer and then moved off
   *  the stage the importer files everything at: Alpha to `wishlist`, Beta to `played`,
   *  Gamma left `downloaded`; Alpha and Beta carry a tag the probe added, and Gamma is
   *  stripped to no tags at all, so `-has:tags` has exactly one answer. Read back through
   *  `search_items` in the games scope
   *  predicate the grid and its count line run, not a private count. */
  games: (dir) => `(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const report = await inv('import_game_folder', { dir: ${JSON.stringify(dir)} });
    let page = { items: [], total: null };
    for (let i = 0; i < 40; i += 1) {
      page = await inv('search_items', { view: 'games', limit: 50, withCount: true });
      if (page.items.length >= 3) break;
      await sleep(400);
    }
    const byTitle = {};
    for (const it of page.items) byTitle[it.title] = it;
    const stages = {};
    // There is no stage-only command: a stage moves the way the editor moves it, through
    // update_item, so the probe hands the row's own title and version back with it. The
    // summary carries no circle or notes and these fixtures have neither, so passing null
    // for them moves nothing but the stage.
    const move = async (title, status) => {
      const it = byTitle[title];
      if (!it) return;
      await inv('update_item', {
        id: it.id,
        title: it.title,
        circle: null,
        status,
        version: it.version ?? null,
        notes: null,
      });
      stages[title] = status;
    };
    await move('Alpha Game', 'wishlist');
    await move('Beta Game', 'played');
    // The game importer writes the engine as a tag of its own, so all three of these
    // already carried 'renpy' before the probe touched them (measured: 'renpy' answered 3
    // and '-has:tags' answered 0). The probe's tag is therefore its own word, and Gamma
    // is stripped to no tags at all, which is what the 'no tags' queue has to find.
    for (const t of ['Alpha Game', 'Beta Game']) if (byTitle[t]) await inv('add_item_tag', { id: byTitle[t].id, name: 'probe-tag', kind: 'content' });
    const bare = byTitle['Gamma Game'];
    if (bare) {
      const detail = await inv('get_item', { id: bare.id });
      for (const t of (detail && detail.tags) || []) await inv('remove_item_tag', { id: bare.id, tagId: t.id });
    }
    const wishlist = await inv('search_items', { view: 'games', query: 'status:wishlist', limit: 50, withCount: true });
    return {
      ok: Object.keys(byTitle).length === 3,
      report,
      titles: Object.keys(byTitle).sort(),
      stages,
      wishlistTotal: wishlist.total,
      libraryTotal: page.total,
    };
  })()`,

  /** Games tab. The two views are swapped with `{#if}`, so exactly one `.query-box` is
   *  ever in the document — which is also what makes the two grids comparable. */
  openGames: `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
    let tab = null;
    for (let i = 0; i < 40 && !tab; i += 1) {
      tab = [...document.querySelectorAll('.tabs button')].find((b) => /^games/i.test(text(b)));
      if (!tab) await sleep(400);
    }
    if (!tab) return { err: 'still no games tab; buttons=' + [...document.querySelectorAll('button')].map(text).slice(0, 10).join('|') };
    if (!/active/.test(tab.className)) { tab.click(); await sleep(800); }
    for (let i = 0; i < 40 && !document.querySelector('.query-box'); i += 1) await sleep(300);
    if (!document.querySelector('.query-box')) return { err: 'no query box on the games view' };
    for (let i = 0; i < 40 && !document.querySelector('button.tile'); i += 1) await sleep(300);
    return { tiles: document.querySelectorAll('button.tile').length };
  })()`,

  /** Type into the real box the way a user does: set the value, dispatch `input`. The
   *  view's own debounce runs; nothing here calls the backend directly. */
  type: (value) => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const box = document.querySelector('.query-box');
    if (!box) return { err: 'the query box is gone' };
    box.focus();
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    setter.call(box, ${JSON.stringify(value)});
    box.dispatchEvent(new Event('input', { bubbles: true }));
    await sleep(900);
    return { ok: true };
  })()`,

  press: (key) => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const box = document.querySelector('.query-box');
    box.focus();
    box.dispatchEvent(new KeyboardEvent('keydown', { key: ${JSON.stringify(key)}, bubbles: true }));
    await sleep(900);
    return { ok: true };
  })()`,

  /** Click by exact text inside a container — a chip, a preset, a sidebar item. */
  clickWhere: (selector, label) => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
    const all = [...document.querySelectorAll(${JSON.stringify(selector)})];
    const hit = all.find((b) => text(b).replace(/×$/, '').trim() === ${JSON.stringify(label)});
    if (!hit) return { err: 'no ' + ${JSON.stringify(selector)} + ' labelled ' + ${JSON.stringify(label)} + '; saw ' + all.map(text).slice(0, 12).join('|') };
    hit.click();
    await sleep(900);
    return { ok: true };
  })()`,

  /** #95: the panel's own shape, sampled around one open. The chip row's position is read
   *  twice in the same page-side run — once with the box empty, once with the panel open —
   *  so the answer to "did the candidates push the chips down?" is a measured difference
   *  rather than a look. The two pixel deltas are printed to the console; only booleans go
   *  in the tracked report. */
  panelShape: (value) => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const box = document.querySelector('.query-box');
    if (!box) return { err: 'the query box is gone' };
    const chips = document.querySelector('.query-chips');
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    const type = (v) => {
      box.focus();
      setter.call(box, v);
      box.dispatchEvent(new Event('input', { bubbles: true }));
    };
    type('');
    await sleep(700);
    const closedTop = chips ? chips.getBoundingClientRect().top : null;
    type(${JSON.stringify(value)});
    let panel = null;
    for (let i = 0; i < 40 && !panel; i += 1) {
      await sleep(100);
      panel = document.querySelector('.query-suggest');
    }
    const openTop = chips ? chips.getBoundingClientRect().top : null;
    const bb = box.getBoundingClientRect();
    const pb = panel ? panel.getBoundingClientRect() : null;
    return {
      panelSeen: !!panel,
      chipsMovedPx: closedTop !== null && openTop !== null ? Math.round(openTop - closedTop) : null,
      gapBelowBoxPx: pb && bb ? Math.round(pb.top - bb.bottom) : null,
      rows: panel ? panel.querySelectorAll('.suggest').length : 0,
    };
  })()`,

  /** Where a candidate row sits, in viewport coordinates, for a press that goes through the
   *  browser's own input pipeline rather than `Element.click()`. */
  rowCentre: (word) => `(async () => {
    const rows = [...document.querySelectorAll('.query-suggest .suggest')];
    const hit = rows.find((b) => {
      const code = b.querySelector('code');
      return code && code.textContent.trim() === ${JSON.stringify(word)};
    });
    if (!hit) return { err: 'no candidate row ' + ${JSON.stringify(word)} + '; saw ' + rows.map((b) => (b.querySelector('code') || { textContent: '?' }).textContent).join('|') };
    const r = hit.getBoundingClientRect();
    return { x: Math.round(r.left + r.width / 2), y: Math.round(r.top + r.height / 2) };
  })()`,

  /** A point in the sidebar with no control on it: the control case for the press test. An
   *  uncancelled press here **does** move focus out of the box, which is the rule the
   *  candidate row answers by cancelling its own `mousedown`. */
  sidebarPoint: () => `(async () => {
    const el = document.querySelector('.sidebar .section');
    if (!el) return { err: 'no sidebar section to press on' };
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.left + 6), y: Math.round(r.top + Math.min(6, r.height / 2)) };
  })()`,

  /** Click a toast that carries a long reason. Chosen by its affordance rather than its
   *  label, because the label carries this run's numbers and cannot be spelled out. */
  clickToastWithDetail: () => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
    const all = [...document.querySelectorAll('.toasts .toast')];
    const hit = all.find((b) => b.title === 'show details');
    if (!hit) return { err: 'no toast offers its details; saw ' + all.map((b) => text(b) + ' [' + b.title + ']').slice(0, 6).join(' | ') };
    hit.click();
    await sleep(400);
    return { ok: true, label: text(hit) };
  })()`,

  /** *Measure my files*, sampled rather than snapshotted. A job over 900 rows takes a
   *  few seconds, and the states that matter (the strip with its Stop button, the card
   *  that says "Measuring now.", the absence of a second button, and the toast that
   *  carries the answer) only exist while it runs or for twelve seconds after it — so
   *  this polls every 50 ms and reports what it saw across the whole run, instead of
   *  betting that one snapshot lands in the middle of it. */
  measureWatch: () => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const live = () => [...document.querySelectorAll('.activity-row:not(.activity-done)')];
    const card = () => document.querySelector('.facts-row');
    // #88: the job's own sentence is a toast now, not a strip. The stack is shared, so a
    // sweep started here answers whichever view is on screen.
    const answers = () => [...document.querySelectorAll('.toasts .toast .toast-text')].map(text);
    const start = [...document.querySelectorAll('.facts-row button')].find((b) =>
      /measure my files/i.test(text(b)),
    );
    if (!start) return { err: 'no enabled Measure my files button on the facts card' };
    const before = { disabled: !!start.disabled, label: text(start), title: start.title || '' };
    // what the stack already said (a stage change from the fixtures, usually): only a
    // *new* line counts as this job's answer
    const beforeToasts = answers().join(' | ');
    const statusBefore = await inv('facts_status', {}).catch((e) => ({ err: String(e) }));
    start.click();
    const call = (c, a) => inv(c, a).catch((e) => ({ err: String(e && e.message ? e.message : e) }));
    let statusWhile = null;
    const seen = [];
    let sawRow = false;
    let cardGone = 0;
    let stripSamples = 0;
    let lastReport = '';
    let reportRaw = '';
    // The second-click probe: while the strip is polling, the card may still show its
    // button for a few hundred ms after the backend started the job. What protects the
    // user there is not the DOM, it is the command refusing a second sweep — so we click
    // it once, deliberately, and look for that sentence.
    let secondTried = false;
    let secondOffered = false;
    let secondRefused = false;
    for (let i = 0; i < 1200; i += 1) {
      await sleep(50);
      const rows = live();
      if (rows.length) sawRow = true;
      // The card is read defensively: while the job runs, the activity poll makes both
      // views re-query, and a grid mid-query briefly has no rows at all — which
      // unmounts this branch for a frame. That is the view re-reading itself, not a bug;
      // what this loop is looking for is the sentence, not a particular DOM node.
      const c = card();
      if (!c) cardGone += 1;
      const stripText = rows.map((r) => text(r.querySelector('.activity-label strong'))).join(' ');
      if (rows.length && /measuring/i.test(stripText)) stripSamples += 1;
      seen.push({
        strip: rows.map((r) => text(r.querySelector('.activity-label strong'))),
        stop: rows.some((r) => !!r.querySelector('button.danger')),
        card: c ? text(c) : '',
        count: text(document.querySelector('.query-count')),
        button: c ? [...c.querySelectorAll('button')].map(text) : [],
      });
      const running = seen.some((s) => /measuring now/i.test(s.count || ''));
      if (running && !secondTried) {
        secondTried = true;
        const again = [...document.querySelectorAll('.facts-row button')].find((b) =>
          /measure my files/i.test(text(b)),
        );
        // nothing to click is the good answer: the card stopped offering a second sweep
        secondOffered = !!again;
        if (again) again.click();
      }
      const lines = answers();
      const rep = lines.join(' | ');
      if (rep !== beforeToasts) {
        if (!reportRaw) reportRaw = rep;
        // The line is short by design (#88); the report itself is behind its click, so
        // this only looks for the finished-measuring line.
        if (lines.some((x) => /^measuring: (done|stopped)$/i.test(x))) lastReport = rep;
        if (/already running/i.test(rep)) secondRefused = true;
      }
      // one read of the backend's own two answers, taken a moment after the click:
      // 'running' is whether the job exists, 'pending' whether any row is left un-asked
      if (i === 3) statusWhile = await call('facts_status', {});
      // Three ways out: the strip showed the job and then let go of it; or the stack has
      // an answer in it — the job's finished line, or the reason it has none. The second
      // is the fallback because the activity list is polled, not pushed, so a job that
      // finishes between two polls never shows a row at all.
      if (
        (sawRow && rows.length === 0) ||
        (/measuring: (done|stopped)|already running|measure failed/i.test(rep) && i > 20)
      )
        break;
    }
    return {
      ok: true,
      before,
      beforeToasts,
      statusBefore,
      statusWhile,
      reportRaw,
      samples: seen.length,
      samplesWithoutCard: cardGone,
      stripSamples,
      report: lastReport,
      stripLabel: seen.some((s) => s.strip.some((x) => /measuring/i.test(x))),
      // only samples *after* the view knew a job was running: before that, the button
      // being there is the poll lagging, not the app offering a second sweep
      secondButtonAfterRunning: (() => {
        const at = seen.findIndex((s) => /measuring now/i.test(s.count || ''));
        return at >= 0 && seen.slice(at + 1).some((s) => s.button.some((b) => /measure my files/i.test(b)));
      })(),
      secondOffered,
      secondTried,
      secondRefused,
      stopButton: seen.some((s) => s.stop),
      cardSaidMeasuring: seen.some((s) => /measuring now/i.test(s.card || '')),
      countSaidMeasuring: seen.some((s) => /measuring now/i.test(s.count || '')),
      // what the strip held, for the log: rows without a label mean the probe's
      // selector is wrong, and that difference decides whose bug a failure is
      stripRaw: [...document.querySelectorAll('.activity')].map(text).join(' | ').slice(0, 300),
    };
  })()`,

  /** One answer per action, measured on a run this view answers itself (#88). The operator
   *  selects two tiles by hand and presses *Re-fetch*; that view waits for the command and
   *  prints the run's answer, so the strip must not answer the same job a second time. Two
   *  tiles, not *Select all*, because the whole match set here is 903 rows and a batch over
   *  them is a different question. Sampled rather than snapshotted: the strip row lives
   *  seconds and the toast lives twelve, and neither is on screen when the other is. */
  refetchWatch: () => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
    const barButtons = () => [...document.querySelectorAll('.view-toolbar button')];
    const find = (re) => barButtons().find((b) => re.test(text(b)));
    const answers = () => [...document.querySelectorAll('.toasts .toast .toast-text')].map(text);
    const liveRows = () => [...document.querySelectorAll('.activity-row:not(.activity-done)')];
    if (!find(/^select all$/i)) {
      const pick = find(/^select/i);
      if (!pick) return { err: 'no Select... control in the toolbar; buttons=' + barButtons().map(text).join('|') };
      pick.click();
      for (let i = 0; i < 40 && !find(/^select all$/i); i += 1) await sleep(50);
      if (!find(/^select all$/i)) return { err: 'select mode did not open; buttons=' + barButtons().map(text).join('|') };
    }
    const tiles = [...document.querySelectorAll('button.tile')];
    if (tiles.length < 2) return { err: 'fewer than two tiles on screen to select: ' + tiles.length };
    tiles[0].click();
    tiles[1].click();
    // Svelte re-renders on the next task, so the hint and the button's "disabled" right after
    // the clicks are the *old* DOM. Reading them in the same task is how a probe ends up
    // pressing a button that was never enabled.
    let hint = '';
    for (let i = 0; i < 40; i += 1) {
      await sleep(50);
      hint = text(document.querySelector('.view-toolbar .hint'));
      if (/^2 selected$/i.test(hint)) break;
    }
    if (!/^2 selected$/i.test(hint)) return { err: 'two tile clicks left the hint saying ' + JSON.stringify(hint) };
    const btn = find(/^re-fetch$/i);
    if (!btn) return { err: 'no Re-fetch button in select mode; buttons=' + barButtons().map(text).join('|') };
    if (btn.disabled) return { err: 'Re-fetch was disabled with a selection in hand: ' + hint };
    const seenBefore = new Set(answers());
    btn.click();
    const stripLabels = new Set();
    let sawStop = false;
    let added = [];
    for (let i = 0; i < 400; i += 1) {
      await sleep(50);
      for (const r of liveRows()) {
        const label = text(r.querySelector('.activity-label strong'));
        if (label) stripLabels.add(label);
        if (r.querySelector('button.danger')) sawStop = true;
      }
      added = answers().filter((x) => !seenBefore.has(x));
      if (added.length) break;
    }
    const done = find(/^done$/i);
    if (done) done.click();
    return { ok: true, added, hint, stripLabels: [...stripLabels], sawStop };
  })()`,
};

/** The GoonFlow instances this probe must not touch live in `tools/probe-guard.js`: any
 *  process not started from this probe's scratch folder is foreign, and a process whose
 *  path cannot be read counts as foreign too. #80 had that rule inline here; #73 lifted it
 *  out when the bulk-store probe needed it, and this file calls the shared one. The image
 *  name is never the question - a debug build, a probe's scratch copy and the release
 *  artifact under a field round are all `GoonFlow.exe` - the path is. */

function freePort() {
  return new Promise((resolve, reject) => {
    const srv = net.createServer();
    srv.once('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const { port } = srv.address();
      srv.close(() => resolve(port));
    });
  });
}

/** The debug exe has to be newer than the frontend it is supposed to be showing: the
 *  assets are baked in, so a stale build quietly measures the previous stage's markup.
 *  Both trees are checked — `src` (what the assets are built from) and `dist` (what is
 *  actually embedded), because `cargo build` does not re-run `npm run build`. */
function assertFreshExe() {
  if (process.env.GOON_PROBE_EXE) {
    // An exe from outside this tree cannot be judged by mtime: comparing it against
    // this checkout's src/dist would either falsely pass or falsely fail, and a guard
    // that fires on the wrong tree is worth nothing. So say plainly what is being
    // measured, and let the digest be the identity.
    const st = fs.statSync(EXE);
    console.log(`exe: ${EXE}`);
    console.log(`exe identity: ${sha256File(EXE)} ${st.size} B, mtime ${new Date(st.mtimeMs).toISOString()}`);
    console.log('note: GOON_PROBE_EXE is set, so the dist-freshness guard does not apply - this build was not made here, and its sha is what identifies it');
    return;
  }
  const exeTime = fs.statSync(EXE).mtimeMs;
  /** The newest file under a tree, or 0 when the tree is not there. */
  const newestIn = (dir) => {
    let newest = 0;
    let newestFile = '';
    const walk = (d) => {
      if (!fs.existsSync(d)) return;
      for (const e of fs.readdirSync(d, { withFileTypes: true })) {
        const f = path.join(d, e.name);
        if (e.isDirectory()) walk(f);
        else {
          const t = fs.statSync(f).mtimeMs;
          if (t > newest) {
            newest = t;
            newestFile = f;
          }
        }
      }
    };
    walk(dir);
    return { newest, newestFile };
  };
  const src = newestIn(path.join(REPO, 'apps/desktop/src'));
  const dist = newestIn(path.join(REPO, 'apps/desktop/dist'));
  if (Math.max(src.newest, dist.newest) > exeTime) {
    const older = src.newest >= dist.newest ? src : dist;
    throw new Error(
      `${EXE} is older than ${older.newestFile}; rebuild it (npm run build in apps\\desktop, then cargo build -p goonflow-desktop) before probing the UI`,
    );
  }
  // The exe being fresh is not enough: `cargo build` embeds whatever `dist` already
  // holds, and it does not re-run the frontend build. A tree where `src` is newer than
  // `dist` therefore has a fresh binary showing markup that was built before the last
  // edit — which is how a Rust-side wire change and a stale bundle end up in one run,
  // answering each other with "missing field". The bundle is what the exe shows, so it
  // has to be newer than the sources it was built from.
  if (src.newest > dist.newest) {
    throw new Error(
      `apps\\desktop\\dist is older than ${src.newestFile}: the exe was rebuilt, but it embeds a bundle built before that edit. Run npm run build in apps\\desktop, then cargo build -p goonflow-desktop`,
    );
  }
}

/** The tracked evidence, rendered so that a second run of the probe can be compared
 *  against it byte for byte. Everything machine-specific is left out on purpose: paths,
 *  ports, pids, timestamps and pixel geometry (window size and DPI differ between
 *  machines, so pixels would make "it reproduces" a lie). What stays is what the app
 *  rendered. */
function renderReport(seen) {
  const subs = [
    [path.join(SCRATCH, 'bulk'), '<scratch>/bulk'],
    [SCRATCH, '<scratch>'],
    [VAULT, '<vault>'],
    [MEDIA, '<media>'],
    [REPO, '<repo>'],
  ];
  const scrub = (v) => {
    let s = typeof v === 'string' ? v : JSON.stringify(v);
    for (const [p, name] of subs) {
      s = s.split(p).join(name);
      s = s.split(p.split(path.sep).join('/')).join(name);
    }
    return s;
  };
  const q = (v) => (v === null || v === undefined || v === '' ? 'none' : '`' + scrub(String(v)) + '`');
  const list = (xs) => (xs.length ? xs.map((x) => '`' + scrub(x) + '`').join(', ') : 'none');
  const out = [
    '# The query box on both grids, measured in a live session',
    '',
    'Generated by `tools/filter-ui-probe.js`; regenerate with',
    '`node tools/filter-ui-probe.js --write-report` (a plain run **compares** this file and',
    'fails with a printed diff if the app renders anything else). It lives under `docs/`',
    'because `.gitignore` covers `*.log` and `tools/*.log`, which is why every console log',
    'this card cites was unreadable on any other machine.',
    '',
    'The vault is a throwaway one the probe builds itself: three disk-imported pictures in',
    'three folders (the image importer makes one item per folder), each titled from its own',
    'file name — `batch_title` gives a **one-file** batch the file\'s stem, and the folder',
    'name only when several files arrive together. Distinct titles are what let `sort:title`',
    'tell three rows apart. Two are tagged `big_breasts`, one of those also `anal` with site',
    '`ehentai`, plus 900 stub video paths so the library is 903 rows and the view\'s 300-row',
    'page has two more pages behind it. Three more words go on single rows for the',
    'autocomplete cases (#95): `sub:tag`, a colon this vault spells and no keyword owns,',
    'and `lactation` and `paizuri`, two words one row each carries — the shape that used to',
    'answer nothing. All three are probe words. The exe is the tree\'s own debug build;',
    '`app_status.vaultRoot` is re-checked against the throwaway path before any query is typed.',
    '',
    'The games fixtures are imported beside the paging ones rather than at the games cases,',
    'because the facts cases need un-read `local` rows in **both** grids: three game folders',
    'put through the app\'s own game importer, moved by hand onto three different pipeline',
    'stages (Alpha `wishlist`, Beta `played`, Gamma left where the importer files games,',
    '`downloaded`), two of them tagged. The one *Measure my files* click in this run happens',
    'on the games grid, and the facts cases then read the same answers back in the media',
    'grid: one job, both views.',
    '',
    'The facts job\'s own numbers arrive as a toast (#88), and its digits belong to the',
    'machine that ran it, so they are printed as `N` here — what this file pins is the',
    'sentence and the states around it, not how fast one box measured 903 rows. The long',
    'reason behind a toast only ever exists in its modal, so those lines are masked the',
    'same way. A toast and a strip row are moments rather than states, so they are printed',
    'only in the cases that drive them: whether a nine-second message is still on screen at',
    'the next sample is a timing question, and this file cannot be a timing question.',
    '',
    'Not in here, on purpose: absolute paths, ports, pids, timestamps and pixel positions.',
    'Those are in the console output; they cannot be compared across machines.',
    '',
  ];
  // A toast or a strip row is a *moment*, not a state: whether a nine-second message is
  // still on screen when the next sample is taken is a timing question, and a tracked
  // report cannot be one. So these two fields are printed only for the cases that drive
  // them - the ones whose own name says they are about the message or the job.
  const TRANSIENT = /toast|the run showed|measure failed/i;
  seen.forEach(({ name, s, notes }, i) => {
    out.push(`## ${i + 1}. ${name}`, '');
    out.push(`- box: ${q(s.boxValue)}`);
    out.push(`- count line: ${q(s.count)}`);
    out.push(`- chips: ${list(s.chipTerms)}`);
    // A toast's digits and timings belong to the machine that produced them, so they are
    // masked here: the sentence's shape and its kind are what this file pins.
    if (s.toasts.length && TRANSIENT.test(name)) {
      out.push(
        `- toasts: ${s.toasts
          .map((t) => `${q(String(t.label).replace(/\d+(\.\d+)?/g, 'N'))} [${t.kind}${t.clickable ? ', clickable' : ''}]`)
          .join(', ')}`,
      );
    }
    if (s.presetMarkup) out.push(`- preset markup still in the DOM: ${s.presetMarkup}`);
    if (s.modal) {
      out.push(`- toast modal: ${q(s.modal.title)}`);
      for (const l of s.modal.lines) out.push(`  - ${q(l.replace(/\d+(\.\d+)?/g, 'N'))}`);
      out.push(`  - actions: ${list(s.modal.actions)}`);
    }
    if (s.error) out.push(`- inline error: ${q(s.error)}`);
    if (s.conflict) out.push(`- conflict: ${q(s.conflict)}`);
    if (s.suggest.length) {
      out.push('- autocomplete rows:');
      for (const x of s.suggest) out.push(`  - ${q(x)}`);
    }
    // #95: a prefix with nothing behind it has to say so, and the list has to be visibly a
    // list of candidates rather than a second row of applied chips. Colours come from the
    // stylesheet, so they are safe to track; positions are not, so only the relations are.
    if (s.noMatch) out.push(`- no-match line: ${q(s.noMatch)}`);
    if (s.panel) {
      out.push(
        `- candidate panel: ${s.panel.rows} row(s), hangs off the box = ${s.panel.hangsOffBox}, anchored = ${s.panel.inAnchor}, floating = ${s.panel.floating}, inside the chip row = ${s.panel.inChipRow}, own surface = ${s.panel.ownSurface} (\`${s.panel.surface}\` against the chip's \`${s.panel.chipSurface}\`), highlighted row = ${q(s.panel.activeRow)}`,
      );
    }
    out.push(`- focus held by the box: ${s.focusInBox}`);
    if (s.diagnostic) {
      out.push(`- diagnostic: ${q(s.diagnostic)}`);
      for (const l of s.diagnosticLines) out.push(`  - ${q(l)}`);
    }
    out.push(`- paging: ${s.paging.map((b) => `\`${b.label}\` (${b.disabled ? 'disabled' : 'enabled'})`).join(', ') || 'none'}`);
    out.push(`- paging hint: ${q(s.pagingHint)}`);
    out.push(`- facts row: ${s.factsRow ? 'present' : 'absent'}`);
    if (s.factsButton) {
      out.push(
        `- facts button: \`${s.factsButton.label}\` (${s.factsButton.disabled ? 'disabled' : 'enabled'})`,
      );
      out.push(`  - title: ${q(s.factsButton.title)}`);
    }
    if (s.factsNote) out.push(`- facts note: ${q(s.factsNote)}`);
    if (s.activity.length && TRANSIENT.test(name)) {
      out.push(
        `- activity strip: ${s.activity
          .map((a) => `\`${a.label}\`${a.stop ? ' (Stop)' : ''}`)
          .join(', ')}`,
      );
    }
    out.push(`- tiles on screen: ${s.tiles.length}`);
    out.push(`- empty state: ${q(s.empty)}`);
    if (s.layout) {
      // Booleans only: pixels move with window size and DPI, so printing them would make
      // "it reproduces" a lie on a second machine.
      out.push(
        `- query block: sidebar owns box = ${s.layout.queryInSidebar}, suggest = ${s.layout.suggestInSidebar}, chips = ${s.layout.chipsInSidebar}, count = ${s.layout.countInSidebar}; sidebar left of grid = ${s.layout.sidebarLeftOfGrid}`,
      );
    }
    if (s.panelTitle) out.push(`- panel title: ${q(s.panelTitle)}`);
    if (s.dupesButton) out.push(`- sidebar dupes control: ${q(s.dupesButton)}`);
    if (s.sidebar.length) out.push(`- sidebar sections: ${list(s.sidebar)}`);
    if (s.vaultLine) out.push(`- vault line: ${q(s.vaultLine)}`);
    out.push(`- case: ${notes.length ? 'BROKEN: ' + notes.map(scrub).join(' ; ') : 'OK'}`, '');
  });
  return `${out.join('\n')}\n`;
}

/** Line diff with a common prefix/suffix trimmed off, which is the whole point here: a
 *  re-run either reproduces the file or shows what the app started rendering. */
function reportDiff(wanted, got) {
  const a = wanted.split('\n');
  const b = got.split('\n');
  let head = 0;
  while (head < a.length && head < b.length && a[head] === b[head]) head += 1;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail += 1;
  const lines = [];
  for (let i = head; i < a.length - tail; i += 1) lines.push(`- ${a[i]}`);
  for (let i = head; i < b.length - tail; i += 1) lines.push(`+ ${b[i]}`);
  return lines.slice(0, 60).join('\n');
}

/** Compares the run against the tracked file (or rewrites it, if asked). Returns
 *  `ok` (byte for byte), `ok-eol-normalised` (the render is identical, the working copy
 *  disagrees with its blob on line endings - a real condition, never called byte-for-
 *  byte), `written`, or a sentence explaining why the evidence is not trustworthy. */
function reportOutcome(seen) {
  const text = renderReport(seen);
  const rel = path.relative(REPO, REPORT).split(path.sep).join('/');
  if (process.argv.includes('--write-report')) {
    fs.mkdirSync(path.dirname(REPORT), { recursive: true });
    fs.writeFileSync(REPORT, text, 'utf8');
    console.log(`report written: ${rel} (${text.split('\n').length} lines, ${text.length} bytes)`);
    return 'written';
  }
  if (!fs.existsSync(REPORT)) {
    console.log(`no tracked report at ${rel}: run --write-report once and commit it`);
    return `no tracked report at ${rel}`;
  }
  const tracked = fs.readFileSync(REPORT, 'utf8');
  const crlfPairs = (tracked.match(/\r\n/g) || []).length;
  const normalised = crlfPairs ? tracked.replace(/\r\n/g, '\n') : tracked;
  if (normalised === text) {
    // `text.length` counts UTF-16 code units, not bytes: the report carries CJK and
    // box-drawing text, so the same report reads 34 257 here and 34 392 in the file's
    // bytes. Say "chars" rather than imply a byte count that is not one.
    if (crlfPairs) {
      // The render is the same, the line endings are not. Measured on this repo's own
      // history: one commit produced two different frontend bundles because the working
      // copies had CRLF while the blobs had LF (#80). So this is a real condition, and
      // it is deliberately not allowed to print "byte for byte".
      console.log(
        `report reproduces ${rel} after newline normalisation - NOT byte for byte: the working copy holds ${crlfPairs} CRLF pair(s) where the blob is LF (re-materialise the file from its blob; #80) (${text.split('\n').length} lines, ${text.length} chars)`,
      );
      return 'ok-eol-normalised';
    }
    console.log(`report reproduces ${rel} byte for byte (${text.split('\n').length} lines, ${text.length} chars)`);
    return 'ok';
  }
  console.log(`report does NOT reproduce ${rel}:\n${reportDiff(tracked, text)}`);
  return `${rel} did not reproduce`;
}

async function main() {
  guardScratch();
  if (!fs.existsSync(EXE)) {
    throw new Error(
      `no exe at ${EXE}` +
        (process.env.GOON_PROBE_EXE
          ? ' (GOON_PROBE_EXE points here; unset it to use this checkout\'s target/debug build)'
          : ' (run: cargo build -p goonflow-desktop, or set GOON_PROBE_EXE to measure a different build)'),
    );
  }
  assertFreshExe();

  // fresh scratch every run: a stale vault or stale items would change the answer
  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(MEDIA, { recursive: true });
  fs.mkdirSync(VAULT, { recursive: true });
  const groups = [];
  for (const f of FIXTURES) {
    const dir = path.join(MEDIA, f.dir);
    fs.mkdirSync(dir, { recursive: true });
    const file = path.join(dir, f.file);
    const bytes = writePng(file, f.w, f.h);
    groups.push([file]);
    console.log(`fixture ${f.dir}/${f.file}: ${bytes} B, ${f.w}x${f.h}`);
  }
  // Paging needs a result that does not fit on one page, and the view's page is 300
  // rows, so three items are not enough: 900 more come from the video importer, which
  // records a path and a `local` source without reading the bytes (so the padding is
  // four bytes each, and the import is seconds rather than a thumbnailing run). That
  // bulk is also what makes stage S7's facts job **observable**: the activity strip is
  // polled every 800 ms, and a sweep over 303 rows finished inside one poll interval,
  // so the states this probe is meant to see (the strip row, its Stop control, the
  // card's "Measuring now.") existed only between two polls. 900 un-read disk rows put
  // the job into the seconds, where a running job either shows itself or does not.
  const BULK = [];
  const bulkDir = path.join(SCRATCH, 'bulk');
  fs.mkdirSync(bulkDir, { recursive: true });
  for (let i = 0; i < 900; i += 1) {
    const file = path.join(bulkDir, `probe-video-${String(i).padStart(3, '0')}.mp4`);
    fs.writeFileSync(file, Buffer.from([0x00, 0x00, 0x00, 0x20]));
    BULK.push(file);
  }
  console.log(`paging fixtures: 900 stub video files in ${bulkDir}`);
  // Three game folders for the games cases at the end of the run. Cheap: one text
  // file each, and the game importer reads no bytes.
  const GAMES_DIR = path.join(SCRATCH, 'games');
  fs.mkdirSync(GAMES_DIR, { recursive: true });
  writeGameFolders(GAMES_DIR);
  console.log(`games fixtures: ${GAME_FIXTURES.length} game folders in ${GAMES_DIR}`);

  const port = await freePort();
  // The safety rule, in one place (`tools/probe-guard.js`). This throws before the scratch
  // folder is cleared, before anything is killed and before a copy is started, naming the
  // pid and path of every instance this probe did not start. The sweep below only runs once
  // the guard has established that whatever is alive is inside this probe's scratch folder
  // - or that the operator typed `--kill-foreign`, which is them saying it is theirs.
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  try {
    execSync('taskkill /IM GoonFlow.exe /F', { stdio: 'ignore' });
  } catch {
    /* nothing running */
  }
  await new Promise((r) => setTimeout(r, 700));

  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);
  for (const f of ['flow.cfg', 'chrome.cfg']) fs.rmSync(path.join(SCRATCH, f), { force: true });

  const proc = spawn(copy, [], {
    cwd: SCRATCH,
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` },
    detached: true,
    stdio: 'ignore',
  });
  proc.unref();

  const seen = [];
  let ws;
  try {
    let target = null;
    for (let i = 0; i < 60 && !target; i += 1) {
      try {
        const r = await fetch(`http://127.0.0.1:${port}/json/list`);
        const t = (await r.json()).filter((x) => x.type === 'page' && x.webSocketDebuggerUrl);
        if (t.length) target = t[0];
      } catch {
        /* not up yet */
      }
      if (!target) await new Promise((r) => setTimeout(r, 500));
    }
    if (!target) throw new Error(`devtools port ${port} never reported a page`);
    console.log(`\npage: ${target.url}  title: ${JSON.stringify(target.title)}  (devtools :${port}, pid ${proc.pid})`);

    ws = new WebSocket(target.webSocketDebuggerUrl);
    await new Promise((res, rej) => {
      ws.addEventListener('open', res);
      ws.addEventListener('error', () => rej(new Error('devtools websocket failed')));
    });
    let id = 0;
    const pending = new Map();
    ws.addEventListener('message', (evData) => {
      const m = JSON.parse(evData.data);
      if (m.id && pending.has(m.id)) {
        const p = pending.get(m.id);
        pending.delete(m.id);
        if (m.error) p.rej(new Error(JSON.stringify(m.error)));
        else p.res(m.result);
      }
    });
    const send = (method, params) =>
      new Promise((res, rej) => {
        id += 1;
        pending.set(id, { res, rej });
        ws.send(JSON.stringify({ id, method, params: params || {} }));
      });
    const ev = async (expression) => {
      const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) throw new Error('page threw: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
      return r.result.value;
    };

    const setup = await ev(PAGE.setup(VAULT, PASSPHRASE, groups));
    if (!setup.unlocked) throw new Error(`the scratch vault would not open: ${setup.lastErr}`);
    // The second half of the vault guard: whatever the page's app_status says the root
    // is, it has to be the throwaway folder this probe built. If the single-instance
    // handoff ever sent the copy to an already-running app, this is where it gets caught
    // — before a single query is typed.
    const root = String(setup.vaultRoot || '');
    if (root.replace(/[\\/]+$/, '').toLowerCase() !== VAULT.replace(/[\\/]+$/, '').toLowerCase()) {
      throw new Error(`the running app's vault is ${JSON.stringify(root)}, not the throwaway ${VAULT}: refusing to type queries into it`);
    }
    console.log(
      `vault ${JSON.stringify(root)} unlocked; items=${JSON.stringify(setup.titles)} ` +
        `big_breasts now matches ${setup.taggedNow}`,
    );
    // the unlock came from outside the page, so the UI has not noticed it: reload
    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await new Promise((r) => setTimeout(r, 3000));

    const opened = await ev(withSnap(PAGE.open));
    if (opened.err) throw new Error(opened.err);
    console.log(`media tab open, ${opened.tiles} tiles on screen`);

    /** Do something in the page (type, press, click), then read one snapshot. The
     *  action and the read are deliberately separate calls: an action's own return
     *  value is `{ok}` or `{err}`, not the state, and reading the state in the same
     *  expression is how a probe ends up asserting on `undefined`. */
    const shot = async (label, action) => {
      if (action) {
        const r = await ev(action);
        if (r && r.err) throw new Error(`${label}: ${r.err}`);
      }
      return ev(withSnap('snap()'));
    };
    const record = (name, s, notes) => {
      seen.push({ name, s, notes });
      console.log(`\n--- ${name} ---`);
      console.log(`  box ${JSON.stringify(s.boxValue)}`);
      console.log(`  count ${JSON.stringify(s.count)}  chips ${JSON.stringify(s.chipTerms)}`);
      if (s.error) console.log(`  inline error ${JSON.stringify(s.error)}`);
      if (s.conflict) console.log(`  conflict ${JSON.stringify(s.conflict)}`);
      if (s.suggest.length) console.log(`  suggest ${JSON.stringify(s.suggest)}`);
      if (s.noMatch) console.log(`  no match ${JSON.stringify(s.noMatch)}`);
      if (s.panel) console.log(`  panel ${JSON.stringify(s.panel)}`);
      console.log(`  focus in box ${s.focusInBox}`);
      if (s.diagnostic) console.log(`  diagnostic ${JSON.stringify(s.diagnostic)} ${JSON.stringify(s.diagnosticLines)}`);
      console.log(`  paging ${JSON.stringify(s.paging)} hint ${JSON.stringify(s.pagingHint)}`);
      console.log(`  tiles ${s.tiles.length} empty ${JSON.stringify(s.empty)}`);
      if (s.layout) console.log(`  query block sidebar box=${s.layout.queryInSidebar} suggest=${s.layout.suggestInSidebar} chips=${s.layout.chipsInSidebar} count=${s.layout.countInSidebar} sidebar-left=${s.layout.sidebarLeftOfGrid}`);
      if (s.toasts.length) console.log(`  toasts ${JSON.stringify(s.toasts)}`);
      if (s.modal) console.log(`  modal ${JSON.stringify(s.modal)}`);
      if (notes.length) console.log(`  PROBLEMS: ${notes.join(' · ')}`);
      else console.log('  OK');
      if (notes.length) return 1;
      return 0;
    };

    let failures = 0;

    // 1. an uncounted keystroke must not invent a total (invariant 27)
    let s = await shot('type big_breasts', PAGE.type('big_breasts'));
    failures += record('typed a tag, no Enter yet', s, [
      ...(s.chipTerms.join(' ') !== 'big_breasts' ? [`chip row says ${JSON.stringify(s.chipTerms)}`] : []),
      ...(s.count !== null && !/^… matches/.test(s.count) ? [`the count line reads ${JSON.stringify(s.count)} while no total was asked for`] : []),
      ...(s.pagingHint && /of \d+/.test(s.pagingHint) ? [`the paging hint claims a total: ${JSON.stringify(s.pagingHint)}`] : []),
      ...(s.tiles.length !== 2 ? [`grid shows ${s.tiles.length} tiles, the tag matches 2`] : []),
    ]);

    // 2. Enter commits, and the committed query gets its total (plan §5's "N matches")
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('committed with Enter', s, [
      ...(!/\b2 matches\b/.test(s.count || '') ? [`the count line reads ${JSON.stringify(s.count)}, expected "2 matches · 3 in the library"`] : []),
      ...(!/3 in the library/.test(s.count || '') ? [`no library total in ${JSON.stringify(s.count)}`] : []),
      ...(s.diagnosticLines.length !== 1 ? [`the plan printed ${s.diagnosticLines.length} shape notes, expected 1`] : []),
      ...(!/big_breasts:.*->/.test(s.diagnosticLines.join('|')) ? [`shape note not printed: ${JSON.stringify(s.diagnosticLines)}`] : []),
    ]);

    // 3. a parse error is form state: inline, and still there a moment later
    s = await shot('type a bad value', PAGE.type('type:banana'));
    const beforeWait = s;
    await new Promise((r) => setTimeout(r, 1500));
    s = await shot('wait', null);
    failures += record('a wrong value for type:', s, [
      ...(!s.error ? ['no inline error at all'] : []),
      ...(s.error && !/banana/.test(s.error) ? [`the error does not name the token: ${JSON.stringify(s.error)}`] : []),
      ...(s.error !== beforeWait.error ? ['the error is not state: it changed on its own'] : []),
      ...(s.error && /possible dupes|toast/i.test(s.error) ? ['the error arrived as a toast'] : []),
      ...(s.tiles.length !== 0 ? [`the grid still shows ${s.tiles.length} tiles for a query that does not parse`] : []),
    ]);

    // 4. an AND of two `ext:` terms is no longer a contradiction. Stage S7 tagged each
    //    file an import stores, so one item can carry several extension tags and the
    //    media view's old "cannot both be true" hint was deleted with the assumption it
    //    rested on. Here it is a plain honest zero: this vault's three pictures call
    //    themselves png. (The games view keeps the same check for `status:`, which really
    //    is one column — case 21 below.)
    s = await shot('type ext:gif ext:mp4', PAGE.type('ext:gif ext:mp4'));
    failures += record('two extensions ANDed', s, [
      ...(s.conflict ? [`a hint still claims two ext: terms cannot both be true: ${JSON.stringify(s.conflict)}`] : []),
      ...(s.tiles.length !== 0 ? [`the grid shows ${s.tiles.length} tiles for two extensions nothing here is called`] : []),
      ...(s.factsRow ? ['a query over a tag the writers record claimed "not measured yet"'] : []),
      ...(!/Nothing matches/.test(s.empty || '') ? [`the empty state says ${JSON.stringify(s.empty)}, expected the honest zero`] : []),
    ]);

    // 5. autocomplete rows, with the count of the query already typed
    s = await shot('type has:', PAGE.type('has:'));
    failures += record('half-typed keyword', s, [
      ...(s.suggest.length < 1 ? ['no candidates for `has:`'] : []),
      ...(!s.suggest.some((x) => /has:tags/.test(x)) ? [`candidates ${JSON.stringify(s.suggest)} miss has:tags`] : []),
    ]);

    // 5a. #95: the six prefixes the card names, and the three words it says never answered.
    //     Every one of them has to put something on screen; the `-` forms keep the minus,
    //     because excluding a tag is typed the same way as including one.
    const PREFIX_CASES = [
      ['ta', 'tag:'],
      ['sub', 'sub:'],
      ['sub:ta', 'sub:tag'],
      ['-ta', '-tag:'],
      ['-sub', '-sub:'],
      ['-sub:ta', '-sub:tag'],
      ['lac', 'lactation'],
      ['pai', 'paizuri'],
      ['paizuri', 'paizuri'],
    ];
    for (const [typed, word] of PREFIX_CASES) {
      s = await shot(`type ${typed}`, PAGE.type(typed));
      failures += record(`prefix \`${typed}\``, s, [
        ...(s.suggest.length === 0
          ? ['nothing is offered under the box, which is the silence this card was filed as']
          : []),
        ...(!s.suggest.some((x) => x.startsWith(word))
          ? [`candidates ${JSON.stringify(s.suggest)} do not offer \`${word}\``]
          : []),
        ...(s.panel && s.panel.inChipRow ? ['the candidates are drawn inside the applied-chip row'] : []),
        ...(s.panel && !s.panel.hangsOffBox ? ['the panel does not hang off the bottom edge of the box'] : []),
        ...(s.panel && !s.panel.floating ? ['the panel sits in the flow instead of floating over it'] : []),
        ...(s.panel && !s.panel.inAnchor ? ['the panel is not anchored to the box it belongs to'] : []),
        ...(s.panel && !s.panel.ownSurface
          ? [`the panel is drawn on the chip's own surface (${s.panel.surface} = ${s.panel.chipSurface})`]
          : []),
      ]);
    }

    // 5b. keyboard control, and the field word's one rule: taking `sub:` leaves the token
    //     **open**, because the value has to keep typing inside the same word.
    s = await shot('clear then type sub', PAGE.type('sub'));
    s = await shot('ArrowDown to the first row', PAGE.press('ArrowDown'));
    failures += record('one keystroke down the list', s, [
      ...(!s.panel || s.panel.activeRow !== 'sub:'
        ? [`the highlighted row is ${s.panel ? JSON.stringify(s.panel.activeRow) : 'no panel'}, expected \`sub:\``]
        : []),
      ...(s.focusInBox !== true ? ['the arrow keys moved focus out of the box'] : []),
    ]);
    s = await shot('Enter on the field word', PAGE.press('Enter'));
    failures += record('a field word leaves the token open', s, [
      ...(s.boxValue !== 'sub:'
        ? [`the box holds ${JSON.stringify(s.boxValue)}; a space would end the token and the value would be a second term`]
        : []),
      ...(s.focusInBox !== true ? ['taking a row moved focus out of the box'] : []),
      ...(s.suggest.length !== 0 ? ['the panel stayed open after a row was taken'] : []),
    ]);
    // The value goes on inside the same word, and this time the row is a counted tag.
    s = await shot('type the value', PAGE.type('sub:ta'));
    s = await shot('ArrowDown to the tag', PAGE.press('ArrowDown'));
    failures += record('down onto the counted word', s, [
      ...(!s.panel || s.panel.activeRow !== 'sub:tag 1'
        ? [`the highlighted row is ${s.panel ? JSON.stringify(s.panel.activeRow) : 'no panel'}, expected \`sub:tag 1\``]
        : []),
    ]);
    s = await shot('Enter on the tag', PAGE.press('Enter'));
    failures += record('Enter runs the search the row promised', s, [
      ...(s.boxValue !== 'sub:tag ' ? [`the box holds ${JSON.stringify(s.boxValue)}, expected "sub:tag " with the token closed`] : []),
      ...(s.tiles.length !== 1 ? [`the grid shows ${s.tiles.length} tiles; one item carries sub:tag, so completing the word has to re-run it`] : []),
      ...(!/sub:tag/.test(s.diagnosticLines.join(' ')) ? [`the run line does not name the completed word: ${JSON.stringify(s.diagnosticLines)}`] : []),
      ...(s.chipTerms.join(' ') !== 'sub:tag' ? [`the chip row reads ${JSON.stringify(s.chipTerms)}`] : []),
    ]);
    s = await shot('type sub again', PAGE.type('sub'));
    s = await shot('ArrowUp wraps to the last row', PAGE.press('ArrowUp'));
    failures += record('the ends of the list are reachable', s, [
      ...(!s.panel || s.panel.activeRow !== 'sub:tag 1'
        ? [`ArrowUp from nothing highlighted lands on ${s.panel ? JSON.stringify(s.panel.activeRow) : 'no panel'}, expected the last row \`sub:tag 1\``]
        : []),
    ]);

    // 5c. a press that goes through the browser's own input pipeline. `Element.click()` cannot
    //     show this: it skips the focus decision the engine makes, and skipping it is exactly
    //     what used to clear the list before the row answered.
    s = await shot('type pai', PAGE.type('pai'));
    const point = await ev(PAGE.rowCentre('paizuri'));
    if (point.err) throw new Error(point.err);
    await send('Input.dispatchMouseEvent', {
      type: 'mousePressed', x: point.x, y: point.y, button: 'left', buttons: 1, clickCount: 1,
    });
    await new Promise((r) => setTimeout(r, 400));
    const pressed = await ev(
      withSnap('({ focusInBox: document.activeElement === document.querySelector(".query-box"), boxValue: (document.querySelector(".query-box") || { value: null }).value })'),
    );
    await send('Input.dispatchMouseEvent', {
      type: 'mouseReleased', x: point.x, y: point.y, button: 'left', buttons: 0, clickCount: 1,
    });
    await new Promise((r) => setTimeout(r, 900));
    s = await ev(withSnap('snap()'));
    failures += record('a real mouse press on a candidate row', s, [
      ...(pressed.focusInBox !== true
        ? [`the press left focus on ${JSON.stringify(pressed.focusInBox)} — the box blurred while the press was still in the air`]
        : []),
      ...(s.boxValue !== 'paizuri ' ? [`the box holds ${JSON.stringify(s.boxValue)}, expected "paizuri "`] : []),
      ...(s.tiles.length !== 1 ? [`the grid shows ${s.tiles.length} tiles; one item carries paizuri, so the press has to re-run it`] : []),
      ...(!/paizuri/.test(s.diagnosticLines.join(' ')) ? [`the run line does not name the word the press completed: ${JSON.stringify(s.diagnosticLines)}`] : []),
      ...(s.chipTerms.join(' ') !== 'paizuri'
        ? [`the chip row reads ${JSON.stringify(s.chipTerms)} — the release landed on something else once the panel closed`]
        : []),
    ]);

    // 5d. the control for 5c: the same press on a spot with nothing that cancels it **does**
    //     move focus out of the box, and the box losing focus does take the panel away. Both
    //     halves of the old failure's mechanism, measured instead of asserted.
    const spot = await ev(PAGE.sidebarPoint());
    if (spot.err) throw new Error(spot.err);
    s = await shot('put the panel back up', PAGE.type('paiz'));
    if (s.suggest.length === 0) throw new Error('no panel to blur: nothing was offered for `paiz`');
    await send('Input.dispatchMouseEvent', {
      type: 'mousePressed', x: spot.x, y: spot.y, button: 'left', buttons: 1, clickCount: 1,
    });
    await send('Input.dispatchMouseEvent', {
      type: 'mouseReleased', x: spot.x, y: spot.y, button: 'left', buttons: 0, clickCount: 1,
    });
    await new Promise((r) => setTimeout(r, 600));
    s = await ev(withSnap('snap()'));
    failures += record('the same press, on nothing that cancels it', s, [
      ...(s.focusInBox !== false ? ['an uncancelled press left focus in the box, so this case measures nothing'] : []),
      ...(s.suggest.length !== 0 ? ['the panel survived the box losing focus, so the blur rule 5c relies on is gone'] : []),
    ]);

    // 5e. a prefix with nothing behind it answers in words, and Escape answers with nothing at
    //     all — the two are distinguishable, which is the point.
    s = await shot('type a prefix nothing starts with', PAGE.type('zzzq'));
    failures += record('a prefix with nothing behind it', s, [
      ...(!s.noMatch ? [`the box is typing and the panel said nothing at all; rows=${JSON.stringify(s.suggest)}`] : []),
      ...(!/zzzq/.test(s.noMatch || '') ? [`the sentence does not name what was typed: ${JSON.stringify(s.noMatch)}`] : []),
    ]);
    s = await shot('Escape', PAGE.press('Escape'));
    failures += record('Escape closes the answer', s, [
      ...(s.suggest.length !== 0 ? ['Escape left rows on screen'] : []),
      ...(s.noMatch ? ['Escape answered with the no-match sentence, which is a different answer'] : []),
      ...(s.boxValue !== 'zzzq' ? [`Escape changed the box to ${JSON.stringify(s.boxValue)}`] : []),
    ]);
    s = await shot('type one more letter', PAGE.type('zzzqq'));
    failures += record('typing brings the answer back', s, [
      ...(!s.noMatch ? ['the panel did not come back on the next keystroke'] : []),
    ]);

    // 5f. the candidates do not shove the applied chips out of the way: the chip row keeps its
    //     place while the panel is open, which is what "a suggestion is drawn where a searched
    //     tag is drawn" was about. The deltas are printed to the console; the report carries
    //     the booleans, because pixels move with DPI.
    const shapeShot = await shot('the panel open above the chip row', PAGE.type('big'));
    const shape = await ev(PAGE.panelShape('big'));
    if (shape.err) throw new Error(shape.err);
    console.log(
      `panel shape: rows=${shape.rows} gap below box=${shape.gapBelowBoxPx}px chip row moved=${shape.chipsMovedPx}px`,
    );
    failures += record('the panel floats, the chips stay', shapeShot, [
      ...(!shape.panelSeen ? ['typing `big` opened no panel at all'] : []),
      ...(shape.chipsMovedPx !== 0 ? [`the chip row moved ${shape.chipsMovedPx}px when the panel opened`] : []),
      ...(shape.gapBelowBoxPx === null || shape.gapBelowBoxPx < 0
        ? [`the panel top sits ${shape.gapBelowBoxPx}px from the bottom of the box`]
        : []),
    ]);

    // 6. a chip click removes the term — the box stays the source of truth, and the
    //    remaining term is still grammar
    s = await shot('type two terms', PAGE.type('big_breasts -anal'));
    s = await shot('click one chip', PAGE.clickWhere('.query-chips .chip', 'big_breasts'));
    failures += record('chip click', s, [
      ...(s.boxValue !== '-anal' ? [`box is ${JSON.stringify(s.boxValue)} after removing the big_breasts chip`] : []),
      ...(s.chipTerms.join(' ') !== '-anal' ? [`chips are ${JSON.stringify(s.chipTerms)}`] : []),
    ]);

    // 7. and the query that follows is the grammar the box holds, counted
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the surviving term, committed', s, [
      ...(!/\b2 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 2 matches of 3`] : []),
      ...(s.tiles.length !== 2 ? [`grid shows ${s.tiles.length} tiles for -anal (2 of 3 items lack it)`] : []),
      ...(s.layout && !s.layout.chipsInSidebar ? ['the chip row is not inside the sidebar that owns the query'] : []),
      ...(s.layout && !s.layout.sidebarLeftOfGrid ? ['the sidebar does not sit left of the grid'] : []),
    ]);

    // 8. the old #40 "no tags" queue is typed now, not clicked: the presets are gone
    //    (#85), and the box is the only way to say it. **Its answer changed in stage
    //    S7, honestly:** the media image importer now records an `extension` tag for the
    //    file it stores, so the third picture here — untagged by the probe, but not
    //    tagless — is no longer an answer to `no tags`. Nothing in this media vault is
    //    untagged any more, and the queue being empty is the true state rather than
    //    something the UI lost. The games grid (case 24) still has a genuinely untagged
    //    row, because a game folder is not a file and gets no extension tag.
    s = await shot('clear first', PAGE.type(''));
    s = await shot('type what the preset used to write', PAGE.type('-has:tags'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the queue that used to be a preset', s, [
      ...(s.boxValue !== '-has:tags' ? [`the box holds ${JSON.stringify(s.boxValue)}, expected -has:tags`] : []),
      ...(s.presetMarkup ? [`${s.presetMarkup} preset control(s) are still in the DOM`] : []),
      ...(!/\b0 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 0 (every stored file now carries its extension tag)`] : []),
      ...(s.tiles.length !== 0 ? [`grid shows ${s.tiles.length} tiles`] : []),
      ...(s.factsRow ? ['`-has:tags` claimed an unmeasured fact'] : []),
    ]);

    // 9. a fact predicate over rows the writers already read is an answer, not an
    //    apology. Stage S7 is what changed this: the importers stamp `probed_at` on the
    //    bytes they store, so a vault of three just-imported pictures has been looked
    //    at, and `length>30s` answering zero is the honest result rather than "nobody
    //    has looked" (invariant 27 cuts both ways).
    s = await shot('type length>30s', PAGE.type('length>30s'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('a fact the writers already read', s, [
      ...(s.factsRow ? [`the facts card appeared although every row in this vault was probed at import: ${JSON.stringify(s.empty)}`] : []),
      ...(!/Nothing matches/.test(s.empty || '') ? [`the empty state says ${JSON.stringify(s.empty)}, expected the measured zero`] : []),
      ...(!/\b0 matches\b/.test(s.count || '') ? [`the count line reads ${JSON.stringify(s.count)}, expected 0 matches`] : []),
      ...(s.factsButton ? [`a *Measure my files* control for a vault with nothing left to measure: ${JSON.stringify(s.factsButton)}`] : []),
      // A comparison is not a word: the box must neither offer candidates for `length>30s` nor
      // answer it with the no-match sentence, because there is no word being completed (#95).
      ...(s.suggest.length ? [`a comparison term was offered candidates: ${JSON.stringify(s.suggest)}`] : []),
      ...(s.noMatch ? [`a comparison term was answered as a word: ${JSON.stringify(s.noMatch)}`] : []),
    ]);

    // 10. the honest empty: a term that parses and matches nothing says so, and does
    //     not borrow the unmeasured-facts wording
    s = await shot('type a site nobody imported from', PAGE.type('source:ehentai'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('parses, matches nothing', s, [
      ...(!/Nothing matches/.test(s.empty || '') ? [`the empty state says ${JSON.stringify(s.empty)}`] : []),
      ...(s.factsRow ? ['a term that only needs a source row claimed "not measured yet"'] : []),
      ...(!/\b0 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
    ]);

    // 11. paging, measured across a real page boundary. 900 video paths are imported
    //     (one item per file, no bytes read), so the media library is 903 rows and the
    //     view's 300-row page has two more pages behind it. A cursor gives load-more +
    //     back-to-start; a page number over a grid that shifts would be a lie
    //     (invariant 31). The last page is the interesting one: it is the three pictures,
    //     a short page at the end of a cursor walk, and there is no third page after it.
    const bulk = await ev(PAGE.bulk(BULK));
    if (!bulk.ok) throw new Error(`the paging fixtures would not import: ${JSON.stringify(bulk.report)}`);
    console.log(`paging fixtures: ${bulk.report.imported} video items tracked`);
    // The games fixtures are imported here rather than at the games cases at the end of
    // the run, because stage S7's facts cases need a *second* view holding un-read
    // `local` rows: the card is opened in the media grid and the one click that clears
    // the whole vault is taken from the games grid. The games cases below read the same
    // three rows back, so nothing about them changes.
    const games = await ev(PAGE.games(GAMES_DIR));
    if (!games.ok) throw new Error(`the games fixtures would not import: ${JSON.stringify(games)}`);
    console.log(
      `games fixtures: ${games.report.imported} folders (${games.titles.join(', ')}), ` +
        `stages ${JSON.stringify(games.stages)}, status:wishlist answers ${games.wishlistTotal}`,
    );
    await new Promise((r) => setTimeout(r, 1500));
    s = await shot('clear and commit', PAGE.type(''));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('page 1 of a result that does not fit', s, [
      ...(s.tiles.length !== 300 ? [`the first page rendered ${s.tiles.length} tiles, expected exactly 300`] : []),
      ...(!/showing 300 of 903/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}, expected "showing 300 of 903"`] : []),
      ...(!s.paging.some((b) => b.label === 'Load more' && !b.disabled) ? [`no enabled load-more control: ${JSON.stringify(s.paging)}`] : []),
      ...(s.paging.some((b) => /page \d|next|prev/i.test(b.label)) ? ['a page-number control on a keyset-paged grid'] : []),
      ...(!/903 matches/.test(s.count || '') ? [`the committed total reads ${JSON.stringify(s.count)}`] : []),
      ...(s.paging.some((b) => b.label === 'That is all of it') ? ['an exhausted-result control while two more pages are pending'] : []),
      ...(!s.dupesButton ? ['the *Possible dupes* sidebar item is gone'] : []),
      ...(!s.sidebar.some((x) => /vault/i.test(x)) ? ['no Vault section in the sidebar'] : []),
    ]);
    s = await shot('load more', PAGE.clickWhere('.query-paging button', 'Load more'));
    failures += record('page 2, by cursor', s, [
      ...(s.tiles.length !== 600 ? [`the grid holds ${s.tiles.length} tiles after load-more, expected 600`] : []),
      ...(!/showing 600 of 903/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}, expected "showing 600 of 903": an append may not drop a total that was already paid for`] : []),
      ...(!/903 matches/.test(s.count || '') ? [`the count line reads ${JSON.stringify(s.count)} after load-more, which lost the total`] : []),
      ...(!s.paging.some((b) => b.label === 'Back to start') ? [`no way back to the first page: ${JSON.stringify(s.paging)}`] : []),
      ...(!s.paging.some((b) => b.label === 'Load more' && !b.disabled) ? ['the second page says the result is exhausted while more rows are pending'] : []),
      ...(s.paging.some((b) => /page \d|next|prev/i.test(b.label)) ? ['a page-number control on a keyset-paged grid'] : []),
    ]);
    s = await shot('and a third page', PAGE.clickWhere('.query-paging button', 'Load more'));
    failures += record('a third page, with three rows still behind it', s, [
      ...(s.tiles.length !== 900 ? [`the grid holds ${s.tiles.length} tiles on page 3, expected 900`] : []),
      ...(!/showing 900 of 903/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}, expected "showing 900 of 903"`] : []),
      ...(!s.paging.some((b) => b.label === 'Load more' && !b.disabled) ? ['page 3 says the result is exhausted while three rows are still pending'] : []),
    ]);
    s = await shot('and the short last page', PAGE.clickWhere('.query-paging button', 'Load more'));
    failures += record('the last page is short, and then it is over', s, [
      ...(s.tiles.length !== 903 ? [`the grid holds ${s.tiles.length} tiles at the end of the walk, expected 903`] : []),
      ...(!/showing 903 of 903/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}, expected "showing 903 of 903"`] : []),
      ...(s.paging.some((b) => b.label === 'Load more') ? ['a fifth page offered where the result is exhausted'] : []),
      ...(!s.paging.some((b) => b.label === 'That is all of it' && b.disabled) ? [`no exhausted control on an exhausted grid: ${JSON.stringify(s.paging)}`] : []),
    ]);
    s = await shot('back to start', PAGE.clickWhere('.query-paging button', 'Back to start'));
    failures += record('back to the first page', s, [
      ...(s.tiles.length !== 300 ? [`the grid holds ${s.tiles.length} tiles after back-to-start, expected the 300 of page 1`] : []),
      ...(!/showing 300 of 903/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}`] : []),
    ]);


    // 11b. #90: the grid's order is a term you type, and *Load more* keeps walking in
    //      it. 903 rows over a 300-row page is the only place this can be measured live:
    //      the cursor has to carry the key the ORDER BY actually used, so page 2 under
    //      `sort:title` continues the title order instead of the stamp order. The unit
    //      tests pin the generated SQL and the generated cursor; what this pins is that
    //      the grid renders that order, that a page boundary does not repeat or drop a
    //      row, and that changing the order starts the grid over instead of continuing a
    //      walk whose keys now mean something else.
    const tileTitles = () =>
      ev(withSnap('[...document.querySelectorAll(".tile-title")].map((b) => (b.textContent || "").trim())'));
    const ascending = (a) => a.every((t, i) => i === 0 || a[i - 1] <= t);
    const descending = (a) => a.every((t, i) => i === 0 || a[i - 1] >= t);
    const dupCount = (a) => a.length - new Set(a).size;
    // Which titles repeat, when one does. A repeat is either the fixture naming two items
    // the same thing (harmless, and the probe has to say so) or the walk showing a row
    // twice (a bug), and the two are told apart by *what* repeated, not by the count.
    const repeats = (a) => {
      const seen = new Map();
      for (const t of a) seen.set(t, (seen.get(t) || 0) + 1);
      return [...seen.entries()].filter(([, n]) => n > 1).map(([t, n]) => n + 'x ' + t);
    };
    s = await shot('type sort:title', PAGE.type('sort:title'));
    s = await shot('Enter', PAGE.press('Enter'));
    let order = await tileTitles();
    failures += record('sort:title orders the grid and selects nothing', s, [
      ...(s.chipTerms.join(' ') !== 'sort:title'
        ? [`the chip row says ${JSON.stringify(s.chipTerms)} - an order is a term like any other`]
        : []),
      ...(!/903 matches/.test(s.count || '')
        ? [`the count line reads ${JSON.stringify(s.count)}; ordering must not narrow the result`]
        : []),
      ...(order.length !== 300 ? [`the page rendered ${order.length} tile titles, expected 300`] : []),
      ...(!ascending(order)
        ? [`the tiles are not in title order: first ${JSON.stringify(order.slice(0, 3))}, last ${JSON.stringify(order.slice(-3))}`]
        : []),
      ...(!/showing 300 of 903/.test(s.pagingHint || '')
        ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}`]
        : []),
    ]);
    s = await shot('load more under the sort', PAGE.clickWhere('.query-paging button', 'Load more'));
    order = await tileTitles();
    failures += record('page 2 continues the order it was reading', s, [
      ...(order.length !== 600
        ? [`the grid holds ${order.length} tile titles after load-more, expected 600`]
        : []),
      ...(!ascending(order)
        ? [`page 2 broke the title order at the seam: ${JSON.stringify(order.slice(298, 302))}`]
        : []),
      ...(dupCount(order)
        ? [`the walk showed ${dupCount(order)} tile(s) twice: ${JSON.stringify(repeats(order))} - the cursor did not carry the key the sort used`]
        : []),
      ...(!/showing 600 of 903/.test(s.pagingHint || '')
        ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}: an append may not drop a paid total`]
        : []),
    ]);
    // A new order is a different question, so the keys the grid was holding are not a
    // position in it: the read starts at page 1 (#90). 300 tiles on screen is the
    // measurement - a cursor carried across the change would have appended instead.
    s = await shot('flip the direction', PAGE.type('sort:title:desc'));
    s = await shot('Enter', PAGE.press('Enter'));
    order = await tileTitles();
    failures += record('a new order starts at page 1', s, [
      ...(order.length !== 300
        ? [`the grid holds ${order.length} tiles after the sort changed, expected page 1's 300`]
        : []),
      ...(!descending(order) ? [`the tiles are not Z to A: ${JSON.stringify(order.slice(0, 3))}`] : []),
      ...(!/903 matches/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
    ]);
    // The field list autocompletes like any other keyword, and this view does not offer
    // a field it would then refuse (D14: a media item has no pipeline stage).
    s = await shot('type sort:', PAGE.type('sort:'));
    failures += record('sort: autocompletes its fields', s, [
      ...(s.suggest.length < 8 ? [`only ${s.suggest.length} candidates for sort: ${JSON.stringify(s.suggest)}`] : []),
      ...(!s.suggest.some((x) => /sort:title/.test(x))
        ? [`no sort:title among ${JSON.stringify(s.suggest)}`]
        : []),
      ...(s.suggest.some((x) => /sort:status/.test(x))
        ? [`the media list offers sort:status, which this view refuses: ${JSON.stringify(s.suggest)}`]
        : []),
    ]);
    // An unknown field is an error naming the words, never a term that quietly does
    // nothing: a grid that stayed in the usual order would read as a sort that failed.
    s = await shot('type a field that does not exist', PAGE.type('sort:tile'));
    s = await shot('wait', null);
    failures += record('sort:tile is refused, not ignored', s, [
      ...(!s.error ? ['no inline error for an unknown sort field'] : []),
      ...(s.error && !/sort:title/.test(s.error)
        ? [`the error does not say what to type: ${JSON.stringify(s.error)}`]
        : []),
      ...(s.tiles.length !== 0
        ? [`the grid shows ${s.tiles.length} tiles under a query that does not parse`]
        : []),
    ]);
    // The other half of D14, measured rather than assumed: a media item has no pipeline
    // stage, so the field this view does not offer is refused when it is typed anyway. A
    // term that parsed and then ordered nothing would read as a sort that quietly did
    // nothing.
    s = await shot('type the games-only field', PAGE.type('sort:status'));
    s = await shot('wait', null);
    failures += record('sort:status is refused on the media grid', s, [
      ...(!s.error ? ['no inline error for a sort field this view does not have'] : []),
      ...(s.error && !/Games word/.test(s.error)
        ? [`the error does not say why the field is not here: ${JSON.stringify(s.error)}`]
        : []),
      ...(s.error && !/sort:title/.test(s.error)
        ? [`the error does not say what to type instead: ${JSON.stringify(s.error)}`]
        : []),
      ...(s.tiles.length !== 0
        ? [`the grid shows ${s.tiles.length} tiles under a query that does not parse`]
        : []),
    ]);
    s = await shot('clear the box', PAGE.type(''));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the box is empty again', s, [
      ...(s.tiles.length !== 300 ? [`the grid holds ${s.tiles.length} tiles, expected page 1's 300`] : []),
      ...(!/903 matches/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
    ]);

    // 12. provenance, now that the vault holds two kinds of local item: the image
    //     importer stores bytes into `media` and writes **no** `sources` row, while the
    //     video importer records a path as a `local` source. The two importers answer
    //     `source:` differently, and the box reports that difference instead of hiding
    //     it behind a rail that counted something else.
    s = await shot('type the site the importers write', PAGE.type('source:local'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('a site term, positively', s, [
      ...(!/900 matches/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 900 (only the video importer writes a sources row)`] : []),
      ...(s.tiles.length !== 300 ? [`grid shows ${s.tiles.length} tiles`] : []),
      ...(!s.paging.some((b) => b.label === 'Load more') ? ['no more rows offered, although the count line says 900'] : []),
      ...(!/showing 300 of 900/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}, expected "showing 300 of 900"`] : []),
    ]);
    s = await shot('type its negation', PAGE.type('-source:local'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the same term negated', s, [
      ...(!/\b3 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 3 (the disk-imported pictures carry no source row at all)`] : []),
      ...(s.tiles.length !== 3 ? [`grid shows ${s.tiles.length} tiles`] : []),
    ]);

    // 13. the state the *Measure my files* button exists for. The 900 video paths were
    //     imported after the pictures: their `media` rows and their `local` sources have
    //     never been read, so this vault genuinely has un-asked rows, and the query that
    //     asks about them has to say "nobody has looked" rather than answer zero. The
    //     control is no longer a disabled promise: stage S7 made it the job. Nothing is
    //     clicked here — the click happens in the games view (case 15), which is the
    //     other half of the claim: one job answers both grids.
    s = await shot('type a fact over un-read rows', PAGE.type('length>30s'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('rows nobody has read', s, [
      ...(!s.factsRow ? ['no facts card, although 900 rows in this vault have never been probed'] : []),
      ...(!/Not measured yet/.test(s.empty || '') ? [`the card says ${JSON.stringify(s.empty)}`] : []),
      ...(!/not measured yet/.test(s.count || '') ? [`the count line reads ${JSON.stringify(s.count)}, which claims a number for an unmeasured fact`] : []),
      ...(!s.factsButton ? ['the card has no control: a query the app cannot answer with a dead button is still un-answered'] : []),
      ...(s.factsButton && s.factsButton.disabled ? ['the button is disabled: the job exists now, so it is allowed to be clicked'] : []),
      ...(s.factsButton && !/measure my files/i.test(s.factsButton.label) ? [`the control is labelled ${JSON.stringify(s.factsButton && s.factsButton.label)}`] : []),
      ...(s.factsButton && !/range/i.test(s.factsButton.title) ? [`the control's title does not say what it reads: ${JSON.stringify(s.factsButton && s.factsButton.title)}`] : []),
    ]);

    // 14. the games view is asking the same un-answered question: the game importer
    //     wrote a `local` source row per folder and nobody has read them. Its card
    //     carries the same control, and this is the one that gets clicked.
    s = await shot('switch to games', PAGE.openGames);
    s = await shot('type a fact query here too', PAGE.type('size>100mb'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the games grid asks the same question', s, [
      ...(!s.factsRow ? ['no facts card in the games view, although the game importer wrote un-read rows'] : []),
      ...(!/Not measured yet/.test(s.empty || '') ? [`the games card says ${JSON.stringify(s.empty)}`] : []),
      ...(!s.factsButton || s.factsButton.disabled ? [`the games view still offers a dead button: ${JSON.stringify(s.factsButton)}`] : []),
      ...(!/not measured yet/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
      ...(s.suggest.length ? [`a comparison term was offered candidates: ${JSON.stringify(s.suggest)}`] : []),
      ...(s.noMatch ? [`a comparison term was answered as a word: ${JSON.stringify(s.noMatch)}`] : []),
    ]);

    // 14b. #95: the games box is the same component, so the same prefixes answer there. The
    //      games fixtures carry one word the probe wrote — `probe-tag` — on two of the three.
    s = await shot('type pro', PAGE.type('pro'));
    failures += record('the games box answers its own prefix', s, [
      ...(!s.suggest.some((x) => /^probe-tag/.test(x)) ? [`candidates ${JSON.stringify(s.suggest)} do not offer \`probe-tag\``] : []),
      ...(s.panel && !s.panel.hangsOffBox ? ['the panel does not hang off the bottom edge of the games box'] : []),
      ...(s.panel && s.panel.inChipRow ? ['the candidates are drawn inside the applied-chip row'] : []),
    ]);
    s = await shot('ArrowDown', PAGE.press('ArrowDown'));
    s = await shot('Enter takes the tag', PAGE.press('Enter'));
    failures += record('the games box completes and re-runs', s, [
      ...(s.boxValue !== 'probe-tag ' ? [`the box holds ${JSON.stringify(s.boxValue)}, expected "probe-tag "`] : []),
      ...(s.tiles.length !== 2 ? [`the grid shows ${s.tiles.length} tiles; two of the three games carry probe-tag`] : []),
    ]);
    // Back onto the fact query: the facts cases after this one need un-read `local` rows in
    // scope, and the facts card belongs to a query that **asks** an un-read fact — an empty
    // box has no fact to be un-read about, so clearing the box takes the card away. That is
    // what the first run of these cases mistook for a missing card.
    s = await shot('the fact query again', PAGE.type('size>100mb'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the facts card comes back with the fact query', s, [
      ...(!s.factsRow ? ['the facts card did not come back for `size>100mb`'] : []),
      ...(!s.factsButton || s.factsButton.disabled
        ? [`the facts card offers no live button: ${JSON.stringify(s.factsButton)}`]
        : []),
      ...(!/not measured yet/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
      ...(s.suggest.length ? [`a comparison term was offered candidates: ${JSON.stringify(s.suggest)}`] : []),
      ...(s.noMatch ? [`a comparison term was answered as a word: ${JSON.stringify(s.noMatch)}`] : []),
    ]);

    // 15. one click, one job. The strip has to show it running with its Stop control,
    //     the card has to change its sentence (a third one: "Measuring now."), it must
    //     not offer a second sweep while the first is running, and the answer has to
    //     reach the stack (#88). Sampled across the run, because those states only exist
    //     during it, or for twelve seconds after it. The sample reader watches this
    //     view's card; the media view's own running state is read afterwards (case 17),
    //     since both views share the activity subscription.
    const watch = await ev(PAGE.measureWatch());
    if (watch.err) throw new Error(watch.err);
    console.log(
      `facts job: ${watch.samples} samples, strip=${watch.stripLabel} (${watch.stripSamples} samples), ` +
        `stop=${watch.stopButton} card=${watch.cardSaidMeasuring} count=${watch.countSaidMeasuring} ` +
        `second offered=${watch.secondOffered} refused=${watch.secondRefused} extra button=${watch.secondButtonAfterRunning}`,
    );
    console.log(`facts job said: ${watch.report}`);
    console.log(`strip held: ${JSON.stringify(watch.stripRaw)}`);
    console.log(
      `facts_status before=${JSON.stringify(watch.statusBefore)} while=${JSON.stringify(watch.statusWhile)}; ` +
        `stack went ${JSON.stringify((watch.beforeToasts || '').slice(0, 60))} -> ${JSON.stringify((watch.reportRaw || '').slice(0, 200))}`,
    );
    failures += record('the click, and what the run showed', s, [
      ...(!watch.stripLabel ? ['the activity strip never showed a measuring row: the job ran faster than the activity poll, so the sweep is too small to be watched (the fixture must stay big enough to observe it)'] : []),
      ...(!watch.stopButton ? ['the running job had no Stop control: a job that cannot be stopped is not cancellable'] : []),
      ...(!watch.cardSaidMeasuring ? ['the card never said "Measuring now." — the un-measured sentence was reused for a running job'] : []),
      ...(!watch.countSaidMeasuring ? ['the count line kept claiming a number while the job was running'] : []),
      ...(watch.secondButtonAfterRunning ? ['*Measure my files* was still offered after the view knew a sweep was running'] : []),
      ...(watch.secondOffered && !watch.secondRefused ? ['a second *Measure my files* was clickable during the run and the backend did not answer it with the "already running" sentence: the guard is one-per-kind, and the user has to be told that'] : []),
      ...(!watch.report ? ['the stack never carried a finished line for the sweep, so its answer went nowhere'] : []),
    ]);
    await new Promise((r) => setTimeout(r, 1500));
    s = await shot('the stack and the grid after', null);
    failures += record('a finished job answers as a toast, not as a row', s, [
      ...(!s.toasts.length ? ['no toast after a job the operator started by hand: the answer went nowhere'] : []),
      ...(s.activity.length ? [`the strip still carries a finished row: ${JSON.stringify(s.activity)} — finished jobs are a toast now, not a lingering strip entry`] : []),
      ...(!s.toasts.some((t) => t.clickable) ? [`no toast offers its long reason: ${JSON.stringify(s.toasts)}`] : []),
      ...(s.modal ? ['a detail modal opened itself: long text appears when it is asked for'] : []),
    ]);

    // 16. the long reason is one click away and nowhere else (#88): the modal holds it,
    //     and closing the modal leaves nothing behind — no strip, no file, no log.
    const toastHit = await ev(PAGE.clickToastWithDetail());
    if (toastHit.err) throw new Error(`the finished job's toast: ${toastHit.err}`);
    s = await shot('the details modal', null);
    failures += record('a toast opens its detail', s, [
      ...(!s.modal ? [`clicking ${JSON.stringify(toastHit.label)} opened nothing`] : []),
      ...(s.modal && !s.modal.lines.length ? ['the modal has no detail lines: the long reason went nowhere'] : []),
      ...(s.modal && !/extension tags|on disk|no container/.test(s.modal.lines.join(' ')) ? [`the sweep's own numbers are not in the detail: ${JSON.stringify(s.modal.lines)}`] : []),
      ...(s.modal && s.modal.title !== toastHit.label ? [`the modal is titled ${JSON.stringify(s.modal.title)}, expected the toast's own line ${JSON.stringify(toastHit.label)}`] : []),
      ...(s.modal && (s.modal.actions.length !== 1 || !/close/i.test(s.modal.actions[0] || ''))
        ? [`the detail modal offers ${JSON.stringify(s.modal.actions)}: #88's kick-back says one action whose label is the action — *Dismiss* and *Close* were two buttons and nothing said how they differed`]
        : []),
      ...(s.toasts.some((t) => t.label === toastHit.label) ? ['the toast is drawn twice: once in the stack and once as its own modal'] : []),
    ]);
    s = await shot('dismiss the modal', PAGE.clickWhere('.toast-modal .modal-actions button', 'Close'));
    failures += record('the detail closes, and nothing is left behind', s, [
      ...(s.modal ? ['the modal is still open after Close'] : []),
    ]);

    // 17. back to the media grid: the apology is gone. The query the media view had
    //     committed before the job, re-read now that the sweep started in the **other**
    //     view, is an honest zero — every row was asked, and the ones that could not
    //     answer say so in their own note. The stack is shared across the views, so the
    //     sweep's answer is on screen here too; it is not asserted here because whether
    //     it is still on screen depends on how long this run took, and a case that
    //     depends on wall-clock timing is a case that fails on a slow machine.
    s = await shot('back to media', PAGE.open);
    s = await shot('type the same fact again', PAGE.type('length>30s'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('measured, so the zero is an answer', s, [
      ...(s.factsRow ? ['the facts card is still there after the measurement: this view did not re-read its query'] : []),
      ...(!/Nothing matches/.test(s.empty || '') ? [`the empty state says ${JSON.stringify(s.empty)}`] : []),
      ...(!/\b0 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected the measured 0`] : []),
      ...(s.activity.length ? [`the strip still shows a running job: ${JSON.stringify(s.activity)}`] : []),
    ]);
    // The same sweep covers the games grid, and its three rows are the honest exception
    // to `ext:`: a game folder is a **folder**, so the disk pass had no file name to take
    // an extension from and the importer wrote it none. `ext:` self-negates, so the
    // negation matches nothing there too — the same "nobody measured it" honesty as a NULL
    // size (DEVELOPMENT invariant 39). The point of this case is that the apology card is
    // **gone** (the rows were probed) while the answer stays an honest zero.
    s = await shot('the folders on the games grid', PAGE.openGames);
    s = await shot('type the negation there', PAGE.type('-ext:gif'));
    s = await shot('Enter', PAGE.press('Enter'));
    console.log(`games -ext:gif: ${JSON.stringify(s.count)} over ${s.tiles.length} tiles (the game folders are folders, so they carry no extension tag)`);
    failures += record('a folder is not a file, so it carries no extension', s, [
      ...(s.factsRow ? ['the facts card is still up in the games view after the sweep: this view did not re-read its query'] : []),
      ...(!/\b0 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}: the three game folders should answer neither polarity of \`ext:\``] : []),
      ...(s.tiles.length !== 0 ? [`grid shows ${s.tiles.length} tiles`] : []),
    ]);
    s = await shot('back to media', PAGE.open);

    // 17. the bytes are known now, and so is what each file calls itself. 900 stub
    //     videos of four bytes each: `size<10` answers them, because the disk pass
    //     stated their size; `ext:` answers all 903 items because the writers recorded
    //     the name each file carries; and the negation of an extension asks a real
    //     question over tagged items instead of matching nothing by accident.
    s = await shot('type size<10', PAGE.type('size<10'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('sizes the disk pass read', s, [
      ...(!/900 matches/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 900 (the four-byte stubs)`] : []),
      ...(s.tiles.length !== 300 ? [`grid shows ${s.tiles.length} tiles on the first page of 900`] : []),
      ...(s.factsRow ? ['the facts card reappeared for a fact this vault has answered'] : []),
    ]);
    s = await shot('type ext:gif', PAGE.type('ext:gif'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('an extension nothing here is called', s, [
      ...(!/\b0 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 0`] : []),
      ...(s.factsRow ? ['`ext:` claimed the vault had never been asked, although the writers record the name'] : []),
    ]);
    s = await shot('type its negation', PAGE.type('-ext:gif'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the same extension negated', s, [
      ...(!/903 matches/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 903 (every item is tagged with a name that is not gif)`] : []),
    ]);

    // 17b. one action, one answer — measured on a run this view answers itself (#88).
    //      Two tiles selected by hand, *Re-fetch* pressed, and the view waits for the
    //      command, so it prints the run's answer and claims the job; the strip has to stay
    //      quiet about that job while still answering one it did not start. The claim rule
    //      is otherwise only pinned for the bulk store, in the other probe. What this
    //      cannot see: the kinds behind a native file dialog (+ Images, + Video,
    //      + Bookmarks, + Game) and the ones that reach the network (update check, match
    //      search) — those stay **not measured**, and DEVELOPMENT rule 24 says so.
    const refetch = await ev(PAGE.refetchWatch());
    if (refetch.err) throw new Error(`the re-fetch run: ${refetch.err}`);
    console.log(
      `re-fetch run: hint ${JSON.stringify(refetch.hint)}, stack added ${JSON.stringify(refetch.added)}, ` +
        `strip during the run ${JSON.stringify(refetch.stripLabels)} stop=${refetch.sawStop}`,
    );
    s = await shot('after the re-fetch', null);
    failures += record('a claimed run answers once, in the stack', s, [
      ...(!refetch.added.length ? ['the re-fetch run left nothing in the stack: its answer went nowhere'] : []),
      ...(!refetch.added.some((x) => /re-fetched/i.test(x)) ? [`the new line is not the run's own answer: ${JSON.stringify(refetch.added)}`] : []),
      ...(refetch.added.some((x) => /^re-fetching: (done|stopped)$/i.test(x)) ? [`the strip answered the same job as well: ${JSON.stringify(refetch.added)}`] : []),
      ...(refetch.added.length > 1 ? [`more than one answer for one action: ${JSON.stringify(refetch.added)}`] : []),
      ...(s.activity.length ? [`the strip still carries a finished row: ${JSON.stringify(s.activity)}`] : []),
    ]);

    // 17c. #90, the case the unit tests cannot fake: an order over a fact **every** row is
    //      missing. `sort:length` here is 903 rows tied - three pictures have no
    //      duration, and the 900 stub files hold no container the sweep could read - so
    //      the cursor's only key is null on every page and the id tie-break is what makes
    //      the walk move. It also has to stop apologising: the sweep read every row, so
    //      a tied order is an answer, not "not measured yet" (invariant 27 cuts both ways).
    s = await shot('type sort:length', PAGE.type('sort:length'));
    s = await shot('Enter', PAGE.press('Enter'));
    order = await tileTitles();
    failures += record('an order over a fact nobody measured', s, [
      ...(s.factsRow ? [`the facts card is up although the sweep read every row: ${JSON.stringify(s.empty)}`] : []),
      ...(!/903 matches/.test(s.count || '')
        ? [`count line ${JSON.stringify(s.count)}; an order still selects everything`]
        : []),
      ...(order.length !== 300 ? [`page 1 rendered ${order.length} tiles`] : []),
      ...(dupCount(order)
        ? [`a tied order repeated ${dupCount(order)} tiles on page 1: ${JSON.stringify(repeats(order))}`]
        : []),
    ]);
    s = await shot('load more over a tied order', PAGE.clickWhere('.query-paging button', 'Load more'));
    order = await tileTitles();
    failures += record('a tied order still pages by its keys', s, [
      ...(order.length !== 600
        ? [`the grid holds ${order.length} tiles after load-more, expected 600`]
        : []),
      ...(dupCount(order)
        ? [`the tied walk repeated ${dupCount(order)} tiles: ${JSON.stringify(repeats(order))} - a null key is not a position to resume after`]
        : []),
      ...(!/showing 600 of 903/.test(s.pagingHint || '')
        ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}`]
        : []),
    ]);
    s = await shot('clear the box', PAGE.type(''));
    s = await shot('Enter', PAGE.press('Enter'));

    // 18. *Possible dupes* still opens, and the Vault section still names this vault
    s = await shot('open possible dupes', PAGE.clickWhere('.sidebar .nav-item', 'Possible dupes'));
    failures += record('the dupes panel', s, [
      ...(!/possible duplicates/i.test(s.panelTitle || '') ? [`the panel title is ${JSON.stringify(s.panelTitle)}`] : []),
      ...(!/no duplicates found/i.test(s.empty || '') ? [`the pairs panel says ${JSON.stringify(s.empty)}`] : []),
      ...(!s.vaultLine || !s.vaultLine.includes(VAULT) ? [`the Vault section does not name the throwaway vault: ${JSON.stringify(s.vaultLine)}`] : []),
    ]);

    // 19. the games grid (stage S6). Same session, same throwaway vault: three game
    //     folders through the app's own game importer, moved onto three different
    //     pipeline stages, two of them tagged. The sidebar rails are gone from this view
    //     as well, so `status:` has to answer the pipeline question, the count line has
    //     to match the tiles under it, and the two #40 queues that were badges have to be
    //     terms. This is the live half of plan §7's S6 line: the unit pins cannot see
    //     that the view renders the number it was handed. (Those three folders were
    //     imported further up, next to the paging fixtures, so the facts cases could take
    //     one sweep from this grid; nothing about them is different here.)
    s = await shot('open the games tab', PAGE.openGames);
    failures += record('the games grid opens on the whole library', s, [
      ...(s.tiles.length !== 3 ? [`the games grid shows ${s.tiles.length} tiles, expected the 3 imported folders`] : []),
      ...(!/\b3 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 3 matches`] : []),
      ...(!/3 in the library/.test(s.count || '') ? [`the total half of the count line reads ${JSON.stringify(s.count)}, expected 3 in the library`] : []),
      ...(s.chipTerms.length ? [`chips ${JSON.stringify(s.chipTerms)} over an empty query`] : []),
      ...(s.presetMarkup ? [`${s.presetMarkup} preset control(s) are still in the DOM`] : []),
      ...(!s.paging.some((b) => b.label === 'That is all of it' && b.disabled) ? [`no exhausted-result control on a cursor-paged grid: ${JSON.stringify(s.paging)}`] : []),
      ...(s.paging.some((b) => /page \d|next|prev/i.test(b.label)) ? ['a page-number control on a keyset-paged grid'] : []),
      ...(!/showing 3 of 3/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}, expected showing 3 of 3`] : []),
      ...(!s.layout || !s.layout.queryInSidebar ? ['the games view does not own its query in the sidebar'] : []),
      ...(s.sidebar.join('|') !== 'Query|Queues|Match|Vault'
        ? [`the games sidebar is not the four sections it should be: ${JSON.stringify(s.sidebar)}`]
        : []),
    ]);

    // 20. `status:` is a term like any other: it selects rows, the count beside it is
    //     the number of rows it selects, and it shows up as a chip like any other.
    s = await shot('type the stage term', PAGE.type('status:wishlist'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('status: selects the stage and the count follows it', s, [
      ...(s.boxValue !== 'status:wishlist' ? [`the box holds ${JSON.stringify(s.boxValue)}`] : []),
      ...(s.tiles.length !== 1 ? [`the grid shows ${s.tiles.length} tiles for status:wishlist, expected the one game on that stage`] : []),
      ...(!/\b1 match\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}, expected 1 match`] : []),
      ...(s.chipTerms.join(' ') !== 'status:wishlist' ? [`chips are ${JSON.stringify(s.chipTerms)}`] : []),
      ...(s.factsRow ? ['a stage term claimed "not measured yet"'] : []),
    ]);

    // 21. two stages ANDed really is impossible — `items.status` is one column — so the
    //      "cannot both be true" hint stays on this view even though the media view
    //      dropped its copy of the check (its old subject, `ext:`, became multi-valued in
    //      stage S7, see media case 4).
    s = await shot('type two stages', PAGE.type('status:played status:wishlist'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('two stages ANDed is named, not rendered as a search', s, [
      ...(!s.conflict ? ['nothing said the two stages cannot both be true'] : []),
      ...(s.conflict && !/one status value per item/.test(s.conflict) ? [`the hint does not explain why: ${JSON.stringify(s.conflict)}`] : []),
      ...(!/cannot match/.test(s.empty || '') ? [`the empty state says ${JSON.stringify(s.empty)} instead of naming the conflict`] : []),
      ...(s.tiles.length !== 0 ? [`the grid shows ${s.tiles.length} tiles for an impossible query`] : []),
    ]);

    // 22. a stage the vault holds nothing on: an honest zero, and an empty state that
    //     says nothing matches instead of borrowing the unmeasured-facts wording.
    s = await shot('type a stage nobody is on', PAGE.type('status:tracking'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('a stage with nothing on it', s, [
      ...(!/\b0 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
      ...(!/Nothing matches/.test(s.empty || '') ? [`the empty state says ${JSON.stringify(s.empty)}`] : []),
      ...(s.factsRow ? ['an unmeasured-facts row for a term that only needs a column'] : []),
    ]);

    // 22b. #90 on this grid: `status:` is a Games word (D14), so `sort:status` is offered
    //      and taken here — the media view refuses the same term, which is its own case
    //      above. Three fixtures sit on three stages, so this order has three right
    //      answers, in the alphabet's order: downloaded, played, wishlist.
    s = await shot('type the order term', PAGE.type('sort:status'));
    s = await shot('Enter', PAGE.press('Enter'));
    order = await tileTitles();
    failures += record('the games grid orders by pipeline stage', s, [
      ...(s.chipTerms.join(' ') !== 'sort:status' ? [`the chip row says ${JSON.stringify(s.chipTerms)}`] : []),
      ...(!/\b3 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}; an order must not narrow the result`] : []),
      ...(order.join(' ') !== 'Gamma Game Beta Game Alpha Game'
        ? [`the tiles are not in stage order: ${JSON.stringify(order)}`]
        : []),
      ...(dupCount(order) ? [`a stage order repeated a tile: ${JSON.stringify(repeats(order))}`] : []),
    ]);
    s = await shot('clear the box', PAGE.type(''));
    s = await shot('Enter', PAGE.press('Enter'));

    // 23. the five stages as autocomplete rows, each wearing the count that term
    //     answers on top of the query already typed (plan §5). An empty stage is still
    //     offered, as 0: a stage holding nothing is a zero, not a missing word.
    s = await shot('type the keyword alone', PAGE.type('status:'));
    failures += record('the five stages, with their counts', s, [
      ...(s.suggest.filter((x) => /^status:/.test(x)).length !== 5
        ? [`status: offers ${JSON.stringify(s.suggest)}, expected the five stages`] : []),
      ...(!s.suggest.some((x) => /^status:wishlist 1$/.test(x)) ? [`rows ${JSON.stringify(s.suggest)}: wishlist should wear 1`] : []),
      ...(!s.suggest.some((x) => /^status:tracking 0$/.test(x)) ? [`rows ${JSON.stringify(s.suggest)}: an empty stage should still be offered, as 0`] : []),
    ]);

    // 25. the queue that used to be a preset here, too: *no tags* is typed as
    //     `-has:tags`, and it counts like any other term in the box.
    s = await shot('clear first', PAGE.type(''));
    s = await shot('type the old queue', PAGE.type('-has:tags'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the queue that used to be a preset, on the games grid', s, [
      ...(s.boxValue !== '-has:tags' ? [`the box holds ${JSON.stringify(s.boxValue)}, expected -has:tags`] : []),
      ...(s.tiles.length !== 1 ? [`the grid shows ${s.tiles.length} tiles, expected the one untagged game`] : []),
      ...(!/\b1 match\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
    ]);

    // 25. a stage composes with a tag, and taking the stage chip off changes the grid
    //     because the box changed — there is no second filter state left to disagree.
    s = await shot('type a bare word', PAGE.type('probe-tag'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('a bare word is a tag on this view too', s, [
      ...(s.tiles.length !== 2 ? [`the grid shows ${s.tiles.length} tiles for probe-tag, expected the 2 tagged games`] : []),
      ...(!/\b2 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
    ]);
    s = await shot('add a stage to it', PAGE.type('status:played probe-tag'));
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('a stage and a tag together', s, [
      ...(s.tiles.length !== 1 ? [`the grid shows ${s.tiles.length} tiles, expected the one played and tagged game`] : []),
      ...(!/\b1 match\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
      ...(s.chipTerms.join(' ') !== 'status:played probe-tag' ? [`chips are ${JSON.stringify(s.chipTerms)}`] : []),
    ]);
    s = await shot('click the stage chip off', PAGE.clickWhere('.query-chips .chip', 'status:played'));
    failures += record('a chip click edits the box, not a parallel state', s, [
      ...(s.boxValue !== 'probe-tag' ? [`the box holds ${JSON.stringify(s.boxValue)} after the stage chip was removed`] : []),
      ...(s.tiles.length !== 2 ? [`the grid shows ${s.tiles.length} tiles, expected both tagged games`] : []),
      ...(!/\(press Enter for the total\)/.test(s.pagingHint || '') ? [`a query change kept a total it is no longer allowed to keep: ${JSON.stringify(s.pagingHint)}`] : []),
      ...(!/^… matches/.test(s.count || '') ? [`the uncommitted query reads ${JSON.stringify(s.count)}, which showed a number it did not pay for`] : []),
    ]);
    s = await shot('Enter', PAGE.press('Enter'));
    failures += record('the query the chip left behind, committed', s, [
      ...(!/\b2 matches\b/.test(s.count || '') ? [`count line ${JSON.stringify(s.count)}`] : []),
      ...(s.tiles.length !== 2 ? [`the grid shows ${s.tiles.length} tiles`] : []),
      ...(!/showing 2 of 2/.test(s.pagingHint || '') ? [`the loaded count reads ${JSON.stringify(s.pagingHint)}`] : []),
    ]);

    // 26. what the rails were *for* stays reachable: the panels below the grid are not
    //     the grid's filter, and the Vault section still names this vault.
    s = await shot('open possible dupes', PAGE.clickWhere('.sidebar .nav-item', 'Possible dupes'));
    failures += record('the games sidebar kept its own panels', s, [
      ...(!/possible duplicates/i.test(s.panelTitle || '') ? [`the panel title is ${JSON.stringify(s.panelTitle)}`] : []),
      ...(!/no duplicates found/i.test(s.empty || '') ? [`the pairs panel says ${JSON.stringify(s.empty)}`] : []),
      ...(!s.vaultLine || !s.vaultLine.includes(VAULT) ? [`the Vault section does not name the throwaway vault: ${JSON.stringify(s.vaultLine)}`] : []),
    ]);

    const report = reportOutcome(seen);
    const verdict = failures ? `${failures} case(s) broken` : 'all cases OK';
    console.log(`\nVERDICT: ${verdict}; evidence: ${report}`);
    process.exitCode = failures
      ? 1
      : report === 'ok' || report === 'ok-eol-normalised' || report === 'written'
        ? 0
        : 2;
  } finally {
    // the console mangles non-ASCII (the codepage), so the exact strings the app
    // printed go to a UTF-8 log as well
    try {
      fs.writeFileSync(path.join(REPO, 'tools/filter-ui-probe.log'), JSON.stringify(seen, null, 2), 'utf8');
      console.log(`raw snapshots: tools\\filter-ui-probe.log`);
    } catch (e) {
      console.log(`could not write the snapshot log: ${e.message}`);
    }
    try {
      if (ws) ws.close();
    } catch {
      /* gone */
    }
    try {
      execSync('taskkill /IM GoonFlow.exe /F /T', { stdio: 'ignore' });
    } catch {
      /* gone */
    }
    if (!process.argv.includes('--keep')) {
      for (const f of ['flow.cfg', 'chrome.cfg']) {
        try {
          fs.rmSync(path.join(SCRATCH, f), { force: true });
        } catch {
          /* nothing there */
        }
      }
    }
  }
}

main().catch((e) => {
  // Two different failures, two different codes. A guard refusal (a foreign GoonFlow, or a
  // process list this probe could not read) means **nothing was measured**, so it exits
  // `probe-guard`'s shared `EXIT_NOT_MEASURED` (4) — the house vocabulary of
  // `tools\check-report.ps1` (#80: 0 passed, 1 failed, 4 not measured) that
  // `verify-artifact.ps1` reads as NOT MEASURED — instead of the 3 below, which would read
  // as "this probe is broken". Both probes now agree on 4 for one event.
  if (e && e.code === 'EFOREIGN') {
    console.log(e.message);
    console.log(`not measured: the probe refused before it started (exit ${EXIT_NOT_MEASURED})`);
    process.exitCode = EXIT_NOT_MEASURED;
    return;
  }
  console.log('probe error:', e.message);
  process.exitCode = 3;
});
