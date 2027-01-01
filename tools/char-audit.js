// Character audit for a repo whose docs and UI contain deliberate non-ASCII.
//
//   node tools\char-audit.js                 audit EVERY git-tracked text file
//   node tools\char-audit.js file1 file2     audit just those (still exits non-zero)
//   node tools\char-audit.js --self-check    doctored copies under %TEMP%\goon-* must answer
//                                            with the exits the rules promise (#138)
//
// It used to read only `process.argv` file arguments, so running it bare printed
// CLEAN while examining nothing at all - a check that cannot fail is worse than no
// check, because it is quoted in commit messages as evidence. It now defaults to
// everything git tracks, and its exit code is part of the verdict.
//
// #138: the audit also reads bytes, not just glyph classes. Every C0 control
// except TAB, LF and CR, plus DEL (U+007F), is a finding in any audited file -
// one line per file naming the byte and the line. The old code forgave every
// codepoint at or below 127, so U+0000-U+001F and U+007F were never flagged;
// `ctrl-scan.js` sees exactly those bytes, but only in the **changed** files, so
// a control byte that once got committed stayed invisible forever. CR is the
// narrow case: legal inside a CRLF pair, a stray byte anywhere else - printed as
// a finding with its count, and it does not turn the gate red for an old reason.
//
// Exit codes: 0 clean / 1 a finding / 2 a named argument was never opened.
const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { execFileSync, spawnSync } = require("node:child_process");

// Characters the project uses on purpose: typography in the docs, box drawing in
// DESIGN's tree, and symbols the UI actually prints. Anything else is either
// mojibake from a PowerShell round-trip or text pasted from somewhere else, and
// this repo is public, so an unexpected character is also a leak vector.
const OK = new Set([
  0x00a7, 0x00b7, 0x2013, 0x2014, 0x2026, 0x2192, 0x2194, // § · – — … → ↔
  0x00d7, 0x2212, 0x2260, 0x2264, 0x2265, 0x2248, // × − ≠ ≤ ≥ ≈
  0x2190, 0x21c4, 0x25b6, 0x26a0, 0x26f6, 0x2705, 0x2713, // ← ⇄ ▶ ⚠ ⛶ ✅ ✓
  0x2500, 0x2502, 0x2514, 0x251c, // box drawing in DESIGN's tree
  0x00b1, 0x2019, 0x2261, // ± (zoom controls) ’ (prose) ≡ (predicate identity)
  0x201c, 0x201d, // “ ” curly quotes inside UI sentences
  0x21ba, 0x25c0, 0x25b8, // ↺ revert, ◀ ▶ step buttons the viewer really draws
  0x1f512, // 🔒 the lock screen's glyph
  0x274c, // ❌ completes the ✅ / ⚠ / ❌ feasibility legend in docs/plan/76-map.md
  0x2208, // ∈ element-of, in the plan's state vocabulary (`state ∈ {…}`)
]);
const CJK = (c) => c >= 0x3000 && c <= 0x9fff;

// Binary-ish and vendored paths have no business in a text audit; media fixtures
// are bytes, and `tools/*.log` evidence may contain whatever a probe printed.
const SKIP = /(^|\/)(target|node_modules|dist|fixtures)\//;
const TEXT = /\.(rs|js|mjs|cjs|ts|svelte|json|toml|md|ps1|css|html|txt|example|lock|yml|yaml|gitignore|editorconfig|nimble|slim|conf|ini|bat|cmd)$/i;

function tracked() {
  const out = execFileSync("git", ["ls-files"], { encoding: "utf8", maxBuffer: 64e6 });
  return out.split("\n").filter(Boolean);
}

const hex = (c) => "U+" + c.toString(16).toUpperCase().padStart(4, "0");

// The byte pass (#138). Lines count the way every other line in this file counts
// them - a `\n` ends one, a `\r` that is not followed by `\n` ends none - so the
// line number reported here is the same line the glyph audit above would print.
// TAB and LF are ordinary text; CR has its own rule; every other C0 byte and DEL
// is a finding. The glyph loop forgives everything at or below 127, which is the
// hole this fills.
function scan_bytes(t) {
  const ctrl = [];
  const cr = [];
  let line = 1;
  for (let i = 0; i < t.length; i++) {
    const c = t.charCodeAt(i);
    if (c === 0x0a) {
      line += 1;
    } else if (c === 0x0d) {
      if (t[i + 1] !== "\n") cr.push(line);
    } else if (c !== 0x09 && (c < 0x20 || c === 0x7f)) {
      ctrl.push({ line, code: c });
    }
  }
  return { ctrl, cr };
}

