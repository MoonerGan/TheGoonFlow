// How much scratch is sitting in %TEMP%, grouped by the test family that made it (#83).
//
//   node tools\scratch-census.js                 count the `goon*` entries
//   node tools\scratch-census.js --prefix flow   count a different family
//   node tools\scratch-census.js --top 30        show more families
//   node tools\scratch-census.js --json          machine-readable
//
// This is a **census, not a gate**, and that is deliberate. A leftover folder can be a
// leak, or it can be a folder someone kept on purpose with `GOON_KEEP_SCRATCH=1`, or one
// another run is using right now — and a check that cannot tell those apart would either
// cry wolf or be ignored. The gate lives in the tests instead: `Scratch`'s own guard test
// in `apps\desktop\src-tauri\src\lib.rs`, and `facts.rs`'s scale test, which asserts that
// *its own* tag prefix is empty at the end of a run.
//
// What it measures: the entries on disk now, under one name prefix, with their total
// bytes and their age. What it does not measure, and will not print: which run made a
// folder, or whether anything is still using it. Nothing here is deleted — deleting
// someone else's scratch is the exact damage #83 is about.
//
// Age is the entry's **write** time, not its last access. Access time is refreshed by
// simply looking: `fs.readdirSync` on a leftover folder moves that folder's own atime
// (measured on this box, 2026-12-30: `05:16:02` -> `05:27:23` from one listing), and a
// directory walk touches everything under it — including this tool's own walk. Dated by
// access time, every entry reads as fresh however old it is: 3 101 entries whose write
// time was more than a week old, the oldest 52.2 d, printed as "older than 7 d: 0".
//
// Exit code: 0 measured, 1 counting failed, 4 refused (no temp folder to read).

const fs = require("node:fs");
const path = require("node:path");

const args = process.argv.slice(2);
function opt(name, dflt) {
  const i = args.indexOf(name);
  return i >= 0 && args[i + 1] !== undefined ? args[i + 1] : dflt;
}
const asJson = args.includes("--json");

// The same folder Windows and Rust call %TEMP%. `TMPDIR` is what libstd prefers on unix;
// on Windows `env::temp_dir()` is `TMP`, then `TEMP`, then `USERPROFILE\tmp`.
const root =
  process.env.TMP || process.env.TEMP || process.env.TMPDIR || path.join(process.env.USERPROFILE || "", "tmp");
if (!root || !fs.existsSync(root)) {
  console.log(`not measured: no temp folder to read (TMP/TEMP/TMPDIR unset or missing)`);
  process.exit(4);
}

const prefix = opt("--prefix", "goon");
const top = Number(opt("--top", 20));

// A family is a name with its trailing pid/sequence parts removed, so
// `goonflow-scratch-bulk-250-4112-7` counts with `goonflow-scratch-bulk-250`. The dash
// groups have to be all-digits: a tag like `bulk-250` keeps its number, because that
// number is part of the test's name and not an instance counter.
function family(name) {
  let base = name;
  for (;;) {
    const cut = base.replace(/-\d+$/, "");
    if (cut === base) return base;
    base = cut;
  }
}

function walk(dir, depth) {
  // Returns { bytes, files, unreadable }. Depth-capped and error-collecting: a folder
  // that cannot be read is reported, never silently counted as empty.
  let bytes = 0;
  let files = 0;
  let unreadable = 0;
  let entries;
  try {
    entries = fs.readdirSync(dir, { withFileTypes: true });
  } catch {
    return { bytes: 0, files: 0, unreadable: 1 };
  }
  for (const e of entries) {
    const p = path.join(dir, e.name);
    try {
      if (e.isSymbolicLink()) continue; // never follow out of the temp tree
      if (e.isDirectory()) {
        if (depth > 12) {
          unreadable += 1;
          continue;
        }
        const sub = walk(p, depth + 1);
        bytes += sub.bytes;
        files += sub.files;
        unreadable += sub.unreadable;
      } else if (e.isFile()) {
        bytes += fs.statSync(p).size;
        files += 1;
      }
    } catch {
      unreadable += 1;
    }
  }
  return { bytes, files, unreadable };
}

