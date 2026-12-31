// Which test logs are old enough to go, and which of them are evidence?
//
// It names them. It deletes nothing unless --delete is passed, and --delete refuses to run
// unless the ticket-comment scan ran: docs\TESTING.md cites these logs by filename, and a
// sweep that cannot see who cites a log would destroy the thing a verdict rests on.
'use strict';
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('child_process');

const args = process.argv.slice(2);
const flag = (name, dflt) => {
  const i = args.indexOf('--' + name);
  return i < 0 ? dflt : args[i + 1];
};
const DAYS = Number(flag('days', 14));
const DIR = flag('dir', __dirname);
const DOCS = flag('docs', path.join(__dirname, '..'));
const DEL = args.includes('--delete');
const SKIP_COMMENTS = args.includes('--no-comments');
const ROLLING = 'cargo-test-raw.log';

const mib = (n) => (n / (1024 * 1024)).toFixed(1) + ' MiB';

/** The markdown this repository keeps as its own record. */
function docs(root) {
  const out = [];
  const walk = (d, depth) => {
    if (depth > 4) return;
    for (const e of fs.readdirSync(d, { withFileTypes: true })) {
      if (e.isDirectory()) {
        if (e.name === 'node_modules' || e.name === 'target') continue;
        walk(path.join(d, e.name), depth + 1);
      } else if (e.name.endsWith('.md')) {
        out.push(path.join(d, e.name));
      }
    }
  };
  walk(root, 0);
  return out;
}

/** Names cited by a ticket or PR comment. `ok: false` means the check did not run — that is
 *  "we do not know", never "nothing cites it". */
function commentedNames() {
  if (SKIP_COMMENTS) return { ok: false, names: new Set(), why: '--no-comments was passed' };
  const r = spawnSync(
    'gh',
    ['api', '--paginate', 'repos/MoonerGan/TheGoonFlow/issues/comments?per_page=100', '--jq', '.[].body'],
    { encoding: 'utf8', maxBuffer: 256e6 },
  );
  if (r.status !== 0) {
    return { ok: false, names: new Set(), why: (r.stderr || '').trim().slice(0, 120) };
  }
  const names = new Set();
  for (const m of (r.stdout || '').matchAll(/cargo-test-[^\s`"'()<>,;]*\.log/g)) names.add(m[0]);
  return { ok: true, names };
}

const docsText = docs(DOCS).map((f) => ({ file: f, text: fs.readFileSync(f, 'utf8') }));
const citedIn = (name) => docsText.find((d) => d.text.includes(name))?.file || null;

const logs = fs
  .readdirSync(DIR)
  .filter((n) => /^cargo-test-.*\.log$/.test(n) && n !== ROLLING)
  .map((n) => {
    const p = path.join(DIR, n);
    const s = fs.statSync(p);
    return { name: n, path: p, size: s.size, ageDays: (Date.now() - s.mtimeMs) / 86_400_000 };
  })
  .sort((a, b) => b.ageDays - a.ageDays);

const comments = commentedNames();
console.log(`ticket comments scanned for cited names: ${comments.ok ? 'yes' : 'no — ' + comments.why}`);
console.log(`markdown scanned: ${docsText.length} file(s) under ${DOCS}`);
console.log(`age cut: ${DAYS} d · dir: ${DIR} · delete: ${DEL ? 'YES' : 'no, naming only'}`);

if (DEL && !comments.ok) {
  console.log(
    'refused: --delete needs the ticket-comment scan to have run, because a log some comment ' +
      'cites by name is evidence and this tool cannot see that evidence any other way',
  );
  process.exit(2);
}

let going = 0;
let freed = 0;
let keptCited = 0;
let keptFresh = 0;
for (const l of logs) {
  const doc = citedIn(l.name);
  const cited = doc || (comments.ok && comments.names.has(l.name) ? 'a ticket comment' : null);
  if (l.ageDays <= DAYS) {
    keptFresh += 1;
    continue;
  }
  if (cited) {
    keptCited += 1;
    console.log(`  kept   ${l.name}  ${mib(l.size)}  ${l.ageDays.toFixed(1)} d  cited by ${cited}`);
    continue;
  }
  going += 1;
  freed += l.size;
  console.log(`  goes   ${l.name}  ${mib(l.size)}  ${l.ageDays.toFixed(1)} d`);
  if (DEL) fs.rmSync(l.path);
}
const total = logs.reduce((s, l) => s + l.size, 0);
console.log(
  `logs: ${logs.length} totalling ${mib(total)} · ${DEL ? 'deleted' : 'would go'}: ${going} ` +
    `(${mib(freed)}) · kept as cited: ${keptCited} · kept as under ${DAYS} d: ${keptFresh}`,
);