// #138's own proof: a rule that is never handed a doctored byte is prose. Each
// case runs this same file as a child on one scratch file and checks the exit and
// the words it answers with. The scratch lives under %TEMP%\goon-ctrl-* and this
// folder - only this folder - is deleted on the way out (DEVELOPMENT.md
// invariant 43). Nothing here reads or writes the repo.
function self_check() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "goon-ctrl-"));
  const scratch = (name, text) => {
    const p = path.join(dir, name);
    fs.writeFileSync(p, text, "utf8");
    return p;
  };
  // The card's own shape: a scratch copy of a tracked file - the one the U+0014
  // slipped through - with the byte put in and taken back out. Read by path from
  // this tool's own folder, so a `--self-check` run from anywhere audits the same
  // bytes.
  const unmeasured = [];
  let doc = null;
  try {
    doc = fs.readFileSync(path.join(__dirname, "..", "docs", "TESTING.md"), "utf8");
  } catch (e) {
    unmeasured.push(`docs/TESTING.md could not be read (${e.code || e.message}), so the tracked-copy cases did not run`);
  }
  const at = doc === null ? -1 : doc.indexOf("\n") + 1;
  const planted = doc === null ? null : doc.slice(0, at) + "\u0014" + doc.slice(at);
  const cases = [
    {
      what: "a clean file with tabs and CRLF pairs answers 0",
      args: [scratch("clean.txt", "one\r\n\ttwo\r\n")],
      want: 0,
      words: /CLEAN/,
    },
    // The byte the card names, as a pair: in the tracked copy it must read as a
    // finding, and out of it the same bytes must read as clean. A pair, so the `0`
    // is not merely a run nobody looked at.
    ...(doc === null
      ? []
      : [
          {
            what: "a scratch copy of docs/TESTING.md answers 0",
            args: [scratch("testing.md", doc)],
            want: 0,
            words: /CLEAN/,
          },
          {
            what: "the same copy with a U+0014 answers 1 and names the byte",
            args: [scratch("testing-dc4.md", planted)],
            want: 1,
            words: /U\+0014/,
          },
        ]),
    {
      what: "NUL answers 1",
      args: [scratch("nul.txt", "one\u0000two\n")],
      want: 1,
      words: /U\+0000/,
    },
    {
      what: "DEL (U+007F) answers 1",
      args: [scratch("del.txt", "one\u007ftwo\n")],
      want: 1,
      words: /U\+007F/,
    },
    {
      // Pinned to the per-file line, not just the word: the total line below also
      // says LONE CR, so a loose pattern would pass with the location lost.
      what: "a lone CR is reported but answers 0",
      args: [scratch("cr.txt", "one\rtwo\n")],
      want: 0,
      words: /LONE CR x1 at line 1/,
    },
    {
      // The exit semantics that already existed must not be undone on the way in.
      what: "a BOM still answers 1",
      args: [scratch("bom.txt", "\ufeffone\n")],
      want: 1,
      words: /mojibake|BOM/,
    },
    {
      // The rule this file had first, kept honest through #138's refactor. The glyph
      // is written as an escape so the auditor does not carry the character it
      // exists to find.
      what: "an unexpected glyph answers 1 and names itself by codepoint",
      args: [scratch("glyph.txt", "one \u00ab two\n")],
      want: 1,
      words: /U\+00AB/,
    },
    {
      what: "a named file that was never opened answers 2 and says nothing was read",
      args: [path.join(dir, "gone.txt")],
      want: 2,
      words: /NOT MEASURED/,
    },
    {
      what: "a refused name answers 2 and names itself as refused",
      args: [path.join(dir, "nope.png")],
      want: 2,
      words: /REFUSED/,
    },
  ];
  let ok = 0;
  try {
    for (const c of cases) {
      const r = spawnSync(process.execPath, [__filename, ...c.args], { encoding: "latin1" });
      const out = (r.stdout || "") + (r.stderr || "");
      const pass = r.status === c.want && c.words.test(out);
      if (pass) {
        ok += 1;
        console.log(`  ok    ${c.what}`);
      } else {
        const why = r.status !== c.want
          ? `exit ${r.status}, wanted ${c.want}`
          : `exit ${r.status} as wanted, but stdout lacks ${c.words}`;
        console.log(`  FAIL  ${c.what} - ${why}`);
        for (const l of out.split(/\r?\n/).filter(Boolean)) console.log(`        ${l}`);
      }
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  for (const u of unmeasured) console.log(`NOT MEASURED - ${u}`);
  console.log(`${ok}/${cases.length} guard cases OK`);
  process.exit(unmeasured.length ? 2 : ok === cases.length ? 0 : 1);
}

const args = process.argv.slice(2);
// `--self-check` is a flag, not a file to audit. Before #138 it fell through as an
// argument, was refused as "not a text file", and the run exited 2 having read
// nothing - which is the wrong answer for the right question.
if (args.includes("--self-check")) self_check();
const named = args.length > 0;
const kept = [];
const refused = [];
for (const f of args.length ? args : tracked()) {
  if (SKIP.test(f)) {
    if (named) refused.push(`${f}  -  named on the command line but skipped as a build folder`);
    continue;
  }
  if (!(TEXT.test(f) || f.startsWith(".") || !/\.[a-z0-9]+$/i.test(f))) {
    if (named) refused.push(`${f}  -  named on the command line but not a text file this tool reads`);
    continue;
  }
  kept.push(f);
}
const files = kept;
if (!files.length) {
  if (named) {
    console.log(`nothing to audit: ${refused.length} argument(s) refused`);
    // The same prefixes as a partial refusal further down, so the promise "a name
    // that was never opened is named with its reason" holds in every path rather
    // than only when some other file happened to be readable.
    for (const r of refused) console.log("REFUSED " + r);
    process.exit(2);
  }
  console.log("nothing to audit (no arguments and git tracked no matching files)");
  process.exit(1);
}

let bad = 0;
let files_with_hits = 0;
let audited = 0;
let lone_cr = 0;
const unreadable = [];
for (const f of files) {
  let t;
  try {
    t = fs.readFileSync(f, "utf8");
  } catch (e) {
    if (named) {
      unreadable.push(`${f}  -  ${e.code === "EISDIR" ? "a directory, not a file" : e.code || "cannot be read"}`);
    }
    continue; // deleted between `git ls-files` and now
  }
  audited++;
  if (t.includes("\ufffd") || /^\ufeff/.test(t)) {
    // U+FFFD replacement chars and a BOM are the signature of a text round-trip
    // through PowerShell - reported even when the allow-list would forgive them.
    console.log(`${f}: mojibake signature (U+FFFD) or BOM present`);
    bad += 1;
    files_with_hits += 1;
    continue;
  }
  const lines = t.split(/\r?\n/);
  const hits = [];
  const seen = new Map();
  lines.forEach((l, i) => {
    for (const ch of l) {
      const c = ch.codePointAt(0);
      if (c <= 127 || OK.has(c) || CJK(c)) continue;
      seen.set(c, (seen.get(c) || 0) + 1);
      if (!hits.includes(i + 1)) hits.push(i + 1);
    }
  });
  let file_bad = 0;
  if (hits.length) {
    console.log(
      `${f}: ${hits.length} line(s) with unexpected chars  ` +
        [...seen].map(([c, n]) => `${hex(c)}x${n}`).join(" ")
    );
    hits.slice(0, 15).forEach((n) => console.log(`  ${n}: ${JSON.stringify(lines[n - 1].trim())}`));
    file_bad += hits.length;
  }
  const { ctrl, cr } = scan_bytes(t);
  if (ctrl.length) {
    const codes = new Map();
    for (const h of ctrl) codes.set(h.code, (codes.get(h.code) || 0) + 1);
    const ctrl_lines = [];
    for (const h of ctrl) if (!ctrl_lines.includes(h.line)) ctrl_lines.push(h.line);
    console.log(
      `${f}: ${ctrl_lines.length} line(s) with control bytes  ` +
        [...codes].map(([c, n]) => `${hex(c)}x${n}`).join(" ")
    );
    // JSON.stringify escapes the control byte itself, so this log stays a log -
    // the finding is named, not reproduced as a raw byte for the next terminal.
    ctrl_lines.slice(0, 15).forEach((n) =>
      console.log(`  ${n}: ${JSON.stringify(lines[n - 1].trim())}`)
    );
    file_bad += ctrl_lines.length;
  }
  // CR is the byte no build should fail for today: the tracked tree is pure LF, so
  // a stray CR is somebody's old accident, not this build's break. It is printed
  // and counted as a finding to read, and it does not move `bad` - the rule is
  // that a CR is legal only inside a CRLF pair, and the card says an old reason
  // never makes the gate red.
  if (cr.length) {
    console.log(
      `${f}: LONE CR x${cr.length} at line ${cr[0]}${cr.length > 1 ? " and later" : ""}` +
        ` - a CR outside a CRLF pair; reported, not counted`
    );
    lone_cr += cr.length;
  }
  if (file_bad) {
    bad += file_bad;
    files_with_hits += 1;
  }
}
console.log(`${audited} file(s) audited`);
if (audited === 0) {
  console.log('NOT MEASURED - nothing was read, so a clean result would be a claim about nothing');
} else {
  console.log(bad === 0 ? "CLEAN" : `${bad} line(s) to inspect in ${files_with_hits} file(s)`);
}
if (lone_cr) {
  console.log(`${lone_cr} LONE CR byte(s) in total - reported above, not counted in the verdict`);
}
// A name on the command line that was never opened is not a clean result. Before this,
// `char-audit.js tools\does-not-exist.js` printed "1 file(s) audited / CLEAN" and exited 0
// having read nothing - measured 2026-12-31, and the reason a gate row can pass while
// auditing zero files. Exit 2 says "this run did not look at what you asked it to look at".
for (const r of unreadable) console.log("UNREADABLE " + r);
for (const r of refused) console.log("REFUSED " + r);
if (unreadable.length) {
  process.exitCode = 2;
} else {
  process.exitCode = bad === 0 ? 0 : 1;
}
