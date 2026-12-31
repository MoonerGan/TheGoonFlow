// Turns cargo's whole test stream into a log a person can read: the verdict rows, the error
// blocks, and a tail of the stream. What it drops is named in test-noise.txt — one rule file,
// not a copy in every tool. The raw stream stays behind in cargo-test-raw.log, which the
// harness overwrites on the next run, so the untouched answer is available until then and
// costs disk once rather than once per tag.
//
// usage: node test-log-filter.js <raw-log> <verdict-log> [tag] [cargo-exit] [budget-bytes]
// exit:  0 within budget, 3 over budget, 2 nothing to read
'use strict';
const fs = require('node:fs');
const { isNoise, FILE: RULES } = require('./test-noise.js');

const [rawPath, outPath, tag = '-', exit = '-', budgetArg = ''] = process.argv.slice(2);
const BUDGET = Number(budgetArg || 5 * 1024 * 1024);
const TAIL = 200;
const BLOCK_MAX = 40;
const VERDICT = /^(error|error\[|warning:|panicked|failures:|test result:)/;

if (!fs.existsSync(rawPath)) {
  console.log(`nothing to read: ${rawPath} does not exist`);
  process.exit(2);
}

// Out-File -Encoding utf8, which run-test.ps1 writes the raw stream with, puts a BOM on the
// first line. Without this a verdict row on line 1 would not match a ^ rule and would be lost
// from the kept rows.
const lines = fs.readFileSync(rawPath, 'utf8').replace(/^\uFEFF/, '').split(/\r?\n/);
const rawSize = fs.statSync(rawPath).size;
const kept = [];
let droppedNoise = 0;
let other = 0;
let inBlock = false;
let blockLines = 0;

for (const l of lines) {
  if (isNoise(l)) {
    droppedNoise += 1;
    inBlock = false;
    continue;
  }
  if (VERDICT.test(l)) {
    kept.push(l);
    inBlock = true;
    blockLines = 1;
    continue;
  }
  // An error or failure block is the indented lines under its heading. Without this the
  // verdict says `error[E0308]` and the reason it cannot be read from this file.
  if (inBlock && blockLines < BLOCK_MAX && /^\s+\S/.test(l)) {
    kept.push(l);
    blockLines += 1;
    continue;
  }
  inBlock = false;
  other += 1;
}

// The tail is the end of the same stream the verdict rows were taken from, so on a short log (or
// a run whose last rows are verdict rows) the two sets overlap. Without this the same line is
// printed twice in a log meant to be read once.
const seen = new Set(kept);
const tail = lines.slice(-TAIL).filter((l) => l.trim() !== '' && !isNoise(l) && !seen.has(l));
const head = [
  `# cargo-test verdict log — tag ${tag}, cargo exit ${exit}`,
  `# raw stream: ${lines.length} lines, ${rawSize} bytes in ${rawPath}`,
  `# dropped ${droppedNoise} noise lines by the rule in ${RULES}`,
  `# kept ${kept.length} verdict lines and ${tail.length} tail lines of ${lines.length}`,
];
fs.writeFileSync(outPath, head.concat(all(kept, tail)).join('\n') + '\n', 'utf8');

function all(keptLines, tailLines) {
  return keptLines.concat(['# ---- last ' + tailLines.length + ' lines of the stream ----'], tailLines);
}

const size = fs.statSync(outPath).size;
const verdict = size > BUDGET ? 'failed' : 'passed';
console.log(head.join('\n'));
console.log(`# log budget: ${size} bytes of ${BUDGET} — ${verdict}`);
console.log(`# noise was ${(droppedNoise / Math.max(1, lines.length)) * 100}% of the lines`);
process.exit(verdict === 'failed' ? 3 : 0);
