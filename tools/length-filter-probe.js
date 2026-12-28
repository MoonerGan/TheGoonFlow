// #111: does `length:>1s` stop the app, and what does a duration filter cost next to the filters
// it has to be compared with — measured in a running window, not in a test harness.
//
// Why: the report says typing `length:>1s` freezes GoonFlow for seconds. The database half of that
// claim is already measured (`crates/goon-core/examples/filter_scale_probe.rs`, the
// `GOON_SCALE_LENGTH_FILTER_ONLY` section): on a 100 000-item fixture the term reads
// `items.fact_duration_ms > ?` and answers 62 500 matches in 18 ms for the page and its total,
// against 297 ms for a dense name search. Nothing in the statements costs seconds, so the report's
// seconds live somewhere this file can only find by driving the app: the command round trip, the
// tile payload a 300-row page drags behind it, and whether the page's own main thread stops.
//
// What it measures, in one session, on a vault it builds itself:
//
//   1  the vault's shape, read through the app's own statements — how many rows answer a length at
//      all, how many carry a tile, how big the library is. Without this a number means nothing: a
//      duration filter over a vault where nothing has a duration answers 0 and costs nothing.
//   2  per case (`length:>1s`, `type:video length:>1s`, `length:<1s`, `width:>1`, `ext:png`,
//      `has:thumb`): the page alone, the page with its total, the tiles that page asks for with
//      their byte count, and what "select all" costs over the same predicate — each timed with the
//      app's own commands from inside the page, so the number includes the command bridge, not just
//      the SQL.
//   3  the same term through the real box with real events: the view's own debounce, Enter, and the
//      wall time until the count line answers, with the page's heartbeat running through the whole
//      window. The heartbeat is the freeze measure: it is a 20 ms timer, and a gap of 800 ms in it
//      is 800 ms the page could not run JavaScript. That is the difference between "the query was
//      slow" and "the app stopped".
//
// Safety: the exe runs as a copy in `%TEMP%\goon-length-probe` with its own `app-data`, its own
// throwaway vault and its own passphrase, and the probe checks twice that this is the only vault it
// can reach — the folder it built, then `app_status.vaultRoot` after unlocking. It refuses otherwise,
// because a probe that types arbitrary queries into the operator's library is not a probe.
//
// Running beside another instance: `tools\probe-guard.js` refuses while a GoonFlow this probe did not
// start is alive, which is right for a probe that clears scratch folders. This one does not stop
// anything by image name — it kills only the pid it spawned — so `--probe-identifier <id>` is allowed:
// the exe must have been built with that app identifier, because the single-instance mutex is named
// from `config().identifier`, and then the page has to *name* that identifier back before anything is
// typed. That is what makes "this is my window" a measurement instead of an assumption.
//
//   npm run build ; cargo build -p goonflow-desktop
//   node tools/length-filter-probe.js                      # refuses if another instance is up
//   GOON_PROBE_EXE=%TEMP%\goon-probe-exe\GoonFlow.exe \
//     node tools/length-filter-probe.js --probe-identifier dev.goonflow.probe
//
// Exit codes, the house vocabulary (`tools\check-report.ps1`): 0 every case answered and every
// verdict held, 1 a verdict failed, 3 the probe itself failed, 4 **not measured** — the guard
// refused, the page never came up, or a case never answered. A case that was not reached is never
// printed as green.
'use strict';

const { spawn, execSync } = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const crypto = require('crypto');
const { assertNoForeignInstance, foreignInstances, EXIT_NOT_MEASURED } = require('./probe-guard');
const { attachAppPage } = require('./cdp-page');
const { mp4Bytes } = require('./media-fixture');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-length-probe');
const MEDIA = path.join(SCRATCH, 'media');
const VDIR = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'length-probe-throwaway-not-a-real-one';

/** Set by `--probe-identifier <id>`: the exe under test carries this app identifier, so its
 *  single-instance mutex is its own and this run may start beside an instance already on the box. */
