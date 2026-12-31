// #123: the slide-show pace, measured against the installed compiler instead of argued.
//
// Three claims, all of them about what the app's own `Viewer.svelte` compiles to, because none of
// them is visible from the markup and all of them rot the day somebody edits this file:
//
//   * the timer's delay is a **value**, not a literal. The app ran at a hardcoded `4000` for its whole
//     life (#123's own report quotes that line); a field that writes a state the timer never reads
//     looks identical on screen right up to the moment it is wrong.
//   * that value is read **inside** the effect that starts the timer. A pace read outside it, or read
//     once at setup, means a change mid-run does nothing until the run is stopped and restarted.
//   * the bar's keymap **stands down while a field is focused**. Every key in that bar is a shortcut:
//     `0` is Fit, space is the slide show, ←/→ step pictures. Typing "300" into a pace field would run
//     the Fit shortcut twice if nothing guarded it.
//
// Each claim has a look-alike fixture that must fail it, in the house's shape (see
// `svelte-muted-check.js`): a check that cannot go red is not a check.
//
//   node tools/slide-pace-check.js
//
// Exit codes: 0 every claim answered as asked; 1 a claim stopped holding, or a fixture stopped being
// negative; 4 not measured — no compiler could be loaded, or the component could not be read.
'use strict';

const { createRequire } = require('module');
const fs = require('fs');
const path = require('path');
const { pathToFileURL } = require('url');

const REPO = path.resolve(__dirname, '..');
const VIEWER = path.join(REPO, 'apps', 'desktop', 'src', 'components', 'Viewer.svelte');
const EXIT_NOT_MEASURED = 4;

function loadCompiler() {
  const entry = path.join(REPO, 'apps', 'desktop', 'index.html');
  const from = fs.existsSync(entry) ? entry : path.join(REPO, 'apps', 'desktop', 'package.json');
  const req = createRequire(from);
  return { compile: req('svelte/compiler').compile, version: req('svelte/package.json').version };
}

/** Splits a call's arguments at top-level commas, tracking () [] {} and quotes. `line.split(',')` is
 *  not enough: the shipped timer is `setInterval(() => step(1), slideIntervalMs($.get(paceSec)))`, and
 *  the arrow body carries a comma-bearing call of its own inside brackets. */
function callArgs(code, at) {
  let i = code.indexOf('(', at);
  if (i < 0) return null;
  const out = [];
  let depth = 0;
  let cur = '';
  let quote = null;
  for (i += 1; i < code.length; i += 1) {
    const c = code[i];
    if (quote) {
      cur += c;
      if (c === quote && code[i - 1] !== '\\') quote = null;
      continue;
    }
    if (c === '"' || c === "'" || c === '`') { quote = c; cur += c; continue; }
    if (c === '(' || c === '[' || c === '{') depth += 1;
    if (c === ')' || c === ']' || c === '}') {
      if (depth === 0 && c === ')') return out.concat(cur).map((a) => a.trim());
      depth -= 1;
    }
    if (c === ',' && depth === 0) { out.push(cur); cur = ''; continue; }
    cur += c;
  }
  return null;
}

/** The whole `$.user_effect(() => { … })` region containing `lineAt`: from its opening line to the line
 *  whose braces bring the depth back to zero. Svelte 5 tracks `$effect` reads at run time, so there is
 *  no dependency array to read — the only evidence that a pace change re-runs the effect is that the
 *  read happens inside that region. */
