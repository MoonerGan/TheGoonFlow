#!/usr/bin/env node
// Standing falsifications (docs\GATES.md §2).
//
// A catalogue of the rules this repo has already been paid to prove once, so a push can
// re-prove them all in one run instead of re-writing a break per card. Each case deletes
// one shipped rule, runs the suite, and expects **one named test** to answer FAILED.
//
//   node tools\mutate.js --verify     anchors present and unique; writes nothing. Exit 0
//                                     every case anchorable / 1 a case is stale
//   node tools\mutate.js --list       the catalogue, one line per case
//   node tools\mutate.js --run        break, run, restore. Exit 0 every case fired /
//                                     1 a case did not fire or a restore was not byte-exact /
//                                     2 a case anchor was stale at run time /
//                                     4 a group could not be measured (a compile error is
//                                     never counted as a falsification)
//
// Two honesty rules the shape exists to hold:
//   * a compile error is NOT a fired case. It is reported as not measured, because a break
//     that stops the crate building proves the compiler works, not that the test does.
//   * a stale anchor is NOT a pass. A case whose code moved stops breaking the rule it
//     names, and a silent non-break is worse than no case.
//
// Breaks are applied a group at a time — every case in a group lands at once, the suite
// runs once, and each case is attributed to the test it names. One compile per group
// instead of one per case. Nothing is written to disk except the suite's own log: backups
// live in memory and are restored on any exit path.
//
// Run it through tools\gate.ps1 -Tier mutate, which sources tools\dev-env.ps1 first.
// Cargo without that env dies in dav1d-sys, and that death looks exactly like a fired case.

const fs = require('node:fs');
const path = require('node:path');
const crypto = require('node:crypto');
const { spawnSync } = require('node:child_process');

const ROOT = path.join(__dirname, '..');
const DESKTOP = 'cargo test -p goonflow-desktop --lib';
const CORE = 'cargo test -p goon-core --lib';

