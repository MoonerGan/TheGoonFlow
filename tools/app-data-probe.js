// #61 measured where the app's own data lands.
//
// The card's complaint was that a normal run writes a ~75 MB browser profile at
// `%LOCALAPPDATA%\dev.goonflow.desktop\EBWebView` — outside the folder the app lives in, in a folder
// whose name is the app's identifier — while DESIGN.md, DEVELOPMENT.md and USER-GUIDE.md say the app
// writes nothing outside its folder. The ruling was (a): the app points its own data at its own
// folder. That is a claim about the filesystem, so it is measured on the filesystem, and the claim the
// app makes about itself (`app_status.appData`) is compared with the folders that are really there —
// an app that reports a tidy path while writing somewhere else is the failure this card is about.
//
// Two shapes, because the ruling has a branch:
//
//   A  the app folder can be written   the profile is created under `<exe folder>\app-data`,
//                                      the system folder does not move, and the window says nothing
//   B  the app folder cannot be written  the run falls back to the system folder and says so in the
//                                      window — in the real DOM, from the real startup decision, not
//                                      from a stubbed status
//
// Shape B is the app exactly as it ran before the fix, so it writes to the folder the card names, on
// this machine, for real. The probe reads that folder before and after and **does not delete it**: it
// is not the folder the probe made, and a browser profile that was there first is not the probe's to
// destroy.
//
// A fresh profile is part of what shape A proves: a copied exe in a scratch folder has never seen
// this machine's browser data, so if the app renders, the app renders without the old profile.
//
//   node tools/app-data-probe.js              # refuses if a GoonFlow it did not start is running
//   node tools/app-data-probe.js --kill-foreign
//
// Exit: 0 measured and clean, 1 a PROBLEM, 3 the probe itself failed, 4 not measured (a refusal, or a
// case this box cannot answer). Scratch is `%TEMP%\goon-app-data`, which this run removes.
'use strict';

const { spawn } = require('child_process');
const fs = require('fs');
const net = require('net');
const os = require('os');
const path = require('path');
const crypto = require('crypto');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');
const { attachAppPage } = require('./cdp-page');

const REPO = path.resolve(__dirname, '..');
const EXE = process.env.GOON_PROBE_EXE || path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-app-data');
const SRC_RS = path.join(REPO, 'apps/desktop/src-tauri/src/app_dirs.rs');
const CONF = path.join(REPO, 'apps/desktop/src-tauri/tauri.conf.json');
const PASSPHRASE = 'app-data-probe-throwaway-not-a-real-one';

/** The folder name is read out of the Rust constant rather than typed here, so the probe cannot drift
 *  from the app and report a folder the app never uses. */
const APP_DATA_DIR = (() => {
  const m = /APP_DATA_DIR_NAME: &str = "([^"]+)"/.exec(fs.readFileSync(SRC_RS, 'utf8'));
  if (!m) throw new Error(`${SRC_RS} no longer states APP_DATA_DIR_NAME`);
  return m[1];
})();

/** The sentence the window shows when the data could not stay. Read from the component that renders
 *  it, for the same reason: one place states it, and the probe asks that place. */
const NOTE_SENTENCE = (() => {
  const src = fs.readFileSync(path.join(REPO, 'apps/desktop/src/components/AppDataNote.svelte'), 'utf8');
  const m = /const sentence = "([^"]+)"/.exec(src);
  if (!m) throw new Error('AppDataNote.svelte no longer states its sentence');
  return m[1];
})();

const IDENTIFIER = JSON.parse(fs.readFileSync(CONF, 'utf8')).identifier;
const SYSTEM_DATA = process.env.LOCALAPPDATA ? path.join(process.env.LOCALAPPDATA, IDENTIFIER) : null;

const RUNNABLE = path.join(SCRATCH, 'exe-writable');
const BLOCKED = path.join(SCRATCH, 'exe-blocked');

