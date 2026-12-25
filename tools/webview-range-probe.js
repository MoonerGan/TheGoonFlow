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
// What is measured is **loopback http**, because that transport exists to be pointed at.
//
// #79 shipped on that transport, as the app's own media stream (`media_serve.rs`), so this
// probe gained the app cases: the same webview and the same jump, with the app's own stream
// behind it: a vault row stored in a scratch vault, a video that stays on disk, a link whose
// host answers 206, and one that ignores ranges and must be refused by name.
//
// The app-case fixture is the same waveform as uncompressed PCM inside an MP4. `sniff_media`
// reads an `ftyp` box as video/mp4, so such a row reaches the #79 play path, and this webview
// decodes uncompressed audio in an MP4: measured in the app's own webview, the `twos`, `sowt`
// and `raw ` sample formats report the full duration and seek, while `ipcm`, and PCM in WebM,
// MKV and AVI, answer MEDIA_ERR_SRC_NOT_SUPPORTED. So the app cases need no encoder either.
// Real H.264/HEVC/AV1 clips stay **not measured** on this box: no encoder.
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
//   node tools/webview-range-probe.js              # the three host-manner cases + the app cases
//   node tools/webview-range-probe.js --fixtures-only  # the fixture bytes and hashes, no window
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
// The fixture writers live in one file, because the #108 autoplay probe needs the same sound. The
// move is measured, not assumed: `--fixtures-only` prints the hashes of what they write here, and
// those are the hashes this file wrote before the move (docs/TESTING.md, #108's item).
const { RATE, pcmSamples, wavBytes, mp4Bytes, mp4Tree } = require('./media-fixture');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-webview-range-probe');

/** 180 s at 8 kHz mono PCM16 is 2.88 MB: big enough that "the whole file" and "one range" are
 *  numbers a mile apart, small enough to serve from memory. The writers live in
 *  `tools/media-fixture.js` now, shared with the #108 autoplay probe; `--fixtures-only` prints
 *  the hashes of what they produce here, and those are the hashes this file wrote before the move. */
const SECONDS = 180;
const WAV_BYTES = 44 + SECONDS * RATE * 2;
const WINDOW = 4 * 1024 * 1024; // media_serve::RANGE_CHUNK: no answer may be bigger
const LONG_SECONDS = 400; // 6.4 MB of PCM: one 4 MiB window cannot hold the whole file

/** Three server manners, because the claim is about what the *host* does. */
const CASES = [
  { name: 'advertised', advertise: true, honour: true, ctype: 'audio/wav', buf: 'wav' },
  { name: 'silent-206', advertise: false, honour: true, ctype: 'audio/wav', buf: 'wav' },
  { name: 'no-range', advertise: false, honour: false, ctype: 'audio/wav', buf: 'wav' },
];

/** Two routes the #79 link cases speak through, from the app side: the app's own
 *  `probe_link` sends `GET Range: bytes=0-65535` and grants only on `206`; the
 *  honour route answers 206 while advertising nothing (item 55 measured that the
 *  player never needs the advertisement), the dud route answers 200 whole to
 *  everything, which is the shape the app must refuse. */
const LINK_ROUTES = [
  { name: 'honour.mp4', advertise: false, honour: true, ctype: 'video/mp4', buf: 'big' },
  { name: 'dud.mp4', advertise: false, honour: false, ctype: 'video/mp4', buf: 'big' },
];

// ---------- the fixture: written by tools/media-fixture.js ----------
// One WAV and one MP4, both written from bytes, both shared with the #108 autoplay probe. Why the
// shapes are what they are — why an MP4 may hold uncompressed PCM, why every box is fixed-size,
// what `stco` has to point at — is written there, once.

/** `bytes=1200-` / `bytes=-500` / `bytes=0-2047`; null when the header is absent or shaped
 *  differently, which is what the no-range case is for. */
function rangeStart(header, total = WAV_BYTES) {
  const m = /^bytes=(\d*)-(\d*)$/.exec(header || '');
  if (!m || (!m[1] && !m[2])) return null;
  if (!m[1]) return total - Number(m[2]);
  return Number(m[1]);
}

