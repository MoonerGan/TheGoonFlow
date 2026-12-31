// The JS reader for the noise rule. The rule itself lives in test-noise.txt — one file,
// read by run-test.ps1 (PowerShell) and by this module (Node), so a probe and the test
// harness cannot drift to two different answers about what counts as noise.
'use strict';
const fs = require('node:fs');
const path = require('node:path');

const FILE = path.join(__dirname, 'test-noise.txt');

/** The rules as they are on disk right now. Re-read every call: a rule edited by hand has
 *  to take effect without anyone restarting the thing that reads it. */
function rules() {
  return fs
    .readFileSync(FILE, 'utf8')
    .split(/\r?\n/)
    .map((l) => l.trim())
    .filter((l) => l && !l.startsWith('#'))
    .map((l) => new RegExp(l));
}

/** Is this line noise? */
function isNoise(line, rs = rules()) {
  return rs.some((re) => re.test(line));
}

/** Drop the noise lines from a whole log's text. */
function strip(text) {
  const rs = rules();
  return text
    .split(/\r?\n/)
    .filter((l) => !isNoise(l, rs))
    .join('\n');
}

module.exports = { FILE, rules, isNoise, strip };
