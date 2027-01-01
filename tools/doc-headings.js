// tools\doc-headings.js - a heading with nothing under it is a lost body, not a stub.
//
//   node tools\doc-headings.js                 audit every tracked markdown file
//   node tools\doc-headings.js file.md ...     audit just those
//   node tools\doc-headings.js --self-check    doctored scratch docs must answer as promised
//
// Why this exists: `d776aea` (2026-12-21) deleted the 37 lines of house rules under
// `docs\TESTING.md` section 4 while it was writing an item, and left the heading as the
// last line of the file. Every later round read that file, saw a heading, and moved on.
// Eleven days passed. Nothing in the gate could see it.
//
// The rule: a heading is a finding when nothing of its own sits between it and the next
// heading at the same level or higher. A parent whose content is its own `###` children is
// not empty - the first pass over this counted five plan-doc headings that are fine, which
// is the false positive this rule exists to avoid. A line inside a fenced code block is not
// a heading, because docs quote commands that start with `#`.
//
// Exit: 0 nothing to inspect / 1 a heading with nothing under it / 2 nothing was read, or a
// named file could not be opened. A run that read no file says NOT MEASURED, because a clean
// answer about nothing is a claim about nothing.

"use strict";

const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { spawnSync } = require("node:child_process");

const ROOT = path.resolve(__dirname, "..");
const SELF = path.join(__dirname, "doc-headings.js");

function trackedMarkdown() {
  const r = spawnSync("git", ["ls-files", "--", "*.md"], { cwd: ROOT, encoding: "utf8" });
  if (r.status !== 0) return null;
  return r.stdout.split(/\r?\n/).filter(Boolean);
}