function guardScratch() {
  const want = path.resolve(path.join(os.tmpdir(), 'goon-app-data'));
  if (path.resolve(SCRATCH).toLowerCase() !== want.toLowerCase()) {
    throw new Error(`refusing to run: scratch folder is ${path.resolve(SCRATCH)}, expected exactly ${want}`);
  }
}

function sha256File(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex').toUpperCase();
}

/** Every file under a folder: count, bytes, newest write time. A folder that is not there reports
 *  `exists: false` rather than zeros, because "nothing here" and "I did not look" are different
 *  answers and only one of them is a pass. */
function dirStats(dir) {
  if (!fs.existsSync(dir)) return { exists: false, files: 0, bytes: 0, newest: null };
  let files = 0;
  let bytes = 0;
  let newest = 0;
  let newestFile = '';
  const walk = (d) => {
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      const f = path.join(d, e.name);
      if (e.isDirectory()) walk(f);
      else {
        const st = fs.statSync(f);
        files += 1;
        bytes += st.size;
        if (st.mtimeMs > newest) {
          newest = st.mtimeMs;
          newestFile = f;
        }
      }
    }
  };
  walk(dir);
  return { exists: true, files, bytes, newest, newestFile };
}

function describe(tag, stats) {
  if (!stats.exists) return `${tag}: absent`;
  const when = stats.newest ? new Date(stats.newest).toISOString() : 'no files';
  return `${tag}: ${stats.files} files, ${stats.bytes} bytes, newest write ${when}`;
}

/** The freshness guard both UI probes use: the exe carries the bundle it embedded, and neither build
 *  step re-runs the other, so an exe older than either tree measures a page that no longer exists. */
function assertFreshExe() {
  if (process.env.GOON_PROBE_EXE) {
    console.log(`exe identity: ${sha256File(EXE)}, GOON_PROBE_EXE set so the freshness guard does not apply`);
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
      `apps\\desktop\\dist is older than ${src.newestFile}: rebuild the bundle, then cargo build -p goonflow-desktop`,
    );
  }
}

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

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

/** Starts one of the two scratch copies. Nothing here kills a process by image name: the probe only
 *  ever stops the pid it spawned, and `probe-guard` has already refused a GoonFlow it did not start. */
