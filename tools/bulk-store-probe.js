// The #73 *Store selected* button, measured in a live session before, during and after a
// Stop: real exe, real WebView2, real (throwaway) vault, real clicks, and a loopback host
// that trickles its body so one item is genuinely in flight when Stop is pressed.
//
// Why: the button's busy state is *derived* state, and a Rust test cannot see it. The
// defect this probe exists to keep fixed: `jobState("store")` answers "cancelled" for a
// job that ended cancelled too, and the backend keeps finished rows in its snapshot until
// some unrelated job prunes them (KEEP_FINISHED, jobs.rs) while the strip itself shows a
// finished row for only SHOW_FINISHED_MS (12 s, ActivityBar.svelte). So an earlier version
// of this button read `storing || jobState("store") === "cancelled"` into both `disabled`
// and the label, and one press of Stop cost the user the button for the rest of the
// session - disabled, and reading "Storing..." with nothing running. That is a lockout and
// a wrong verdict at once (DEVELOPMENT invariant 24). Only a live page can show the three
// readings that matter: armed before, honestly busy during, armed again after.
//
// What it asserts, in the page:
//   * before      - enabled, text exactly "Store selected";
//   * during      - disabled, text the running word, and a live strip row for the job;
//   * after Stop  - disabled, text the stopping word, while the job is still unfinished,
//                   with the fixture host's own evidence that the second item's body was
//                   mid-stream when Stop landed;
//   * after run   - enabled again, text exactly "Store selected", taken at the only moment it
//                   can honestly be taken: the ledger row is finished, the strip's row has
//                   become the finished one, and the view's own invoke has returned the run's
//                   sentence (until then the button is honestly busy with that request);
//   * past 12 s   - still enabled and still exactly "Store selected" after its row has left
//                   the visible strip, while `list_jobs` still holds the cancelled-and-finished
//                   row the old derivation read as busy for the rest of the session; and that
//                   old rule, evaluated live on the row still in the ledger, says busy here
//                   while the button says armed - the divergence is measured, not asserted;
//   * examination - a 3 000-row selection whose classification spans seconds: armed before,
//                   "Examining..." with a real done/total and a reachable Stop while it
//                   classifies, "stopping..." after Stop, then armed again with a report that
//                   names how many rows it examined, how many it did not, and never claims
//                   anything was stored or that there was "nothing to store".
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
/** The strip shows a finished row for this long (ActivityBar.svelte SHOW_FINISHED_MS). The
 *  "after" reading has to be taken past it, because that is the window where the strip no
 *  longer says anything about the job while the backend ledger still holds the row. */
