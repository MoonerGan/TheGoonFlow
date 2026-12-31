// The activity strip's job names, run for real. `node tools/job-kind-check.js`.
//
// #60 opened with a strip that lied: `jobLabel` was a ternary chain over five kinds with
// "updates" as the fallthrough, so an extension clip printed as `updates: clipped …` and a
// match search printed as `updates: …`. The fix (b5042bb) is a `JOB_LABELS` table over every
// kind the backend starts, with an unknown kind falling back to **its own name** rather than
// to a label that belongs to another job.
//
// Two things can rot that table without any compile error, and this check owns both:
//   * a new job kind lands in Rust and nobody adds a row, so the strip prints a raw word
//     where every other row prints a phrase — invisible until someone compares two rows;
//   * the fallback is replaced by a default label, which is exactly the original bug wearing
//     a different hat: an unknown kind borrowed a job it is not.
//
// Why this reads the file instead of importing it: `activity.svelte.ts` is a runes module
// (`$state` at module level) and imports `@tauri-apps/api/core`, so it cannot be loaded in
// node at all. The pure functions are cut out of the source, their type annotations are
// stripped by hand, and the cut-out versions are **called** — so the assertions run the
// shipped expression, not a copy of it written here.
//
//   node tools\job-kind-check.js              the shipped tree
//   node tools\job-kind-check.js --self-check  the same rounds against doctored copies in
//                                              %TEMP%, to show every note can fire
//
// Exit: 0 every case OK, 1 a case failed, 2 a file could not be read, 4 not measured (the
// Rust scan found no job kind, so the cross-check would prove nothing).

const fs = require('node:fs');
const path = require('node:path');

const ROOT = path.join(__dirname, '..');
const ACTIVITY = path.join(ROOT, 'apps', 'desktop', 'src', 'lib', 'activity.svelte.ts');
const RUST_DIR = path.join(ROOT, 'apps', 'desktop', 'src-tauri', 'src');

let fails = 0;
let total = 0;
let quiet = false;
let failLines = [];
const say = (line) => {
  if (!quiet) console.log(line);
};
const eq = (got, want, what) => {
  total += 1;
  const ok = Object.is(got, want);
  if (!ok) {
    fails += 1;
    failLines.push(what);
  }
  if (ok && quiet) return;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
};
const note = (ok, what) => {
  total += 1;
  if (!ok) {
    fails += 1;
    failLines.push(what);
  }
  if (ok && quiet) return;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`);
};

/** Drops `export`, the parameter annotations and the return annotation, leaving a plain
 *  function. Only the pure helpers are handed to this, and the caller checks that the
 *  body still holds the same number of `return` lines it had in the file. */
function stripTypes(src) {
  return src
    .replace(/^export function /gm, 'function ')
    .replace(/\)\s*:\s*[A-Za-z_$][\w$|<>\[\].]*\s*\{/g, ') {')
    .replace(/([A-Za-z_$][\w$]*)\s*:\s*[A-Za-z_$][\w$|<>\[\]]*(?=\s*[,)=])/g, '$1');
}

/** The source of one top-level `function name` (exported or not), braces counted, from the
 *  shipped module. Brace counting is safe here only because these helpers hold no `{` inside
 *  a string literal — a `"` in one of their bodies would need a real parser. */
function oneFunction(src, name) {
  const at = src.search(new RegExp(`^(export )?function ${name}\\(`, 'm'));
  if (at === -1) return null;
  const open = src.indexOf('{', at);
  let depth = 0;
  for (let i = open; i < src.length; i += 1) {
    if (src[i] === '{') depth += 1;
    else if (src[i] === '}') {
      depth -= 1;
      if (depth === 0) return src.slice(at, i + 1);
    }
  }
  return null;
}

/** The `JOB_LABELS` literal, evaluated so the table under test is the shipped one. */
function readTable(src) {
  const m = src.match(/const JOB_LABELS: Record<string, string> = \{([\s\S]*?)\n\};/);
  if (!m) return null;
  const table = {};
  for (const line of m[1].split('\n')) {
    const row = line.match(/^\s*([A-Za-z_][\w]*):\s*"([^"]*)",?\s*$/);
    if (row) table[row[1]] = row[2];
  }
  return { table, text: m[0] };
}

/** Builds callable copies of the shipped `jobKind`, `jobLabel` and `answerLine`. */
function build(activitySrc) {
  const lit = readTable(activitySrc);
  if (!lit) return null;
  const parts = [];
  for (const name of ['isReport', 'jobKind', 'jobLabel', 'answerLine']) {
    const fn = oneFunction(activitySrc, name);
    if (!fn) return null;
    const bare = stripTypes(fn);
    if ((fn.match(/\breturn\b/g) || []).length !== (bare.match(/\breturn\b/g) || []).length) {
      return null; // the stripper changed a body; refuse to test a function we mangled
    }
    parts.push(bare);
  }
  const lineMax = activitySrc.match(/const LINE_MAX = (\d+);/);
  if (!lineMax) return null;
  const tableText = lit.text.replace(': Record<string, string>', '');
  if (tableText.includes('Record')) return null;
  const body = `const LINE_MAX = ${lineMax[1]};\n${tableText}\n${parts.join('\n')}\nreturn { jobKind, jobLabel, answerLine };`;
  // eslint-disable-next-line no-new-func
  return new Function(body)();
}

/** Every job kind the backend starts: a `.start("<kind>"` call on a non-comment line. */
function startedKinds(dir) {
  const kinds = new Set();
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith('.rs')) continue;
    const lines = fs.readFileSync(path.join(dir, entry.name), 'utf8').split('\n');
    lines.forEach((line, i) => {
      const code = line.replace(/^\s*\/\/.*$/, '').replace(/^\s*\/\/\/.*$/, '');
      for (const m of code.matchAll(/\.start\("([a-z_]+)"/g)) {
        kinds.add(m[1]);
        if (m[1] === '') console.log(`  odd    ${entry.name}:${i + 1} starts an empty kind`);
      }
    });
  }
  return [...kinds].sort();
}