// ---------- the loopback server: what it was asked, and what it cost ----------
function startServer(files, log) {
  const server = http.createServer((req, res) => {
    const hit = {
      path: req.url,
      method: req.method,
      range: req.headers.range || null,
      acceptEncoding: req.headers['accept-encoding'] || null,
      status: 0,
      bytes: 0,
      advertised: false,
    };
    log.push(hit);
    const want = CASES.find((c) => req.url.startsWith(`/wvrange/${c.name}`)) ||
      LINK_ROUTES.find((c) => req.url.startsWith(`/appmedia/${c.name}`));
    if (!want) {
      hit.status = 404;
      res.writeHead(404);
      res.end();
      return;
    }
    const file = files[want.buf];
    const total = file.length;
    const start = rangeStart(hit.range, total);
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
        'content-type': want.ctype,
        'content-length': String(to - from + 1),
        'content-range': `bytes ${from}-${to}/${total}`,
      });
    } else {
      hit.status = 200;
      from = 0;
      res.writeHead(200, { 'content-type': want.ctype, 'content-length': String(total) });
    }
    const slice = file.subarray(from, to + 1);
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

/** The app's own element type: the Viewer puts a <video> at a play url, so the app
 *  rounds use one too. The WAV host cases keep <audio>, which is what they measured.
 *  Everything else is the same question: metadata, duration, seekable, error. */
