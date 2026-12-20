// #66, measured: one-click pairing between the desktop app and the browser extension.
//
// The card asks whether a person can pair the extension **without typing a port and a token**, and
// whether that still works after the app restarts. Both are questions about the shipping runtime:
// the offer only exists inside a running app, the page is only served by that app, and the thing
// that answers the page is an extension in a real browser. Nothing here can be answered from a unit
// test, and the unit tests that do exist (single-use, expiry, the page's bytes, the protected
// report) were written first and pass — this probe is about the parts that need a process and a
// browser.
//
// How: the real release exe, copied into this probe's own scratch folder, run with a devtools port,
// over a throwaway vault this probe creates. The app's own `pair_browser` command is called from
// inside a page the way the UI calls it, and the minted address is then loaded twice over: once by
// this probe as an ordinary HTTP client (what the page *says*), and once by a headless Chromium
// started with the repo's unpacked `extensions/goonflow-clip` (what the *extension* does). The
// verdict is read out of the app itself: `app_status.companion.paired`.
//
// What this run does to the machine, and why: every press of the pairing button asks Windows to
// open the offer page in the **system's default browser**, and that is the feature being measured —
// so this run leaves a few pairing tabs in that browser, each one dead after a minute, and it
// cannot read anything back from them (the probe has no handle on that browser). The tabs it can
// see and stop are its own: the headless Chromium it starts under its own profile folder in
// %TEMP%, and the app process it spawned, both stopped by pid. `tools/probe-guard.js` is asked
// before anything starts and this **refuses** if a GoonFlow lives outside the scratch folder. The
// token is never printed: only its length, and whether it appears where it must not.
//
//   node tools/pairing-probe.js                    # everything
//   node tools/pairing-probe.js --keep             # leave this run's %TEMP% folder alone
//   node tools/pairing-probe.js --kill-foreign
//   GOON_PROBE_RUN=<name>                          # reuse one kept folder instead of a fresh name
//   GOON_PROBE_EXE=<exe> GOON_PROBE_CHROMIUM=<msedge.exe> node tools/pairing-probe.js
//
// Exit codes: 0 every measured question held and nothing was skipped; 1 a measured question broke,
// or the run left a process of its own running; 3 the probe itself broke; 4 **not measured** — it
// refused before anything started, or a question could not be answered.
const { spawn, execSync } = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const cdp = require('./probe-cdp');
const { assertNoForeignInstance } = require('./probe-guard');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target', 'release', 'GoonFlow.exe');
/**
 * One throwaway folder per run, named for the second it started: `goon-pairing-probe-20261220153045`.
 *
 * A fixed name was the house convention and it stopped working for this card. Measured on the third
 * run: after a run that pressed the pairing control (which asks Windows to open a page in the
 * default browser), removing `%TEMP%\goon-pairing-probe` answered `EPERM` naming the **folder
 * itself**, and no process on the machine named that folder in its command line — so nothing this
 * probe is allowed to stop could free it, and every later run would refuse before it asked a single
 * question. A name only this run can hold is the version of DEVELOPMENT invariant 43 that survives
 * a browser outliving the probe: the name is per call, and the value that removes it is this run.
 * `GOON_PROBE_RUN=<name>` pins the name, which is how a kept folder gets reused on purpose.
 */
const RUN = process.env.GOON_PROBE_RUN || new Date().toISOString().slice(0, 19).replace(/[-:T]/g, '');
const SCRATCH = path.join(os.tmpdir(), `goon-pairing-probe-${RUN}`);
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'pairing-probe-not-a-real-passphrase';
/** One profile folder **per browser this probe starts** (`browser-profile-1`, `-2`, …). Measured on
 *  the fourth run: a second Chromium started on the folder the first one had been force-killed while
 *  holding loaded the offer page and never answered it - the page kept the app's own first words,
 *  which pair.js overwrites the moment it runs - while the same offer paired first time in a Chromium
 *  on its own folder. Whether that was the leftover folder, the killed session, or the tab the browser
 *  restored afterwards was **not measured** (see the run's *not measured* rows), and a person who
 *  re-pairs after an app restart opens a browser of their own, so each browser here gets its own
 *  folder and the reused-folder case is left named instead of being folded into the answer. */
const PROFILE_BASE = path.join(SCRATCH, 'browser-profile');
let browserNo = 0;
function browserProfile() {
  browserNo += 1;
  const dir = `${PROFILE_BASE}-${browserNo}`;
  fs.mkdirSync(dir, { recursive: true });
  return dir;
}
const EXT = path.join(REPO, 'extensions', 'goonflow-clip');
const KEEP =
  process.argv.includes('--keep') || process.env.GOON_KEEP_SCRATCH === '1';
const NL = String.fromCharCode(10);

const sleep = cdp.sleep;

/** Every line goes to stdout **and** to `<scratch>/run.log`: a piped run block-buffers its
 *  stdout, so the log is what makes a long run readable while it is still going. */
const LOG = path.join(SCRATCH, 'run.log');
function say(line) {
  console.log(line);
  try {
    fs.appendFileSync(LOG, line + NL);
  } catch {
    /* the folder is not there yet, or it was just removed */
  }
}

const checks = [];
function report(name, state, detail) {
  checks.push({ name, state, detail });
  say(`${state.toUpperCase().padEnd(13)} ${name}${detail ? ` - ${detail}` : ''}`);
}

/** The newest Chromium on this machine that can take `--load-extension`. Edge's *browser* is not
 *  installed here (only its framework), so the search covers the places its binaries do live; a
 *  machine with real Chrome or Edge answers from those first. */
