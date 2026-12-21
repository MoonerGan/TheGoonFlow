// The #73 bulk *Store* button (select mode), measured live before, during and after a
// Stop: real exe, real WebView2, real (throwaway) vault, real clicks, and a loopback host
// that trickles its body so one item is genuinely in flight when Stop is pressed.
//
// Why: the button's busy state is *derived* state, and a Rust test cannot see it. The
// defect this probe exists to keep fixed: `jobState("store")` answers "cancelled" for a
// job that ended cancelled too, and the backend keeps finished rows in its snapshot until
// some unrelated job prunes them (KEEP_FINISHED, jobs.rs). So an earlier version of this
// button read `storing || jobState("store") === "cancelled"` into both `disabled` and the
// label, and one press of Stop cost the user the button for the rest of the session -
// disabled, and reading "Storing..." with nothing running. That is a lockout and a wrong
// verdict at once (DEVELOPMENT invariant 24). Only a live page can show the three readings
// that matter: armed before, honestly busy during, armed again after.
//
// What it asserts, in the page:
//   * before      - enabled, text exactly "Store";
//   * during      - disabled, text the running word, and a live strip row for the job;
//   * after Stop  - disabled, text the stopping word, while the job is still unfinished,
//                   with the fixture host's own evidence that the second item's body was
//                   mid-stream when Stop landed;
//   * after run   - enabled again, text exactly "Store", taken at the only moment it
//                   can honestly be taken: the ledger row is finished, the run has answered
//                   once in the toast stack, and the view's own invoke has returned (until
//                   then the button is honestly busy with that request);
//   * past its 12 s - still enabled and still exactly "Store" after that answer has
//                   left the screen by itself, while `list_jobs` still holds the
//                   cancelled-and-finished row the old derivation read as busy for the rest of
//                   the session; and that old rule, evaluated live on the row still in the
//                   ledger, says busy here while the button says armed - the divergence is
//                   measured, not asserted;
//   * examination - a 3 000-row selection whose classification spans seconds: armed before,
//                   "Examining..." with a real done/total and a reachable Stop while it
//                   classifies, "stopping..." after Stop, then armed again with the answer it
//                   gave - a line that says stopped, and behind it the sentence naming how
//                   many rows it examined, how many it did not, and never claiming anything
//                   was stored or that there was "nothing to store".
//
// #88 is what the last two readings are about: a finished run answers once, in the toast
// stack, and only with a line. Its sentence, and one row per item the batch left with a
// note, exist on screen only inside that line's click. The strip keeps unfinished work and
// nothing else, so this probe reads the answer by clicking it - that is the only way the
// text it asserts is ever drawn.
//
// The second case (#73, second round): the **examination** is a job. Chunking the
// classification so the vault mutex is held only ~100 rows at a time made the pass
// interruptible, and it also made a 100 000-row selection take tens of seconds before a
// byte is asked for (measured both profiles, TESTING item 54). So the run now opens its
// strip row before it looks at anything, and the pass is Stop-able. Measured here with a
// 3 000-row fixture: the readings before the press, during the examination (real done/total,
// a live Stop, and a button that says `Examining...`, not `Storing...`), and the sentence a
// Stop inside the examination produces - which must name what it examined and must never
// read `nothing to store`.
//
// Safety: the exe runs as a copy under %TEMP%\goon-bulk-store-probe with its own vault
// folder and a throwaway passphrase; the probe checks twice that this is the only vault it
// can reach (the path it builds, then `app_status.vaultRoot` after unlocking) and refuses
// to run otherwise. Every url it stores points at 127.0.0.1 (DEVELOPMENT section 4 item
// 30): the fixture host is this process's own server, and nothing leaves the machine.
//
// It closes GoonFlow before starting its own copy, and that is safe only because it first
// asks `tools/probe-guard.js` whether any GoonFlow on the box lives outside its scratch
// folder - the release artifact and a debug build share the image name `GoonFlow.exe`, so
// `taskkill /IM GoonFlow.exe` would close a session that is not this probe's, including one
// under a field round. **The probe refuses to run in that case** and prints the pid and path
// of the instance it did not start; `--kill-foreign` is the operator saying out loud that it
// is theirs to close. Same refusal as `tools/filter-ui-probe.js` got in #80, and the same
// single implementation on purpose. It still stops running instances once it has decided
// they are all its own, because the single-instance plugin would otherwise hand the copy off
// instead of opening a window of its own.
//
// Build: probes the **debug** build of the tree it lives in, so the frontend baked into the
// exe must be the one under test; it refuses to run if the exe is older than anything under
// apps/desktop/src or apps/desktop/dist.
//
// House note: the page-side scripts are template literals, so a backtick inside one of
// their comments is a syntax error, not a comment. `node --check tools/bulk-store-probe.js`
// after any edit here.
//
//   cargo build -p goonflow-desktop          # after npm run build in apps\desktop
//   node tools/bulk-store-probe.js                    # run and check the tracked report
//   node tools/bulk-store-probe.js --write-report     # regenerate docs/probes/...md
//   node tools/bulk-store-probe.js --keep             # leave the scratch folder alone
//   node tools/bulk-store-probe.js --kill-foreign     # close an instance this probe did not
//                                                     # start (say it out loud; there is no
//                                                     # default that does it for you)
//   node tools/bulk-store-probe.js --exam-rows=2000   # how many rows the examination case
//                                                     # seeds (>= 100, one hold is 100 rows);
//                                                     # the report prints the number it used
//
// Exit codes: 0 every case passed and the tracked report reproduced; 1 a case broke, the
// report did not reproduce, or the probe itself failed; 4 **not measured** - it refused
// before anything started (a foreign GoonFlow, or a process list `tools/probe-guard.js`
// could not read). 4 is the house vocabulary of `tools\check-report.ps1` (#80: 0 passed,
// 1 failed, 4 not measured) that `verify-artifact.ps1` reads as NOT MEASURED, and it is the
// same code `tools/filter-ui-probe.js` exits for the same refusal: a refusal says nothing
// about the app, so it must not arrive as this probe's 1.
const { spawn, execSync } = require('child_process');
const fs = require('fs');
const http = require('http');
const net = require('net');
const os = require('os');
const path = require('path');
const { assertNoForeignInstance, EXIT_NOT_MEASURED } = require('./probe-guard');

const REPO = path.resolve(__dirname, '..');
const EXE = path.join(REPO, 'target/debug/GoonFlow.exe');
const SCRATCH = path.join(os.tmpdir(), 'goon-bulk-store-probe');
const MEDIA = path.join(SCRATCH, 'media');
const VAULT = path.join(SCRATCH, 'vault');
const PASSPHRASE = 'bulk-store-probe-throwaway-not-a-real-one';
const REPORT = path.join(REPO, 'docs/probes/bulk-store-probe.md');
/** How long a finished run's answer stays on screen (12 s: `answerJob` in
 *  activity.svelte.ts). The "after" reading is taken past it, because that is the window
 *  where the screen says nothing about the job while the backend ledger still holds the
 *  row. (#88 moved the finished job off the strip and into the stack; the number is the
 *  same, the thing it measures is not.) */
const TOAST_TTL_MS = 12_000;

/** A detail row reads `item title <em dash> reason`; this drops the title, because the
 *  tracked report prints no titles. The split is at the first em dash only - a reason has
 *  its own em dash in it. */
const stripTitle = (l) => {
  const at = l.indexOf('\u2014');
  return at < 0 ? l : l.slice(at + 1).trim();
};

// ---------- the vault guard, before anything else can happen ----------
/** The one scratch folder this probe may touch, checked at module load so a mistyped edit
 *  cannot quietly aim it at a real library. Exact equality with `<temp>/goon-bulk-store-
 *  probe`: a guard that always fails is as useless as one that never fires (on Windows the
 *  temp dir is itself inside AppData), and a list of "looks like a profile" markers is what
 *  the first version of the other probe's guard got wrong. */
function guardScratch() {
  const want = path.join(os.tmpdir(), 'goon-bulk-store-probe');
  if (path.resolve(SCRATCH) !== path.resolve(want)) {
    throw new Error(`refusing to run: scratch folder is ${SCRATCH}, expected ${want}`);
  }
}

/** The debug exe must be newer than the frontend it shows: the assets are baked in, so a
 *  stale build quietly measures the previous change's markup. */