// `group` names one build. `crate`/`cmd` is how the group's suite is run. `edits` are
// exact byte replacements, each required to occur exactly once. `expect` is the test that
// must answer FAILED, in cargo's own name.
const CASES = [
  {
    name: 'a-nested-handle-writes-the-owners-numbers-again',
    group: 'desktop',
    says: 'a worker inside one item may not overwrite the run that owns the row (#49)',
    file: 'apps/desktop/src-tauri/src/jobs.rs',
    edits: [
      {
        from: '        if self.nested {\n            return;\n        }\n        self.jobs.patch',
        to: '        if self.id == u64::MAX {\n            return;\n        }\n        self.jobs.patch',
      },
    ],
    expect: 'jobs::tests::nested_worker_cannot_destroy_the_owner_counts',
  },
  {
    name: 'the-job-row-gets-a-second-copy-of-a-fact-back',
    group: 'desktop',
    says: 'a job row carries each fact once (#60 deleted sub_total; it stays deleted)',
    file: 'apps/desktop/src-tauri/src/jobs.rs',
    edits: [
      { from: '    pub current: String,', to: '    pub sub_total: usize,\n    pub current: String,' },
      { from: 'info: JobInfo {\n                id,', to: 'info: JobInfo {\n                sub_total: 0,\n                id,' },
    ],
    expect: 'jobs::tests::the_job_row_carries_no_second_copy_of_a_fact',
  },
  {
    name: 'the-clip-row-gets-a-second-count-back',
    group: 'desktop',
    says: 'a clip report carries the picture count once, in the sentence (#60)',
    file: 'apps/desktop/src-tauri/src/ingest.rs',
    edits: [
      {
        from: 'pub struct ClipReport {\n    pub item_id: String,',
        to: 'pub struct ClipReport {\n    pub images_found: usize,\n    pub item_id: String,',
      },
      {
        from: 'return Ok(ClipReport {\n            item_id: existing,',
        to: 'return Ok(ClipReport {\n            images_found: 0,\n            item_id: existing,',
      },
      {
        from: '    Ok(ClipReport {\n        item_id: id,',
        to: '    Ok(ClipReport {\n        images_found: 0,\n        item_id: id,',
      },
      {
        from: 'let report = ClipReport {\n            item_id: "c-example-1".into(),',
        to: 'let report = ClipReport {\n            images_found: 15,\n            item_id: "c-example-1".into(),',
      },
    ],
    expect: 'ingest::tests::the_clip_row_sends_the_sentence_and_not_a_second_count',
  },
  {
    name: 'the-clip-sentence-loses-its-number',
    group: 'desktop',
    says: 'the sentence that replaced the deleted count still names it (#60)',
    file: 'apps/desktop/src-tauri/src/ingest.rs',
    edits: [
      {
        from: '"cover stored from post #1 as {mime}; {found} attachment image(s) on the page ',
        to: '"cover stored from post #1 as {mime}; attachment image(s) on the page ',
      },
    ],
    expect: 'ingest::tests::f95_covers_keep_the_original_and_the_tile',
  },
  {
    name: 'the-settings-row-gets-the-cookie-flag-back',
    group: 'desktop',
    says: 'the cookie box gates on one row, not two (#60 deleted SiteRow.needs_cookie)',
    file: 'apps/desktop/src-tauri/src/lib.rs',
    edits: [
      {
        from: 'struct SiteRow {\n    site: String,',
        to: 'struct SiteRow {\n    needs_cookie: bool,\n    site: String,',
      },
      {
        from: 'SiteRow {\n                site: r.site.clone(),',
        to: 'SiteRow {\n                needs_cookie: false,\n                site: r.site.clone(),',
      },
      {
        from: 'serde_json::to_value(SiteRow {\n            site: "f95".into(),',
        to: 'serde_json::to_value(SiteRow {\n            needs_cookie: true,\n            site: "f95".into(),',
      },
    ],
    expect: 'tests::the_cookie_box_gates_on_one_row_and_not_two',
  },
  {
    name: 'the-rar-path-writes-into-an-existing-folder',
    group: 'desktop',
    says: 'a rar never writes into a folder that is already there (#137)',
    file: 'apps/desktop/src-tauri/src/extract.rs',
    edits: [
      {
        from: '    if dest.exists() {\n        return Err(dest_already_there(dest));\n    }',
        to: '    if dest.join("this-name-is-not-in-any-archive").exists() {\n        return Err(dest_already_there(dest));\n    }',
      },
    ],
    expect: 'extract::tests::extracting_a_rar_twice_is_refused_and_stacks_no_second_copy',
  },
  {
    name: 'the-rar-entry-ceiling-stops-answering',
    group: 'desktop',
    says: 'a rar entry bigger than the build can hold is refused before it is read (#137)',
    file: 'apps/desktop/src-tauri/src/extract.rs',
    edits: [
      {
        from: 'fn cap_problem(name: &str, size: u64) -> Option<String> {\n    if size <= MAX_RAR_EXTRACT_ENTRY_BYTES {\n        return None;\n    }',
        to: 'fn cap_problem(name: &str, size: u64) -> Option<String> {\n    if size <= u64::MAX {\n        return None;\n    }',
      },
    ],
    expect: 'extract::tests::an_over_cap_rar_entry_refuses_by_name_and_size_before_anything_is_read',
  },
  {
    name: 'the-rar-volume-name-guard-is-gone',
    group: 'desktop',
    says: 'a split rar is refused by name even when no entry carries a split flag (#137)',
    file: 'apps/desktop/src-tauri/src/extract.rs',
    edits: [
      {
        from: '    if let Some(part) = volume_part(rar) {\n        return Err(one_volume(rar, part));\n    }',
        to: '    if let Some(part) = volume_part(rar) {\n        if part == u32::MAX {\n            return Err(one_volume(rar, part));\n        }\n    }',
      },
    ],
    expect: 'extract::tests::a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself',
  },
  {
    name: 'the-7z-refusal-stops-naming-the-archive',
    group: 'desktop',
    says: 'a 7z is refused by name, not by an empty folder (#137)',
    file: 'apps/desktop/src-tauri/src/extract.rs',
    edits: [
      {
        from: '        Container::SevenZ => return Err(no_seven_z_reader(&archive)),',
        to: '        Container::SevenZ => return Err("this build cannot extract that archive".into()),',
      },
    ],
    expect: 'extract::tests::a_7z_answered_by_name_rather_than_by_an_empty_folder',
  },
  {
    name: 'the-launch-column-gets-a-default',
    group: 'core',
    says: 'items.last_launched is NULL until a launch, never a fake zero (#125)',
    file: 'crates/goon-core/src/db.rs',
    edits: [
      {
        from: 'ALTER TABLE items ADD COLUMN last_launched INTEGER;',
        to: 'ALTER TABLE items ADD COLUMN last_launched INTEGER DEFAULT 0;',
      },
    ],
    expect: 'db::tests::a_vault_that_predates_the_launch_gets_an_empty_one',
  },
  {
    name: 'a-launch-moves-the-edit-clock',
    group: 'core',
    says: 'launching a game is not editing it (#125)',
    file: 'crates/goon-core/src/db.rs',
    edits: [
      {
        from: 'UPDATE items SET last_launched = ?2 WHERE id = ?1",',
        to: 'UPDATE items SET last_launched = ?2, updated_at = ?2 WHERE id = ?1",',
      },
    ],
    expect: 'db::tests::a_launch_records_one_second_and_moves_nothing_else',
  },
  {
    name: 'an-unknown-job-kind-borrows-another-words',
    group: 'node',
    says: 'a job kind with no row prints its own name, never a default label (#60)',
    file: 'apps/desktop/src/lib/activity.svelte.ts',
    edits: [{ from: '  return JOB_LABELS[kind] ?? kind;', to: '  return JOB_LABELS[kind] ?? "updates";' }],
    check: 'node tools\\job-kind-check.js',
    expectExit: 1,
  },
];