function run(activityPath, rustDir, isQuiet = false) {
  quiet = isQuiet;
  fails = 0;
  total = 0;
  failLines = [];
  let src;
  try {
    src = fs.readFileSync(activityPath, 'utf8');
  } catch {
    console.error(`FAIL cannot read ${activityPath}`);
    return 2;
  }
  const api = build(src);
  if (!api) {
    console.error('FAIL the shipped jobKind/jobLabel/answerLine or the JOB_LABELS table could not be read, so nothing here is measured');
    return 2;
  }
  const kinds = startedKinds(rustDir);
  if (kinds.length === 0) {
    console.error('FAIL no `.start("<kind>")` call was found in the Rust source, so the table has nothing to be checked against');
    return 4;
  }
  const table = readTable(src).table;

  say(`kinds the backend starts: ${kinds.length} (${kinds.join(', ')})`);
  say(`rows in JOB_LABELS: ${Object.keys(table).length}`);

  // 1. every kind the backend starts has a row of its own.
  for (const kind of kinds) {
    note(
      Object.prototype.hasOwnProperty.call(table, kind),
      `the ${kind} kind has a row in the table`,
    );
    note(typeof table[kind] === 'string' && table[kind] !== '', `the ${kind} row says something`);
  }

  // 2. a row for a job nothing starts is the same rot, kept: the table claims a job the
  //    app never runs, and the next reader trusts it.
  for (const row of Object.keys(table)) {
    note(kinds.includes(row), `the ${row} row names a job the app starts`);
  }

  // 3. the unknown case, called for real. This is the half #60 was about.
  const unknown = 'frobnicate';
  eq(api.jobKind(unknown), unknown, 'an unknown kind prints its own name');
  eq(api.jobKind('also-unknown'), 'also-unknown', 'a second unknown prints its own name');
  note(
    api.jobKind(unknown) !== api.jobKind('updates'),
    'an unknown kind never borrows the update check label',
  );
  note(
    api.jobKind(unknown) !== api.jobKind('clip'),
    'an unknown kind never borrows the clip label',
  );
  eq(
    api.jobLabel({ id: 1, kind: unknown, done: 0, total: 0, current: '', note: '', finished: true, cancelled: false, startedAt: 0, finishedAt: 0 }),
    `${unknown}: done`,
    'a finished run of an unknown kind prints its own name',
  );
  eq(
    api.jobLabel({ id: 1, kind: 'clip', done: 0, total: 0, current: '', note: '', finished: true, cancelled: false, startedAt: 0, finishedAt: 0 }),
    'clip: done',
    'a finished clip prints clip, not the update check',
  );
  eq(
    api.jobLabel({ id: 1, kind: 'enrich', done: 3, total: 85, current: 'item-4', note: '', finished: false, cancelled: false, startedAt: 0, finishedAt: 0 }),
    're-fetching 3/85',
    'a batch prints its own label with the batch counts',
  );
  // #88's rule, kept honest: a short sentence is printed as it is, and a **report** is
  // shortened to `kind: outcome` — which is where an unknown kind has to name itself.
  eq(
    api.answerLine('frobnicate', 'a sentence short enough to be one line'),
    'a sentence short enough to be one line',
    'a short sentence is printed as its own answer',
  );
  eq(
    api.answerLine('frobnicate', 'a report that goes on — with several parts to it'),
    `${unknown}: done`,
    'a report from an unknown kind names that kind, not another job',
  );

  // 4. the label must come from the table, not from a word in the line-building code:
  //    that is what made every kind read as `updates`.
  const labelBody = oneFunction(src, 'jobLabel');
  note(labelBody.includes('jobKind(j.kind)'), 'jobLabel takes its word from jobKind(j.kind)');
  note(
    !/JOB_LABELS\[[^\]]*\]\s*\?\?\s*"/.test(src),
    'jobKind falls back to the kind, never to a quoted default',
  );
  note(!/JOB_LABELS\[[^\]]*\]\s*\|\|/.test(src), 'the fallback is ?? so an empty row is still shown');
  return fails === 0 ? 0 : 1;
}