function effectRegion(code, lineAt) {
  const lines = code.split('\n');
  let open = -1;
  for (let i = lineAt; i >= 0; i -= 1) {
    if (/\$\.(user_effect|template_effect|effect)(_pre)?\s*\(/.test(lines[i])) { open = i; break; }
  }
  if (open < 0) return { open: -1, close: -1, text: '' };
  let depth = 0;
  for (let i = open; i < lines.length; i += 1) {
    depth += (lines[i].match(/\{/g) || []).length - (lines[i].match(/\}/g) || []).length;
    if (depth <= 0) return { open, close: i, text: lines.slice(open, i + 1).join('\n') };
  }
  return { open, close: lines.length - 1, text: lines.slice(open).join('\n') };
}

/** The `function onkey(e) { … }` body, same depth walk. */
function handlerBody(code) {
  const m = /function onkey\s*\(/.exec(code);
  if (!m) return '';
  const open = code.indexOf('{', m.index);
  let depth = 0;
  for (let i = open; i < code.length; i += 1) {
    if (code[i] === '{') depth += 1;
    if (code[i] === '}') {
      depth -= 1;
      if (depth === 0) return code.slice(open, i + 1);
    }
  }
  return code.slice(open);
}

/** Reads the three claims out of a compiled component. */
function readEmit(code) {
  const lines = code.split('\n');
  const timerAt = lines.findIndex((l) => /setInterval\s*\(/.test(l));
  const timerLine = timerAt < 0 ? '' : lines[timerAt];
  const offset = lines.slice(0, Math.max(0, timerAt)).join('\n').length + (timerAt > 0 ? 1 : 0);
  const args = timerAt < 0 ? null : callArgs(code, offset);
  const ms = args && args.length > 1 ? args[args.length - 1] : '';
  const region = timerAt < 0 ? { open: -1, close: -1, text: '' } : effectRegion(code, timerAt);
  const body = handlerBody(code);
  const guardAt = body.search(/if\s*\([^)]*isFormField\s*\(/);
  const switchAt = body.search(/switch\s*\(\s*e\.key/);
  return {
    timerLine: timerLine.trim(),
    ms,
    // A literal delay: the number is in the source and nothing can change it.
    msIsLiteral: /^\d+(\.\d+)?$/.test(ms),
    // A state read reaches the delay. Svelte 5 compiles a `$state` read to `$.get(…)`.
    msReadsState: /\$\.get\(/.test(ms),
    // The read sits in the effect that owns the timer, so a change re-runs it.
    readInsideEffect: /\$\.get\(/.test(region.text) && /\$\.get\(/.test(ms) && region.open >= 0,
    regionLines: region.open >= 0 ? region.close - region.open + 1 : 0,
    hasTimer: timerAt >= 0,
    guardAt,
    switchAt,
    // A field-focused key is answered before the shortcut switch, and Escape is let through it.
    guardBeforeSwitch: guardAt >= 0 && switchAt >= 0 && guardAt < switchAt,
    guardKeepsEscape: /Escape/.test(body.slice(guardAt, guardAt + 200)),
  };
}

/** What "holds" means for the shipped file, and so for a fixture: the pace is a read value, read
 *  inside the owning effect, and the keymap stands down for a focused field. */
function holds(e) {
  return e.hasTimer && !e.msIsLiteral && e.msReadsState && e.readInsideEffect &&
    e.guardBeforeSwitch && e.guardKeepsEscape;
}

const FIXTURE_HEAD = ['<script lang="ts">', '  import { SLIDE_DEFAULT_SECONDS, slideIntervalMs, slidePace } from "../lib/slide-pace";'];

/** The shipped shape, as a fixture: a state the timer reads inside the effect, and a guard. Used to
 *  show the predicates accept that shape even when the shipped file stops having it.
 *
 *  It has to **write** the pace, not just read it. A fixture whose `$state` nothing ever writes is
 *  folded by the compiler into a plain read (`slideIntervalMs(paceSec)`, no `$.get`), and the check
 *  would then be measuring the optimiser instead of the app — the same trap `svelte-muted-check.js`
 *  records for a `muted` nobody toggled. `Viewer.svelte` writes it from the field, so this does too. */
const GOOD = [
  ...FIXTURE_HEAD,
  '  let slideshow = $state(false);',
  '  let paceSec = $state(SLIDE_DEFAULT_SECONDS);',
  '  let paceText = $state(String(SLIDE_DEFAULT_SECONDS));',
  '  function step(d: number) { void d; }',
  '  function applyPace() {',
  '    const p = slidePace(paceText);',
  '    if (!p.ok) return;',
  '    paceSec = p.seconds;',
  '    paceText = String(p.seconds);',
  '  }',
  '  function onkey(e: KeyboardEvent) {',
  '    const typed = e.target as HTMLElement | null;',
  '    if (e.key !== "Escape" && typed && isFormField(typed)) return;',
  '    switch (e.key) { case " ": step(1); }',
  '  }',
  '  function isFormField(el: HTMLElement) { return el.tagName === "INPUT"; }',
  '  $effect(() => {',
  '    if (!slideshow) return;',
  '    const t = setInterval(() => step(1), slideIntervalMs(paceSec));',
  '    return () => clearInterval(t);',
  '  });',
  '</script>',
  '<div role="dialog" onkeydown={onkey}><input bind:value={paceText} onchange={applyPace} /></div>',
  '',
].join('\n');

/** The look-alike: a field that writes a pace the timer never reads, and a keymap with no guard. Must
 *  fail every predicate — that is the whole point of #123's old line. */
const HARDCODED = [
  ...FIXTURE_HEAD,
  '  let slideshow = $state(false);',
  '  let paceText = $state("4");',
  '  function step(d: number) { void d; }',
  '  function onkey(e: KeyboardEvent) {',
  '    switch (e.key) { case " ": step(1); }',
  '  }',
  '  function isFormField(el: HTMLElement) { return el.tagName === "INPUT"; }',
  '  $effect(() => {',
  '    if (!slideshow) return;',
  '    const t = setInterval(() => step(1), 4000);',
  '    return () => clearInterval(t);',
  '  });',
  '</script>',
  '<div role="dialog" onkeydown={onkey}><input bind:value={paceText} /></div>',
  '',
].join('\n');

/** The other look-alike: the pace is read, but outside the effect, so a change mid-run is ignored. */
const READ_OUTSIDE = [
  ...FIXTURE_HEAD,
  '  let slideshow = $state(false);',
  '  let paceSec = $state(SLIDE_DEFAULT_SECONDS);',
  '  const ms = slideIntervalMs(paceSec);',
  '  function step(d: number) { void d; }',
  '  function onkey(e: KeyboardEvent) {',
  '    const typed = e.target as HTMLElement | null;',
  '    if (e.key !== "Escape" && typed && isFormField(typed)) return;',
  '    switch (e.key) { case " ": step(1); }',
  '  }',
  '  function isFormField(el: HTMLElement) { return el.tagName === "INPUT"; }',
  '  $effect(() => {',
  '    if (!slideshow) return;',
  '    const t = setInterval(() => step(1), ms);',
  '    return () => clearInterval(t);',
  '  });',
  '</script>',
  '<div role="dialog" onkeydown={onkey}></div>',
  '',
].join('\n');

function describe(label, e, want) {
  const got = holds(e);
  const ok = got === want;
  console.log(
    `${ok ? 'ok  ' : 'BROKEN'} ${label}: delay=${JSON.stringify(e.ms)} literal=${e.msIsLiteral} ` +
      `reads a state=${e.msReadsState} read inside the effect=${e.readInsideEffect} ` +
      `(effect ${e.regionLines} lines) | keymap guard before the shortcut switch=${e.guardBeforeSwitch} ` +
      `(guard at ${e.guardAt}, switch at ${e.switchAt}), Escape let through=${e.guardKeepsEscape} ` +
      `→ wants ${want ? 'the pace rule to hold' : 'the pace rule to fail'}, answers ${got ? 'holds' : 'fails'}`,
  );
  return ok;
}

let total = 0;
let fails = 0;
const eq = (got, want, what) => {
  total += 1;
  const ok = Object.is(got, want);
  if (!ok) fails += 1;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`);
};

async function main() {
  let compiler;
  try {
    compiler = loadCompiler();
  } catch (e) {
    console.log(`not measured: no svelte compiler could be loaded from apps/desktop (${e && e.message})`);
    return EXIT_NOT_MEASURED;
  }
  if (!fs.existsSync(VIEWER)) {
    console.log(`not measured: no Viewer.svelte at ${VIEWER}`);
    return EXIT_NOT_MEASURED;
  }
  const { compile, version } = compiler;
  console.log(`compiler: svelte ${version}, generate: client, dev: false`);

  // --- the bounds, run for real against the module the app imports
  // Windows: `import()` of a bare absolute path is read as a URL and `C:` looks like a protocol, so
  // the path goes through pathToFileURL — the same reason `query-suggest-check.js` gets away with a
  // relative specifier and this file cannot.
  const pace = await import(pathToFileURL(path.join(REPO, 'apps', 'desktop', 'src', 'lib', 'slide-pace.ts')).href);
  console.log(`bounds module: apps/desktop/src/lib/slide-pace.ts`);
  eq(pace.SLIDE_DEFAULT_SECONDS, 4, 'the default is still 4 s');
  eq(pace.SLIDE_MAX_SECONDS, 300, 'the ceiling is 300 s');
  eq(pace.slideIntervalMs(pace.SLIDE_DEFAULT_SECONDS), 4000, '4 s is still the old hardcoded 4000 ms');
  const refused = ['0', '', '   ', '-3', '0.5', '1e9', '0x10', '301', '1000', 'four', '12s', 'Infinity', 'NaN'];
  for (const raw of refused) {
    const p = pace.slidePace(raw);
    eq(p.ok, false, `"${raw}" is refused and says why`);
    if (p.ok === false) eq(typeof p.note === 'string' && p.note.length > 0, true, `"${raw}" comes with a message`);
  }
  for (const [raw, want] of [['4', 4], ['1', 1], ['300', 300], [' 12 ', 12], ['007', 7], ['0000', 0]]) {
    const p = pace.slidePace(raw);
    if (raw === '0000') { eq(p.ok, false, '"0000" is 0 and 0 is refused'); continue; }
    eq(p.ok && p.seconds, want, `"${raw}" reads as ${want} s`);
  }
  for (const [n, want] of [[1, true], [300, true], [0, false], [301, false], [-1, false], [4.5, false], [NaN, false], [Infinity, false]]) {
    eq(pace.slidePace(n).ok, want, `the number ${n} is ${want ? 'accepted' : 'refused'}`);
  }
  eq(pace.slidePace('600').ok, false, '600 is refused, not clamped to 300');
  eq(pace.slidePace('300').ok, true, '300 is the ceiling, inclusive');
  eq(pace.slidePace('301').ok, false, 'one past the ceiling is out');

  // --- the component's emit
  let shipped;
  let viewerSrc;
  try {
    viewerSrc = fs.readFileSync(VIEWER, 'utf8');
    shipped = compile(viewerSrc, { generate: 'client', dev: false, filename: 'Viewer.svelte' }).js.code;
  } catch (e) {
    console.log(`not measured: Viewer.svelte did not compile (${e && e.message})`);
    return EXIT_NOT_MEASURED;
  }
  console.log(`the app's timer line, as emitted: ${readEmit(shipped).timerLine}`);
  let bad = 0;
  if (!describe('the shipped Viewer.svelte', readEmit(shipped), true)) bad += 1;
  total += 1;
  if (/\b4000\b/.test(viewerSrc)) {
    fails += 1;
    bad += 1;
    console.log('BROKEN the literal 4000 is back in Viewer.svelte — the pace has to come from the module');
  } else {
    console.log('ok   no literal 4000 anywhere in Viewer.svelte; the pace comes from slide-pace.ts');
  }

  const fixtures = [
    ['the same shape written as a fixture', GOOD, true],
    ['a hardcoded 4000 with no guard (the shape before #123)', HARDCODED, false],
    ['the pace read outside the effect (a mid-run change is ignored)', READ_OUTSIDE, false],
  ];
  for (const [label, src, want] of fixtures) {
    let out;
    try {
      out = compile(src, { generate: 'client', dev: false, filename: 'fixture.svelte' }).js.code;
    } catch (e) {
      console.log(`BROKEN ${label}: the fixture did not compile (${e && e.message})`);
      bad += 1;
      continue;
    }
    if (!describe(label, readEmit(out), want)) bad += 1;
  }

  console.log(
    bad
      ? `\nVERDICT: ${bad} case(s) wrong — ${fails} of ${total} assertions failed`
      : `\nVERDICT: measured — ${total} assertions OK. The delay is a value the field writes, read inside the effect that owns the timer, and the bar's keymap stands down while a field is focused; the hardcoded, the read-outside and the unguarded shapes all still fail.`,
  );
  return bad || fails ? 1 : 0;
}

main().then((c) => { process.exitCode = c; });