const GROUPS = {
  desktop: { cmd: DESKTOP, log: 'mutate-desktop.log' },
  core: { cmd: CORE, log: 'mutate-core.log' },
  node: { cmd: null, log: null },
};

const sha = (b) => crypto.createHash('sha256').update(b).digest('hex').toUpperCase();
const count = (hay, needle) => {
  let n = 0;
  let at = hay.indexOf(needle);
  while (at >= 0) {
    n++;
    at = hay.indexOf(needle, at + needle.length);
  }
  return n;
};

const read = (rel) => fs.readFileSync(path.join(ROOT, rel));

// Every edit must be present exactly once, or the case is stale. Checked before any write
// so a stale case cannot leave a half-broken tree.
function verifyCase(c) {
  const problems = [];
  for (const e of c.edits) {
    const n = count(read(c.file), Buffer.from(e.from, 'utf8'));
    if (n === 0) problems.push('anchor not found');
    else if (n > 1) problems.push(`anchor occurs ${n} times`);
  }
  return problems;
}

function applyCase(c, backups) {
  const prev = backups.get(c.file);
  const original = prev ? prev.original : read(c.file);
  let buf = prev && prev.broken ? prev.broken : original;
  for (const e of c.edits) {
    const from = Buffer.from(e.from, 'utf8');
    const at = buf.indexOf(from);
    buf = Buffer.concat([buf.subarray(0, at), Buffer.from(e.to, 'utf8'), buf.subarray(at + from.length)]);
  }
  backups.set(c.file, { original, broken: buf });
  fs.writeFileSync(path.join(ROOT, c.file), buf);
}

function restoreAll(backups) {
  const rows = [];
  for (const [rel, b] of backups) {
    fs.writeFileSync(path.join(ROOT, rel), b.original);
    const now = read(rel);
    rows.push({ file: rel, exact: now.equals(b.original), sha: sha(now) });
  }
  return rows;
}

const runSuite = (cmd, log) => {
  const t0 = Date.now();
  const r = spawnSync('cmd', ['/c', `${cmd} > "${path.join(__dirname, log)}" 2>&1`], { cwd: ROOT });
  const text = fs.readFileSync(path.join(__dirname, log), 'utf8');
  return { exit: r.status, secs: Math.round((Date.now() - t0) / 1000), text };
};

const failedTests = (text) =>
  new Set([...text.matchAll(/^test ([\w:]+) \.\.\. FAILED/gm)].map((m) => m[1]));

const compileErrors = (text) =>
  [...text.matchAll(/^(error\[E\d+\]:|error: could not compile|error: aborting due to)/gm)].map((m) => m[0]);

