#!/usr/bin/env node
// Byte-scan the changed files for control characters, which char-audit does not flag.
//
// char-audit checks glyph classes: a stray U+0014 left behind by a mangled em dash reads as
// clean there because it is not a printable character at all. This reads bytes, so the two
// checks answer different questions and neither covers the other (#138).
//
// Exit 0 nothing found / 1 control bytes found. It reads only files git reports as changed,
// so it costs a second on a card and never walks the whole tree.
const fs = require('node:fs');
const { spawnSync } = require('node:child_process');

const files = spawnSync('git', ['status', '--porcelain'], { encoding: 'utf8' })
  .stdout.split(/\r?\n/)
  .filter(Boolean)
  .map((l) => l.slice(3).trim())
  .filter((p) => fs.existsSync(p) && fs.statSync(p).isFile());

let bad = 0;
for (const f of files) {
  const buf = fs.readFileSync(f);
  for (let i = 0; i < buf.length; i++) {
    const b = buf[i];
    const allowed = b === 0x09 || b === 0x0a || b === 0x0d;
    if (b < 0x20 && !allowed) {
      const line = buf.subarray(0, i).toString('latin1').split('\n').length;
      console.log(`CONTROL 0x${b.toString(16).padStart(2, '0')} ${f}:${line}`);
      bad++;
    }
    if (b === 0x7f) {
      console.log(`DEL 0x7f ${f}:${i}`);
      bad++;
    }
  }
}
console.log((bad === 0 ? 'CLEAN' : bad + ' control byte(s)') + ' in ' + files.length + ' changed file(s)');
process.exit(bad === 0 ? 0 : 1);