// One pass: headings outside fences, then the gap between each heading and the next one at
// its level or above.
function scan(text) {
  const lines = text.split(/\r?\n/);
  const heads = [];
  let fence = null;
  for (let i = 0; i < lines.length; i++) {
    const t = lines[i].trim();
    if (fence) {
      if (t.startsWith(fence)) fence = null;
      continue;
    }
    if (t.startsWith("```") || t.startsWith("~~~")) {
      fence = t.slice(0, 3);
      continue;
    }
    const m = /^(#{1,6}) (.*)$/.exec(lines[i]);
    if (m) heads.push({ line: i + 1, level: m[1].length, title: m[2].trim() });
  }
  const findings = [];
  for (let k = 0; k < heads.length; k++) {
    const h = heads[k];
    let stop = lines.length;
    for (let j = k + 1; j < heads.length; j++) {
      if (heads[j].level <= h.level) {
        stop = heads[j].line - 1;
        break;
      }
    }
    let body = 0;
    for (let i = h.line; i < stop; i++) if (lines[i].trim() !== "") body++;
    if (body === 0) {
      findings.push(`${h.line} ${"#".repeat(h.level)} ${h.title}`);
    }
  }
  return { headings: heads.length, findings };
}

function auditFiles(files) {
  let audited = 0;
  let unreadable = 0;
  const hits = [];
  for (const f of files) {
    let text;
    try {
      text = fs.readFileSync(f, "utf8");
    } catch (e) {
      unreadable++;
      console.log(`UNREADABLE ${f} - ${e.code || e.message}`);
      continue;
    }
    audited++;
    const r = scan(text);
    if (r.findings.length) {
      console.log(`${f}: ${r.findings.length} heading(s) with nothing under it`);
      for (const h of r.findings) console.log(`  ${f}:${h}`);
      hits.push(f);
    }
  }
  return { audited, unreadable, hits };
}

function selfCheck() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "goon-doc-head-"));
  const write = (name, body) => {
    const p = path.join(dir, name);
    fs.writeFileSync(p, body.join("\n") + "\n");
    return p;
  };
  const cases = [
    {
      what: "a doc where every heading has something under it answers 0",
      file: write("clean.md", ["# top", "", "## one", "text", "", "## two", "more text", ""]),
      want: 0,
      words: /CLEAN/,
    },
    {
      what: "a heading at end of file with nothing under it answers 1 and names it",
      file: write("lost.md", ["# top", "", "## one", "text", "", "## the body went out"]),
      want: 1,
      words: /6 ## the body went out/,
    },
    {
      what: "a parent heading whose content is its own children answers 0",
      file: write("parent.md", ["## parent", "", "### child", "text", "", "## next", "text", ""]),
      want: 0,
      words: /CLEAN/,
    },
    {
      what: "a heading followed by a table answers 0",
      file: write("table.md", ["# top", "", "## rows", "| a | b |", "| --- | --- |", "| 1 | 2 |", ""]),
      want: 0,
      words: /CLEAN/,
    },
    {
      what: "a hash inside a fenced block is not a heading",
      // The block has to hold a heading that would look empty-bodied if the fence were
      // ignored: two headings in a row inside the block. With fences respected neither is a
      // heading at all; with fence tracking off the first one reads as a lost body. A fixture
      // that answered CLEAN either way was measured doing exactly that (2027-01-01), so the
      // case is written so the broken tool cannot pass it.
      file: write("fence.md", ["# top", "", "## how to run", "```", "## one inside the block", "## two inside the block", "```", "", "text", ""]),
      want: 0,
      words: /CLEAN/,
    },
    {
      what: "two sibling headings with nothing between them print two findings and answer 1",
      file: write("two.md", ["# top", "", "## first lost body", "## second lost body", "## has text", "here", ""]),
      want: 1,
      words: /2 heading\(s\) with nothing under it/,
    },
    {
      what: "a named file that was never opened answers 2 and says nothing was read",
      file: path.join(dir, "never-written.md"),
      want: 2,
      words: /NOT MEASURED - nothing was read/,
    },
  ];
  let ok = 0;
  const unmeasured = [];
  for (const c of cases) {
    const r = spawnSync(process.execPath, [SELF, c.file], { encoding: "latin1" });
    const out = (r.stdout || "") + (r.stderr || "");
    if (r.status === null) {
      unmeasured.push(`${c.what} - the child produced no exit code`);
      continue;
    }
    const good = r.status === c.want && c.words.test(out);
    if (good) ok++;
    else {
      console.log(`  FAIL  ${c.what} - exit ${r.status} (wanted ${c.want}), stdout ${c.words.test(out) ? "matched" : "lacks " + c.words}`);
      for (const l of out.split(/\r?\n/).filter(Boolean).slice(0, 6)) console.log(`        ${l}`);
    }
  }
  fs.rmSync(dir, { recursive: true, force: true });
  for (const u of unmeasured) console.log(`NOT MEASURED - ${u}`);
  console.log(`${ok}/${cases.length} guard cases OK`);
  process.exit(unmeasured.length ? 2 : ok === cases.length ? 0 : 1);
}

const args = process.argv.slice(2);
if (args.includes("--self-check")) selfCheck();

const named = args.length > 0;
let files;
if (named) {
  files = args;
} else {
  const list = trackedMarkdown();
  if (list === null) {
    console.log("NOT MEASURED - git ls-files failed, so no file list exists to read");
    process.exit(2);
  }
  files = list.map((f) => path.join(ROOT, f));
}

const res = auditFiles(files);
if (res.audited === 0) {
  console.log("NOT MEASURED - nothing was read, so a clean result would be a claim about nothing");
  process.exit(2);
}
console.log(`${res.audited} file(s) audited`);
if (res.hits.length) {
  console.log(`${res.hits.length} file(s) with a heading that has nothing under it`);
  process.exit(1);
}
if (res.unreadable) {
  console.log(`NOT MEASURED for ${res.unreadable} path(s) above - they were never opened`);
  process.exit(2);
}
console.log("CLEAN");
process.exit(0);