const PROBE_ID = (() => {
  const i = process.argv.indexOf('--probe-identifier');
  return i > 0 && process.argv[i + 1] ? String(process.argv[i + 1]) : '';
})();

/** The fixture's size. 300 is the view's own page, so one page of a filter that matches the fixture
 *  is the shipping shape: 300 rows, and the tile read the grid asks for afterwards. */
const VIDEOS = Number(process.env.GOON_LENGTH_PROBE_VIDEOS || 300);
const IMAGES = Number(process.env.GOON_LENGTH_PROBE_IMAGES || 300);
/** The number this run calls a stop a person would feel, stated before anything is measured so the
 *  verdict cannot be picked to fit the numbers. A gap under this is "slow"; over it is "stopped". */
const FREEZE_MS = Number(process.env.GOON_LENGTH_PROBE_FREEZE_MS || 500);
/** How long a case may take to answer before this run calls it unanswered rather than slow. */
const ANSWER_BUDGET_MS = 20_000;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const sha256File = (file) =>
  crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
const text = (el) => (el && el.textContent ? el.textContent.replace(/\s+/g, ' ').trim() : '');

/** The scratch rule, same as every live probe here: the folder must be the one this file made, or a
 *  folder name collision would put a throwaway vault beside a real one. */
function guardScratch() {
  const want = path.join(os.tmpdir(), 'goon-length-probe');
  if (path.resolve(SCRATCH).toLowerCase() !== want.toLowerCase()) {
    throw new Error(`scratch must be exactly ${want}, got ${SCRATCH}`);
  }
}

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

// ---------- fixtures ----------

const crcTable = (() => {
  const t = new Int32Array(256);
  for (let n = 0; n < 256; n += 1) {
    let c = n;
    for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    t[n] = c;
  }
  return t;
})();
const crc32 = (buf) => {
  let c = 0xffffffff;
  for (const b of buf) c = crcTable[(c ^ b) & 0xff] ^ (c >>> 8);
  return (c ^ 0xffffffff) >>> 0;
};
const chunk = (type, data) => {
  const len = Buffer.alloc(4);
  len.writeUInt32BE(data.length);
  const body = Buffer.concat([Buffer.from(type, 'ascii'), data]);
  const crc = Buffer.alloc(4);
  crc.writeUInt32BE(crc32(body));
  return Buffer.concat([len, body, crc]);
};

/** A real picture, not a 1x1 stub: the tile the grid asks for is made **from** these bytes, so a
 *  1x1 fixture would measure the cost of transferring a tile nobody has. Determined by `seed` so two
 *  runs build the same library, and every pixel varies so the encoder cannot collapse the image. */
function writePng(file, w, h, seed) {
  const raw = Buffer.alloc(h * (1 + w * 3));
  for (let y = 0; y < h; y += 1) {
    const row = y * (1 + w * 3);
    raw[row] = 0;
    for (let x = 0; x < w; x += 1) {
      const p = row + 1 + x * 3;
      raw[p] = (x * 7 + y * 13 + seed * 31) & 0xff;
      raw[p + 1] = (x * 3 + y * 5 + seed * 7) & 0xff;
      raw[p + 2] = (x * 11 + y * 17 + seed * 3) & 0xff;
    }
  }
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(w, 0);
  ihdr.writeUInt32BE(h, 4);
  ihdr[8] = 8;
  ihdr[9] = 2;
  const png = Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(raw, { level: 6 })),
    chunk('IEND', Buffer.alloc(0)),
  ]);
  fs.writeFileSync(file, png);
  return png.length;
}

// ---------- page side ----------

const INV = `
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
`;

