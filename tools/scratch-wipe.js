// Reclaims scratch older than a cutoff (#130, ruled 2026-12-30: "wipe anything older than 7 days
// for now, as long as it doesn't affect prod"). That sentence is the whole design: an age rule, and
// a wall around it so the only thing it can reach is throwaway test scratch.
//
//   node tools\scratch-wipe.js                      name what would go, delete nothing
//   node tools\scratch-wipe.js --delete             delete the named entries
//   node tools\scratch-wipe.js --days 3             a different cutoff
//   node tools\scratch-wipe.js --root <dir>         a fixture root, for the check
//   node tools\scratch-wipe.js --json               machine-readable
//
// The wall:
//   * only top-level entries directly under the root whose name starts with `goon` — the prefix
//     the `Scratch` guard in `apps\desktop\src-tauri\src\lib.rs` uses, and the same prefix
//     scratch-census.js counts;
//   * the root itself has to be the temp folder or a folder inside it, resolved with realpath, so
//     `--root C:\` and `--root %APPDATA%` are refused before anything is read;
//   * an entry whose resolved target leaves the root is refused by name and never followed;
//   * age is the entry's **write** time, the same clock scratch-census.js uses. Access time moves
//     when anything lists a folder, so it cannot be used to age anything;
//   * nothing is deleted without `--delete`, and a file that cannot be removed is reported, not
//     counted as reclaimed.
//
// `tools\*.log` is not scratch and is not in scope: those are evidence under #117's citation rule,
// and they live in the repo tree, which this tool never reads.
//
// Exit code: 0 nothing refused (whether or not anything was deleted), 1 something failed or was
// refused, 2 --delete refused while the scan was incomplete, 4 no temp folder.

const fs = require("node:fs");
const path = require("node:path");

const args = process.argv.slice(2);
function opt(name, dflt) {
  const i = args.indexOf(name);
  return i >= 0 && args[i + 1] !== undefined ? args[i + 1] : dflt;
}
const asJson = args.includes("--json");
const del = args.includes("--delete");
const days = Number(opt("--days", 7));
const prefix = opt("--prefix", "goon").toLowerCase();

const tempRoot =
  process.env.TMP || process.env.TEMP || process.env.TMPDIR || path.join(process.env.USERPROFILE || "", "tmp");
const wanted = opt("--root", tempRoot);

// The guard the ruling asks for: this may only ever reach the temp tree. A fixture root for the
// check is allowed, but only as a folder inside the temp tree, so a test can never point the wipe
// at a real folder.
function inside(parent, child) {
  const a = path.resolve(parent).toLowerCase();
  const b = path.resolve(child).toLowerCase();
  return b === a || b.startsWith(a.endsWith(path.sep) ? a : a + path.sep);
}
let root;
try {
  root = fs.realpathSync(wanted);
} catch {
  console.log(`not measured: cannot resolve ${wanted}`);
  process.exit(4);
}
try {
  fs.realpathSync(tempRoot);
} catch {
  console.log(`not measured: no temp folder to compare against (${tempRoot})`);
  process.exit(4);
}
if (!inside(tempRoot, root)) {
  console.log(`refused: ${wanted} resolves to ${root}, which is not inside the temp folder ${tempRoot}`);
  console.log("refused: this tool only reclaims test scratch, never a real folder");
  process.exit(1);
}

const now = Date.now();
const names = (() => {
  try {
    return fs.readdirSync(root);
  } catch (e) {
    console.log(`scan failed: ${root}: ${e.message}`);
    process.exit(2);
  }
})();

