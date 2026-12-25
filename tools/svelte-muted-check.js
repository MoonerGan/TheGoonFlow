// #108, measured against the installed compiler rather than argued: does the app's own `<video>`
// markup put the mute on the element **before the element is put in the page**, and does it keep
// following the switch afterwards?
//
// Why this is a check and not a comment. A browser decides about `autoplay` when the element starts
// loading, so a mute that has to make a clip start has to be on the element by then. `muted` is not a
// reflected attribute: an `attr(...)` call, or a property write that lands after the append, is a
// different moment. And a write that is only in the setup path stops following the switch the moment
// the component is built. Both of those are claims about what the compiler emits, and they rot the day
// Svelte changes its emit — so they are read off the emit here, and this file fails if they stop
// holding.
//
// It compiles the app's own `Viewer.svelte`, not a stand-in, because the shape matters. An earlier
// version of this file compiled a fixture holding `let muted = $state(false)` that nothing ever wrote;
// the compiler folds that into a constant (`let muted = false;`) and the test then "passed" for a
// reason that has nothing to do with the app. `Viewer.svelte` reads `playback.muted`, a property of a
// shared record that a checkbox writes, and that is the shape being measured.
//
// Two cases, because a check that cannot fail is not a check:
//
//   * `Viewer.svelte` as shipped. The `<video>`'s `muted` must be a property write, inside the
//     reactive block, before the element is appended, and must not be written as an attribute.
//   * `defaultMuted={…}` — the look-alike spelling. Must **fail** the same predicate. If it ever
//     passes, this file's claim about the two spellings is wrong.
//
//   node tools/svelte-muted-check.js
//
// Exit codes: 0 both cases answered as asked; 1 the emit moved, or the negative case stopped being
// negative; 4 not measured — the component could not be read, or no compiler could be loaded.
'use strict';

const { createRequire } = require('module');
const fs = require('fs');
const path = require('path');

const REPO = path.resolve(__dirname, '..');
const VIEWER = path.join(REPO, 'apps', 'desktop', 'src', 'components', 'Viewer.svelte');
const EXIT_NOT_MEASURED = 4;

function loadCompiler() {
  const entry = path.join(REPO, 'apps', 'desktop', 'index.html');
  const from = fs.existsSync(entry) ? entry : path.join(REPO, 'apps', 'desktop', 'package.json');
  const req = createRequire(from);
  const version = req('svelte/package.json').version;
  return { compile: req('svelte/compiler').compile, version };
}

const SCRIPT = [
  '<script lang="ts">',
  '  import { playback } from "../lib/playback.svelte";',
  '  let src = "a";',
  '  let el = $state<HTMLVideoElement | null>(null);',
  '</script>',
];

const markup = (muteAttr) =>
  [
    ...SCRIPT,
    `<video src={src} controls={playback.showControls} loop={playback.loopVideo} autoplay ${muteAttr}={playback.muted} bind:this={el}></video>`,
    '',
  ].join('\n');

/** Reads the emit: where the mute is written, whether that write sits inside a reactive block, and
 *  whether it happens before the element is appended. `blockOpen` is the nearest `$.template_effect(`
 *  (or `$.derived(`) line above the write — Svelte puts a reactive element-property write in one. */