function launch(dir, port) {
  const proc = spawn(path.join(dir, 'GoonFlow.exe'), [], {
    cwd: dir,
    env: { ...process.env, WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}` },
    detached: true,
    stdio: 'ignore',
  });
  proc.unref();
  return proc;
}

async function attach(port) {
  const page = await attachAppPage(port, { log: (m) => console.log(m) });
  return { ev: page.ev, send: page.send, close: page.close, url: page.url, title: page.title };
}

const inv = (cmd, args) =>
  `(async () => { try { return { ok: await window.__TAURI_INTERNALS__.invoke(${JSON.stringify(
    cmd,
  )}, ${JSON.stringify(args || {})}, {})}; } catch (e) { return { err: String(e) }; } })()`;

/** Unlocks a throwaway vault in the folder this shape runs from, the way the other UI probes do:
 *  through the app's own commands, in the app's own window. */
const OPEN_VAULT = (dir) => `(async () => {
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const call = async (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
  try { await call('create_vault', { dir: ${JSON.stringify(dir)}, passphrase: ${JSON.stringify(PASSPHRASE)} }); } catch (e) {}
  try { await call('attach_vault', { dir: ${JSON.stringify(dir)} }); } catch (e) {}
  for (let i = 0; i < 20; i += 1) {
    try { await call('unlock', { passphrase: ${JSON.stringify(PASSPHRASE)} }); } catch (e) { await sleep(300); continue; }
    const s = await call('app_status', {});
    if (s.unlocked) return { unlocked: true };
    await sleep(300);
  }
  return { unlocked: false };
})()`;

/** Reads the window's own answer about where its data lives, and whether the failure line is on the
 *  page. Both come from the running page, not from a guess about what it would render. */
const READ_WINDOW = `(() => {
  const body = document.body.innerText || '';
  const note = [...document.querySelectorAll('p.error, button.pill')].find((el) =>
    (el.textContent || '').trim().includes(${JSON.stringify(NOTE_SENTENCE)}));
  const tab = [...document.querySelectorAll('button.tab')].find((b) =>
    (b.textContent || '').trim().startsWith('Settings'));
  const titles = [...document.querySelectorAll('.group-title')];
  const title = titles.find((el) => (el.textContent || '').trim() === 'Where the app writes');
  const line = title ? title.nextElementSibling : null;
  return {
    title: document.title,
    hasApp: !!document.querySelector('#app') && document.querySelector('#app').children.length > 0,
    noteShown: !!note,
    noteTitle: note ? note.getAttribute('title') : null,
    settingsTab: !!tab,
    recordFound: !!title,
    recordText: line ? (line.textContent || '').trim() : null,
    recordClass: line ? line.className : null,
    recordTip: line ? line.getAttribute('title') : null,
    groupTitles: titles.map((t) => (t.textContent || '').trim()),
  };
})()`;

const OPEN_SETTINGS = `(() => {
  const tab = [...document.querySelectorAll('button.tab')].find((b) =>
    (b.textContent || '').trim().startsWith('Settings'));
  if (!tab) return { ok: false };
  tab.click();
  return { ok: true };
})()`;

/** Which screen the page is on. Opening a vault through the app's own commands does not tell the
 *  front end anything — the real path is UnlockView calling `refresh()` after `unlock` — so the
 *  probe reloads the page, the same way `tools\suggest-real-press-probe.js` does, and then asks the
 *  page which screen it drew. `library` is the tabs; `locked` is the passphrase box. */
const SCREEN = `(() => ({
  library: [...document.querySelectorAll('.tabs button')].map((b) => (b.textContent || '').trim()),
  // #pw exists on both screens; the second passphrase box and the folder field only exist while a
  // vault is being created or re-attached. Naming them is what makes "which screen" a real answer.
  setup: !!document.querySelector('#pw2') || !!document.querySelector('#vault-dir'),
  locked: !!document.querySelector('#pw') && !document.querySelector('#pw2') && !document.querySelector('#vault-dir'),
  title: document.title,
}))()`;

async function waitScreen(cdp, which, ms) {
  const until = Date.now() + ms;
  let last = null;
  while (Date.now() < until) {
    try {
      last = await cdp.ev(SCREEN);
      if (which === 'library' && last.library.length) return last;
      if (which === 'locked' && last.locked) return last;
    } catch {
      /* the context is mid-reload */
    }
    await sleep(400);
  }
  return null;
}

/** Reloads the page the way the other UI probes do. A reload is not the app failing: the front end
 *  re-reads `app_status` on mount, which is how a vault opened by command becomes a screen. */
async function reload(cdp) {
  try {
    await cdp.send('Page.reload', { ignoreCache: true });
  } catch {
    /* the context goes away mid-reload, which is the point */
  }
  await sleep(2500);
}

function namesOf(dir) {
  if (!fs.existsSync(dir)) return [];
  return fs
    .readdirSync(dir, { withFileTypes: true })
    .map((e) => `${e.name}${e.isDirectory() ? '\\' : ''}`)
    .sort();
}

async function waitForFolder(dir, ms) {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    if (fs.existsSync(dir)) return true;
    await sleep(250);
  }
  return false;
}

function removeScratch(why) {
  try {
    fs.rmSync(SCRATCH, { recursive: true, force: true, maxRetries: 20, retryDelay: 500 });
    return 'removed';
  } catch (e) {
    return `not removed (${why}: ${e && e.message ? e.message : e})`;
  }
}

async function main() {
  guardScratch();
  if (!fs.existsSync(EXE)) throw new Error(`no exe at ${EXE}`);
  assertFreshExe();
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });

  console.log(`app-data folder name (from app_dirs.rs): ${APP_DATA_DIR}`);
  console.log(`identifier (from tauri.conf.json): ${IDENTIFIER}`);
  console.log(`system folder tauri would default to: ${SYSTEM_DATA || 'LOCALAPPDATA is not set here'}`);
  console.log(`failure sentence (from AppDataNote.svelte): ${NOTE_SENTENCE}`);
  console.log(`scratch before start: ${removeScratch('start of run')}`);

  const problems = [];
  const notMeasured = [];

  for (const d of [RUNNABLE, BLOCKED]) fs.mkdirSync(d, { recursive: true });
  for (const d of [RUNNABLE, BLOCKED]) fs.copyFileSync(EXE, path.join(d, 'GoonFlow.exe'));
  // The blocked shape puts a **file** where the app wants its folder: the same refusal
  // `app_dirs::decide` has to answer in the Rust test, made on a real folder with a real app.
  fs.writeFileSync(path.join(BLOCKED, APP_DATA_DIR), 'in the way of the folder the app wants');

  const sysBefore = dirStats(SYSTEM_DATA);
  const sysEbwebBefore = dirStats(SYSTEM_DATA ? path.join(SYSTEM_DATA, 'EBWebView') : 'nowhere');
  console.log('');
  console.log(describe('system folder before any run', sysBefore));
  console.log(describe('system EBWebView before any run', sysEbwebBefore));

  // ---------- shape A: the app folder can be written ----------
  const portA = await freePort();
  const startA = Date.now();
  const procA = launch(RUNNABLE, portA);
  let winA = null;
  const profileA = path.join(RUNNABLE, APP_DATA_DIR, 'EBWebView');
  let profileAppeared = false;
  let statusA = null;
  let settingsA = null;
  try {
    const cdp = await attach(portA);
    console.log(`\nshape A: page ${cdp.url} pid ${procA.pid} (devtools :${portA})`);
    profileAppeared = await waitForFolder(profileA, 20000);
    statusA = (await cdp.ev(inv('app_status'))).ok;
    winA = await cdp.ev(READ_WINDOW);
    console.log(`screen before any vault: ${JSON.stringify(await cdp.ev(SCREEN))}`);
    const opened = await cdp.ev(OPEN_VAULT(path.join(RUNNABLE, 'vault')));
    if (!opened || !opened.unlocked) problems.push('shape A: the scratch vault would not open');
    else {
      await reload(cdp);
      const screen = await waitScreen(cdp, 'library', 20000);
      if (!screen) problems.push('shape A: the library never appeared after the scratch vault opened, so the Settings line could not be read');
      else {
        console.log(`screen after the vault: ${JSON.stringify(screen)}`);
        await cdp.ev(OPEN_SETTINGS);
        await sleep(1000);
        settingsA = await cdp.ev(READ_WINDOW);
        if (settingsA) {
          console.log(
            `Settings line: class ${JSON.stringify(settingsA.recordClass)}, text ${JSON.stringify(settingsA.recordText)}`,
          );
          console.log(`Settings tip: ${JSON.stringify(settingsA.recordTip)}`);
          console.log(`top bar while unlocked: failure line shown ${settingsA.noteShown}`);
        }
      }
    }
    cdp.close();
  } finally {
    procA.kill();
  }
  await sleep(2500);
  const sysAfterA = dirStats(SYSTEM_DATA);
  const ebwebA = dirStats(profileA);
  const appDataA = dirStats(path.join(RUNNABLE, APP_DATA_DIR));

  console.log('\n=== shape A — the app folder can be written ===');
  console.log(`app_status.appData: ${JSON.stringify(statusA && statusA.appData)}`);
  console.log(`window: title ${JSON.stringify(winA && winA.title)}, #app children ${winA && winA.hasApp}`);
  console.log(describe(`${APP_DATA_DIR} in the app folder`, appDataA));
  console.log(describe('EBWebView under it', ebwebA));
  console.log(describe('system folder after shape A', sysAfterA));
  console.log(`app folder holds: ${namesOf(RUNNABLE).join(' ')}`);

  if (!statusA) problems.push('shape A: the window never answered app_status, so its own claim is unknown');
  if (!winA || !winA.hasApp || !winA.title || /hmmm|can't reach|error/i.test(winA.title)) {
    problems.push(`shape A: the window did not render the app with a brand-new profile (title ${JSON.stringify(winA && winA.title)})`);
  }
  if (!profileAppeared || !ebwebA.exists) {
    problems.push(`shape A: no EBWebView under ${path.join(RUNNABLE, APP_DATA_DIR)}, so the profile did not move into the app folder`);
  }
  if (ebwebA.exists && ebwebA.files < 5) {
    problems.push(`shape A: ${ebwebA.files} files in the profile folder — a browser profile is not made of a handful of files`);
  }
  if (statusA) {
    const d = statusA.appData;
    if (!d) problems.push('shape A: app_status carried no appData field');
    else {
      const claimed = path.resolve(d.path);
      const real = path.resolve(path.join(RUNNABLE, APP_DATA_DIR));
      if (!d.inside) problems.push(`shape A: the app says its data is not inside its own folder (${JSON.stringify(d)})`);
      if (d.reason !== null) problems.push(`shape A: the app states a reason for a folder it did use: ${JSON.stringify(d.reason)}`);
      if (claimed.toLowerCase() !== real.toLowerCase()) {
        problems.push(`shape A: the app names ${claimed}, which is not the folder beside its own exe (${real})`);
      }
      if (ebwebA.exists && !path.resolve(ebwebA.newestFile || profileA).toLowerCase().startsWith(real.toLowerCase())) {
        problems.push(`shape A: the newest profile file is outside the folder the app named`);
      }
    }
  }
  if (sysAfterA.exists) {
    if (sysBefore.exists && sysAfterA.newest > startA + 1000) {
      problems.push(
        `shape A: ${SYSTEM_DATA} was written during the run (newest ${new Date(sysAfterA.newest).toISOString()}, run started ${new Date(startA).toISOString()}), so the app still used the system folder`,
      );
    }
    if (!sysBefore.exists) {
      problems.push(`shape A: ${SYSTEM_DATA} did not exist before the run and exists after it (${sysAfterA.files} files), so the fallback folder was created anyway`);
    }
  } else if (!sysBefore.exists) {
    console.log(`note: ${SYSTEM_DATA} is absent before and after shape A — nothing was ever written there on this box`);
  }
  if (settingsA) {
    if (!settingsA.recordFound) {
      problems.push(`shape A: Settings has no "Where the app writes" group (titles: ${JSON.stringify(settingsA.groupTitles)})`);
    } else {
      if (settingsA.recordText !== statusA.appData.path) {
        problems.push(`shape A: the Settings line reads ${JSON.stringify(settingsA.recordText)}, the app claims ${JSON.stringify(statusA.appData.path)}`);
      }
      if (settingsA.recordClass !== 'hint') {
        problems.push(`shape A: the Settings line is class ${JSON.stringify(settingsA.recordClass)} while the data did stay in the app folder`);
      }
    }
    if (settingsA.noteShown) problems.push('shape A: the failure line is on the page although the data stayed in the app folder');
  } else if (statusA) problems.push('shape A: the Settings panel could not be read');
  if (winA && winA.noteShown) problems.push('shape A: the failure line is on the page before the vault was even opened');

  // ---------- shape B: the app folder cannot be written ----------
  const portB = await freePort();
  const startB = Date.now();
  const procB = launch(BLOCKED, portB);
  let statusB = null;
  let lockedB = null;
  let settingsB = null;
  // true = the page noticed the lock on its own, false = only a reload got it there, null = never got there
  let lockNotice = null;
  try {
    const cdp = await attach(portB);
    console.log(`\nshape B: page ${cdp.url} pid ${procB.pid} (devtools :${portB})`);
    statusB = (await cdp.ev(inv('app_status'))).ok;
    const before = await cdp.ev(READ_WINDOW);
    console.log(`screen before any vault: ${JSON.stringify(await cdp.ev(SCREEN))}`);
    console.log(`window before the vault: title ${JSON.stringify(before.title)}, failure line shown ${before.noteShown}`);
    if (before.noteShown) console.log(`create-screen tip: ${JSON.stringify(before.noteTitle)}`);
    // The refusal happened before the window opened, so the first screen the user ever sees is the
    // first place it can be said. A vault does not exist yet here, and there is no Settings panel.
    if (!before.noteShown) {
      problems.push(`shape B: the create screen says nothing although ${APP_DATA_DIR} was refused before the window opened`);
    }
    if (before.noteShown && !(before.noteTitle || '').includes(APP_DATA_DIR)) {
      problems.push(`shape B: the create-screen line does not name the folder that failed: ${JSON.stringify(before.noteTitle)}`);
    }
    const opened = await cdp.ev(OPEN_VAULT(path.join(BLOCKED, 'vault')));
    if (!opened || !opened.unlocked) problems.push('shape B: the scratch vault would not open');
    else {
      await reload(cdp);
      const screen = await waitScreen(cdp, 'library', 20000);
      if (!screen) problems.push('shape B: the library never appeared after the scratch vault opened');
      else {
        await cdp.ev(OPEN_SETTINGS);
        await sleep(1000);
        settingsB = await cdp.ev(READ_WINDOW);
      }
      // Locks the way the panic key does: from Rust, without the page asking. The front end is
      // supposed to notice, and the failure line has to be on the screen that follows.
      await cdp.ev(inv('lock'));
      let noticed = await waitScreen(cdp, 'locked', 8000);
      lockNotice = !!noticed;
      if (!noticed) {
        await reload(cdp);
        noticed = await waitScreen(cdp, 'locked', 20000);
      }
      if (noticed) {
        console.log(`screen after the lock: ${JSON.stringify(noticed)}`);
        lockedB = await cdp.ev(READ_WINDOW);
      }
    }
    cdp.close();
  } finally {
    procB.kill();
  }
  await sleep(2500);
  const sysAfterB = dirStats(SYSTEM_DATA);
  const sysEbwebAfterB = dirStats(SYSTEM_DATA ? path.join(SYSTEM_DATA, 'EBWebView') : 'nowhere');
  const appDataB = path.join(BLOCKED, APP_DATA_DIR);

  console.log('\n=== shape B — the app folder cannot be written ===');
  console.log(`app_status.appData: ${JSON.stringify(statusB && statusB.appData)}`);
  console.log(`${APP_DATA_DIR} in the blocked folder is a ${fs.existsSync(appDataB) ? (fs.statSync(appDataB).isDirectory() ? 'FOLDER (the block did not hold)' : 'file, still in the way') : 'nothing'}`);
  console.log(describe('system folder after shape B', sysAfterB));
  console.log(describe('system EBWebView after shape B', sysEbwebAfterB));
  if (settingsB) {
    console.log(`Settings line: class ${JSON.stringify(settingsB.recordClass)}, text ${JSON.stringify(settingsB.recordText)}`);
    console.log(`Settings tip: ${JSON.stringify(settingsB.recordTip)}`);
    console.log(`top bar while unlocked: failure line shown ${settingsB.noteShown}`);
  }
  if (lockedB) console.log(`lock screen: failure line shown ${lockedB.noteShown}, tip ${JSON.stringify(lockedB.noteTitle)}`);

  if (!statusB) problems.push('shape B: the window never answered app_status');
  if (fs.existsSync(appDataB) && fs.statSync(appDataB).isDirectory()) {
    problems.push(`shape B: ${appDataB} became a folder, so the blocked path was not refused`);
  }
  if (statusB) {
    const d = statusB.appData;
    if (!d) problems.push('shape B: app_status carried no appData field');
    else {
      if (d.inside) problems.push(`shape B: the app claims its data is inside its own folder although ${APP_DATA_DIR} is a file in the way: ${JSON.stringify(d)}`);
      if (!d.reason || !d.reason.includes(APP_DATA_DIR)) {
        problems.push(`shape B: the reason does not name the folder that failed: ${JSON.stringify(d.reason)}`);
      }
      if (SYSTEM_DATA && path.resolve(d.path).toLowerCase() !== path.resolve(SYSTEM_DATA).toLowerCase()) {
        problems.push(`shape B: the app names ${d.path}, not the folder tauri defaults to (${SYSTEM_DATA})`);
      }
    }
  }
  if (lockNotice !== null) {
    console.log(
      lockNotice
        ? 'note: shape B reached the lock screen on its own — the page noticed the lock the panic key would make'
        : 'note: shape B only reached the lock screen after a page reload — the page did not notice that lock',
    );
  }
  if (!lockedB) {
    notMeasured.push('shape B never reached the lock screen, so the failure line there is unread on this build');
  } else if (!lockedB.noteShown) {
    problems.push(`shape B: the lock screen shows nothing although the app says its data left its folder (${JSON.stringify(statusB && statusB.appData)})`);
  } else if (lockedB.noteTitle && !lockedB.noteTitle.includes(APP_DATA_DIR)) {
    problems.push(`shape B: the lock-screen line's tip does not name the folder that failed: ${JSON.stringify(lockedB.noteTitle)}`);
  }
  if (settingsB) {
    if (!settingsB.recordFound) problems.push('shape B: Settings has no "Where the app writes" group');
    else {
      if (settingsB.recordClass !== 'error') {
        problems.push(`shape B: the Settings line is class ${JSON.stringify(settingsB.recordClass)}, not the failure class, while the data is outside the app folder`);
      }
      if (statusB && settingsB.recordText !== statusB.appData.path) {
        problems.push(`shape B: the Settings line reads ${JSON.stringify(settingsB.recordText)}, the app claims ${JSON.stringify(statusB.appData.path)}`);
      }
    }
    if (!settingsB.noteShown && !lockedB) problems.push('shape B: neither the Settings line nor the lock screen says the data left the folder');
  }
  // Where the profile really went in the fallback case. This is the card's own folder, on this
  // machine, written by the app itself — the probe only reads it.
  if (!SYSTEM_DATA) {
    notMeasured.push("LOCALAPPDATA is not set here, so the fallback folder could not be checked");
  } else if (!sysEbwebAfterB.exists) {
    problems.push(`shape B: no EBWebView under ${SYSTEM_DATA}, so the fallback did not put the profile where the app said it would`);
  } else if (!(sysEbwebAfterB.newest > startB)) {
    problems.push(
      `shape B: nothing in ${path.join(SYSTEM_DATA, 'EBWebView')} was written during the run (newest ${new Date(sysEbwebAfterB.newest).toISOString()}, run started ${new Date(startB).toISOString()}), so the profile the fallback uses is not the one that was opened`,
    );
  }

  console.log('');
  console.log(describe('system folder at the end', sysAfterB));
  console.log(describe('system EBWebView at the end', sysEbwebAfterB));
  if (SYSTEM_DATA) {
    console.log(`note: this probe does not delete ${SYSTEM_DATA} — it was there before, or the app made it, and a browser profile is not the probe's to destroy`);
  }
  console.log(`scratch at the end: ${removeScratch('after both shapes')}`);

  for (const p of problems) console.log(`PROBLEM ${p}`);
  for (const n of notMeasured) console.log(`NOT MEASURED ${n}`);
  if (problems.length) return 1;
  if (notMeasured.length) return EXIT_NOT_MEASURED;
  console.log('\nOK: the profile is created under the app folder, the system folder does not move, and a folder that cannot be written is refused out loud.');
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
