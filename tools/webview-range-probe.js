// #79 step 2, measured: does the webview that plays this app's video ask for bytes **in
// ranges**, and what does a seek cost when the server behind it does not answer 206?
//
// Why: the card decides between two transports for media bytes — a Tauri protocol handler, or
// the loopback port the companion already owns. Both are only worth building if WebView2
// really sends `Range` and really handles `206 Partial Content`; and #79 point 4 claims hosts
// answer `206` even when they never advertise `Accept-Ranges`. No Rust test can see this, and
// the app today hands the player one whole-file base64 `data:` URL, so nothing in the app
// exercises it. This measures it in the shipping runtime: the real debug exe, its own WebView2,
// an element the app never creates, and a loopback server this probe started.
//
// What is measured is **loopback http**, because that transport exists to be pointed at. A
// custom Tauri media scheme does not exist in this app yet, so its range behaviour is **not
// measured** here, and TESTING says so rather than assuming it is the same.
//
// Fixture: a synthetic 180 s PCM WAV written from bytes by this file (220 Hz hum, a click every
// ten seconds). WAV because a valid one needs no encoder, so the fixture is self-evidently
// machine-made and carries nothing from anyone's library. `<audio>` because byte serving and
// seeking are the same mechanism `<video>` uses.
//
// Safety: the exe runs as a copy in %TEMP%\goon-webview-range-probe with its own data folder,
// so no real vault is opened and nothing is written outside the scratch folder. It asks
// `tools/probe-guard.js` first and **refuses** if any GoonFlow lives outside that folder.
//
//   node tools/webview-range-probe.js              # all three cases
//   node tools/webview-range-probe.js --keep       # leave the scratch folder alone
//   node tools/webview-range-probe.js --kill-foreign
//
// Exit codes: 0 every case passed; 1 a case broke, or the run left a GoonFlow instance
// of its own running; 3 the probe itself failed; 4 **not measured** - it refused before
// anything started.
const { spawn, execSync } = require('child_process');
const fs = require('fs');
const http = require('http');
const net = require('net');
const os = require('os');
const path = require('path');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-webview-range-probe');

/** 8 kHz mono PCM16 is 16 KB a second, so 180 s is 2.88 MB: big enough that "the whole file"
 *  and "one range" are numbers a mile apart, small enough to serve from memory. */
const RATE = 8000;
const SECONDS = 180;
const DATA_BYTES = SECONDS * RATE * 2;
const WAV_BYTES = 44 + DATA_BYTES;

/** Three server manners, because the claim is about what the *host* does. */
const CASES = [
  { name: 'advertised', advertise: true, honour: true },
  { name: 'silent-206', advertise: false, honour: true },
  { name: 'no-range', advertise: false, honour: false },
];

// ---------- the fixture: a WAV written from bytes, no encoder involved ----------
function wavBytes() {
  const head = Buffer.alloc(44);
  head.write('RIFF', 0);
  head.writeUInt32LE(36 + DATA_BYTES, 4);
  head.write('WAVE', 8);
  head.write('fmt ', 12);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20); // PCM
  head.writeUInt16LE(1, 22); // mono
  head.writeUInt32LE(RATE, 24);
  head.writeUInt32LE(RATE * 2, 28);
  head.writeUInt16LE(2, 32);
  head.writeUInt16LE(16, 34);
  head.write('data', 36);
  head.writeUInt32LE(DATA_BYTES, 40);
  const body = Buffer.alloc(DATA_BYTES);
  for (let n = 0; n < DATA_BYTES / 2; n += 1) {
    const t = n / RATE;
    const click = n % (RATE * 10) < 200 ? 0.35 : 0;
    const v = 0.25 * Math.sin(2 * Math.PI * 220 * t) + click;
    body.writeInt16LE(Math.round(Math.max(-1, Math.min(1, v)) * 32767), n * 2);
  }
  return Buffer.concat([head, body]);
}

/** `bytes=1200-` / `bytes=-500` / `bytes=0-2047`; null when the header is absent or shaped
 *  differently, which is what the no-range case is for. */
function rangeStart(header) {
  const m = /^bytes=(\d*)-(\d*)$/.exec(header || '');
  if (!m || (!m[1] && !m[2])) return null;
  if (!m[1]) return WAV_BYTES - Number(m[2]);
  return Number(m[1]);
}