function readEmit(code) {
  const lines = code.split('\n');
  const allOf = (re) => lines.reduce((out, l, i) => (re.test(l) ? out.concat(i) : out), []);
  const at = (re) => allOf(re)[0] ?? -1;
  const appendAt = at(/append\(/);
  const mutedProps = allOf(/\.muted\s*=/);
  const mutedPropAt = mutedProps.length ? mutedProps[0] : -1;
  const mutedAttrAt = at(/attr\([^,]+,\s*["']muted["']/);
  const defaultMutedAt = at(/defaultMuted|\.defaultMuted\s*=/);
  const controlsPropAt = at(/\.controls\s*=/);
  const loopPropAt = at(/\.loop\s*=/);
  const blockOpens = allOf(/\$\.(template_effect|derived|derived_safe_sync)\s*\(/);
  const writeAt = mutedProps.filter((i) => appendAt < 0 || i < appendAt).pop() ?? -1;
  // The write that matters is the one the render path takes just before the append. Its block is the
  // nearest reactive call above it that is still open at that line — tried nearest first and checked
  // by brace depth, so a block that closed two lines earlier does not get credited with the write,
  // and a write inside a nested block is not dismissed because an outer one closed.
  let blockOpenAt = -1;
  for (const open of blockOpens.filter((i) => i < writeAt).reverse()) {
    let depth = 0;
    for (let i = open; i < writeAt; i += 1) {
      depth += (lines[i].match(/\{/g) || []).length - (lines[i].match(/\}/g) || []).length;
    }
    if (depth > 0) {
      blockOpenAt = open;
      break;
    }
  }
  const reactiveWrite = blockOpenAt >= 0;
  return {
    appendAt,
    mutedPropAt: writeAt,
    mutedProps,
    mutedAttrAt,
    defaultMutedAt,
    controlsPropAt,
    loopPropAt,
    blockOpenAt,
    // The mute lands on the element in time for the load the page asks for.
    mutedBeforeAppend: writeAt >= 0 && appendAt >= 0 && writeAt < appendAt,
    // And it keeps following the record, so a switch moved while a clip is open reaches the element
    // that is already on screen.
    mutedIsReactive: reactiveWrite,
    writtenAsAttribute: mutedAttrAt >= 0,
  };
}

function report(label, e, want) {
  const holds =
    e.mutedBeforeAppend && e.mutedIsReactive && !e.writtenAsAttribute &&
    e.controlsPropAt < e.appendAt && e.loopPropAt < e.appendAt;
  const ok = holds === want;
  console.log(
    `${ok ? 'ok  ' : 'BROKEN'} ${label}: property write before append=${e.mutedBeforeAppend}, inside a reactive block=${e.mutedIsReactive} ` +
      `(block opens at ${e.blockOpenAt}, muted written at ${e.mutedProps.join(', ') || '-'}${e.mutedProps.length > 1 ? ` (${e.mutedProps.length} writes)` : ''}, ` +
      `append at ${e.appendAt}), controls at ${e.controlsPropAt}, loop at ${e.loopPropAt}, written as an attribute=${e.writtenAsAttribute}`,
  );
  return ok;
}

function main() {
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
  console.log(`component: ${path.relative(REPO, VIEWER)}`);

  let bad = 0;

  let shipped;
  try {
    shipped = compile(fs.readFileSync(VIEWER, 'utf8'), {
      generate: 'client',
      dev: false,
      filename: 'Viewer.svelte',
    }).js.code;
  } catch (e) {
    console.log(`not measured: Viewer.svelte did not compile (${e && e.message})`);
    return EXIT_NOT_MEASURED;
  }
  const videoLines = shipped.split('\n').filter((l) => /video\.(muted|loop|controls)\s*=/.test(l));
  console.log(`the app's element writes, as emitted: ${videoLines.join(' ') || 'none'}`);
  if (!report('the shipped Viewer.svelte', readEmit(shipped), true)) bad += 1;

  const negative = readEmit(compile(markup('defaultMuted'), { generate: 'client', dev: false }).js.code);
  const stillNegative =
    !(negative.mutedBeforeAppend && negative.mutedIsReactive && !negative.writtenAsAttribute);
  console.log(
    `${stillNegative ? 'ok  ' : 'BROKEN'} \`defaultMuted={…}\` (the look-alike spelling): still fails the same test ` +
      `(property write before append=${negative.mutedBeforeAppend}, inside a reactive block=${negative.mutedIsReactive}, ` +
      `defaultMuted seen at ${negative.defaultMutedAt}, muted written at ${negative.mutedProps.join(', ') || 'never'})`,
  );
  if (!stillNegative) bad += 1;

  console.log(
    bad
      ? `\nVERDICT: ${bad} case(s) wrong — the emit no longer answers the way #108's markup assumes`
      : '\nVERDICT: measured — the mute is on the element before the page asks it to load, it keeps following the record, and the look-alike spelling does neither',
  );
  return bad ? 1 : 0;
}

process.exitCode = main();
