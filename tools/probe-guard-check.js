// Self-check for `tools/probe-guard.js` — no vault, no exe, no window, no network.
//
// Why this exists: the guard exists so that a probe **refuses** instead of closing a
// GoonFlow it did not start, and the interesting case is the one where the probe cannot find
// out what is running. A guard that reports "nothing foreign" when its own query failed is a
// check that cannot fail (the bug #80 removed from `verify-artifact.ps1` in `1d95a06`), so this
// file pins four things, all of them decided by stubbing the process query rather than by
// trusting the reader to arrange a stray instance:
//
//   1. a clean answer (only this probe's own instances, sentinel present) -> no refusal;
//   2. a foreign instance -> refusal naming the pid and the path, tagged `EFOREIGN`;
//   3. a process list that **cannot be read** (the query throws) -> refusal, not a pass;
//   4. a reply without the `PROBE-GUARD-OK` sentinel -> refusal, because an answer that
//      cannot prove it ran is not evidence that nothing is running.
//
// Plus the exit-code mapping the probes share: both refusals are *not measured* (4), per the
// house vocabulary in `tools\check-report.ps1` (#80).
//
//   node tools/probe-guard-check.js          # exits 0 when the guard behaves, 1 when it does not
//
// The scratch folder is a path under the temp dir that this check never creates: the guard
// only compares strings, it never touches the filesystem.
'use strict';

const path = require('path');
const os = require('os');
const Module = require('module');

const GUARD = path.join(__dirname, 'probe-guard.js');
const SCRATCH = path.join(os.tmpdir(), 'goon-probe-guard-check');
const SENTINEL = require(GUARD).SENTINEL;

const results = [];
function check(name, ok, detail) {
  results.push({ name, ok, detail });
  console.log(`${ok ? 'ok  ' : 'FAIL'}  ${name}${detail ? ` — ${detail}` : ''}`);
}

/** Runs `fn` with `child_process.execSync` replaced by `stub`, so the guard's view of the
 *  process list is whatever the case is about. A Proxy forwards everything else to the real
 *  module, so the guard keeps its real `spawn`/`path` behaviour and only the query is faked.
 *  The module cache entry is dropped on both sides so each case gets a fresh closure. */
function withExecSync(stub, fn) {
  const realLoad = Module._load;
  Module._load = function (request, parent, isMain) {
    const real = realLoad.call(this, request, parent, isMain);
    if (request !== 'child_process') return real;
    return new Proxy(real, {
      get: (target, key) => (key === 'execSync' ? stub : Reflect.get(target, key)),
    });
  };
  try {
    delete require.cache[require.resolve(GUARD)];
    return fn();
  } finally {
    Module._load = realLoad;
    delete require.cache[require.resolve(GUARD)];
  }
}

const mine = path.join(SCRATCH, 'GoonFlow.exe');

// 1. The guard's own answer when everything on the box belongs to the probe.
let outcome = withExecSync(() => `4242,${mine}\n${SENTINEL}\n`, () => {
  const g = require(GUARD);
  try {
    return { refused: false, foreign: g.assertNoForeignInstance(SCRATCH) };
  } catch (e) {
    return { refused: true, message: e.message, code: e.code };
  }
});
check(
  'a process list holding only the probe\'s own copy is not a refusal',
  !outcome.refused && outcome.foreign.length === 0,
  `foreign=${JSON.stringify((outcome.refused ? outcome.message : outcome.foreign) || '')}`
);

// 2. A foreign instance is named by pid and path, and the refusal is tagged.
outcome = withExecSync(
  () => `4242,${mine}\n777,C:\\Users\\op\\build\\release\\GoonFlow.exe\n${SENTINEL}\n`,
  () => {
    const g = require(GUARD);
    try {
      g.assertNoForeignInstance(SCRATCH);
      return { refused: false };
    } catch (e) {
      return { refused: true, message: e.message, code: e.code };
    }
  }
);
check(
  'an instance outside the scratch folder is refused by pid and path',
  outcome.refused &&
    outcome.message.includes('pid 777') &&
    outcome.message.includes('release\\GoonFlow.exe') &&
    outcome.code === 'EFOREIGN',
  outcome.refused ? `code=${outcome.code}` : 'it ran anyway'
);

// 3. The query **fails**: no PowerShell, blocked, crashed. This is the case the old version
//    answered as "nothing foreign", which let the caller straight into `taskkill /IM`.
outcome = withExecSync(
  () => {
    const e = new Error('powershell not found');
    e.status = 9009;
    throw e;
  },
  () => {
    const g = require(GUARD);
    try {
      g.assertNoForeignInstance(SCRATCH);
      return { refused: false };
    } catch (e) {
      return { refused: true, message: e.message, code: e.code };
    }
  }
);
check(
  'a process list that cannot be read is a refusal, not a pass',
  outcome.refused &&
    outcome.message.includes('could not read the process list') &&
    outcome.message.includes('9009') &&
    outcome.code === 'EFOREIGN',
  outcome.refused ? `code=${outcome.code}` : 'it ran anyway'
);

// 4. The query answered, but without the sentinel: a truncated or swallowed reply. Rows that
//    look fine are not proof, because the rows are all this probe’s own either way.
outcome = withExecSync(() => `4242,${mine}\n`, () => {
  const g = require(GUARD);
  try {
    g.assertNoForeignInstance(SCRATCH);
    return { refused: false };
  } catch (e) {
    return { refused: true, message: e.message, code: e.code };
  }
});
check(
  'a reply without the sentinel is refused (an unknown list is not an empty one)',
  outcome.refused && outcome.message.includes('could not read the process list') && outcome.code === 'EFOREIGN',
  outcome.refused ? `code=${outcome.code}` : 'it ran anyway'
);

// 5. Empty-but-proven is still empty: the sentinel on its own must not refuse, or the guard
//    would block every normal run on a machine with nothing running.
outcome = withExecSync(() => `${SENTINEL}\n`, () => {
  const g = require(GUARD);
  try {
    return { refused: false, foreign: g.assertNoForeignInstance(SCRATCH) };
  } catch (e) {
    return { refused: true, message: e.message };
  }
});
check(
  'a proven-empty process list is not a refusal',
  !outcome.refused && outcome.foreign.length === 0,
  outcome.refused ? outcome.message : 'ok'
);

// 6. The vocabulary: both refusals are `not measured`, which is what `verify-artifact.ps1`
//    reads as NOT MEASURED. A refusal is not an app failure.
const g = require(GUARD);
check(
  'EXIT_NOT_MEASURED is 4, the code tools\\check-report.ps1 and verify-artifact.ps1 agree on',
  g.EXIT_NOT_MEASURED === 4,
  `got ${g.EXIT_NOT_MEASURED}`
);

const failed = results.filter((r) => !r.ok);
console.log(`\n${results.length - failed.length}/${results.length} guard cases OK`);
if (failed.length) {
  console.log('probe-guard is wrong: ' + failed.map((f) => f.name).join('; '));
  process.exitCode = 1;
}
