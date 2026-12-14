// Citation drift check (#80): a docs plan file that cites `file.rs:NNNN` is making a
// claim about where code lives, and that claim goes stale the moment a merge inserts
// lines. This reads every citation in a markdown file, opens the cited range, and
// reports each one in a state, counted separately:
//
//   passed         the symbol's definition starts inside the cited range
//   mention        the symbol's name appears in the range but its definition is
//                  elsewhere — the range is not wrong about the neighbourhood, and
//                  it is NOT counted as passed
//   FAILED         the file resolves and the range is real, but the symbol is not
//                  there — the citation is wrong, and where it really lives is printed
//   NOT MEASURED   the file cannot be resolved or is ambiguous, the range is past the
//                  end of the file, the citation is about no symbol, or the "symbol"
//                  never appears in that file at all (so the citation was never about it)
//
// Exit codes match tools/check-report.ps1: 0 every citation passed with nothing failed
// and nothing unmeasured, 1 at least one FAILED, 4 nothing failed but something could
// not be measured.
//
//   node tools\plan-refs.js                       // every docs/plan/*.md
//   node tools\plan-refs.js docs/plan/76-map.md   // one file
//   node tools\plan-refs.js --json                // machine-readable verdicts
const fs = require('fs');
const path = require('path');

const ROOT = path.resolve(__dirname, '..');
const args = process.argv.slice(2);
const asJson = args.includes('--json');
const given = args.filter((a) => !a.startsWith('--'));

// `db.rs:439–475` in these docs uses an en dash; `-` also appears. Both are ranges.
const CITATION = /([A-Za-z0-9_./-]+\.(?:rs|ts|svelte|sql|md|ps1|js|json)):(\d+)(?:\s*[–—-]\s*(\d+))?/g;
// A definition line for the symbol named next to the citation.
const DEFINITION = (sym) =>
  new RegExp(`\\b(?:fn|struct|enum|const|static|type|trait|impl|mod)\\s+${sym}\\b`);

function trackedFiles(dir) {
  const out = [];
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    if (e.isDirectory()) {
      if (e.name === 'target' || e.name === 'node_modules' || e.name === '.git' || e.name === 'dist') continue;
      out.push(...trackedFiles(path.join(dir, e.name)));
    } else {
      out.push(path.relative(ROOT, path.join(dir, e.name)).replace(/\\/g, '/'));
    }
  }
  return out;
}

/** The symbol a citation is about: the backticked token just before it. A prose word
 *  is not a symbol, so a citation with nothing quoted before it gets no symbol, which
 *  is reported honestly instead of guessed at. */
function claimedSymbol(textBefore) {
  const toks = [...textBefore.matchAll(/`([^`]+)`/g)].map((m) => m[1]);
  for (let i = toks.length - 1; i >= 0; i--) {
    const t = toks[i].trim();
    if (/^[A-Za-z0-9_./-]+\.(rs|ts|svelte|sql|md|ps1|js|json)\b/.test(t)) continue;
    const last = t.split('::').pop().trim();
    if (/^[A-Za-z_][A-Za-z0-9_]*$/.test(last) && last.length > 2) return last;
  }
  return null;
}

const files = given.length
  ? given.map((f) => path.resolve(ROOT, f))
  : fs
      .readdirSync(path.join(ROOT, 'docs', 'plan'))
      .filter((f) => f.endsWith('.md'))
      .map((f) => path.join(ROOT, 'docs', 'plan', f));

const tree = trackedFiles(ROOT);
const byName = new Map();
for (const rel of tree) {
  const b = path.basename(rel);
  if (!byName.has(b)) byName.set(b, []);
  byName.get(b).push(rel);
}

const cache = new Map();
function linesOf(rel) {
  if (!cache.has(rel)) cache.set(rel, fs.readFileSync(path.join(ROOT, rel), 'utf8').split(/\r?\n/));
  return cache.get(rel);
}

const verdicts = [];
for (const doc of files) {
  const rel = path.relative(ROOT, doc).replace(/\\/g, '/');
  const text = fs.readFileSync(doc, 'utf8');
  const lines = text.split(/\r?\n/);
  lines.forEach((line, i) => {
    for (const m of line.matchAll(CITATION)) {
      const [cite, file, aRaw, bRaw] = m;
      const a = Number(aRaw);
      const b = bRaw ? Number(bRaw) : a;
      const before = line.slice(0, m.index);
      const sym = claimedSymbol(before);
      let rel2 = null;
      if (fs.existsSync(path.join(ROOT, file))) rel2 = file;
      else {
        const hits = byName.get(path.basename(file)) || [];
        if (hits.length === 1) rel2 = hits[0];
        else if (hits.length > 1) {
          const tail = file.replace(/\\/g, '/');
          const cand = hits.filter((h) => h.endsWith(tail));
          if (cand.length === 1) rel2 = cand[0];
        }
      }
      let state;
      let detail = '';
      if (!rel2) {
        state = 'NOT MEASURED';
        detail = (byName.get(path.basename(file)) || []).length > 1 ? 'file name is ambiguous' : 'file does not resolve';
      } else {
        const src = linesOf(rel2);
        if (b > src.length) {
          state = 'NOT MEASURED';
          detail = `${rel2} has only ${src.length} lines`;
        } else if (!sym) {
          state = 'NOT MEASURED';
          detail = 'no symbol attached to the citation';
        } else if (!new RegExp(`\\b${sym}\\b`).test(src.join('\n'))) {
          state = 'NOT MEASURED';
          detail = `${sym} never appears in ${rel2}, so this citation is not about it`;
        } else {
          const span = src.slice(a - 1, b).join('\n');
          const where = src.map((l, j) => (DEFINITION(sym).test(l) ? j + 1 : 0)).filter(Boolean);
          if (where.some((l) => l >= a && l <= b)) {
            state = 'passed';
          } else if (new RegExp(`\\b${sym}\\b`).test(span)) {
            state = 'mention';
            if (where.length) detail = `definition at ${path.basename(rel2)}:${where[0]}`;
          } else {
            state = 'FAILED';
            detail = where.length ? `${sym} is defined at ${rel2}:${where[0]}` : `${sym} is only mentioned in ${rel2}, never defined`;
          }
        }
      }
      verdicts.push({ doc: rel, line: i + 1, cite, file: file, from: a, to: b, symbol: sym, state, detail });
    }
  });
}

const count = (s) => verdicts.filter((v) => v.state === s).length;
if (asJson) {
  console.log(JSON.stringify({ verdicts, counts: { passed: count('passed'), mention: count('mention'), failed: count('FAILED'), notMeasured: count('NOT MEASURED') } }, null, 2));
} else {
  for (const v of verdicts) {
    if (v.state === 'FAILED' || v.state === 'NOT MEASURED') {
      console.log(`${v.state.padEnd(12)} ${v.doc}:${v.line}  ${v.cite}  ${v.symbol || '(no symbol)'}  ${v.detail}`);
    }
  }
  console.log(
    `\n${verdicts.length} citation(s): ${count('passed')} definition-in-range, ${count('mention')} name-in-range, ` +
      `${count('FAILED')} failed, ${count('NOT MEASURED')} not measured`
  );
}
process.exit(count('FAILED') ? 1 : count('NOT MEASURED') ? 4 : 0);
