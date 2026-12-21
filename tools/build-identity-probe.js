// #99, measured: can a running window say which bytes it is, and does that identity
// reach the screen without breaking the decoy?
//
// Why: the card came from a real session — "cannot tell which build was being run" — and
// the files said the same thing: `app_status` answers no version, the only version on
// screen was the browser extension's (`paired · GoonFlow Clip {version}`, a different
// program), and the title bar carries the decoy name. A report about a window had
// nothing to point at.
//
// The app now answers for itself: the commit and the count of tracked files that
// disagreed with it at compile time (`build.rs`), and the sha256 of the file the process
// runs from. This probe measures that in the shipping exe:
//
//   1. the answer is **true** — the sha and size are compared against the bytes this
//      probe launched, hashed here in node, never against something the app said;
//   2. it **reaches the screen** — the settings panel's chip carries that sha prefix and
//      the commit, its tooltip carries the whole sha, and its Copy button says it copied;
//   3. the **decoy holds** — no window title carries the sha, the commit, or the app's
//      own name: identity lives in a panel, not in the chrome.
//
// Then the two rounds that make those worth anything:
//
//   A. **the subject is swapped.** A second file sits next to the running one — the same
//      exe with one byte appended — and is presented as the subject. The app keeps
//      reporting the bytes it actually runs, so the sha, size and chip notes must fire.
//      This is why there is a mutant file rather than a patched `invoke`: the page's
//      `__TAURI_INTERNALS__.invoke` turns out not to be assignable (the probe prints its
//      property descriptor to say so), and a doctor that silently does nothing is worse
//      than no doctor — an earlier draft of this file reported "all cases OK" from a
//      round that had changed nothing at all.
//   C. **a window really does quote its own identity.** `set_chrome`, the app's own decoy
//      command, is pointed at a title carrying the commit and the sha prefix the panel
//      prints; the decoy note must fire. Then it is cleared and the note stops firing.
//
// A baseline note that fails to fire stops the run: a check that cannot fail reports
// success, which is the mistake #71 and #73 both had to take out.
//
// What it cannot tell: whether the commit the binary names is the commit this checkout is
// on *now* — HEAD moves between a build and a run, so a difference prints as "not
// measured", never as a pass or a failure. And the clean-tree branch of the dirty count:
// this checkout was dirty at every build in this session, so a shipped exe never printed
// `0`; `parse_dirty` and the real-repository test in `lib.rs` cover the counting, not
// this exe.
//
// Safety: the exe runs as a copy in %TEMP%\goon-build-identity-probe with its own
// throwaway vault, so no real vault is attached; `chrome.cfg` is written and cleared in
// that folder only. `tools/probe-guard.js` refuses the run if any GoonFlow lives outside
// it, and teardown kills only this probe's own copy.
//
//   node tools/build-identity-probe.js              # rounds A, B, C
//   node tools/build-identity-probe.js --keep       # leave the scratch folder alone
//   node tools/build-identity-probe.js --kill-foreign
//
// Exit codes: 0 every case passed and every baseline note fired; 1 a case broke, a
// baseline note failed to fire, or the run left one of its own instances running; 3 the
// probe itself failed; 4 **not measured** — it refused before starting, or a baseline
// round could not be set up, which says nothing about the app.
const { spawn, execSync } = require('child_process');
const crypto = require('crypto');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-build-identity-probe');
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'build-identity-probe-throwaway-not-a-real-one';

/** Round A presents this file as the subject, and the checks must notice it is not. */
const MUTANT = 'GoonFlow.other.exe';
const ROUND_A_NOTES = ['sha', 'size', 'chip-sha'];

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

/** Ask the app the way the page does — through the same bridge the UI uses. */
const INVOKE = (cmd, args) => `(async () => {
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  return await inv(${JSON.stringify(cmd)}, ${JSON.stringify(args || {})});
})()`;

/** Is a page-side doctor available at all? Printed, so nobody re-does the experiment. */
const BRIDGE = `(() => {
  const o = window.__TAURI_INTERNALS__;
  const d = Object.getOwnPropertyDescriptor(o, 'invoke');
  return {
    hasInternals: !!o,
    writable: d ? d.writable : 'no own property',
    configurable: d ? d.configurable : 'no own property',
    frozen: Object.isFrozen(o),
  };
})()`;

