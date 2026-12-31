// Does every command on the IPC wire have a caller, and does every caller have a command?
//
//   node tools/command-readers.js                 // report + breakage check
//   node tools/command-readers.js --strict        // also fail on a wire entry nobody calls
//   node tools/command-readers.js --lib <file> --ui <dir>   // point it somewhere else
//
// #119 removed a button that could never work, and the ruling for it says a command whose
// control is deleted either keeps a reader or loses its wire entry. That rule is only worth
// anything if something checks it by machine: a command can sit in `generate_handler![]`
// forever with nothing on the other end, compiling clean and answering nothing.
//
// Two directions, because they fail differently:
//   broken  — the frontend invokes a name the app never registers. This fails at runtime,
//             so it is exit 1.
//   unreached — a registered command no caller names. That is dead wire, not a crash, so the
//             default run reports it and stays green; --strict calls it exit 4 (this repo's
//             code for "not measured", docs\DEVELOPMENT.md invariant 42).
//
// A "reader" is a non-comment line in a source file that names the command in quotes:
// `invoke("name", …)` in the UI, or a probe's DevTools call in tools\*.js, which is how #22's
// multiwindow probe drives the window commands. Comment lines are stripped first, so prose
// that merely names a command is not counted as a caller.
const fs = require('node:fs');
const path = require('node:path');

const REPO = path.resolve(__dirname, '..');
const argv = process.argv.slice(2);
const opt = (name, dflt) => {
  const i = argv.indexOf('--' + name);
  return i === -1 ? dflt : argv[i + 1];
};
const strict = argv.includes('--strict');

const LIB = path.resolve(opt('lib', path.join('apps', 'desktop', 'src-tauri', 'src', 'lib.rs')));
const UI = path.resolve(opt('ui', path.join('apps', 'desktop', 'src')));
const PROBES = path.join(REPO, 'tools');

const stripComments = (s) =>
  s
    .split('\n')
    .map((l) => l.replace(/^\s*\/\/.*$/, ''))
    .join('\n');

const read = (f) => stripComments(fs.readFileSync(f, 'utf8'));

function walk(dir, re, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) {
      if (['node_modules', 'dist', 'target', '.git'].includes(e.name)) continue;
      walk(p, re, out);
    } else if (re.test(e.name)) out.push(p);
  }
  return out;
}

// 1. the wire: what the app registers
const handler = read(LIB).match(/generate_handler!\[([\s\S]*?)\]/);
if (!handler) {
  console.error(`FAIL  no generate_handler![…] block in ${LIB} — the command list was not found, so nothing here is measured`);
  process.exit(2);
}
const commands = [
  ...new Set(
    handler[1]
      .split(',')
      .map((s) => s.trim())
      .filter((s) => /^[a-z0-9_]+$/.test(s)),
  ),
];

// 2. the callers
const rel = (p) => path.relative(REPO, p).replace(/\\/g, '/');
const findIn = (files, name) => {
  const hits = [];
  for (const f of files) {
    const lines = read(f).split('\n');
    lines.forEach((l, i) => {
      if (new RegExp(`["'\`]${name}["'\`]`).test(l)) hits.push(`${rel(f)}:${i + 1}`);
    });
  }
  return hits;
};
const uiFiles = walk(UI, /\.(ts|svelte|js)$/);
const probeFiles = fs
  .readdirSync(PROBES)
  .filter((f) => f.endsWith('.js'))
  .map((f) => path.join(PROBES, f));
const uiText = uiFiles.map((f) => ({ f, t: read(f) }));
const probeText = probeFiles.map((f) => ({ f, t: read(f) }));

const unreached = [];
const probeOnly = [];
for (const c of commands) {
  const ui = findIn(
    uiFiles,
    c,
  );
  if (ui.length) continue;
  const probe = findIn(probeFiles, c);
  if (probe.length) {
    probeOnly.push([c, probe]);
    continue;
  }
  unreached.push([c, []]);
}

// 3. the other direction: a caller naming something the app never registers
const broken = [];
for (const { f, t } of uiText) {
  for (const m of t.matchAll(/invoke\s*(?:<[^()]*>)?\(\s*["']([a-z0-9_]+)["']/g)) {
    if (!commands.includes(m[1])) {
      const line = 1 + t.slice(0, m.index).split('\n').length - 1;
      broken.push([m[1], `${rel(f)}:${line}`]);
    }
  }
}

console.log(`wire: ${LIB.replace(/\\/g, '/')}  —  ${commands.length} registered commands`);
console.log(`callers: ${uiFiles.length} UI file(s), ${probeFiles.length} probe file(s)`);
console.log(`\ninvoke() naming a command that is not registered: ${broken.length}`);
for (const [n, where] of broken) console.log(`  BROKEN     ${n}  called at ${where}`);
console.log(`\ncommand reached only from a probe, never from the UI: ${probeOnly.length}`);
for (const [n, where] of probeOnly) console.log(`  probe-only ${n}  ${where.join(', ')}`);
console.log(`\ncommand with no caller at all: ${unreached.length}`);
for (const [n] of unreached) console.log(`  unreached  ${n}`);

if (broken.length) {
  console.log('\nVERDICT: FAIL — the UI asks for a command the app does not register');
  process.exit(1);
}
if (strict && (unreached.length || probeOnly.length)) {
  console.log('\nVERDICT: not measured — a wire entry has no caller that was measured');
  process.exit(4);
}
console.log('\nVERDICT: pass — every command the UI calls exists');
process.exit(0);
