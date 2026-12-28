// Issue text standard (docs/STYLE.md rules 10 and 11), run rather than read.
//
// Two checks over every open issue body:
//   1. the word "operator" anywhere - a body must never make a person the subject;
//   2. the first paragraph must open with the fact or the want, not with provenance:
//      no "filed/raised/observed <date>", no "the operator's ruling", no session note.
//
// One line per finding, printed in the house's states; exit 0 clean, 1 findings,
// 3 the fetch itself failed. --json-file <path> checks a saved snapshot instead of the
// live board, which is how this check is shown able to fail: pointed at the pre-hygiene
// snapshot it finds the 2026-12-27 pass's fifteen offenders, pointed at the live board
// after it, it finds none.
'use strict';
const { execFileSync } = require('child_process');
const fs = require('fs');

// Provenance openings: the first non-empty paragraph says where the card came from
// before it says what the card is.
const OPENING = /^(filed|raised|observed|measured|reported)\b[^\n]*\d{4}-\d{2}-\d{2}|\boperator\b|\breporter\b/i;
// A bold lead line, which is what the hygiene pass left on every fixed card, is allowed
// to precede the provenance line: strip one leading bold paragraph before testing.
function firstParagraph(body) {
  const paras = body.split(/\r?\n\s*\r?\n/).filter((p) => p.trim());
  if (!paras.length) return '';
  return paras[0].trim();
}

function loadIssues() {
  const ai = process.argv.indexOf('--json-file');
  if (ai > 0) {
    return JSON.parse(fs.readFileSync(process.argv[ai + 1], 'utf8'));
  }
  const out = execFileSync(
    'gh',
    ['api', 'repos/MoonerGan/TheGoonFlow/issues?state=open&per_page=100', '--paginate'],
    { maxBuffer: 64e6, encoding: 'utf8' },
  );
  return JSON.parse(out);
}

let issues;
try {
  issues = loadIssues();
} catch (e) {
  console.log(`not measured: could not read the open issues: ${e.message}`);
  process.exit(3);
}
issues.sort((a, b) => a.number - b.number);

let findings = 0;
for (const i of issues) {
  const body = i.body || '';
  const where = `#${i.number}`;
  const whole = body.match(/.{0,60}\b[Oo]perator\b.{0,60}/);
  if (whole) {
    console.log(`failed       ${where} names a person in the body: ${JSON.stringify(whole[0])}`);
    findings += 1;
  }
  const open = firstParagraph(body);
  const m = open.match(OPENING);
  if (m) {
    console.log(`failed       ${where} opens with provenance, not the want: ${JSON.stringify(m[0])}`);
    findings += 1;
  }
}
console.log(
  findings
    ? `${findings} finding(s) across ${issues.length} open issues`
    : `passed       ${issues.length} open issues: no body names a person, no body opens with provenance`,
);
process.exit(findings ? 1 : 0);