/** A throwaway vault, so the app is past its lock screen and the tabs exist. */
const SETUP = () => `(async () => {
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  try { await inv('create_vault', { dir: ${JSON.stringify(VAULT)}, passphrase: ${JSON.stringify(PASSPHRASE)} }); }
  catch (e) { /* a vault left behind by an earlier run of this probe */ }
  try { await inv('attach_vault', { dir: ${JSON.stringify(VAULT)} }); } catch (e) { /* already attached */ }
  for (let i = 0; i < 20; i += 1) {
    try { await inv('unlock', { passphrase: ${JSON.stringify(PASSPHRASE)} }); } catch (e) { await sleep(300); continue; }
    if ((await inv('app_status', {})).unlocked) return { unlocked: true };
    await sleep(300);
  }
  return { unlocked: false };
})()`;

/** Click out to the games tab and back, which remounts the panel so it reads its
 *  identity again, then take what a person actually sees. The Copy button is not
 *  clicked here: a synthetic `.click()` carries no user activation, and a clipboard
 *  write needs one, so node sends real input events at the rect this returns. */
const READ_PANEL = `(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const text = (el) => (el && el.textContent ? el.textContent.trim().replace(/\\s+/g, ' ') : '');
  const tabs = () => [...document.querySelectorAll('.tabs button')];
  const byName = (re) => tabs().find((b) => re.test(text(b)));
  let settings = null;
  for (let i = 0; i < 40 && !settings; i += 1) {
    settings = byName(/setting/i);
    if (!settings) await sleep(300);
  }
  if (!settings) return { err: 'no settings tab; tabs=' + tabs().map(text).join('|') };
  const other = byName(/game|media|librar/i);
  if (other) { other.click(); await sleep(400); }
  settings.click();
  await sleep(800);
  let chip = null;
  for (let i = 0; i < 40 && !chip; i += 1) {
    chip = document.querySelector('.build-id');
    if (!chip) await sleep(250);
  }
  if (!chip) return { err: 'the settings panel printed no build identity at all' };
  const record = document.querySelector('.build-record');
  const row = chip.closest('.row');
  const copyBtn = [...document.querySelectorAll('button')].find((b) => text(b) === 'Copy' && row && row.contains(b));
  // A real input event only lands where the page shows the control, so the button has to
  // be in view before its rect means anything.
  if (copyBtn) { copyBtn.scrollIntoView({ block: 'center', inline: 'nearest' }); await sleep(250); }
  const rect = copyBtn ? copyBtn.getBoundingClientRect() : null;
  const inView = !!rect && rect.top >= 0 && rect.left >= 0 && rect.bottom <= innerHeight && rect.right <= innerWidth;
  // toast() re-times an identical line instead of stacking it (#88), so "did a toast
  // appear" is only answerable against a clear stack: dismiss what is on screen first.
  // Only a toast whose title says "dismiss" is clicked — one with a detail opens a modal
  // instead, and a modal would sit over the button being measured.
  const toastEls = () => [...document.querySelectorAll('.toasts .toast')];
  const stacked = toastEls();
  stacked.forEach((b) => { if (b.getAttribute('title') === 'dismiss') b.click(); });
  await sleep(300);
  window.__goonToastMark = toastEls();
  return {
    text: text(chip),
    tip: chip.getAttribute('title') || '',
    record: record ? text(record) : null,
    copyBtn: copyBtn ? 'there' : 'missing',
    inView,
    copyRect: rect && inView ? { x: Math.round(rect.left + rect.width / 2), y: Math.round(rect.top + rect.height / 2) } : null,
    copyWhere: rect
      ? Math.round(rect.left) + ',' + Math.round(rect.top) + ' ' + Math.round(rect.width) + 'x' + Math.round(rect.height) + ' of ' + innerWidth + 'x' + innerHeight
      : 'no rect',
    toastsLeft: window.__goonToastMark.length,
    docTitle: document.title,
  };
})()`;

/** Only the toasts that appeared since the mark — text-diffing a list would miss a
 *  second toast with the same words. */