function assertFreshExe() {
  const exeTime = fs.statSync(EXE).mtimeMs;
  let newest = 0;
  let newestFile = '';
  const walk = (dir) => {
    if (!fs.existsSync(dir)) return;
    for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
      const f = path.join(dir, e.name);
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
  walk(path.join(REPO, 'apps/desktop/src'));
  walk(path.join(REPO, 'apps/desktop/dist'));
  if (newest > exeTime) {
    throw new Error(
      `${EXE} is older than ${newestFile}; rebuild it (npm run build in apps\\desktop, then cargo build -p goonflow-desktop) before probing the UI`,
    );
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
/** A `ftyp` box and nothing else: the shape the video vault path already accepts in this
 *  crate's unit tests. Two of these are imported so the grid has two rows; the *bytes the
 *  store fetches* come from the loopback host, not from these files. */
function writeStubVideo(file) {
  const body = Buffer.from([
    0x00, 0x00, 0x00, 0x18, 0x66, 0x74, 0x79, 0x70, 0x69, 0x73, 0x6f, 0x6d, 0x00, 0x00, 0x00,
    0x00, 0x69, 0x73, 0x6f, 0x6d, 0x00, 0x00, 0x00, 0x00,
  ]);
  fs.writeFileSync(file, body);
  return body.length;
}

/**
 * The loopback host, and the whole point of the timing: `/fast.mp4` answers with a body in
 * three short pieces, `/slow.mp4` dribbles one piece a second for a dozen seconds. So a
 * run over two applicable rows stores the first one and then sits with the second one's
 * body mid-stream - which is the only situation where "is the button honestly reporting
 * what is happening" can be read at all. Chunked (no Content-Length), `Connection: close`,
 * 127.0.0.1 only.
 *
 * The host also keeps the evidence for the "during" assertion: how many pieces it managed
 * to write, and whether the client hung up before the body ended (write error / early
 * close). A Stop that lands while nothing is in flight would prove nothing.
 */
function serveTrickle() {
  const state = {
    port: 0,
    hits: {},
    slowChunks: 0,
    slowStarted: false,
    slowDone: false,
    slowAbandoned: false,
    requests: 0,
  };
  const srv = http.createServer(async (req, res) => {
    const route = (req.url || '/').split('?')[0];
    state.requests += 1;
    state.hits[route] = (state.hits[route] || 0) + 1;
    if (route === '/fast.mp4' || route === '/slow.mp4') {
      res.writeHead(200, { 'Content-Type': 'video/mp4', Connection: 'close' });
      // the client hangs up when the job is cancelled: that is the evidence this probe
      // wants, not an error to report, so the socket's own error is swallowed here
      res.on('error', () => {});
      const chunk = Buffer.from([0x00, 0x00, 0x00, 0x08, 0x66, 0x74, 0x79, 0x70]);
      const pieces = route === '/fast.mp4' ? 3 : 12;
      const gap = route === '/fast.mp4' ? 120 : 1000;
      if (route === '/slow.mp4') state.slowStarted = true;
      let written = 0;
      for (let i = 0; i < pieces; i += 1) {
        try {
          res.write(chunk);
        } catch {
          break;
        }
        if (route === '/slow.mp4') state.slowChunks += 1;
        written += 1;
        if (res.destroyed) break;
        if (i < pieces - 1) await new Promise((r) => setTimeout(r, gap));
      }
      if (route === '/slow.mp4' && written === pieces) state.slowDone = true;
      if (route === '/slow.mp4' && written < pieces) state.slowAbandoned = true;
      if (!res.destroyed) res.end();
      return;
    }
    res.writeHead(404, { 'Content-Type': 'text/plain', Connection: 'close' });
    res.end('no such file');
  });
  srv.on('clientError', () => {
    /* the client hung up when the job was cancelled; that is the evidence, not a fault */
    state.slowAbandoned = true;
  });
  return new Promise((resolve, reject) => {
    srv.once('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      state.port = srv.address().port;
      state.close = () => srv.close();
      resolve(state);
    });
  });
}

// ---------- page-side scripts ----------
const SNAP = `
  const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : null);
  // The button is found by what it says, inside the view toolbar: that label *is* the
  // thing under test, so pinning a private class here would measure less than the user sees.
  const storeButton = () =>
    [...document.querySelectorAll('.view-toolbar button')].find((b) =>
      /^(store|storing\\u2026|stopping\\u2026|examining\\u2026|storing\\.\\.\\.|stopping\\.\\.\\.|examining\\.\\.\\.)$/i.test(
        text(b) || ''
      )
    );
  const snap = () => {
    const b = storeButton();
    const rows = [...document.querySelectorAll('.activity-row')].map((r) => ({
      text: text(r),
      // the strip's own pieces, read apart: one row's plain text runs label + note + current
      // together and reads as nonsense ("bulk store: stopping... stopping... <title>"), so the
      // report prints the three parts the strip actually renders.
      label: text(r.querySelector('strong')),
      note: text(r.querySelector('.hint')),
      current: text(r.querySelector('.activity-current')),
      hasStop: !!r.querySelector('button.danger'),
    }));
    // #88: a finished run answers once, as a short line, and the sentence plus the per-item
    // rows exist on screen only inside that line's click. The strip keeps unfinished work
    // and nothing else, so a finished job that still has a strip row is a defect.
    const lines = [...document.querySelectorAll('.toasts .toast')].map((el) => ({
      label: text(el.querySelector('.toast-text')),
      clickable: el.title === 'show details',
    }));
    return {
      button: b ? text(b) : null,
      disabled: b ? b.disabled === true : null,
      strip: rows,
      toasts: lines,
      // the newest answer of this kind: two runs can answer inside one toast's lifetime,
      // and the reading taken after a press is about the run that just ended
      answer: lines.filter((t) => /^bulk store/i.test(t.label || '')).at(-1) ?? null,
      // What the open modal holds, verbatim: empty until a line is clicked, because
      // clicking is the only way this text is ever drawn.
      detail: [...document.querySelectorAll('.toast-modal .modal .modal-detail li')].map(text),
      // What the open modal offers, read as labels: the modal must not present two
      // buttons whose difference is invisible on screen (#88 kick-back).
      modalActions: [...document.querySelectorAll('.toast-modal .modal-actions button')].map(text),
      hint: text(document.querySelector('.view-toolbar .hint')),
    };
  };
`;
const withSnap = (expr) => `(() => { ${SNAP}\n return (${expr}); })()`;

const PAGE = {
  /** Throwaway vault, the two stub videos through the app's own importer, then one remote
   *  source each from the fixture host - and the importer's `local` source removed, so what
   *  the run has to work on really is a byte pull over the loopback socket.
   *
   *  Which item gets which route is decided from `search_item_ids` itself: that is the order
   *  *Select all* hands the batch, so the fast row is the one the loop reaches first and the
   *  slow row is left with a "not attempted" boundary to name. */
  setup: (dir, phrase, paths, base) => `(async () => {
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
    const status = await inv('app_status', {});
    const imported = await inv('import_video_files', { paths: ${JSON.stringify(paths)} });
    // the order the batch will be handed, straight from the command *Select all* uses
    const order = await inv('search_item_ids', { view: 'media', query: null });
    const routes = ['/fast.mp4', '/slow.mp4'];
    const items = [];
    for (let i = 0; i < order.length && i < routes.length; i += 1) {
      const id = order[i];
      const url = ${JSON.stringify(base)} + routes[i];
      const added = await inv('add_source', { itemId: id, url });
      const detail = await inv('get_item', { id });
      const local = (detail.sources || []).filter((s) => s.site === 'local');
      for (const s of local) await inv('remove_source', { itemId: id, sourceId: s.id });
      const after = await inv('get_item', { id });
      const srcs = after.sources || [];
      items.push({
        position: i,
        route: routes[i],
        title: after.title,
        sources: srcs.map((s) => s.site + ' ' + s.url),
        // exactly one fixture-host source and no local one left: the row is a byte pull
        clean:
          srcs.length === 1 &&
          srcs.some((s) => s.url.indexOf(${JSON.stringify(base)}) === 0) &&
          !srcs.some((s) => s.site === 'local'),
        added: String(added),
      });
    }
    return { unlocked, vaultRoot: status.vaultRoot, imported: imported.imported, order, items };
  })()`,

  /** The media tab, and the grid on screen. */
  open: `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.trim() : '');
    let tab = null;
    for (let i = 0; i < 40 && !tab; i += 1) {
      tab = [...document.querySelectorAll('.tabs button')].find((b) => /media/i.test(text(b)));
      if (!tab) await sleep(400);
    }
    if (!tab) return { err: 'still no media tab' };
    if (!/active/.test(tab.className)) { tab.click(); await sleep(600); }
    for (let i = 0; i < 40 && !document.querySelector('.query-box'); i += 1) await sleep(300);
    if (!document.querySelector('.query-box')) return { err: 'no query box on the media view' };
    for (let i = 0; i < 40 && !document.querySelector('button.tile'); i += 1) await sleep(300);
    return { tiles: document.querySelectorAll('button.tile').length };
  })()`,

  /** Select mode and then *Select all* - the real user path, so the id set the batch acts on
   *  is the one the view builds from `search_item_ids`, not one this probe invented. `want` is
   *  the size the hint has to reach: the toolbar's own number, read off the page. */
  selectAll: (want) => `(async () => {
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
    const bar = [...document.querySelectorAll('.view-toolbar button')];
    const pick = bar.find((b) => /^select\\u2026$/i.test(text(b)) || /^select\\.\\.$/i.test(text(b)) || /^\\d+ selected$/i.test(text(b)));
    const selectModeOn = !![...document.querySelectorAll('.view-toolbar button')].find((b) => /^select all$/i.test(text(b)));
    if (!selectModeOn) {
      if (!pick) return { err: 'no Select... control in the toolbar; buttons=' + bar.map(text).join('|') };
      pick.click();
      await sleep(300);
    }
    const all = [...document.querySelectorAll('.view-toolbar button')].find((b) => /^select all$/i.test(text(b)));
    if (!all) return { err: 'no Select all control after entering select mode' };
    all.click();
    const wantHint = ${JSON.stringify(String(want))} + ' selected';
    for (let i = 0; i < 60; i += 1) {
      const hint = [...document.querySelectorAll('.view-toolbar .hint')].map(text).find((t) => /^\\d+ selected$/.test(t));
      if (hint === wantHint) break;
      await sleep(200);
    }
    const shown = [...document.querySelectorAll('.view-toolbar .hint')].map(text).find((t) => /^\\d+ selected$/.test(t));
    return { hint: shown || 'no N-selected hint; saw ' + [...document.querySelectorAll('.view-toolbar .hint')].map(text).join('|') };
  })()`,

  /** Seed a bigger selection through the app's own importer, then report the size of the
   *  match set from `search_item_ids` - the same command *Select all* reads, so the number
   *  the second case asserts against is the backend's, not this file's. The paths are never
   *  written to disk: an imported video is tracked as a path, not copied in (D13), so these
   *  rows are exactly the "clip whose file is not there" shape. */
  importVideos: (paths) => `(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const r = await inv('import_video_files', { paths: ${JSON.stringify(paths)} });
    const ids = await inv('search_item_ids', { view: 'media', query: null });
    return { imported: r.imported, skipped: r.skipped, matched: ids.length };
  })()`,

  /** The backend ledger on its own - a reading, never a driving move: every action in this
   *  probe is a DOM click. */
  jobs: `(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    return { jobs: await inv('list_jobs', {}) };
  })()`,

  /** One sample: what the page says (button, strip, report line) read in the same instant as
   *  what the ledger says. The whole finding lives in the gap between those two, so they are
   *  always taken together. */
  snapJobs: `(async () => {
    const inv = (c, a) => window.__TAURI_INTERNALS__.invoke(c, a || {}, {});
    const st = snap();
    const jobs = await inv('list_jobs', {});
    const stores = jobs.filter((x) => x.kind === 'store');
    // the row that matters is the one still running; with nothing of this kind running, it is
    // the newest one (case 2 leaves a finished examination row in the ledger behind it)
    return { ...st, jobs, job: stores.find((x) => !x.finished) || stores.at(-1) || null };
  })()`,

  /** Open the toast that carries the run's answer (#88) and read what it holds. Its line
   *  is the run's own outcome words, so it is matched by the job it belongs to rather
   *  than spelled out: the sentence and the numbers behind it are the machine's own. */
  openAnswerDetail: () => `(async () => {
    ${SNAP}
    const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
    const all = [...document.querySelectorAll(".toasts .toast")];
    const isAnswer = (el) => /^bulk store/i.test(text(el.querySelector(".toast-text")) || "");
    const withDetails = all.filter((el) => isAnswer(el) && el.title === "show details");
    const hit = withDetails.at(-1);
    if (!hit) {
      return { err: "no toast carries the bulk store answer with its details; saw " + all.map((el) => text(el.querySelector(".toast-text")) + "[" + el.title + "]").slice(0, 6).join(" | ") };
    }
    hit.click();
    await sleep(400);
    return { ...snap(), clicked: text(hit.querySelector(".toast-text")) };
  })()`,

  /** Click the view's *Store* button (select mode), in the DOM, as a user presses it. */
  pressStore: `(async () => {
    ${SNAP}
    const b = storeButton();
    if (!b) return { err: 'no Store button to press' };
    if (b.disabled) return { err: 'the button was disabled before it was pressed' };
    b.click();
    return { ok: true };
  })()`,

  /** Click the activity strip's Stop for the bulk store row, in the DOM. */
  pressStop: `(async () => {
    const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
    const rows = [...document.querySelectorAll('.activity-row')];
    const row = rows.find((r) => /bulk store/i.test(text(r)));
    if (!row) return { err: 'no live bulk store row in the strip; rows=' + rows.map(text).join('|') };
    const btn = row.querySelector('button.danger');
    if (!btn) return { err: 'the bulk store row has no Stop button' };
    btn.click();
    return { ok: true, row: text(row) };
  })()`,
};

// Closes the answer modal as the user does, and when there is no Close control to press
// it says WHY in DOM truth: whether a modal element exists at all, what the stack holds
// now, and the modal's own markup. A bare 'no Close control' cannot be debugged from a
// log line; this can.
const CLOSE_MODAL_EVAL = `(() => {
  const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
  const modal = document.querySelector('.toast-modal');
  const b = [...document.querySelectorAll('.toast-modal .modal-actions button')].find((x) => /close/i.test(x.textContent || ''));
  if (!b) {
    const toasts = [...document.querySelectorAll('.toasts .toast')].map((x) => ({
      label: text(x.querySelector('.toast-text')),
      title: x.title,
    }));
    return {
      err:
        'the detail modal has no Close control; modal element present=' + !!modal +
        '; stack now: ' + JSON.stringify(toasts) +
        '; modal markup: ' + ((modal && modal.outerHTML) || 'none').slice(0, 400),
    };
  }
  b.click();
  return { ok: true };
})()`;

// ---------- the tracked evidence ----------
/** Rendered so a second run can be compared byte for byte. Machine-specific things are left
 *  out on purpose (paths, ports, pids, item ids, timings): "it reproduces" has to mean the
 *  app said the same thing, not that this machine was the same speed. The page's ellipsis
 *  (U+2026) is written as three dots here, and the report says so once. */
function renderReport(seen, facts) {
  const subs = [
    [SCRATCH, '<scratch>'],
    [VAULT, '<vault>'],
    [MEDIA, '<media>'],
    [REPO, '<repo>'],
    [facts.base || 'http://127.0.0.1:0', '<fixture>'],
  ];
  const scrub = (v) => {
    let s = typeof v === 'string' ? v : JSON.stringify(v);
    for (const [needle, name] of subs) {
      if (!needle) continue;
      s = s.split(needle).join(name);
      s = s.split(needle.split(path.sep).join('/')).join(name);
    }
    return s;
  };
  const label = (t) => (t === null || t === undefined ? 'none' : '`' + scrub(String(t)).replace(/\u2026/g, '...') + '`');
  const q = (v) => (v === null || v === undefined || v === '' ? 'none' : '`' + scrub(String(v)) + '`');
  // The examination's own numbers (how far the holds had gone, how many rows were left) are
  // written as N: where a pass is when a sample is taken is a timing question, and a tracked
  // report cannot be a timing question. Its wording is the finding.
  const qnum = (v) => (v === null || v === undefined || v === '' ? 'none' : '`' + scrub(String(v)).replace(/\d+/g, 'N') + '`');
  const yes = (b) => (b ? 'yes' : 'NO');

  const part = (name, v) => (v === null || v === undefined || v === '' ? null : `${name}=${label(v).replace(/\d+\/\d+/g, 'N/N')}`);
  const rows = seen.map((s) => {
    // only the rows about *this* job: the strip also holds the import's finished row, whose
    // visibility is a timing question, and a tracked report cannot depend on timing. The
    // progress counter is written as N/N for the same reason - which item had been reached at
    // the instant of a sample is a timing question; the wording around it is the finding.
    // The `exam-*` readings get the harder scrub: how far a classification pass had got when
    // Stop landed is a timing question in the same way, and the counts inside the stopped
    // sentence are that same number. The wording around them is the finding; the counts are not.
    const timing = /^exam-/.test(s.name);
    const cell = (name, v) => {
      const one = part(name, v);
      return one && timing ? one.replace(/\d+/g, 'N') : one;
    };
    const mine = s.strip.filter((r) => /bulk store/i.test(String(r.text)));
    const strip = mine.length
      ? mine
          .map((r) =>
            [
              cell('label', r.label),
              cell('note', r.note),
              // which item the strip named is the backend's batch order, not the finding; that
              // it names one at all is.
              r.current ? 'naming the item it is on' : 'no current item',
              r.hasStop ? 'Stop button' : 'no Stop button',
            ].filter(Boolean).join(' '),
          )
          .join(' | ')
      : 'nothing about this job';
    // Only unfinished work renders here any more (#88), so a row's presence says the job was
    // running at that instant, and its absence says it was not.
    const answered = s.answer ? `toast ${label(s.answer.label)}` : 'no answer in the stack';
    return `| ${s.name} | ${label(s.button)} | ${s.disabled === true ? 'disabled' : s.disabled === false ? 'enabled' : 'no button'} | ${strip} | ${answered} |`;
  });

  const out = [];
  out.push('# Bulk *Store* (select mode): the button, measured before, during and after a Stop');
  out.push('');
  out.push(`Generated by \`tools/bulk-store-probe.js\` (real exe, real WebView2, throwaway vault`);
  out.push(`\`<vault>\`, loopback fixture host \`<fixture>\`, every action driven by a DOM click); regenerate it`);
  out.push('with `--write-report`, a plain run **compares** this file and fails with a printed diff if the');
  out.push('app renders anything else. Wording is the app\'s own, printed verbatim; the strip\'s progress');
  out.push('counter is written as `N/N`, and the examination\'s counts (its `exam-*` rows and the sentence');
  out.push('a stopped pass prints) are written as `N` — how far a classification had reached when a');
  out.push('sample was taken is a timing question, and a tracked report cannot be a timing question. No');
  out.push('path, port, pid, item id or timing number appears here, because those belong to the machine');
  out.push('that ran the probe.');
  out.push('');
  out.push('## The fixture');
  out.push('');
  out.push(`- two rows, each imported as a stub \`.mp4\` (\`${facts.stubBytes}\` bytes) through \`import_video_files\`,`);
  out.push(`  then given exactly one source apiece from the loopback host with their \`local\` source removed,`);
  out.push(`  so every applicable row here is a byte pull, not a disk copy. The batch's first row fetches`);
  out.push(`  \`/fast.mp4\` and its second fetches \`/slow.mp4\` (the routes are assigned by position; which`);
  out.push(`  item sits at a position is the backend's ordering, so titles and ids are not printed here).`);
  out.push(`  Both rows ended with one fixture-host source and no \`local\` source: ${yes(facts.items.every((it) => it.clean))}.`);
  out.push(`- routes: \`/fast.mp4\` answers a body in 3 pieces (120 ms apart), \`/slow.mp4\` dribbles 12 pieces`);
  out.push(`  1 s apart, so the second row is genuinely mid-body while Stop is pressed;`);
  out.push(`- selection came from *Select all* in the page (\`${facts.hint}\`), i.e. from \`search_item_ids\`,`);
  out.push(`  not from ids this probe made up.`);
  out.push('');
  out.push('## The readings');
  out.push('');
  out.push('| when | button label | state | what the activity strip held | what the stack held |');
  out.push('| --- | --- | --- | --- | --- |');
  out.push(...rows);
  out.push('');
  out.push('## What the backend said');
  out.push('');
  out.push(`- the run: ${q(facts.summary)}`);
  out.push(`- ledger at finish: kind \`store\`, cancelled ${yes(facts.job.cancelled)}, finished ${yes(facts.job.finished)},`);
  out.push(`  \`done/total = ${facts.job.done}/${facts.job.total}\`, note ${q(facts.job.note)}`);
  // What the screen held, read off the DOM rather than out of the command's return value:
  // a sentence nobody renders is not something the user has, and a line that says more than
  // the run did is worse than one that says less.
  out.push(`- what the screen said about it (#88): the line ${q(facts.answer.line)}, clickable for its`);
  out.push(`  detail ${yes(facts.answer.clicks)}, and that detail's first line is the run's own sentence`);
  out.push(`  verbatim (${yes(facts.answer.sentence === facts.job.note)}). The line names no counts: it cannot`);
  out.push(`  claim more than a run that was stopped did.`);
  out.push(`- what that click holds for items that were stored and still have nothing to draw,`);
  out.push(`  read off the DOM with the item titles dropped:`);
  if (!(facts.answer.itemLines || []).length) {
    out.push(`  nothing — no stored item was reported with a missing tile.`);
  } else {
    for (const r of facts.answer.itemLines) out.push(`  ${q(r)}`);
  }
  out.push(`  Each sentence is the store path's own — the one the Sources door prints for one`);
  out.push(`  item. It is behind the click rather than on the line, so the hole is not visible`);
  out.push(`  until the line is opened; the count of them is in the sentence. It is not counted`);
  out.push(`  as a refusal: those bytes are in the vault.`);
  out.push(`- the answer left the screen on its own and the ledger still holds that row`);
  out.push(`  (\`cancelled: ${yes(facts.ledgerStillHolds.cancelled)}, finished: ${yes(facts.ledgerStillHolds.finished)}\`), and the`);
  out.push(`  old derivation, evaluated live on that same row, still calls it busy (${yes(facts.oldRuleBusy)}) while`);
  out.push(`  the button on screen reads \`${String(facts.afterButton).replace(/\u2026/g, '...')}\` and is enabled. The gap between those`);
  out.push(`  two is the point: the ledger keeps its history, the control no longer reads a finished row as work,`);
  out.push(`  and the user was not left staring at a finished job's numbers.`);
  out.push(`- fixture host (this process's own server, 127.0.0.1 only): by the end of case 1 it was`);
  out.push(`  asked for \`/slow.mp4\` exactly once ${yes(facts.host.hits['/slow.mp4'] === 1)} (case 3 fetches it again,`);
  out.push(`  whole); the body had started and had not`);
  out.push(`  finished when Stop landed ${yes(facts.host.slowStarted && !facts.host.slowDone)}; the client hung up before`);
  out.push(`  the body ended ${yes(facts.host.slowAbandoned)}. So an item really was in flight to stop. Piece counts`);
  out.push(`  are deliberately not printed: how many pieces fit between two samples is a timing question,`);
  out.push(`  and a tracked report cannot be a timing question.`);
  out.push('');
  out.push('## Case 3: a finished run that refused part of the selection answers in words (#88)');
  out.push('');
  const d = facts.done || {};
  out.push(`- fixture: a third tracked path added through \`import_video_files\`, pointed at a file that`);
  out.push(`  was never written — the same shape case 2 seeds at scale. The finished batch is then one`);
  out.push(`  row already stored in case 1, one row still fetchable, and one row that cannot be fetched.`);
  out.push(`  The match set came from \`search_item_ids\` (\`${d.matched}\` ids) and *Select all* in the page`);
  out.push(`  read \`${d.hint}\`. Every count this case prints is fixed by that fixture, not by when a`);
  out.push(`  sample was taken, so it prints digits where the examination case prints \`N\`.`);
  out.push(`- what the screen said when the run finished: the line ${q(d.line)}, clickable for its`);
  out.push(`  detail ${yes(d.clicks)}. The words carry the counts: the kick-back was a bare \`done\` for`);
  out.push(`  a run that refused part of the selection, with only the toast's border colour saying so.`);
  out.push(`- the run's own sentence, verbatim, is the detail's first line (${yes(d.sentence === d.note)}):`);
  out.push(`  ${q(d.note)}`);
  out.push(`- what that click holds for the row that could not be stored, item titles dropped:`);
  if (!(d.itemLines || []).length) out.push(`  nothing — no refused row appeared in the detail.`);
  else for (const r of d.itemLines) out.push(`  ${q(r)}`);
  out.push(`- the answer modal on screen holds exactly one action (${yes((d.actions || []).length === 1)}):`);
  out.push(`  \`${(d.actions || []).join(', ')}\`. #88's kick-back: *Dismiss* and *Close* were two buttons`);
  out.push(`  and nothing said how they differed; a toast leaves on its own either way, so reading`);
  out.push(`  the detail only ever needs to close.`);
  const reliveLabel = (d.relive && d.relive.answer && d.relive.answer.label) || null;
  out.push(`- the page then reloaded (case 2's seed) while the ledger still held this run, and the`);
  out.push(`  stack before the next press held ${reliveLabel ? q(reliveLabel) : "no bulk store answer"} ${yes(!reliveLabel)}: a`);
  out.push(`  finished row re-read after a reload is history, not news, and the strip says nothing`);
  out.push(`  about it; before this round's fix this same reading held a resurrected bare`);
  out.push(`  \`bulk store: done\`.`);
  out.push('');
  out.push('## Case 2: the examination is a job, and Stop reaches it');
  out.push('');
  const e = facts.exam;
  out.push(`- fixture: ${e.rows} \`.mp4\` paths imported through \`import_video_files\`, pointed at files that`);
  out.push(`  were never written. An imported video is tracked as a path and its bytes stay outside the`);
  out.push(`  vault (D13), so these are rows the operator already has: a clip whose file is not there. Every`);
  out.push(`  one of them classifies as a named refusal, so nothing in the selection is fetchable and the`);
  out.push(`  pass exists here to be seen and stopped, not to pull bytes. The match set came from`);
  out.push(`  \`search_item_ids\` (${e.matched} ids) and *Select all* in the page read \`${e.hint}\`.`);
  out.push(`- the \`exam-*\` rows above are the same three moments as case 1, taken while the pass was still`);
  out.push(`  classifying. Before the press the button was armed; during it it read ${label(e.duringButton)}`);
  out.push(`  and was disabled; after it re-armed to ${label(e.armedButton)}. The label named the phase, so`);
  out.push(`  it never claimed bytes during a pass that had asked for none.`);
  out.push(`- mid-pass, the strip held a live row for the examination - note ${q(e.stripNote)}, Stop button`);
  out.push(`  ${yes(e.stripHadStop)} - and the ledger carried a real denominator: \`done/total\` written as`);
  out.push(`  \`N/N\` (its total was the ${e.matched}-row match set, so the fraction is the pass, not a guess).`);
  out.push(`  That denominator is published by the run's own row, which is what closed the window where a`);
  out.push(`  press did nothing visible for the length of the pass and offered no Stop at all.`);
  out.push(`- Stop pressed during the examination, and what the app said: ${qnum(e.sentence)}`);
  out.push(`  The sentence names how far the pass got and how much of the selection it never looked at,`);
  out.push(`  states that nothing was fetched, and carries no bucket table: a part of a selection is not`);
  out.push(`  its answer. It does not read \`nothing to store\`, which is the sentence an examination that`);
  out.push(`  was never finished must never print. On screen that sentence is behind the click: the line`);
  out.push(`  says ${q(e.answerLine)}, and the detail under it starts with this sentence verbatim and then`);
  out.push(`  ${e.itemLines.length} distinct row(s) the pass left with a note${e.itemLines.length ? `: ${e.itemLines.map((r) => qnum(r)).join(', ')}` : ''}.`);
  out.push(`  The ledger row says cancelled ${yes(e.cancelled)}, finished ${yes(e.finished)}.`);
  out.push(`- the fixture host was asked nothing during this case: its request counter read ${e.requestsAtPress}`);
  out.push(`  at the press and ${e.requestsAfter} after the run finished, so "nothing was fetched" is measured`);
  out.push(`  on the socket rather than read out of the sentence that says it.`);
  out.push('');
  out.push('## Verdict');
  out.push('');
  for (const c of facts.checks) {
    // A check whose detail carries a pass's own progress numbers is printed with those numbers
    // written as N: the check is the finding, the count inside it is when the sample was taken.
    const detail = c.numeric ? String(c.detail).replace(/\d+/g, 'N') : c.detail;
    out.push(`- ${c.ok ? 'ok  ' : 'FAIL'} ${c.name}: ${detail}`);
  }
  out.push('');
  out.push(facts.checks.every((c) => c.ok) ? 'VERDICT: all cases OK' : 'VERDICT: FAILED');
  out.push('');
  return out.join('\n');
}

function reportDiff(wanted, got) {
  const a = wanted.split('\n');
  const b = got.split('\n');
  const diffs = [];
  for (let i = 0; i < Math.max(a.length, b.length); i += 1) {
    if (a[i] !== b[i]) diffs.push(`  line ${i + 1}:\n    tracked: ${a[i]}\n    this run: ${b[i]}`);
    if (diffs.length >= 8) break;
  }
  return diffs;
}

// ---------- the session ----------

/** How many rows the examination case seeds. It needs enough of them that the classification
 *  pass lasts longer than one poll of the page, so the window it opens before any byte is
 *  asked for can actually be read off the strip. Override only to make a slow machine's run
 *  shorter; the tracked report prints the number it used. */
function examRowsArg() {
  const arg = process.argv.find((a) => a.startsWith('--exam-rows='));
  if (!arg) return 4000;
  const n = Number(arg.slice('--exam-rows='.length));
  if (!Number.isInteger(n) || n < 100) {
    throw new Error(`--exam-rows wants a whole number of at least 100 (one chunk is 100 rows), got ${arg}`);
  }
  return n;
}

async function main() {
  // Before anything that could touch another session: no clearing, no killing, no copy of
  // the exe until every GoonFlow on the box is one this probe started.
  assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
  guardScratch();
  if (!fs.existsSync(EXE)) throw new Error(`no debug exe at ${EXE} (run: cargo build -p goonflow-desktop)`);
  assertFreshExe();

  const keep = process.argv.includes('--keep');
  const writeReport = process.argv.includes('--write-report');

  try {
    fs.rmSync(SCRATCH, { recursive: true, force: true });
  } catch (e) {
    throw new Error(
      `the scratch folder ${SCRATCH} would not clear: a GoonFlow copy this probe started is still holding it ` +
        `(close it, or re-run with --keep). The instance check above already passed, so nothing outside this ` +
        `folder was touched: ${e.message}`
    );
  }
  fs.mkdirSync(MEDIA, { recursive: true });
  fs.mkdirSync(VAULT, { recursive: true });
  const stubs = ['probe-bulk-fast.mp4', 'probe-bulk-slow.mp4'].map((n) => path.join(MEDIA, n));
  const stubBytes = writeStubVideo(stubs[0]);
  writeStubVideo(stubs[1]);
  console.log(`fixtures: 2 stub videos, ${stubBytes} B each (importer records the path, reads no bytes)`);

  const host = await serveTrickle();
  const base = `http://127.0.0.1:${host.port}`;
  console.log(`fixture host: ${base} (loopback only, chunked bodies, Connection: close)`);

  const port = await freePort();
  // Safe now, and only because `assertNoForeignInstance` above decided every GoonFlow on this
  // box is this probe's own (its scratch copy from an earlier run, at worst).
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

  const seen = [];
  // How the tracked evidence compared: 'written', 'byte-for-byte', 'ok-eol-normalised'.
  // Printed in the verdict line so a run can never be quoted as "it reproduced" without
  // saying which of those it was (#80's three states, for the same reason).
  let evidence = 'not compared';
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
    // The ledger keeps finished rows (KEEP_FINISHED, jobs.rs), so from case 2 onward there is
    // more than one `store` row in the snapshot. The row that matters is the one still
    // running; when nothing of this kind runs, the newest one is the answer.
    const storeRow = (jobs) =>
      (jobs || []).filter((j) => j.kind === 'store').find((j) => !j.finished) ||
      (jobs || []).filter((j) => j.kind === 'store').at(-1) ||
      null;

    const setup = await ev(PAGE.setup(VAULT, PASSPHRASE, stubs, base));
    if (!setup.unlocked) throw new Error(`the scratch vault would not open: ${setup.lastErr}`);
    // the second half of the vault guard: whatever the page says the root is, it has to be
    // this probe's throwaway folder, checked before anything is clicked.
    const root = String(setup.vaultRoot || '');
    if (root.replace(/[\\/]+$/, '').toLowerCase() !== VAULT.replace(/[\\/]+$/, '').toLowerCase()) {
      throw new Error(`the running app's vault is ${JSON.stringify(root)}, not the throwaway ${VAULT}: refusing to drive it`);
    }
    console.log(`vault ${JSON.stringify(root)} unlocked; imported ${setup.imported} stub videos`);
    for (const it of setup.items) console.log(`  position ${it.position}: ${it.route} -> ${it.title}; sources ${JSON.stringify(it.sources)}`);
    if (setup.items.length !== 2) throw new Error(`expected 2 rows with a remote source each, got ${setup.items.length}`);
    for (const it of setup.items) {
      if (!it.sources.some((s) => s.includes(base))) throw new Error(`${it.title}: no fixture-host source to fetch from`);
      if (it.sources.some((s) => s.startsWith('local '))) throw new Error(`${it.title}: kept its local source; the run would copy from disk instead of fetching`);
    }

    // the unlock came from outside the page, so the UI has not noticed it yet
    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await sleep(3000);

    const opened = await ev(withSnap(PAGE.open));
    if (opened.err) throw new Error(opened.err);
    console.log(`media tab open, ${opened.tiles} tiles on screen`);

    const sel = await ev(PAGE.selectAll(2));
    if (sel.err) throw new Error(sel.err);
    console.log(`selection: ${JSON.stringify(sel.hint)}`);

    const record = (name, s) => {
      seen.push({ name, ...s });
      console.log(
        `\n--- ${name} ---\n  button ${JSON.stringify(s.button)} disabled=${s.disabled}\n  strip ${JSON.stringify(s.strip.map((r) => r.text))}`,
      );
      if (s.answer) console.log(`  answer ${JSON.stringify(s.answer)}`);
    };

    // ---- before: nothing is running, so the button must be armed and say what it does ----
    record('before', await ev(withSnap(PAGE.snapJobs)));

    // ---- press it, as a user does ----
    const press = await ev(PAGE.pressStore);
    if (press.err) throw new Error(press.err);

    // ---- during: wait on what the app reports, not on a fixed sleep. Two things have to
    // be true at once: the button says the running word while the ledger says the job is
    // unfinished, and the strip has noticed the job (its poll is ~4 s when idle, so this can
    // take a beat) - the Stop button only exists in that row.
    let during = null;
    let stripRow = null;
    for (let i = 0; i < 80; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      if (s.disabled === true && /storing/i.test(s.button || '') && (s.job || {}).finished === false) during = s;
      stripRow = (s.strip || []).find((r) => /bulk store/i.test(r.text || '') && !r.finished) || stripRow;
      if (during && stripRow) break;
      await sleep(150);
    }
    if (!during) throw new Error('never caught the button reading "Storing..." while the job ran');
    if (!stripRow) throw new Error('the activity strip never showed the running store job, so there was no Stop to press');
    record('during', during);
    console.log(`  ledger mid-run: done=${during.job.done}/${during.job.total} cancelled=${during.job.cancelled} finished=${during.job.finished}`);
    console.log(`  strip row: ${JSON.stringify(stripRow.text)}`);

    // The two fetches share one polite lane (the site's rate box, #15/#57), so the second
    // row's body starts a beat after the first one stores: "in flight" is waited for here,
    // never assumed. Without this the Stop could land while nothing was being fetched, and
    // the measurement would prove nothing about the in-flight case.
    let inFlight = false;
    for (let i = 0; i < 120 && !inFlight; i += 1) {
      inFlight = host.slowStarted && !host.slowDone;
      if (!inFlight) await sleep(200);
    }
    if (!inFlight) {
      throw new Error(`the slow route is not mid-body (${JSON.stringify(host.hits)}); nothing was in flight to stop`);
    }
    console.log(`  fixture host: slow body is mid-stream (${host.slowChunks} of 12 pieces written) - pressing Stop now`);

    // ---- Stop, and the stopping label while the job is still unfinished ----
    const stop = await ev(PAGE.pressStop);
    if (stop.err) throw new Error(stop.err);
    console.log(`\nStop pressed on: ${JSON.stringify(stop.row)}`);
    let stopping = null;
    for (let i = 0; i < 30 && !stopping; i += 1) {
      const s = await ev(withSnap('snap()'));
      if (/stopping/i.test(s.button || '') && s.disabled === true) stopping = s;
      else await sleep(150);
    }
    if (!stopping) throw new Error('the button never read "stopping..." while the cancelled job was unfinished');
    record('after-stop', stopping);

    // ---- the job ends; it keeps what it stored and names the boundary it stopped at ----
    let job = null;
    for (let i = 0; i < 60; i += 1) {
      const snapshot = await ev(PAGE.jobs);
      job = storeRow(snapshot.jobs);
      if (job && job.finished) break;
      await sleep(200);
    }
    if (!job || !job.finished) throw new Error('the bulk store job never reported finished');

    // ---- the re-arm reading, taken where it can honestly be taken ----
    // The ledger has finished, but two things still have to land before the button is allowed
    // to be judged: the view's own `store_selected` invoke has to have returned (while it is in
    // flight the button is honestly busy with *that*, not with the job), and the run has to have
    // answered in the stack. That moment - re-armed button, answer on screen - is exactly where
    // the old derivation kept the button locked and reading "Storing...", because
    // `jobState("store")` answered "cancelled" for a row that had finished cancelled and nothing
    // ever pruned it. The finished row is not on the strip any more (#88): a finished job is a
    // toast, so the strip going quiet is the expected state here, not a missing signal.
    let afterRun = null;
    let lastAfter = null;
    for (let i = 0; i < 120; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      lastAfter = s;
      if (s.disabled === false && s.button === 'Store' && s.answer) {
        afterRun = s;
        break;
      }
      await sleep(150);
    }
    if (!afterRun) {
      throw new Error(
        'the button never re-armed with the run\'s answer in the stack; ' +
          `last read ${JSON.stringify({ button: lastAfter && lastAfter.button, disabled: lastAfter && lastAfter.disabled, toasts: lastAfter && lastAfter.toasts })}`,
      );
    }
    record('after-run', afterRun);
    // What that line holds, read by clicking it, because a click is the only way this text
    // is ever drawn: the run's own sentence, then one row per item the batch left with a
    // note - the item whose bytes arrived and still have no tile, among them.
    const detail = await ev(PAGE.openAnswerDetail());
    if (detail.err) throw new Error(`the run's toast: ${detail.err}`);
    const modalLines = detail.detail || [];
    afterRun.line = detail.clicked ?? null;
    afterRun.sentence = modalLines[0] ?? null;
    // The per-item rows are printed as `item title <em dash> reason`; the title is dropped
    // here because this report prints no titles, and rows that differ only by title are
    // printed once, because the count of them is not the finding.
    afterRun.itemLines = [...new Set(modalLines.slice(1).map(stripTitle))];
    console.log(
      `  answer line: ${JSON.stringify(afterRun.line)}\n  its detail: ${JSON.stringify(modalLines)}`,
    );
    // Close it: the modal is a backdrop, and case 2 has to press the view's own button.
    const closed = await ev(CLOSE_MODAL_EVAL);
    if (closed && closed.err) throw new Error(closed.err);

    // ---- the answer leaves on its own ----
    // The line is not something the user has to clear: it goes away by itself, and the
    // ledger keeps the row. How long it stayed is a timing question, so this waits for the
    // moment it is gone rather than for a number of seconds, and fails if that moment never
    // comes - a finished bulk store that stays in front of the user until dismissed is the
    // defect that would look like a passing run here.
    let after = null;
    let lastGone = null;
    const goneBy = Date.now() + TOAST_TTL_MS + 10_000;
    while (Date.now() < goneBy) {
      const s = await ev(withSnap(PAGE.snapJobs));
      lastGone = s;
      if (!s.answer) {
        after = s;
        break;
      }
      await sleep(500);
    }
    if (!after) {
      throw new Error(
        `the run's answer never left the screen; last read ${JSON.stringify(lastGone && lastGone.toasts)}`,
      );
    }
    const ledger = storeRow(after.jobs);
    record('after-answer-gone', after);
    console.log(`  ledger still holds: ${JSON.stringify(ledger)}`);

    // The old derivation, evaluated live on the row this page's own ledger still holds:
    // `storing || jobState("store") === "cancelled"`, where `jobState` answers from the last
    // row of that kind, finished or not. That row is cancelled-and-finished, so the old rule
    // says "busy" here - which is the whole defect. It is printed next to what the button
    // actually says, so the divergence is measured rather than asserted.
    const oldRuleBusy = !!ledger && (ledger.cancelled === true || ledger.finished === false);

    // The host evidence for case 1 has to be snapshotted HERE: case 3 below fetches
    // `/slow.mp4` again, and "asked exactly once" is a claim about case 1's run, not
    // about the whole session. The booleans mutate too (`slowDone` flips when case 3's
    // body finishes), so the whole shape is taken while case 1's story is still true.
    const case1Host = {
      requests: host.requests,
      hits: { ...host.hits },
      slowStarted: host.slowStarted,
      slowDone: host.slowDone,
      slowAbandoned: host.slowAbandoned,
    };

    // ================= case 3: a FINISHED run that refused part of the selection =================
    //
    // The #88 kick-back, measured live: a run that refused six of nine answered
    // `bulk store: done`, and only the toast's border colour said anything went wrong.
    // The words carry the counts now. The fixture makes that shape deterministic: a
    // third tracked path is imported the way case 2 seeds its rows (a path that is
    // never written), so the finished batch is one row already stored in case 1, one
    // row still fetchable, and one row that cannot be fetched. Every count here is
    // fixed by the fixture, not by when a sample was taken, so this case prints digits
    // where the examination case prints N.
    const goneFile = path.join(MEDIA, 'probe-bulk-gone.mp4'); // tracked path, never written
    const seededGone = await ev(PAGE.importVideos([goneFile]));
    if (seededGone.imported !== 1)
      throw new Error(`the refusal row was not imported as one item: ${JSON.stringify(seededGone)}`);
    const doneTotal = seededGone.matched; // 3: vaulted in case 1, still fetchable, no file
    if (doneTotal !== 3)
      throw new Error(`case 3 expected a 3-row match set, got ${doneTotal}: ${JSON.stringify(seededGone)}`);
    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await sleep(3000);
    const opened3 = await ev(withSnap(PAGE.open));
    if (opened3.err) throw new Error(opened3.err);
    const sel3 = await ev(PAGE.selectAll(doneTotal));
    if (sel3.err) throw new Error(sel3.err);
    console.log(`\ncase 3 selection: ${JSON.stringify(sel3.hint)}`);

    record('done-before', await ev(withSnap(PAGE.snapJobs)));
    const press3 = await ev(PAGE.pressStore);
    if (press3.err) throw new Error(press3.err);
    let doneDuring = null;
    for (let i = 0; i < 120; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      // The reading has to be in the FETCH phase, not merely labelled `Storing…`:
      // the same reading feeds the check that no `Storing…` was printed while the
      // run was still classifying, and the examination note says `examining`.
      if (
        s.disabled === true &&
        /storing/i.test(s.button || '') &&
        (s.job || {}).finished === false &&
        /storing/i.test(String((s.job || {}).note || ''))
      ) {
        doneDuring = s;
        break;
      }
      await sleep(100);
    }
    if (!doneDuring) throw new Error('never caught the finished-run case while its job was unfinished');
    record('done-during', doneDuring);
    let doneJob = null;
    for (let i = 0; i < 200; i += 1) {
      const snapshot = await ev(PAGE.jobs);
      doneJob = storeRow(snapshot.jobs);
      if (doneJob && doneJob.finished) break;
      await sleep(200);
    }
    if (!doneJob || !doneJob.finished || doneJob.cancelled)
      throw new Error(`the finished-run case never ended as an uncancelled run: ${JSON.stringify(doneJob)}`);
    let doneArmed = null;
    let lastDone3 = null;
    for (let i = 0; i < 120; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      lastDone3 = s;
      if (s.disabled === false && s.button === 'Store' && s.answer) {
        doneArmed = s;
        break;
      }
      await sleep(150);
    }
    if (!doneArmed) {
      throw new Error(
        'the finished-run case never re-armed with its answer in the stack; last read ' +
          JSON.stringify({ button: lastDone3 && lastDone3.button, answer: lastDone3 && lastDone3.answer }),
      );
    }
    record('done-armed', doneArmed);
    const doneDetail = await ev(PAGE.openAnswerDetail());
    if (doneDetail.err) throw new Error(`the finished run's toast: ${doneDetail.err}`);
    const doneLines = doneDetail.detail || [];
    doneArmed.line = doneDetail.clicked ?? null;
    doneArmed.sentence = doneLines[0] ?? null;
    doneArmed.itemLines = [...new Set(doneLines.slice(1).map(stripTitle))];
    doneArmed.modalActions = doneDetail.modalActions ?? [];
    console.log(
      `  finished-run answer line: ${JSON.stringify(doneArmed.line)}\n  its detail: ${JSON.stringify(doneLines)}` +
        `\n  modal actions: ${JSON.stringify(doneArmed.modalActions)}`,
    );
    const doneClosed = await ev(CLOSE_MODAL_EVAL);
    if (doneClosed && doneClosed.err) throw new Error(doneClosed.err);
    const doneLedger = storeRow((await ev(PAGE.jobs)).jobs) || doneJob;

    // ================= case 2: the examination is a job =================
    //
    // Chunking the classification made the pass interruptible, and it also made a big
    // selection take seconds *before* any byte is asked for. So the run now opens its strip
    // row before it looks at anything, and Stop reaches the examination itself. Measured here
    // over a selection big enough for that window to be visible.
    //
    // The rows are seeded through the app's own `import_video_files` — the door a user uses
    // to keep a clip as a path — pointed at files that do not exist. That is deliberate, and
    // it is the operator's own shape (a clip whose file moved away is a row that keeps
    // promising a video it cannot produce): every one of them classifies as a named refusal,
    // "the video source is a local path that is not a file", so the selection contains
    // nothing this pass could fetch even if it ran to the end. The case measures the
    // examination and a Stop inside it; it never measures a pull.
    const EXAM_ROWS = examRowsArg();
    const examDir = path.join(MEDIA, 'exam');
    const examFiles = [];
    for (let i = 0; i < EXAM_ROWS; i += 1) {
      examFiles.push(path.join(examDir, `probe-exam-${String(i).padStart(5, '0')}.mp4`));
    }
    const seedAt = Date.now();
    const seeded = await ev(PAGE.importVideos(examFiles));
    const examTotal = seeded.matched;
    console.log(
      `\nexamination fixture: ${seeded.imported} video paths imported in ${Date.now() - seedAt} ms ` +
        `(skipped ${seeded.skipped}); the match set is now ${examTotal} rows`,
    );
    if (!examTotal || examTotal < EXAM_ROWS) {
      throw new Error(`the examination fixture came back smaller than it was seeded: ${JSON.stringify(seeded)}`);
    }

    // An outside import leaves the grid on screen stale; reload so every reading below comes
    // from a view that knows the selection it is offering.
    try {
      await send('Page.reload', { ignoreCache: true });
    } catch {
      /* the context goes away mid-reload, which is the point */
    }
    await sleep(3000);
    const opened2 = await ev(withSnap(PAGE.open));
    if (opened2.err) throw new Error(opened2.err);
    const sel2 = await ev(PAGE.selectAll(examTotal));
    if (sel2.err) throw new Error(sel2.err);
    console.log(`examination selection: ${JSON.stringify(sel2.hint)}`);

    record('exam-before', await ev(withSnap(PAGE.snapJobs)));

    // Watermark on the fixture host: the case has to end with the host having been asked
    // nothing at all. A selection the pass never finished has no answer, so it must not have
    // gone out and fetched anything - and "asked for nothing" is measured on the socket, not
    // read out of a sentence.
    const examRequestsAt = host.requests;

    const press2 = await ev(PAGE.pressStore);
    if (press2.err) throw new Error(press2.err);

    // Catch the pass while it is still classifying. The poll is quick (50 ms) because the
    // phase it has to land in is the short one on a small machine: at the measured ~0.7 ms a
    // row, 4000 rows is a few seconds, and the strip's own burst poll is 200 ms.
    let examDuring = null;
    let examRow = null;
    for (let i = 0; i < 240; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      if (s.disabled === true && /examining/i.test(s.button || '') && (s.job || {}).finished === false) {
        examDuring = s;
      }
      examRow = (s.strip || []).find((r) => /bulk store/i.test(r.text || '') && !r.finished) || examRow;
      if (examDuring && examRow) break;
      await sleep(50);
    }
    if (!examDuring) {
      throw new Error('never caught the button reading "Examining..." while the examination ran');
    }
    if (!examRow) {
      throw new Error('the strip never showed the examination, so there was no Stop to press during it');
    }
    record('exam-during', examDuring);
    const examJob = examDuring.job || {};
    console.log(
      `  mid-examination ledger: done=${examJob.done}/${examJob.total} cancelled=${examJob.cancelled} finished=${examJob.finished}`,
    );
    console.log(`  strip row: ${JSON.stringify(examRow.text)} (Stop button=${examRow.hasStop})`);

    // Stop inside the examination. The pass checks the flag between holds, so it gives up
    // within one hold of this click - which is the point of chunking, and it also means the
    // `stopping...` window is far shorter than the fetch phase's. It is attempted here and
    // reported either way; the honest Stop verdict comes from the ledger and the sentence.
    const examStop = await ev(PAGE.pressStop);
    if (examStop.err) throw new Error(`no Stop to press during the examination: ${examStop.err}`);
    console.log(`\nStop pressed on: ${JSON.stringify(examStop.row)}`);
    let examStopping = null;
    for (let i = 0; i < 40 && !examStopping; i += 1) {
      const s = await ev(withSnap('snap()'));
      if (/stopping/i.test(s.button || '') && s.disabled === true) examStopping = s;
      else await sleep(40);
    }
    if (examStopping) {
      // Console only, on purpose. Whether a 40 ms poll happens to fall inside a window that
      // lasts about one chunk is a timing question, and a tracked report cannot contain one;
      // the `stopping...` label itself is pinned in case 1, where the phase is long.
      console.log(`  the stopping label was caught this run: ${JSON.stringify(examStopping.button)}`);
    } else {
      console.log('  the stopping label was not caught at a 40 ms poll: the examination gives up within one hold');
    }

    // The stopped examination finishes on its own; its row says stopped, not done.
    let examEnd = null;
    for (let i = 0; i < 100; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      if ((s.job || {}).finished === true) {
        examEnd = s;
        break;
      }
      await sleep(100);
    }
    if (!examEnd) throw new Error('the stopped examination never reported finished');
    const examNote = (examEnd.job || {}).note || '';
    console.log(`  examination stopped at: ${JSON.stringify(examNote)}`);

    // ... and the button re-arms: same honest moment as case 1 - the ledger row is finished,
    // the strip has let go of it (#88), and the view has its answer in the stack.
    let examArmed = null;
    let lastExam = null;
    for (let i = 0; i < 150; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      lastExam = s;
      if (s.disabled === false && s.button === 'Store' && s.answer) {
        examArmed = s;
        break;
      }
      await sleep(150);
    }
    if (!examArmed) {
      throw new Error(
        'the button never re-armed after the stopped examination; last read ' +
          JSON.stringify({ button: lastExam && lastExam.button, disabled: lastExam && lastExam.disabled, answer: lastExam && lastExam.answer }),
      );
    }
    record('exam-armed', examArmed);
    const examLedger = storeRow(examArmed.jobs) || examEnd.job;
    // ... and the stopped pass's sentence is behind that line's click, which is the only
    // place it exists on screen. Read it the way the user does.
    const examDetail = await ev(PAGE.openAnswerDetail());
    if (examDetail.err) throw new Error(`the examination's toast: ${examDetail.err}`);
    const examModalLines = examDetail.detail || [];
    examArmed.line = examDetail.clicked ?? null;
    examArmed.sentence = examModalLines[0] ?? null;
    examArmed.itemLines = [...new Set(examModalLines.slice(1).map(stripTitle))];
    console.log(
      `  examination answer line: ${JSON.stringify(examArmed.line)}\n  its detail's first line: ${JSON.stringify(examArmed.sentence)}`,
    );
    const examClosed = await ev(CLOSE_MODAL_EVAL);
    if (examClosed && examClosed.err) throw new Error(examClosed.err);

    // Case 2's reload happened at the seed; the reading right before the examination
    // press is where a resurrected answer would show up (see the check below).
    const examBefore = seen.find((s) => s.name === 'exam-before') || null;

    const checks = [
      {
        name: 'armed before the run',
        ok: seen[0].button === 'Store' && seen[0].disabled === false,
        detail: `${seen[0].button || 'no button'} / disabled=${seen[0].disabled}`,
      },
      {
        name: 'disabled and honestly labelled while the job runs',
        ok: during.disabled === true && /^storing/i.test(during.button || '') && during.job && during.job.finished === false,
        detail: `${during.button} / disabled=${during.disabled} / ledger unfinished`,
      },
      {
        name: 'the strip reported the running job, so a Stop was reachable',
        ok: !!stripRow && /stop/i.test(stripRow.text || '') && !!stripRow.current,
        detail: `live row: label ${JSON.stringify(stripRow && stripRow.label)}, names the item it is on=${!!(stripRow && stripRow.current)}, Stop button=${!!(stripRow && stripRow.hasStop)}`,
      },
      {
        // Case 1's claim, read from case 1's snapshot: case 3 fetches `/slow.mp4`
        // again later and finishes it, so the live `slowDone` is true by verdict
        // time while "the body was mid-stream when Stop landed" stays true.
        name: 'one item was genuinely in flight when Stop was pressed',
        ok: case1Host.slowStarted && !case1Host.slowDone && case1Host.slowAbandoned,
        detail: `slow body started=${case1Host.slowStarted}, not finished when Stop landed=${!case1Host.slowDone}, client hung up mid-body=${case1Host.slowAbandoned}`,
      },
      {
        name: 'labelled "stopping..." while cancelled but unfinished',
        ok: stopping.disabled === true && /^stopping/i.test(stopping.button || ''),
        detail: `${stopping.button} / disabled=${stopping.disabled}`,
      },
      {
        name: 'stopped run keeps what it stored and names the boundary',
        ok: job.cancelled === true && job.finished === true && /stored 1/.test(job.note || '') && /not attempted/.test(job.note || ''),
        detail: `${job.note}`,
      },
      {
        // #88: the run answers with a line, not with its sentence. The line has to stay
        // readable and must not overstate what a stopped run did; the sentence is what the
        // click holds, and it is the ledger's own, printed verbatim rather than rewritten
        // by the view.
        name: 'the run answered with one line, and its sentence is behind that click',
        ok:
          afterRun.answer.label === 'bulk store: stopped' &&
          !/stored|refused|not attempted/.test(afterRun.answer.label) &&
          afterRun.sentence === job.note,
        detail: `line ${JSON.stringify(afterRun.answer && afterRun.answer.label)}, clickable=${afterRun.answer && afterRun.answer.clickable}, its detail's first line is the ledger's own sentence=${afterRun.sentence === job.note}`,
      },
      {
        // The item this run stored is in the vault with no first frame, and the store path
        // said so in a sentence. Whether the batch swallowed that sentence or showed it is
        // a question about the screen, so it is read off the DOM, inside the answer's click.
        // #74: the sentence used to name a cause ("Windows has no codec for that format")
        // that nothing had measured. It now states what the handler did plus what the bytes
        // sniff as - and these bytes are 3 x 8 bytes of `ftyp` header, which is a storable
        // body the vault path accepts but not one whose brand parses, so the measured sentence
        // says "these bytes". The crate's own unit case, whose fixture is a complete
        // `ftyp isom` box, says "this mp4" for the same rule.
        name: 'the stored item with nothing to draw is named in the answer, in the store path\'s own words',
        ok:
          afterRun.itemLines.length === 1 &&
          afterRun.itemLines[0] === 'stored, but no first-frame thumbnail — Windows gave no frame for these bytes',
        detail: `its click holds ${JSON.stringify(afterRun.itemLines)} next to the run's sentence`,
      },
      {
        name: 're-armed with the run answered once and the strip done with it',
        ok:
          afterRun.disabled === false &&
          afterRun.button === 'Store' &&
          !(afterRun.strip || []).some((r) => /bulk store/i.test(r.text || '')) &&
          afterRun.toasts.filter((t) => /^bulk store/i.test(t.label || '')).length === 1,
        detail: `${afterRun.button} / disabled=${afterRun.disabled} / no finished row left on the strip / one answer in the stack, not two: ${JSON.stringify(afterRun.toasts)}`,
      },
      {
        name: 'still armed after the answer left the screen, and the ledger still holds the run',
        ok:
          after.disabled === false &&
          after.button === 'Store' &&
          !after.strip.some((r) => /bulk store/i.test(r.text || '')) &&
          !after.answer &&
          !!ledger &&
          ledger.finished === true &&
          ledger.cancelled === true,
        detail: `${after.button} / disabled=${after.disabled} / the answer left by itself / ledger row cancelled=${ledger && ledger.cancelled} finished=${ledger && ledger.finished}`,
      },
      {
        name: 'the old rule still calls that held row busy, and the button does not',
        ok: oldRuleBusy === true && after.disabled === false && after.button === 'Store',
        detail: `old rule on the held row: busy=${oldRuleBusy} / button ${after.button}, disabled=${after.disabled}`,
      },
      {
        name: 'the label never read a finished row as busy',
        ok: seen
          .slice(1)
          .every(
            (s) =>
              !/^(storing|examining)/i.test(s.button || '') ||
              (s.job && s.job.finished === false),
          ),
        detail: `readings after the press: ${seen
          .slice(1)
          .map((s) => `${s.name}=${s.button}`)
          .join(', ')}`,
      },
      // ---- case 3: the finished run answers in words (#88 kick-back) ----
      {
        // The operator's complaint was `bulk store: done` for a run that refused six of
        // nine, with only the border colour saying otherwise. The fixture here is fixed
        // (1 vaulted from case 1, 1 fetchable, 1 tracked path with no file), so the line
        // is compared byte for byte, counts and all.
        name: 'a finished run that refused part of the selection names it in words, not only in colour',
        ok: doneArmed.line === 'bulk store: 1 stored, 1 refused, 1 already, 1 with a note',
        detail: `the line on screen is ${JSON.stringify(doneArmed.line)} (fixture: 1 stored, 1 refused, 1 already, 1 noted)`,
      },
      {
        name: "the finished run's line still holds the ledger's own sentence behind its click",
        ok: doneArmed.sentence === doneLedger.note,
        detail: `its detail's first line is the ledger's own sentence=${doneArmed.sentence === doneLedger.note}`,
      },
      {
        name: 'the refused row is named behind the click in the store path\'s own words',
        ok: doneArmed.itemLines.some((r) => /local path that is not a file/.test(r)),
        detail: `its click holds ${JSON.stringify(doneArmed.itemLines)}`,
      },
      {
        // #88 kick-back: *Dismiss* and *Close* were two buttons and nothing on screen
        // said how they differed. The modal now offers one, and it says what it does.
        name: 'the answer modal offers one action, and its label is the action',
        ok: doneArmed.modalActions.length === 1 && doneArmed.modalActions[0] === 'Close',
        detail: `actions on screen: ${JSON.stringify(doneArmed.modalActions)}`,
      },
      {
        // The reload door, measured (#88): case 2's seed reloaded the page while the
        // ledger still held case 3's finished run. A finished run the app only re-reads
        // after a reload is history, not news — the strip must not announce it, and the
        // view's own answer expired long before this reading (the seed import alone runs
        // far past the toast's life). Before this round's fix this exact reading held a
        // resurrected bare `bulk store: done`.
        name: 'a reload does not announce a finished run as news',
        ok: !!examBefore && !examBefore.answer,
        detail: `the stack before the examination press held ${JSON.stringify(examBefore && examBefore.answer)}`,
      },
      // ---- case 2: the examination ----
      {
        name: 'the examination reached the strip with a real counter and a reachable Stop',
        numeric: true,
        ok:
          !!examRow &&
          examRow.hasStop === true &&
          /examining/i.test(examRow.note || '') &&
          examJob.finished === false &&
          examJob.total === examTotal &&
          examJob.done > 0,
        detail: `strip note ${JSON.stringify(examRow && examRow.note)}, Stop=${!!(examRow && examRow.hasStop)}, ledger ${examJob.done}/${examJob.total} against a match set of ${examTotal}`,
      },
      {
        name: 'the button named the examination instead of claiming bytes',
        ok: examDuring.disabled === true && /^examining/i.test(examDuring.button || ''),
        detail: `${examDuring.button} / disabled=${examDuring.disabled}`,
      },
      {
        name: 'a Stop inside the examination stopped the run there',
        ok: examLedger.cancelled === true && examLedger.finished === true,
        detail: `ledger cancelled=${examLedger.cancelled} finished=${examLedger.finished}`,
      },
      {
        name: 'the stopped examination says the selection was not fully examined',
        numeric: true,
        ok:
          /stopped while examining/.test(examNote) &&
          /not examined/.test(examNote) &&
          !/nothing to store/.test(examNote) &&
          !/stored/.test(examNote),
        detail: examNote,
      },
      {
        name: 'nothing was fetched for a selection the pass had not finished',
        numeric: true,
        ok: /nothing was fetched/.test(examNote) && host.requests === examRequestsAt,
        detail: `the sentence says nothing was fetched, and the fixture host's own request counter did not move during this case: ${examRequestsAt} at the press, ${host.requests} now`,
      },
      {
        // Same rule as case 1, measured on the examination: the line says stopped and
        // nothing else, and the sentence that names how far the pass got is what the click
        // holds. A part of a selection must not be presented as its answer, and a stopped
        // pass must not read as "nothing to store".
        name: 'the examination answered with one line and its sentence behind it',
        ok:
          examArmed.answer.label === 'bulk store: stopped' &&
          examArmed.sentence === examNote &&
          examArmed.disabled === false &&
          examArmed.button === 'Store',
        detail: `${examArmed.button} / disabled=${examArmed.disabled} / line ${JSON.stringify(examArmed.answer && examArmed.answer.label)} / its detail's first line is the ledger's own sentence=${examArmed.sentence === examNote}`,
      },
      {
        name: 'no reading claimed "Storing..." while the run was still only classifying',
        ok: seen.every(
          (s) =>
            s.button !== 'Storing…' ||
            (s.job && s.job.finished === false && /storing/i.test(String(s.job.note))),
        ),
        detail: `every "Storing..." reading has a fetch-phase job behind it: ${seen
          .map((s) => `${s.name}=${s.button}`)
          .join(', ')}`,
      },
    ];

    const facts = {
      base,
      stubBytes,
      items: setup.items,
      hint: sel.hint,
      host: case1Host,
      job: { cancelled: job.cancelled, finished: job.finished, done: job.done, total: job.total, note: job.note },
      ledgerStillHolds: { cancelled: ledger && ledger.cancelled, finished: ledger && ledger.finished },
      oldRuleBusy,
      afterButton: after.button,
      summary: afterRun.sentence || job.note,
      answer: {
        line: afterRun.line ?? null,
        sentence: afterRun.sentence ?? null,
        itemLines: afterRun.itemLines || [],
        clicks: afterRun.answer ? afterRun.answer.clickable : null,
      },
      done: {
        matched: doneTotal,
        hint: sel3.hint,
        line: doneArmed.line ?? null,
        clicks: doneArmed.answer ? doneArmed.answer.clickable : null,
        sentence: doneArmed.sentence ?? null,
        note: doneLedger.note,
        itemLines: doneArmed.itemLines || [],
        actions: doneArmed.modalActions || [],
        relive: examBefore ? { answer: examBefore.answer ?? null } : null,
      },
      exam: {
        rows: EXAM_ROWS,
        matched: examTotal,
        hint: sel2.hint,
        midDone: examJob.done,
        midTotal: examJob.total,
        stripNote: examRow && examRow.note,
        stripHadStop: !!(examRow && examRow.hasStop),
        duringButton: examDuring.button,
        sentence: examNote,
        answerLine: examArmed.line ?? null,
        itemLines: examArmed.itemLines || [],
        requestsAtPress: examRequestsAt,
        requestsAfter: host.requests,
        cancelled: examLedger.cancelled,
        finished: examLedger.finished,
        armedButton: examArmed.button,
      },
      checks,
    };
    const report = renderReport(seen, facts);
    console.log('\n================ report ================');
    console.log(report);

    if (writeReport) {
      fs.mkdirSync(path.dirname(REPORT), { recursive: true });
      fs.writeFileSync(REPORT, report, 'utf8');
      console.log(`wrote ${REPORT}`);
      evidence = 'written';
    } else if (fs.existsSync(REPORT)) {
      const tracked = fs.readFileSync(REPORT, 'utf8');
      // Three states, same as `tools\filter-ui-probe.js` (#80), because the reason that
      // probe needs them is a property of this repo, not of that file: the rule is
      // `* text=auto eol=lf`, and a working copy that materialised CRLF is a real
      // condition - one commit built two different frontend bundles that way. So a CRLF
      // copy of the evidence here is reported as *not* byte for byte, with the count, and
      // is never quietly called a reproduction.
      const crlfPairs = (tracked.match(/\r\n/g) || []).length;
      const normalised = crlfPairs ? tracked.replace(/\r\n/g, '\n') : tracked;
      if (normalised !== report) {
        const diffs = reportDiff(tracked, report);
        throw new Error(`this run differs from ${REPORT}:\n${diffs.join('\n')}\n(regenerate with --write-report if the change is intended)`);
      }
      const rel = path.relative(REPO, REPORT).split(path.sep).join('/');
      if (crlfPairs) {
        console.log(
          `report reproduces ${rel} after newline normalisation - NOT byte for byte: the working copy holds ` +
            `${crlfPairs} CRLF pair(s) where the blob is LF (re-materialise the file from its blob; #80) ` +
            `(${report.split('\n').length} lines, ${Buffer.byteLength(report)} bytes)`,
        );
        evidence = 'ok-eol-normalised';
      } else {
        console.log(`report reproduces ${REPORT} byte for byte (${report.split('\n').length} lines, ${Buffer.byteLength(report)} bytes)`);
        evidence = 'byte-for-byte';
      }
    } else {
      throw new Error(`no tracked report at ${REPORT}; create it with --write-report`);
    }

    console.log(
      checks.every((c) => c.ok)
        ? `VERDICT: all cases OK; evidence: ${evidence}`
        : 'VERDICT: FAILED',
    );
    if (!checks.every((c) => c.ok)) process.exitCode = 1;
  } finally {
    // Teardown kills by image name too. It is no safer than the startup sweep was, and it is
    // only ever reached after the same startup refusal decided the box held no foreign
    // instance; anything started *during* the run is this probe's own copy.
    try {
      execSync('taskkill /IM GoonFlow.exe /F /T', { stdio: 'ignore' });
    } catch {
      /* gone */
    }
    try {
      if (ws) ws.close();
    } catch {
      /* gone */
    }
    try {
      host.close && host.close();
    } catch {
      /* gone */
    }
    // The scratch folder is wiped at the **start** of the next run rather than here: the
    // exe copy and the WebView2 profile are still held by the process we just killed, and
    // an EPERM from here would mask whatever the session actually failed on.
    for (const f of ['flow.cfg', 'chrome.cfg']) {
      try {
        fs.rmSync(path.join(SCRATCH, f), { force: true });
      } catch {
        /* nothing there */
      }
    }
    if (!keep) {
      try {
        fs.rmSync(SCRATCH, { recursive: true, force: true });
      } catch (e) {
        console.log(`(scratch folder left behind: ${e.message}; the next run clears it)`);
      }
    }
  }
}

main().catch((e) => {
  const msg = e && e.message ? e.message : String(e);
  // A guard refusal is not a verdict about the app: nothing ran, and what stopped it is
  // what is on the operator's screen. It exits the house `not measured` code
  // (`tools\check-report.ps1`: 0 passed, 1 failed, 4 not measured), which
  // `verify-artifact.ps1` reads as NOT MEASURED — never this probe's own 1, which would
  // arrive in a board report looking like a broken store.
  if (e && e.code === 'EFOREIGN') {
    console.error(msg);
    console.error(`not measured: the probe refused before it started (exit ${EXIT_NOT_MEASURED})`);
    process.exitCode = EXIT_NOT_MEASURED;
    return;
  }
  console.error(`probe error: ${msg}`);
  process.exitCode = 1;
});
