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
// The other half of that sentence, which the first version of this file got wrong: an
// **unknown process list is not an empty one**. Asking Windows what is running can fail -
// PowerShell blocked or missing, a session where `Get-Process` errors out, an encoding that
// eats the output - and a guard that answers "nothing foreign" to a question it could not
// hear is a check that cannot fail, which is the bug #80 removed from `verify-artifact.ps1`
// in `1d95a06`: a step that could not measure reported PASS. So the query has to **prove it
// ran**: PowerShell is told to print a sentinel after the process rows, and a reply without
// that sentinel is a refusal, not a clean pass. The exit code cannot carry that signal,
// because `Get-Process -ErrorAction SilentlyContinue` with no matches exits non-zero on some
// hosts - which is why the sentinel is the proof and the exit code is only detail.
//
//   const { assertNoForeignInstance } = require('./probe-guard');
//   // before the probe clears its scratch folder, kills anything, or starts a copy:
//   assertNoForeignInstance(SCRATCH, { killForeign: process.argv.includes('--kill-foreign') });
//
// `killForeign` is an opt-in the *operator* types, never a default: passing it says out
// loud that the instance on screen is yours to close.
//
// Both refusals - a foreign instance, and a process list that could not be read - are
// **not measured**: nothing ran, and neither is an app defect. They throw an error tagged
// `EFOREIGN` and callers exit `EXIT_NOT_MEASURED` (4), the house vocabulary `#80` settled in
// `tools\check-report.ps1` (0 passed, 1 failed, 4 not measured) that `verify-artifact.ps1`
// reads as NOT MEASURED. A probe that refuses because of what is on the operator's screen
// must not arrive in a board report as a failed app check. A caller maps it with
// `if (e && e.code === 'EFOREIGN')`, which is what both probes do in their top-level catch.
//
// `tools\probe-guard-check.js` is this file's own check: it stubs the process query, so all
// four answers are forced with no vault, no exe and no window. Run it after any edit here.
'use strict';

const { execSync } = require('child_process');
const path = require('path');

/** The exit code for "this tool measured nothing", per `tools\check-report.ps1` (#80). */
const EXIT_NOT_MEASURED = 4;

/** Printed after the process rows. Its presence is the only proof that the query ran and
 *  that what came back is the whole answer rather than a truncation of it. */
const SENTINEL = 'PROBE-GUARD-OK';

/** The process query. Rows are `<id>,<path>`; the sentinel rides on the last line.
 *
 *  The per-row `try` and `$ErrorActionPreference='Stop'` are defensive, and measured as
 *  defensive rather than as a fix: on this box `Get-Process` answers an inaccessible `.Path`
 *  with an **empty string** (measured against `System`, `csrss`, `wininit` and two service
 *  hosts — both the old direct form and this form printed `736,` `936,` `156,` `4,` `928,`),
 *  so no instance disappeared. The form here keeps the row on a host where the property
 *  throws instead, because a dropped row is an instance the guard would then believe is not
 *  running. An empty path is refused by `foreignInstances`, which is what "unreadable means
 *  foreign" has to mean in code.
 *
 *  The sentinel is printed by PowerShell itself, so it only appears when PowerShell ran.
 *  `Get-Process -ErrorAction SilentlyContinue` stays silent for "no such process", the one
 *  case that must not be a refusal: the live control with the final query and no GoonFlow
 *  running printed `foreign = []` at exit 0, so the Stop preference does not turn an empty
 *  list into a refusal.
 */
const QUERY =
  'powershell -NoProfile -Command "$ErrorActionPreference=\'Stop\'; ' +
  'Get-Process GoonFlow -ErrorAction SilentlyContinue | ForEach-Object { $p = $null; ' +
  "try { $p = [string]$_.Path } catch { $p = '' }; '' + $_.Id + ',' + $p }; " +
  `'${SENTINEL}'"`;

/** The refusal for "I could not find out". Same shape as the foreign refusal: name what is
 *  unknown, say what would have been proven, and refuse. */
function couldNotRead(detail) {
  const e = new Error(
    `refusing to run: probe-guard could not read the process list${detail ? ` (${detail})` : ''}, ` +
      'so it cannot prove that every GoonFlow on this box belongs to this probe. ' +
      'An unknown process list is not an empty one: this probe stops GoonFlow by image name, ' +
      'so running without that proof could close a session that is not its own - including a ' +
      'release artifact someone is field-testing.',
  );
  e.code = 'EFOREIGN';
  return e;
}

/** The GoonFlow instances `scratch` does not own: every process whose path is not under
 *  that folder. A process whose path cannot be read counts as foreign - an unknown instance
 *  is not one a probe gets to kill. Returns one line per instance, `pid N: <path>`, already
 *  phrased for the refusal message.
 *
 *  **Throws** when the process list cannot be read: the query did not run, or it answered
 *  without the sentinel. Silence is never "no GoonFlow is running" (see the header). */
function foreignInstances(scratch) {
  let out = '';
  try {
    out = execSync(QUERY, { encoding: 'utf8' });
  } catch (e) {
    const why =
      e && e.status !== undefined && e.status !== null
        ? `exit ${e.status}`
        : e && e.code
          ? `spawn failed: ${e.code}`
          : 'the query did not run';
    throw couldNotRead(why);
  }
  const lines = out
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter(Boolean);
  if (!lines.length || lines[lines.length - 1] !== SENTINEL) {
    // No sentinel: the answer is not trustworthy, whether the query died quietly, printed
    // nothing, or was cut short. This is the case a non-zero exit code cannot tell apart
    // from "no processes matched", so the marker decides.
    throw couldNotRead(
      `the reply ended with ${lines.length ? JSON.stringify(lines[lines.length - 1]) : 'no output'} ` +
        `instead of ${SENTINEL}`
    );
  }
  const rows = lines.slice(0, -1);
  const mine = path.join(scratch, 'GoonFlow.exe').toLowerCase();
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
 *  a startup `taskkill /IM GoonFlow.exe /F` or a teardown `/F /T`.
 *
 *  Both refusals carry `err.code === 'EFOREIGN'`, which is how a caller maps them to
 *  `EXIT_NOT_MEASURED` instead of its own "the app is broken" code. */
function assertNoForeignInstance(scratch, { killForeign = false } = {}) {
  const foreign = foreignInstances(scratch);
  if (!foreign.length) return [];
  if (!killForeign) {
    const e = new Error(
      `refusing to run: GoonFlow is already running outside this probe's scratch folder:\n  ${foreign.join(
        '\n  ',
      )}\n` +
        'this probe closes every GoonFlow process by image name, so it would close a session that is not its own - ' +
        'including a release artifact someone is field-testing. Close that instance, or pass --kill-foreign if it is yours to close.',
    );
    e.code = 'EFOREIGN';
    throw e;
  }
  console.log(`--kill-foreign: closing ${foreign.length} instance(s) this probe did not start`);
  return foreign;
}

module.exports = { foreignInstances, assertNoForeignInstance, couldNotRead, EXIT_NOT_MEASURED, SENTINEL };