const NEW_TOASTS = `(() => {
  const mark = window.__goonToastMark || [];
  const text = (el) => (el && el.textContent ? el.textContent.trim().replace(/\\s+/g, ' ') : '');
  return [...document.querySelectorAll('.toasts .toast')].filter((el) => !mark.includes(el)).map(text).filter(Boolean);
})()`;

/** Records what the page really receives, so a click that goes nowhere is measured
 *  instead of assumed. */
const MARK_INPUT = `(() => {
  window.__goonPointer = null;
  addEventListener('pointerdown', (e) => {
    window.__goonPointer = {
      x: Math.round(e.clientX),
      y: Math.round(e.clientY),
      target: e.target && e.target.className ? String(e.target.className) : String(e.target),
    };
  }, true);
  return 'armed';
})()`;
const READ_INPUT = `(() => window.__goonPointer || null)()`;

/** The words that must never appear in window chrome (#27). */
function leakWords(truth, commit) {
  return ['goon', truth.sha, truth.sha.slice(0, 8), commit].filter(Boolean);
}

/**
 * The three checks. Every one compares the app's answer against what node computed from
 * the file, never against another thing the app said, so a self-consistent lie fails.
 */
function judge(info, panel, wins, truth, commit) {
  const notes = [];
  const note = (id, msg) => notes.push({ id, msg });
  if (!info || !info.exeSha256) {
    note('wire', `build_info answered nothing usable: ${JSON.stringify(info)}`);
    return notes;
  }
  if (info.exeSha256 !== truth.sha) {
    note('sha', `the sha the app reports is not the sha of the subject: app ${info.exeSha256.slice(0, 16)}…, subject ${truth.sha.slice(0, 16)}…`);
  }
  if (info.exeBytes !== truth.bytes) {
    note('size', `the size the app reports is not the subject's size: ${info.exeBytes} vs ${truth.bytes}`);
  }
  if (!/^[0-9a-f]{64}$/.test(info.exeSha256)) note('sha-shape', `sha256 is not 64 hex: ${JSON.stringify(info.exeSha256)}`);
  if (!info.builtAt || info.builtAt < 1700000000) note('built-at', `built_at ${info.builtAt} is not a plausible compile time`);
  if (info.dirty === undefined) note('dirty-shape', 'the dirty field is missing, so a clean tree cannot be told from an unknown one');

  if (panel === null) {
    // a chrome-only round: nothing on screen was read, so the panel gets no note either
    // way — a check that was not run is not a check that passed.
  } else if (panel.err) {
    note('panel', `the settings panel: ${panel.err}`);
  } else {
    if (!panel.text.includes(truth.sha.slice(0, 8))) {
      note('chip-sha', `the chip does not carry the subject's sha: ${JSON.stringify(panel.text)}`);
    }
    if (info.commit && !panel.text.includes(info.commit)) {
      note('chip-commit', `the chip does not carry the commit the app reported: ${JSON.stringify(panel.text)}`);
    }
    if (!panel.tip.includes(truth.sha)) note('tip-sha', "the tooltip does not carry the subject's full sha");
    // The clipboard can refuse, so the same facts have to be on the page as text. This is
    // what the first run of this probe found: the Copy button answered "copy failed", and
    // nothing on screen carried the full sha.
    if (!panel.record) {
      note('record', `the panel printed no selectable record: ${JSON.stringify(panel.text)}`);
    } else {
      const want = [truth.sha, String(truth.bytes), commit, info.dirty === null ? 'unknown' : String(info.dirty)];
      const miss = want.filter((w) => w && !panel.record.includes(w));
      if (miss.length) note('record', `the record on the page is missing ${miss.join(', ')}: ${JSON.stringify(panel.record)}`);
    }
    if (panel.copyBtn === 'missing') {
      note('copy', `no Copy button beside the chip: ${JSON.stringify(panel.text)}`);
    } else if (panel.copy && panel.copy.indexOf('never clicked') === 0) {
      note('copy', `the Copy button was not reachable to click: ${panel.copy}`);
    } else if (panel.toastsLeft) {
      note('copy-unmeasured', `${panel.toastsLeft} toast(s) would not dismiss before the click, so a repeated identical line cannot be told from a new one`);
    } else if (panel.arrived === null) {
      // The probe's own input path, not the app: devtools sent the events and the page
      // says nothing arrived, so this says nothing about the Copy button (invariant 42).
      note('copy-unmeasured', `no pointerdown reached the page for a click at ${panel.copy}, so the copy path was not measured`);
    } else if (!panel.toasts || !panel.toasts.length) {
      note('copy', `the Copy button left no toast at all (pointerdown hit ${panel.arrived.target} at ${panel.arrived.x},${panel.arrived.y})`);
    }
  }

  for (const w of wins || []) {
    const t = (w.title || '').toLowerCase();
    const hit = leakWords(truth, commit).find((needle) => t.includes(needle.toLowerCase()));
    if (hit) note('decoy', `window ${w.label} carries ${JSON.stringify(hit)} in its title: ${JSON.stringify(w.title)}`);
  }
  return notes;
}