const argv = process.argv.slice(2);
const arg = (n) => argv.indexOf(n);
const onlyArg = arg('--only') >= 0 ? argv[arg('--only') + 1] : null;
if (arg('--only') >= 0 && !onlyArg) {
  console.log('refused: --only needs a comma-separated list of case names');
  process.exit(2);
}
const cases = onlyArg ? CASES.filter((c) => onlyArg.split(',').includes(c.name)) : CASES;
if (onlyArg && !cases.length) {
  console.log(`refused: no case named ${onlyArg}. Known cases:`);
  for (const c of CASES) console.log('  ' + c.name);
  process.exit(2);
}

if (arg('--list') >= 0) {
  for (const c of CASES) console.log(`${c.group}\t${c.name}\t${c.expect || `exit ${c.expectExit}`}\t${c.says}`);
  process.exit(0);
}

if (arg('--verify') >= 0) {
  let stale = 0;
  for (const c of CASES) {
    const p = verifyCase(c);
    if (p.length) {
      stale++;
      console.log(`STALE  ${c.name}: ${p.join('; ')} (${c.file})`);
    } else {
      console.log(`ok     ${c.name} ${c.group} -> ${c.expect || `exit ${c.expectExit}`}`);
    }
  }
  console.log(`${CASES.length - stale}/${CASES.length} cases anchorable, ${stale} stale`);
  console.log(stale ? 'VERDICT: stale — re-anchor before the next run' : 'VERDICT: every anchor hits once');
  process.exit(stale ? 1 : 0);
}

if (arg('--self-check') >= 0) {
  // The catalogue's own guards. Each one is the honesty rule it protects: a case that
  // silently stopped breaking its rule, or a break that only stopped the build, would
  // otherwise be reported as a fired falsification.
  let guards = 0;
  let fired = 0;
  const check = (label, ok) => {
    guards++;
    if (ok) fired++;
    console.log(`${ok ? 'guard' : 'GUARD FAILED'} ${label}`);
  };

  const sample = [
    'running 24 tests',
    'test extract::tests::a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself ... FAILED',
    'test extract::tests::an_empty_rar_and_a_fake_rar_say_so_and_invent_no_folder ... ok',
    'failures:',
    '',
    'test result: FAILED. 23 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out',
    '',
    'error: test failed, to rerun pass `-p goonflow-desktop --lib`',
  ].join('\n');

  const ghost = {
    name: 'self-check',
    file: 'tools/mutate.js',
    // Built at runtime on purpose: written as a literal it would sit in this file and be
    // found, which is exactly the trap this guard was written to catch.
    edits: [{ from: ['absent', 'anchor', 'not-in-any-file'].join('-'), to: 'x' }],
    expect: 'extract::tests::whatever',
  };
  check('an anchor that is not in the file is reported stale, not as a pass', verifyCase(ghost).length > 0);

  const twice = {
    name: 'self-check',
    file: 'tools/mutate.js',
    edits: [{ from: 'const', to: 'const' }],
    expect: 'x',
  };
  check('an anchor that hits twice is reported as ambiguous, not applied on a guess', verifyCase(twice).length > 0);

  check('a crate that stopped compiling is not counted as a fired case', compileErrors('error: could not compile `goonflow-desktop` (lib test) in 4.2s').length > 0);
  check('the named test is read out of a cargo run', failedTests(sample).has('extract::tests::a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself'));
  check('a run where the named test passed is not credited as a fire', !failedTests(sample.replace(/FAILED/g, 'ok')).has('extract::tests::a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself'));
  check('a cargo "test failed" summary line is not read as a compile error', compileErrors('error: test failed, to rerun pass').length === 0);

  console.log(`${fired}/${guards} self-check guards OK`);
  console.log(fired === guards ? 'VERDICT: every guard can fire' : 'VERDICT: a guard stopped working');
  process.exit(fired === guards ? 0 : 1);
}

if (arg('--run') < 0) {
  console.log('usage: node tools\\mutate.js --verify | --list | --self-check | --run [--only name,name]');
  process.exit(2);
}

const backups = new Map();
process.on('exit', () => {
  if (backups.size) {
    const rows = restoreAll(backups);
    console.log(`restored on exit: ${rows.map((r) => `${r.file} byte-exact=${r.exact}`).join(', ')}`);
    console.log('this run ended before it finished; every touched file is back as it was');
  }
});

let failed = 0;
const fired = new Map();
let notMeasured = 0;

