// The viewer, measured in a real session: real exe, real WebView2, real vault (a
// throwaway one in %TEMP%), real items, real clicks on the real buttons.
//
// Why: the 2026-11-22 report says **Fit** does not fit the picture to the window,
// that Fit and 1:1 cannot be told apart, and that both read as selected for
// pictures plainly bigger than the screen. `lib/view-zoom.ts` is unit-tested and a
// bare HTML fixture says the CSS contains the picture - neither is what the user
// sees. What decides it is (a) the box the *live* stage really gets, (b) what the
// app's own readout and button states claim, and (c) how many CSS px the engine
// actually draws the picture at. This measures all three per picture: open it,
// click 1:1, click Fit, compare claim with drawing.
//
// Safety: the exe runs as a copy in %TEMP%\goon-viewer-probe with its own vault
// folder and a throwaway passphrase, so no real vault is ever attached and none of
// the user's data is read. It has to stop the single-instance hand-off before its copy
// can open its own window, so it first asks `tools/probe-guard.js` whether any
// GoonFlow on the box lives outside this scratch folder - and **refuses** if one does.
// A sweep by image name would otherwise close a session that is not this probe's,
// including one in the middle of a field round. Nothing is cleared and nothing is
// killed before that answer arrives.
//
//   node tools/viewer-layout-probe.js                 # all cases
//   node tools/viewer-layout-probe.js --keep          # leave the scratch folder alone
//   node tools/viewer-layout-probe.js --kill-foreign  # the operator says the other
//                                                     # instance is theirs to close
//
// Exit codes: 0 every case passed; 1 a case broke; 3 the probe itself failed; 4 **not
// measured** - it refused before anything started (a foreign GoonFlow, or a process list
// the guard could not read). 4 is the vocabulary `tools\check-report.ps1` and
// `tools\verify-artifact.ps1` already use: a probe that never ran is neither a pass nor a
// failure.
const { spawn, execSync } = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');

// The checkout that owns this probe (was a hard-coded C:/Source/TheGoonFlow, which
const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-viewer-probe');
const MEDIA = path.join(SCRATCH, 'media');
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'layout-probe-throwaway-not-a-real-one';

/** Pictures of exact pixel size; one wider than the stage, one taller, one small
 *  enough that Fit has to enlarge it to fill the stage - the case the 2026-11-23
 *  report was about, where Fit used to leave the picture at its own pixels. */
const CASES = [
  { want: 'wide', w: 2400, h: 1600 },
  { want: 'tall', w: 1200, h: 3000 },
  { want: 'small', w: 600, h: 400 },
];

// The window the app refuses to shrink below (`minWidth` in tauri.conf.json): the
// narrowest bar the user can actually get, which is where a clipped info line has
// to stay one line (#71).
const MIN_W = Number(process.env.GOON_PROBE_MIN_W || 1100);
// `minHeight` in the same file: the floor is a window, not only a width, and the
// app is asked to live inside it.
const MIN_H = Number(process.env.GOON_PROBE_MIN_H || 640);