// ---------- the loopback server: what it was asked, and what it cost ----------
function startServer(wav, log) {
  const server = http.createServer((req, res) => {
    const hit = { path: req.url, method: req.method, range: req.headers.range || null, status: 0, bytes: 0, advertised: false };
    log.push(hit);
    const want = CASES.find((c) => req.url.startsWith(`/wvrange/${c.name}`));
    if (!want) {
      hit.status = 404;
      res.writeHead(404);
      res.end();
      return;
    }
    const total = wav.length;
    const start = rangeStart(hit.range);
    const endMatch = /^bytes=\d*-(\d+)$/.exec(hit.range || '');
    let from = 0;
    let to = total - 1;
    if (want.honour && start !== null) {
      from = start;
      to = endMatch ? Math.min(Number(endMatch[1]), total - 1) : total - 1;
    }
    if (want.advertise) {
      res.setHeader('accept-ranges', 'bytes');
      hit.advertised = true;
    }
    if (want.honour && start !== null && from <= to) {
      hit.status = 206;
      res.writeHead(206, {
        'content-type': 'audio/wav',
        'content-length': String(to - from + 1),
        'content-range': `bytes ${from}-${to}/${total}`,
      });
    } else {
      hit.status = 200;
      from = 0;
      res.writeHead(200, { 'content-type': 'audio/wav', 'content-length': String(total) });
    }
    const slice = wav.subarray(from, to + 1);
    hit.bytes = slice.length;
    res.end(slice);
  });
  return new Promise((resolve) => server.listen(0, '127.0.0.1', () => resolve({ server, port: server.address().port })));
}

function freePort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.on('error', reject);
    s.listen(0, '127.0.0.1', () => {
      const p = s.address().port;
      s.close(() => resolve(p));
    });
  });
}

/** How many GoonFlow processes are alive right now, whatever started them. The probe
 *  guard already refuses to run when one exists that this probe did not start, so any
 *  number here after teardown is this probe's own leak — and a leaked instance makes
 *  every other probe on this box refuse to run, which is how today's #79 run broke the
 *  bulk-store probe. Counting it is cheaper than discovering it later. */
function goonflowInstances() {
  try {
    const out = execSync('tasklist /FI "IMAGENAME eq GoonFlow.exe" /NH', { encoding: 'utf8' });
    return out.split('\n').filter((l) => /goonflow\.exe/i.test(l)).length;
  } catch {
    return -1;
  }
}

// ---------- the page side: an element the app never creates ----------
/** Parked on `window` so the next Runtime.evaluate reaches the same object.
 *  `preload=metadata` is the shape a player needs for a seek: it reads the header, learns the
 *  duration, and asks for bytes only where the user jumps. `preload=auto` would pull the whole
 *  file up front, which is the opposite of the question. */
const PAGE_OPEN = (url) => `(async () => {
  const a = new Audio();
  window.__wvrange = a;
  a.preload = 'metadata';
  const once = (name, ms) =>
    new Promise((res) => {
      const t = setTimeout(() => res('timeout:' + name), ms);
      a.addEventListener(name, () => { clearTimeout(t); res(name); }, { once: true });
    });
  a.src = ${JSON.stringify(url)};
  a.load();
  const first = await Promise.race([once('loadedmetadata', 20000), once('error', 20000)]);
  return {
    first,
    ready: a.readyState,
    duration: Number.isFinite(a.duration) ? Math.round(a.duration * 100) / 100 : null,
    error: a.error ? a.error.code + ':' + a.error.message : null,
    seekable: a.seekable.length ? [a.seekable.start(0), Math.round(a.seekable.end(a.seekable.length - 1) * 10) / 10] : [],
  };
})()`;

