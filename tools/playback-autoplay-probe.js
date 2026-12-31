// #108: does a clip the app opens start on its own, does muting it change that, and do the three
// player switches reach the element the app actually builds?
//
// Two sections, because the card asks two different questions.
//
//   **A. the runtime rule.** The card rests on a browser rule ("an unmuted clip will not start by
//   itself") that nobody has read off this runtime. Section A builds a `<video>` in the page the way
//   the compiler builds one and reads what the element does: unmuted, muted before the element is in
//   the page, muted after, `play()` with no gesture, `play()` after a real click. The unmuted answer
//   is a **finding, printed either way**; the muted one is the assertion, because a mute switch that
//   cannot make a clip start is not worth a Settings row.
//
//   **B. the shipping path.** The card's own words ask for a live window: does `currentTime` move
//   after the item opens? Section B creates a vault in this probe's scratch folder, puts a machine-
//   made clip in it, and drives the real UI with real clicks: Settings tab, the mute checkbox, the
//   Media tab, the card, Escape. What it reads is the app's own `<video>`, so the markup, the shared
//   record, the vault write and the browser decision are all in the measured path. Each switch is
//   checked where it lands: `muted`, `loop`, `controls`. Then the vault is locked and unlocked, which
//   is the card's promise that the choices are kept.
//
// Safety. The app runs as a copy inside `%TEMP%\goon-playback-probe`, and since #61 the app roots its
// own data beside its exe, so that copy writes only inside the folder — no real vault is opened and
// nothing is written outside it. It never closes a GoonFlow it did not start: teardown is
// `taskkill /T /F /PID <its own pid>`. By default it **refuses to start at all** (exit 4) while any
// GoonFlow it did not start is running: the app registers `tauri_plugin_single_instance`
// (`src-tauri/src/lib.rs`), whose mutex is named from `config().identifier` and not from the exe path
// (tauri-plugin-single-instance 2.5.5, `platform_impl/windows.rs:81-95`), so a second launch is handed
// to whoever is already up and exits 0 without ever building a webview. Measured with a release
// instance on the box: this probe's scratch copy exited at once and the devtools port reported no page
// for 30 s (exit `3`) — a page behind that port would not have been this probe's.
//
// `--probe-identifier <id>` is the way to measure on a box that is not clear. The exe named by
// `GOON_PROBE_EXE` must have been built with the app identifier `<id>` — a different identifier means
// a different mutex, so the instance already on the box cannot answer this launch. That mode drops the
// refuse-first guard and tightens the identity rule to match: the page must answer both `app_status`
// with an `appData.path` inside the scratch folder **and** `plugin:app|identifier` with `<id>`.
// Measured that way beside a release instance: the page named the probe identifier and the scratch data
// folder, and both sections ran. One thing that mode costs, printed by the run rather than hidden: the
// second instance cannot register the panic hotkey, because the first one holds it
// (`HotKey already registered: CommandOrControl+Alt+L`). No case here depends on that hotkey.
//
// Two kinds of bad news, kept apart: **PROBLEMS** is the app answering wrong; **NOT MEASURED** is this
// run not getting to ask — a control that would not come into the window, a page that never came back.
// A mouse event outside the window lands on nothing, so a click is only sent to a point inside it,
// after asking the element to scroll into view; a control that stays off-screen is a gap, not a switch
// the app refused. Both make the run exit non-zero, and neither is reported as green.
//
//   node tools/playback-autoplay-probe.js                # both sections; needs a clear box
//   node tools/playback-autoplay-probe.js --self-check   # this probe's own rules, no window needed
//   node tools/playback-autoplay-probe.js --keep         # leave the scratch folder alone
//   node tools/playback-autoplay-probe.js --probe-identifier dev.goonflow.probe
//
// Exit codes: 0 every measured check held and nothing was left unasked; 1 a check broke, or a case
// could not be reached, or a GoonFlow of the probe's own was left running; 3 the probe itself failed;
// 4 **not measured** — it refused before anything ran.
'use strict';

