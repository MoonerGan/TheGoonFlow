// #95 measured the way a hand presses: how a pointer press reaches the candidate panel, and
// how much of that panel a press can actually land on.
//
// The card was kicked back on 2026-12-23 because a clicked suggestion still did not complete the
// search in the running app, while `tools\filter-ui-probe.js` case 20 says the same press works.
// `Input.dispatchMouseEvent` is injected **inside** the browser: it never crosses the window
// manager, the DPI scale or the window on top, it always lands exactly where it is told, and it
// never arrives over anything. A hand does all of those. This probe presses through the operating
// system — `tools\real-pointer-press.ps1`, SetCursorPos plus SendInput into the WebView2 window,
// cursor put back afterwards — and prints the page's own event trace for each press.
//
//   1  synthetic press, no travel     what filter-ui-probe case 20 does today
//   2  synthetic press, after a hover the same, with a pointer that arrived over the row first
//   3  Element.click() on a row       the control: a call on the node, no input at all
//   4  real press, centre of a row    the baseline a hand has to pass
//   5  real press, inside the corner  the row's own edge must be pressable
//   6  real press, the count          the number beside a word is part of that option
//   7  real press, between two rows   a candidate list has no dead strip inside it
//   8  real press, a dead point       the same requirement, aimed by the browser's own hit test
//   9  real press, the second row     the row that is not the first one
//   10 real double press              two presses at one point: the tail of the second must not
//                                     undo the word the first one left
//   11 the list as an area            no press: every CSS point inside the panel's box, classified
//                                     by `document.elementFromPoint` — the hit test a press uses
//   12 real pointer travel, no press  the list must be on the option the pointer is on
//
// Shapes 1, 2 and 4 must agree: that is the difference the card asks about, the DevTools pipe
// against the operating system. The requirement the rest are written against is the panel's own,
// and it is what "dropdown-style options" means: **inside a candidate list, every point is an
// option except the scrollbar band and the hairline edge, and the list is on the option the
// pointer is on before the button is released.** Stated as a requirement rather than as a
// description of the build, so it can fail — and measured against the build that was on `main`
// when this probe was written, it did fail, in two ways:
//
//   * 2 322 of the 13 365 points inside the panel (17%) hit the panel's own 3.2 px padding or its
//     rounded corner, not an option. A press there blurred the box, closed the list and left the
//     half-typed prefix: `box "pai"`, no chips, no tiles. That is the card's symptom.
//   * no pointer press put any row on at all — `active` was set only by the arrow keys — so a hand
//     had no way to see which word its click would take.
//
// A press that reached an option did complete the search on every pipe, which is why case 20 kept
// saying OK: it aims at the centre of a row every time.
//
// Exit codes, the house vocabulary (`tools\check-report.ps1`): 0 every shape answered as the
// requirement says, 1 a shape failed, 3 the probe itself failed, 4 **not measured** — the guard
// refused a foreign GoonFlow, the build was stale, or a real press could not be made on this
// machine (the window was not on top, or the point hung off another window).
//
//   npm run build ; cargo build -p goonflow-desktop
//   node tools/suggest-real-press-probe.js          # --keep leaves the scratch vault
//
// It moves the **real cursor** and puts it back where it was found. It presses only inside the
// window it started, and the press tool refuses before pressing at all if that window is not
// foreground or the aimed point does not hang off it.
'use strict';

const { spawn, spawnSync, execSync } = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const crypto = require('crypto');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-suggest-press');
const MEDIA = path.join(SCRATCH, 'media');
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'real-press-probe-throwaway-not-a-real-one';
const PRESS_TOOL = path.join(REPO, 'tools/real-pointer-press.ps1');

function guardScratch() {
  const want = path.resolve(path.join(os.tmpdir(), 'goon-suggest-press'));
  if (path.resolve(SCRATCH).toLowerCase() !== want.toLowerCase()) {
    throw new Error(`refusing to run: scratch folder is ${path.resolve(SCRATCH)}, expected exactly ${want}`);
  }
}
function sha256File(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex').toUpperCase();
}

// ---------- the smallest possible content: two one-file folders, three tag words ----------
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
      row[i] = 0x24;
      row[i + 1] = 0x5f;
      row[i + 2] = 0x9c;
    }
    rows.push(row);
  }
  fs.writeFileSync(
    file,
    Buffer.concat([
      Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
      chunk('IHDR', ihdr),
      chunk('IDAT', zlib.deflateSync(Buffer.concat(rows), { level: 0 })),
      chunk('IEND', Buffer.alloc(0)),
    ]),
  );
}

/** Two folders, because `import_image_files` makes one item per call. Three tag words:
 *  `paizuri` and `paizuri_plus` so one prefix offers **two** rows — a list of one cannot show a
 *  strip between rows or a second row to press — and `lactation` so a one-row prefix exists too.
 *  Each row counts one item, so a completed token has an answer the grid can show, and the number
 *  beside the row is provable rather than decorative. */
function writeFixtures() {
  const out = [];
  for (const dir of ['press-one', 'press-two']) {
    const d = path.join(MEDIA, dir);
    fs.mkdirSync(d, { recursive: true });
    const f = path.join(d, dir + '.png');
    writePng(f, 600, 400);
    out.push([f]);
  }
  return out;
}

// ---------- page side ----------
const NAMES = `const nodeName = (el) => {
  if (!el) return '(none)';
  if (el === window) return 'window';
  if (el === document) return 'document';
  const cls = (el.className || '').toString().trim().replace(/\\s+/g, '.');
  return (el.tagName || '?') + (cls ? '.' + cls : '');
};`;

/** Every pointer and mouse event the page can see, in the order it sees them, each with the node
 *  it landed on and the box value at that moment. The capture-phase copy shows what arrived; the
 *  bubble-phase copy carries `prevented` as it stands **after** the component answered, which is
 *  the difference between "the row cancelled the focus change" and "the row never saw it". */
const LOG_INSTALL = `(() => { ${NAMES}
  if (window.__plInstalled) return { ok: true, reinstalled: true, listeners: window.__plInstalled };
  window.__pl = [];
  const push = (e, phase) => {
    const box = document.querySelector('.query-box');
    window.__pl.push({
      type: e.type,
      phase: phase,
      node: nodeName(e.target),
      related: e.relatedTarget ? nodeName(e.relatedTarget) : null,
      x: Math.round(e.clientX),
      y: Math.round(e.clientY),
      detail: e.detail,
      buttons: e.buttons,
      pointerType: e.pointerType || null,
      inRow: !!(e.target && e.target.closest && e.target.closest('.suggest')),
      activeWord: (() => {
        const on = document.querySelector('.query-suggest .suggest.is-active code');
        return on ? on.textContent.trim() : null;
      })(),
      prevented: e.defaultPrevented,
      box: box ? box.value : null,
      rows: document.querySelectorAll('.query-suggest .suggest').length,
    });
  };
  const types = ['pointerover', 'pointerenter', 'pointerdown', 'mousedown', 'mouseover',
    'focus', 'blur', 'pointerup', 'mouseup', 'click', 'pointercancel'];
  for (const t of types) {
    window.addEventListener(t, (e) => push(e, 'capture'), true);
    window.addEventListener(t, (e) => push(e, 'bubble'), false);
  }
  window.__plInstalled = types.length * 2;
  return { ok: true, reinstalled: false, listeners: window.__plInstalled };
})()`;

/** The panel and its rows in viewport CSS pixels, plus the panel's own **pressable coverage**:
 *  every integer point inside its box, classified by `document.elementFromPoint`. That is the same
 *  hit test a press uses, so it says how much of the panel a hand can aim at without pressing
 *  anything. The scrollbar is reported separately because it is the one area of a list that is not
 *  an option. */