function findChromium() {
  const env = process.env.GOON_PROBE_CHROMIUM;
  if (env && fs.existsSync(env)) return env;
  const roots = [
    'C:/Program Files/Google/Chrome/Application/chrome.exe',
    'C:/Program Files (x86)/Google/Chrome/Application/chrome.exe',
    'C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe',
    'C:/Program Files/Microsoft/Edge/Application/msedge.exe',
  ];
  for (const r of roots) if (fs.existsSync(r)) return r;
  const dirs = [
    'C:/Program Files (x86)/Microsoft/EdgeCore',
    'C:/Program Files/Microsoft/EdgeCore',
    'C:/Program Files (x86)/Microsoft/EdgeWebView/Application',
  ];
  const found = [];
  for (const d of dirs) {
    let names = [];
    try {
      names = fs.readdirSync(d);
    } catch {
      continue;
    }
    for (const n of names) {
      const f = path.join(d, n, 'msedge.exe');
      if (fs.existsSync(f)) found.push(f);
    }
  }
  found.sort((a, b) => (fs.statSync(b).mtimeMs - fs.statSync(a).mtimeMs) || b.localeCompare(a));
  return found[0] || null;
}

/** The manifest's own version string: what the extension reports about itself, and therefore what
 *  `app_status.companion.paired.version` has to equal for the report to be worth having. */
function manifestVersion() {
  return String(JSON.parse(fs.readFileSync(path.join(EXT, 'manifest.json'), 'utf8')).version || '');
}

/** The throwaway vault, made by the app's own commands. It does not unlock: `openVault` does that
 *  in a separate call so the run can say which of the two steps an answer came from. */
const VAULT_PREPARE = `(() => {
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  const dir = ${JSON.stringify(VAULT)};
  const phrase = ${JSON.stringify(PASSPHRASE)};
  return (async () => {
    let created = '';
    let attached = '';
    try {
      await inv('create_vault', { dir, passphrase: phrase });
      created = 'created';
    } catch (e) {
      created = 'create said ' + String(e).slice(0, 60);
    }
    try {
      await inv('attach_vault', { dir });
      attached = 'attached';
    } catch (e) {
      attached = 'attach said ' + String(e).slice(0, 60);
    }
    const s = await inv('app_status', {});
    return { created, attached, unlocked: !!s.unlocked, vaultRoot: s.vaultRoot || null };
  })();
})()`;

const RELOAD = `(() => { location.reload(); return { ok: true }; })()`;

/** The Settings tab, then the pairing controls as a person sees them. Nothing is clicked here: the
 *  button's text and tooltip are what the card's wording asks for, and the click comes after. */
const PAIR_BUTTON = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  const tab = [...document.querySelectorAll('.tabs button')].find((b) => text(b).startsWith('Settings'));
  if (tab) tab.click();
  return { clickedSettings: !!tab };
})()`;

const PAIR_BUTTON_READ = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  const b = [...document.querySelectorAll('button')].find((x) => text(x) === 'Pair a browser');
  const chips = [...document.querySelectorAll('.chip')].map((n) => text(n)).filter((t) => t.startsWith('port') || t.startsWith('token'));
  return {
    found: !!b,
    title: b ? (b.getAttribute('title') || '') : '',
    disabled: b ? !!b.disabled : null,
    chips,
    panel: text(document.querySelector('.panel-title')),
    screen: text(document.querySelector('.center-screen h1') || document.querySelector('h1')),
    tabs: [...document.querySelectorAll('.tabs button')].map((n) => text(n)),
    bodyChars: document.body ? document.body.innerHTML.length : -1,
  };
})()`;

/** One click, by the page itself, through the same handler the person's mouse reaches. */
const PAIR_BUTTON_CLICK = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  const b = [...document.querySelectorAll('button')].find((x) => text(x) === 'Pair a browser');
  if (!b) return { err: 'no Pair a browser button in this page' };
  b.click();
  return { ok: true };
})()`;

/** What the app's own window shows about the pairing after a moment: the toast the click left
 *  behind, and the paired label. The toast is how the run reads the system's answer, because the
 *  system's answer is only ever put there. */
const PAIR_TOAST = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  return (async () => {
    const s = await inv('app_status', {});
    return {
      toasts: [...document.querySelectorAll('.toasts .toast-text')].map(text).filter(Boolean),
      paired: (s.companion || {}).paired || null,
    };
  })();
})()`;

/** The headless browser's own page: what the app's pairing page says, in words, after the
 *  extension has had a chance to answer it. */