const SHOW_FINISHED_MS = 12_000;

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
      /^(store selected|storing\\u2026|stopping\\u2026|examining\\u2026|storing\\.\\.\\.|stopping\\.\\.\\.|examining\\.\\.\\.)$/i.test(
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
      finished: r.classList.contains('activity-done'),
    }));
    return {
      button: b ? text(b) : null,
      disabled: b ? b.disabled === true : null,
      strip: rows,
      report: text(document.querySelector('.report-text')),
      hint: text(document.querySelector('.view-toolbar .hint')),
      // The block the view renders for items whose bytes reached the vault and still
      // have nothing to draw. Read off the DOM, because "the batch kept the store
      // path's sentence" is a claim about the screen, not about a Rust field. The
      // item's title is dropped from the row: this report prints no titles, they
      // belong to the machine that ran it.
      notes: [...document.querySelectorAll('.report details')]
        .filter((d) => /nothing to show in the grid/i.test(text(d.querySelector('summary')) || ''))
        .map((d) => ({
          heading: text(d.querySelector('summary')),
          rows: [...d.querySelectorAll('li')].map((li) => {
            const t = text(li.querySelector('strong')) || '';
            return (text(li) || '').slice(t.length).replace(/^[^a-z]+/i, '');
          }),
        })),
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

  /** Click the view's *Store selected* button, in the DOM, as a user presses it. */
  pressStore: `(async () => {
    ${SNAP}
    const b = storeButton();
    if (!b) return { err: 'no Store selected button to press' };
    if (b.disabled) return { err: 'the button was disabled before it was pressed' };
    b.click();
    return { ok: true };
  })()`,

  /** Click the activity strip's Stop for the bulk store row, in the DOM. */
  pressStop: `(async () => {
    const text = (el) => (el && el.textContent ? el.textContent.replace(/\\s+/g, ' ').trim() : '');
    const rows = [...document.querySelectorAll('.activity-row:not(.activity-done)')];
    const row = rows.find((r) => /bulk store/i.test(text(r)));
    if (!row) return { err: 'no live bulk store row in the strip; rows=' + rows.map(text).join('|') };
    const btn = row.querySelector('button.danger');
    if (!btn) return { err: 'the bulk store row has no Stop button' };
    btn.click();
    return { ok: true, row: text(row) };
  })()`,
};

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
              r.finished ? '[finished]' : '[live]',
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
    return `| ${s.name} | ${label(s.button)} | ${s.disabled === true ? 'disabled' : s.disabled === false ? 'enabled' : 'no button'} | ${strip} |`;
  });

  const out = [];
  out.push('# Bulk *Store selected*: the button, measured before, during and after a Stop');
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
  out.push('| when | button label | state | what the activity strip held |');
  out.push('| --- | --- | --- | --- |');
  out.push(...rows);
  out.push('');
  out.push('## What the backend said');
  out.push('');
  out.push(`- the run: ${q(facts.summary)}`);
  out.push(`- ledger at finish: kind \`store\`, cancelled ${yes(facts.job.cancelled)}, finished ${yes(facts.job.finished)},`);
  out.push(`  \`done/total = ${facts.job.done}/${facts.job.total}\`, note ${q(facts.job.note)}`);
  // The holes a run leaves inside a success, read off the screen rather than out of the
  // command's return value: a report field nobody renders is not something the user has.
  out.push(`- what the view printed for items that were stored and still have nothing to draw,`);
  out.push(`  read off the DOM with the item titles dropped:`);
  if (!(facts.notes || []).length) {
    out.push(`  nothing — no stored item was reported with a missing tile.`);
  }
  for (const n of facts.notes || []) {
    out.push(`  ${q(n.heading)}: ${n.rows.map((r) => q(r)).join(', ') || 'NO ROWS'}`);
  }
  out.push(`  Each sentence is the store path's own — the one the Sources button prints for one`);
  out.push(`  item — and the strip's line carries the count, so the hole is visible with the block`);
  out.push(`  closed. It is not counted as a refusal: those bytes are in the vault.`);
  out.push(`- the strip's finished row left the view after ${SHOW_FINISHED_MS / 1000} s; the ledger still holds that`);
  out.push(`  row (\`cancelled: ${yes(facts.ledgerStillHolds.cancelled)}, finished: ${yes(facts.ledgerStillHolds.finished)}\`), and the`);
  out.push(`  old derivation, evaluated live on that same row, still calls it busy (${yes(facts.oldRuleBusy)}) while`);
  out.push(`  the button on screen reads \`${String(facts.afterButton).replace(/\u2026/g, '...')}\` and is enabled. The gap between those`);
  out.push(`  two is the point: the ledger keeps its history, the control no longer reads a finished row as work.`);
  out.push(`- fixture host (this process's own server, 127.0.0.1 only): it was asked for`);
  out.push(`  \`/slow.mp4\` exactly once ${yes(facts.host.hits['/slow.mp4'] === 1)}; the body had started and had not`);
  out.push(`  finished when Stop landed ${yes(facts.host.slowStarted && !facts.host.slowDone)}; the client hung up before`);
  out.push(`  the body ended ${yes(facts.host.slowAbandoned)}. So an item really was in flight to stop. Piece counts`);
  out.push(`  are deliberately not printed: how many pieces fit between two samples is a timing question,`);
  out.push(`  and a tracked report cannot be a timing question.`);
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
  out.push(`  was never finished must never print. The view's report line is that same sentence, and the`);
  out.push(`  ledger row says cancelled ${yes(e.cancelled)}, finished ${yes(e.finished)}.`);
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
      if (s.report) console.log(`  report ${JSON.stringify(s.report)}`);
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
    // flight the button is honestly busy with *that*, not with the job), and the strip has to
    // have turned its row into the finished one. That moment - finished row on screen, answer
    // in hand - is exactly where the old derivation kept the button locked and reading
    // "Storing...", because `jobState("store")` answered "cancelled" for a row that had
    // finished cancelled and nothing ever pruned it.
    let afterRun = null;
    let lastAfter = null;
    for (let i = 0; i < 120; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      lastAfter = s;
      const finishedRow = (s.strip || []).find((r) => /bulk store/i.test(r.text || '') && r.finished);
      if (s.disabled === false && s.button === 'Store selected' && finishedRow) {
        afterRun = s;
        break;
      }
      await sleep(150);
    }
    if (!afterRun) {
      throw new Error(
        'the button never re-armed with the finished row on screen and the run\'s answer in hand; ' +
          `last read ${JSON.stringify({ button: lastAfter && lastAfter.button, disabled: lastAfter && lastAfter.disabled, strip: lastAfter && lastAfter.strip })}`,
      );
    }
    record('after-run', afterRun);

    // ---- past SHOW_FINISHED_MS: the strip says nothing about the job any more ----
    const finishedAt = (job.finishedAt || 0) * 1000;
    const waitMs = Math.max(0, SHOW_FINISHED_MS + 1500 - (Date.now() - finishedAt));
    console.log(`\nwaiting out the strip's finished-row window (+${waitMs} ms)`);
    await sleep(waitMs);
    const after = await ev(withSnap(PAGE.snapJobs));
    const ledger = storeRow(after.jobs);
    record('after-strip-expiry', after);
    console.log(`  ledger still holds: ${JSON.stringify(ledger)}`);

    // The old derivation, evaluated live on the row this page's own ledger still holds:
    // `storing || jobState("store") === "cancelled"`, where `jobState` answers from the last
    // row of that kind, finished or not. That row is cancelled-and-finished, so the old rule
    // says "busy" here - which is the whole defect. It is printed next to what the button
    // actually says, so the divergence is measured rather than asserted.
    const oldRuleBusy = !!ledger && (ledger.cancelled === true || ledger.finished === false);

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
    // the strip's row is the finished one, and the view has its answer in hand.
    let examArmed = null;
    let lastExam = null;
    for (let i = 0; i < 150; i += 1) {
      const s = await ev(withSnap(PAGE.snapJobs));
      lastExam = s;
      const finishedRow = (s.strip || []).find((r) => /bulk store/i.test(r.text || '') && r.finished);
      if (s.disabled === false && s.button === 'Store selected' && finishedRow && s.report) {
        examArmed = s;
        break;
      }
      await sleep(150);
    }
    if (!examArmed) {
      throw new Error(
        'the button never re-armed after the stopped examination; last read ' +
          JSON.stringify({ button: lastExam && lastExam.button, disabled: lastExam && lastExam.disabled, report: lastExam && lastExam.report }),
      );
    }
    record('exam-armed', examArmed);
    const examLedger = storeRow(examArmed.jobs) || examEnd.job;

    const checks = [
      {
        name: 'armed before the run',
        ok: seen[0].button === 'Store selected' && seen[0].disabled === false,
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
        name: 'one item was genuinely in flight when Stop was pressed',
        ok: host.slowStarted && !host.slowDone && host.slowAbandoned,
        detail: `slow body started=${host.slowStarted}, not finished when Stop landed=${!host.slowDone}, client hung up mid-body=${host.slowAbandoned}`,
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
        // The item this run stored is in the vault with no first frame, and the store
        // path said so in a sentence. Whether the batch swallowed that sentence or
        // showed it is a question about the screen, so it is read off the DOM: the
        // view's own block, with the sentence verbatim and the count in its heading.
        name: 'the stored item with nothing to draw is named on screen, in the store path\'s own words',
        ok:
          (afterRun.notes || []).length === 1 &&
          (afterRun.notes[0].rows || []).length === 1 &&
          afterRun.notes[0].rows[0] === 'stored, but no first-frame thumbnail — Windows has no codec for that format' &&
          /^1 stored item with nothing to show in the grid/.test(afterRun.notes[0].heading || '') &&
          /; 1 is in the vault with no tile \(see details\)/.test(afterRun.report || ''),
        detail: `block ${JSON.stringify(afterRun.notes && afterRun.notes[0] && afterRun.notes[0].heading)} -> ${JSON.stringify(
          afterRun.notes && afterRun.notes[0] && afterRun.notes[0].rows
        )}, and the strip's line counts it too`,
      },
      {
        name: 're-armed with the finished row on screen and the run answered in the view',
        ok:
          afterRun.disabled === false &&
          afterRun.button === 'Store selected' &&
          !!(afterRun.strip || []).find((r) => /bulk store/i.test(r.text || '') && r.finished) &&
          !!afterRun.report &&
          afterRun.report === job.note,
        detail: `${afterRun.button} / disabled=${afterRun.disabled} / finished strip row present / report line matches the note`,
      },
      {
        name: 'still armed after its row left the strip, and the ledger still holds it',
        ok:
          after.disabled === false &&
          after.button === 'Store selected' &&
          !after.strip.some((r) => /bulk store/i.test(r.text || '')) &&
          !!ledger &&
          ledger.finished === true &&
          ledger.cancelled === true,
        detail: `${after.button} / disabled=${after.disabled} / strip mentions the job=${after.strip.some((r) => /bulk store/i.test(r.text || ''))} / ledger row cancelled=${ledger && ledger.cancelled} finished=${ledger && ledger.finished}`,
      },
      {
        name: 'the old rule still calls that held row busy, and the button does not',
        ok: oldRuleBusy === true && after.disabled === false && after.button === 'Store selected',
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
        name: 'the view printed that sentence and the button re-armed',
        ok:
          examArmed.report === examNote &&
          examArmed.disabled === false &&
          examArmed.button === 'Store selected',
        detail: `${examArmed.button} / disabled=${examArmed.disabled} / the report line is the ledger's own sentence`,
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
      host: {
        requests: host.requests,
        hits: host.hits,
        slowStarted: host.slowStarted,
        slowDone: host.slowDone,
        slowAbandoned: host.slowAbandoned,
      },
      job: { cancelled: job.cancelled, finished: job.finished, done: job.done, total: job.total, note: job.note },
      ledgerStillHolds: { cancelled: ledger && ledger.cancelled, finished: ledger && ledger.finished },
      oldRuleBusy,
      afterButton: after.button,
      summary: afterRun.report || job.note,
      notes: afterRun.notes || [],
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