/** Jump near the end and report what the player's own clock says afterwards. */
const PAGE_SEEK = (fraction) => `(async () => {
  const a = window.__wvrange;
  if (!a) return { err: 'no audio element on window' };
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const target = a.duration * ${fraction};
  a.currentTime = target;
  let moved = false;
  for (let i = 0; i < 100; i += 1) {
    await sleep(50);
    // Setting currentTime makes the clock jump to the target; waiting for it to *differ* from
    // the target would be waiting for the seek to fail.
    if (a.currentTime >= target - 0.5) { moved = true; break; }
  }
  return {
    target: Math.round(target * 10) / 10,
    currentTime: Math.round(a.currentTime * 10) / 10,
    moved,
    ready: a.readyState,
    buffered: (() => {
      // A TimeRanges object is index-addressable and not iterable in WebView2, so spreading it
      // throws - which is a probe bug, not a fact about the player.
      const out = [];
      for (let i = 0; i < a.buffered.length; i += 1) {
        out.push([Math.round(a.buffered.start(i) * 10) / 10, Math.round(a.buffered.end(i) * 10) / 10]);
      }
      return out;
    })(),
    error: a.error ? a.error.code + ':' + a.error.message : null,
  };
})()`;

const PAGE_CLOSE = `(() => {
  const a = window.__wvrange;
  if (!a) return { err: 'no audio element to close' };
  a.pause();
  a.removeAttribute('src');
  a.load();
  delete window.__wvrange;
  return { closed: true };
})()`;

/** What one case costs, and what it proves. Both are printed: the numbers are the evidence,
 *  and the verdict is only about the mechanism, because "how many bytes Chromium chose to
 *  buffer" is the player's business, not a promise this app can make. */
function judge(c, meta, seek, openReqs, all) {
  const notes = [];
  const bytes = all.reduce((n, h) => n + h.bytes, 0);
  const openBytes = openReqs.reduce((n, h) => n + h.bytes, 0);
  const ranged = all.filter((h) => h.range);
  const got206 = all.filter((h) => h.status === 206);
  const after = all.slice(openReqs.length);
  const offsetAfterSeek = after.filter((h) => (rangeStart(h.range) ?? 0) > 0);
  const alreadyAll = openBytes >= WAV_BYTES;

  console.log(`  requests ${all.length}: ${JSON.stringify(all.map((h) => ({ range: h.range, status: h.status, advertised: h.advertised, kb: Math.round(h.bytes / 1024) })))}`);
  console.log(
    `  bytes served ${bytes} of ${WAV_BYTES} (before the jump ${openBytes}); ranged asks ${ranged.length}; 206 answers ${got206.length}; ` +
      `offset asks after the jump ${offsetAfterSeek.length}`,
  );

  if (meta.first !== 'loadedmetadata') {
    notes.push(`metadata never arrived (${meta.first}${meta.error ? ', ' + meta.error : ''})`);
    return { notes, bytes };
  }
  if (Math.abs((meta.duration || 0) - SECONDS) > 0.5) {
    notes.push(`the player read the duration as ${meta.duration}, not ${SECONDS}`);
  }
  if (seek.err) notes.push(`the jump did not happen: ${seek.err}`);

  if (c.honour) {
    if (!seek.err && !seek.moved) notes.push(`the jump did not take: currentTime ${seek.currentTime}, target ${seek.target}`);
    // The claim under test: bytes the player does not have come from a range request. Either
    // the jump asked for an offset, or there was nothing left to ask for because the whole file
    // was already pulled - both are range serving working; a jump with no ranged ask at all is
    // the case this card cannot ship on.
    if (!ranged.length) notes.push('the webview never asked for a range at all');
    else if (!got206.length) notes.push('a range was asked for and never answered with 206');
    else if (!offsetAfterSeek.length && !alreadyAll && !seek.err) {
      notes.push('the jump asked for nothing beyond what was already in hand, and the file was not fully pulled: ' + JSON.stringify(after.map((h) => h.range)));
    }
    if (c.advertise === false && all.some((h) => h.advertised)) notes.push('the silent case advertised ranges after all');
  } else {
    // The contrast: a host that answers 200 to everything. Nothing asserts the player is
    // broken; it asserts what such a host **costs**, which is the number the design needs.
    if (got206.length) notes.push('the server sent 206 in a case that must never send one');
    if (bytes < WAV_BYTES && !seek.err) notes.push(`a range-less host cost only ${bytes} B, so something else answered a range`);
  }
  return { notes, bytes };
}