const GEOMETRY = `(() => { ${NAMES}
  const panel = document.querySelector('.query-suggest');
  if (!panel) return { err: 'no candidate panel under the box' };
  const rows = [...panel.querySelectorAll('.suggest')];
  if (!rows.length) return { err: 'the panel has no rows' };
  const box = (el) => {
    const r = el.getBoundingClientRect();
    return { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height),
      right: r.right, bottom: r.bottom };
  };
  const wordOf = (b) => {
    const c = b.querySelector('code');
    return (c ? c.textContent : b.textContent || '').trim();
  };
  const pb = box(panel);
  const cs = getComputedStyle(panel);
  // Which ancestor cuts the list off? A candidate list is drawn *outside* the column it hangs on,
  // so any scrollable ancestor clips it to its own box and the rows past that line are invisible
  // and unpressable — a press there lands on whatever is behind it. This reads the chain in the
  // order the browser clips by, and says which link actually cuts the list.
  const clips = [];
  for (let a = panel.parentElement; a && a !== document.documentElement; a = a.parentElement) {
    const acs = getComputedStyle(a);
    const clipsOwn = acs.overflowY !== 'visible' || acs.overflowX !== 'visible';
    if (!clipsOwn && acs.transform === 'none' && acs.contain === 'none') continue;
    const ar = a.getBoundingClientRect();
    const pr = panel.getBoundingClientRect();
    clips.push({
      node: nodeName(a), overflowY: acs.overflowY, overflowX: acs.overflowX,
      transform: acs.transform, contain: acs.contain,
      top: Math.round(ar.top), bottom: Math.round(ar.bottom),
      cutsList: ar.bottom < pr.bottom - 0.5 || ar.top > pr.top + 0.5,
    });
  }
  // The list's own geometry, in three parts. offsetWidth minus clientWidth is the two borders
  // *and* any scrollbar, so the borders come out and what is left is the scrollbar band. The same
  // borders give the padding box: the hairline ring outside it is the panel's edge, which is like
  // a window's frame — one pixel, not an option. And the list is *drawn* with rounded corners, so
  // a point in the corner arcs is outside the visible list: a press there is a press anywhere
  // outside it, and it is not part of what a hand can aim at inside the panel.
  const bl = parseFloat(cs.borderLeftWidth) || 0;
  const br = parseFloat(cs.borderRightWidth) || 0;
  const bt = parseFloat(cs.borderTopWidth) || 0;
  const bb = parseFloat(cs.borderBottomWidth) || 0;
  const rad = parseFloat(cs.borderTopLeftRadius) || 0;
  const seen = { row: 0, dead: 0, scrollbar: 0, ring: 0, outsideShape: 0, offWindow: 0, other: {} };
  const deadPoints = [];
  const sbWide = Math.max(0, panel.offsetWidth - panel.clientWidth - bl - br);
  const sbLeft = pb.right - br - sbWide;
  const insideShape = (x, y) => {
    const r = Math.min(rad, Math.min(pb.w, pb.h) / 2) - 0.5;
    if (r <= 0) return true;
    const cx = x < pb.x + r ? pb.x + r : x > pb.right - r ? pb.right - r : null;
    const cy = y < pb.y + r ? pb.y + r : y > pb.bottom - r ? pb.bottom - r : null;
    if (cx === null || cy === null) return true; // not inside a corner square
    return (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r;
  };
  const inPaddingBox = (x, y) =>
    x >= pb.x + bl && x < pb.right - br && y >= pb.y + bt && y < pb.bottom - bb;
  // The border is the band between the drawn shape and the drawn shape inset by the border
  // width, so its *rounded* corners belong to it: a point there hits the panel itself, and it is
  // the same hairline edge, not a point of the list that takes no option. Measured: 10 points
  // like this sit in the four corners, and they are 1 px wide.
  const insidePaddingShape = (x, y) => {
    const l = pb.x + bl;
    const rt = pb.right - br;
    const t = pb.y + bt;
    const b = pb.bottom - bb;
    const r = Math.max(0, Math.min(rad - Math.max(bl, br, bt, bb), Math.min(rt - l, b - t) / 2)) - 0.5;
    if (r <= 0) return inPaddingBox(x, y);
    const cx = x < l + r ? l + r : x > rt - r ? rt - r : null;
    const cy = y < t + r ? t + r : y > b - r ? b - r : null;
    if (cx === null || cy === null) return inPaddingBox(x, y);
    return inPaddingBox(x, y) && (x - cx) * (x - cx) + (y - cy) * (y - cy) <= r * r;
  };
  for (let y = Math.ceil(pb.y); y < pb.bottom; y += 1) {
    for (let x = Math.ceil(pb.x); x < pb.right; x += 1) {
      if (x >= window.innerWidth || y >= window.innerHeight) {
        // Outside the window the app is drawn in: the list is drawn there, but no hand can put a
        // pointer there, so it is not pressable area — and no hit test answers for it either.
        seen.offWindow += 1;
        continue;
      }
      if (!insideShape(x, y)) {
        seen.outsideShape += 1;
        continue;
      }
      if (sbWide > 0 && x >= sbLeft) {
        // The band the list scrolls with: the one part of a dropdown that is not an option.
        seen.scrollbar += 1;
        continue;
      }
      const el = document.elementFromPoint(x, y);
      if (el && el.closest && el.closest('.suggest')) {
        seen.row += 1;
        continue;
      }
      if (el === panel && !insidePaddingShape(x, y)) {
        seen.ring += 1;
        continue;
      }
      if (el === panel || (el.closest && el.closest('.query-suggest'))) {
        seen.dead += 1;
        if (deadPoints.length < 6) deadPoints.push({ x, y, node: nodeName(el) });
        continue;
      }
      const k = nodeName(el);
      seen.other[k] = (seen.other[k] || 0) + 1;
    }
  }
  seen.otherPoints = Object.values(seen.other).reduce((a, b) => a + b, 0);
  seen.total =
    seen.row + seen.dead + seen.scrollbar + seen.ring + seen.outsideShape + seen.offWindow + seen.otherPoints;
  return {
    dpr: window.devicePixelRatio,
    clips,
    panel: { ...pb, padding: cs.padding, gap: cs.gap, radius: cs.borderRadius,
      scrollbarPx: sbWide, scrolls: panel.scrollHeight > panel.clientHeight,
      scrollHeight: panel.scrollHeight, clientHeight: panel.clientHeight,
      overflowY: cs.overflowY, maxHeight: cs.maxHeight },
    rows: rows.map((b) => {
      const count = b.querySelector('.suggest-count');
      return { word: wordOf(b), box: box(b), hint: b.title || '',
        count: count ? { text: count.textContent.trim(), box: box(count) } : null };
    }),
    coverage: { ...seen, deadPoints },
  };
})()`;

/** What the browser's own hit test says is at one CSS point, and which option that point carries.
 *  A row's rectangle is not what a hand can aim at: in a scrolling list every row keeps its full
 *  rectangle, including the part the list cuts off, and pressing the bottom of that rectangle
 *  presses the page behind the list. So an aim point is checked here — the same hit test a press
 *  uses — before it is pressed. */
const HIT = (px, py) => `(() => { ${NAMES}
  const x = ${px};
  const y = ${py};
  const el = document.elementFromPoint(x, y);
  if (!el) return { err: 'the hit test finds nothing at all at ${px},${py}' };
  const panel = document.querySelector('.query-suggest');
  const row = el.closest ? el.closest('.suggest') : null;
  const code = row ? row.querySelector('code') : null;
  const pr = panel ? panel.getBoundingClientRect() : null;
  return {
    node: nodeName(el),
    word: code ? code.textContent.trim() : null,
    inList: !!panel && panel.contains(el),
    inPanelBox: !!pr && x >= pr.left - 0.5 && x <= pr.right + 0.5 && y >= pr.top - 0.5 && y <= pr.bottom + 0.5,
    scrollTop: panel ? Math.round(panel.scrollTop) : null,
  };
})()`;

const STATE = `(() => {
  const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : null);
  const box = document.querySelector('.query-box');
  const panel = document.querySelector('.query-suggest');
  const active = panel ? panel.querySelector('.suggest.is-active') : null;
  const activeCode = active ? active.querySelector('code') : null;
  return {
    box: box ? box.value : null,
    focusInBox: !!box && document.activeElement === box,
    rows: panel ? panel.querySelectorAll('.suggest').length : 0,
    activeWord: activeCode ? activeCode.textContent.trim() : null,
    chips: [...document.querySelectorAll('.query-chips .chip')].map((b) => text(b).replace(/×$/, '').trim()),
    tiles: [...document.querySelectorAll('button.tile')].map(text),
    log: window.__pl || [],
  };
})()`;

const TYPE = (v) => `(() => {
  const box = document.querySelector('.query-box');
  if (!box) return { err: 'the query box is gone' };
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set;
  box.focus();
  setter.call(box, '');
  box.dispatchEvent(new Event('input', { bubbles: true }));
  setter.call(box, ${JSON.stringify(v)});
  box.dispatchEvent(new Event('input', { bubbles: true }));
  return { ok: true };
})()`;

