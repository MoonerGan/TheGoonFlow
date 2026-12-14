// #80: make the working copies equal their committed blobs, byte for byte, and
// prove it - so that verify-artifact's "tree matches its blobs" step can be a real
// measurement instead of a standing NOT MEASURED.
//
// The measured defect: `git ls-files --eol` reported `i/lf w/crlf`, i.e. the blob is
// LF and the file on disk is CRLF, while `git status` stayed clean the whole time
// because git normalises before diffing. The same commit therefore built different
// bundles on different machines. The cause on this machine is `core.autocrlf=true`
// in the system gitconfig; the repo's own `* text=auto eol=lf` is what makes the
// blobs normalised regardless of machine config.
//
// What was measured while writing this, so nobody re-tries the dead ends:
//   * `git checkout-index -f -a` does NOT fix it - it skips a file whose cached stat
//     info (size, mtime) still matches, so the CRLF bytes stay on disk.
//   * `git reset` (mixed) does NOT fix it either: it left the same files reported
//     modified and left the cached size stale.
//   * Once the bytes on disk are rewritten to LF, `git status` still reports those
//     files as modified, because the index's cached size no longer matches the file,
//     while `git diff` prints nothing for the same files. That phantom state is what
//     `git add --renormalize .` clears: it re-hashes with the current attributes and
//     refreshes the stat cache. On a repo whose blobs are already normalised it
//     stages nothing, which is verified below rather than assumed - staging anything
//     here is treated as a failure, not committed.
//
// Nothing here writes to history or to HEAD. It only rewrites working-copy bytes and
// refreshes git's stat cache. A file that does not come back byte-identical to
// `git show HEAD:<path>` is reported as a failure and left alone.
//
// Exit codes are the three states the rest of the verification set uses: 0 measured
// and good, 1 measured and bad, 4 not measured (the precondition was not met, so no
// claim is made).
const { execFileSync } = require('child_process');
const fs = require('fs');
const path = require('path');

const EXIT_OK = 0;
const EXIT_BAD = 1;
const EXIT_NOT_MEASURED = 4;

const ROOT = path.resolve(__dirname, '..');

function git(args) {
  return execFileSync('git', ['-C', ROOT, ...args], { encoding: 'utf8', maxBuffer: 1 << 28 });
}
function gitBytes(args) {
  return execFileSync('git', ['-C', ROOT, ...args], { maxBuffer: 1 << 28 });
}
function lines(out) {
  return out.split(/\r?\n/).filter((l) => l.trim() !== '');
}

// Precondition: a clean index and a clean worktree. On a dirty tree this refuses
// rather than working out what the operator meant, because rewriting bytes under an
// uncommitted edit can destroy it.
const staged = lines(git(['diff', '--cached', '--name-only']));
const unstaged = lines(git(['diff', '--name-only']));
const untracked = lines(git(['ls-files', '--others', '--exclude-standard']));
if (staged.length || unstaged.length || untracked.length) {
  console.log(
    `NOT MEASURED: the tree is not clean (staged ${staged.length}, ` +
      `unstaged ${unstaged.length}, untracked ${untracked.length}) - refusing to rewrite bytes`
  );
  for (const f of [...staged, ...unstaged, ...untracked].slice(0, 10)) console.log(`  dirty: ${f}`);
  process.exit(EXIT_NOT_MEASURED);
}

const eol = lines(git(['ls-files', '--eol']));
const bad = eol.filter((l) => / w\/(crlf|mixed)/.test(l));
console.log(`tracked files: ${eol.length}, working copy not LF: ${bad.length}`);

// 1. Rewrite CRLF to LF at byte level, and only accept the rewrite when the result
//    equals the blob exactly. A lone CR is reported, never silently deleted.
let rewritten = 0;
const failures = [];
for (const row of bad) {
  const file = row.split('\t').pop().trim();
  const abs = path.join(ROOT, file);
  const before = fs.readFileSync(abs);
  const text = before.toString('latin1');
  const crlf = (text.match(/\r\n/g) || []).length;
  const loneCR = (text.match(/\r(?!\n)/g) || []).length;
  const after = Buffer.from(text.replace(/\r\n/g, '\n'), 'latin1');
  const blob = gitBytes(['show', `HEAD:${file}`]);
  if (!blob.equals(after)) {
    failures.push({ file, why: 'the rewritten bytes are not the blob bytes', crlf, loneCR });
    continue;
  }
  fs.writeFileSync(abs, after);
  rewritten += 1;
  console.log(
    `  ${file}: ${before.length} -> ${after.length} B, ${crlf} CRLF -> LF, now equals HEAD's blob` +
      (loneCR ? ` (${loneCR} lone CR left in place)` : '')
  );
}

// 2. Clear the stale stat cache. Without this, `git status` keeps reporting the
//    rewritten files as modified even though `git diff` prints nothing for them.
git(['add', '--renormalize', '.']);

const nowStaged = lines(git(['diff', '--cached', '--name-only']));
const nowUnstaged = lines(git(['diff', '--name-only']));
const stillNotLf = lines(git(['ls-files', '--eol'])).filter((l) => / w\/(crlf|mixed)/.test(l));
const statusOut = lines(git(['status', '--porcelain', '-uall']));

console.log(
  `\nrewritten: ${rewritten}, failures: ${failures.length}, still not LF: ${stillNotLf.length}`
);
console.log(`staged after renormalize: ${nowStaged.length} (must be 0 - nothing here commits)`);
console.log(`unstaged: ${nowUnstaged.length}, git status --porcelain -uall: ${statusOut.length}`);
console.log(`tip: ${git(['rev-parse', '--short', 'HEAD']).trim()}`);
console.log(`tree: ${git(['rev-parse', 'HEAD^{tree}']).trim()}`);

for (const f of failures) console.log(`  FAILED ${f.file}: ${f.why} (crlf=${f.crlf}, loneCR=${f.loneCR})`);
for (const f of nowStaged.slice(0, 10)) console.log(`  staged, unexpected: ${f}`);
for (const l of stillNotLf.slice(0, 10)) console.log(`  still not LF: ${l.trim()}`);

if (failures.length || nowStaged.length || nowUnstaged.length || statusOut.length) {
  console.log('VERDICT: not clean - see the lines above');
  process.exit(EXIT_BAD);
}
if (stillNotLf.length) {
  console.log('VERDICT: working copies still disagree with their blobs');
  process.exit(EXIT_BAD);
}
console.log('VERDICT: every working copy equals its blob, the tree is clean, nothing was committed');
process.exit(EXIT_OK);
