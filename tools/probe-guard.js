// One rule, one copy: a tool that stops GoonFlow by **image name** may only run when every
// GoonFlow on the box is its own.
//
// `taskkill /IM GoonFlow.exe` cannot tell a probe's scratch copy from the operator's
// session, and it cannot tell a debug build from the release artifact either - they are all
// `GoonFlow.exe`. So the image name is never the question; the **path** is. A process
// started from anywhere outside this probe's scratch folder is not this probe's to close,
// and a process whose path cannot be read is not one either: an unknown instance is not one
// a probe gets to kill.
//
// #80 wrote this rule into `tools\filter-ui-probe.js` (and the same refusal into
// `smoke-release.ps1`, `close-exit-test.ps1`, `panic-tap-test.ps1`, which exit 4 instead of
// throwing). `tools\bulk-store-probe.js` needs it too, and a third probe will want it next
// week, so it lives here: two copies of a safety rule drift, and the copy that fires is the
// one nobody read. Same reason `tools\asset-digests.ps1` exists.
//
//   const { assertNoForeignInstance } = require('./probe-guard');
//   // before the probe clears its scratch folder, kills anything, or starts a copy:
//   assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
//
// `killForeign` is an opt-in the *operator* types, never a default: passing it says out
// loud that the instance on screen is yours to close.
'use strict';

const { execSync } = require('child_process');
const path = require('path');

/** The GoonFlow instances `scratch` does not own: every process whose path is not under
 *  that folder. A process whose path cannot be read counts as foreign - an unknown instance
 *  is not one a probe gets to kill. Returns one line per instance, `pid N: <path>`, already
 *  phrased for the refusal message. */
function foreignInstances(scratch) {
  let out = '';
  try {
    out = execSync(
      'powershell -NoProfile -Command "Get-Process GoonFlow -ErrorAction SilentlyContinue | ForEach-Object { \'\' + $_.Id + \',\' + $_.Path }"',
      { encoding: 'utf8' },
    );
  } catch {
    // No Get-Process, no GoonFlow, or the query itself failed: treat it as "nothing found",
    // which is what the callers were doing before this rule existed.
    return [];
  }
  const mine = path.join(scratch, 'GoonFlow.exe').toLowerCase();
  const rows = out
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  const foreign = [];
  for (const row of rows) {
    const i = row.indexOf(',');
    const id = i > 0 ? row.slice(0, i) : '?';
    const p = i > 0 ? row.slice(i + 1).trim() : '';
    if (!p) {
      foreign.push(`pid ${id}: path unreadable (treated as not this probe's)`);
    } else if (
      p.toLowerCase() !== mine.toLowerCase() &&
      !p.toLowerCase().startsWith(scratch.toLowerCase() + path.sep)
    ) {
      foreign.push(`pid ${id}: ${p}`);
    }
  }
  return foreign;
}

/** Refuse to run beside an instance this tool did not start. Throws with a message naming
 *  every foreign pid and path, so the operator can see what is on the screen rather than
 *  being told the probe "failed". With `killForeign`, it logs what it is about to close and
 *  returns; closing is the caller's job, because only the caller knows whether the sweep is
 *  a startup `taskkill /IM GoonFlow.exe /F` or a teardown `/F /T`. */
function assertNoForeignInstance(scratch, { killForeign = false } = {}) {
  const foreign = foreignInstances(scratch);
  if (!foreign.length) return [];
  if (!killForeign) {
    throw new Error(
      `refusing to run: GoonFlow is already running outside this probe's scratch folder:\n  ${foreign.join(
        '\n  ',
      )}\n` +
        'this probe closes every GoonFlow process by image name, so it would close a session that is not its own - ' +
        'including a release artifact someone is field-testing. Close that instance, or pass --kill-foreign if it is yours to close.',
    );
  }
  console.log(`--kill-foreign: closing ${foreign.length} instance(s) this probe did not start`);
  return foreign;
}

module.exports = { foreignInstances, assertNoForeignInstance };