const PAGE_WORDS = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  const body = document.body ? document.body.innerText : '';
  return {
    href: String(location.href),
    ready: document.readyState,
    h1: text(document.querySelector('h1')),
    state: text(document.getElementById('pair-state')),
    words: body.slice(0, 400),
    scriptTags: document.querySelectorAll('script').length,
  };
})()`;

function httpJson(url, { method = 'GET', token = '', body = null, ms = 8000 } = {}) {
  const ctrl = new AbortController();
  const to = setTimeout(() => ctrl.abort(), ms);
  const headers = {};
  if (token) headers.authorization = `Bearer ${token}`;
  if (body) headers['content-type'] = 'application/json';
  return fetch(url, {
    method,
    headers,
    body: body ? JSON.stringify(body) : undefined,
    signal: ctrl.signal,
  })
    .then(async (r) => {
      const text = await r.text().catch(() => '');
      return { status: r.status, headers: Object.fromEntries(r.headers), text };
    })
    .finally(() => clearTimeout(to));
}

function killTree(pid, label) {
  try {
    execSync(`taskkill /PID ${pid} /T /F`, { stdio: 'ignore' });
    return `taskkill ${label} pid ${pid}`;
  } catch (e) {
    return `taskkill ${label} pid ${pid} answered: ${String(e.message).slice(0, 60)}`;
  }
}

/**
 * Stops processes that name **this probe's own scratch folder** in their command line: a Chromium or
 * GoonFlow that survived an earlier run and is still holding files open under it. The command line is
 * what makes this allowed: a process naming `%TEMP%\goon-pairing-probe-<run>` was started against this
 * probe's folder, and a browser the operator opened does not name it. Nothing here stops GoonFlow by
 * image name - that is what `tools\probe-guard.js` exists for.
 *
 * Measured on the third run, and the reason this is no longer enough on its own: the folder that
 * would not go was held by something that named **nothing** of the sort — the query found nobody to
 * stop, six tries bought nothing, and the run refused. That is why the folder is named per run (above)
 * and why the app is not launched from it.
 */
function stopStraysOfScratch() {
  // Only single quotes inside: the whole thing is handed to PowerShell inside one double-quoted
  // -Command argument, and a nested double quote there ends the argument early.
  const q =
    'Get-CimInstance Win32_Process | Where-Object { ($_.Name -eq \'msedge.exe\' -or ' +
    '$_.Name -eq \'chrome.exe\' -or $_.Name -eq \'GoonFlow.exe\' -or ' +
    '$_.Name -eq \'msedgewebview2.exe\') -and ' +
    `$_.CommandLine -like '*${SCRATCH}*' } | Select-Object -ExpandProperty ProcessId`;
  let out = '';
  try {
    out = execSync(`powershell -NoProfile -Command "${q}"`, { encoding: 'utf8' });
  } catch (e) {
    return `the process query said: ${String(e.message).slice(0, 70)}`;
  }
  const pids = out
    .split(/\r?\n/)
    .map((s) => s.trim())
    .filter((s) => /^\d+$/.test(s));
  for (const p of pids) killTree(p, 'process naming this scratch folder');
  return pids.length ? `stopped ${pids.length}` : 'none';
}

/** Removes the scratch folder, asking for the strays that hold it first, and says what is left.
 *  Returns whether the folder is gone: a probe that cannot clear its own folder must not start on
 *  top of somebody else's half-run. */
async function clearScratch(what) {
  let gone = false;
  for (let i = 0; i < 6 && !gone; i += 1) {
    try {
      fs.rmSync(SCRATCH, { recursive: true, force: true });
    } catch (e) {
      say(`${what}: removal said ${String(e.message).slice(0, 70)}`);
    }
    gone = !fs.existsSync(SCRATCH);
    if (!gone) {
      // Only after a removal failed: the process query costs about a second, and the folder is
      // usually simply absent (a fresh run) or simply free (the app it held has closed).
      say(`${what}: strays naming this folder: ${stopStraysOfScratch()}`);
      await sleep(1500);
    }
  }
  return gone;
}

function launchApp(exePath, dbg) {
  const proc = spawn(exePath, [], {
    // Deliberately **not** the scratch folder. Measured: with `cwd: <scratch>`, a run that pressed
    // the pairing control left that folder undeletable - `EPERM` naming the folder itself, with no
    // process naming it in its command line - so a process the probe cannot identify, cannot name
    // and is not allowed to stop was holding the folder it was launched from. The app's own pointer
    // file does not live in the cwd anyway: `run()` resolves it from `current_exe()`'s directory
    // (`apps/desktop/src-tauri/src/lib.rs`), so `flow.cfg` and the default vault stay beside the
    // copied exe either way.
    cwd: os.tmpdir(),
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${dbg}` },
    detached: true,
    stdio: 'ignore',
  });
  proc.unref();
  return proc;
}

/** A headless Chromium with the repo's unpacked extension in it, on a profile folder of its own. The
 *  extension is loaded from the working tree, so this measures the files the card ships, not a copy
 *  installed somewhere. */
function launchChromium(chromium, url, dbg) {
  const profile = browserProfile();
  say(`this browser's profile folder: ${profile}`);
  const proc = spawn(
    chromium,
    [
      '--headless=new',
      `--remote-debugging-port=${dbg}`,
      `--user-data-dir=${profile}`,
      `--load-extension=${EXT}`,
      '--no-first-run',
      '--no-default-browser-check',
      '--disable-gpu',
      '--disable-crash-reporter',
      '--no-service-autorun',
      url,
    ],
    { stdio: 'ignore', detached: true },
  );
  proc.unref();
  return proc;
}

/**
 * Watches the browser's page and the app together until one of them has an answer.
 *
 * Both are asked every round, because either can move first: the page's `#pair-state` is what a person
 * would be reading, `app_status.companion.paired` is what the app keeps. The page arrives with the
 * app's own note already in that element, so the run remembers that first answer and calls anything
 * different a change - the change is the extension talking.
 *
 * Returns `{ paired, words, first, refused }`, where `refused` is the page's own final refusal. A
 * failing check then says which half said no - the page, or the app that never heard of it - instead
 * of the reader guessing from one number.
 */
async function watchPair(appPage, bp, seconds) {
  const rounds = Math.max(1, Math.round((seconds * 1000) / 600));
  let first = null;
  let words = null;
  let paired = null;
  let refused = null;
  for (let i = 0; i < rounds; i += 1) {
    words = await bp.client.ev(PAGE_WORDS).catch(() => words);
    const now = words ? words.state : null;
    if (first === null) first = now;
    const s = await cdp.call(appPage, 'app_status');
    paired = s.ok ? (s.value.companion || {}).paired || null : null;
    if (paired) return { paired, words, first, refused };
    if (now && now !== first && !/^Pairing/.test(now)) {
      // Something final that is not "paired". The report is the extension's *second* call, so the
      // app's label can still land after the words - give it five more looks before calling it no.
      refused = now;
      for (let k = 0; k < 5; k += 1) {
        await sleep(600);
        const again = await cdp.call(appPage, 'app_status');
        paired = again.ok ? (again.value.companion || {}).paired || null : null;
        if (paired) return { paired, words, first, refused };
      }
      return { paired, words, first, refused };
    }
    await sleep(600);
  }
  return { paired, words, first, refused };
}