function treeBytes(dir) {
  // Same shape as the census walk: a folder that cannot be read is reported, never counted as
  // empty. Symlinks are never followed.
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
      if (e.isSymbolicLink()) continue;
      if (e.isDirectory()) {
        const sub = treeBytes(p);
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

const candidates = [];
const refused = [];
const unreadable = [];
let scanned = 0;

for (const name of names) {
  if (!name.toLowerCase().startsWith(prefix)) continue;
  const p = path.join(root, name);
  let st;
  try {
    st = fs.lstatSync(p);
  } catch (e) {
    unreadable.push(`${name}: lstat: ${e.message}`);
    continue;
  }
  scanned += 1;
  const ageDays = (now - st.mtimeMs) / 86400000;
  if (ageDays <= days) continue;
  let real;
  try {
    real = fs.realpathSync(p);
  } catch (e) {
    unreadable.push(`${name}: realpath: ${e.message}`);
    continue;
  }
  if (!inside(root, real)) {
    refused.push(`${name}: resolves to ${real}, outside ${root}`);
    continue;
  }
  const size = st.isDirectory() ? treeBytes(p) : { bytes: st.size, files: 1, unreadable: 0 };
  if (size.unreadable) unreadable.push(`${name}: ${size.unreadable} entr(s) unreadable inside it`);
  candidates.push({ name, path: p, ageDays, bytes: size.bytes, files: size.files });
}

// An unreadable entry is a hole in the scan, and a delete set built on a hole is not trustworthy:
// the same rule `tools\test-log-prune.js` applies to its citation scan.
if (del && unreadable.length) {
  console.log(`refused --delete: ${unreadable.length} entr(s) could not be read, so the scan is incomplete`);
  for (const u of unreadable.slice(0, 5)) console.log(`  ${u}`);
  process.exit(2);
}

const mib = (n) => (n / 1048576).toFixed(1);
let deleted = 0;
let freedBytes = 0;
const failed = [];

if (del) {
  for (const c of candidates) {
    try {
      fs.rmSync(c.path, { recursive: true, force: true, maxRetries: 2 });
      if (fs.existsSync(c.path)) {
        failed.push(`${c.name}: still there after rm`);
        continue;
      }
      deleted += 1;
      freedBytes += c.bytes;
    } catch (e) {
      failed.push(`${c.name}: ${e.message}`);
    }
  }
}

const sorted = candidates.slice().sort((a, b) => b.bytes - a.bytes);
const digest = require("node:crypto")
  .createHash("sha1")
  .update(names.filter((n) => n.toLowerCase().startsWith(prefix)).sort().join("\n"))
  .digest("hex")
  .slice(0, 12);

if (asJson) {
  console.log(
    JSON.stringify(
      {
        root,
        prefix,
        days,
        scanned,
        candidates: candidates.length,
        candidateBytes: candidates.reduce((s, c) => s + c.bytes, 0),
        deleted,
        freedBytes,
        refused: refused.length,
        unreadable: unreadable.length,
        failed: failed.length,
        digest,
      },
      null,
      2,
    ),
  );
  process.exit(failed.length || refused.length ? 1 : 0);
}

console.log(`root: ${root}  prefix: ${prefix}*  cutoff: ${days} d by write time`);
console.log(`scanned: ${scanned}  candidates: ${candidates.length}  bytes: ${mib(candidates.reduce((s, c) => s + c.bytes, 0))} MiB`);
console.log(`digest of the name set: ${digest}`);
for (const c of sorted.slice(0, 15)) {
  console.log(`  ${c.ageDays.toFixed(1).padStart(6)} d  ${mib(c.bytes).padStart(8)} MiB  ${String(c.files).padStart(5)} files  ${c.name}`);
}
if (sorted.length > 15) console.log(`  ... ${sorted.length - 15} more`);
for (const r of refused) console.log(`  refused: ${r}`);
for (const u of unreadable) console.log(`  unreadable: ${u}`);
for (const f of failed) console.log(`  delete failed: ${f}`);
if (del) {
  console.log(`deleted: ${deleted} of ${candidates.length}  freed: ${mib(freedBytes)} MiB`);
} else {
  console.log(`deleted: 0 — naming only. --delete is the switch that removes anything`);
}
if (!candidates.length) console.log(`nothing older than ${days} d with that prefix`);
process.exit(failed.length || refused.length ? 1 : 0);
