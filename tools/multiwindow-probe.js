// #22, measured: two windows on one vault. What the card asks for is "Tauri multi-window
// wiring, per-window view state, and one shared vault/job core", and all three are questions
// about the shipping runtime, not about Rust code that can be unit-tested: whether a second OS
// window really exists, whether it is really a second *page* (so its filter, scroll and viewer
// are its own), whether it really sees the same vault, and what the lock and panic paths do to
// a window nobody clicked on.
//
// How: the real release exe, copied into this probe's own scratch folder, run with a devtools
// port. `open_window` / `list_windows` / `close_window` are the app's own commands, called from
// inside a page the way the UI calls them. The vault is a throwaway this probe creates under its
// scratch folder, and the rows are two 1x1 PNGs it builds itself, so nothing here opens a real
// library. The panic tap is the real global hotkey, pressed by a PowerShell helper this probe
// writes into its own scratch folder and deletes with it, and window visibility is read from
// Win32 the same way `tools\panic-tap-test.ps1` reads it (visible, non-zero rect, not a tool
// window), counted per process id.
//
// One trap, measured the hard way on the first run: the devtools target list also carries an
// `about:blank` page that belongs to no window this app made, and a page like that has no
// `__TAURI_INTERNALS__` at all, so "the second target is the second window" is a guess. Every
// page this probe uses is chosen by asking it what it is - the window label, read inside the
// page - and a page with no `__TAURI_INTERNALS__` is not counted as a GoonFlow window.
//
// Safety: `tools/probe-guard.js` is asked first and this **refuses** if any GoonFlow lives
// outside the scratch folder. It kills only the process tree it spawned, by pid. It deletes only
// the folder it made. The panic tap is a real keystroke into whatever window has focus, so this
// probe asks for no other program to be focused, and it never holds the key down: holding it is
// the crypto-erase path, and this probe has a throwaway vault anyway.
//
//   node tools/multiwindow-probe.js               # all phases
//   node tools/multiwindow-probe.js --keep        # leave %TEMP%\goon-multiwindow-probe alone
//   node tools/multiwindow-probe.js --kill-foreign
//
// Exit codes: 0 every measured question held and nothing was skipped; 1 a measured question
// broke, or the run left a GoonFlow of its own running; 3 the probe itself broke; 4 **not
// measured** - it refused before anything started, or a question could not be answered.
const { spawn, execSync } = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const zlib = require('zlib');
const { assertNoForeignInstance } = require('./probe-guard');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target', 'release', 'GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-multiwindow-probe');
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'multiwindow-probe-not-a-real-passphrase';
const KEEP = process.argv.includes('--keep');

// Two 1x1 PNGs built here from bytes with Node's own deflate and crc32, so the fixture is
// self-evidently machine-made, carries nothing from anyone's library, and is **two different
// files**: identical bytes would test the vault's dedup instead of the window's view.
function png1x1(r, g, b) {
  const chunk = (type, data) => {
    const len = Buffer.alloc(4);
    len.writeUInt32BE(data.length);
    const tag = Buffer.from(type, 'latin1');
    const crc = Buffer.alloc(4);
    crc.writeUInt32BE(zlib.crc32(Buffer.concat([tag, data])) >>> 0);
    return Buffer.concat([len, tag, data, crc]);
  };
  const ihdr = Buffer.alloc(13);
  ihdr.writeUInt32BE(1, 0);
  ihdr.writeUInt32BE(1, 4);
  ihdr[8] = 8; // bit depth
  ihdr[9] = 2; // colour type: truecolour
  const scanline = Buffer.from([0, r, g, b]); // filter byte 0, then one RGB pixel
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', ihdr),
    chunk('IDAT', zlib.deflateSync(scanline)),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}
const PNG_A = png1x1(220, 30, 30);
const PNG_B = png1x1(30, 30, 220);

/** Prints a line and appends it to this run's own log inside its scratch folder, so a run
 *  that takes minutes can be read while it works. Node block-buffers piped stdout, which made the
 *  m103 run unreadable until it ended; the file is inside the folder this probe makes and is
 *  deleted with it unless --keep leaves it. */
const NL = String.fromCharCode(10);
function say(line) {
  process.stdout.write(line + NL);
  try {
    fs.appendFileSync(path.join(SCRATCH, 'run.log'), line + NL);
  } catch {
    /* before the scratch folder exists, or it went away: the console line is the record */
  }
}

const checks = [];
function report(name, state, detail) {
  checks.push({ name, state });
  say(`${state.toUpperCase().padEnd(13)} ${name}${detail ? ` - ${detail}` : ''}`);
}
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function freePort() {
  return new Promise((res, rej) => {
    const s = net.createServer();
    s.on('error', rej);
    s.listen(0, '127.0.0.1', () => {
      const p = s.address().port;
      s.close(() => res(p));
    });
  });
}

async function pageTargets(dbg) {
  try {
    const r = await fetch(`http://127.0.0.1:${dbg}/json/list`);
    return (await r.json()).filter((x) => x.type === 'page' && x.webSocketDebuggerUrl);
  } catch {
    return [];
  }
}

/** One devtools connection. `ev` runs an expression in that page and hands back the value.
 *  Both the connect and every command carry a deadline: measured 2026-12-20, a page whose app
 *  is wedged answers nothing, and a connection that is never answered leaves the run sitting
 *  there forever with no verdict to print. A deadline turns that into a failed line. */