/** How many of that browser's own devtools targets belong to an extension. **Zero** means no extension
 *  was loaded in it at all, which is a different fact from "an extension is loaded and said nothing";
 *  `null` means the devtools list did not answer, which is a third fact. Counted, not assumed. */
async function extensionTargetCount(dbg) {
  const all = await cdp.allTargets(dbg);
  if (all === null) return null;
  return all.filter(
    (t) => String(t.url || '').startsWith('chrome-extension://') || String(t.type) === 'service_worker',
  ).length;
}

/**
 * Waits for a page whose url contains `part`, then attaches once. The callers hand it the **whole
 * offer address**, code and all: a browser can have more than one `/pair/` page (a restored tab from
 * an earlier session is one), and the only way to know which one this run asked for is to match the
 * address it minted.
 */
async function browserPage(dbg, part, seconds) {
  const rounds = Math.max(0, seconds * 4);
  for (let i = 0; i <= rounds; i += 1) {
    for (const t of await cdp.pageTargets(dbg)) {
      if (t.type === 'page' && String(t.url).includes(part)) {
        try {
          return { client: await cdp.attach(t), url: t.url };
        } catch {
          /* the target list moves; the next round has it */
        }
      }
    }
    if (i < rounds) await sleep(250);
  }
  return null;
}

/** Opens the throwaway vault in an app instance: created, attached and unlocked by the app's own
 *  commands, then the page is reloaded so the window shows what the process already knows.
 *
 *  Measured 2026-12-20 with a page-state dump (`at boot`, `after prep`, `after reload`):
 *  - a page that boots before any vault exists shows the **setup** screen — `input#vault-dir`,
 *    `input#pw`, `input#pw2`, buttons `Create vault` / `Nuke vault`, 1 358 bytes of body;
 *  - creating, attaching and unlocking from the page's own commands leaves that screen **unchanged**
 *    for the 6 s it was watched: the view only changes when the app's own code does the thing;
 *  - after `location.reload()` the same page boots into the **library** — `.shell` and `.tabs` with
 *    `Games` / `Media` / `Settings`, the companion-port pill, `Lock` — 2 577 bytes, because the
 *    process is already unlocked and a reload re-reads it. There is no lock screen to type into at
 *    that point, which is what the first two runs of this probe mistook for a missing box.
 *
 *  So the reload is what makes the window's view match the vault, and every check after this one
 *  reads a view the app itself drew. */
async function openVault(page, label) {
  const prep = await page.ev(VAULT_PREPARE);
  say(`${label}: throwaway vault ${prep.created}, ${prep.attached}, root ${prep.vaultRoot}`);
  const un = await cdp.call(page, 'unlock', { passphrase: PASSPHRASE });
  if (!un.ok) throw new Error(`${label}: unlock refused: ${un.err}`);
  await page
    .ev(RELOAD)
    .catch(() => ({ err: 'reload refused' }));
  let shown = null;
  for (let i = 0; i < 40; i += 1) {
    await sleep(500);
    shown = await page.ev(PAGE_AT_START).catch(() => null);
    if (shown && shown.tabs && shown.tabs.length) break;
  }
  if (!shown || !shown.tabs || !shown.tabs.length) {
    throw new Error(`${label}: the reload never showed the app's own tabs: ${JSON.stringify(shown)}`);
  }
  const s = await cdp.call(page, 'app_status');
  const st = s.ok ? s.value : {};
  say(
    `${label}: the window shows ${JSON.stringify(shown.tabs)} on ${shown.href} (${shown.bodyChars} B), ` +
      `unlocked=${st.unlocked}, companion port ${(st.companion || {}).port}, ` +
      `token ${String((st.companion || {}).token || '').length} chars (never printed)`,
  );
  return st.companion || {};
}

/** The page the app is showing, in the app's own words. Read once, before anything is clicked: if
 *  this comes back empty the run has no view to measure and says so rather than reporting a
 *  missing button. */
const PAGE_AT_START = `(() => {
  const text = (n) => (n ? (n.textContent || '').replace(/\\s+/g, ' ').trim() : '');
  return {
    href: String(location.href),
    ready: document.readyState,
    title: document.title,
    bodyChars: document.body ? document.body.innerHTML.length : -1,
    words: document.body ? document.body.innerText.replace(/\\s+/g, ' ').trim().slice(0, 160) : '',
    tabs: [...document.querySelectorAll('.tabs button')].map((n) => text(n)),
    inputs: [...document.querySelectorAll('input')].map((i) => i.type + '#' + (i.id || '')),
    h1: text(document.querySelector('h1')),
  };
})()`;