const WAIT_PANEL = (words) => `(async () => {
  const want = ${JSON.stringify(words)};
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const offered = () => {
    const panel = document.querySelector('.query-suggest');
    return panel ? [...panel.querySelectorAll('.suggest code')].map((c) => c.textContent.trim()) : [];
  };
  for (let i = 0; i < 60; i += 1) {
    const got = offered();
    if (want.every((w) => got.includes(w))) return { ok: true, got };
    await sleep(100);
  }
  return { err: 'the panel never offered ' + want.join(' and ') + '; it offers ' + (offered().join('|') || 'nothing') };
})()`;

/** A list offering at least `n` rows. The word list is no use for a prefix like `paizuri_`,
 *  which excludes the shorter tag that would otherwise prove the list is there. */
const WAIT_ROWS = (n) => `(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const offered = () => {
    const panel = document.querySelector('.query-suggest');
    return panel ? panel.querySelectorAll('.suggest').length : 0;
  };
  for (let i = 0; i < 60; i += 1) {
    const got = offered();
    if (got >= ${n}) return { ok: true, rows: got };
    await sleep(100);
  }
  return { err: 'the list offers ' + offered() + ' rows, not the ${n} this shape needs' };
})()`;

const CLICK_ROW = (word) => `(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const hit = [...document.querySelectorAll('.query-suggest .suggest')].find((b) => {
    const code = b.querySelector('code');
    return code && code.textContent.trim() === ${JSON.stringify(word)};
  });
  if (!hit) return { err: 'no candidate row to click' };
  hit.click();
  await sleep(700);
  return { ok: true };
})()`;

const RESET_LOG = '(() => { window.__pl = []; return { ok: true }; })()';

function freePort() {
  return new Promise((res, rej) => {
    const srv = net.createServer();
    srv.on('error', rej);
    srv.listen(0, '127.0.0.1', () => {
      const p = srv.address().port;
      srv.close(() => res(p));
    });
  });
}

/** What the exe shows is the bundle it embedded, and `cargo build` does not re-run the frontend
 *  build, so both the binary and `apps\desktop\dist` have to be newer than the sources. Same rule
 *  as `tools\filter-ui-probe.js`: a stale bundle would measure a component that no longer exists. */
function assertFreshExe() {
  if (process.env.GOON_PROBE_EXE) {
    const st = fs.statSync(EXE);
    console.log(`exe identity: ${sha256File(EXE)} ${st.size} B, mtime ${new Date(st.mtimeMs).toISOString()}`);
    console.log('note: GOON_PROBE_EXE is set, so the freshness guard does not apply - the sha is the identity');
    return;
  }
  const exeTime = fs.statSync(EXE).mtimeMs;
  console.log(`exe: ${EXE}`);
  console.log(`exe sha256: ${sha256File(EXE)}, mtime ${new Date(exeTime).toISOString()}`);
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
  if (src.newest > dist.newest) {
    throw new Error(
      `apps\\desktop\\dist is older than ${src.newestFile}: the exe was rebuilt, but it embeds a bundle built before that edit. Run npm run build in apps\\desktop, then cargo build -p goonflow-desktop`,
    );
  }
}

// Windows keeps an SQLite database's `-wal` and `-shm` side files alive a moment after the process
// holding them is killed, so a single removal is refused. `maxRetries` is what the #97
// scratch-cleanup leak (seven folders, 448.5 MB) taught; the outcome is printed rather than
// assumed, because a probe may leave its own folder behind only if it says so.
function removeScratch(why) {
  try {
    fs.rmSync(SCRATCH, { recursive: true, force: true, maxRetries: 8, retryDelay: 250 });
    return 'removed';
  } catch (e) {
    return `not removed (${why}: ${e && e.message ? e.message : e})`;
  }
}

/** One call to `tools\real-pointer-press.ps1`: a press, a double press, or a move with no press.
 *  `leaveCursor` keeps the pointer where it landed so the page can be read while the pointer is
 *  still on it, and `restoreTo` puts it home afterwards — the tool only ever moves a cursor it was
 *  told about, and it verifies the cursor actually went where it says. */
function osCall(pid, cssX, cssY, dpr, opts) {
  const args = ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', PRESS_TOOL,
    '-ProcessId', String(pid), '-CssX', String(cssX), '-CssY', String(cssY),
    '-Dpr', String(dpr), '-HoldMs', '120'];
  const o = opts || {};
  if (o.resizeOnly) args.push('-ResizeOnly');
  if (o.resizeClientW) args.push('-ResizeClientW', String(o.resizeClientW));
  if (o.resizeClientH) args.push('-ResizeClientH', String(o.resizeClientH));
  if (o.restoreBounds) args.push('-RestoreBounds', String(o.restoreBounds));
  if (o.clicks && o.clicks > 1) args.push('-Clicks', String(o.clicks), '-GapMs', '90');
  if (o.moveOnly) args.push('-MoveOnly');
  if (o.leaveCursor) args.push('-LeaveCursor');
  if (o.restoreTo) args.push('-RestoreX', String(o.restoreTo.x), '-RestoreY', String(o.restoreTo.y));
  const r = spawnSync('powershell', args, { encoding: 'utf8', maxBuffer: 8e6 });
  const parsed = {};
  const lines = (r.stdout || '').split(/\r?\n/).filter(Boolean);
  for (const line of lines) {
    for (const m of line.matchAll(/([a-z_]+)=([^\s]+)/g)) parsed[m[1]] = m[2];
  }
  return { status: r.status, parsed, lines, stderr: (r.stderr || '').trim() };
}

/** One press, judged on what the page says happened. `aimWord` is the word the aim point was
 *  chosen from; a shape that aims between rows has none, and is judged by `oneTerm` instead — the
 *  box holds one term, the chip row agrees with it, and the grid shows its answer. */
function readShape(spec, state, aimed, aimWord) {
  const cap = (type) => state.log.filter((e) => e.type === type && e.phase === 'capture');
  const first = (type) => cap(type)[0] || null;
  const down = first('pointerdown') || first('mousedown');
  const after = down ? cap(down.type).slice(-1)[0] || down : null;
  const click = first('click');
  return {
    name: spec.name,
    why: spec.why || null,
    expect: spec.expect,
    aimed,
    aimWord: aimWord || null,
    downNode: down ? down.node : null,
    downXY: down ? `${down.x},${down.y}` : null,
    downInRow: down ? !!down.inRow : false,
    downHighlight: down ? down.activeWord ?? null : null,
    downPrevented: after ? after.prevented : null,
    upNode: (first('pointerup') || first('mouseup') || {}).node || null,
    clickNode: click ? click.node : null,
    clickDetail: click ? click.detail : null,
    sawBlur: state.log.some((e) => e.type === 'blur' && e.phase === 'capture'),
    focusInBox: state.focusInBox,
    box: state.box,
    activeWord: state.activeWord ?? null,
    chips: state.chips,
    tiles: state.tiles.length,
    rowsLeft: state.rows,
    events: state.log.filter((e) => e.phase === 'capture').map((e) => `${e.type}@${e.node}`).join(' '),
  };
}