const PAGE_OPEN_V = (url) => `(async () => {
  const v = document.createElement('video');
  window.__wvrange = v;
  v.preload = 'metadata';
  document.body.appendChild(v);
  const once = (name, ms) =>
    new Promise((res) => {
      const t = setTimeout(() => res('timeout:' + name), ms);
      v.addEventListener(name, () => { clearTimeout(t); res(name); }, { once: true });
    });
  v.src = ${JSON.stringify(url)};
  v.load();
  const first = await Promise.race([once('loadedmetadata', 20000), once('error', 20000)]);
  return {
    element: v.tagName,
    first,
    ready: v.readyState,
    duration: Number.isFinite(v.duration) ? Math.round(v.duration * 100) / 100 : null,
    error: v.error ? v.error.code + ':' + v.error.message : null,
    seekable: v.seekable.length ? [v.seekable.start(0), Math.round(v.seekable.end(v.seekable.length - 1) * 10) / 10] : [],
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
  if (typeof a.remove === 'function') a.remove(); // an app-case element is in the DOM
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

// ---------- app cases (#79): the app's own media stream, in the running app ----------
// The three cases above measured what a *host* can do; the card then shipped a host of the
// app's own (`media_serve.rs`). These cases drive it through the app's own doors — a scratch
// vault created over CDP, one stored row, one file that stays on disk, one link — and read
// the stream's own stderr log line per request. Nothing here opens a real vault, and the
// scratch folder is the probe's own, so the #23 house rule holds.
const VAULT_DIR = () => path.join(SCRATCH, 'vault');
const VAULT_PASS = 'probe-79-passphrase';
const ERRLOG = () => path.join(SCRATCH, 'app-stderr.log');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** One command, run in the page, with the rejection turned into a value: a refusal is
 *  evidence too, and `ev` throwing on it would read as a probe bug. */
const PAGE_CALL = (cmd, args) => `(async () => {
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  try { return { ok: true, value: await inv(${JSON.stringify(cmd)}, ${JSON.stringify(args || {})}) }; }
  catch (e) { return { ok: false, error: String(e && e.message ? e.message : e) }; }
})()`;

async function call(wsSend, cmd, args) {
  const r = await wsSend('Runtime.evaluate', {
    expression: PAGE_CALL(cmd, args),
    awaitPromise: true,
    returnByValue: true,
  });
  if (r.exceptionDetails) throw new Error('page threw: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
  return r.result.value;
}

/** The stream's log line: `media stream 206 /key/vault/3 range=bytes 0-1048575/2880044`. */
function readErrLines(since) {
  let fd;
  try {
    fd = fs.openSync(ERRLOG(), 'r');
  } catch {
    return { next: since, lines: [] };
  }
  const size = fs.fstatSync(fd).size;
  const buf = Buffer.alloc(Math.max(0, size - since));
  fs.readSync(fd, buf, 0, buf.length, since);
  fs.closeSync(fd);
  const lines = buf
    .toString('utf8')
    .split(/\r?\n/)
    .filter((l) => l.startsWith('media stream'))
    .map((l) => {
      const m = /^media stream (\d{3}) (\S+) (?:range=bytes (\d+)-(\d+)\/(\d+)|len=(\d+))/.exec(l);
      if (!m) return { raw: l };
      const partial = m[3] !== undefined;
      return {
        status: Number(m[1]),
        path: m[2],
        from: partial ? Number(m[3]) : 0,
        to: partial ? Number(m[4]) : Number(m[5]) - 1,
        bytes: partial ? Number(m[4]) - Number(m[3]) + 1 : Number(m[5]),
        partial,
      };
    });
  return { next: size, lines };
}

function reqHttp(port, pathname, headers, method) {
  return new Promise((resolve) => {
    const r = http.request({ host: '127.0.0.1', port, path: pathname, method: method || 'GET', headers: headers || {} }, (res) => {
      const chunks = [];
      res.on('data', (d) => chunks.push(d));
      res.on('end', () =>
        resolve({
          status: res.statusCode,
          headers: res.headers,
          body: Buffer.concat(chunks),
          noStore: String(res.headers['cache-control'] || '').includes('no-store'),
        }),
      );
    });
    r.on('error', (e) => resolve({ error: e.code || String(e) }));
    r.end();
  });
}

function splitPlayUrl(url) {
  const m = /^http:\/\/127\.0\.0\.1:(\d+)\/(.*?)(?:\/(vault|disk|link)\/(.+))?$/.exec(url) || [];
  return { port: Number(m[1]), key: m[2], kind: m[3], ident: m[4] };
}

/** One open + one jump against one of the app's session urls, and the stream's own log
 *  lines that the round cost. Judged like the host cases above: metadata, duration, seek,
 *  and — the point of #79 — an ask at an offset after the jump. */
async function appMediaRound(ev, url, total, problems, expectPathIncludes, seconds) {
  // Drop anything logged before this round (the transport checks of the same
  // case deliberately include 404s and a 416 — they are not this round's traffic).
  const drain = readErrLines(errAt);
  errAt = drain.next;
  const mark = errAt;
  const meta = await ev(PAGE_OPEN_V(url));
  const openRead = readErrLines(mark);
  errAt = openRead.next;
  const seek = meta.first === 'loadedmetadata' ? await ev(PAGE_SEEK(0.8)) : { err: 'no metadata' };
  await sleep(800);
  const read = readErrLines(mark);
  errAt = read.next;
  await ev(PAGE_CLOSE);
  const all = read.lines;
  console.log(`  meta ${JSON.stringify(meta)}`);
  console.log(`  jump ${JSON.stringify(seek)}`);
  console.log(
    `  stream served ${all.length} requests, ${all.reduce((n, l) => n + l.bytes, 0)} B of ${total} ` +
      `(before the jump ${openRead.lines.reduce((n, l) => n + l.bytes, 0)} B): ` +
      JSON.stringify(all.map((l) => ({ s: l.status, from: l.from, to: l.to }))),
  );
  if (meta.first !== 'loadedmetadata') problems.push(`metadata never arrived from the app stream (${meta.first}${meta.error ? ', ' + meta.error : ''})`);
  else if (Math.abs((meta.duration || 0) - (seconds || SECONDS)) > 0.5) problems.push(`the player read the duration as ${meta.duration}, not ${seconds || SECONDS}`);
  if (seek.err) problems.push(`the jump did not happen: ${seek.err}`);
  else if (!seek.moved) problems.push(`the jump did not take: currentTime ${seek.currentTime}, target ${seek.target}`);
  const partial = all.filter((l) => l.status === 206 && l.partial);
  if (!partial.length) problems.push('the app stream never answered this round with a 206 window');
  const tooBig = all.filter((l) => l.bytes > WINDOW);
  if (tooBig.length)
    problems.push(`a window came down bigger than the ${WINDOW} B chunk: ${JSON.stringify(tooBig.map((l) => l.bytes))}`);
  const afterJump = all.slice(openRead.lines.length).filter((l) => l.from > 0);
  // The host cases get this allowance too: an offset ask is only owed when there was
  // something left to ask for. The stored-row fixture fits inside one window.
  const openBytes = openRead.lines.reduce((n, l) => n + l.bytes, 0);
  if (partial.length && !afterJump.length && openBytes < total && !seek.err)
    problems.push('the jump asked for nothing at an offset: ' + JSON.stringify(all.slice(openRead.lines.length).map((l) => l.from)));
  const wrong = all.find((l) => !l.path.includes(expectPathIncludes));
  if (wrong) problems.push(`a request went somewhere else than the ${expectPathIncludes} route: ${wrong.path}`);
  if (all.some((l) => l.status >= 400 && l.status !== 416))
    problems.push('the round hit an error answer: ' + JSON.stringify(all.filter((l) => l.status >= 400)));
  return { meta, seek, all };
}

/** What every route owes its grant, checked with plain sockets from outside the webview:
 *  one window for a plain `GET`, exact bytes at an offset, a suffix, a clip past the end,
 *  and a 404 for a key or token this session never handed out. `no-store` on every answer
 *  is the #23 promise. */
async function checkRoute(port, pathname, buf, label, problems) {
  // A `GET` with no `Range:` owes one window, with numbers, on every route — never a
  // whole `200`. That is not taste: whole-body answers over this stream stalled on this
  // box (3 of 5 asks of 6 400 549 B never finished; `docs/TESTING.md` item 66), and the
  // player never asks for one (item 55). At the 180 s fixture the window is the whole
  // file; at the 400 s fixture it is the first 4 MiB of it, and the `Content-Range` has
  // to say which.
  const want = Math.min(buf.length, WINDOW);
  const whole = await reqHttp(port, pathname);
  if (whole.error || whole.status !== 206) {
    problems.push(`${label}: a GET without a Range answered ${whole.error || whole.status}, not one 206 window`);
  } else {
    const cr = String(whole.headers['content-range'] || '');
    if (cr !== `bytes 0-${want - 1}/${buf.length}`)
      problems.push(`${label}: the plain GET said Content-Range ${cr || 'nothing'}, not bytes 0-${want - 1}/${buf.length}`);
    if (whole.body.length !== want)
      problems.push(`${label}: the plain GET window was ${whole.body.length} B, not the ${want} B a window holds`);
    else if (!whole.body.equals(buf.subarray(0, want)))
      problems.push(`${label}: the plain GET window is not the first ${want} bytes`);
  }
  if (!whole.error && !whole.noStore) problems.push(`${label}: the first answer did not say Cache-Control: no-store (#23)`);
  const head = await reqHttp(port, pathname, {}, 'HEAD');
  if (head.error) problems.push(`${label}: HEAD got ${head.error}`);
  else if (head.status >= 400 || head.body.length !== 0) problems.push(`${label}: HEAD answered ${head.status} with ${head.body.length} B of body`);
  else if (String(head.headers['content-range'] || '') !== String(whole.headers['content-range'] || ''))
    problems.push(`${label}: HEAD said ${head.headers['content-range'] || 'nothing'}, but the GET said ${whole.headers['content-range'] || 'nothing'}`);
  const win = await reqHttp(port, pathname, { Range: 'bytes=100-199' });
  if (win.error || win.status !== 206) problems.push(`${label}: a 100-byte ask answered ${win.error || win.status}, not 206`);
  else {
    const cr = String(win.headers['content-range'] || '');
    if (cr !== `bytes 100-199/${buf.length}`) problems.push(`${label}: the 206 said Content-Range ${cr || 'nothing'}, not bytes 100-199/${buf.length}`);
    if (!win.body.equals(buf.subarray(100, 200))) problems.push(`${label}: the 206 body is not the 100 bytes that live at 100`);
    if (!win.noStore) problems.push(`${label}: the 206 did not say Cache-Control: no-store`);
  }
  const suffix = await reqHttp(port, pathname, { Range: 'bytes=-50' });
  if (!suffix.error && suffix.status === 206 && !suffix.body.equals(buf.subarray(buf.length - 50)))
    problems.push(`${label}: the 50-byte suffix is not the last 50 bytes`);
  const past = await reqHttp(port, pathname, { Range: `bytes=${buf.length + 7}-` });
  if (!past.error && past.status !== 416) problems.push(`${label}: an ask past the end answered ${past.status}, not 416`);
}