async function main() {
  if (!fs.existsSync(EXE)) {
    report('the release exe this probe measures', 'not measured', `no exe at ${EXE} (build it, or set GOON_PROBE_EXE)`);
    say('VERDICT: NOT MEASURED - nothing ran');
    process.exitCode = 4;
    return;
  }
  // The guard's own note says closing a foreign instance is the caller's job. This one closes by
  // **pid** and only when the operator said it may (`--kill-foreign`); it never kills by image
  // name, so a GoonFlow somebody else is running is never swept up by accident.
  let foreign = [];
  try {
    assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  } catch (e) {
    report('the probe is allowed to start', 'not measured', e && e.message ? e.message.split(NL)[0] : String(e));
    say('VERDICT: NOT MEASURED - it refused before anything started');
    process.exitCode = e && e.code === 'EFOREIGN' ? 4 : 3;
    return;
  }
  if (process.argv.includes('--kill-foreign')) {
    try {
      foreign = require('./probe-guard').foreignInstances(SCRATCH);
    } catch {
      foreign = [];
    }
    for (const line of foreign) {
      const m = /pid (\d+)/.exec(line);
      if (m) say(`--kill-foreign: ${killTree(m[1], 'foreign GoonFlow')} - ${line}`);
    }
    await sleep(1200);
  }

  if (!(await clearScratch('opening'))) {
    report(
      'the run starts on a throwaway folder nobody else is holding',
      'not measured',
      `${SCRATCH} was still there after six tries - a stale vault and a stale browser profile under the ` +
        'same name would measure somebody else\'s half-run, and this folder is not one the probe may ' +
        'clear blind. Unset GOON_PROBE_RUN, or use a new name',
    );
    say('VERDICT: NOT MEASURED - it refused before anything started');
    process.exitCode = 4;
    return;
  }
  // The folder has to exist before the first log line lands in it and before the exe is copied in;
  // the browser profile folders are made later, one per browser (`browserProfile`).
  fs.mkdirSync(SCRATCH, { recursive: true });
  const chromium = findChromium();
  say(`scratch: ${SCRATCH}`);
  say(`app exe: ${EXE} (${fs.statSync(EXE).size} B)`);
  say(`chromium for the extension: ${chromium || 'NONE FOUND - the browser half will be reported as not measured'}`);
  say(`extension under test: ${EXT} (manifest version ${manifestVersion()})`);

  const copy = path.join(SCRATCH, 'GoonFlow.exe');
  fs.copyFileSync(EXE, copy);

  let appPid = null;
  let browserPid = null;
  let failures = 0;
  /** How many times this run asked for a pairing offer. Every one of them is also a request to
   *  Windows to open a page in the default browser, which this probe can neither see nor close -
   *  the count is printed so the next person knows what landed on the operator's screen. */
  let presses = 0;
  const fail = (name, detail) => {
    report(name, 'fail', detail);
    failures += 1;
  };

  try {
    // ---------- the app, on a throwaway vault ----------
    let dbg = await cdp.freePort();
    let proc = launchApp(copy, dbg);
    appPid = proc.pid;
    const first = await cdp.goonPages(dbg, 1, 60);
    if (!first.pages.length) {
      throw new Error(`devtools port ${dbg} never reported a page that is a GoonFlow window: ${first.raw.join(' ;; ')}`);
    }
    const page = first.pages[0].client;
    say(`app page: ${first.pages[0].href} label=${first.pages[0].label} pid ${appPid} devtools :${dbg}`);

    const companion = await openVault(page, 'first start');
    const port = Number(companion.port) || 0;
    const token = String(companion.token || '');

    // ---------- 1. before anything is pressed ----------
    if (port > 0 && token.length >= 16) {
      report('the running app names a companion port and token', 'pass', `port ${port}, token ${token.length} chars`);
    } else {
      fail('the running app names a companion port and token', `port ${port}, token ${token.length} chars`);
    }
    if (!companion.paired) {
      report('nothing is paired before a press', 'pass', 'app_status.companion.paired is null');
    } else {
      fail('nothing is paired before a press', JSON.stringify(companion.paired));
    }

    // ---------- 2. the control a person presses ----------
    await page.ev(PAIR_BUTTON);
    await sleep(700);
    const btn = await page.ev(PAIR_BUTTON_READ);
    if (btn.found && btn.title.length > 0 && !btn.disabled) {
      report('Settings offers one "Pair a browser" button with a tooltip', 'pass', `title ${JSON.stringify(btn.title).slice(0, 120)}`);
    } else {
      fail('Settings offers one "Pair a browser" button with a tooltip', JSON.stringify(btn));
    }
    // The chip on screen shows the session token in full, because that is the manual route this card
    // keeps. The run records that the chip is **there** and how long its token is — never the token
    // itself, which is the rule every probe here follows: a token's length and its absence are
    // facts, its bytes are not.
    const chips = (btn.chips || []).map((c) =>
      c.startsWith('token ') ? `token ${c.slice(6).length} chars (not printed)` : c,
    );
    say(`port/token chips still in Settings for the manual route: ${JSON.stringify(chips)}`);

    // ---------- 3. one press through the page's own handler ----------
    const pressed = await page.ev(PAIR_BUTTON_CLICK);
    presses += 1;
    if (pressed.ok) {
      report('the button is clickable and the page accepted the click', 'pass', 'the click went through the button element');
    } else {
      fail('the button is clickable and the page accepted the click', JSON.stringify(pressed));
    }
    await sleep(2500);
    const afterClick = await page.ev(PAIR_TOAST);
    say(`toast lines after the press: ${JSON.stringify(afterClick.toasts.slice(0, 4))}`);
    say(`paired in the app after the press: ${JSON.stringify(afterClick.paired)}`);

    // ---------- 4. the offer itself, asked of the running app ----------
    const offer = await cdp.call(page, 'pair_browser');
    presses += 1;
    if (!offer.ok) {
      fail('pressing Pair a browser mints an offer the system takes', `pair_browser refused: ${offer.err}`);
      throw new Error('no offer to measure, the rest of the run has nothing to look at');
    }
    const o = offer.value;
    const code = String(o.url || '').split('/').pop() || '';
    const leaked = token && String(o.url).includes(token);
    const shapeOk =
      String(o.url).startsWith(`http://127.0.0.1:${port}/pair/`) && /^[0-9a-f]{32}$/.test(code) && !leaked;
    if (shapeOk && o.opened) {
      report('the minted address is loopback, carries a 32-hex code, holds no token, and Windows took it', 'pass', `${String(o.url).replace(code, '<code>')} opened=${o.opened} system=${JSON.stringify(o.system)}`);
    } else {
      fail('the minted address is loopback, carries a 32-hex code, holds no token, and Windows took it', `${String(o.url).replace(code, '<code>')} opened=${o.opened} system=${JSON.stringify(o.system)} codeShape=${/^[0-9a-f]{32}$/.test(code)} tokenInUrl=${leaked}`);
    }
    const base = `http://127.0.0.1:${port}`;

    // ---------- 5. what the page says to anything that asks ----------
    const got = await httpJson(o.url).catch((e) => ({ status: 0, headers: {}, text: String(e.message) }));
    const clean =
      got.status === 200 &&
      got.text.includes('pair-state') &&
      !got.text.includes('<script') &&
      !got.text.includes(token) &&
      !got.text.includes(code);
    if (clean) {
      report('the offer page answers 200 with no token, no code and no script', 'pass', `${got.text.length} B, content-type ${got.headers['content-type'] || '?'}`);
    } else {
      fail('the offer page answers 200 with no token, no code and no script', `http ${got.status}, ${got.text.length} B, token in body=${got.text.includes(token)}, code in body=${got.text.includes(code)}, script tag=${got.text.includes('<script')}`);
    }
    const again = await httpJson(o.url).catch(() => ({ status: 0, text: '' }));
    if (again.status === 200) {
      report('looking at the page spends nothing', 'pass', 'a second GET still answers the live page');
    } else {
      fail('looking at the page spends nothing', `the second GET answered http ${again.status}`);
    }

    // ---------- 6. a real browser with the repo's extension in it ----------
    if (!chromium) {
      report('a real browser with the unpacked extension pairs with nothing typed', 'not measured', 'no Chromium on this machine that takes --load-extension (set GOON_PROBE_CHROMIUM)');
      report('the paired label carries what the extension called itself and when', 'not measured', 'no browser ran, so nothing reported');
      report('the page never shows the token to the person looking at it', 'not measured', 'no browser ran, so there was no page to look at');
      report('a spent code never answers again, and answers like one that never existed', 'not measured', 'the code was never spent: nothing spent it');
      report('re-pairing after an app restart is the same press', 'not measured', 'nothing paired in the first place');
    } else {
      let bdbg = await cdp.freePort();
      let bproc = launchChromium(chromium, o.url, bdbg);
      browserPid = bproc.pid;
      say(`headless chromium pid ${browserPid} devtools :${bdbg}, loaded ${EXT}`);
      const bp = await browserPage(bdbg, o.url, 25);
      let paired = null;
      let words = null;
      if (!bp) {
        fail('a real browser with the unpacked extension pairs with nothing typed', 'the browser never reported a page for the offer address');
        killTree(browserPid, 'chromium');
        browserPid = null;
      } else {
        const seen = await watchPair(page, bp, 20);
        paired = seen.paired;
        words = seen.words;
        const extTargets = await extensionTargetCount(bdbg);
        say(
          `the page in the browser says: h1=${JSON.stringify(words && words.h1)} ` +
            `pair-state=${JSON.stringify(words && words.state)} ` +
            `(it arrived saying ${JSON.stringify(seen.first)}; ${JSON.stringify(extTargets)} extension target(s) in that browser)`,
        );
        const want = manifestVersion();
        if (paired && String(paired.version) === want) {
          report('a real browser with the unpacked extension pairs with nothing typed', 'pass', `paired as ${JSON.stringify(paired.version)} - the port and token were never shown or typed by anyone`);
        } else {
          fail(
            'a real browser with the unpacked extension pairs with nothing typed',
            `app_status.companion.paired=${JSON.stringify(paired)} want version ${JSON.stringify(want)}; ` +
              `the page said ${JSON.stringify(words && words.state)} and never left ${JSON.stringify(seen.first)}; ` +
              `extension targets in that browser: ${JSON.stringify(extTargets)}` +
              (extTargets === 0 ? ' (no extension loaded at all)' : '') +
              (seen.refused ? `; the page's own refusal: ${JSON.stringify(seen.refused)}` : ''),
          );
        }
        const age = paired ? Math.abs(Math.floor(Date.now() / 1000) - Number(paired.at)) : -1;
        if (paired && age >= 0 && age < 120) {
          report('the paired label carries when it happened', 'pass', `${age} s old, label ${JSON.stringify(paired.version)}`);
        } else {
          report('the paired label carries when it happened', paired ? 'fail' : 'not measured', paired ? `at=${paired.at}, ${age} s from now` : 'nothing paired');
          if (paired) failures += 1;
        }
        const leak = await bp.client
          .ev(`(()=>{const t=${JSON.stringify(token)};const b=document.body?document.body.innerText:'';return {tokenInPage:b.includes(t),codeInPage:b.includes(String(location.pathname).slice(6)),len:b.length}})()`)
          .catch(() => null);
        if (leak && !leak.tokenInPage) {
          report('the page never shows the token to the person looking at it', 'pass', `${leak.len} chars of page text, token absent (its code is in the address bar, which is where it belongs)`);
        } else {
          fail('the page never shows the token to the person looking at it', JSON.stringify(leak));
        }

        // ---- 7. single use, measured through the browser that spent the code ----
        const spent = await httpJson(`${base}/api/pair/${code}`, { method: 'POST' }).catch(() => ({ status: 0, text: '' }));
        const invented = await httpJson(`${base}/api/pair/${'ab'.repeat(16)}`, { method: 'POST' }).catch(() => ({ status: 0, text: '' }));
        if (spent.status === 404 && !spent.text.includes(token)) {
          report('a spent code never answers again and hands out nothing', 'pass', `http ${spent.status} ${JSON.stringify(spent.text).slice(0, 70)}`);
        } else {
          fail('a spent code never answers again and hands out nothing', `http ${spent.status}, token in body=${spent.text.includes(token)}`);
        }
        if (invented.status === spent.status && invented.text === spent.text) {
          report('a spent code and a made-up code answer the same bytes', 'pass', `both http ${spent.status}`);
        } else {
          fail('a spent code and a made-up code answer the same bytes', `spent ${spent.status} ${JSON.stringify(spent.text).slice(0, 60)} vs made-up ${invented.status} ${JSON.stringify(invented.text).slice(0, 60)}`);
        }
        // the dead page, as the person in that browser would see it after a reload
        await bp.client
          .ev('(()=>{location.reload();return {ok:true}})()')
          .catch(() => ({ err: 'reload refused' }));
        let dead = null;
        for (let i = 0; i < 16; i += 1) {
          await sleep(500);
          dead = await bp.client.ev(PAGE_WORDS).catch(() => null);
          if (dead && dead.h1 && /gone/i.test(dead.h1)) break;
        }
        if (dead && /gone/i.test(dead.h1 || '')) {
          report('a used offer shows its page as gone, in words', 'pass', `h1=${JSON.stringify(dead.h1)} pair-state=${JSON.stringify(dead.state)}`);
        } else {
          fail('a used offer shows its page as gone, in words', JSON.stringify(dead));
        }
        killTree(browserPid, 'chromium');
        browserPid = null;
      }
    }

    // ---------- 8. the report route is protected, and it is only a label ----------
    const noAuth = await httpJson(`${base}/api/pair/report`, { method: 'POST', body: { version: 'no auth' } }).catch(() => ({ status: 0 }));
    const withAuth = await httpJson(`${base}/api/pair/report`, { method: 'POST', token, body: { version: 'probe-written-label' } }).catch(() => ({ status: 0 }));
    if (noAuth.status === 401 && withAuth.status === 200) {
      const after = await cdp.call(page, 'app_status');
      const nowLabel = after.ok ? ((after.value.companion || {}).paired || {}).version : null;
      if (nowLabel === 'probe-written-label') {
        report('the report route needs the token, and writes whatever label it is given', 'pass', 'the label is a human note, not a credential - this probe overwrote what the extension said');
      } else {
        fail('the report route needs the token, and writes whatever label it is given', `http ${noAuth.status}/${withAuth.status}, label now ${JSON.stringify(nowLabel)}`);
      }
    } else {
      fail('the report route needs the token, and writes whatever label it is given', `no bearer ${noAuth.status}, with bearer ${withAuth.status}`);
    }

    // ---------- 9. loopback only, from outside the loop ----------
    const lan = Object.values(os.networkInterfaces())
      .flat()
      .filter((i) => i && i.family === 'IPv4' && !i.internal)
      .map((i) => i.address)[0];
    if (!lan) {
      report('the companion answers on the loopback interface only', 'not measured', 'this machine reports no non-loopback IPv4 address to try');
    } else {
      const off = await httpJson(`http://${lan}:${port}/api/handshake`, { ms: 5000 }).catch((e) => ({ status: 0, text: String(e.message) }));
      if (off.status === 0) {
        report('the companion answers on the loopback interface only', 'pass', `http://${lan}:${port} refused: ${String(off.text).slice(0, 60)}`);
      } else {
        fail('the companion answers on the loopback interface only', `http://${lan}:${port} answered http ${off.status}: ${String(off.text).slice(0, 80)}`);
      }
    }

    // ---------- 10. restart: the token rotates, and one press pairs again ----------
    say(`stopping the app this probe started: ${killTree(appPid, 'GoonFlow')}`);
    appPid = null;
    await sleep(2000);
    dbg = await cdp.freePort();
    proc = launchApp(copy, dbg);
    appPid = proc.pid;
    const second = await cdp.goonPages(dbg, 1, 60);
    if (!second.pages.length) {
      throw new Error(`the restarted app never showed a page on devtools port ${dbg}: ${second.raw.join(' ;; ')}`);
    }
    const page2 = second.pages[0].client;
    say(`restarted app pid ${appPid} devtools :${dbg}`);
    const c2 = await openVault(page2, 'restarted app');
    const port2 = Number(c2.port) || 0;
    const token2 = String(c2.token || '');
    if (!c2.paired && token2 !== token && token2.length >= 16) {
      report('a new start forgets the last browser and mints a new token', 'pass', `token ${token2.length} chars, different from the last run; paired is null`);
    } else {
      fail('a new start forgets the last browser and mints a new token', `paired=${JSON.stringify(c2.paired)}, token changed=${token2 !== token}`);
    }
    const stale = await httpJson(`http://127.0.0.1:${port2}/api/ping`, { token }).catch(() => ({ status: 0 }));
    if (stale.status === 401) {
      report('the token the extension kept from the old start is refused by the new one', 'pass', `http ${stale.status} - which is why pairing is a press, not a setting`);
    } else {
      fail('the token the extension kept from the old start is refused by the new one', `http ${stale.status}`);
    }

    if (!chromium) {
      report('re-pairing after an app restart is the same press', 'not measured', 'no Chromium ran in this run either');
    } else {
      const offer2 = await cdp.call(page2, 'pair_browser');
      presses += 1;
      if (!offer2.ok) {
        fail('re-pairing after an app restart is the same press', `the second pair_browser refused: ${offer2.err}`);
      } else {
        say(`second offer: ${String(offer2.value.url).replace(String(offer2.value.url).split('/').pop(), '<code>')} opened=${offer2.value.opened}`);
        bdbg = await cdp.freePort();
        bproc = launchChromium(chromium, offer2.value.url, bdbg);
        browserPid = bproc.pid;
        const bp2 = await browserPage(bdbg, offer2.value.url, 25);
        let paired2 = null;
        if (!bp2) {
          fail('re-pairing after an app restart is the same press', 'the browser never reported a page for the second offer');
        } else {
          const seen2 = await watchPair(page2, bp2, 25);
          paired2 = seen2.paired;
          const words2 = seen2.words;
          const extTargets2 = await extensionTargetCount(bdbg);
          say(
            `the second browser's page says: pair-state=${JSON.stringify(words2 && words2.state)} ` +
              `(it arrived saying ${JSON.stringify(seen2.first)}; ${JSON.stringify(extTargets2)} extension target(s))`,
          );
          if (paired2 && String(paired2.version) === manifestVersion()) {
            report('re-pairing after an app restart is the same press', 'pass', `paired again as ${JSON.stringify(paired2.version)} on port ${port2}; page said ${JSON.stringify(words2 && words2.state)}`);
          } else {
            fail(
              're-pairing after an app restart is the same press',
              `paired=${JSON.stringify(paired2)} want ${JSON.stringify(manifestVersion())}; ` +
                `the page said ${JSON.stringify(words2 && words2.state)} and never left ${JSON.stringify(seen2.first)}; ` +
                `extension targets in that browser: ${JSON.stringify(extTargets2)}` +
                (extTargets2 === 0 ? ' (no extension loaded at all)' : '') +
                (seen2.refused ? `; the page's own refusal: ${JSON.stringify(seen2.refused)}` : ''),
            );
          }
        }
        killTree(browserPid, 'chromium');
        browserPid = null;
      }
    }

    // ---------- 11. the halves this machine cannot drive ----------
    // Both stay in the run as questions it did not answer, so the verdict line cannot come out green
    // while half the card's acceptance is unread.
    report(
      'the same press pairs a Firefox holding the add-on',
      'not measured',
      'this machine has Firefox 162, but no way to put an unpacked add-on into a Firefox nobody is ' +
        'clicking: --load-extension is a Chromium flag, and neither geckodriver nor web-ext is installed. ' +
        'What this run did measure is a file fact - both extension copies carry the same pair.js and both ' +
        'manifests declare it - and a file fact is not a Firefox run',
    );
    report(
      'what the browser Windows opened showed the person',
      'not measured',
      'the app answered that Windows took the address and gave no complaint back, but that browser is not ' +
        'the one this probe started: it has no handle on its window, cannot read its page and cannot close ' +
        `its tabs. This run pressed the pairing control ${presses} time(s), so up to that many offer pages ` +
        'are sitting in the default browser, each one dead a minute after it was minted',
    );
    report(
      'a browser re-pairs after a restart when it starts from the profile folder the last one left',
      'not measured',
      'seen once, then taken out of the run: the second Chromium on the folder the first had been ' +
        'force-killed while holding loaded the new offer page and left it on the first words the app ' +
        'itself writes there, ' +
        'which pair.js overwrites the instant it runs, while a Chromium on its own folder paired in the ' +
        'same seconds on the same restarted app. Which of the three it was - the leftover folder, the ' +
        'killed session, or the tab the browser restored - was not measured, and the card asks about a ' +
        'person opening a browser, not about a profile this probe crashed',
    );
  } catch (e) {
    fail('the run reached its own questions', e && e.stack ? e.stack.split(NL).slice(0, 3).join(' / ') : String(e));
  } finally {
    if (browserPid) say(`stopping the chromium this probe started: ${killTree(browserPid, 'chromium')}`);
    if (appPid) say(`stopping the app this probe started: ${killTree(appPid, 'GoonFlow')}`);
    await sleep(1500);
    cdp.closeAllClients();
    let left = '';
    try {
      left = execSync('tasklist /FI "IMAGENAME eq GoonFlow.exe" /FO CSV /NH', { encoding: 'utf8' }).trim();
    } catch {
      /* none */
    }
    if (left && /GoonFlow\.exe/i.test(left)) {
      fail('the run leaves no GoonFlow of its own', `${left.split(NL).length} still listed: ${left}`);
    } else {
      report('the run leaves no GoonFlow of its own', 'pass', 'tasklist names none');
    }
    let edge = '';
    try {
      edge = execSync('tasklist /FI "IMAGENAME eq msedge.exe" /FO CSV /NH', { encoding: 'utf8' }).trim();
    } catch {
      /* none */
    }
    say(`msedge.exe still listed after the run: ${edge ? edge.split(NL).length : 0} process(es) - a browser the operator opened is not this probe's to stop`);
    if (KEEP) {
      say(`kept scratch: ${SCRATCH} (the browser profile and the throwaway vault are still there)`);
    } else {
      const gone = await clearScratch('teardown');
      if (gone) {
        report('the run removes the throwaway folder it made', 'pass', SCRATCH);
      } else {
        report(
          'the run removes the throwaway folder it made',
          'fail',
          `${SCRATCH} is still there after six tries. A throwaway vault and a browser profile left in ` +
            '%TEMP% is exactly what tools\\scratch-census.js counts (#83), and nothing here may delete a ' +
            'folder it is not sure it made, so this says the line instead of reaching for a stronger kill',
        );
      }
    }
    // Folders this run did not make, even when they carry this probe's prefix: an earlier run's
    // --keep, or a run whose teardown was interrupted. Reported, not removed (#83 again).
    let stale = [];
    try {
      stale = fs
        .readdirSync(os.tmpdir())
        .filter((n) => /^goon-pairing-probe/.test(n) && n !== path.basename(SCRATCH));
    } catch {
      /* no %TEMP% to read; nothing to report */
    }
    if (stale.length) {
      say(
        `other goon-pairing-probe folders are still in %TEMP%: ${stale.join(', ')} - ` +
          'made by earlier runs, and a run may not delete what this run did not make',
      );
    }
  }

  const passed = checks.filter((c) => c.state === 'pass').length;
  const failed = checks.filter((c) => c.state === 'fail').length;
  const notMeasured = checks.filter((c) => c.state === 'not measured').length;
  say(`${NL}checks: ${passed} passed, ${failed} failed, ${notMeasured} not measured`);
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
  say(
    `the log of this run: ${LOG}` +
      (fs.existsSync(LOG)
        ? ''
        : ' - gone with the scratch folder; --keep (or GOON_KEEP_SCRATCH=1) leaves both in place')
  );
}

main().catch((e) => {
  console.error('probe failed: ' + (e && e.stack ? e.stack : e));
  process.exitCode = 3;
});