async function main() {
  guardScratch();
  if (!fs.existsSync(EXE)) throw new Error(`no exe at ${EXE}`);
  if (!fs.existsSync(PRESS_TOOL)) throw new Error(`no press tool at ${PRESS_TOOL}`);
  assertFreshExe();

  console.log(`scratch before start: ${removeScratch('start of run')}`);
  fs.mkdirSync(MEDIA, { recursive: true });
  fs.mkdirSync(VAULT, { recursive: true });
  const groups = writeFixtures();

  const port = await freePort();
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

  const notMeasured = [];
  const results = [];
  const problems = [];
  // Shape 12's reads: the pointer is over one row, and the list is on another. Filled in main,
  // checked with the press shapes because it is the same requirement — the pointer chooses.
  const selection = [];
  let coverage = null;
  let panel = null;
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
    console.log(`page: ${target.url}  pid ${proc.pid}  (devtools :${port})`);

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
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

    const setup = await ev(`(async () => {
      const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      try { await inv('create_vault', { dir: ${JSON.stringify(VAULT)}, passphrase: ${JSON.stringify(PASSPHRASE)} }); } catch (e) {}
      try { await inv('attach_vault', { dir: ${JSON.stringify(VAULT)} }); } catch (e) {}
      let unlocked = false;
      let lastErr = '';
      for (let i = 0; i < 20 && !unlocked; i += 1) {
        try { await inv('unlock', { passphrase: ${JSON.stringify(PASSPHRASE)} }); } catch (e) { lastErr = String(e); await sleep(300); continue; }
        unlocked = (await inv('app_status', {})).unlocked;
        if (!unlocked) await sleep(300);
      }
      if (!unlocked) return { unlocked, lastErr };
      const root = (await inv('app_status', {})).vaultRoot;
      for (const group of ${JSON.stringify(groups)}) await inv('import_image_files', { paths: group });
      const items = await inv('search_items', { view: 'media', limit: 50, withCount: true });
      const ids = items.items.map((i) => i.id);
      if (ids.length) await inv('add_item_tag', { id: ids[0], name: 'paizuri', kind: 'content' });
      if (ids.length > 1) await inv('add_item_tag', { id: ids[1], name: 'paizuri_plus', kind: 'content' });
      if (ids.length > 1) await inv('add_item_tag', { id: ids[1], name: 'lactation', kind: 'content' });
      return { unlocked, vaultRoot: root, titles: items.items.map((i) => i.title) };
    })()`);
    if (!setup.unlocked) throw new Error(`the scratch vault would not open: ${setup.lastErr}`);
    const root = String(setup.vaultRoot || '');
    if (root.replace(/[\\/]+$/, '').toLowerCase() !== VAULT.replace(/[\\/]+$/, '').toLowerCase()) {
      throw new Error(`the running app's vault is ${JSON.stringify(root)}, not the throwaway ${VAULT}`);
    }
    console.log(`vault ${JSON.stringify(root)} unlocked; items=${JSON.stringify(setup.titles)}`);

    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await sleep(3000);
    const opened = await ev(`(async () => {
      const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
      const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
      for (let i = 0; i < 40; i += 1) {
        const tab = [...document.querySelectorAll('.tabs button')].find((b) => /media/i.test(text(b)));
        if (tab && !/active/.test(tab.className)) { tab.click(); await sleep(600); }
        if (document.querySelector('.query-box') && document.querySelector('button.tile')) break;
        await sleep(300);
      }
      return { box: !!document.querySelector('.query-box'), tiles: document.querySelectorAll('button.tile').length };
    })()`);
    if (!opened.box) throw new Error('no query box on the media view');
    console.log(`media tab open, ${opened.tiles} tiles`);
    console.log(`pointer logger: ${JSON.stringify(await ev(LOG_INSTALL))}`);

    const cdpPress = async (p, hoverFirst, clicks) => {
      if (hoverFirst) {
        await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: p.x - 60, y: p.y, buttons: 0 });
        await sleep(80);
        await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: p.x, y: p.y, buttons: 0 });
        await sleep(160);
      }
      for (let i = 0; i < (clicks || 1); i += 1) {
        await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: p.x, y: p.y, button: 'left', buttons: 1, clickCount: i + 1 });
        await sleep(120);
        await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: p.x, y: p.y, button: 'left', buttons: 0, clickCount: i + 1 });
        if (i + 1 < (clicks || 1)) await sleep(90);
      }
      await sleep(500);
      return 'devtools pipe';
    };

    const midOf = (b) => ({ x: b.x + Math.round(b.w / 2), y: b.y + Math.round(b.h / 2) });

    /** One shape: type the prefix, wait for the panel, aim, press, read the page back. */
    const shape = async (spec) => {
      const typed = await ev(TYPE(spec.prefix));
      if (typed.err) throw new Error(`${spec.name}: ${typed.err}`);
      const ready = await ev(WAIT_PANEL(spec.words));
      if (ready.err) throw new Error(`${spec.name}: ${ready.err}`);
      const geo = await ev(GEOMETRY);
      if (geo.err) throw new Error(`${spec.name}: ${geo.err}`);
      if (!coverage) {
        coverage = geo.coverage;
        panel = geo.panel;
      }
      const point = spec.pick(geo);
      if (!point) {
        const why = spec.skip || 'the point this shape aims at does not exist in this build';
        const deadArea = coverage ? coverage.dead + coverage.otherPoints : -1;
        if (spec.asksForDeadArea && deadArea === 0) {
          // The shape exists to press an area the hit test says is not an option. The read says
          // there is no such area: that is the requirement being met, not a measurement missing.
          console.log(`\n--- ${spec.name}: nothing to aim at — ${why} ---`);
        } else {
          console.log(`\n--- ${spec.name}: NOT MEASURED (${why}) ---`);
          notMeasured.push(`${spec.name}: ${why}`);
        }
        return null;
      }
      await ev(RESET_LOG);
      let via;
      if (spec.os) {
        const r = osCall(proc.pid, point.x, point.y, geo.dpr, { clicks: spec.clicks });
        for (const line of r.lines) console.log(`  os: ${line}`);
        if (r.status !== 0) {
          // The press never happened, so there is nothing to judge: this is not an app failure
          // and it is not a pass either.
          const why = r.parsed.refusal || r.parsed.state || r.stderr || `exit ${r.status}`;
          notMeasured.push(`${spec.name}: the real press was not made (${why})`);
          console.log(`\n--- ${spec.name}: NOT MEASURED (the press was not made: ${why}) ---`);
          return null;
        }
        via = `operating system (screen ${r.parsed.aimed}, window dpi ${r.parsed.window_dpi}, scale ${r.parsed.scale}, presses ${r.parsed.presses})`;
      } else {
        via = await cdpPress(point, spec.hoverFirst, spec.clicks);
      }
      await sleep(900);
      const state = await ev(STATE);
      const r = readShape(spec, state, `${point.x},${point.y}`, point.word);
      r.via = via;
      results.push(r);
      console.log(`\n--- ${spec.name} ---`);
      if (spec.why) console.log(`  ${spec.why}`);
      console.log(`  aimed css ${point.x},${point.y} via ${via}`);
      console.log(`  pointerdown ${r.downNode} at ${r.downXY}, cancelled=${r.downPrevented}`);
      console.log(`  pointerup ${r.upNode}  click ${r.clickNode} (detail ${r.clickDetail})`);
      console.log(`  box ${JSON.stringify(r.box)}  highlight ${JSON.stringify(r.activeWord)}  chips ${JSON.stringify(r.chips)}  tiles ${r.tiles}`);
      console.log(`  focus in box ${r.focusInBox}, the page saw a blur: ${r.sawBlur}, rows left ${r.rowsLeft}`);
      console.log(`  events: ${r.events}`);
      return r;
    };

    const PAI = ['paizuri', 'paizuri_plus'];
    const rowOf = (geo, word, name) => {
      const hit = geo.rows.find((r) => r.word === word);
      if (!hit) throw new Error(`${name}: the panel offers ${geo.rows.map((r) => r.word).join(', ')}, not ${word}`);
      return hit;
    };
    const pressRowCentre = (name, word) => (geo) => {
      const r = rowOf(geo, word, name);
      return { ...midOf(r.box), word: r.word };
    };

    /** One geometry read, printed the same way every time, and judged for the one thing the card
     *  asks: inside the list, every point is an option. */
    const describe = (tag, geo) => {
      console.log(`  ${tag}: ${geo.rows.length} rows, list ${geo.panel.w}x${geo.panel.h} at css ${geo.panel.x},${geo.panel.y}, bottom ${Math.round(geo.panel.bottom)}, scrolls ${geo.panel.scrolls}, scrollbar ${geo.panel.scrollbarPx}px, content ${geo.panel.scrollHeight}px in ${geo.panel.clientHeight}px`);
      console.log(`  ${tag} coverage: on an option ${geo.coverage.row}, inside the list on no option ${geo.coverage.dead}, scrollbar band ${geo.coverage.scrollbar}, hairline edge ${geo.coverage.ring}, outside the drawn shape ${geo.coverage.outsideShape}, outside the window ${geo.coverage.offWindow}, hitting something else ${geo.coverage.otherPoints} ${JSON.stringify(geo.coverage.other)}`);
      if (geo.clips && geo.clips.length) {
        console.log(`  ${tag} ancestors that clip: ${geo.clips.map((c) => `${c.node} ${c.top}..${c.bottom}${c.cutsList ? ' CUTS THE LIST' : ''}`).join(', ')}`);
      }
      if (geo.coverage.offWindow > 0) {
        problems.push(`${tag}: ${geo.coverage.offWindow} point(s) of the list are drawn outside the window it hangs in, so no hand can reach them at all`);
      }
      if (geo.coverage.dead > 0) {
        problems.push(`${tag}: ${geo.coverage.dead} point(s) inside the list hit no option (${geo.coverage.deadPoints.map((d) => `${d.x},${d.y} hits ${d.node}`).join('; ')})`);
      }
      if (geo.coverage.otherPoints > 0) {
        problems.push(`${tag}: ${geo.coverage.otherPoints} point(s) inside the list hit something other than the list (${JSON.stringify(geo.coverage.other)}), so a press there goes to the page behind it`);
      }
    };

    /** The rows the list really shows. A scrolling list gives every row a rectangle, including the
     *  ones above the top and below the cut, so the rectangle list is not what a hand can aim at. */
    const visible = (geo) =>
      geo.rows.filter((r) => r.box.bottom > geo.panel.y + 6 && r.box.y < Math.round(geo.panel.bottom) - 6);

    /** One real press at a point the caller names rather than at a row centre — shapes 13 and 14
     *  live on edges and on scroll positions.
     *
     *  It re-types the prefix and re-reads the geometry first. The press before it completed a
     *  search, closed the list and rewrote the box, so a point taken from an older read presses
     *  whatever the closed list left behind: measured on 2026-12-24, a stale shape-13 point landed
     *  on `NAV.sidebar` with the list gone and the probe judged a press that had hit nothing.
     *
     *  Then the point is checked against the browser's own hit test before it is pressed, so the
     *  shape presses what is really there and not what a row's rectangle claims. */
    const pressAt = async (name, why, prefix, pick, opts) => {
      const o = opts || {};
      const typed = await ev(TYPE(prefix));
      if (typed.err) throw new Error(`${name}: ${typed.err}`);
      const ready = await ev(o.wait || WAIT_PANEL(PAI));
      if (ready.err) throw new Error(`${name}: ${ready.err}`);
      if (o.prep) {
        const step = await ev(o.prep);
        if (step && step.err) throw new Error(`${name}: ${step.err}`);
        if (step && step.top !== undefined) {
          console.log(`\n--- ${name}: the list was scrolled to ${step.top}px of ${step.max}px, showing ${step.client}px ---`);
        }
        await sleep(400);
      }
      const geo = await ev(GEOMETRY);
      if (geo.err) throw new Error(`${name}: ${geo.err}`);
      describe(name, geo);
      if (o.needScroll && geo.panel.scrolls !== true) {
        notMeasured.push(`${name}: the list does not scroll (${geo.panel.scrollHeight}px of content in ${geo.panel.clientHeight}px), so the scrolled case was not measured`);
      }
      const want = pick(geo);
      if (!want) {
        const no = o.skip || 'the geometry read offers no point to aim at';
        notMeasured.push(`${name}: ${no}`);
        console.log(`  NOT MEASURED (${no})`);
        return null;
      }
      const hit = await ev(HIT(want.x, want.y));
      if (hit.err) {
        notMeasured.push(`${name}: the browser's hit test at css ${want.x},${want.y} did not run (${hit.err})`);
        console.log(`  NOT MEASURED (the hit test did not run: ${hit.err})`);
        return null;
      }
      console.log(`\n--- ${name} ---`);
      console.log(`  ${why}`);
      console.log(`  aimed css ${want.x},${want.y}; the hit test there says ${hit.node}${hit.word ? `, option ${JSON.stringify(hit.word)}` : ', no option'}, inside the list ${hit.inList}`);
      if (want.word && hit.word && want.word !== hit.word) {
        problems.push(`${name}: the point ${want.x},${want.y} was chosen for ${JSON.stringify(want.word)} and the hit test there names ${JSON.stringify(hit.word)} — a row's rectangle and the browser's own hit test disagree about what is under the pointer`);
      }
      if (!hit.inPanelBox) {
        problems.push(`${name}: the aim point ${want.x},${want.y} is not inside the list's box at all — it hits ${hit.node} — so the read aimed outside the panel`);
      } else if (!hit.inList) {
        problems.push(`${name}: the aim point ${want.x},${want.y} is inside the list's box and hits ${hit.node}, which is not part of the list at all, so the list is not drawn over its own box`);
      } else if (!hit.word && !o.band) {
        problems.push(`${name}: the aim point ${want.x},${want.y} is inside the list and hits ${hit.node}, which is not an option — a press there takes no word`);
      }
      const before = await ev(STATE);
      await ev(RESET_LOG);
      const r = osCall(proc.pid, want.x, want.y, geo.dpr, { clicks: o.clicks });
      for (const line of r.lines) console.log(`  os: ${line}`);
      if (r.status !== 0) {
        const no = r.parsed.refusal || r.parsed.state || r.stderr || `exit ${r.status}`;
        notMeasured.push(`${name}: the real press was not made (${no})`);
        console.log(`  NOT MEASURED (the press was not made: ${no})`);
        return null;
      }
      await sleep(900);
      const after = await ev(STATE);
      const expect = o.band
        ? { band: true, keepBox: before.box, keepChips: before.chips }
        : { fromAimWord: true, row: true };
      const res = readShape({ name, why, expect }, after, `${want.x},${want.y}`, o.band ? null : hit.word || want.word || null);
      res.via = `operating system (screen ${r.parsed.aimed}, scale ${r.parsed.scale})`;
      results.push(res);
      console.log(`  pointerdown ${res.downNode} at ${res.downXY}, on at the press ${JSON.stringify(res.downHighlight)}`);
      console.log(`  box ${JSON.stringify(res.box)}  chips ${JSON.stringify(res.chips)}  tiles ${res.tiles}  rows left ${res.rowsLeft}`);
      return res;
    };

    // ---- 1-2: the two shapes a DevTools probe would use.
    await shape({
      name: '1 synthetic press, no pointer travel',
      why: 'what filter-ui-probe case 20 does today',
      prefix: 'pai',
      words: PAI,
      expect: { term: 'paizuri', row: true },
      pick: pressRowCentre('shape 1', 'paizuri'),
    });
    await shape({
      name: '2 synthetic press, after a hover',
      why: 'the same press with a pointer that arrived over the row first',
      prefix: 'pai',
      words: PAI,
      hoverFirst: true,
      expect: { term: 'paizuri', row: true },
      pick: pressRowCentre('shape 2', 'paizuri'),
    });

    // ---- 3: the control, with no input pipeline at all.
    {
      await ev(TYPE('pai'));
      const ready = await ev(WAIT_PANEL(PAI));
      if (ready.err) throw new Error(`shape 3: ${ready.err}`);
      await ev(RESET_LOG);
      const clicked = await ev(CLICK_ROW('paizuri'));
      if (clicked.err) throw new Error(`shape 3: ${clicked.err}`);
      await sleep(600);
      const spec = {
        name: '3 Element.click() on the row',
        why: 'the control: the node answers, no input at all',
        expect: { term: 'paizuri', row: false },
      };
      const r = readShape(spec, await ev(STATE), 'none', null);
      r.via = 'the node itself';
      results.push(r);
      console.log(`\n--- ${spec.name} ---`);
      console.log(`  ${spec.why}`);
      console.log(`  click ${r.clickNode} (detail ${r.clickDetail})  box ${JSON.stringify(r.box)} chips ${JSON.stringify(r.chips)} tiles ${r.tiles}`);
      console.log(`  events: ${r.events}`);
    }

    // ---- 4-10: real presses, all through the window manager.
    const osShape = (name, why, pick, expect, extra) =>
      shape({ name, why, prefix: 'pai', words: PAI, expect, os: true, pick, ...(extra || {}) });

    await osShape(
      '4 real press, centre of a row',
      'the baseline a hand has to pass',
      pressRowCentre('shape 4', 'paizuri'),
      { term: 'paizuri', row: true },
    );

    await osShape(
      '5 real press, inside the corner of the row',
      'the row reaches to its own box: its corner is part of the option',
      (geo) => {
        const r = rowOf(geo, 'paizuri', 'shape 5');
        return { x: r.box.x + 2, y: r.box.y + 2, word: r.word };
      },
      { term: 'paizuri', row: true },
    );

    await osShape(
      '6 real press, on the count beside the row',
      'the number is part of the option, not a control of its own',
      (geo) => {
        const r = rowOf(geo, 'paizuri', 'shape 6');
        if (!r.count || !r.count.box.w) return null;
        return { ...midOf(r.count.box), word: r.word };
      },
      { term: 'paizuri', row: true },
      { skip: 'the row shows no count to press on' },
    );

    await osShape(
      '7 real press, on the strip between two rows',
      'a candidate list has no dead strip inside it',
      (geo) => {
        if (geo.rows.length < 2) return null;
        const a = geo.rows[0].box;
        const b = geo.rows[1].box;
        const y = Math.round((a.bottom + b.y) / 2);
        if (y <= a.y + 1 || y >= b.bottom - 1) return null;
        return { x: a.x + Math.round(a.w / 2), y };
      },
      { oneTerm: true, row: true },
      {
        skip: 'the rows tile the list, so there is no strip between them to press',
        asksForDeadArea: true,
      },
    );

    await osShape(
      '8 real press, on a point the hit test calls dead',
      'the same requirement, aimed by the browser rather than by this probe',
      (geo) => (geo.coverage.deadPoints[0] ? { x: geo.coverage.deadPoints[0].x, y: geo.coverage.deadPoints[0].y } : null),
      { oneTerm: true, row: true },
      {
        skip: 'the hit-test read found no point inside the list that is not an option, so there was nothing to aim at',
        asksForDeadArea: true,
      },
    );

    await osShape(
      '9 real press, the second row',
      'the row that is not the first one',
      (geo) => {
        if (geo.rows.length < 2) return null;
        const r = geo.rows[1];
        return { ...midOf(r.box), word: r.word };
      },
      { fromAimWord: true, row: true },
      { skip: 'the panel offers one row only, so there is no second row' },
    );

    await osShape(
      '10 real double press at the centre of a row',
      'two presses at one point: the tail of the second must not undo the word',
      pressRowCentre('shape 10', 'paizuri'),
      { term: 'paizuri', row: true },
      { clicks: 2 },
    );

    // ---- 12: the pointer travels, and nothing is pressed. A dropdown says which option the
    // pointer is on before anything is clicked, so the row under it has to be the row the list is
    // on. The cursor is left where it lands so the page is read **while the pointer is on the
    // row**, and it is put back at the end — the position it was found at, from the tool's own
    // `cursor_before`.
    await ev(TYPE('pai'));
    {
      const ready = await ev(WAIT_PANEL(PAI));
      if (ready.err) throw new Error(`shape 12: ${ready.err}`);
      const geo = await ev(GEOMETRY);
      if (geo.err) throw new Error(`shape 12: ${geo.err}`);
      let home = null;
      let last = null;
      for (const r of geo.rows) {
        const p = midOf(r.box);
        const mv = osCall(proc.pid, p.x, p.y, geo.dpr, { moveOnly: true, leaveCursor: true });
        for (const line of mv.lines) console.log(`  os: ${line}`);
        if (mv.status !== 0) {
          const why = mv.parsed.refusal || mv.stderr || `exit ${mv.status}`;
          notMeasured.push(`shape 12 over ${r.word}: the pointer was not moved (${why})`);
          break;
        }
        if (!home && mv.parsed.cursor_before) {
          const parts = mv.parsed.cursor_before.split(',').map((n) => parseInt(n, 10));
          if (parts.every((n) => Number.isFinite(n))) home = { x: parts[0], y: parts[1] };
        }
        await sleep(300);
        const st = await ev(STATE);
        last = p;
        selection.push({ over: r.word, at: `${p.x},${p.y}`, on: st.activeWord });
        console.log(`\n--- 12 real pointer over ${r.word}, no press ---`);
        console.log(`  aimed css ${p.x},${p.y}; the list is on ${JSON.stringify(st.activeWord)}`);
      }
      if (last) {
        const back = osCall(proc.pid, last.x, last.y, geo.dpr, { moveOnly: true, restoreTo: home });
        for (const line of back.lines) console.log(`  os: ${line}`);
        if (back.status !== 0) {
          const why = back.parsed.refusal || back.stderr || `exit ${back.status}`;
          notMeasured.push(`shape 12: the cursor was not put back where it was found (${why})`);
        }
      }
    }

    // ---- 13: the list long enough to scroll. This is where a dropdown usually breaks: the rows
    // run under the panel's own rounded corners and under the line the list cuts them off at, the
    // band the list scrolls with belongs to the list and not to any option, and the rows that
    // answer are the ones under the fold, after the list has moved. Coverage reads and four
    // presses, aimed at edges rather than at centres.
    {
      const LONG = 'paizuri_';
      const WAIT_LONG = WAIT_ROWS(12);
      const SCROLL_END = `(() => {
        const p = document.querySelector('.query-suggest');
        if (!p) return { err: 'the list is gone, so there is nothing to scroll' };
        p.scrollTop = p.scrollHeight;
        return { top: Math.round(p.scrollTop), max: Math.round(p.scrollHeight), client: Math.round(p.clientHeight) };
      })()`;
      const grown = await ev(`(async () => {
        const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
        const items = await inv('search_items', { view: 'media', limit: 50, withCount: true });
        const ids = items.items.map((i) => i.id);
        if (!ids.length) return { err: 'the scratch vault holds no item to tag' };
        for (let i = 1; i <= 12; i += 1) {
          const name = 'paizuri_long_' + String(i).padStart(2, '0');
          await inv('add_item_tag', { id: ids[i % ids.length], name, kind: 'content' });
        }
        return { added: 12 };
      })()`);
      if (grown.err) throw new Error(`shape 13: ${grown.err}`);
      console.log('\n--- 13 the list long enough to scroll ---');
      console.log(`  ${grown.added} more tags on the same two items, so one prefix offers a list taller than the panel`);

      const typed = await ev(TYPE(LONG));
      if (typed.err) throw new Error(`shape 13: ${typed.err}`);
      const ready = await ev(WAIT_LONG);
      if (ready.err) throw new Error(`shape 13: ${ready.err}`);
      const top = await ev(GEOMETRY);
      if (top.err) throw new Error(`shape 13: ${top.err}`);
      describe('13 at the top', top);
      /** The inside edge of the list: the box minus its own 1 px border. A row that starts below
       *  this line is drawn but not shown, and no press can reach it until the list moves. */
      const innerBottom = (geo) => Math.round(geo.panel.bottom) - 1;
      const hiddenRows = (geo) =>
        geo.rows
          .filter((r) => r.box.y >= innerBottom(geo) - 0.5 || r.box.bottom <= geo.panel.y + 1)
          .map((r) => r.word);
      const edge = (geo) => ({ x: geo.panel.x + 20, y: innerBottom(geo) - 3 });
      const hiddenAtTop = hiddenRows(top);
      console.log(`  rows the list shows at the top: ${JSON.stringify(visible(top).map((r) => r.word))}`);
      console.log(`  rows drawn but not shown at the top: ${hiddenAtTop.length} ${JSON.stringify(hiddenAtTop)}`);
      console.log(`  travel available: ${top.panel.scrollHeight - top.panel.clientHeight}px over ${top.rows.length} rows — the box offers at most 12 rows (\`filterSuggest\`'s own limit in apps\\desktop\\src\\lib\\api.ts), so at this window height every row it offers is at least partly shown; a row drawn entirely outside what the list shows is the short-window case, and shape 14 presses that`);

      await pressAt(
        '13a real press, inside the list’s top-left corner',
        'a row running under the panel’s own rounded corner is still the option it is drawn as',
        LONG,
        (geo) => (geo.rows.length ? { x: geo.panel.x + 4, y: geo.rows[0].box.y + 3, word: geo.rows[0].word } : null),
        { wait: WAIT_LONG },
      );

      // An aim at an edge carries no word of its own: which option is there is what the hit test
      // says, and the shape's whole point is that the press answers that. Naming a row here would
      // only compare the press against this probe's own arithmetic about which row the edge falls
      // in — measured, and it disagreed with the browser over a row the list clips in half.
      await pressAt(
        '13b real press, where the list cuts its last row off',
        'the row the list clips is pressable above the line it is clipped at',
        LONG,
        edge,
        { wait: WAIT_LONG },
      );

      const scrolled = await pressAt(
        '13c real press, the last row after the list has been scrolled',
        'the row that only comes fully into view once the list has moved is pressable where it now is',
        LONG,
        edge,
        { wait: WAIT_LONG, needScroll: true, prep: SCROLL_END },
      );
      const lastWord = top.rows.length ? top.rows[top.rows.length - 1].word : null;
      if (scrolled && scrolled.aimWord && scrolled.aimWord !== lastWord) {
        problems.push(`shape 13c: the bottom edge of the scrolled list answers ${JSON.stringify(scrolled.aimWord)} while the last row the list offers is ${JSON.stringify(lastWord)}, so scrolling to the end did not bring the last option to the press`);
      }

      // The band the list scrolls with is the one part of a scrolling list that is not an option:
      // a press there moves the list and takes no word, and the list stays open under it.
      await pressAt(
        '13d real press, on the scrollbar band',
        'the list’s own scrollbar is part of the list: it takes no option and closes nothing',
        LONG,
        (geo) => (geo.panel.scrollbarPx > 0
          ? { x: Math.round(geo.panel.right - geo.panel.scrollbarPx - 0.5), y: geo.panel.y + Math.round(geo.panel.h / 2) }
          : null),
        {
          wait: WAIT_LONG,
          band: true,
          prep: SCROLL_END,
          skip: 'the list shows no scrollbar band to press (scrollbar 0px), so the band was not measured',
        },
      );
      await ev(TYPE(''));
    }

    // ---- 14: a short window. A list drawn past the bottom of the window it hangs in shows options
    // no hand can reach, and a press aimed near that line leaves the page altogether.
    {
      const LONG = 'paizuri_';
      // Two short windows: the shortest the app lets a hand drag itself to, and one under it. The
      // app declares `minHeight: 640` (outer) in apps\desktop\src-tauri\tauri.conf.json, which is
      // about 601px of client under this 39px frame; `MoveWindow` ignores a window's minimum, so
      // the second height is one no drag reaches. Which is which is printed with the result.
      const MIN_H = 600;
      const BELOW_MIN_H = 420;
      let dpr = 1;
      let found = null;
      const typedWide = await ev(TYPE(LONG));
      if (typedWide.err) throw new Error(`shape 14: ${typedWide.err}`);
      const readyWide = await ev(WAIT_ROWS(12));
      if (readyWide.err) throw new Error(`shape 14: ${readyWide.err}`);
      const wide = await ev(GEOMETRY);
      if (wide.err) throw new Error(`shape 14: ${wide.err}`);
      dpr = wide.dpr || 1;
      describe('14 in the window as the run found it', wide);

      // The window goes short through the window manager, not through the browser's own window
      // bounds. `Browser.setWindowBounds` was tried first and it resized the web contents **without
      // moving the native window**: the page reported a 420px viewport while the press tool still
      // read the old client origin, and the press that followed reached nothing — the page logged no
      // pointer event at all (measured 2026-12-24, `%TEMP%\goon-dev\realpress11.log`). A press under
      // a resize has to be aimed at the rectangle the page was actually resized inside.
      // What the list shows is the panel's own client box, not the window: a row the list scrolls
      // out of that box is drawn below it, and a press there hits whatever the page has under the
      // list. `shown` is the test a press has to pass; the window only decides whether the list
      // itself, and so every point of it, is somewhere a hand can be.
      const FIT = `(() => {
        const panel = document.querySelector('.query-suggest');
        const box = document.querySelector('.query-box');
        if (!panel || !box) return { err: 'no list under the box to measure' };
        const pr = panel.getBoundingClientRect();
        const br = box.getBoundingClientRect();
        const shownTop = pr.top;
        const shownBottom = pr.top + panel.clientHeight;
        const rows = [...panel.querySelectorAll('.suggest')].map((b) => {
          const q = b.getBoundingClientRect();
          const code = b.querySelector('code');
          return {
            word: (code ? code.textContent : '').trim(),
            top: q.top, bottom: q.bottom, left: q.left,
            shown: q.top >= shownTop - 0.5 && q.bottom <= shownBottom + 0.5 && q.bottom <= window.innerHeight + 0.5,
          };
        });
        return {
          innerH: Math.round(window.innerHeight), innerW: Math.round(window.innerWidth),
          boxBottom: Math.round(br.bottom),
          maxHeight: getComputedStyle(panel).maxHeight,
          panel: { top: Math.round(pr.top), bottom: Math.round(pr.bottom), h: Math.round(pr.height) },
          shownBottom: Math.round(shownBottom),
          scrolls: panel.scrollHeight > panel.clientHeight + 0.5,
          rows,
          notShown: rows.filter((r) => !r.shown).length,
          outsideWindow: rows.filter((r) => r.bottom > window.innerHeight + 0.5 || r.top < 0).length,
          partly: rows.filter((r) => r.top < window.innerHeight && r.bottom > window.innerHeight).length,
        };
      })()`;

      const atShort = async (tag, note, wantH) => {
        const shrink = osCall(proc.pid, -1, -1, dpr, { resizeOnly: true, resizeClientH: wantH });
        for (const line of shrink.lines) console.log(`  os: ${line}`);
        if (shrink.status !== 0 || !shrink.parsed.window_before) {
          notMeasured.push(`shape 14${tag}: the window was not made ${wantH}px of client height (${shrink.parsed.refusal || shrink.stderr || `exit ${shrink.status}`})`);
          console.log(`\n--- 14${tag} the list in ${wantH}px of window height: NOT MEASURED (the window was not made that tall) ---`);
          return;
        }
        if (!found) found = shrink.parsed.window_before;
        console.log(`\n--- 14${tag} the list in ${wantH}px of window height ${note} ---`);
        console.log(`  asked the window manager for ${wantH}px of client height; it gave client ${shrink.parsed.client_css}, outer ${shrink.parsed.resize_outer_px}`);
        await sleep(1200);
        const typed = await ev(TYPE(LONG));
        if (typed.err) throw new Error(`shape 14${tag}: ${typed.err}`);
        const ready = await ev(WAIT_ROWS(12));
        if (ready.err) throw new Error(`shape 14${tag}: ${ready.err}`);
        const fit = await ev(FIT);
        if (fit.err) throw new Error(`shape 14${tag}: ${fit.err}`);
        console.log(`  window content ${fit.innerW}x${fit.innerH}, box bottom css ${fit.boxBottom}, list ${fit.panel.top}..${fit.panel.bottom} (${fit.panel.h}px, max-height ${fit.maxHeight}), ${fit.rows.length} rows`);
        // Did the page really take the new size? If it did not, every point below is mapped against
        // a viewport that is not there, and a press aimed by it is not a measurement.
        const gaveH = Number(((shrink.parsed.client_css || '').split('x')[1] || '').trim());
        if (!Number.isFinite(gaveH) || Math.abs(fit.innerH - gaveH) > 8) {
          notMeasured.push(`shape 14${tag}: the window manager made the client ${shrink.parsed.client_css || '?'} and the page reports ${fit.innerH}px, so the page did not take the new window size and no point in it was pressed`);
          return;
        }
        console.log(`  options the list does not show at this scroll: ${fit.notShown}; the list scrolls: ${fit.scrolls}`);
        console.log(`  options drawn where the window is not: ${fit.outsideWindow}; cut by its bottom edge: ${fit.partly}`);
        if (fit.panel.bottom > fit.innerH + 0.5) {
          problems.push(`shape 14${tag}: the list ends at css ${fit.panel.bottom} while the window's content ends at ${fit.innerH}, so the bottom of the list hangs outside the window`);
        }
        if (fit.notShown > 0 && !fit.scrolls) {
          problems.push(`shape 14${tag}: ${fit.notShown} option(s) are drawn outside the list's own box and the list cannot scroll, so nothing reveals them`);
        }
        const whole = fit.rows.filter((r) => r.shown);
        if (!whole.length) {
          notMeasured.push(`shape 14${tag}: no option of the list is shown in full by the ${fit.innerH}px window, so there was nothing to press`);
          return;
        }
        const row = whole[whole.length - 1];
        await pressAt(
          `14${tag} real press, the lowest option a ${wantH}px window still shows in full`,
          'the last option inside the window must answer where it is drawn',
          LONG,
          () => ({ x: Math.round(row.left + 20), y: Math.round((row.top + row.bottom) / 2), word: row.word }),
          { wait: WAIT_ROWS(12) },
        );
      };

      try {
        await atShort('a', `— the app's own minimum, what a hand can drag it to`, MIN_H);
        await atShort('b', `— under that minimum, a size only a programmatic resize reaches`, BELOW_MIN_H);
      } catch (e) {
        notMeasured.push(`shape 14: the short window was not measured (${e && e.message ? e.message : e})`);
        console.log(`  NOT MEASURED (the short window was not measured: ${e && e.message ? e.message : e})`);
      } finally {
        // The tool checks its own put-back: it reads the window rect afterwards and exits 1 when the
        // window is not where it was found.
        if (found) {
          const back = osCall(proc.pid, -1, -1, dpr, { resizeOnly: true, restoreBounds: found });
          for (const line of back.lines) console.log(`  os: ${line}`);
          if (back.status !== 0) {
            notMeasured.push(`shape 14: the window was not put back to ${found} (${back.parsed.refusal || back.stderr || `exit ${back.status}`})`);
          }
          await sleep(900);
        } else {
          notMeasured.push('shape 14: the window was never resized, so there was nothing to put back');
        }
      }
    }

    await ev(TYPE(''));
  } finally {
    try {
      ws && ws.close();
    } catch {}
    try {
      execSync(`taskkill /PID ${proc.pid} /T /F`, { stdio: 'ignore' });
    } catch {
      /* already gone */
    }
    await new Promise((r) => setTimeout(r, 800));
    console.log(
      process.argv.includes('--keep')
        ? `scratch kept (--keep): ${SCRATCH}`
        : `scratch at end: ${removeScratch('end of run')}`,
    );
  }

  // ---------- 11: the panel as an area, read without pressing ----------
  console.log('\n=== 11 the panel as an area, point by point (the browser\'s own hit test) ===');
  if (!coverage) {
    console.log('NOT MEASURED: the geometry read never ran');
    notMeasured.push('shape 11: the geometry read never ran');
  } else {
    console.log(`list ${panel.w}x${panel.h} at css ${panel.x},${panel.y}; padding ${panel.padding}, row gap ${panel.gap}, radius ${panel.radius}, max-height ${panel.maxHeight}, overflow-y ${panel.overflowY}, scrollbar ${panel.scrollbarPx}px, scrolls ${panel.scrolls}`);
    console.log(`points sampled ${coverage.total}: on an option ${coverage.row}, inside the list on no option ${coverage.dead}, scrollbar band ${coverage.scrollbar}, hairline edge ${coverage.ring}, outside the drawn shape ${coverage.outsideShape}, outside the window ${coverage.offWindow}, hitting something else ${coverage.otherPoints} ${JSON.stringify(coverage.other)}`);
    for (const d of coverage.deadPoints) console.log(`  dead point css ${d.x},${d.y} hits ${d.node}`);
  }

  console.log('\n=== every shape, side by side ===');
  console.log('| shape | pointerdown | on at the press | pointerup | box | chips | tiles |');
  console.log('| --- | --- | --- | --- | --- | --- | --- |');
  for (const r of results) {
    console.log(`| ${r.name} | ${r.downNode} | ${JSON.stringify(r.downHighlight)} | ${r.upNode} | ${JSON.stringify(r.box)} | ${JSON.stringify(r.chips)} | ${r.tiles} |`);
  }
  if (selection.length) {
    console.log('\n| where the pointer is, no press | the list is on |');
    console.log('| --- | --- |');
    for (const s of selection) console.log(`| ${s.over} (css ${s.at}) | ${JSON.stringify(s.on)} |`);
  }

  for (const r of results) {
    const e = r.expect;
    if (e.row === true && !r.downInRow) {
      problems.push(`${r.name}: the press landed on ${JSON.stringify(r.downNode)}, which is not one of the options — the pointer was inside the list and took no word`);
    }
    if (e.row === true && r.downXY !== r.aimed) {
      problems.push(`${r.name}: the page saw the press at ${r.downXY} while it was aimed at ${r.aimed}, so CSS pixels do not map to screen pixels the way the page reports`);
    }
    // A dropdown names the option the pointer is on before the button comes back up. Measured on
    // the shipped build, no pointer press put any row on at all — the arrow keys did, so the list
    // had a keyboard choice and no pointer one, and a hand could not see which word its click
    // would take.
    if (e.row === true && r.downInRow) {
      const want = e.term || r.aimWord || null;
      if (r.downHighlight === null) {
        problems.push(`${r.name}: the press is on an option and no option is on, so the list shows nothing under the pointer before the button is released`);
      } else if (want && r.downHighlight !== want) {
        problems.push(`${r.name}: the press is on ${JSON.stringify(want)} while the list is on ${JSON.stringify(r.downHighlight)}`);
      }
    }
    if (e.band) {
      // The band is the list's own control: it moves the list, so it must not answer with a word
      // and it must not close the list it belongs to.
      if (r.box !== e.keepBox) {
        problems.push(`${r.name}: the box went from ${JSON.stringify(e.keepBox)} to ${JSON.stringify(r.box)} under a press on the list's own scrollbar band, so the band took a word`);
      }
      if (r.chips.join(' ') !== e.keepChips.join(' ')) {
        problems.push(`${r.name}: the chip row went from ${JSON.stringify(e.keepChips)} to ${JSON.stringify(r.chips)} under a press on the band, so the band took an option`);
      }
      if (r.rowsLeft === 0) {
        problems.push(`${r.name}: the list closed under a press on its own scrollbar band, so the band belongs to the page and not to the list`);
      }
      if (r.downInRow) {
        problems.push(`${r.name}: the press aimed at the band landed on an option (${JSON.stringify(r.downNode)}), so the band is not where the list draws it`);
      }
    }
    if (e.term) {
      if (r.box !== `${e.term} `) problems.push(`${r.name}: the box holds ${JSON.stringify(r.box)}, expected "${e.term} "`);
      if (r.chips.join(' ') !== e.term) problems.push(`${r.name}: the chip row reads ${JSON.stringify(r.chips)}, expected one chip ${JSON.stringify(e.term)}`);
      if (r.tiles !== 1) problems.push(`${r.name}: the grid shows ${r.tiles} tiles, expected the 1 item that carries ${e.term}`);
    }
    if (e.fromAimWord) {
      if (!r.aimWord) problems.push(`${r.name}: the aim point carried no word, so nothing was expected`);
      else if (r.box !== `${r.aimWord} `) problems.push(`${r.name}: the box holds ${JSON.stringify(r.box)}, expected the pressed row's word "${r.aimWord} "`);
      else if (r.chips.join(' ') !== r.aimWord || r.tiles !== 1) {
        problems.push(`${r.name}: box is "${r.box}" but the chip row reads ${JSON.stringify(r.chips)} and the grid shows ${r.tiles} tiles`);
      }
    }
    if (e.oneTerm) {
      if (r.chips.length !== 1) problems.push(`${r.name}: the chip row reads ${JSON.stringify(r.chips)}, expected exactly one term`);
      else if (r.box !== `${r.chips[0]} `) problems.push(`${r.name}: the box holds ${JSON.stringify(r.box)} while the one term is ${JSON.stringify(r.chips[0])}`);
      else if (r.tiles !== 1) problems.push(`${r.name}: the grid shows ${r.tiles} tiles for ${JSON.stringify(r.chips[0])}, expected 1`);
    }
    if (e.row === false && !(r.clickNode || '').startsWith('BUTTON.suggest')) {
      problems.push(`${r.name}: the node's own click landed on ${JSON.stringify(r.clickNode)}`);
    }
  }
  const key = (r) => `${r.downNode}|${r.downHighlight}|${r.upNode}|${r.box}|${r.chips.join(' ')}|${r.tiles}`;
  const pipe = results.filter((r) => /^[124] /.test(r.name));
  if (pipe.length === 3) {
    for (const r of pipe.slice(1)) {
      if (key(r) !== key(pipe[0])) {
        problems.push(`${r.name} took a different path from "${pipe[0].name}": ${key(r)} vs ${key(pipe[0])}`);
      }
    }
  }
  if (coverage && coverage.dead > 0) {
    problems.push(`shape 11: ${coverage.dead} of the list's ${coverage.total} points are inside it and hit no option, so part of the list is not pressable`);
  }
  if (coverage && coverage.otherPoints > 0) {
    problems.push(`shape 11: ${coverage.otherPoints} point(s) inside the list hit something else (${JSON.stringify(coverage.other)}), so a press there goes to the page behind the list`);
  }
  for (const s of selection) {
    if (s.on !== s.over) {
      problems.push(`shape 12: the pointer is over ${JSON.stringify(s.over)} (css ${s.at}) and the list is on ${JSON.stringify(s.on)}, so the pointer does not choose the option it is on`);
    }
  }
  for (const p of problems) console.log(`PROBLEM ${p}`);
  for (const n of notMeasured) console.log(`NOT MEASURED ${n}`);
  if (problems.length) return 1;
  if (notMeasured.length) return EXIT_NOT_MEASURED;
  console.log('\nOK: every point inside the list is an option, the list is on the option the pointer is on, and every press a hand can make leaves that option in the box.');
  return 0;
}

main()
  .then((code) => process.exit(code))
  .catch((e) => {
    if (e && e.code === 'EFOREIGN') {
      console.log(`NOT MEASURED: ${e.message}`);
      process.exit(EXIT_NOT_MEASURED);
    }
    console.error(`probe failed: ${e && e.stack ? e.stack : e}`);
    process.exit(3);
  });