async function attach(target, connectMs = 6000, commandMs = 15000) {
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res, rej) => {
    const to = setTimeout(() => rej(new Error(`devtools connect to ${target.url} took over ${connectMs} ms`)), connectMs);
    ws.addEventListener('open', () => {
      clearTimeout(to);
      res();
    });
    ws.addEventListener('error', () => {
      clearTimeout(to);
      rej(new Error(`devtools websocket failed for ${target.url}`));
    });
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
      const to = setTimeout(() => {
        pending.delete(id);
        rej(new Error(`${method} no answer within ${commandMs} ms`));
      }, commandMs);
      pending.set(id, {
        res: (v) => {
          clearTimeout(to);
          res(v);
        },
        rej: (e) => {
          clearTimeout(to);
          rej(e);
        },
      });
      ws.send(JSON.stringify({ id, method, params: params || {} }));
    });
  const ev = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error('page threw: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
    return r.result.value;
  };
  return {
    ev,
    send,
    close: () => {
      try {
        ws.close();
      } catch {
        /* already gone */
      }
    },
  };
}

/**
 * One connection per page target, for the whole run, reused. Measured the hard way on the
 * second run: a second connection to a page this run already holds neither opens nor fails, it
 * just sits there, so a poll that re-attached to every page each time hung the run with the app
 * alive and nothing printed. A target is answered once and remembered; a target that answers
 * nothing is reported, not waited on.
 */
const byTarget = new Map();
async function clientFor(target) {
  const held = byTarget.get(target.id);
  if (held) return held.client;
  const client = await attach(target);
  const rec = { client, url: target.url, targetId: target.id };
  byTarget.set(target.id, rec);
  return client;
}
function closeAllClients() {
  for (const rec of byTarget.values()) rec.client.close();
  byTarget.clear();
}

/**
 * Attaches to every page devtools can see and says what each one is. A page is a **GoonFlow
 * window** only if it answers `__TAURI_INTERNALS__.invoke` — that is the app's own page, and
 * anything else in the list cannot answer a single question about this app, so counting it as
 * "a window" would make a fake measurement of window count. Measured 2026-12-20: a window whose
 * page never left `about:blank` reports `readyState: complete` with an empty body, so every
 * page's own facts come back in the line and a page that is not the app is named there instead
 * of being quietly dropped.
 */
async function goonPages(dbg, want, seconds) {
  const rounds = Math.max(0, seconds * 4);
  let raw = [];
  let found = [];
  for (let i = 0; i <= rounds; i += 1) {
    const all = [];
    for (const t of await pageTargets(dbg)) {
      let client = null;
      try {
        client = await clientFor(t);
      } catch (e) {
        all.push({ client: null, url: t.url, label: null, goon: false, note: e.message });
        continue;
      }
      const probe = await client
        .ev(
          '(()=>{const I=window.__TAURI_INTERNALS__||{};const m=I.metadata||{};' +
            'const w=m.currentWebview||m.currentWindow||{};' +
            'return {invoke:!!I.invoke,label:w.label||null,href:String(location.href),' +
            'ready:document.readyState,body:document.body?document.body.innerHTML.length:-1,' +
            'title:document.title}})()',
        )
        .catch(() => null);
      if (!probe) {
        all.push({ client, url: t.url, label: null, goon: false, note: 'no answer within 15 s' });
        continue;
      }
      all.push({
        client,
        url: t.url,
        label: probe.label,
        goon: probe.invoke,
        href: probe.href,
        ready: probe.ready,
        body: probe.body,
        title: probe.title,
      });
    }
    raw = all.map(
      (p) =>
        `${String(p.href || p.url).slice(0, 46)} label=${p.label} tauri=${p.goon}` +
        ` ready=${p.ready} body=${p.body}${p.note ? ` (${p.note})` : ''}`,
    );
    found = all.filter((p) => p.goon);
    if (found.length >= want) break;
    if (i < rounds) await sleep(250);
  }
  return { pages: found, raw };
}

/** The app's own command, called from inside a page - the same path the UI uses. */
const inv = (cmd, args) =>
  `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args || {})}, {})`;

/**
 * Calls one of the app's commands and hands back the answer or the reason it did not answer.
 * Measured on the m103 run: a wedged app never answers a command, and a bare `await` there threw
 * out of the whole probe, so the run ended with "probe failed" instead of a line saying which
 * question the app refused to answer. A refused command is a **failed check**, not a broken run.
 */
async function call(page, cmd, args) {
  try {
    return { ok: true, value: await page.ev(inv(cmd, args)) };
  } catch (e) {
    return { ok: false, err: String((e && e.message) || e) };
  }
}

// A scratch vault plus two stored rows, made inside the page by the app's own commands.
const PAGE_SETUP = `(() => {
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const dir = ${JSON.stringify(VAULT)};
  const phrase = ${JSON.stringify(PASSPHRASE)};
  return (async () => {
    try { await inv('create_vault', { dir, passphrase: phrase }); } catch (e) { /* already there */ }
    try { await inv('attach_vault', { dir }); } catch (e) { /* already attached */ }
    let unlocked = false;
    let lastErr = '';
    for (let i = 0; i < 20 && !unlocked; i += 1) {
      try { await inv('unlock', { passphrase: phrase }); } catch (e) { lastErr = String(e); await sleep(300); continue; }
      unlocked = (await inv('app_status', {})).unlocked;
      if (!unlocked) await sleep(300);
    }
    if (!unlocked) return { unlocked, lastErr };
    const imports = [];
    for (const group of ${JSON.stringify([['a/one.png'], ['b/two.png']])}) {
      imports.push(await inv('import_image_files', { paths: group.map((p) => ${JSON.stringify(SCRATCH)} + '\\\\img\\\\' + p) }));
    }
    const status = await inv('app_status', {});
    const counts = await inv('kind_stats', {});
    return { unlocked, vaultRoot: status.vaultRoot, generation: status.generation, imports, counts };
  })();
})()`;