async function appCases(ev, wsSend, srvPort, mp4, big, log) {
  const problems = [];
  const dir = VAULT_DIR();
  fs.mkdirSync(dir, { recursive: true });
  // The stored row takes the 180 s file, because storing a row means its bytes cross the
  // page bridge as base64 and it has to stay small. The disk and link rounds take the
  // 400 s file: one 4 MiB window cannot hold it, so a jump in those rounds cannot be
  // served out of what the first window already carried.
  fs.writeFileSync(path.join(SCRATCH, 'probe-clip.mp4'), mp4);
  fs.writeFileSync(path.join(SCRATCH, 'probe-clip2.mp4'), big);
  const fileUrl = (name) => 'file:///' + path.join(SCRATCH, name).replace(/\\/g, '/');

  const setup = await ev(`(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    try { await inv('create_vault', { dir: ${JSON.stringify(dir)}, passphrase: ${JSON.stringify(VAULT_PASS)} }); }
    catch (e) { /* a vault from an earlier run of this probe */ }
    let unlocked = false;
    let lastErr = '';
    for (let i = 0; i < 20 && !unlocked; i += 1) {
      try { await inv('unlock', { passphrase: ${JSON.stringify(VAULT_PASS)} }); lastErr = ''; }
      catch (e) { lastErr = String(e); }
      unlocked = (await inv('app_status', {})).unlocked;
      if (!unlocked) await sleep(300);
    }
    return { unlocked, lastErr };
  })()`);
  if (!setup.unlocked) return [`the scratch vault never unlocked (${setup.lastErr}) — no app case could run`];

  // --- 1. a stored row, served by the stream ---
  console.log('\n--- app/vault-row: a stored row, served by range by the app itself ---');
  let stored = [];
  {
    const clip = await call(wsSend, 'clip_url', { url: fileUrl('probe-clip.mp4') });
    if (!clip.ok) problems.push(`the local clip was not clipped: ${clip.error}`);
    else {
      const store = await call(wsSend, 'store_video', { itemId: clip.value.itemId });
      if (!store.ok) problems.push(`the clip was not stored: ${store.error}`);
      else {
        const frames = await call(wsSend, 'media_for_item', { itemId: clip.value.itemId });
        const row = frames.ok ? frames.value.find((f) => f.kind === 'video') : null;
        if (!row) problems.push('the stored item has no video row: ' + JSON.stringify(frames));
        else {
          const got = await call(wsSend, 'media_frame_bytes', { id: row.id });
          const p = got.ok ? got.value : null;
          if (!p) problems.push('media_frame_bytes refused the stored row: ' + got.error);
          else {
            console.log(`  frame: mime ${p.mime}, data ${p.data === null ? 'null (not inlined)' : p.data.length + ' B'}, tooBig ${p.tooBig}, play ${String(p.play).replace(/\/[0-9a-f]{32}\//, '/*key/')}…`);
            if (p.data !== null) problems.push('a video row still came back with inline bytes — #79 said it would not');
            if (!p.play) problems.push('the stored row came back with play: null while the vault is open');
            else {
              if (/file:|probe-clip/.test(p.play)) problems.push(`the play url leaked a path: ${p.play}`);
              const u = splitPlayUrl(p.play);
              stored = [{ port: u.port, path: `/${u.key}/vault/${u.ident}`, play: p.play, key: u.key, ident: u.ident }];
              const rp = [];
              await checkRoute(u.port, `/${u.key}/vault/${u.ident}`, mp4, 'vault row', rp);
              problems.push(...rp);
              const rrp = [];
              await appMediaRound(ev, p.play, mp4.length, rrp, '/vault/');
              problems.push(...rrp);
              // wrong key on the same port answers nothing this session knows
              const bogus = await reqHttp(u.port, `/00000000000000000000000000000000/vault/${u.ident}`);
              if (!bogus.error && bogus.status !== 404) problems.push(`a wrong session key answered ${bogus.status}, not 404`);
              // Lock kills the stream: the port itself must go away.
              const lk = await call(wsSend, 'lock', {});
              if (!lk.ok) problems.push('Lock refused: ' + lk.error);
              const dead = await reqHttp(u.port, `/${u.key}/vault/${u.ident}`);
              console.log(`  after Lock: ${dead.error || 'still answering ' + dead.status}`);
              if (!dead.error) problems.push('after Lock the media port still answered ' + dead.status);
              const afterLock = await call(wsSend, 'media_frame_bytes', { id: row.id });
              if (afterLock.ok && afterLock.value && afterLock.value.play) problems.push('after Lock the row still handed out a play url');
              // re-unlock draws a NEW key: the old url must answer nothing
              const again = await ev(`(async () => {
                const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
                try { await inv('unlock', { passphrase: ${JSON.stringify(VAULT_PASS)} }); } catch (e) { return { unlocked: false, lastErr: String(e) }; }
                return { unlocked: await inv('app_status', {}), lastErr: '' };
              })()`);
              if (!again.unlocked || !again.unlocked.unlocked) problems.push('the re-unlock did not take: ' + again.lastErr);
              else {
                const fresh = await call(wsSend, 'media_frame_bytes', { id: row.id });
                const nu = fresh.ok && fresh.value ? splitPlayUrl(fresh.value.play) : null;
                console.log(`  re-unlock: key ${nu && nu.key !== u.key ? 'changed' : 'DID NOT CHANGE'}, port ${nu && nu.port}`);
                if (!nu) problems.push('after the re-unlock the row has no play url');
                else {
                  if (nu.key === u.key) problems.push('the re-unlock drew the same session key');
                  const oldAgain = await reqHttp(u.port, `/${u.key}/vault/${u.ident}`);
                  if (!oldAgain.error && oldAgain.status !== 404) problems.push(`the old session url still answers ${oldAgain.status} after the re-unlock`);
                  stored.push({ port: nu.port, path: `/${nu.key}/vault/${nu.ident}`, play: fresh.value.play, key: nu.key, ident: nu.ident });
                }
              }
            }
          }
        }
      }
    }
  }

  // --- 2. a file that stays on disk ---
  console.log('\n--- app/disk: a video on disk plays without a copy ---');
  {
    const clip = await call(wsSend, 'clip_url', { url: fileUrl('probe-clip2.mp4') });
    if (!clip.ok) problems.push(`the second local clip was not clipped: ${clip.error}`);
    else {
      const servedPath = path.join(SCRATCH, 'probe-clip2.mp4');
      const wasBefore = fs.statSync(servedPath);
      const got = await call(wsSend, 'disk_play_url', { itemId: clip.value.itemId });
      if (!got.ok) problems.push('disk_play_url refused: ' + got.error);
      else if (!got.value) problems.push('disk_play_url answered null for a file:/// video item');
      else {
        const u = splitPlayUrl(got.value);
        console.log(`  grant: disk token at :${u.port}/${u.kind}/… (the path never crosses)`);
        if (/file:|probe-clip2|\\/.test(got.value)) problems.push(`the grant url leaked the file path: ${got.value}`);
        const rp = [];
        await checkRoute(u.port, `/${u.key}/disk/${u.ident}`, big, 'disk grant', rp);
        problems.push(...rp);
        const bogus = await reqHttp(u.port, `/${u.key}/disk/00000000000000000000000000000000`);
        if (!bogus.error && bogus.status !== 404) problems.push(`a made-up disk token answered ${bogus.status}, not 404`);
        // the same path asked for twice keeps its token (re-watching costs nothing)
        const again = await call(wsSend, 'disk_play_url', { itemId: clip.value.itemId });
        if (!again.ok || again.value !== got.value) problems.push('the same path drew a second grant token');
        const rrp = [];
        await appMediaRound(ev, got.value, big.length, rrp, '/disk/', LONG_SECONDS);
        problems.push(...rrp);
        // The claim for this route is that nothing is copied: the same bytes are read
        // where they already lie, so the file must be untouched and alone.
        const wasAfter = fs.statSync(servedPath);
        const siblings = fs.readdirSync(SCRATCH).filter((n) => n.startsWith('probe-clip2'));
        console.log(
          `  no copy: ${wasBefore.size} B mtime ${wasBefore.mtimeMs} -> ${wasAfter.size} B mtime ${wasAfter.mtimeMs}; ` +
            `${siblings.length} file matching probe-clip2 in the scratch folder`,
        );
        if (wasAfter.size !== wasBefore.size || wasAfter.mtimeMs !== wasBefore.mtimeMs)
          problems.push(`the disk grant changed the file it served (${wasBefore.size} -> ${wasAfter.size} B)`);
        if (siblings.length !== 1) problems.push(`the disk grant left another copy behind: ${JSON.stringify(siblings)}`);
      }
    }
  }

  // --- 3. a link whose host answers 206, and one that does not ---
  console.log('\n--- app/link: a host that answers 206 streams; one that ignores ranges is refused ---');
  {
    const good = await call(wsSend, 'clip_url', { url: `http://127.0.0.1:${srvPort}/appmedia/honour.mp4` });
    if (!good.ok) problems.push(`the link clip was not clipped: ${good.error}`);
    else {
      const got = await call(wsSend, 'link_play_url', { itemId: good.value.itemId });
      if (!got.ok) problems.push('the 206-answering host was refused: ' + got.error);
      else if (!got.value) problems.push('link_play_url answered null for a video link');
      else {
        const u = splitPlayUrl(got.value);
        if (got.value.includes(String(srvPort)) || got.value.includes('appmedia')) problems.push(`the grant url leaked the origin: ${got.value}`);
        const rp = [];
        await checkRoute(u.port, `/${u.key}/link/${u.ident}`, big, 'link grant', rp);
        problems.push(...rp);
        // the windows the app forwarded must have asked for identity, never gzip
        const forwarded = log.filter((h) => h.path.includes('/appmedia/honour.mp4'));
        if (!forwarded.length) problems.push('the link grant forwarded nothing to the host');
        else if (forwarded.some((h) => h.acceptEncoding && h.acceptEncoding !== 'identity'))
          problems.push('a forwarded window accepted an encoded body: ' + JSON.stringify(forwarded.map((h) => h.acceptEncoding)));
        const rrp = [];
        await appMediaRound(ev, got.value, big.length, rrp, '/link/', LONG_SECONDS);
        problems.push(...rrp);
      }
    }
    const dud = await call(wsSend, 'clip_url', { url: `http://127.0.0.1:${srvPort}/appmedia/dud.mp4` });
    if (!dud.ok) problems.push(`the dud link clip was not clipped: ${dud.error}`);
    else {
      const refused = await call(wsSend, 'link_play_url', { itemId: dud.value.itemId });
      console.log(`  the host that ignored the Range: ${refused.ok ? 'GRANTED — which is the bug' : 'refused: ' + refused.error}`);
      if (refused.ok) problems.push('a host that answers 200 to a Range ask was granted a stream');
      else if (!/store a copy/i.test(refused.error)) problems.push('the refusal did not say where to go instead: ' + refused.error);
      // The number in the sentence is the proof, so it has to be the byte count this
      // host really sent for the 64 KiB ask - not a line written in advance.
      else if (!refused.error.includes(String(big.length)))
        problems.push(`the refusal did not carry the ${big.length} bytes that were sent: ${refused.error}`);
    }
  }

  const lk = await call(wsSend, 'lock', {});
  if (!lk.ok) problems.push('the final Lock refused: ' + lk.error);
  for (const s of stored) {
    const dead = await reqHttp(s.port, s.path);
    if (!dead.error) problems.push(`after the final Lock ${s.path.includes('/vault/') ? 'the vault route' : 'a route'} still answered ${dead.status}`);
  }
  return problems;
}