let names;
try {
  names = fs.readdirSync(root);
} catch (e) {
  console.log(`counting failed: ${root}: ${e.message}`);
  process.exit(1);
}

const now = Date.now();
const rows = new Map();
let entries = 0;
let bytes = 0;
let files = 0;
let unreadable = 0;
let oldestDays = 0;
let freshestTouchedDays = 0;
let touched1d = 0;
let stale1d = 0;
let stale7d = 0;

for (const name of names) {
  if (!name.toLowerCase().startsWith(prefix.toLowerCase())) continue;
  const p = path.join(root, name);
  let st;
  try {
    st = fs.lstatSync(p);
  } catch {
    unreadable += 1;
    continue;
  }
  entries += 1;
  const size = st.isDirectory() ? walk(p, 0) : { bytes: st.size, files: 1, unreadable: 0 };
  unreadable += size.unreadable;
  files += size.files;
  bytes += size.bytes;
  // Write time, not access time. `walk` above has just read every folder in scope, which
  // moves each of their access times, so an access-dated entry cannot be old: the same
  // folder tree read 3 101 entries over a week old by write time and reported all of them
  // as fresh. `ctimeMs` is the creation time on Windows, so it cannot carry age either.
  const ageDays = (now - st.mtimeMs) / 86400000;
  const touchedDays = (now - Math.max(st.mtimeMs, st.atimeMs, st.ctimeMs)) / 86400000;
  if (ageDays > oldestDays) oldestDays = ageDays;
  if (entries === 1 || touchedDays < freshestTouchedDays) freshestTouchedDays = touchedDays;
  if (touchedDays <= 1) touched1d += 1;
  if (ageDays > 1) stale1d += 1;
  if (ageDays > 7) stale7d += 1;
  const f = family(name);
  const cur = rows.get(f) || { entries: 0, bytes: 0, files: 0, oldestDays: 0 };
  cur.entries += 1;
  cur.bytes += size.bytes;
  cur.files += size.files;
  if (ageDays > cur.oldestDays) cur.oldestDays = ageDays;
  rows.set(f, cur);
}

const mib = (n) => (n / 1048576).toFixed(1);
const sorted = [...rows.entries()].sort((a, b) => b[1].bytes - a[1].bytes);

if (asJson) {
  console.log(
    JSON.stringify(
      {
        root,
        prefix,
        entries,
        bytes,
        files,
        unreadable,
        oldestDays: Number(oldestDays.toFixed(1)),
        freshestTouchedDays: Number(freshestTouchedDays.toFixed(1)),
        touchedWithin1d: touched1d,
        olderThan1d: stale1d,
        olderThan7d: stale7d,
        families: Object.fromEntries(sorted.map(([k, v]) => [k, v])),
      },
      null,
      2,
    ),
  );
  process.exit(0);
}

console.log(`temp folder: ${root}  prefix: ${prefix}*`);
console.log(
  `entries: ${entries}  files: ${files}  bytes: ${bytes} (${mib(bytes)} MiB)  ` +
    `unreadable: ${unreadable}  oldest by write time: ${oldestDays.toFixed(1)} d  ` +
    `older than 1 d: ${stale1d}  older than 7 d: ${stale7d}`,
);
console.log(
  `freshest access time among them: ${freshestTouchedDays.toFixed(1)} d  ` +
    `(${touched1d} of ${entries} touched within 1 d — access time moves when anything lists ` +
    `the folder, including this walk, so it is not used to age an entry)`,
);
console.log(`families (top ${Math.min(top, sorted.length)} of ${sorted.length}, by bytes):`);
for (const [name, v] of sorted.slice(0, top)) {
  console.log(
    `  ${name.padEnd(34)} ${String(v.entries).padStart(6)} entr ${mib(v.bytes).padStart(9)} MiB  ` +
      `oldest write ${v.oldestDays.toFixed(1)} d`,
  );
}
if (unreadable) {
  console.log(`note: ${unreadable} entr(s) could not be read; their bytes are not in the total`);
}
if (!entries) {
  console.log("nothing with that prefix: the suite leaves nothing behind, or it has not run here");
}