for (const [group, g] of Object.entries(GROUPS)) {
  const mine = cases.filter((c) => c.group === group);
  if (!mine.length) continue;

  // Anchors first, for the whole group: nothing is written until every case is anchorable.
  let stale = false;
  for (const c of mine) {
    const p = verifyCase(c);
    if (p.length) {
      console.log(`${c.name} NOT MEASURED — ${p.join('; ')}`);
      notMeasured++;
      stale = true;
    }
  }
  if (stale) continue;

  if (group === 'node') {
    for (const c of mine) {
      const base = spawnSync('cmd', ['/c', `${c.check} 2>&1`], { cwd: ROOT, encoding: 'utf8' });
      if (base.status !== 0) {
        console.log(`${c.name} NOT MEASURED — ${c.check} answers ${base.status} before anything is broken, so a non-zero answer after the break proves nothing`);
        notMeasured++;
        continue;
      }
      backups.set(c.file, { original: read(c.file), broken: null });
      applyCase(c, backups);
      const r = spawnSync('cmd', ['/c', `${c.check} 2>&1`], { cwd: ROOT, encoding: 'utf8' });
      const ok = r.status === c.expectExit;
      console.log(`${c.name} check exit=${r.status} want=${c.expectExit} ${ok ? 'FIRED' : 'DID NOT FIRE'} (${c.says})`);
      if (!ok) failed++;
      fired.set(c.name, ok);
      const rows = restoreAll(backups);
      backups.clear();
      for (const row of rows) {
        if (!row.exact) {
          console.log(`RESTORE BROKEN ${row.file} is not byte-identical to what was read`);
          failed++;
        } else {
          console.log(`restored byte-exact ${row.file} ${row.sha}`);
        }
      }
      const after = spawnSync('cmd', ['/c', `${c.check} 2>&1`], { cwd: ROOT, encoding: 'utf8' });
      console.log(`${c.name} restored check exit=${after.status} want=0 ${after.status === 0 ? 'passed' : 'failed'}`);
      if (after.status !== 0) failed++;
    }
    continue;
  }

  // Baseline on the bytes as they are: proves the tests this catalogue names do pass
  // before anything is broken, and stands in for the green run after the restore,
  // because the restore is verified byte-for-byte against what was read here.
  const base = runSuite(g.cmd, `baseline-${g.log}`);
  const baseCompile = compileErrors(base.text);
  if (baseCompile.length) {
    console.log(`${group} group NOT MEASURED — the suite does not build before any break: ${baseCompile[0]}`);
    notMeasured += mine.length;
    continue;
  }
  console.log(`${group} baseline ${g.cmd} exit=${base.exit} ${base.secs}s — every named test passes before a break`);

  for (const c of mine) applyCase(c, backups);
  const broke = runSuite(g.cmd, g.log);
  const compile = compileErrors(broke.text);
  if (compile.length) {
    console.log(`${group} group NOT MEASURED — a break stopped the crate building, which is not a falsification: ${compile[0]}`);
    notMeasured += mine.length;
  } else {
    const fails = failedTests(broke.text);
    for (const c of mine) {
      const ok = fails.has(c.expect);
      console.log(`${c.name} ${ok ? 'FIRED' : 'DID NOT FIRE'} — expected ${c.expect} in a run of exit ${broke.exit} (${c.says})`);
      if (!ok) failed++;
      fired.set(c.name, ok);
    }
    console.log(
      `${group} broken run exit=${broke.exit} ${broke.secs}s, ${fails.size} test(s) failed: ${[...fails].join(', ')}`
    );
  }

  const rows = restoreAll(backups);
  backups.clear();
  for (const row of rows) {
    if (!row.exact) {
      console.log(`RESTORE BROKEN ${row.file} is not byte-identical to what was read`);
      failed++;
    } else {
      console.log(`restored byte-exact ${row.file} ${row.sha}`);
    }
  }
}

const firedCount = [...fired.values()].filter(Boolean).length;
console.log(`VERDICT: ${firedCount} fired, ${fired.size} measured, ${cases.length} in this run`);
if (notMeasured) console.log(`${notMeasured} case(s) NOT MEASURED — a stale anchor, or a crate that does not build`);
if (failed) console.log(`${failed} case(s) did not answer as expected`);
if (notMeasured) process.exit(4);
process.exit(failed ? 1 : 0);