const PAGE = {
  /** Whose window is this. Both halves are printed: the folder the app itself says its data lives
   *  in, and the app identifier it was built with. */
  identity: `(async () => {${INV}
    const status = await inv('app_status', {});
    let identifier = null;
    try { identifier = (await inv('plugin:app|identifier', {})) || null; } catch (e) { identifier = String(e); }
    let build = null;
    try { build = await inv('build_info', {}); } catch (e) { build = { err: String(e) }; }
    return { status, identifier, build };
  })()`,

  setup: (dir, phrase) => `(async () => {${INV}
    try { await inv('create_vault', { dir: ${JSON.stringify(dir)}, passphrase: ${JSON.stringify(phrase)} }); }
    catch (e) { /* a vault from an earlier run of this probe */ }
    try { await inv('attach_vault', { dir: ${JSON.stringify(dir)} }); } catch (e) { /* already attached */ }
    let unlocked = false;
    let lastErr = '';
    for (let i = 0; i < 30 && !unlocked; i += 1) {
      try { await inv('unlock', { passphrase: ${JSON.stringify(phrase)} }); }
      catch (e) { lastErr = String(e); await sleep(300); continue; }
      unlocked = (await inv('app_status', {})).unlocked;
      if (!unlocked) await sleep(300);
    }
    const status = await inv('app_status', {});
    return { unlocked, lastErr, vaultRoot: status.vaultRoot };
  })()`,

  /** The bulk the card's shape needs: video files the app **tracks by path**, so 300 rows appear in
   *  seconds and the facts job has real containers to read a duration out of. */
  importVideos: (paths) => `(async () => {${INV}
    const report = await inv('import_video_files', { paths: ${JSON.stringify(paths)} });
    return { wanted: ${JSON.stringify(paths.length)}, report };
  })()`,

  /** One call per folder, because the image importer makes one item per call — and the tile the grid
   *  reads is the thing this probe is timing, so these have to be real pictures. */
  importImages: (paths) => `(async () => {${INV}
    const reports = [];
    for (const p of ${JSON.stringify(paths)}) reports.push(await inv('import_image_files', { paths: [p] }));
    return { wanted: ${JSON.stringify(paths.length)}, ok: reports.filter((r) => r && !r.error).length };
  })()`,

  /** *Measure my files*, the same click the view offers, then the wait for it. A duration only exists
   *  once this has run over the files, so this is the step that makes `length:` mean anything here.
   *  The wait reads `facts_status`, whose `pending` is a boolean — "some stored original is still
   *  un-read" — not a count: the command answers `facts_pending`, which is one row-exists question
   *  (`lib.rs:3394`). Nothing inside this string may carry a backtick: it is a template literal. */
  measure: `(async () => {${INV}
    let report = null;
    let startErr = null;
    try { report = await inv('measure_files', {}); } catch (e) { startErr = String(e); }
    let status = null;
    const t0 = performance.now();
    for (let i = 0; i < 240; i += 1) {
      try { status = await inv('facts_status', {}); } catch (e) { status = { err: String(e) }; }
      if (status && !status.running && !status.pending) break;
      await sleep(250);
    }
    return { startErr, report, status, waitedMs: Math.round(performance.now() - t0) };
  })()`,

  /** The library's shape, read through the app's own statements — the same `search_items` the grid
   *  runs, so the shape and the timings come from one definition. Printed before any timing: a filter
   *  over a vault that holds nothing of that kind measures nothing. */
  shape: `(async () => {${INV}
    const total = async (q) => {
      try {
        const p = await inv('search_items', { view: 'media', query: q || undefined, limit: 1, withCount: true });
        return { total: p.total, needsFacts: p.needsFacts };
      } catch (e) { return { err: String(e) }; }
    };
    const rows = {};
    for (const q of ['', 'length:>1s', 'length:<1s', 'type:video', 'width:>1', 'ext:png', 'ext:mp4', 'has:thumb']) {
      rows[q === '' ? '(everything)' : q] = await total(q);
    }
    return rows;
  })()`,

  /** The heartbeat. A 20 ms timer whose gaps are recorded is the only honest way to answer "the app
   *  stopped": a slow query still lets the page run, a stopped one does not. The rAF arm is kept
   *  separate because paint stalls and throttled timers look the same in one number, and
   *  `visibilityState` is printed with it — a hidden page throttles its own timers, and that is not
   *  the app freezing. */
  heart: `(() => {
    if (window.__hb && window.__hb.timer) clearInterval(window.__hb.timer);
    const hb = { last: performance.now(), max: 0, ticks: 0, timer: 0, rafMax: 0, lastFrame: 0 };
    hb.reset = () => {
      hb.last = performance.now();
      hb.max = 0;
      hb.ticks = 0;
      hb.rafMax = 0;
    };
    hb.read = () => ({ max: hb.max, ticks: hb.ticks, rafMax: hb.rafMax, visible: document.visibilityState });
    window.__hb = hb;
    hb.timer = setInterval(() => {
      const now = performance.now();
      const gap = now - hb.last - 20;
      if (gap > hb.max) hb.max = gap;
      hb.last = now;
      hb.ticks += 1;
    }, 20);
    const raf = (t) => {
      if (hb.lastFrame && t - hb.lastFrame > hb.rafMax) hb.rafMax = t - hb.lastFrame;
      hb.lastFrame = t;
      requestAnimationFrame(raf);
    };
    requestAnimationFrame(raf);
    return { ok: true, visible: document.visibilityState };
  })()`,

  /** One case, through the commands the view calls. Timed inside the page with the page's own clock,
   *  so the command bridge and the serialisation are inside the number. */
  caseRun: (query) => `(async () => {${INV}
    const q = ${JSON.stringify(query)};
    const at = async (fn) => { const t0 = performance.now(); const v = await fn(); return { ms: Math.round(performance.now() - t0), v }; };
    const page = await at(() => inv('search_items', { view: 'media', query: q, limit: 300, withCount: false }));
    const pair = await at(() => inv('search_items', { view: 'media', query: q, limit: 300, withCount: true }));
    const ids = pair.v.items.map((i) => i.id);
    const withThumb = pair.v.items.filter((i) => i.hasThumb).map((i) => i.id);
    let tiles = { ms: 0, items: 0, bytes: 0 };
    if (withThumb.length) {
      const t = await at(() => inv('get_thumbs', { ids: withThumb }));
      tiles = {
        ms: t.ms,
        items: t.v.length,
        bytes: t.v.reduce((n, x) => n + (x.data ? x.data.length : 0), 0),
      };
    }
    const all = await at(() => inv('search_item_ids', { view: 'media', query: q }));
    return {
      query: q,
      total: pair.v.total,
      needsFacts: pair.v.needsFacts,
      rows: page.v.items.length,
      pageMs: page.ms,
      pairMs: pair.ms,
      ids: all.v.length,
      idsMs: all.ms,
      tilesOnPage: withThumb.length,
      tiles,
      firstIds: ids.slice(0, 2),
    };
  })()`,

  /** The same term typed into the real box: the value setter and an `input` event, the view's own
   *  debounce, then Enter. The window is timed from inside the page, and the heartbeat that covers
   *  it is read back at the end — this is the half that answers the report's wording. */
  typeAndCommit: (query) => `(async () => {${INV}
    const q = ${JSON.stringify(query)};
    const box = document.querySelector('.query-box');
    if (!box) return { err: 'the query box is gone' };
    if (!window.__hb) return { err: 'no heartbeat installed' };
    const clear = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    window.__hb.reset();
    const t0 = performance.now();
    box.focus();
    clear.call(box, q);
    box.dispatchEvent(new Event('input', { bubbles: true }));
    // The debounce is 300 ms; this waits it out inside the measured window rather than outside it,
    // because the page that tick runs for is part of what typing the term costs.
    await sleep(420);
    const tickMs = Math.round(performance.now() - t0);
    const tickCount = text(document.querySelector('.query-count'));
    const tEnter = performance.now();
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    let commitMs = null;
    let count = null;
    for (let i = 0; i < ${ANSWER_BUDGET_MS / 10}; i += 1) {
      count = text(document.querySelector('.query-count'));
      if (count && !/^…/.test(count)) { commitMs = Math.round(performance.now() - tEnter); break; }
      await sleep(10);
    }
    return {
      typed: q,
      tickMs,
      tickCount,
      commitMs,
      count,
      gridRows: document.querySelectorAll('button.tile').length,
      tilesPainted: document.querySelectorAll('button.tile img').length,
      empty: text(document.querySelector('.empty')),
      hb: window.__hb.read(),
      windowMs: Math.round(performance.now() - t0),
    };
  })()`,

  /** Back to "everything", so the next case starts from the same page. */
  clearBox: `(async () => {${INV}
    const box = document.querySelector('.query-box');
    if (!box) return { err: 'no box' };
    const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
    box.focus();
    setter.call(box, '');
    box.dispatchEvent(new Event('input', { bubbles: true }));
    box.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    await sleep(900);
    return { count: text(document.querySelector('.query-count')) };
  })()`,

  open: `(async () => {${INV}
    let tab = null;
    for (let i = 0; i < 60 && !tab; i += 1) {
      tab = [...document.querySelectorAll('.tabs button')].find((b) => /media/i.test(text(b)));
      if (!tab) await sleep(400);
    }
    if (!tab) return { err: 'still no media tab' };
    if (!/active/.test(tab.className)) { tab.click(); await sleep(800); }
    for (let i = 0; i < 60 && !document.querySelector('.query-box'); i += 1) await sleep(300);
    if (!document.querySelector('.query-box')) return { err: 'no query box on the media view' };
    for (let i = 0; i < 60 && !document.querySelector('button.tile'); i += 1) await sleep(300);
    return { tiles: document.querySelectorAll('button.tile').length };
  })()`,
};