const { spawn, execSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');
const { assertNoForeignInstance, foreignInstances, couldNotRead, EXIT_NOT_MEASURED } = require('./probe-guard');
const { mp4Bytes, mp4Tree, wavBytes } = require('./media-fixture');
const { strip: noiseStrip } = require('./test-noise');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-playback-probe');
/** Set by `--probe-identifier <id>`: the exe under test was built with this app identifier, so its
 *  single-instance mutex is its own and the run may start beside an instance already on the box. The
 *  page then has to name it, which is what pageIsMine checks for. */
const PROBE_ID = (() => {
  const i = process.argv.indexOf('--probe-identifier');
  return i > 0 && process.argv[i + 1] ? String(process.argv[i + 1]) : '';
})();

/** Cases this run could not reach: a control that would not come into the window, a page that never
 *  came back, a click that could not be sent. Kept apart from `problems` on purpose — "the app answered
 *  wrong" and "this run never got to ask" are different findings, and both get printed. Neither is
 *  green: a run with a gap exits non-zero. */
const gaps = [];
/** Whether this run has asked the devtools to hand back inspectable objects. Once per run; the call is
 *  what makes `DOMDebugger.getEventListeners` have anything to look at. */
let runtimeEnabled = false;
const ERRLOG = () => path.join(SCRATCH, 'app-stderr.log');
const VAULT_DIR = () => path.join(SCRATCH, 'vault');
const VAULT_PASS = 'probe-108-passphrase';

/** Any movement of the element's clock at all is the whole answer; the wait only has to outlast the
 *  fixture's first decode. */
const WATCH_MS = 2000;
/** The late-mute case leaves the clip alone this long before moving the switch: the shape of a
 *  person flipping it while a clip is already open. */
const LATE_MUTE_MS = 400;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** The page-side verdict: did this element's own clock move? Nothing here is inferred from events
 *  alone; `currentTime` is the number the card asked about. */
function started(r) {
  return r.currentTime > 0 || r.seen.includes('playing');
}

/** The identity rule, kept apart from the run so it can be checked against canned answers: the page
 *  this probe drives must be the instance this probe started. `appData.path` is what the app itself
 *  reports as where its data lives (it is the string Settings names), so it is the app's own answer
 *  to "whose window is this". Whether a vault happens to be open on it is a separate question, asked
 *  where it matters — section A measures an element on any page of this instance, section B writes
 *  settings and so needs the vault this probe unlocked (`pageHasVault`).
 *
 *  `wantId` is the second answer, asked only when the run was started **beside** an instance already
 *  on the box: the exe was built with an app identifier of its own, because the single-instance mutex
 *  is named from `config().identifier` and not from the exe path (tauri-plugin-single-instance 2.5.5,
 *  `platform_impl/windows.rs:81-95`). In that mode the page has to name that identifier, or this run
 *  cannot say whose window it is driving. */
function pageIsMine(appStatus, scratch, wantId, gotId) {
  if (!appStatus || typeof appStatus !== 'object') {
    return { ok: false, why: 'app_status answered ' + JSON.stringify(appStatus) };
  }
  const dir = String(appStatus.appData && appStatus.appData.path ? appStatus.appData.path : '');
  if (!dir) return { ok: false, why: 'app_status named no data folder' };
  const want = path.resolve(scratch).toLowerCase() + path.sep;
  if (!path.resolve(dir).toLowerCase().startsWith(want)) {
    return { ok: false, why: `its data folder is ${dir}, outside ${path.resolve(scratch)}` };
  }
  if (wantId) {
    if (!gotId) {
      return {
        ok: false,
        why: `its data folder is ${dir}, but the page would not name its app identifier, and this run started beside other instances`,
      };
    }
    if (String(gotId) !== wantId) {
      return { ok: false, why: `its app identifier is ${JSON.stringify(gotId)}, not this probe's ${wantId}` };
    }
  }
  return { ok: true, why: `its data folder is ${dir}${wantId ? `, its app identifier is ${gotId}` : ''}` };
}

/** The other half of the proof: is a vault open on this page? Asked before anything writes a setting. */
function pageHasVault(appStatus) {
  return !!(appStatus && typeof appStatus === 'object' && appStatus.unlocked);
}

/** Both answers the identity rule reads. The identifier invoke is `plugin:app|identifier` — what
 *  `@tauri-apps/api`'s `getIdentifier()` calls (node_modules/@tauri-apps/api/app.js), allowed here by
 *  `core:default` in `src-tauri/capabilities/default.json`. A refused or empty answer is kept as null
 *  so the rule can refuse on it rather than the run crashing on it. */
async function readIdentity(call, scratch, wantId) {
  const status = (await call('app_status', {})).value;
  let gotId = null;
  if (wantId) {
    const r = await call('plugin:app|identifier', {});
    gotId = r && r.ok && typeof r.value === 'string' ? r.value : null;
  }
  const verdict = pageIsMine(status, scratch, wantId, gotId);
  return { ...verdict, unlocked: pageHasVault(status) };
}

// ---------- section A: the runtime rule, on an element built by hand ----------
/** One case, one element, built the way the app's compiled markup builds one.
 *
 *  svelte 5.57.3 emits `<video autoplay="">` in the static string and then writes
 *  `video.controls = ...; video.loop = ...; video.muted = ...;` **before** `$.append` — read off the
 *  installed compiler. So `mute: 'before'` is the shipped order and `mute: 'late'` is the one a
 *  person hits by moving the switch while a clip is open. */
const PAGE_CASE = (url, c, lateMs) => `(async () => {
  const v = document.createElement('video');
  window.__pbcase = v;
  window.__pbseen = [];
  for (const name of ['loadstart', 'loadedmetadata', 'canplay', 'playing', 'pause', 'waiting', 'error']) {
    v.addEventListener(name, () => window.__pbseen.push(name));
  }
  v.setAttribute('autoplay', '');
  v.setAttribute('loop', '');
  v.setAttribute('controls', '');
  ${c.mute === 'before' ? 'v.muted = true;' : ''}
  document.body.appendChild(v);
  v.src = ${JSON.stringify(url)};
  ${c.mute === 'late' ? `await new Promise((r) => setTimeout(r, ${lateMs}));\n  v.muted = true;` : ''}
  ${c.explicitPlay ? `
  let play = 'not-called';
  try { await v.play(); play = 'resolved'; }
  catch (e) { play = 'rejected:' + (e && e.name ? e.name : String(e)); }
  window.__pbplay = play;` : ''}
  const until = Date.now() + ${WATCH_MS};
  while (Date.now() < until) {
    await new Promise((r) => setTimeout(r, 50));
    if (v.currentTime > 0) break;
  }
  return {
    visibility: document.visibilityState,
    muted: v.muted,
    loop: v.loop,
    controls: v.controls,
    paused: v.paused,
    currentTime: Math.round(v.currentTime * 100) / 100,
    ready: v.readyState,
    duration: Number.isFinite(v.duration) ? Math.round(v.duration * 100) / 100 : null,
    error: v.error ? v.error.code + ':' + v.error.message : null,
    seen: window.__pbseen.slice(),
    play: window.__pbplay || null,
    inDom: document.contains(v),
  };
})()`;

const PAGE_RESET = `(() => {
  const v = window.__pbcase;
  if (v) {
    v.pause();
    v.removeAttribute('src');
    v.load();
    if (typeof v.remove === 'function') v.remove();
  }
  delete window.__pbcase;
  delete window.__pbplay;
  delete window.__pbseen;
  return true;
})()`;

/** A listener, so "the page got a click" is measured rather than assumed. A synthetic DOM event is
 *  not a user activation, so the gesture goes in through devtools; this only proves it landed. */
const PAGE_ARM_CLICK = `(() => {
  window.__clicks = 0;
  document.addEventListener('click', () => { window.__clicks += 1; });
  return true;
})()`;

const CASES = [
  { name: 'markup-today', note: 'what the app asks for today: autoplay, loop, controls, no mute' },
  { name: 'muted-before-attach', mute: 'before', note: 'the shape the compiled markup builds, mute switch on' },
  { name: 'muted-while-open', mute: 'late', note: 'the clip was left to start, then the switch moved' },
  { name: 'play-without-a-gesture', explicitPlay: true, note: 'no autoplay attribute; play() called by code' },
  { name: 'play-after-a-click', explicitPlay: true, click: true, note: 'a trusted click first, then play()' },
];

function judgeCase(c, r, problems) {
  const did = started(r);
  if (r.error) problems.push(`${c.name}: the element reported an error (${r.error})`);
  if (!r.inDom) problems.push(`${c.name}: the element left the page, so nothing was watched`);
  if (r.ready < 1 && !r.error) {
    problems.push(`${c.name}: the fixture never decoded (readyState ${r.ready}), so this case answers nothing`);
  }
  if (r.visibility !== 'visible') {
    problems.push(`${c.name}: the page was ${r.visibility}, not visible, which is a different policy question`);
  }
  if (c.name === 'muted-before-attach' && !did) {
    problems.push('a muted clip did not start, and that is the whole reason the mute switch is asked for');
  }
  return did;
}

// ---------- section B: the app's own viewer ----------
/** Wraps the page's own `invoke` so a run can say whether a UI action reached the backend at all.
 *  Transparent: whatever the real invoke returns or throws is passed straight through. Without it,
 *  "the change handler never ran", "the handler ran and the backend refused", and "the write landed
 *  and something read a stale answer" all print as the same line — and a run that printed only that
 *  line could not tell an app fault from a probe fault. Calls this probe makes itself are marked
 *  `fromApp: false` by the flag PAGE_CALL sets, so the app's own writes can be named apart. */
const PAGE_WRAP_INVOKE = `(() => {
  const I = window.__TAURI_INTERNALS__;
  if (!I || I.__probeInvokeWrap) return { wrapped: !!I };
  const orig = I.invoke.bind(I);
  window.__probeInvokes = [];
  I.invoke = (cmd, args, opts) => {
    const fromApp = !I.__probeSelf;
    let parsed = null;
    try { parsed = JSON.parse(JSON.stringify(args === undefined ? null : args)); } catch { parsed = null; }
    const rec = { cmd: String(cmd), args: parsed, fromApp };
    let p;
    try {
      p = orig(cmd, args, opts);
    } catch (e) {
      // A bridge that throws before returning a promise is a different shape of refusal, and a
      // wrapper that only records rejections would report "the app never asked" for it.
      rec.ok = false;
      rec.error = 'threw synchronously: ' + String(e && e.message ? e.message : e);
      window.__probeInvokes.push(rec);
      throw e;
    }
    return p.then(
      (v) => { rec.ok = true; window.__probeInvokes.push(rec); return v; },
      (e) => { rec.ok = false; rec.error = String(e && e.message ? e.message : e); window.__probeInvokes.push(rec); throw e; },
    );
  };
  I.__probeInvokeWrap = true;
  return { wrapped: true };
})()`;

/** Page-level errors, kept where the run can read them. An event handler that throws in a delegated
 *  dispatch is rethrown on a microtask, so the only place it shows up is the page's own error event —
 *  and a click that reaches no backend call looks exactly like a handler that never ran. */
const PAGE_WATCH_ERRORS = `(() => {
  if (window.__probeErrorsArmed) return true;
  window.__probeErrorsArmed = true;
  window.__probeErrors = [];
  window.addEventListener('error', (e) => {
    window.__probeErrors.push({
      kind: 'error',
      msg: String((e && e.message) || (e && e.error) || ''),
      where: String((e && e.filename) || '') + ':' + ((e && e.lineno) || 0),
    });
  });
  window.addEventListener('unhandledrejection', (e) => {
    const r = e && e.reason;
    window.__probeErrors.push({ kind: 'rejection', msg: String((r && r.message) || r || '') });
  });
  return true;
})()`;

/** The invoke bridge as the page holds it. This exists because a wrapper that records nothing and an
 *  app that asks for nothing print the same line, and only one of them is a finding about the app. It
 *  tries one write of its own and puts the real function back either way, so it measures whether a
 *  wrapper can sit on the bridge without leaving the page changed. */
const PAGE_BRIDGE_SHAPE = `(() => {
  const I = window.__TAURI_INTERNALS__;
  const d = I ? Object.getOwnPropertyDescriptor(I, 'invoke') : null;
  const wd = Object.getOwnPropertyDescriptor(window, '__TAURI_INTERNALS__');
  let sticks = null;
  if (I) {
    try {
      const real = I.invoke;
      const mark = () => 'this write went in';
      I.invoke = mark;
      sticks = I.invoke === mark;
      I.invoke = real;
      sticks = { took: sticks, restored: I.invoke === real };
    } catch (e) {
      sticks = { threw: String(e && e.message ? e.message : e) };
    }
  }
  return {
    bridgeNames: Object.getOwnPropertyNames(window).filter((n) => /TAURI/i.test(n)),
    present: !!I,
    frozen: I ? Object.isFrozen(I) : null,
    sealed: I ? Object.isSealed(I) : null,
    invokeType: I ? typeof I.invoke : null,
    invokeOwnProperty: !!d,
    invokeWritable: d ? !!d.writable : null,
    windowProperty: wd
      ? { accessor: !!(wd.get || wd.set), writable: !!wd.writable, configurable: !!wd.configurable }
      : null,
    writeTest: sticks,
    wrappedFlag: I ? !!I.__probeInvokeWrap : null,
  };
})()`;

/** The fallback wrapper for a bridge that will not take a property write: a getter on `window` handing
 *  out a proxy over the real object, so a later `window.__TAURI_INTERNALS__.invoke(...)` reaches the
 *  recorder. Everything else on the bridge is passed through bound to the real object, so the page keeps
 *  the object it expects. Printed as what this run had to do, not as a fact about the app. */
const PAGE_WRAP_INVOKE_BY_PROXY = `(() => {
  const real = window.__TAURI_INTERNALS__;
  if (!real) return { wrapped: false, why: 'no bridge on this page' };
  if (window.__probeInvokeProxy) return { wrapped: window.__TAURI_INTERNALS__ === window.__probeInvokeProxy, why: 'a proxy is already on the page' };
  const orig = real.invoke.bind(real);
  const record = (cmd, args, opts) => {
    const fromApp = !real.__probeSelf;
    let parsed = null;
    try { parsed = JSON.parse(JSON.stringify(args === undefined ? null : args)); } catch { parsed = null; }
    const rec = { cmd: String(cmd), args: parsed, fromApp };
    let p;
    try { p = orig(cmd, args, opts); }
    catch (e) { rec.ok = false; rec.error = 'threw synchronously: ' + String(e && e.message ? e.message : e); (window.__probeInvokes || []).push(rec); throw e; }
    return p.then(
      (v) => { rec.ok = true; (window.__probeInvokes || []).push(rec); return v; },
      (e) => { rec.error = String(e && e.message ? e.message : e); rec.ok = false; (window.__probeInvokes || []).push(rec); throw e; },
    );
  };
  const proxy = new Proxy(real, {
    get(t, k) {
      if (k === 'invoke') return record;
      const v = t[k];
      return typeof v === 'function' ? v.bind(t) : v;
    },
    set(t, k, v) { t[k] = v; return true; },
  });
  window.__probeInvokes = (window.__probeInvokes || []);
  window.__probeInvokeProxy = proxy;
  try {
    Object.defineProperty(window, '__TAURI_INTERNALS__', {
      configurable: true,
      get: () => proxy,
      set: (v) => { window.__probeRealInternals = v; },
    });
  } catch (e) {
    delete window.__probeInvokeProxy;
    return { wrapped: false, why: 'the getter was refused: ' + String(e && e.message ? e.message : e) };
  }
  return { wrapped: window.__TAURI_INTERNALS__ === proxy, why: 'a getter over the real bridge' };
})()`;

/** How many invoke records the page holds now — the number a self-test checks to see whether the
 *  wrapper is on the path at all. */
const PAGE_INVOKE_COUNT = `(() => (window.__probeInvokes || []).length)()`;

/** Calls the handler the runtime itself put on the mute control, with an event of the page's own
 *  making. This is not a person's click and never reported as one: it answers what the handler does
 *  when it runs, which is the half a mouse click cannot answer on its own. */
const PAGE_CALL_MUTE_HANDLER = () => `(() => {
  const c = (${FIND_MUTE_INPUT});
  if (!c) return { ran: false, why: 'no mute control on the page' };
  for (const s of Object.getOwnPropertySymbols(c)) {
    const slot = c[s];
    if (slot && typeof slot === 'object' && typeof slot.change === 'function') {
      try {
        slot.change(new Event('change', { bubbles: true }));
        return { ran: true, checked: c.checked };
      } catch (e) {
        return { ran: false, why: 'the handler threw: ' + String(e && e.message ? e.message : e) };
      }
    }
  }
  return { ran: false, why: 'the control carries no change handler in the runtime slot' };
})()`;

/** The same control with the page firing the click itself. Not a trusted mouse event, and printed as
 *  its own case for that reason. */
const PAGE_DISPATCH_MUTE_CLICK = () => `(() => {
  const c = (${FIND_MUTE_INPUT});
  if (!c) return { sent: false, why: 'no mute control on the page' };
  c.click();
  return { sent: true, checked: c.checked };
})()`;

/** Dispatches the event the runtime listens for, without a mouse. It tests the delegation path by
 *  itself: an event that reaches no handler is a different fault from a handler that does nothing. */
const PAGE_DISPATCH_MUTE_CHANGE = () => `(() => {
  const c = (${FIND_MUTE_INPUT});
  if (!c) return { sent: false, why: 'no mute control on the page' };
  c.dispatchEvent(new Event('change', { bubbles: true }));
  return { sent: true, checked: c.checked };
})()`;

/** Watches the events a control is supposed to answer with. Captured at the document, so it sees an
 *  event whether or not anything else handled it: an event that fired and bubbled and still produced
 *  no backend call is a different fault from an event that never fired. */
const PAGE_WATCH_EVENTS = `(() => {
  if (window.__probeEventsArmed) return true;
  window.__probeEventsArmed = true;
  window.__probeEvents = [];
  for (const name of ['click', 'change', 'input']) {
    document.addEventListener(
      name,
      (e) => {
        const t = e.target;
        window.__probeEvents.push({
          name,
          tag: t && t.tagName ? t.tagName : null,
          type: t && t.type ? String(t.type) : null,
          cls: t && t.className ? String(t.className).slice(0, 30) : null,
          trusted: e.isTrusted !== false,
          bubbles: e.bubbles,
        });
      },
      true,
    );
  }
  return true;
})()`;

/** The app's own invokes since a mark, optionally only one command. */
const PAGE_INVOKES_SINCE = (mark, only) => `(() => {
  const all = window.__probeInvokes || [];
  const want = ${JSON.stringify(only || '')};
  return all.slice(${mark}).filter((r) => !want || r.cmd === want).map((r) => ({ cmd: r.cmd, args: r.args, ok: r.ok, error: r.error || null, fromApp: !!r.fromApp }));
})()`;

/** Events the watchers saw since a mark. */
const PAGE_EVENTS_SINCE = (mark) => `(() => (window.__probeEvents || []).slice(${mark}))()`;

/** Page errors since a mark. */
const PAGE_ERRORS_SINCE = (mark) => `(() => (window.__probeErrors || []).slice(${mark}))()`;

/** How many invokes the page itself made, counting from the moment the wrapper went on. */
const PAGE_APP_INVOKE_COUNT = `(() => (window.__probeInvokes || []).filter((r) => r.fromApp).length)()`;

/** Reads the vault until it answers what `done` accepts, or the wait runs out — and reports how long
 *  that took. A switch write is a command the page sends and an answer that comes back later, so one
 *  read taken the instant the click lands can miss a write that arrives a moment after it, and the run
 *  would report the app as dead when it was only slower than the read. */
async function waitForVault(call, done, ms) {
  const t0 = Date.now();
  let polls = 0;
  let last = await call('get_playback_settings', {});
  polls += 1;
  while (!done(last.ok ? last.value : null) && Date.now() - t0 < ms) {
    await sleep(120);
    last = await call('get_playback_settings', {});
    polls += 1;
  }
  return { ...last, ms: Date.now() - t0, polls };
}

/** The same, tallied by command: a page-load opens dozens of calls, and the run needs to see that the
 *  instrument is reading the app at all without printing dozens of lines. */
const PAGE_APP_INVOKE_SUMMARY = `(() => {
  const by = {};
  for (const r of (window.__probeInvokes || []).filter((x) => x.fromApp)) {
    const k = r.cmd + (r.ok ? '' : ' (refused)');
    by[k] = (by[k] || 0) + 1;
  }
  return by;
})()`;

/** Which events this very element carries a handler for, read out of the runtime's own symbol slots on
 *  the node. It answers "was a handler ever put on this control" from the live page, which is a
 *  different fact from "the app made no backend call" and is the one that tells those two apart.
 *  Printed as a diagnostic, not shipped as an assertion: the slot names belong to the runtime. */
const PAGE_MUTE_HANDLER_SLOTS = () => `(() => {
  const c = (${FIND_MUTE_INPUT});
  if (!c) return null;
  const out = { tag: c.tagName, type: String(c.type || ''), attached: document.contains(c), symbols: [] };
  for (const s of Object.getOwnPropertySymbols(c)) {
    const v = c[s];
    if (v && typeof v === 'object') {
      const events = Object.keys(v).filter((k) => typeof v[k] === 'function');
      out.symbols.push({ slot: String(s), events });
    }
  }
  return out;
})()`;

/** How many of each watch list the page holds now, so "since" means since this moment. */
const PAGE_MARKS = `(() => ({
  invokes: (window.__probeInvokes || []).length,
  events: (window.__probeEvents || []).length,
  errors: (window.__probeErrors || []).length,
}))()`;

/** The control this run is about to click, named the way the page holds it. A second element with the
 *  same text would otherwise be clicked in its place and reported as the app refusing. */
const PAGE_MUTE_LABEL_INFO = `(() => {
  const labels = Array.from(document.querySelectorAll('label')).filter((l) => l.textContent.trim() === 'mute');
  const one = labels[0];
  const row = one ? one.closest('.row') : null;
  const titles = row ? Array.from(document.querySelectorAll('.group-title')).filter((t) => t.compareDocumentPosition(row) & Node.DOCUMENT_POSITION_FOLLOWING) : [];
  const group = titles.length ? String(titles[titles.length - 1].textContent || '').trim() : null;
  return {
    count: labels.length,
    cls: one ? String(one.className) : null,
    group,
    inRow: row ? row.querySelectorAll('label.inline-check').length : 0,
    rowLabels: row ? Array.from(row.querySelectorAll('label')).map((l) => String(l.textContent || '').trim()) : [],
  };
})()`;

/** A tauri command, called from the page, with a rejection turned into a value: a refusal is
 *  evidence, and a thrown expression would read as a probe bug. `__probeSelf` marks it as this
 *  probe's own call so the wrapper does not count it as one the app made. */
const PAGE_CALL = (cmd, args) => `(async () => {
  const I = window.__TAURI_INTERNALS__;
  I.__probeSelf = true;
  try {
    const v = await I.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args || {})}, {});
    I.__probeSelf = false;
    return { ok: true, value: v };
  }
  catch (e) { I.__probeSelf = false; return { ok: false, error: String(e && e.message ? e.message : e) }; }
})()`;

/** What it means for the viewer's play url to name something it should not: a file path, the
 *  fixture's own file name, or a traversal. The app's own route is not a leak: `vault_url` is
 *  `http://127.0.0.1:<port>/<key>/vault/<id>` (`media_serve.rs:294-295`), so the word `vault` appears
 *  in every play url this app ever makes. An earlier version of this file tested for that word and
 *  reported four "leaks" per run, all of them the app's own route. One owner for the rule — the
 *  page-side read below and the self-check's canned urls both use this expression. */
const LEAK_RE = /file:|\\|\.\.|(^|[^A-Za-z])[A-Za-z]:[/\\]|probe-clip/i;

/** Node-side half of the same rule, so the self-check can hold canned urls against it. */
function playUrlLeaks(url) {
  return LEAK_RE.test(String(url || ''));
}

/** Reads the element the app made, not one the probe made. The probe asks for the same numbers
 *  section A asks for, so the two sections can be read side by side. */
const PAGE_APP_VIDEO = (watchMs) => `(() => {
  const v = document.querySelector('video');
  if (!v) return null;
  window.__pbapp = v;
  window.__pbappSeen = [];
  for (const name of ['playing', 'pause', 'waiting', 'error', 'loadedmetadata']) {
    v.addEventListener(name, () => window.__pbappSeen.push(name), { once: true });
  }
  const src = String(v.currentSrc || v.src || '');
  return {
    srcLeakedPath: new RegExp(${JSON.stringify(LEAK_RE.source)}, 'i').test(src) ? src : null,
    srcHost: src ? new URL(src).host : null,
    muted: v.muted,
    loop: v.loop,
    controls: v.controls,
    autoplay: v.autoplay,
    paused: v.paused,
    currentTime: Math.round(v.currentTime * 100) / 100,
    ready: v.readyState,
    duration: Number.isFinite(v.duration) ? Math.round(v.duration * 100) / 100 : null,
    error: v.error ? v.error.code + ':' + v.error.message : null,
    seen: window.__pbappSeen.slice(),
    watchMs: ${watchMs},
    visibility: document.visibilityState,
  };
})()`;

const PAGE_APP_VIDEO_LATER = (watchMs) => `(async () => {
  const v = window.__pbapp;
  if (!v) return null;
  await new Promise((r) => setTimeout(r, ${watchMs}));
  return {
    thenCurrentTime: Math.round(v.currentTime * 100) / 100,
    thenPaused: v.paused,
    thenSeen: window.__pbappSeen.slice(),
    stillThere: document.contains(v),
  };
})()`;

const PAGE_APP_VIDEO_CLOSE = `(() => {
  const v = window.__pbapp;
  if (v && typeof v.pause === 'function') v.pause();
  delete window.__pbapp;
  delete window.__pbappSeen;
  return !document.querySelector('video');
})()`;

/** Where a page element sits, so the click that follows is a real mouse event at real coordinates
 *  rather than a synthetic event the browser would not treat as a user gesture.
 *
 *  Two things this has to answer, because a mouse event outside the window lands on nothing. The
 *  Settings page is taller than the window, so the box is measured **after** asking for the element to
 *  come into view — a first version read the box as it stood and clicked at y=2053 in an 800 px window,
 *  which is not the app ignoring a switch, it is the probe clicking at empty space. And it reports
 *  whether the point is inside the window, so the run can say *not measured* instead of *the checkbox
 *  did not change*. */
const PAGE_FIND = (expr) => `(() => {
  const el = (${expr});
  if (!el) return null;
  if (el.scrollIntoView) el.scrollIntoView({ block: 'center', inline: 'nearest' });
  const r = el.getBoundingClientRect();
  if (!r.width || !r.height) return null;
  const x = Math.round(r.left + r.width / 2);
  const y = Math.round(r.top + r.height / 2);
  return {
    x,
    y,
    text: String(el.textContent || '').trim().slice(0, 40),
    tag: el.tagName,
    inView: x >= 0 && y >= 0 && x <= innerWidth && y <= innerHeight,
    view: { w: innerWidth, h: innerHeight },
  };
})()`;

/** The three things the run clicks, named the way the app spells them on screen. */
const FIND_SETTINGS_TAB = `Array.from(document.querySelectorAll('button.tab')).find((b) => b.textContent.trim().startsWith('Settings'))`;
const FIND_MEDIA_TAB = `Array.from(document.querySelectorAll('button.tab')).find((b) => b.textContent.trim().startsWith('Media'))`;
const FIND_FIRST_TILE = `document.querySelector('button.tile')`;
const FIND_MUTE_INPUT = `(() => {
  const label = Array.from(document.querySelectorAll('label')).find((l) => l.textContent.trim() === 'mute');
  return label ? label.querySelector('input[type="checkbox"]') : null;
})()`;
/** The same control's other half. A person clicks the row as often as the box, so this is the fallback
 *  target before the run says the panel did not answer. */
const FIND_MUTE_LABEL = `Array.from(document.querySelectorAll('label')).find((l) => l.textContent.trim() === 'mute')`;

async function findSpot(ev, expr) {
  return ev(PAGE_FIND(expr));
}

/** Polls for an element without touching it, so "it never appeared" and "it was clicked" stay two
 *  different findings. */
async function waitForSpot(ev, expr, ms) {
  const tries = Math.max(1, Math.round(ms / 150));
  for (let i = 0; i < tries; i += 1) {
    const spot = await findSpot(ev, expr);
    if (spot) return spot;
    await sleep(150);
  }
  return null;
}

async function clickSpot(send, spot) {
  for (const type of ['mousePressed', 'mouseReleased']) {
    await send('Input.dispatchMouseEvent', { type, x: spot.x, y: spot.y, button: 'left', clickCount: 1 });
  }
  await sleep(200);
}

async function clickAt(send, ev, expr, label, problems) {
  const spot = await waitForSpot(ev, expr, 3000);
  if (!spot) {
    gaps.push(`${label}: not measured — nothing on the page matched, so no click was sent and nothing was asked of the app`);
    return null;
  }
  if (spot.inView === false) {
    gaps.push(
      `${label}: not measured — its box sits at ${spot.x},${spot.y}, outside the ${spot.view.w}x${spot.view.h} window even after scrolling, ` +
        `so no mouse event was sent. That is this run not reaching the control, not the app refusing it`,
    );
    return null;
  }
  await clickSpot(send, spot);
  return spot;
}

/** Opens the app's viewer and reads its element: the card's live-window question. */
async function openViewerAndRead(ev, send, problems, label) {
  const tile = await clickAt(send, ev, FIND_FIRST_TILE, `${label}: the card`, problems);
  if (!tile) return null;
  let r = null;
  for (let i = 0; i < 20 && !r; i += 1) {
    await sleep(150);
    r = await ev(PAGE_APP_VIDEO(WATCH_MS));
  }
  if (!r) {
    problems.push(`${label}: no <video> appeared after the card was clicked, so the viewer never opened`);
    return null;
  }
  const later = await ev(PAGE_APP_VIDEO_LATER(WATCH_MS));
  if (!later || !later.stillThere) problems.push(`${label}: the element left the page while it was being watched`);
  const did =
    (later ? later.thenCurrentTime : r.currentTime) > 0 ||
    r.seen.includes('playing') ||
    !!(later && later.thenSeen && later.thenSeen.includes('playing'));
  console.log(`  ${label}: card at ${tile.x},${tile.y} (${tile.text}) -> video muted=${r.muted} loop=${r.loop} controls=${r.controls} paused=${r.paused}${later ? ` later=${later.thenCurrentTime}s` : ''}`);
  console.log(`  ${label}: measured ${did ? 'STARTED' : 'did not start'} (currentTime ${r.currentTime}s then ${later ? later.thenCurrentTime : '?'}s, readyState ${r.ready}, duration ${r.duration}, events ${JSON.stringify(r.seen)}${r.error ? ', error ' + r.error : ''})`);
  if (r.error) problems.push(`${label}: the app's own element reported ${r.error}`);
  if (r.ready < 1 && !r.error) problems.push(`${label}: the stored clip never decoded in the viewer (readyState ${r.ready})`);
  if (r.srcLeakedPath) problems.push(`${label}: the play url named a path (${r.srcLeakedPath})`);
  if (r.visibility !== 'visible') problems.push(`${label}: the page was ${r.visibility}`);
  await ev(PAGE_APP_VIDEO_CLOSE);
  return { read: r, later, started: did };
}

async function closeViewerWithEscape(ev, send, problems, label) {
  for (const type of ['keyDown', 'keyUp']) {
    await send('Input.dispatchKeyEvent', { type, key: 'Escape', code: 'Escape', windowsVirtualKeyCode: 27 });
  }
  await sleep(250);
  const gone = await ev(`(() => !document.querySelector('video'))()`);
  if (gone !== true) problems.push(`${label}: Escape did not close the viewer, so the next opening is not a fresh element`);
  return gone === true;
}

async function setSwitchThroughPanel(ev, send, problems, label) {
  const tab = await clickAt(send, ev, FIND_SETTINGS_TAB, `${label}: the Settings tab`, problems);
  if (!tab) return null;
  const input = await waitForSpot(ev, FIND_MUTE_INPUT, 4000);
  if (!input) {
    gaps.push(`${label}: not measured — no mute checkbox was found in Settings, so the panel was never exercised`);
    return null;
  }
  if (input.inView === false) {
    gaps.push(
      `${label}: not measured — the mute checkbox sits at ${input.x},${input.y}, outside the ` +
        `${input.view.w}x${input.view.h} window after scrolling, so no click was sent`,
    );
    return null;
  }
  const read = () =>
    ev(`(() => { const c = (${FIND_MUTE_INPUT}); return c ? { checked: c.checked, disabled: c.disabled } : null; })()`);
  const marks = await ev(PAGE_MARKS);
  const before = await read();
  await clickSpot(send, input);
  let after = await read();
  let where = `the box at ${input.x},${input.y}`;
  // A person clicks the row as often as the box itself, and a label forwards to its input. If the box
  // did not answer, the label is tried before this run calls the panel dead — and the log says which
  // one of the two moved it.
  if (after && before && after.checked === before.checked) {
    const lab = await waitForSpot(ev, FIND_MUTE_LABEL, 1500);
    if (lab && lab.inView !== false) {
      await clickSpot(send, lab);
      after = await read();
      where = `the box at ${input.x},${input.y}, then the label at ${lab.x},${lab.y}`;
    } else if (lab) {
      gaps.push(`${label}: the label for the mute box is at ${lab.x},${lab.y}, outside the window, so it was not tried`);
    }
  }
  const changed = !!(after && before && after.checked !== before.checked);
  console.log(`  ${label}: clicked ${where} (checked ${JSON.stringify(before)} -> ${JSON.stringify(after)})`);
  if (!changed) {
    problems.push(`${label}: a real click on the mute control did not change it, so nothing was asked of the vault`);
  }
  return { tab, input, before, after, changed, where, marks };
}

/** The instruments as one script, so they can go in before the app's own scripts: a wrapper installed
 *  after the app has already made its calls can only report calls made after that moment, and an empty
 *  list then means nothing. `Page.addScriptToEvaluateOnNewDocument` puts it at the start of every later
 *  document, including the reloads this run makes. The proxy route only runs if the direct write did not
 *  take, so a bridge that accepts the wrapper keeps the wrapper it has. */
const INSTRUMENT_ON_LOAD = [
  PAGE_WRAP_INVOKE,
  `(() => { const I = window.__TAURI_INTERNALS__; if (I && I.__probeInvokeWrap) return 'the bridge took the wrapper directly'; return (${PAGE_WRAP_INVOKE_BY_PROXY}); })()`,
  PAGE_WATCH_EVENTS,
  PAGE_WATCH_ERRORS,
].join(';\n');

/** Installs the wrapper on every new document. Returns what happened, in words the run prints. */
async function instrumentEveryDocument(send) {
  try {
    await send('Page.enable', {});
  } catch {
    /* some builds answer this without it; the next call is the one that matters */
  }
  try {
    const r = await send('Page.addScriptToEvaluateOnNewDocument', { source: INSTRUMENT_ON_LOAD });
    return { ok: true, why: `identifier ${r && r.identifier}` };
  } catch (e) {
    return { ok: false, why: e && e.message ? e.message : String(e) };
  }
}

/** Installs the invoke wrapper and the event watchers and returns the marks every "since" is measured
 *  from. Idempotent, and run again after each reload: a reloaded page holds neither. */
async function armInstrumentation(ev) {
  const w = await ev(PAGE_WRAP_INVOKE);
  let mode = w && w.wrapped ? 'direct' : null;
  if (!mode) {
    const p = await ev(PAGE_WRAP_INVOKE_BY_PROXY);
    if (p && p.wrapped) mode = 'proxy';
  }
  await ev(PAGE_WATCH_EVENTS);
  await ev(PAGE_WATCH_ERRORS);
  const marks = await ev(PAGE_MARKS);
  return { ...marks, wrapped: !!mode, mode };
}

/** Proves whether the invoke wrapper is on the page's call path before any conclusion is drawn from an
 *  empty list of app calls. It makes one call of this probe's own and checks the wrapper recorded it:
 *  a wrapper that cannot see a call it knows was made cannot see an app call either, and every
 *  "the app never asked" line below it would be an artefact of the instrument. */
async function instrumentSelfTest(ev, call, label) {
  const shape = await ev(PAGE_BRIDGE_SHAPE);
  console.log(`  ${label}: the invoke bridge as the page holds it: ${JSON.stringify(shape)}`);
  let mode = shape.wrappedFlag ? 'direct' : null;
  const tryOne = async () => {
    const n0 = await ev(PAGE_INVOKE_COUNT);
    const r = await call('app_status', {});
    const n1 = await ev(PAGE_INVOKE_COUNT);
    const recs = await ev(PAGE_INVOKES_SINCE(n0, ''));
    return { callOk: !!(r && r.ok), grew: n1 > n0, recs };
  };
  let probe = await tryOne();
  if (!probe.grew) {
    const p = await ev(PAGE_WRAP_INVOKE_BY_PROXY);
    console.log(`  ${label}: the wrapper did not see a call this probe made itself, so the proxy route was tried: ${JSON.stringify(p)}`);
    mode = p && p.wrapped ? 'proxy' : null;
    probe = await tryOne();
  }
  console.log(
    `  ${label}: the wrapper is on the call path: ${probe.grew ? `yes (${JSON.stringify(probe.recs)})` : 'no'} — ` +
      `${probe.grew ? 'an empty app-side list below is an answer from the app' : 'an empty app-side list below says nothing about the app'}`,
  );
  return { ...probe, mode };
}

/** What listeners the page really holds on an element, read out of the runtime rather than assumed. A
 *  delegated handler only runs if something at the root is listening for that event, and "the app never
 *  wrote" means something quite different when the document holds no listener for it at all. */
async function listenersOn(send, expression, label) {
  try {
    // Without this the page hands back no object to ask about, and the answer comes out as "nothing to
    // inspect", which reads like an empty listener list rather than a call that was never made.
    if (!runtimeEnabled) {
      runtimeEnabled = true;
      await send('Runtime.enable', {});
    }
    const r = await send('Runtime.evaluate', { expression, returnByValue: false });
    if (!r.objectId) return { label, why: 'the page gave no object to inspect' };
    const res = await send('DOMDebugger.getEventListeners', { objectId: r.objectId, depth: 0 });
    const list = (res.listeners || []).map((l) => {
      const text = String((l.handler && l.handler.description) || l.handlerName || '');
      return { type: l.type, capture: !!l.useCapture, probe: /__probe/.test(text), app: !/__probe/.test(text) };
    });
    const count = (pred) => {
      const by = {};
      for (const l of list) if (pred(l)) by[l.type] = (by[l.type] || 0) + 1;
      return by;
    };
    return { label, total: list.length, fromApp: count((l) => l.app), fromProbe: count((l) => l.probe) };
  } catch (e) {
    return { label, why: e && e.message ? e.message : String(e) };
  }
}

/** The vault was written through the command bridge, so the grid on screen is a list the app made
 *  before the item existed. Reloading is the honest way to get a grid that reflects the vault, and it
 *  is also the route the card's promise rides on: a fresh page holds no player record, so whatever the
 *  clip answers afterwards came out of the vault. */
async function reloadPage(ev, send, problems, label) {
  try {
    await ev('(() => { location.reload(); return true; })()');
  } catch {
    /* the execution context goes away mid-call; that is the reload */
  }
  await sleep(700);
  const tab = await waitForSpot(ev, FIND_MEDIA_TAB, 20000);
  if (!tab) {
    problems.push(`${label}: the page never came back after the reload, so nothing after this point was measured`);
    return null;
  }
  console.log(`  ${label}: the page reloaded (Media tab at ${tab.x},${tab.y})`);
  await armInstrumentation(ev);
  return tab;
}

async function run(ev, send, call, problems, watch) {
  const findings = [];

  // ---- A. the runtime rule, on an element built by hand ----
  const srv = await startFixtureServer();
  try {
    console.log(`\n=== A. what this runtime decides about autoplay (fixture: ${srv.note}) ===`);
    await ev(PAGE_ARM_CLICK);
    for (const c of CASES) {
      await ev(PAGE_RESET);
      const clicksBefore = await ev('window.__clicks');
      if (c.click) {
        const size = await ev('({ w: innerWidth, h: innerHeight })');
        for (const type of ['mousePressed', 'mouseReleased']) {
          await send('Input.dispatchMouseEvent', {
            type, x: Math.round(size.w / 2), y: Math.round(size.h / 2), button: 'left', clickCount: 1,
          });
        }
        await sleep(150);
      }
      const r = await ev(PAGE_CASE(srv.url, c, LATE_MUTE_MS));
      if (c.click) {
        const landed = (await ev('window.__clicks')) > clicksBefore;
        console.log(`  the dispatched click reached the page: ${landed}`);
        if (!landed) problems.push(`${c.name}: the dispatched click never reached the page, so this case has no gesture to speak of`);
      }
      const did = judgeCase(c, r, problems);
      console.log(`\n--- A/${c.name}: ${c.note}`);
      console.log(`  ${JSON.stringify(r)}`);
      console.log(`  measured: ${did ? 'STARTED' : 'did not start'}; the fixture server served ${srv.hits()} request(s) so far`);
      findings.push({ where: `A/${c.name}`, started: did, muted: r.muted });
    }
    const by = Object.fromEntries(findings.map((f) => [f.where, f]));
    console.log('\n  what section A answers:');
    console.log(
      `    the card's premise, that an unmuted autoplay clip does not start on its own: ` +
        (by['A/markup-today'].started ? 'this run does not support it, the clip started' : 'this run supports it, the clip did not start'),
    );
    console.log(`    a muted clip starts on its own: ${by['A/muted-before-attach'].started ? 'yes, measured' : 'no, measured'}`);
    console.log(`    the switch moved while a clip was open: ${by['A/muted-while-open'].started ? 'started' : 'did not start'}`);
    console.log(
      `    play() with no gesture: ${by['A/play-without-a-gesture'].started ? 'started' : 'did not start'}; ` +
        `after a trusted click: ${by['A/play-after-a-click'].started ? 'started' : 'did not start'}`,
    );
  } finally {
    srv.close();
  }

  // ---- B. the shipping path: a vault, a stored clip, the real UI ----
  console.log('\n=== B. the viewer the app itself opens (real clicks, the element it builds) ===');
  fs.mkdirSync(VAULT_DIR(), { recursive: true });
  const clip = path.join(SCRATCH, 'probe-clip.mp4');
  const bytes = mp4Bytes(30);
  fs.writeFileSync(clip, bytes);
  const tree = mp4Tree(bytes, 30);
  if (tree.length) throw new Error(`the clip fixture is broken before it reaches the app: ${tree.join('; ')}`);
  console.log(`  fixture: 30 s PCM audio in an MP4, ${bytes.length} B, tree walks clean`);

  const made = await call('create_vault', { dir: VAULT_DIR(), passphrase: VAULT_PASS });
  if (!made.ok && !/exist|already/i.test(made.error || '')) {
    problems.push(`create_vault refused: ${made.error}`);
  }
  let unlocked = false;
  let lastErr = '';
  for (let i = 0; i < 20 && !unlocked; i += 1) {
    const u = await call('unlock', { passphrase: VAULT_PASS });
    if (!u.ok) lastErr = u.error;
    const st = await call('app_status', {});
    unlocked = !!(st.ok && st.value.unlocked);
    if (!unlocked) await sleep(300);
  }
  if (!unlocked) {
    problems.push(`the scratch vault never unlocked (${lastErr}), so section B measured nothing`);
    return findings;
  }
  const mine = await readIdentity(call, SCRATCH, PROBE_ID);
  if (!mine.ok) {
    const e = new Error(`refusing to drive this page: ${mine.why}`);
    e.code = 'EFOREIGN';
    throw e;
  }
  console.log(`  the page is this probe's own: ${mine.why}`);

  const clipped = await call('clip_url', { url: 'file:///' + clip.replace(/\\/g, '/') });
  if (!clipped.ok) {
    problems.push(`the local clip was not clipped: ${clipped.error}`);
    return findings;
  }
  const itemId = clipped.value.itemId;
  const stored = await call('store_video', { itemId });
  if (!stored.ok) problems.push(`the clip was not stored in the vault: ${stored.error}`);
  const frames = await call('media_for_item', { itemId });
  const row = frames.ok ? frames.value.find((f) => f.kind === 'video') : null;
  if (!row) {
    problems.push(`the stored item has no video row: ${JSON.stringify(frames)}`);
    return findings;
  }
  const frame = await call('media_frame_bytes', { id: row.id });
  if (!frame.ok) problems.push(`media_frame_bytes refused the stored row: ${frame.error}`);
  else if (!frame.value.play) problems.push('the stored row answered no play url while the vault is open');
  else console.log(`  stored row: mime ${frame.value.mime}, play url on host ${new URL(frame.value.play).host}`);

  // The vault was written through the command bridge, so the grid is asked to show what is in it.
  if (!(await reloadPage(ev, send, problems, 'after storing the clip'))) return findings;
  const stillOpen = await call('app_status', {});
  if (!(stillOpen.ok && stillOpen.value.unlocked)) {
    const re = await call('unlock', { passphrase: VAULT_PASS });
    if (!re.ok) {
      problems.push(`the reloaded page would not unlock the scratch vault: ${re.error}`);
      return findings;
    }
  }
  const identity = await readIdentity(call, SCRATCH, PROBE_ID);
  if (!identity.ok) {
    const e = new Error(`refusing to drive this page after the reload: ${identity.why}`);
    e.code = 'EFOREIGN';
    throw e;
  }
  const mediaTab = await clickAt(send, ev, FIND_MEDIA_TAB, 'the Media tab', problems);
  if (!mediaTab) return findings;
  const tileSeen = await waitForSpot(ev, FIND_FIRST_TILE, 4000);
  if (!tileSeen) {
    problems.push('the grid never showed a card, so the stored item was never opened');
    return findings;
  }
  console.log(`  the grid shows a card: ${JSON.stringify(tileSeen.text)}`);

  // 1. the vault as it was never touched: the defaults the markup used to hardcode.
  const defaults = await call('get_playback_settings', {});
  console.log(`  the vault's own record before anyone clicked: ${JSON.stringify(defaults.value || defaults.error)}`);
  const d = await openViewerAndRead(ev, send, problems, 'B/defaults (loop on, controls on, mute off)');
  if (d) {
    if (d.read.muted !== false) problems.push('B/defaults: the element was muted while the vault says mute is off');
    if (d.read.loop !== true) problems.push('B/defaults: the element did not loop while the vault says loop is on');
    if (d.read.controls !== true) problems.push('B/defaults: the element showed no controls while the vault says show them');
    findings.push({ where: 'B/defaults', started: d.started, muted: false });
  }
  await closeViewerWithEscape(ev, send, problems, 'B/defaults');
  const watchWorks = !!(watch && watch.grew);
  if (watchWorks) {
    // Printed before any click is blamed for a missing call: the page's own calls so far. An empty list
    // here means the wrapper is not seeing the app at all, and then nothing below it could be read as a
    // finding about the app.
    console.log(`  what the app itself asked the backend on this page: ${JSON.stringify(await ev(PAGE_APP_INVOKE_SUMMARY))}`);
  } else {
    console.log(
      '  what the app itself asked the backend on this page: not watchable — the page\'s invoke bridge is one the page will not let anyone replace ' +
        '(measured in the instrument line above), so this run reads the vault itself instead of the call list',
    );
  }

  // 2. the switch through the panel: a real click on the checkbox the card asks for.
  const clicked = await setSwitchThroughPanel(ev, send, problems, 'B/mute-on');
  const afterClick = await waitForVault(call, (v) => !!(v && v.muted), 2500);
  console.log(
    `  the vault after the click: ${JSON.stringify(afterClick.value || afterClick.error)} ` +
      `(${afterClick.polls} read(s) over ${afterClick.ms} ms)`,
  );
  let wantMuted = !!(afterClick.ok && afterClick.value.muted);
  if (clicked && clicked.changed && !wantMuted) {
    // The box moved and the vault did not. Several different things can do that, so the run prints what
    // it actually saw — which control, whether the page saw a change event, and whether the app asked
    // the backend for the write — instead of naming a cause it did not measure.
    console.log(`  B/mute-on: what was clicked: ${JSON.stringify(await ev(PAGE_MUTE_LABEL_INFO))}`);
    console.log(`  B/mute-on: what that element carries: ${JSON.stringify(await ev(PAGE_MUTE_HANDLER_SLOTS()))}`);
    console.log(`  B/mute-on: listeners on the document: ${JSON.stringify(await listenersOn(send, 'document', 'document'))}`);
    console.log(`  B/mute-on: listeners on that control: ${JSON.stringify(await listenersOn(send, `(${FIND_MUTE_INPUT})`, 'input'))}`);
    if (watchWorks) {
      console.log(
        `  B/mute-on: the app's own set_playback_settings calls since the click: ${JSON.stringify(
          await ev(PAGE_INVOKES_SINCE(clicked.marks.invokes, 'set_playback_settings')),
        )}`,
      );
      // Everything the app asked for since the click, not just the one command: a wrapper blind to the
      // app's calls would print an empty list for a working app, and that would be a false finding.
      console.log(`  B/mute-on: every app-side call since the click: ${JSON.stringify(await ev(PAGE_INVOKES_SINCE(clicked.marks.invokes, '')))}`);
      console.log(
        `  B/mute-on: the wrapper sees calls on this page (${JSON.stringify(watch.recs)}), and has recorded ${await ev(PAGE_APP_INVOKE_COUNT)} app-side call(s) since it went on — so the empty list above is the app not asking`,
      );
    }
    console.log(`  B/mute-on: page errors since the click: ${JSON.stringify(await ev(PAGE_ERRORS_SINCE(clicked.marks.errors)))}`);
    console.log(
      `  B/mute-on: events the page's own watchers saw since the click: ${JSON.stringify(await ev(PAGE_EVENTS_SINCE(clicked.marks.events)))}`,
    );
    if (watchWorks) {
      problems.push(
        `B/mute-on: a real mouse click moved the checkbox (${clicked.where}) and the vault still answered muted=false over ${afterClick.polls} reads in ${afterClick.ms} ms, with no command of any kind asked of the backend since the click`,
      );
    } else {
      problems.push(
        `B/mute-on: a real mouse click moved the checkbox (${clicked.where}) and the vault still answered muted=false over ${afterClick.polls} reads in ${afterClick.ms} ms`,
      );
      gaps.push(
        'B/mute-on: whether the app asked the backend for the write is not measurable on this runtime — the page\'s invoke bridge property is not writable and not configurable (the instrument line measured it), so no wrapper can sit on the call path. The vault is the only ground truth this run has',
      );
    }
    // Three ways of getting an event to the same control without a mouse, each its own case: they
    // separate "the handler does not write" from "the mouse click did not reach the handler", which the
    // line above cannot tell apart on its own. None of them is a person's click and none is reported as
    // one. Each reads the vault before and after, since what tells the handler from the box is that the
    // vault moved.
    const routes = [
      ['dispatched-click', 'el.click() — the page fires the click itself', () => ev(PAGE_DISPATCH_MUTE_CLICK())],
      ['dispatched-change', "a change event dispatched on the box, bubbles: true", () => ev(PAGE_DISPATCH_MUTE_CHANGE())],
      ['handler-direct', 'the handler the runtime put on the box, called directly', () => ev(PAGE_CALL_MUTE_HANDLER())],
    ];
    const movedWays = [];
    for (const [name, says, act] of routes) {
      const pre = await call('get_playback_settings', {});
      const was = JSON.stringify(pre.ok ? pre.value : null);
      const res = await act();
      const post = await waitForVault(call, (v) => JSON.stringify(v) !== was, 1500);
      const moved = !!(pre.ok && post.ok) && JSON.stringify(post.value) !== was;
      console.log(
        `  B/mute-on/${name} (${says}): ${JSON.stringify(res)}, the vault ${JSON.stringify(pre.value || pre.error)} -> ${JSON.stringify(post.value || post.error)} ` +
          `(${post.polls} read(s) over ${post.ms} ms)${moved ? ' — the write path ran' : ''}`,
      );
      if (moved) movedWays.push(name);
    }
    if (movedWays.length) {
      console.log(
        `  B/mute-on/${movedWays.join(', ')}: measured that these routes reach the vault, so the handler and the backend both answer; what they do not measure is why the mouse click did not`,
      );
    } else {
      problems.push('B/mute-on/dispatched: no route to the same control reached the vault at all, so the panel row never writes');
    }
  }

  // The element under mute, read on a page that got its record from the vault. The vault is set through
  // the command the panel calls and the page is reloaded, so what the viewer answers afterwards was
  // loaded rather than clicked — and the record on screen cannot be an older value left in memory by an
  // earlier case, which is what made the last run read `muted=false` against a vault that said true.
  const muteOn = await call('set_playback_settings', { loopVideo: true, showControls: true, muted: true });
  if (!muteOn.ok) {
    problems.push(`B/muted: set_playback_settings refused when this run asked the vault for a silent clip: ${muteOn.error}`);
    gaps.push('B/muted: not measured — the vault would not hold a silent clip, so the element was never read under mute');
  } else if (await reloadPage(ev, send, problems, 'after setting mute for the element check')) {
    const openNow = await call('app_status', {});
    if (!(openNow.ok && openNow.value.unlocked)) {
      const re = await call('unlock', { passphrase: VAULT_PASS });
      if (!re.ok) problems.push(`B/muted: the reloaded page would not unlock the scratch vault: ${re.error}`);
    }
    const mine = await readIdentity(call, SCRATCH, PROBE_ID);
    if (!mine.ok) {
      const e = new Error(`refusing to drive this page after the mute reload: ${mine.why}`);
      e.code = 'EFOREIGN';
      throw e;
    }
    const held = await waitForVault(call, (v) => !!(v && v.muted), 1500);
    console.log(`  the vault on the reloaded page: ${JSON.stringify(held.value || held.error)} (${held.polls} read(s) over ${held.ms} ms)`);
    if (!(held.ok && held.value.muted === true)) {
      problems.push(`B/muted: mute was written before the reload and the vault answers ${JSON.stringify(held.value || held.error)} after it`);
    }
    if (await clickAt(send, ev, FIND_MEDIA_TAB, 'the Media tab for the mute check', problems)) {
      const m = await openViewerAndRead(ev, send, problems, 'B/muted (mute in the vault, the record loaded fresh by a reload)');
      if (m) {
        if (m.read.muted !== true) {
          problems.push(`B/muted: the vault holds mute on (${JSON.stringify(held.value)}) and the element the app built says muted=${JSON.stringify(m.read.muted)} — the setting does not reach the markup`);
        }
        findings.push({ where: 'B/muted', started: m.started, muted: m.read.muted });
        if (m.read.muted === true && !m.started) {
          problems.push('B/muted: a muted clip in the viewer the app itself opens did not start, so the mute switch buys nothing');
        }
      }
      await closeViewerWithEscape(ev, send, problems, 'B/muted');
    }
  } else {
    gaps.push('B/muted: not measured — the page did not come back after the reload, so the element was never opened under mute');
  }

  // 3. the two switches that change what is on screen, read where they land. They are written by the
  //    command the panel calls, which is the half a click on the mute box already proved reaches the
  //    vault; reading the element is the half that says it reaches the markup.
  const controlsOff = await call('set_playback_settings', { loopVideo: true, showControls: false, muted: true });
  if (!controlsOff.ok) {
    problems.push(`B/controls-off: set_playback_settings refused: ${controlsOff.error}`);
  } else {
    await clickAt(send, ev, FIND_MEDIA_TAB, 'the Media tab for the controls check', problems);
    const c = await openViewerAndRead(ev, send, problems, 'B/controls-off (written by the command the panel calls)');
    if (c && c.read.controls !== false) {
      problems.push('B/controls-off: the vault says show no controls and the element still shows them');
    }
    await closeViewerWithEscape(ev, send, problems, 'B/controls-off');
  }
  const loopOff = await call('set_playback_settings', { loopVideo: false, showControls: true, muted: true });
  if (!loopOff.ok) {
    problems.push(`B/loop-off: set_playback_settings refused: ${loopOff.error}`);
  } else {
    await clickAt(send, ev, FIND_MEDIA_TAB, 'the Media tab for the loop check', problems);
    const l = await openViewerAndRead(ev, send, problems, 'B/loop-off (written by the command the panel calls)');
    if (l && l.read.loop !== false) {
      problems.push('B/loop-off: the vault says do not loop and the element still loops');
    }
    await closeViewerWithEscape(ev, send, problems, 'B/loop-off');
  }

  // 4. kept between runs: the card's promise, measured by locking and unlocking, which is the route
  // that drops the in-memory record and reads the vault again.
  await call('set_playback_settings', { loopVideo: false, showControls: true, muted: true });
  const lock = await call('lock', {});
  if (!lock.ok) problems.push(`B/kept: lock refused: ${lock.error}`);
  const reUnlock = await call('unlock', { passphrase: VAULT_PASS });
  if (!reUnlock.ok) problems.push(`B/kept: unlock refused: ${reUnlock.error}`);
  const kept = await call('get_playback_settings', {});
  console.log(`  after Lock and Unlock the vault answers: ${JSON.stringify(kept.value || kept.error)}`);
  if (kept.ok) {
    if (kept.value.muted !== true) problems.push('B/kept: mute did not survive Lock and Unlock');
    if (kept.value.loopVideo !== false) problems.push('B/kept: loop off did not survive Lock and Unlock');
    if (kept.value.showControls !== true) problems.push('B/kept: controls on did not survive Lock and Unlock');
  }
  // A fresh page, not this one: the card's promise is that the answers come out of the vault, and a
  // page that has been open since before the lock already holds a player record. Reloading is also the
  // only way the Media tab comes back on its own after Unlock.
  if (await reloadPage(ev, send, problems, 'after Lock and Unlock')) {
    const stillMine = await readIdentity(call, SCRATCH, PROBE_ID);
    if (!stillMine.ok) {
      const e = new Error(`refusing to drive this page after the Unlock reload: ${stillMine.why}`);
      e.code = 'EFOREIGN';
      throw e;
    }
    const k = await clickAt(send, ev, FIND_MEDIA_TAB, 'the Media tab on the page after Unlock', problems)
      ? await openViewerAndRead(ev, send, problems, 'B/kept (after Lock and Unlock)')
      : null;
    if (k) {
      if (k.read.muted !== true) problems.push('B/kept: the viewer opened a clip with muted=false after Unlock');
      if (k.read.loop !== false) problems.push('B/kept: the viewer opened a clip that loops after the vault said it should not');
    }
  } else {
    gaps.push('B/kept: not measured in the viewer — the page did not come back after Unlock, so the element was never opened again. The vault answer above is still measured');
  }

  // 5. what the card also names: an animated item. It renders through an <img>, where mute and
  //    controls mean nothing, so this records that the case was looked at rather than left out.
  const anim = await ev(`(() => ({ imgCount: document.querySelectorAll('img').length }))()`);
  console.log(`  animation note: the app draws animated items with an <img> (${anim.imgCount} on the page now), where mute and controls have no meaning — not measured as a video case, and not claimed as one`);

  return findings;
}

// ---------- the fixture server (section A): the same transport the app's stream uses ----------
function startFixtureServer() {
  const http = require('http');
  const net = require('net');
  const buf = wavBytes(30);
  return new Promise((resolve, reject) => {
    const p = net.createServer();
    p.listen(0, '127.0.0.1', () => {
      const port = p.address().port;
      p.close(() => {
        let hits = 0;
        const srv = http.createServer((req, res) => {
          hits += 1;
          res.writeHead(200, { 'Content-Type': 'audio/wav', 'Content-Length': String(buf.length) });
          res.end(buf);
        });
        srv.on('error', reject);
        srv.listen(port, '127.0.0.1', () =>
          resolve({
            url: `http://127.0.0.1:${port}/probe-tone.wav`,
            note: `30 s PCM16 mono WAV, ${buf.length} B, loopback http`,
            hits: () => hits,
            close: () => srv.close(),
          }),
        );
      });
    });
  });
}

// ---------- the process plumbing ----------
function freePort() {
  const net = require('net');
  return new Promise((resolve, reject) => {
    const p = net.createServer();
    p.once('error', reject);
    p.listen(0, '127.0.0.1', () => {
      const port = p.address().port;
      p.close(() => resolve(port));
    });
  });
}

function goonflowInstances() {
  try {
    const out = execSync(
      'powershell -NoProfile -Command "Get-Process GoonFlow -ErrorAction SilentlyContinue | ForEach-Object { $p = $null; try { $p = [string]$_.Path } catch { $p = \'\' }; \'\' + $_.Id + \',\' + $p }"',
      { encoding: 'utf8' },
    );
    return String(out)
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean)
      .map((l) => {
        const i = l.indexOf(',');
        return { pid: Number(l.slice(0, i)), path: l.slice(i + 1) };
      });
  } catch {
    return null;
  }
}