/** The three ways this table goes wrong, doctored into copies in %TEMP% so each note above
 *  is shown able to fire. Only the folder this script made is deleted. */
function selfCheck() {
  const src = fs.readFileSync(ACTIVITY, 'utf8');
  const base = path.join(process.env.TEMP || process.env.TMP || '.', 'goon-job-kind-check');
  fs.rmSync(base, { recursive: true, force: true });
  fs.mkdirSync(path.join(base, 'apps', 'desktop', 'src', 'lib'), { recursive: true });
  const baseline = run(ACTIVITY, RUST_DIR, true);
  console.log(`shipped tree: exit ${baseline} (${total} assertions, ${fails} failed)`);
  const cases = [
    {
      name: 'the fallback replaced by a default label (the original #60 bug)',
      text: src.replace('JOB_LABELS[kind] ?? kind', 'JOB_LABELS[kind] ?? "updates"'),
      expect: 'an unknown kind prints its own name',
    },
    {
      name: 'the fallback dropped, so an unknown kind prints nothing',
      text: src.replace('JOB_LABELS[kind] ?? kind', 'JOB_LABELS[kind] ?? ""'),
      expect: 'a finished run of an unknown kind prints its own name',
    },
    {
      name: 'a job kind added in Rust with no row added here',
      text: src.replace('  clip: "clip",\n', ''),
      expect: 'the clip kind has a row in the table',
    },
    {
      name: 'a row left behind for a job nothing starts',
      text: src.replace('  facts: "measuring",', '  facts: "measuring",\n  frobnicate: "frob",'),
      expect: 'the frobnicate row names a job the app starts',
    },
    {
      name: 'jobLabel printing a fixed word instead of the kind',
      text: src.replace('const kind = jobKind(j.kind);', 'const kind = "updates";'),
      expect: 'jobLabel takes its word from jobKind(j.kind)',
    },
  ];
  let bad = baseline === 0 ? 0 : 1;
  for (const [i, c] of cases.entries()) {
    if (c.text === src) {
      console.log(`FAIL fixture ${i} did not change the file — the case cannot fire`);
      bad += 1;
      continue;
    }
    const file = path.join(base, 'apps', 'desktop', 'src', 'lib', `broken-${i}.svelte.ts`);
    fs.writeFileSync(file, c.text, 'utf8');
    const exit = run(file, RUST_DIR, true);
    const fired = exit === 1 && failLines.some((l) => l.includes(c.expect));
    console.log(
      `${fired ? 'ok  ' : 'FAIL'} break ${i} (${c.name}) answered exit ${exit}, named: ${failLines[0] ?? 'nothing'}`,
    );
    if (!fired) bad += 1;
  }
  fs.rmSync(base, { recursive: true, force: true });
  console.log(`${path.basename(base)} removed: ${!fs.existsSync(base)}`);
  return bad === 0 ? 0 : 1;
}

if (process.argv.includes('--self-check')) {
  const exit = selfCheck();
  console.log(
    exit === 0
      ? '\nVERDICT: pass — every note above can fire, and the shipped tree answers 0'
      : '\nVERDICT: FAIL — a break did not fire, so one note above is a promise',
  );
  process.exit(exit);
}

const exit = run(ACTIVITY, RUST_DIR);
console.log(
  exit === 0
    ? `\nVERDICT: pass — ${total} assertions OK`
    : `\nVERDICT: ${exit === 4 ? 'not measured' : 'FAIL'} — ${fails} of ${total} assertions failed`,
);
process.exit(exit);