// ---------- a small solid-colour PNG encoder: exact sizes, no dependencies ----------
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
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // truecolour RGB
  const rows = [];
  for (let y = 0; y < h; y += 1) {
    const row = Buffer.alloc(1 + w * 3);
    for (let x = 0; x < w; x += 1) {
      const i = 1 + x * 3;
      const band = ((x >> 5) + (y >> 5)) % 2;
      row[i] = band ? 0x2a : 0xd8;
      row[i + 1] = band ? 0x6f : 0x35;
      row[i + 2] = band ? 0xa8 : 0x52;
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

// ---------- page side ----------
/** One snapshot of geometry + what the app itself claims. Prepended to each probe
 *  in its own function scope, because a top-level `const` from an earlier
 *  Runtime.evaluate would still be sitting in the page's global lexical scope. */
const MEASURE = `const measure = () => {
  const r = (el) => {
    if (!el) return null;
    const b = el.getBoundingClientRect();
    return { x: Math.round(b.x), y: Math.round(b.y), w: Math.round(b.width), h: Math.round(b.height) };
  };
  const stage = document.querySelector('.viewer-stage');
  const box = document.querySelector('.frame-box');
  const cv = document.querySelector('.viewer-frame');
  const poster = document.querySelector('.frame-poster');
  const media = cv && cv.classList.contains('shown') ? cv : poster;
  const readout = document.querySelector('.zoom-readout');
  const info = document.querySelectorAll('.viewer-info .hint');
  const hint = info[info.length - 1];
  return {
    viewport: { w: window.innerWidth, h: window.innerHeight },
    stage: r(stage),
    stageVisible: stage ? { cw: stage.clientWidth, ch: stage.clientHeight, sw: stage.scrollWidth, sh: stage.scrollHeight } : null,
    bar: r(document.querySelector('.viewer-bar')),
    row: r(document.querySelector('.viewer-bar .row')),
    hint: hint ? {
      client: hint.clientWidth,
      scroll: hint.scrollWidth,
      clipped: hint.scrollWidth > hint.clientWidth + 1,
      title: hint.getAttribute('title'),
    } : null,
    box: r(box),
    media: r(media),
    mediaTag: media ? media.tagName.toLowerCase() : null,
    canvasPixels: cv ? { w: cv.width, h: cv.height } : null,
    posterNatural: poster ? { w: poster.naturalWidth, h: poster.naturalHeight } : null,
    transform: media ? getComputedStyle(media).transform : null,
    readout: readout ? (readout.textContent || '').trim() : null,
    info: info.length ? (info[info.length - 1].textContent || '').trim().replace(/\\s+/g, ' ') : null,
    buttons: [...document.querySelectorAll('.viewer-zoom button')].map((b) => ({
      label: (b.textContent || '').trim(),
      pressed: b.getAttribute('aria-pressed'),
      disabled: !!b.disabled,
    })),
  };
};`;
const withMeasure = (expr) => `(() => { ${MEASURE}\n return (${expr}); })()`;

const PAGE = {
  /** Backend-side setup: throwaway vault, import the three pictures as media. */
  setup: (dir, phrase, paths) => `(async () => {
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
    const report = await inv('import_image_files', { paths: ${JSON.stringify(paths)} });
    // The grid read, not a private one (stage S6 deleted list_items): an empty
    // query in the media scope *is* the media view, which is the list of cards the
    // probe is about to click.
    const page = await inv('search_items', { view: 'media', limit: 20, withCount: false });
    return { unlocked, report, items: page.items.map((i) => ({ id: i.id, title: i.title })) };
  })()`,

  /** Media tab, open the first card, wait for the frame to be on screen. */
  open: `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
    let tab = null;
    for (let i = 0; i < 40 && !tab; i += 1) {
      tab = [...document.querySelectorAll('.tabs button')].find((b) => /media/i.test(text(b)));
      if (!tab) await sleep(400);
    }
    if (!tab) return { err: 'still no media tab; buttons=' + [...document.querySelectorAll('button')].map(text).slice(0, 10).join('|') };
    if (!/active/.test(tab.className)) { tab.click(); await sleep(500); }
    let tile = null;
    for (let i = 0; i < 40 && !tile; i += 1) {
      tile = document.querySelector('button.tile');
      if (!tile) await sleep(300);
    }
    if (!tile) return { err: 'no tiles; titles=' + [...document.querySelectorAll('.tile-title')].map(text).join('|') };
    tile.click();
    for (let i = 0; i < 50 && !document.querySelector('.viewer'); i += 1) await sleep(200);
    if (!document.querySelector('.viewer')) return { err: 'the viewer never opened' };
    for (let i = 0; i < 50; i += 1) {
      const cv = document.querySelector('.viewer-frame.shown');
      if (cv && cv.width > 0) break;
      await sleep(200);
    }
    await sleep(600);
    return measure();
  })()`,

  clickZoom: (label) => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const btn = [...document.querySelectorAll('.viewer-zoom button')].find((b) => (b.textContent || '').trim() === ${JSON.stringify(label)});
    if (!btn) return { err: 'no ' + ${JSON.stringify(label)} + ' button; have ' + [...document.querySelectorAll('.viewer-zoom button')].map((b) => (b.textContent || '').trim()).join('|') };
    if (btn.disabled) return { err: ${JSON.stringify(label)} + ' is disabled' };
    btn.click();
    await sleep(450);
    return measure();
  })()`,

  nextFrame: `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const before = (() => { const c = document.querySelector('.viewer-frame'); return c ? c.width + 'x' + c.height : ''; })();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowRight', bubbles: true }));
    for (let i = 0; i < 25; i += 1) {
      await sleep(200);
      const c = document.querySelector('.viewer-frame.shown');
      if (c && c.width + 'x' + c.height !== before && c.width > 0) break;
    }
    await sleep(400);
    return measure();
  })()`,
};

function freePort() {
  for (let p = 9223; p <= 9243; p += 1) {
    try {
      const s = net.createServer();
      s.listen(p, '127.0.0.1');
      s.close();
      return p;
    } catch {
      /* taken */
    }
  }
  throw new Error('no free loopback port');
}

const isContained = (s) =>
  !!s && !!s.media && !!s.stage && !!s.stageVisible &&
  s.media.x >= s.stage.x - 2 &&
  s.media.y >= s.stage.y - 2 &&
  s.media.x + s.media.w <= s.stage.x + s.stageVisible.cw + 2 &&
  s.media.y + s.media.h <= s.stage.y + s.stageVisible.ch + 2;

const ownPixels = (s) =>
  s.canvasPixels && s.canvasPixels.w ? s.canvasPixels : s.posterNatural && s.posterNatural.w ? s.posterNatural : null;

/**
 * The #71 invariants for one round: a list of `['label', measurement]` states and
 * the state whose readout shows what Fit actually did.
 *
 * The chrome must not move the box Fit measures against. Measured here on
 * 2026-12-21 with the bar allowed to wrap: a 600x400 picture at 1:1 had a 63 px bar
 * and a 755 px stage and printed `Fit would be 181%`; pressing Fit printed the
 * longer sentence `Fit is enlarging it to fill the window`, the bar wrapped to
 * 116 px, the stage fell to 702 px, and Fit drew 168% - the sentence about the
 * number was what changed the number. Clipping the line, which is what the app does
 * now, may cost text; it may not cost buttons or push the row out of the window.
 */
function chromeNotes(states, fitState, tag) {
  const notes = [];
  const where = tag ? `at the ${tag} width, ` : '';
  const barHeights = states.map(([, m]) => (m.bar ? m.bar.h : null));
  if (barHeights.some((h) => h === null)) notes.push(`${where}no bar to measure`);
  else if (new Set(barHeights).size !== 1) {
    notes.push(`${where}the bar changed height across states (${barHeights.join(' -> ')} px): its text moved the stage`);
  }
  const stageHeights = states.map(([, m]) => (m.stage ? m.stage.h : null)).filter((h) => h !== null);
  if (new Set(stageHeights).size !== 1) {
    notes.push(`${where}the stage changed height across states (${stageHeights.join(' -> ')})`);
  }
  for (const [lbl, m] of states) {
    const promised = m.info && m.info.match(/Fit would be (\d+)%/);
    if (promised && fitState && fitState.readout && fitState.readout.trim() !== `${promised[1]}%`) {
      notes.push(`${where}${lbl} the line promised Fit at ${promised[1]}% and Fit printed ${fitState.readout.trim()}`);
    }
  }
  for (const [lbl, m] of states) {
    if (m.row && m.row.x + m.row.w > m.viewport.w + 2) {
      notes.push(`${where}${lbl}: the button row runs past the window (right edge ${m.row.x + m.row.w} of ${m.viewport.w})`);
    }
  }
  for (const [lbl, m] of states) {
    if (m.hint && m.hint.clipped && !(m.hint.title || '').includes((m.info || '').slice(0, 20))) {
      notes.push(`${where}${lbl}: the tooltip is not the clipped line`);
    }
  }
  return notes;
}

/** Which states print more line than the bar has room for. Not a failure - that is
 *  what the tooltip is for, and the note says so. */
const clippedStates = (states) => states.filter(([, m]) => m.hint && m.hint.clipped).map(([lbl]) => lbl);

function report(label, s) {
  if (s.err) {
    console.log(`  ${label.padEnd(9)} ${s.err}`);
    return;
  }
  const own = ownPixels(s);
  const drawn = s.media ? `${s.media.w}x${s.media.h}` : 'none';
  const scale = own && s.media ? (s.media.w / own.w).toFixed(3) : '?';
  const pressed = s.buttons.map((b) => `${b.label}${b.pressed === 'true' ? '[on]' : ''}${b.disabled ? '[disabled]' : ''}`).join(' ');
  console.log(`  ${label.padEnd(9)} stage ${s.stage.w}x${s.stage.h} visible ${s.stageVisible.cw}x${s.stageVisible.ch} scroll ${s.stageVisible.sw}x${s.stageVisible.sh}  box ${s.box.w}x${s.box.h}`);
  console.log(`             bar ${s.bar ? s.bar.h : '?'} px tall · buttons ${s.row ? s.row.x + '…' + (s.row.x + s.row.w) : '?'} of ${s.viewport.w} · info line ${s.hint ? (s.hint.scroll + ' px of text in ' + s.hint.client + ' px' + (s.hint.clipped ? ', clipped, full text in the tooltip' : '')) : '?'}`);
  console.log(`             media ${drawn} (${s.mediaTag}) own ${own ? own.w + 'x' + own.h : '?'} poster ${s.posterNatural ? s.posterNatural.w + 'x' + s.posterNatural.h : '-'} drawn/own ${scale} transform ${s.transform} contained ${isContained(s) ? 'YES' : 'NO'}`);
  console.log(`             readout ${JSON.stringify(s.readout)}  buttons ${pressed}`);
  console.log(`             info ${JSON.stringify(s.info)}`);
}

async function main() {
  const dumps = [];
  if (!fs.existsSync(EXE)) throw new Error(`no release exe at ${EXE} (run tools\\run-release.ps1 first)`);
  // The safety rule, in one place (`tools/probe-guard.js`): this throws before the scratch
  // folder is cleared, before anything is killed and before a copy is started, naming the
  // pid and path of every GoonFlow this probe did not start. The sweep below only runs once
  // the guard has established that whatever is alive is inside this probe's own scratch
  // folder - or that the operator passed --kill-foreign, which is them saying it is theirs.
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  // fresh scratch every run: a stale vault or stale items would change the answer
  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(MEDIA, { recursive: true });
  fs.mkdirSync(VAULT, { recursive: true });
  const paths = [];
  for (const c of CASES) {
    const f = path.join(MEDIA, `${c.want}-${c.w}x${c.h}.png`);
    const bytes = writePng(f, c.w, c.h);
    paths.push(f);
    console.log(`fixture ${path.basename(f)}: ${bytes} B`);
  }

  const port = freePort();
  try {
    execSync('taskkill /IM GoonFlow.exe /F', { stdio: 'ignore' });
  } catch {
    /* nothing running */
  }
  await new Promise((r) => setTimeout(r, 700));

  fs.mkdirSync(SCRATCH, { recursive: true });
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
    ws.addEventListener('message', (ev) => {
      const m = JSON.parse(ev.data);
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

    const setup = await ev(PAGE.setup(VAULT, PASSPHRASE, paths));
    if (!setup.unlocked) throw new Error(`the scratch vault would not open: ${setup.lastErr}`);
    console.log(`vault unlocked=${setup.unlocked} import=${JSON.stringify(setup.report)} items=${JSON.stringify(setup.items)}`);
    // the unlock came from outside the page, so the UI has not noticed it: reload
    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await new Promise((r) => setTimeout(r, 3000));

    const opened = await ev(withMeasure(PAGE.open));
    if (opened.err) throw new Error(opened.err);

    const seen = new Map();
    const keyOf = (s) => {
      const own = ownPixels(s);
      return own ? `${own.w}x${own.h}` : null;
    };
    for (let guard = 0; guard < 12 && seen.size < CASES.length; guard += 1) {
      const s = guard === 0 ? opened : await ev(withMeasure(PAGE.nextFrame));
      const key = keyOf(s);
      if (!key || seen.has(key) || !CASES.some((c) => `${c.w}x${c.h}` === key)) {
        if (s.err) console.log(`  frame step: ${s.err}`);
        continue;
      }
      const one = await ev(withMeasure(PAGE.clickZoom('1:1')));
      const fit = await ev(withMeasure(PAGE.clickZoom('Fit')));
      seen.set(key, { opened: s, one, fit });
    }

    let failures = 0;
    for (const c of CASES) {
      const key = `${c.w}x${c.h}`;
      const s = seen.get(key);
      console.log(`\n--- ${c.want} ${c.w}x${c.h} in a ${opened.viewport.w}x${opened.viewport.h} window ---`);
      if (!s) {
        console.log('  never reached on screen');
        failures += 1;
        continue;
      }
      report('on open', s.opened);
      report('after 1:1', s.one);
      report('after Fit', s.fit);

      const box = s.opened.box;
      const biggerThanStage = box.w < c.w || box.h < c.h;
      const notes = [];
      if (!isContained(s.opened)) notes.push('the picture is NOT contained by the stage');
      const pressedOnOpen = s.opened.buttons.filter((b) => b.pressed === 'true').map((b) => b.label);
      if (biggerThanStage && pressedOnOpen.length !== 1) {
        notes.push(`Fit/1:1 states: ${pressedOnOpen.join(' + ') || 'none'} for a picture larger than the box`);
      }
      if (!s.one.err && biggerThanStage) {
        if (s.one.media.w === s.opened.media.w && s.one.media.h === s.opened.media.h) notes.push('1:1 did not change the drawn size');
        const own = ownPixels(s.opened);
        // a couple of px is the sub-pixel rounding of the transform; anything more
        // means the box moved under the zoom (the scrollbar feedback bug)
        if (own && Math.abs(s.one.media.w - own.w) > 3) notes.push(`1:1 drew ${s.one.media.w}px wide, own is ${own.w}px`);
        if (s.one.stageVisible && s.one.stageVisible.sw + 4 < s.one.media.w) {
          notes.push(`1:1 does not make the stage scrollable (scroll ${s.one.stageVisible.sw}, drawn ${s.one.media.w}): the picture cannot be panned`);
        }
      }
      if (s.one.err) notes.push(`1:1 unusable: ${s.one.err}`);
      if (s.fit.err) notes.push(`Fit unusable: ${s.fit.err}`);
      if (!s.opened.readout || /zoom \d+%|^\?$|NaN/.test(s.opened.readout)) {
        notes.push(`the scale readout says ${JSON.stringify(s.opened.readout)} instead of the picture's own scale`);
      }
      if (!s.opened.info || !/\d+×\d+ px, shown at \d+%/.test(s.opened.info)) {
        notes.push(`the info line has no honest size/scale: ${JSON.stringify(s.opened.info)}`);
      }
      if (!s.one.err && biggerThanStage) {
        const p = s.one.buttons.find((b) => b.label === '1:1');
        if (p && p.pressed !== 'true') notes.push('1:1 did not become the selected state');
      }
      if (!s.fit.err && (s.fit.media.w !== s.opened.media.w || s.fit.media.h !== s.opened.media.h)) {
        notes.push('Fit did not return to the opening size');
      }
      // #71: the chrome must not move the box Fit measures against, the sentence
      // about Fit must agree with what the button prints, and clipping the info line
      // may cost text but never buttons.
      notes.push(...chromeNotes([['on open', s.opened], ['after 1:1', s.one], ['after Fit', s.fit]], ''));
      dumps.push({ label: `${c.want} ${c.w}x${c.h}`, opened: s.opened, one: s.one, fit: s.fit, notes });
      if (notes.length) {
        failures += 1;
        console.log(`  PROBLEMS: ${notes.join(' · ')}`);
      } else {
        console.log(`  OK: contained, 1:1 draws ${c.w}px, Fit returns to the fitted size`);
      }
    }
    // A check that cannot fail proves nothing. This puts the rule this card is about
    // back for one round - the bar allowed to wrap - and reports whether the checks
    // above noticed. It is a check on the checks: a round that does NOT reproduce is
    // a probe problem, and it is printed as one rather than as an app problem.
    console.log('\n--- the pre-fix rule put back on purpose: .viewer-bar { flex-wrap: wrap } ---');
    try {
      const smallCase = CASES.find((c) => c.want === 'small') || CASES[CASES.length - 1];
      const smallKey = `${smallCase.w}x${smallCase.h}`;
      let at = await ev(withMeasure('measure()'));
      for (let g = 0; g < 12 && keyOf(at) !== smallKey; g += 1) at = await ev(withMeasure(PAGE.nextFrame));
      if (keyOf(at) !== smallKey) throw new Error(`never stepped to the ${smallKey} picture (on screen: ${keyOf(at)})`);
      await ev("(() => { const s = document.createElement('style'); s.id = 'goon-71-baseline'; s.textContent = '.viewer-bar{flex-wrap:wrap;}'; document.head.appendChild(s); return 1; })()");
      await new Promise((r) => setTimeout(r, 900));
      const o = await ev(withMeasure('measure()'));
      const one = await ev(withMeasure(PAGE.clickZoom('1:1')));
      const fit = await ev(withMeasure(PAGE.clickZoom('Fit')));
      report('on open', o);
      report('after 1:1', one);
      report('after Fit', fit);
      const baseNotes = chromeNotes([['on open', o], ['after 1:1', one], ['after Fit', fit]], fit, 'old rule');
      if (baseNotes.length) {
        console.log(`  the checks fire on the old rule: ${baseNotes.join(' · ')}`);
      } else {
        console.log('  PROBLEM: the checks did not fire on the old rule, so the bar-stability check is not exercised here');
        failures += 1;
      }
      dumps.push({ label: 'old rule injected', opened: o, one, fit, notes: baseNotes });
    } catch (e) {
      const why = String((e && e.message) || e);
      console.log(`  not measured: ${why.slice(0, 160)}`);
      dumps.push({ label: 'old rule injected', err: why, notes: [] });
    } finally {
      try {
        await ev("(() => { const s = document.getElementById('goon-71-baseline'); if (s) s.remove(); return 1; })()");
      } catch {
        /* the page is gone */
      }
      await new Promise((r) => setTimeout(r, 700));
    }

    // The same invariants where the bar has the least room: the window at the size
    // the app itself refuses to shrink below. The info line is expected to clip
    // here; the bar and the buttons are not.
    console.log(`\n--- at the app's own floor: a ${MIN_W}x${MIN_H} window (tauri.conf.json minWidth/minHeight) ---`);
    const narrowNotes = [];
    let narrowDump = null;
    try {
      const win = await send('Browser.getWindowForTarget', {});
      await send('Browser.setWindowBounds', {
        windowId: win.windowId,
        bounds: { width: MIN_W, height: MIN_H },
      });
      await new Promise((r) => setTimeout(r, 1500));
      const o = await ev(withMeasure('measure()'));
      const one = await ev(withMeasure(PAGE.clickZoom('1:1')));
      const fit = await ev(withMeasure(PAGE.clickZoom('Fit')));
      narrowDump = { opened: o, one, fit };
      report('on open', o);
      report('after 1:1', one);
      report('after Fit', fit);
      const states = [['on open', o], ['after 1:1', one], ['after Fit', fit]];
      narrowNotes.push(...chromeNotes(states, fit, 'floor'));
      const clipped = clippedStates(states);
      console.log(
        clipped.length
          ? `  the info line clips in ${clipped.join(', ')}; the tooltip carries the whole line`
          : '  the info line still fits whole at this width',
      );
      if (narrowNotes.length) {
        failures += 1;
        console.log(`  PROBLEMS: ${narrowNotes.join(' · ')}`);
      } else {
        console.log('  OK: one line of bar, buttons inside the window, Fit agrees with the line');
      }
      dumps.push({ label: `floor ${MIN_W}x${MIN_H}`, opened: o, one, fit, notes: narrowNotes });
    } catch (e) {
      const why = String((e && e.message) || e);
      console.log(`  not measured: the window would not resize (${why.slice(0, 160)})`);
      dumps.push({ label: `floor ${MIN_W}x${MIN_H}`, err: why, notes: [] });
    }

    console.log(`\nVERDICT: ${failures ? `${failures} case(s) broken` : 'all cases OK'}`);
    process.exitCode = failures ? 1 : 0;
  } finally {
    // the console mangles non-ASCII (Shift_JIS codepage), so the exact strings the
    // app printed go to a UTF-8 log as well
    try {
      fs.writeFileSync(path.join(REPO, 'tools/viewer-layout-probe.log'), JSON.stringify(dumps || [], null, 2), 'utf8');
      console.log(`raw snapshots: tools\\viewer-layout-probe.log`);
    } catch (e) {
      console.log(`could not write the snapshot log: ${e.message}`);
    }
    try {
      if (ws) ws.close();
    } catch {
      /* gone */
    }
    // Teardown kills by image name too, and it is no safer than the startup sweep was. It is
    // only ever reached after that sweep's guard answered that the box held no foreign
    // instance, so anything running by now is this probe's own copy; a GoonFlow that appears
    // **during** a run is either that copy or the operator choosing to start one.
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
  // A guard refusal is not a broken probe and not a broken app: nothing was measured. It
  // exits probe-guard's shared EXIT_NOT_MEASURED (4), which is what tools\check-report.ps1
  // and tools\verify-artifact.ps1 read as NOT MEASURED, rather than the 3 below, which
  // would arrive in a report as "this probe is broken".
  if (e && e.code === 'EFOREIGN') {
    console.log(e.message);
    console.log(`not measured: the probe refused before it started (exit ${EXIT_NOT_MEASURED})`);
    process.exitCode = EXIT_NOT_MEASURED;
    return;
  }
  console.log('probe error:', e.message);
  process.exitCode = 3;
});