/** What one page can say about itself: its own DOM state, and what the core answers it. */
const PAGE_STATE = `(() => {
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  return (async () => {
    const status = await inv('app_status', {});
    const m = (window.__TAURI_INTERNALS__ || {}).metadata || {};
    const w = m.currentWebview || m.currentWindow || {};
    return {
      label: w.label || null,
      title: document.title,
      brand: text(document.querySelector('.brand')),
      topbar: !!document.querySelector('.topbar'),
      lockTitle: text(document.querySelector('.center-screen .card h1')),
      boxValue: (document.querySelector('.query-box') || {}).value ?? null,
      tiles: document.querySelectorAll('button.tile').length,
      windowButton: text([...document.querySelectorAll('button')].find((b) => text(b).startsWith('Window'))),
      unlocked: status.unlocked,
      vaultRoot: status.vaultRoot,
      generation: status.generation,
      counts: await inv('kind_stats', {}).catch(() => null),
    };
  })();
})()`;

/** Click the Media tab so this page shows its tiles. */
const PAGE_OPEN_MEDIA = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  const b = [...document.querySelectorAll('.tabs button')].find((x) => text(x).startsWith('Media'));
  if (!b) return { err: 'no Media tab in this page' };
  b.click();
  return { ok: true };
})()`;

/** Type into this page's own grammar box - per-window view state is what is being measured. */
const PAGE_TYPE = (text) => `(() => {
  const box = document.querySelector('.query-box');
  if (!box) return { err: 'no grammar box in this page' };
  box.value = ${JSON.stringify(text)};
  box.dispatchEvent(new Event('input', { bubbles: true }));
  return { ok: true, value: box.value };
})()`;

/** The Win32 helper: tap the global panic key, and count windows a person could see. Written by
 *  this probe into its own scratch folder and deleted with it. Same exclusion rules as
 *  `tools\panic-tap-test.ps1`: the single-instance plumbing window stays WS_VISIBLE and paints
 *  nothing, so counting it would make "hidden" impossible to measure. */
const TAP_PS = `param([int]$ProcId, [switch]$Tap)
$ErrorActionPreference = 'Stop'
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
using System.Collections.Generic;
public class MW {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, IntPtr extra);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc cb, IntPtr lParam);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowLongW(IntPtr h, int idx);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  public struct RECT { public int Left, Top, Right, Bottom; }
  public const uint UP = 2;
  public const int GWL_EXSTYLE = -20;
  public const int WS_EX_TOOLWINDOW = 0x00000080;
  public static void Tap() {
    keybd_event(0x11, 0, 0, IntPtr.Zero); keybd_event(0x12, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, 0, IntPtr.Zero);
    keybd_event(0x4C, 0, UP, IntPtr.Zero); keybd_event(0x12, 0, UP, IntPtr.Zero); keybd_event(0x11, 0, UP, IntPtr.Zero);
  }
  public static List<string> Seen(uint target) {
    var list = new List<string>();
    EnumWindows((h, l) => {
      uint pid; GetWindowThreadProcessId(h, out pid);
      if (pid == target) {
        var sb = new StringBuilder(256);
        int n = GetWindowTextW(h, sb, 256);
        if (n > 0 && IsWindowVisible(h)) {
          if ((GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) != 0) return true;
          RECT r; if (!GetWindowRect(h, out r)) return true;
          if ((r.Right - r.Left) <= 0 || (r.Bottom - r.Top) <= 0) return true;
          list.Add(sb.ToString(0, n));
        }
      }
      return true;
    }, IntPtr.Zero);
    return list;
  }
}
"@
if ($Tap) { [MW]::Tap(); Start-Sleep -Milliseconds 200 }
$seen = @([MW]::Seen($ProcId))
Write-Output ("SEEN {0} :: {1}" -f $seen.Count, ($seen -join ' | '))
`;

function seenCount(pid) {
  const out = execSync(
    `powershell -NoProfile -ExecutionPolicy Bypass -File "${path.join(SCRATCH, 'tap.ps1')}" -ProcId ${pid}`,
    { encoding: 'utf8' },
  );
  const m = /SEEN (\d+)/.exec(out);
  if (!m) throw new Error(`the Win32 helper answered nonsense: ${out.trim()}`);
  return { count: Number(m[1]), line: out.trim() };
}

function tapKey(pid) {
  execSync(
    `powershell -NoProfile -ExecutionPolicy Bypass -File "${path.join(SCRATCH, 'tap.ps1')}" -ProcId ${pid} -Tap`,
    { encoding: 'utf8' },
  );
}

/** Runs the Win32 visibility helper and turns its own failure into a value instead of an
 *  exception. Measured on the m104 run: the helper did not compile (the key-up flag was passed
 *  in the scan argument), the exception ended the whole run as "probe failed", and the run
 *  printed no line saying which question went unanswered. A broken helper is a **failed check**. */
function look(pid) {
  try {
    const r = seenCount(pid);
    return { ok: true, count: r.count, line: r.line };
  } catch (e) {
    return { ok: false, count: -1, line: 'the Win32 helper failed: ' + firstLine(e) };
  }
}

/** Presses and releases the global panic key once, the same way, for the same reason. */
function tap(pid) {
  try {
    tapKey(pid);
    return { ok: true };
  } catch (e) {
    return { ok: false, err: firstLine(e) };
  }
}

function firstLine(e) {
  return String((e && e.message) || e).split(String.fromCharCode(10))[0];
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

async function main() {
  if (!fs.existsSync(EXE)) {
    say(`NOT MEASURED no exe at ${EXE} (build it, or set GOON_PROBE_EXE)`);
    process.exitCode = 4;
    return;
  }
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  try {
    execSync('taskkill /IM GoonFlow.exe /F', { stdio: 'ignore' });
  } catch {
    /* nothing running */
  }
  await sleep(700);

  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(path.join(SCRATCH, 'img', 'a'), { recursive: true });
  fs.mkdirSync(path.join(SCRATCH, 'img', 'b'), { recursive: true });
  fs.writeFileSync(path.join(SCRATCH, 'img', 'a', 'one.png'), PNG_A);
  fs.writeFileSync(path.join(SCRATCH, 'img', 'b', 'two.png'), PNG_B);
  fs.writeFileSync(path.join(SCRATCH, 'tap.ps1'), TAP_PS);
  say(
    `scratch: ${SCRATCH} (two 1x1 PNGs of ${PNG_A.length} and ${PNG_B.length} B, built by this probe, ` +
      `${PNG_A.equals(PNG_B) ? 'IDENTICAL - the run is wrong' : 'different bytes'})`,
  );

  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);
  const dbg = await freePort();
  const proc = spawn(copy, [], {
    cwd: SCRATCH,
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${dbg}` },
    detached: true,
    stdio: 'ignore',
  });
  proc.unref();

  // Each page's devtools connection is held in `byTarget` for the whole run and reused, so the
  // pages a poll finds are used through the connection they already have and nothing is
  // re-attached. Measured on the second run: a second connection to a page that is already held
  // neither opens nor fails, it just sits there, and that hung the run with the app alive.
  const clientOf = (p) => p.client;
  let failures = 0;
  let secondPid = null;
  // Every extra copy of the exe this run starts (phase 4b and phase 8b both launch one). Each is
  // supposed to hand off and exit; a copy that did not must not outlive the run.
  const extraPids = [];
  try {
    const first = await goonPages(dbg, 1, 60);
    if (!first.pages.length) {
      throw new Error(`devtools port ${dbg} never reported a page that is a GoonFlow window:\n  ${first.raw.join('\n  ')}`);
    }
    const a = clientOf(first.pages[0]);
    say(`page 1: ${first.pages[0].href} label=${first.pages[0].label} (devtools :${dbg}, pid ${proc.pid})`);
    say(`targets at start: ${first.raw.join(' ;; ')}`);

    // --- 1. before anything: the app has exactly the window its config made -------------
    const w0 = await a.ev(inv('list_windows'));
    if (w0.length === 1 && w0[0].label === 'main') {
      report(
        'one window before',
        'pass',
        `label ${w0[0].label}, ${w0[0].width}x${w0[0].height} at ${w0[0].x},${w0[0].y}, visible=${w0[0].visible}`,
      );
    } else {
      report('one window before', 'fail', JSON.stringify(w0));
      failures += 1;
    }

    // --- 2. open_window: a second window, and a second page ----------------------------
    const makeW = await call(a, 'open_window');
    const listW = await call(a, 'list_windows');
    const w1 = listW.ok ? listW.value : [];
    const newInfo = makeW.ok ? makeW.value : { label: null };
    const whyW = makeW.ok ? (listW.ok ? '' : ` - list_windows refused: ${listW.err}`) : ` - open_window refused: ${makeW.err}`;
    if (w1.length === 2 && newInfo.label === 'flow-2') {
      report(
        'open_window makes a second window',
        'pass',
        `${newInfo.label} at ${newInfo.x},${newInfo.y} ${newInfo.width}x${newInfo.height}, placed=${newInfo.placed}, monitor=${JSON.stringify(newInfo.monitor)}`,
      );
    } else {
      report('open_window makes a second window', 'fail', `list ${JSON.stringify(w1)} new ${JSON.stringify(newInfo)}${whyW}`);
      failures += 1;
    }
    const two = await goonPages(dbg, 2, 20);
    if (two.pages.length >= 2) {
      report('two windows are two pages', 'pass', `${two.pages.length} GoonFlow page(s): ${two.raw.join(' ;; ')}`);
    } else {
      report('two windows are two pages', 'fail', `${two.pages.length} GoonFlow page(s) after 5 s: ${two.raw.join(' ;; ')}`);
      failures += 1;
    }
    let b = null;
    const other = two.pages.find((p) => p.label && p.label !== 'main');
    // #27 beside #22: a second window wearing a different title is the same tell as one
    // wearing the brand, so the window titles are compared, not just the page markup.
    const titles = w1.map((x) => `${x.label}=${JSON.stringify(x.title)}`).join(' ');
    if (w1.length < 2) {
      // A comparison of one window proves nothing about the second one, and an `every` over an
      // empty list is true, so the missing window is said rather than passed (#80's family).
      report('every window carries the same title', 'not measured', `${w1.length} window(s) to compare: ${titles || 'none'}`);
    } else if (w1.every((x) => x.title === w1[0].title)) {
      report('every window carries the same title', 'pass', titles);
    } else {
      report('every window carries the same title', 'fail', titles);
      failures += 1;
    }
    // The second page's own view is compared **after** the vault is open (phase 3): before that
    // both pages show the same "create your vault" screen, so asking them whether they are the
    // app's shell there measured nothing about the second window.
    if (other) b = clientOf(other);

    // --- 3. one vault core: rows made in page 1 are in page 2 --------------------------
    const setup = await a.ev(PAGE_SETUP);
    if (!setup.unlocked) throw new Error(`the scratch vault would not open: ${setup.lastErr}`);
    const root = String(setup.vaultRoot || '');
    if (root.replace(/[\\/]+$/, '').toLowerCase() !== VAULT.replace(/[\\/]+$/, '').toLowerCase()) {
      throw new Error(`the running app's vault is ${JSON.stringify(root)}, not the throwaway ${VAULT}`);
    }
    say(`vault ${JSON.stringify(root)} unlocked, imports ${JSON.stringify(setup.imports)}, counts ${JSON.stringify(setup.counts)}`);
    // Re-read both pages so neither is showing a state from before the rows existed.
    await a.send('Page.reload', { ignoreCache: true }).catch(() => {});
    if (b) await b.send('Page.reload', { ignoreCache: true }).catch(() => {});
    await sleep(3500);
    if (b) {
      const sa = await a.ev(PAGE_STATE);
      const sb = await b.ev(PAGE_STATE);
      if (sa.topbar && sb.topbar && sa.brand && sb.brand && sa.label !== sb.label && sa.title === sb.title) {
        report(
          'the second page is the app, with its own label',
          'pass',
          `${sa.label} / ${sb.label}, both titles ${JSON.stringify(sa.title)}, brand ${JSON.stringify(sa.brand)}`,
        );
      } else {
        report('the second page is the app, with its own label', 'fail', JSON.stringify({ sa, sb }));
        failures += 1;
      }
      if (sa.unlocked && sb.unlocked && sa.vaultRoot === sb.vaultRoot && sa.generation === sb.generation) {
        report(
          'both windows answer for one vault core',
          'pass',
          `${sa.vaultRoot}, generation ${sa.generation}, counts ${JSON.stringify(sb.counts)}`,
        );
      } else {
        report('both windows answer for one vault core', 'fail', JSON.stringify({ a: sa, b: sb }));
        failures += 1;
      }
      const om = await b.ev(PAGE_OPEN_MEDIA);
      await sleep(1500);
      const s2 = await b.ev(PAGE_STATE);
      if (!om.err && s2.tiles === 2) {
        report('a row stored in one window shows in the other', 'pass', `${s2.tiles} tiles in ${sb.label}`);
      } else {
        report('a row stored in one window shows in the other', 'fail', `${JSON.stringify(om)} tiles=${s2.tiles}`);
        failures += 1;
      }

      // --- 4. per-window view state --------------------------------------------------
      await a.ev(PAGE_OPEN_MEDIA);
      await sleep(800);
      const typed = await a.ev(PAGE_TYPE('tag:zzz-no-such-tag'));
      await sleep(1500);
      const sa2 = await a.ev(PAGE_STATE);
      const sb2 = await b.ev(PAGE_STATE);
      if (sa2.boxValue === 'tag:zzz-no-such-tag' && sb2.boxValue === '' && sa2.tiles !== sb2.tiles) {
        report(
          'view state is per-window',
          'pass',
          `${sa.label} box ${JSON.stringify(sa2.boxValue)} tiles ${sa2.tiles} | ${sb.label} box empty tiles ${sb2.tiles}`,
        );
      } else {
        report('view state is per-window', 'fail', `${JSON.stringify(typed)} a=${JSON.stringify(sa2)} b=${JSON.stringify(sb2)}`);
        failures += 1;
      }
      if (sa2.windowButton.startsWith('Window')) {
        report('the shell says how many windows there are', 'pass', `${sa.label} button reads ${JSON.stringify(sa2.windowButton)}`);
      } else {
        report('the shell says how many windows there are', 'fail', `button reads ${JSON.stringify(sa2.windowButton)}`);
        failures += 1;
      }
    } else {
      for (const n of [
        'the second page is the app, with its own label',
        'both windows answer for one vault core',
        'a row stored in one window shows in the other',
        'view state is per-window',
        'the shell says how many windows there are',
      ]) {
        report(n, 'not measured', 'no page answered as a second window');
      }
    }

    // --- 4b. a second launch on an unlocked vault: one more window --------------------
    // #22's reported gap, from the running app: running the exe again — and middle-clicking the
    // taskbar icon, which is the shell asking for another instance — was expected to open another
    // window and did not. The card's own path (the *Window button) always worked. This measures
    // the half a probe can reach: the same exe, launched a second time, while this vault is open.
    const wBefore4b = await call(a, 'list_windows');
    const had = wBefore4b.ok ? wBefore4b.value : [];
    const seenBefore4b = look(proc.pid);
    const relaunch = spawn(copy, [], { cwd: SCRATCH, detached: true, stdio: 'ignore' });
    relaunch.unref();
    extraPids.push(relaunch.pid);
    let handedOff = false;
    let grew = had;
    for (let i = 0; i < 30; i += 1) {
      if (!alive(relaunch.pid)) handedOff = true;
      const l = await call(a, 'list_windows');
      if (l.ok) grew = l.value;
      if (handedOff && grew.length > had.length) break;
      await sleep(500);
    }
    const seenAfter4b = look(proc.pid);
    const fresh = grew.filter((w) => !had.some((o) => o.label === w.label));
    const labels = (xs) => (xs.map((w) => w.label).join(',') || 'none');
    if (handedOff && grew.length === had.length + 1 && fresh.length === 1) {
      report(
        'a second launch on an unlocked vault opens another window',
        'pass',
        `second pid ${relaunch.pid} exited, windows ${labels(had)} -> ${labels(grew)}, visible ${seenBefore4b.count} -> ${seenAfter4b.count}, ` +
          `${fresh[0].label} at ${fresh[0].x},${fresh[0].y} ${fresh[0].width}x${fresh[0].height} placed=${fresh[0].placed} monitor=${JSON.stringify(fresh[0].monitor)}`,
      );
    } else {
      report(
        'a second launch on an unlocked vault opens another window',
        'fail',
        `second pid ${relaunch.pid} handed off=${handedOff}, windows ${JSON.stringify(had)} -> ${JSON.stringify(grew)}, visible ${seenBefore4b.line} -> ${seenAfter4b.line}${wBefore4b.ok ? '' : `: list_windows refused (${wBefore4b.err})`}`,
      );
      failures += 1;
    }
    if (fresh.length !== 1) {
      report(
        'the window a second launch made is the app on the same vault',
        'not measured',
        `no second-launch window to ask (windows now ${labels(grew)})`,
      );
    } else {
      let pages4b = await goonPages(dbg, 0, 0);
      let np = pages4b.pages.find((p) => p.label === fresh[0].label);
      for (let i = 0; i < 20 && !np; i += 1) {
        await sleep(500);
        pages4b = await goonPages(dbg, 0, 0);
        np = pages4b.pages.find((p) => p.label === fresh[0].label);
      }
      if (!np) {
        report(
          'the window a second launch made is the app on the same vault',
          'not measured',
          `no page answered as ${fresh[0].label}: ${pages4b.raw.join(' ;; ')}`,
        );
      } else {
        const nc = clientOf(np);
        // A window a second launch made is still booting when devtools first reports it, so the
        // page is waited for rather than assumed: its own shell is what answers.
        let sn = await nc.ev(PAGE_STATE).catch((e) => ({ err: String(e) }));
        for (let i = 0; i < 16 && !(sn.topbar && sn.unlocked); i += 1) {
          await sleep(500);
          sn = await nc.ev(PAGE_STATE).catch((e) => ({ err: String(e) }));
        }
        const openMediaN = await nc.ev(PAGE_OPEN_MEDIA).catch((e) => ({ err: String(e) }));
        await sleep(1500);
        sn = await nc.ev(PAGE_STATE).catch((e) => ({ err: String(e) }));
        const saNow = await a.ev(PAGE_STATE).catch((e) => ({ err: String(e) }));
        if (
          sn.label === fresh[0].label &&
          sn.topbar &&
          sn.unlocked &&
          sn.vaultRoot === saNow.vaultRoot &&
          sn.generation === saNow.generation &&
          sn.tiles === 2 &&
          sn.boxValue !== saNow.boxValue
        ) {
          report(
            'the window a second launch made is the app on the same vault',
            'pass',
            `${sn.label} brand ${JSON.stringify(sn.brand)}, tiles ${sn.tiles} (both rows made in ${saNow.label}), same vaultRoot and generation ${sn.generation}, ` +
              `its own box ${JSON.stringify(sn.boxValue)} while ${saNow.label} still holds ${JSON.stringify(saNow.boxValue)}${openMediaN.err ? ` (Media tab: ${openMediaN.err})` : ''}`,
          );
        } else {
          report(
            'the window a second launch made is the app on the same vault',
            'fail',
            `${JSON.stringify(sn)} vs ${JSON.stringify(saNow)}${openMediaN.err ? ` (Media tab: ${openMediaN.err})` : ''}`,
          );
          failures += 1;
        }
      }
      // Put the run back the way phases 5-9 expect it: the window this phase made goes away, and
      // the count is waited for rather than assumed, so phase 5 does not measure a leftover.
      const closeN = await call(a, 'close_window', { label: fresh[0].label });
      let backTo = grew.length;
      for (let i = 0; i < 20; i += 1) {
        const l = await call(a, 'list_windows');
        backTo = l.ok ? l.value.length : backTo;
        if (backTo <= had.length) break;
        await sleep(500);
      }
      say(
        `4b cleanup: close_window ${fresh[0].label} -> ${closeN.ok ? closeN.value : `refused (${closeN.err})`}, ` +
          `windows ${grew.length} -> ${backTo} (phase 5 expects ${had.length} before it closes one)`,
      );
    }

    // --- 5. close_window: one goes, the app lives -------------------------------------
    const closeR = await call(a, 'close_window', { label: 'flow-2' });
    await sleep(2000);
    const afterClose = await goonPages(dbg, 0, 0);
    const listL = await call(a, 'list_windows');
    const wl = listL.ok ? listL.value : [];
    const closed = closeR.ok ? closeR.value : `refused (${closeR.err})`;
    if (closed === 1 && wl.length === 1 && afterClose.pages.length === 1 && alive(proc.pid)) {
      report(
        'close_window closes one and the app lives',
        'pass',
        `returned ${closed}, windows now ${wl.length}, pages now ${afterClose.pages.length} (${afterClose.pages.map((p) => p.label).join(',')})`,
      );
    } else {
      report(
        'close_window closes one and the app lives',
        'fail',
        `returned ${closed}, windows ${JSON.stringify(wl)}, pages ${afterClose.raw.join(' ;; ')}, alive=${alive(proc.pid)}`,
      );
      failures += 1;
    }

    // --- 6. locking closes the extra window, and its page really goes -----------------
    const open2 = await call(a, 'open_window');
    const t2 = await goonPages(dbg, 2, 20);
    const other2 = t2.pages.find((p) => p.label && p.label !== 'main');
    if (!other2) {
      report(
        'locking closes the extra window',
        'not measured',
        `no page answered as a second window (open_window ${open2.ok ? 'answered' : `refused: ${open2.err}`}); ${t2.raw.join(' ;; ')}`,
      );
    } else {
      const c = clientOf(other2);
      await c.ev('window.__mwprobe = "live"; 1');
      const marker = await c.ev('window.__mwprobe');
      const lockR = await call(a, 'lock');
      let left = [];
      let pages = { pages: [], raw: [] };
      for (let i = 0; i < 40; i += 1) {
        left = await a.ev(inv('list_windows')).catch(() => []);
        pages = await goonPages(dbg, 0, 0);
        if (left.length === 1 && pages.pages.length === 1) break;
        await sleep(500);
      }
      const lock = await a.ev(PAGE_STATE).catch((e) => ({ lockTitle: `page 1 answered nothing: ${String((e && e.message) || e)}` }));
      if (lockR.ok && marker === 'live' && left.length === 1 && pages.pages.length === 1 && /Vault locked/.test(lock.lockTitle)) {
        report(
          'locking closes the extra window',
          'pass',
          `the page carried ${JSON.stringify(marker)} before the lock, windows now ${left.length}, pages now ${pages.pages.length}, page 1 shows ${JSON.stringify(lock.lockTitle)}`,
        );
      } else {
        report(
          'locking closes the extra window',
          'fail',
          `marker ${JSON.stringify(marker)}, lock ${lockR.ok ? 'answered' : `refused: ${lockR.err}`}, windows ${JSON.stringify(left)}, pages ${pages.raw.join(' ;; ')}, page 1 ${JSON.stringify(lock.lockTitle)}`,
        );
        failures += 1;
      }
    }

    // --- 7. the panic tap: nothing visible, and one window when it comes back ----------
    await call(a, 'unlock', { passphrase: PASSPHRASE });
    await call(a, 'open_window');
    await sleep(2500);
    const listT = await call(a, 'list_windows');
    const wTwo = listT.ok ? listT.value : [];
    if (wTwo.length < 2) {
      report(
        'the panic tap hides everything, the second tap brings one window back',
        'not measured',
        `only ${wTwo.length} window(s) to hide${listT.ok ? '' : `: list_windows refused (${listT.err})`}: ${JSON.stringify(wTwo)}`,
      );
    } else {
      const beforeTap = look(proc.pid);
      const tap1 = tap(proc.pid);
      await sleep(2500);
      const afterTap = look(proc.pid);
      const wAfterTap = await a.ev(inv('list_windows'));
      const tap2 = tap(proc.pid);
      await sleep(2000);
      const backTap = look(proc.pid);
      const wBack = await a.ev(inv('list_windows'));
      if (
        tap1.ok &&
        tap2.ok &&
        beforeTap.ok &&
        afterTap.ok &&
        backTap.ok &&
        beforeTap.count >= 2 &&
        afterTap.count === 0 &&
        wAfterTap.length === 1 &&
        backTap.count === 1 &&
        wBack.length === 1
      ) {
        report(
          'the panic tap hides everything, the second tap brings one window back',
          'pass',
          `${beforeTap.count} visible -> ${afterTap.count} (windows ${wAfterTap.length}) -> ${backTap.count} (windows ${wBack.length})`,
        );
      } else {
        report(
          'the panic tap hides everything, the second tap brings one window back',
          'fail',
          `taps ${tap1.ok && tap2.ok ? 'pressed' : `refused (${tap1.err || tap2.err})`} / ${beforeTap.line} -> ${afterTap.line} / windows ${JSON.stringify(wAfterTap)} -> ${backTap.line} / windows ${JSON.stringify(wBack)}`,
        );
        failures += 1;
      }
      }

    // --- 8. with no configured window: the other one lives, and a lock reloads it -----
    await call(a, 'unlock', { passphrase: PASSPHRASE });
    // Phase 7's panic tap closed the extra window on its way out — that is what it measured — so
    // the window this phase wants has to be opened again first. Asking devtools for a second page
    // without opening one is how the m105 run came back "not measured".
    const open4 = await call(a, 'open_window');
    await sleep(2000);
    const t4 = await goonPages(dbg, 2, 20);
    const other4 = t4.pages.find((p) => p.label && p.label !== 'main');
    if (!other4) {
      report(
        'with no configured window the other one lives, and a lock reloads it',
        'not measured',
        `no page answered as a second window (open_window ${open4.ok ? 'answered' : `refused: ${open4.err}`}); ${t4.raw.join(' ;; ')}`,
      );
      report('closing the last window quits the app', 'not measured', 'no window left to close from');
    } else {
      const d = clientOf(other4);
      await d.ev('window.__mwprobe = "live"; 1');
      const closeMainR = await call(d, 'close_window', { label: 'main' });
      const closedMain = closeMainR.ok ? closeMainR.value : `refused (${closeMainR.err})`;
      await sleep(2000);
      const solo = await d.ev(PAGE_STATE);
      const wSolo = await d.ev(inv('list_windows'));
      if (closedMain === 1 && solo.unlocked && wSolo.length === 1 && alive(proc.pid)) {
        report(
          'closing the configured window leaves the other one working',
          'pass',
          `${wSolo[0].label}, unlocked=${solo.unlocked}, process alive`,
        );
      } else {
        report(
          'closing the configured window leaves the other one working',
          'fail',
          `closed=${closedMain} state=${JSON.stringify(solo)} windows=${JSON.stringify(wSolo)} alive=${alive(proc.pid)}`,
        );
        failures += 1;
      }
      // No configured window left: a lock must not quit the app, and it must still take the
      // decrypted page state away. So the visible window is reloaded, and the proof the old page
      // is gone is the marker the probe set on it.
      const lock8 = await call(d, 'lock');
      let reloaded = null;
      let wLock = [];
      let stLock = null;
      for (let i = 0; i < 40; i += 1) {
        reloaded = await d.ev('window.__mwprobe').catch(() => 'unreadable');
        wLock = await d.ev(inv('list_windows')).catch(() => []);
        stLock = await d.ev(PAGE_STATE).catch(() => null);
        if ((reloaded === undefined || reloaded === 'unreadable') && stLock && /Vault locked/.test(stLock.lockTitle)) break;
        await sleep(500);
      }
      const gone = reloaded === undefined || reloaded === 'unreadable';
      if (gone && wLock.length === 1 && stLock && /Vault locked/.test(stLock.lockTitle)) {
        report(
          'a lock with no configured window reloads the visible one instead of quitting',
          'pass',
          `the marker reads ${JSON.stringify(reloaded)} (the page it was set on is gone), windows ${wLock.length}, page shows ${JSON.stringify(stLock.lockTitle)}`,
        );
      } else {
        report(
          'a lock with no configured window reloads the visible one instead of quitting',
          'fail',
          `marker ${JSON.stringify(reloaded)}, lock ${lock8.ok ? 'answered' : `refused: ${lock8.err}`}, windows ${JSON.stringify(wLock)}, state ${JSON.stringify(stLock)}`,
        );
        failures += 1;
      }
      // The panic paths must work with no "main" for them to find.
      const beforeAlone = look(proc.pid);
      const tap3 = tap(proc.pid);
      await sleep(2500);
      const afterAlone = look(proc.pid);
      const tap4 = tap(proc.pid);
      await sleep(2000);
      const backAlone = look(proc.pid);
      if (tap3.ok && tap4.ok && beforeAlone.ok && afterAlone.ok && backAlone.ok && beforeAlone.count === 1 && afterAlone.count === 0 && backAlone.count === 1) {
        report('the panic tap works with no configured window', 'pass', `${beforeAlone.count} -> ${afterAlone.count} -> ${backAlone.count} visible`);
      } else {
        report('the panic tap works with no configured window', 'fail', `${beforeAlone.line} / ${afterAlone.line} / ${backAlone.line}`);
        failures += 1;
      }

      // --- 8b. a second launch with no configured window: hand off, reveal -------------
      // The single-instance callback used to look for the label "main" and show it. With the
      // configured window gone there is nothing of that name to find, so this asks whether a
      // second launch still hands off (one process left) and still brings a window back. It is
      // also the **locked** half of #22's second-launch rule: the vault is locked here (phase 8
      // locked it), so the launch must reveal and add nothing — a second setup box or a second
      // lock screen answers nothing.
      const second = spawn(copy, [], { cwd: SCRATCH, detached: true, stdio: 'ignore' });
      secondPid = second.pid;
      extraPids.push(second.pid);
      second.unref();
      let secondGone = false;
      for (let i = 0; i < 20; i += 1) {
        if (!alive(second.pid)) {
          secondGone = true;
          break;
        }
        await sleep(500);
      }
      const revealed = look(proc.pid);
      const wRevealed = await d.ev(inv('list_windows')).catch(() => null);
      if (secondGone && revealed.ok && revealed.count === 1 && Array.isArray(wRevealed) && wRevealed.length === 1) {
        report(
          'a second launch with no vault open reveals, and adds no window',
          'pass',
          `second pid ${second.pid} exited, first pid ${proc.pid} shows ${revealed.count} visible window, list_windows ${labels(wRevealed)} on a locked vault`,
        );
      } else {
        report(
          'a second launch with no vault open reveals, and adds no window',
          'fail',
          `second pid ${second.pid} alive=${!secondGone}, ${revealed.line}, list_windows ${JSON.stringify(wRevealed)}`,
        );
        failures += 1;
      }

      // --- 9. closing the last window: does the app go, or keep a headless vault? -----
      // With extra windows, "the last window" is no longer the one the config made, so the
      // question has to be asked: a process that outlives its last window would keep the
      // vault open, the jobs running and the companion port listening with nothing on screen.
      const wEnd = await d.ev(inv('list_windows')).catch(() => []);
      for (const w of wEnd) {
        await d.ev(inv('close_window', { label: w.label })).catch(() => {});
        await sleep(700);
      }
      let exited = false;
      for (let i = 0; i < 20; i += 1) {
        if (!alive(proc.pid)) {
          exited = true;
          break;
        }
        await sleep(500);
      }
      if (exited) {
        report('closing the last window quits the app', 'pass', `pid ${proc.pid} gone within 10 s of the last close (${wEnd.map((w) => w.label).join(',')})`);
      } else {
        report('closing the last window quits the app', 'fail', `pid ${proc.pid} still alive 10 s after closing ${wEnd.map((w) => w.label).join(',')}`);
        failures += 1;
      }
    }

    report(
      'an extra window can open a native folder picker',
      'not measured',
      'the dialog is a native modal this probe cannot drive; capabilities/default.json lists "flow-*" beside "main", which is a file, not a click',
    );
    report(
      'middle-click on the taskbar icon opens another window',
      'not measured',
      'the taskbar belongs to the Windows shell and this probe has no way to press a middle-click. The hand-off a middle-click asks for is the second launch measured in phase 4b, which now opens a window; whether the shell was asked, and what it did, was not measured here',
    );
  } finally {
    closeAllClients();
    // Windows has no process groups: kill the tree this probe spawned, by its pid, and say what
    // is left. Same lesson webview-range-probe.js records.
    try {
      execSync(`taskkill /T /F /PID ${proc.pid}`, { stdio: 'ignore' });
    } catch {
      /* already gone */
    }
    // The handoff test launched a second copy of the same exe. It is supposed to exit by
    // itself; if it did not, this run must not be the thing that leaves it running.
    if (secondPid) {
      try {
        execSync(`taskkill /T /F /PID ${secondPid}`, { stdio: 'ignore' });
      } catch {
        /* already gone */
      }
    }
    for (const pid of extraPids) {
      try {
        execSync(`taskkill /T /F /PID ${pid}`, { stdio: 'ignore' });
      } catch {
        /* already gone */
      }
    }
    await sleep(1200);
    let left = '';
    try {
      left = execSync('tasklist /FI "IMAGENAME eq GoonFlow.exe" /FO CSV /NH', { encoding: 'utf8' }).trim();
    } catch {
      /* none */
    }
    if (left && /GoonFlow\.exe/i.test(left)) {
      report('the run leaves no GoonFlow of its own', 'fail', left.split('\n').length + ' still listed: ' + left);
      failures += 1;
    } else {
      report('the run leaves no GoonFlow of its own', 'pass', 'tasklist names none');
    }
    if (KEEP) {
      say(`kept scratch: ${SCRATCH}`);
    } else {
      fs.rmSync(SCRATCH, { recursive: true, force: true });
      say(`removed scratch: ${SCRATCH} (exists=${fs.existsSync(SCRATCH)})`);
    }
  }

  const passed = checks.filter((c) => c.state === 'pass').length;
  const failed = checks.filter((c) => c.state === 'fail').length;
  const notMeasured = checks.filter((c) => c.state === 'not measured').length;
  say(`\nchecks: ${passed} passed, ${failed} failed, ${notMeasured} not measured`);
  if (failures) {
    say('VERDICT: FAILED - a measured question did not hold');
    process.exitCode = 1;
  } else if (notMeasured) {
    say('VERDICT: NOT MEASURED - something this run could not answer');
    process.exitCode = 4;
  } else {
    say('VERDICT: all measured questions held');
    process.exitCode = 0;
  }
}

main().catch((e) => {
  console.error('probe failed: ' + (e && e.stack ? e.stack : e));
  process.exitCode = 3;
});