let errAt = 0;

/**
 * `--fixtures-only`: write the fixtures, walk their tables, print their hashes, and stop before the
 * guard, the exe and the window. This is how the move to tools/media-fixture.js is checked on a box
 * where a GoonFlow is already running and this probe would rightly refuse to start.
 */
function fixturesOnly() {
  const crypto = require('crypto');
  const wav = wavBytes(SECONDS);
  const mp4 = mp4Bytes(SECONDS);
  const big = mp4Bytes(LONG_SECONDS);
  const h = (b) => crypto.createHash('sha256').update(b).digest('hex');
  const notes = [...mp4Tree(mp4, SECONDS), ...mp4Tree(big, LONG_SECONDS)];
  console.log(`fixture wav ${wav.length} B  ${h(wav)}`);
  console.log(`fixture mp4 ${mp4.length} B  ${h(mp4)}`);
  console.log(`fixture big ${big.length} B  ${h(big)}`);
  console.log(`pcm 30 s  ${h(pcmSamples(30, true))}`);
  console.log(notes.length ? `tree notes: ${notes.join("; ")}` : "tree walks clean on both MP4s");
  return notes.length ? 1 : 0;
}
async function main() {
  if (process.argv.includes('--fixtures-only')) return fixturesOnly();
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
  const wav = wavBytes(SECONDS);
  const mp4 = mp4Bytes(SECONDS);
  const big = mp4Bytes(LONG_SECONDS);
  fs.writeFileSync(path.join(SCRATCH, 'probe-tone.wav'), wav);
  console.log(`fixture: ${SECONDS}s PCM16 mono WAV, ${wav.length} B, written by this probe`);
  console.log(
    `app fixtures: the same waveform as PCM audio in an MP4 (sowt): ${mp4.length} B, and ${big.length} B ` +
      `with one ${WINDOW} B window unable to hold it`,
  );
  const tree = [...mp4Tree(mp4, SECONDS), ...mp4Tree(big, LONG_SECONDS)];
  console.log(`fixture tree: ${tree.length ? 'BROKEN: ' + tree.join(' | ') : 'stco lands on mdat, stsz describes the samples, every box size is paid for'}`);
  if (tree.length) throw new Error(`the probe wrote a fixture its own tree check rejects: ${tree.join(' | ')}`);

  const log = [];
  const srv = await startServer({ wav, mp4, big }, log);
  console.log(`loopback server: http://127.0.0.1:${srv.port}/wvrange/<case>/probe-tone.wav`);

  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);
  // stderr goes to a file, not to nowhere: the media stream logs one line per
  // request there, and in the app cases below that is the only place its side of
  // the traffic can be read.
  const errFd = fs.openSync(ERRLOG(), 'a');
  const dbg = await freePort();
  const proc = spawn(copy, [], {
    cwd: SCRATCH,
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${dbg}` },
    detached: true,
    stdio: ['ignore', 'ignore', errFd],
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

    console.log("\n--- app cases: the app's own media stream (#79) ---");
    try {
      const appProblems = await appCases(ev, send, srv.port, mp4, big, log);
      if (appProblems.length) {
        console.log(`  PROBLEMS: ${appProblems.join(' · ')}`);
        failures += 1;
      } else {
        console.log('  OK');
      }
    } catch (e) {
      console.log(`  PROBLEMS: the app cases did not finish: ${e && e.message ? e.message : e}`);
      failures += 1;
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
    try {
      fs.closeSync(errFd);
    } catch {
      /* already closed */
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
    if (process.argv.includes('--fixtures-only')) {
      // No case ran in this mode, so the line says so: hashes and a tree walk, no window, no claim
      // about ranges, players or the app's stream.
      console.log(
        `\nVERDICT: ${failures ? 'a fixture tree note broke' : 'fixtures only'} — the hashes above are what the moved writers produce here; ` +
          'no window was opened, so no case about ranges, players or the app stream was measured',
      );
    } else {
      console.log(`\nVERDICT: ${failures ? `${failures} case(s) broken` : 'all cases OK'}; evidence: loopback http in the shipping WebView2, and the app's own media stream on it`);
    }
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