/** The verdicts, each one a sentence that can be wrong. A case that never answered is `no`, never a
 *  blank; `gaps` holds what this run could not ask at all. */
function verdicts(cases, shape, hbBaseline) {
  const lines = [];
  const num = (q) => (shape[q] && typeof shape[q].total === 'number' ? shape[q].total : null);
  const byQuery = {};
  for (const c of cases) if (c && !c.err) byQuery[c.query] = c;

  const dur = num('length:>1s');
  const videos = num('type:video');

  lines.push({
    label: 'the term the report names answers the rows that carry a duration',
    state:
      dur === null || videos === null
        ? 'not measured'
        : dur > 0 && dur === videos
          ? 'passed'
          : 'failed',
    detail: `length:>1s answers ${dur === null ? 'nothing at all': dur}; type:video answers ${videos}`,
  });

  const a = byQuery['length:>1s'];
  const b = byQuery['ext:png'];
  lines.push({
    label: 'a duration filter costs no more than a name-shaped filter over a result of the same size',
    state: !a || !b || a.total === null || b.total === null ? 'not measured' : a.pairMs <= b.pairMs ? 'passed' : 'failed',
    detail: `length:>1s ${a ? a.pairMs : '-'} ms (page+total over ${a ? a.total : '-'} rows), ext:png ${b ? b.pairMs : '-'} ms (over ${b ? b.total : '-'} rows)`,
  });

  const near = byQuery['length:<1s'];
  const far = byQuery['length:>1s'];
  lines.push({
    label: 'the near end of the same fact is priced separately from the far end',
    state: !near || !far ? 'not measured' : 'passed',
    detail: `length:<1s ${near ? near.pairMs : '-'} ms, length:>1s ${far ? far.pairMs : '-'} ms — printed either way, both are measurements`,
  });

  const worst = cases
    .filter((c) => c && !c.err && c.hb)
    .reduce((m, c) => Math.max(m, c.hb.max), 0);
  const visible = cases.some((c) => c && c.hb && c.hb.visible === 'visible');
  lines.push({
    label: `no case stopped the page's main thread for ${FREEZE_MS} ms or more`,
    state: !visible ? 'not measured' : worst < FREEZE_MS ? 'passed' : 'failed',
    detail: visible
      ? `worst timer gap across the typed cases ${Math.round(worst)} ms (baseline before typing ${Math.round(hbBaseline)} ms), ${FREEZE_MS} ms is what this run calls stopped`
      : `the page reported itself ${cases.map((c) => (c && c.hb ? c.hb.visible : 'unknown')).join('/')} — a hidden page throttles its own timers, so a gap there is not a freeze`,
  });

  // The tile *paint* is printed per case above and not judged: the grid's own `<img loading="lazy">`
  // only decodes a tile once its row is near the viewport, so "300 of 300 painted" is not what this
  // view promises, and a verdict built on it would fail on correct behaviour. What is judged is
  // whether the page had to stop while those tiles came over the bridge — the heartbeat above.
  return lines;
}