/** The one instance this probe may fight with: a GoonFlow running out of its own scratch folder,
 *  left behind by an earlier teardown. Anything else on the box is not this probe's to close, and an
 *  unreadable path is not one either. */
function staleOwnInstance(procs, scratch) {
  const mine = path.resolve(scratch).toLowerCase() + path.sep;
  return (procs || []).filter((p) => p.path && path.resolve(p.path).toLowerCase().startsWith(mine));
}

/** The self-check: this probe's own rules against canned answers, with no window involved. It fails
 *  if the identity rule ever accepts a page that is not this probe's own — the one thing running
 *  beside an operator's window would cost. */
function selfCheck() {
  const scratch = SCRATCH;
  const ours = { unlocked: true, appData: { path: path.join(scratch, 'app-data') } };
  const release = { unlocked: true, appData: { path: 'C:\\Source\\TheGoonFlow\\target\\release\\app-data' } };
  const ID = 'dev.goonflow.probe';
  const cases = [
    { name: 'ours, no identifier asked', want: true, status: ours },
    { name: 'ours, identifier asked and answered', want: true, status: ours, wantId: ID, gotId: ID },
    { name: 'ours, identifier asked and not answered', want: false, status: ours, wantId: ID, gotId: null },
    { name: 'ours, identifier asked and answered with the shipped one', want: false, status: ours, wantId: ID, gotId: 'dev.goonflow.desktop' },
    { name: 'the release build beside it, nothing asked', want: false, status: release },
    { name: 'the release build beside it, identifier answered as ours', want: false, status: release, wantId: ID, gotId: ID },
    { name: 'no data folder named', want: false, status: { unlocked: true, appData: {} } },
    { name: 'app_status answered nothing', want: false, status: null },
  ];
  let bad = 0;
  for (const c of cases) {
    const got = pageIsMine(c.status, scratch, c.wantId, c.gotId);
    const ok = got.ok === c.want;
    if (!ok) bad += 1;
    console.log(`${ok ? 'ok  ' : 'BROKEN'} identity/${c.name}: accepted=${got.ok} wanted=${c.want} (${got.why})`);
  }

  // The other half, asked only where a setting is about to be written: is a vault open on the page?
  const vaultCases = [
    { name: 'our page with a vault open', want: true, status: ours },
    { name: 'our page, still locked', want: false, status: { unlocked: false, appData: { path: path.join(scratch, 'app-data') } } },
    { name: 'no status at all', want: false, status: null },
  ];
  for (const c of vaultCases) {
    const got = pageHasVault(c.status) === c.want;
    if (!got) bad += 1;
    console.log(`${got ? 'ok  ' : 'BROKEN'} vault/${c.name}: unlocked=${pageHasVault(c.status)} wanted=${c.want}`);
  }

  // The play-url rule, held against canned urls. The first case is the shape the app really makes
  // (`vault_url`, media_serve.rs:294-295): an earlier version of this file called that a leak, so it
  // gets a case of its own now, and the rule fails the check if it ever starts flagging the route.
  const KEY = '74d3bcdacfb0d2e27df49fa6f9d316cb';
  const leakCases = [
    { name: "the app's own vault route", want: false, url: `http://127.0.0.1:62977/${KEY}/vault/1` },
    { name: "the app's own disk route", want: false, url: `http://127.0.0.1:62977/${KEY}/disk/abc123` },
    { name: 'the app origin, nothing else in it', want: false, url: 'https://tauri.localhost/index.html' },
    { name: 'a traversal in the route', want: true, url: `http://127.0.0.1:62977/${KEY}/vault/1/../2` },
    { name: 'a file url instead of the stream', want: true, url: `file:///${SCRATCH.replace(/\\/g, '/')}/probe-clip.mp4` },
    { name: 'a windows path in the route', want: true, url: `http://127.0.0.1:62977/${KEY}/vault/C:\\Users\\Admin\\x.mp4` },
    { name: 'the fixture named in the route', want: true, url: `http://127.0.0.1:62977/${KEY}/vault/probe-clip` },
    { name: 'the fixture named in a query', want: true, url: `http://127.0.0.1:62977/${KEY}/vault/1?src=http://example.test/probe-clip.mp4` },
  ];
  for (const c of leakCases) {
    const got = playUrlLeaks(c.url) === c.want;
    if (!got) bad += 1;
    console.log(`${got ? 'ok  ' : 'BROKEN'} leak/${c.name}: named=${playUrlLeaks(c.url)} wanted=${c.want} (${c.url})`);
  }

  const stale = [
    { name: 'nothing else running', want: 0, procs: [] },
    { name: 'the release build beside it', want: 0, procs: [{ pid: 1, path: 'C:\\Source\\TheGoonFlow\\target\\release\\GoonFlow.exe' }] },
    { name: 'a path it cannot read', want: 0, procs: [{ pid: 2, path: '' }] },
    { name: 'one left in its own folder', want: 1, procs: [{ pid: 3, path: path.join(scratch, 'GoonFlow.exe') }] },
  ];
  for (const c of stale) {
    const got = staleOwnInstance(c.procs, scratch).length;
    const ok = got === c.want;
    if (!ok) bad += 1;
    console.log(`${ok ? 'ok  ' : 'BROKEN'} stale/${c.name}: refuses=${got} wanted=${c.want}`);
  }

  const others = (() => {
    try {
      return { rows: foreignInstances(scratch), threw: false };
    } catch (e) {
      return { rows: [], threw: true, code: e.code };
    }
  })();
  if (others.threw) {
    const ok = others.code === 'EFOREIGN';
    if (!ok) bad += 1;
    console.log(`${ok ? 'ok  ' : 'BROKEN'} guard/the process list could not be read, and that came back as EFOREIGN (code ${others.code})`);
  } else {
    console.log(
      `     guard/an unreadable process list: not forced here — the query ran and answered ${others.rows.length} ` +
        `foreign instance(s). tools/probe-guard-check.js forces all four answers of that rule with a stubbed query`,
    );
  }
  const helperOk = couldNotRead('x') instanceof Error && couldNotRead('x').code === 'EFOREIGN';
  if (!helperOk) bad += 1;
  console.log(`${helperOk ? 'ok  ' : 'BROKEN'} guard/the refusal is an error the caller can map to not-measured`);
  return bad;
}