function report(notes) {
  console.log(`  ${notes.length ? `${notes.length} note(s)` : 'no notes'}`);
  notes.forEach((n) => console.log(`    [${n.id}] ${n.msg}`));
}

async function main() {
  if (!fs.existsSync(EXE)) {
    throw new Error(`no exe at ${EXE} (run cargo build, or tools\\run-release.ps1 and GOON_PROBE_EXE)`);
  }
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(VAULT, { recursive: true });

  // The subject of every claim below: the exact bytes this run launches.
  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);
  for (const f of ['flow.cfg', 'chrome.cfg']) fs.rmSync(path.join(SCRATCH, f), { force: true });
  const bytes = fs.readFileSync(copy);
  const truth = { sha: crypto.createHash('sha256').update(bytes).digest('hex'), bytes: bytes.length };
  console.log(`subject: ${copy}`);
  console.log(`  ${truth.bytes} B, sha256 ${truth.sha.slice(0, 16)}… hashed here in node`);

  // Round A's decoy subject: the same exe with one byte on the end, never launched.
  const mutantPath = path.join(SCRATCH, MUTANT);
  fs.writeFileSync(mutantPath, Buffer.concat([bytes, Buffer.from([0x00])]));
  const mutant = {
    sha: crypto.createHash('sha256').update(fs.readFileSync(mutantPath)).digest('hex'),
    bytes: bytes.length + 1,
  };
  console.log(`round A will call ${MUTANT} the subject: ${mutant.bytes} B, sha256 ${mutant.sha.slice(0, 16)}…`);

  const port = freePort();
  try {
    execSync('taskkill /IM GoonFlow.exe /F', { stdio: 'ignore' });
  } catch {
    /* nothing running */
  }
  await new Promise((r) => setTimeout(r, 700));

  const proc = spawn(copy, [], {
    cwd: SCRATCH,
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` },
    detached: true,
    stdio: 'ignore',
  });
  proc.unref();

  let ws;
  const notMeasured = [];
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
    ws.addEventListener('message', (ev2) => {
      const m = JSON.parse(ev2.data);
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

    const setup = await ev(SETUP());
    if (!setup.unlocked) throw new Error('the scratch vault would not open, so the tabs never appear');
    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await new Promise((r) => setTimeout(r, 3000));
    console.log(`bridge: ${JSON.stringify(await ev(BRIDGE))}`);

    /** A person's click, as input events: a synthetic `.click()` carries no user
     *  activation, and a clipboard write is one of the things that wants it. */
    const clickAt = async (p) => {
      await send('Page.bringToFront', {});
      await send('Input.dispatchMouseEvent', { type: 'mouseMoved', x: p.x, y: p.y, buttons: 0 });
      await send('Input.dispatchMouseEvent', { type: 'mousePressed', x: p.x, y: p.y, button: 'left', buttons: 1, clickCount: 1 });
      await send('Input.dispatchMouseEvent', { type: 'mouseReleased', x: p.x, y: p.y, button: 'left', buttons: 0, clickCount: 1 });
    };

    const round = async (subject) => {
      const info = await ev(INVOKE('build_info'));
      const panel = await ev(READ_PANEL);
      const wins = await ev(INVOKE('list_windows'));
      if (panel.copyRect) {
        await ev(MARK_INPUT);
        await clickAt(panel.copyRect);
        await new Promise((r) => setTimeout(r, 700));
        panel.arrived = await ev(READ_INPUT);
        panel.toasts = await ev(NEW_TOASTS);
        panel.copy = `clicked at ${panel.copyRect.x},${panel.copyRect.y}`;
      } else if (panel.copyBtn === 'there') {
        panel.copy = `never clicked, it was outside the viewport at ${panel.copyWhere}`;
      }
      return { info, panel, wins, notes: judge(info, panel, wins, subject, info ? info.commit : '') };
    };

    // A. the checks are shown able to fail, before anything is reported as green
    console.log(`\n--- round A: the mutant file is presented as the subject ---`);
    const bad = await round(mutant);
    const fired = new Set(bad.notes.map((n) => n.id));
    report(bad.notes);
    console.log(`  chip   ${JSON.stringify(bad.panel.text || bad.panel.err)}`);
    const missing = ROUND_A_NOTES.filter((n) => !fired.has(n));
    if (missing.length) {
      console.log(`\nVERDICT: ${missing.map((m) => `the ${m} check`).join(', ')} did not fire when the subject was a different file — that is a check that cannot fail, not a pass`);
      process.exitCode = 1;
      return;
    }
    console.log(`  every expected note fired (${ROUND_A_NOTES.join(', ')}): these checks do react to the wrong bytes`);

    // C. a window really does quote its own identity
    console.log(`\n--- round C: set_chrome puts the commit and sha prefix in the window title ---`);
    let chromeSet = false;
    const infoC = await ev(INVOKE('build_info'));
    const leakTitle = `Flow build ${infoC.commit} ${truth.sha.slice(0, 8)}`;
    try {
      chromeSet = !!(await ev(INVOKE('set_chrome', { title: leakTitle })));
    } catch (e) {
      console.log(`  not measured: set_chrome answered ${e}`);
    }
    if (!chromeSet) {
      notMeasured.push('the decoy check was never shown able to fail (set_chrome could not set a title)');
    } else {
      await new Promise((r) => setTimeout(r, 800));
      const leaky = await ev(INVOKE('list_windows'));
      const leakNotes = judge(infoC, null, leaky, truth, infoC.commit);
      console.log(`  title set to ${JSON.stringify(leakTitle)}`);
      console.log(`  windows: ${leaky.map((w) => `${w.label}=${JSON.stringify(w.title)}`).join(', ')}`);
      report(leakNotes);
      if (!leakNotes.some((n) => n.id === 'decoy')) {
        console.log('\nVERDICT: the decoy check did not fire when a window title really carried the commit and sha it prints in its own panel — a check that cannot fail, not a pass');
        process.exitCode = 1;
        return;
      }
      console.log('  the decoy check fired against a title that really quoted the build');
      const cleared = await ev(INVOKE('set_chrome', { title: null }));
      await new Promise((r) => setTimeout(r, 600));
      const back = await ev(INVOKE('list_windows'));
      console.log(`  cleared: ${back.map((w) => `${w.label}=${JSON.stringify(w.title)}`).join(', ')} (stored decoy ${JSON.stringify(cleared && cleared.decoy)})`);
    }

    // B. the app as shipped, nothing swapped
    console.log(`\n--- round B: the app, the real subject ---`);
    const good = await round(truth);
    console.log(`  commit ${good.info.commit || '(none)'} · dirty ${good.info.dirty === null ? 'unknown' : good.info.dirty} · version ${good.info.version}`);
    console.log(`  built  ${new Date(good.info.builtAt * 1000).toISOString()} (${good.info.builtAt})`);
    console.log(`  exe    ${good.info.exeBytes} B, sha256 ${good.info.exeSha256.slice(0, 16)}…`);
    console.log(`  chip   ${JSON.stringify(good.panel.text || good.panel.err)}`);
    console.log(`  tip    ${good.panel.tip ? `${good.panel.tip.length} chars, the subject's sha in it: ${good.panel.tip.includes(truth.sha)}` : 'none'}`);
    console.log(`  record ${JSON.stringify(good.panel.record)}`);
    const clip = (good.panel.toasts || []).find((t) => /copied|copy failed/i.test(t)) || '';
    console.log(`  copy   ${good.panel.copy} (rect ${good.panel.copyWhere})`);
    if (/copied/i.test(clip)) {
      console.log('  clipboard: wrote the record');
    } else if (clip) {
      console.log(`  clipboard: refused — ${JSON.stringify(clip)}. Why it refused is not measured here (an input event sent from devtools is not a person's click); the record above is on the page to select by hand.`);
      notMeasured.push('the clipboard write itself (the webview refused it; the panel tells the person to select the line instead)');
    }
    console.log(`  doc.title ${JSON.stringify(good.panel.docTitle)}`);
    for (const w of good.wins) {
      console.log(`  window ${w.label}: ${JSON.stringify(w.title)} (${w.width}x${w.height} at ${w.x},${w.y})`);
    }
    const liveHead = (() => {
      try {
        return execSync('git rev-parse --short HEAD', { cwd: REPO, encoding: 'utf8' }).trim();
      } catch {
        return null;
      }
    })();
    const liveDiff = (() => {
      try {
        return execSync('git diff --name-only HEAD', { cwd: REPO, encoding: 'utf8' }).split(/\r?\n/).filter((l) => l.trim()).length;
      } catch {
        return null;
      }
    })();
    if (!good.info.commit) {
      console.log('  commit: none — build.rs could not ask git, so this build claims nothing about a commit');
    } else if (liveHead === null) {
      console.log(`  commit ${good.info.commit}: not measured against this checkout (git could not be asked here)`);
    } else if (liveHead === good.info.commit) {
      console.log(`  commit ${good.info.commit} is this checkout's HEAD now — a report can name it`);
    } else {
      console.log(`  not measured: HEAD is ${liveHead} now, the binary says ${good.info.commit} — the claim is about build time, and HEAD has moved since`);
    }
    if (good.info.dirty === null) {
      console.log('  dirty: unknown — the app says so rather than claiming a clean tree (#80)');
    } else {
      console.log(`  dirty: ${good.info.dirty} tracked file(s) differed at build time; this folder differs by ${liveDiff === null ? '?' : liveDiff} now`);
    }
    console.log(`  pointerdown ${JSON.stringify(good.panel.arrived)}; toasts since the click: ${JSON.stringify(good.panel.toasts || [])}`);
    report(good.notes);
    const failed = good.notes.filter((n) => n.id !== 'copy-unmeasured');
    good.notes.filter((n) => n.id === 'copy-unmeasured').forEach((n) => notMeasured.push(n.msg));
    if (failed.length) {
      console.log(`\nVERDICT: ${failed.length} problem(s)`);
      process.exitCode = 1;
    } else if (notMeasured.length) {
      console.log(`\nVERDICT: every case that ran passed, and ${notMeasured.length} was not measured: ${notMeasured.join('; ')}`);
      process.exitCode = EXIT_NOT_MEASURED;
    } else {
      console.log('\nVERDICT: all cases OK');
      process.exitCode = 0;
    }
  } finally {
    try {
      if (ws) ws.close();
    } catch {
      /* gone */
    }
    // The guard established at startup that nothing foreign was running, so anything
    // alive now is this probe's own copy.
    try {
      execSync('taskkill /IM GoonFlow.exe /F /T', { stdio: 'ignore' });
    } catch {
      /* gone */
    }
    const left = execSync('tasklist /FI "IMAGENAME eq GoonFlow.exe" /FO CSV /NH', { encoding: 'utf8' })
      .split(/\r?\n/)
      .filter((l) => /GoonFlow\.exe/i.test(l)).length;
    console.log(`instances left after teardown: ${left}`);
    if (left) process.exitCode = process.exitCode || 1;
    if (!process.argv.includes('--keep')) {
      try {
        fs.rmSync(SCRATCH, { recursive: true, force: true });
      } catch {
        /* nothing there */
      }
    }
  }
}

main().catch((e) => {
  if (e && e.code === 'EFOREIGN') {
    console.log(e.message);
    console.log(`not measured: the probe refused before it started (exit ${EXIT_NOT_MEASURED})`);
    process.exitCode = EXIT_NOT_MEASURED;
    return;
  }
  console.log('probe error:', e.message);
  process.exitCode = 3;
});