async function main() {
  if (!fs.existsSync(EXE)) {
    throw new Error(`no exe at ${EXE} (run: cargo build -p goonflow-desktop, or set GOON_PROBE_EXE)`);
  }
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  try {
    execSync('taskkill /IM GoonFlow.exe /F', { stdio: 'ignore' });
  } catch {
    /* nothing running */
  }
  await new Promise((r) => setTimeout(r, 700));

  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(SCRATCH, { recursive: true });
  const wav = wavBytes();
  fs.writeFileSync(path.join(SCRATCH, 'probe-tone.wav'), wav);
  console.log(`fixture: ${SECONDS}s PCM16 mono WAV, ${wav.length} B, written by this probe`);

  const log = [];
  const srv = await startServer(wav, log);
  console.log(`loopback server: http://127.0.0.1:${srv.port}/wvrange/<case>/probe-tone.wav`);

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

  let ws;
  let failures = 0;
  let leaked = 0;
  try {
    let target = null;
    for (let i = 0; i < 60 && !target; i += 1) {
      try {
        const r = await fetch(`http://127.0.0.1:${dbg}/json/list`);
        const t = (await r.json()).filter((x) => x.type === 'page' && x.webSocketDebuggerUrl);
        if (t.length) target = t[0];
      } catch {
        /* not up yet */
      }
      if (!target) await new Promise((r) => setTimeout(r, 500));
    }
    if (!target) throw new Error(`devtools port ${dbg} never reported a page`);
    console.log(`page: ${target.url}  title: ${JSON.stringify(target.title)}  (devtools :${dbg}, pid ${proc.pid})`);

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

    for (const c of CASES) {
      log.length = 0;
      const url = `http://127.0.0.1:${srv.port}/wvrange/${c.name}/probe-tone.wav`;
      const meta = await ev(PAGE_OPEN(url));
      // Everything the player asked for before the jump is "the open phase"; the log keeps
      // growing, so the slice boundary is taken here rather than guessed later.
      const openReqs = log.slice();
      const seek = meta.first === 'loadedmetadata' ? await ev(PAGE_SEEK(0.8)) : { err: 'no metadata' };
      await new Promise((r) => setTimeout(r, 800));
      const all = log.slice();
      await ev(PAGE_CLOSE);

      console.log(`\n--- ${c.name}: advertise-ranges=${c.advertise}, honours Range=${c.honour} ---`);
      console.log(`  meta ${JSON.stringify(meta)}`);
      console.log(`  jump ${JSON.stringify(seek)}`);
      const { notes } = judge(c, meta, seek, openReqs, all);
      if (notes.length) {
        console.log(`  PROBLEMS: ${notes.join(' · ')}`);
        failures += 1;
      } else {
        console.log('  OK');
      }
    }
  } finally {
    if (ws) ws.close();
    // Windows has no process groups, so `process.kill(-pid)` is a no-op here. It used to
    // be the whole teardown, and the instance this probe started stayed up afterwards —
    // which then made every other probe refuse to run (correctly), until someone killed
    // it by hand. Kill the tree this probe spawned, by its pid, and say what is left.
    try {
      execSync(`taskkill /T /F /PID ${proc.pid}`, { stdio: 'ignore' });
    } catch {
      /* already gone */
    }
    srv.server.close();
    await new Promise((r) => setTimeout(r, 700));
    leaked = goonflowInstances();
    console.log(`instances left after teardown: ${leaked}`);
    if (!process.argv.includes('--keep')) {
      try {
        fs.rmSync(SCRATCH, { recursive: true, force: true });
      } catch {
        /* Windows can hold the exe a moment; the next run clears it */
      }
    }
  }
  return failures + (leaked > 0 ? 1 : 0);
}

main()
  .then((failures) => {
    console.log(`\nVERDICT: ${failures ? `${failures} case(s) broken` : 'all cases OK'}; evidence: loopback http in the shipping WebView2`);
    process.exitCode = failures ? 1 : 0;
  })
  .catch((e) => {
    if (e && e.code === EXIT_NOT_MEASURED) {
      console.log(`not measured: ${e.message}`);
      process.exitCode = EXIT_NOT_MEASURED;
      return;
    }
    console.log(`probe error: ${e && e.message ? e.message : e}`);
    process.exitCode = 3;
  });