async function main() {
  if (process.argv.includes('--self-check')) {
    const bad = selfCheck();
    console.log(`VERDICT: ${bad ? `${bad} identity/guard case(s) wrong` : 'measured, the identity rule and the guard both answer as asked'}`);
    return bad ? 1 : 0;
  }
  if (!fs.existsSync(EXE)) {
    throw new Error(`no exe at ${EXE} (run: cargo build -p goonflow-desktop, or set GOON_PROBE_EXE)`);
  }

  if (PROBE_ID) {
    // Started beside an instance that is not ours. The single-instance mutex is named from
    // `config().identifier`, so an exe built with `PROBE_ID` owns a different mutex and nobody else
    // answers its launch; if that is not true of this exe, no page of ours appears on the devtools
    // port and the run stops as its own failure (exit 3). The identity rule is tightened to match —
    // the page must name this identifier and a data folder inside the scratch folder — so the guard
    // is not simply dropped, it is replaced by a check on the page itself.
    console.log(
      `running beside other instances: the exe is expected to carry the app identifier ${PROBE_ID}, ` +
        `so the instance already on the box cannot answer this launch. The page has to prove it: ` +
        `plugin:app|identifier must answer ${PROBE_ID} and app_status must name a data folder inside ${SCRATCH}`,
    );
    const others = foreignInstances(SCRATCH);
    console.log(`other GoonFlow instances on this box (not touched by this run): ${others.length ? others.join(' | ') : 'none'}`);
  } else {
    // Refuse while any GoonFlow the probe did not start is on the box: with the shipped identifier,
    // a launch from anywhere is answered by the instance already running (its mutex is named from
    // `config().identifier`), so the new process exits 0 without building a webview and the page on
    // the devtools port would not be this probe's. A list this probe cannot read is refused the same
    // way. `--probe-identifier` is the way to run on a box that is not clear.
    console.log(
      'a second launch here would be answered by the instance already running, not by this probe (single-instance plugin), so no page of ours would ever appear',
    );
    assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  }
  const staleHere = staleOwnInstance(goonflowInstances(), SCRATCH);
  if (staleHere.length) {
    const e = new Error(`a GoonFlow from this probe's own folder is already running (pid ${staleHere.map((p) => p.pid).join(', ')}); its teardown did not finish, so this run would fight it for the scratch folder`);
    e.code = 'EFOREIGN';
    throw e;
  }

  fs.rmSync(SCRATCH, { recursive: true, force: true });
  fs.mkdirSync(SCRATCH, { recursive: true });
  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);
  console.log(`exe: ${EXE} -> ${copy} (its own app-data lands inside ${SCRATCH})`);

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
  try {
    let target = null;
    let seen = [];
    // A WebView2 that is still navigating shows up as a page titled `about:blank`, and evaluating on
    // it dies with "Execution context was destroyed" the moment the app's own document arrives. So the
    // run waits for the page that is actually this app, and only falls back to whatever else is on the
    // port after a while — printing what it settled for.
    for (let i = 0; i < 60; i += 1) {
      try {
        const r = await fetch(`http://127.0.0.1:${dbg}/json/list`);
        seen = (await r.json()).filter((x) => x.type === 'page' && x.webSocketDebuggerUrl);
        const app = seen.find((x) => /tauri\.localhost/.test(x.url || '') && !/about:blank/.test(x.title || ''));
        if (app) {
          target = app;
          break;
        }
        if (!target && seen.length && i > 20) target = seen[0];
      } catch {
        /* not up yet */
      }
      if (!target) await sleep(500);
    }
    if (!target) throw new Error(`devtools port ${dbg} never reported a page`);
    console.log(
      `page: ${target.url}  title ${JSON.stringify(target.title)}  (devtools :${dbg}, pid ${proc.pid}; ` +
        `${seen.length} page(s) on the port: ${seen.map((x) => JSON.stringify(x.title || x.url)).join(', ')})`,
    );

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
    const call = async (cmd, args) => {
      const r = await send('Runtime.evaluate', { expression: PAGE_CALL(cmd, args), awaitPromise: true, returnByValue: true });
      if (r.exceptionDetails) throw new Error('the invoke call threw: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
      return r.result.value;
    };

    // Put the instruments in place before the app's own scripts run on any later document, so an empty
    // app-side list is an answer and not an artefact of installing the wrapper after the calls.
    const injected = await instrumentEveryDocument(send);
    console.log(
      `  instruments go in at the start of every later page: ${injected.ok ? `yes (${injected.why})` : `no — ${injected.why}, so they only cover the page already open`}`,
    );

    // Nothing is measured until the page is this app's own document, and it has to say so: the data
    // folder it uses, and — when this run was started beside other instances — the app identifier it
    // was built with. A WebView2 that is still navigating answers nothing useful, so this waits rather
    // than assuming the first answer is the right one.
    let ready = null;
    let lastReady = null;
    for (let i = 0; i < 75 && !ready; i += 1) {
      try {
        const a = await ev('({ ready: document.readyState, invoke: !!window.__TAURI_INTERNALS__, url: location.href, title: document.title })');
        lastReady = a;
        if (a && a.ready === 'complete' && a.invoke) ready = a;
      } catch {
        /* the context is still arriving; that is the wait */
      }
      if (!ready) await sleep(400);
    }
    if (!ready) {
      throw new Error(`the page never became this app: last answer was ${JSON.stringify(lastReady)}`);
    }
    console.log(`  the page is up: ${ready.url} title ${JSON.stringify(ready.title)}`);
  const armed = await armInstrumentation(ev);
  console.log(`  the page's own invoke calls are now watched: ${armed.wrapped ? 'yes' : 'no — the page held no invoke bridge, so a UI action cannot be told from a probe call'}`);
    const early = await readIdentity(call, SCRATCH, PROBE_ID);
    if (!early.ok) {
      const e = new Error(`refusing to measure this page: ${early.why}`);
      e.code = 'EFOREIGN';
      throw e;
    }
    console.log(`  the page is this probe's own: ${early.why}${early.unlocked ? ' (a vault is already open)' : ''}`);

    const problems = [];
    // Whether the page-side wrapper can see a call at all, measured before anything below it reads an
    // empty list of app calls as an answer.
    const watch = await instrumentSelfTest(ev, call, 'instrument');
    const doc = await listenersOn(send, 'document', 'document');
    console.log(`  ${JSON.stringify(doc)}`);
    const findings = await run(ev, send, call, problems, watch);

    const by = Object.fromEntries(findings.map((f) => [f.where, f]));
    console.log('\n=== what this run answers ===');
    for (const f of findings) console.log(`  ${f.where}: ${f.started ? 'STARTED' : 'did not start'} (muted=${f.muted})`);
    if (by['B/defaults'] && by['B/muted']) {
      console.log(
        `  in the app's own viewer, mute on vs mute off: ${by['B/defaults'].started ? 'defaults started' : 'defaults did not start'}, ` +
          `${by['B/muted'].started ? 'muted started' : 'muted did not start'}`,
      );
    }
    console.log('  not measured here: a real H.264 clip (the fixture is PCM audio in an MP4), the click a real person makes on a real card, and what a headless or locked-screen session does — the page was checked for visibility, not for what a person saw.');
    console.log(
      '  in the app\'s own viewer, a switch moved while the clip is open: not measured, and not reachable by this route — the Settings panel is not on screen while the viewer is up, and the record is a module-level $state nothing outside the bundle can write. ' +
        'The hand-built element answers the mid-flight question (A/muted-while-open); the app\'s own element answers what a clip opened after the switch moved does (B/controls-off, B/loop-off)',
    );
    if (problems.length) {
      console.log(`\nPROBLEMS: ${problems.join(' | ')}`);
      failures += 1;
    } else {
      console.log('\nno problems: every case decoded, every element was watched, every switch reached the element the app built');
    }
    if (gaps.length) {
      // Printed apart from the problems on purpose. A gap is this run not getting to ask; a problem is
      // the app answering wrong. Neither is green, and conflating them would hide which half is open.
      console.log(`\nNOT MEASURED IN THIS RUN: ${gaps.length} case(s) — ${gaps.join(' | ')}`);
      failures += 1;
    }
  } finally {
    if (ws) ws.close();
    try {
      execSync(`taskkill /T /F /PID ${proc.pid}`, { stdio: 'ignore' });
    } catch {
      /* already gone. This probe stops only the process it started. */
    }
    try {
      fs.closeSync(errFd);
    } catch {
      /* already closed */
    }
    await sleep(900);
    const left = staleOwnInstance(goonflowInstances(), SCRATCH);
    console.log(`instances left from this probe's folder: ${left.length ? left.map((p) => p.pid).join(', ') : 'none'}`);
    if (left.length) failures += 1;
    const err = fs.existsSync(ERRLOG()) ? fs.readFileSync(ERRLOG(), 'utf8') : '';
    // The standing noise of every scratch-vault run, dropped before matching /error/ so it
    // cannot bury anything real. The rule is not written here: it lives in test-noise.txt and
    // this file reads it, so the test harness and the probe cannot drift to two answers.
    const realErr = noiseStrip(err);
    if (/panicked|error/i.test(realErr)) console.log(`app-stderr.log says: ${realErr.slice(0, 400)}`);
    if (!process.argv.includes('--keep')) {
      try {
        fs.rmSync(SCRATCH, { recursive: true, force: true });
        console.log(`probe scratch ${SCRATCH} removed`);
      } catch (e) {
        console.log(`probe scratch ${SCRATCH} left behind: ${e.message}`);
        failures += 1;
      }
    }
  }
  return failures;
}

main()
  .then((f) => {
    console.log(
      `\nVERDICT: ${
        f
          ? `${f} thing(s) this run could not call good — PROBLEMS means the app answered wrong, NOT MEASURED means this run did not get to ask${gaps.length ? ` (${gaps.length} case(s) in the second kind)` : ''}`
          : 'measured, no problems, nothing left unasked'
      }`,
    );
    process.exitCode = f ? 1 : 0;
  })
  .catch((e) => {
    if (e && e.code === 'EFOREIGN') {
      console.log(`not measured: ${e.message}`);
      process.exitCode = EXIT_NOT_MEASURED;
      return;
    }
    console.log(`probe error: ${e && e.message ? e.message : e}`);
    process.exitCode = 3;
  });