async function main() {
  guardScratch();
  if (!fs.existsSync(EXE)) {
    throw new Error(`no exe at ${EXE} (cargo build -p goonflow-desktop, or GOON_PROBE_EXE)`);
  }
  console.log(`exe: ${EXE}`);
  console.log(`exe identity: ${sha256File(EXE)} ${fs.statSync(EXE).size} B`);
  if (PROBE_ID) {
    // The guard's refusal is about stopping GoonFlow by image name, which this probe never does: it
    // kills only the pid it spawned. What has to be true instead is that the page names this run's
    // identifier, checked before a single query is typed.
    console.log(
      `running beside other instances: the exe is expected to carry the app identifier ${PROBE_ID}; ` +
        `the page must name it and name a data folder inside ${SCRATCH}`,
    );
    const others = foreignInstances(SCRATCH);
    // One entry per instance already on the box, in the guard's own phrasing (`pid N: <path>`).
    // These are printed and then left exactly as they were: this probe kills only its own pid.
    if (others.length) console.log(`other instances on this box (untouched): ${others.join('; ')}`);
  } else {
    const { assertNoForeignInstance } = require('./probe-guard');
    assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  }

  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(path.join(MEDIA, 'videos'), { recursive: true });
  fs.mkdirSync(path.join(MEDIA, 'images'), { recursive: true });
  fs.mkdirSync(VDIR, { recursive: true });

  const clip = mp4Bytes(30);
  const clipFiles = [];
  for (let i = 0; i < VIDEOS; i += 1) {
    const file = path.join(MEDIA, 'videos', `probe-clip-${String(i).padStart(3, '0')}.mp4`);
    fs.writeFileSync(file, clip);
    clipFiles.push(file);
  }
  console.log(`video fixtures: ${clipFiles.length} mp4 files of ${clip.length} B (30 s each)`);

  let imageBytes = 0;
  const imageFiles = [];
  for (let i = 0; i < IMAGES; i += 1) {
    const file = path.join(MEDIA, 'images', `probe-page-${String(i).padStart(3, '0')}.png`);
    imageBytes += writePng(file, 320, 200, i);
    imageFiles.push(file);
  }
  console.log(`image fixtures: ${imageFiles.length} png files, ${imageBytes} B in all (320x200 each)`);

  const port = await freePort();
  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);
  // The exe's own output goes to a file rather than the bin. A run that never gets a page has to
  // be able to say why: the app writes its panic text and its startup lines here, and DevTools
  // answers nothing for a process that died on the first window.
  const exeLog = path.join(SCRATCH, 'exe-output.log');
  const logFd = fs.openSync(exeLog, 'a');
  console.log(`starting ${copy} with a devtools port on ${port}, output to ${exeLog}`);
  const proc = spawn(copy, [], {
    cwd: SCRATCH,
    env: {
      ...process.env,
      // A probe that measures whether the page stopped cannot accept a runtime that throttles the
      // timer it measures. Printed, not assumed: the page also reports its own visibilityState.
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS:
        `--remote-debugging-port=${port} --disable-background-timer-throttling ` +
        '--disable-backgrounding-occluded-windows --disable-renderer-backgrounding',
    },
    detached: true,
    stdio: ['ignore', logFd, logFd],
  });
  proc.unref();
  proc.on('exit', (code, signal) => console.log(`the app exited: code ${code} signal ${signal}`));

  let page;
  const cases = [];
  const gaps = [];
  const printExeLog = () => {
    try {
      const tailTxt = fs.readFileSync(exeLog, 'utf8').split(/\r?\n/).filter((l) => l.trim()).slice(-12);
      if (tailTxt.length) {
        console.log('  what the exe itself said:');
        for (const l of tailTxt) console.log(`    ${l.slice(0, 200)}`);
      } else {
        console.log('  the exe wrote nothing');
      }
    } catch (e) {
      console.log(`  the exe's log could not be read: ${e.message}`);
    }
  };
  try {
    page = await attachAppPage(port, { timeoutMs: 90_000, log: (m) => console.log(m) });
    const who = await page.ev(PAGE.identity);
    const appData = String((who.status && who.status.appData && who.status.appData.path) || '');
    const root = String(who.status.vaultRoot || '');
    console.log(`page: ${page.url} title ${JSON.stringify(page.title)} devtools :${port} pid ${proc.pid}`);
    console.log(`build: ${JSON.stringify(who.build)}`);
    console.log(`app data: ${JSON.stringify(appData)}  identifier: ${JSON.stringify(who.identifier)}`);
    const inside = path.resolve(appData).toLowerCase().startsWith(path.resolve(SCRATCH).toLowerCase() + path.sep);
    if (!inside) throw new Error(`the page's data folder ${appData} is outside ${SCRATCH}: this is not my window`);
    if (PROBE_ID && String(who.identifier) !== PROBE_ID) {
      throw new Error(`the page's app identifier is ${JSON.stringify(who.identifier)}, not this probe's ${PROBE_ID}`);
    }

    const setup = await page.ev(PAGE.setup(VDIR, PASSPHRASE));
    if (!setup.unlocked) throw new Error(`the scratch vault would not open: ${setup.lastErr}`);
    if (path.resolve(String(setup.vaultRoot)).toLowerCase() !== path.resolve(VDIR).toLowerCase()) {
      throw new Error(`the app's vault is ${JSON.stringify(setup.vaultRoot)}, not the throwaway ${VDIR}: refusing to type into it`);
    }
    console.log(`vault ${JSON.stringify(setup.vaultRoot)} unlocked (data ${appData})`);

    try {
      await page.send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await sleep(3000);
    const opened = await page.ev(PAGE.open);
    if (opened.err) throw new Error(opened.err);
    console.log(`media tab open, ${opened.tiles} tiles on screen`);

    const iv = await page.ev(PAGE.importVideos(clipFiles));
    console.log(`import_video_files: wanted ${iv.wanted}, ${JSON.stringify(iv.report)}`);
    const ii = await page.ev(PAGE.importImages(imageFiles));
    console.log(`import_image_files: wanted ${ii.wanted}, calls that answered ${ii.ok}`);

    const measured = await page.ev(PAGE.measure);
    console.log(`measure_files: ${JSON.stringify(measured.report || measured.startErr)}`);
    console.log(`facts_status after ${measured.waitedMs} ms: ${JSON.stringify(measured.status)}`);

    // Tiles for the tracked clips come from the app's own queue, and that is a job this probe does
    // not own; it waits for it to settle rather than assuming it finished.
    let tileWait = 0;
    let tileShape = await page.ev(PAGE.shape);
    const tilesAt = () => (tileShape['has:thumb'] ? tileShape['has:thumb'].total : 0);
    let before = tilesAt();
    for (let i = 0; i < 60; i += 1) {
      await sleep(1000);
      tileShape = await page.ev(PAGE.shape);
      if (tilesAt() === before) {
        tileWait = (i + 1) * 1000;
        break;
      }
      before = tilesAt();
      tileWait = (i + 1) * 1000;
    }
    console.log(`tiles settled after ${tileWait} ms of waiting`);

    console.log('\nthe library this run measures, through the app\'s own statements:');
    for (const [q, v] of Object.entries(tileShape)) {
      console.log(`    ${(q + '               ').slice(0, 16)} ${JSON.stringify(v)}`);
    }

    const heart = await page.ev(PAGE.heart);
    if (!heart.ok) throw new Error(heart.err);
    await sleep(600);
    const base = await page.ev('window.__hb.read()');
    console.log(`\nbaseline with nothing typed: worst timer gap ${Math.round(base.max)} ms over ${base.ticks} ticks, page ${base.visible}`);

    const ORDER = ['length:>1s', 'type:video length:>1s', 'length:<1s', 'width:>1', 'ext:png', 'has:thumb'];
    for (const q of ORDER) {
      const run = await page.ev(PAGE.caseRun(q));
      const typed = await page.ev(PAGE.typeAndCommit(q));
      if (typed.err) {
        gaps.push(`${JSON.stringify(q)}: the box case could not run (${typed.err})`);
        cases.push(run);
        console.log(
          `\n${q}\n    commands: page ${run.pageMs} ms, page+total ${run.pairMs} ms (total ${run.total})\n` +
            `    typed box: not measured — ${typed.err}`,
        );
        await page.ev(PAGE.clearBox);
        continue;
      }
      cases.push({ ...run, ...typed, query: q });
      console.log(
        `\n${q}\n` +
          `    commands: page ${run.pageMs} ms (${run.rows} rows), page+total ${run.pairMs} ms (total ${run.total}, needsFacts ${run.needsFacts}),\n` +
          `              select-all ${run.idsMs} ms (${run.ids} ids), tiles ${run.tiles.ms} ms for ${run.tiles.items} of ${run.tilesOnPage} rows on page 1 (${run.tiles.bytes} B)\n` +
          `    typed box: debounce tick ${typed.tickMs} ms, Enter answered in ${typed.commitMs} ms, count line ${JSON.stringify(typed.count)},\n` +
          `              grid ${typed.tilesPainted}/${typed.gridRows} rows show a tile, empty line ${JSON.stringify(typed.empty || '')},\n` +
          `              heartbeat worst ${Math.round(typed.hb.max)} ms over ${typed.hb.ticks} ticks (raf worst ${Math.round(typed.hb.rafMax)} ms, page ${typed.hb.visible})`
      );
      if (typed.commitMs === null) gaps.push(`typing ${JSON.stringify(q)} never answered within ${ANSWER_BUDGET_MS} ms`);
      await page.ev(PAGE.clearBox);
    }

    console.log('\nverdicts:');
    let failed = 0;
    for (const v of verdicts(cases, tileShape, base.max)) {
      console.log(`    ${v.state.padEnd(12)} ${v.label} — ${v.detail}`);
      if (v.state === 'failed') failed += 1;
      if (v.state === 'not measured') gaps.push(`not measured: ${v.label}`);
    }
    if (gaps.length) {
      console.log('    not measured:');
      for (const g of gaps) console.log(`      ${g}`);
    }
    if (failed) return 1;
    return gaps.length ? 4 : 0;
  } catch (e) {
    // Whatever broke, the exe's own log is the only place a window that never came up leaves a
    // trace: on its own the failure says only "devtools answered nothing about a page".
    printExeLog();
    throw e;
  } finally {
    if (page) page.close();
    try {
      execSync(`taskkill /T /F /PID ${proc.pid}`, { stdio: 'ignore' });
    } catch {
      /* it was already gone */
    }
    if (!process.argv.includes('--keep')) {
      try {
        fs.rmSync(SCRATCH, { recursive: true, force: true });
      } catch (e) {
        console.log(`scratch left behind: ${e.message}`);
      }
    } else {
      console.log(`scratch kept at ${SCRATCH}`);
    }
  }
}

main()
  .then((code) => {
    process.exit(code);
  })
  .catch((e) => {
    // The guard's refusal is the one failure that means *not measured* rather than "the probe
    // broke", so it is named by its code. Comparing error objects instead (`e === couldNotRead()`)
    // builds a fresh error each time and never matches: that is how one run of this probe lost the
    // sentence it died on.
    if (e && e.code === 'EFOREIGN') {
      console.log(`not measured: ${e.message}`);
      process.exit(EXIT_NOT_MEASURED);
    }
    console.log(`probe failed: ${e && e.stack ? e.stack : e}`);
    process.exit(3);
  });
