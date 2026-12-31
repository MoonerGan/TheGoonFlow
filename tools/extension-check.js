// tools/extension-check.js - the two clip extensions must stay in step (#70).
//
// extensions/goonflow-clip (Chromium, MV3) and extensions/goonflow-clip-firefox
// are two trees kept in step by hand, and nothing in the build fails when they
// drift: a fix lands in one browser and silently not the other. This check owns
// the PARITY half of that. The policy half - "every fetch addresses loopback, and
// the cookie hosts are exactly the sites the app accepts cookies for" - is owned
// by the Rust test
// companion.rs::extension_sends_to_loopback_only_and_its_cookie_hosts_match_the_app.
// The loopback rule is repeated here on purpose: the Rust test only runs under
// `cargo test`, and a gate that cannot fail on its own is not a gate. Where the
// two agree they print the same words; where they disagree, one of them is wrong.
//
// What it counts, and what it prints:
//   * every file in either tree must exist in both, or be on ONE_SIDE;
//   * a pair that is byte-identical needs nothing else;
//   * a pair that differs must differ ONLY by a documented delta in DELTAS - an
//     undocumented line is a failure, and a documented delta that no longer
//     happens is a failure too, because a stale allowlist hides the next drift;
//   * the manifest pair is compared key by key, with MANIFEST_DELTAS named;
//   * the shared contract: the same context-menu ids, the same route names, the
//     same fetch call sites, the same host_permissions - and each route and each
//     cookie host must also appear in the Rust source, which is the only place
//     that knows what the app actually serves.
//   * the cookie row (#121), in each tree: a paired popup arms the button from one
//     jar read, zero cookies is answered as zero, the options page holds no
//     re-probe control, and the keys it names are exactly the keys `cookies.rs`
//     requires - which is how `xf_user`, a key no code ever asked for, gets caught.
//
// Usage:
//   node tools\extension-check.js                    two trees as shipped
//   node tools\extension-check.js --self-check       the same rounds against a
//                                                    doctored copy in %TEMP%, to
//                                                    show every note can fire
// Exit: 0 every case OK, 1 a parity failure, 4 not measured (a tree, a file or a
// delta named here could not be read).

const fs = require('fs');
const path = require('path');

const ROOT = path.join(__dirname, '..');
const CHROMIUM = path.join(ROOT, 'extensions', 'goonflow-clip');
const FIREFOX = path.join(ROOT, 'extensions', 'goonflow-clip-firefox');
const RUST = path.join(ROOT, 'apps', 'desktop', 'src-tauri', 'src', 'companion.rs');
const COOKIES = path.join(ROOT, 'apps', 'desktop', 'src-tauri', 'src', 'cookies.rs');

// Files that legitimately exist in one tree only, with the reason this check
// prints. A new file in one tree is drift until it is written here.
const ONE_SIDE = { 'README.md': 'chromium' };

// The Firefox copy of a code file, normalized back toward the Chromium copy by
// these documented deltas. Each one must fire, or the check fails.
const CODE_DELTAS = {
  'popup.js': [
    {
      name: 'api shim',
      // Firefox's own namespace; the Chromium copy has no `browser` global.
      drop: ['const api = typeof browser !== "undefined" ? browser : chrome;'],
      toChromeNamespace: true,
    },
    {
      name: 'wording: add-on vs extension',
      // User-visible text, not behaviour.
      replace: [
        [
          'the add-on needs the cookies permission',
          'the extension needs the cookies permission',
        ],
      ],
    },
  ],
  'options.js': [],
};

// Manifest keys that legitimately differ, each with the value it must have on
// each side. Anything else that differs is drift. Firefox has no service worker,
// and its MV3 support starts at 109 while the Chromium copy says 121; both are
// printed by name so a reader can see what the two trees actually claim.
const MANIFEST_DELTAS = {
  background: { chromium: { service_worker: 'background.js' }, firefox: { scripts: ['background.js'] } },
  browser_specific_settings: {
    chromium: { gecko: { id: 'goonflow-clip@dev.goonflow.local', strict_min_version: '121.0' } },
    firefox: { gecko: { id: 'goonflow-clip@dev.goonflow.local', strict_min_version: '109.0' } },
  },
};

function readCode(file) {
  // Comment-only lines and blank lines carry no behaviour, so wording in them is
  // not parity: a header that says "Firefox variant" is not a second
  // implementation. Everything else must match, or be a documented delta.
  return fs
    .readFileSync(file, 'utf8')
    .split(/\r?\n/)
    .map((l, i) => ({ n: i + 1, t: l }))
    .filter((l) => l.t.trim() !== '' && !l.t.trim().startsWith('//'));
}

function normalizeFirefox(lines, deltas, fired, file) {
  let out = lines.slice();
  for (const d of deltas) {
    for (const drop of d.drop || []) {
      const hit = out.filter((l) => l.t.trim() === drop.trim());
      if (hit.length !== 1) {
        throw {
          notMeasured: `delta "${d.name}" in ${file}: expected the line ${JSON.stringify(drop)} exactly once, found ${hit.length}`,
        };
      }
      out = out.filter((l) => l !== hit[0]);
      fired.add(`${file}: ${d.name} (dropped ${JSON.stringify(drop)})`);
    }
    for (const [from, to] of d.replace || []) {
      let n = 0;
      out = out.map((l) => {
        if (!l.t.includes(from)) return l;
        n++;
        return { n: l.n, t: l.t.replace(from, to) };
      });
      if (n === 0) {
        throw {
          notMeasured: `delta "${d.name}" in ${file}: nothing carries ${JSON.stringify(from)} any more`,
        };
      }
      fired.add(`${file}: ${d.name} (${n} line(s))`);
    }
    if (d.toChromeNamespace) {
      let n = 0;
      out = out.map((l) => {
        if (!/\bapi\./.test(l.t)) return l;
        n++;
        return { n: l.n, t: l.t.replace(/\bapi\./g, 'chrome.') };
      });
      if (n === 0) {
        throw { notMeasured: `delta "${d.name}" in ${file}: no api.* call left to rewrite` };
      }
      fired.add(`${file}: api namespace -> chrome namespace (${n} line(s))`);
    }
  }
  return out;
}

function sameJson(a, b) {
  return JSON.stringify(a) === JSON.stringify(b);
}

function checkTrees(left, right, rustFile) {
  const cases = [];
  const fails = [];
  const fired = new Set();
  const want = (name, ok, detail) => {
    cases.push(name);
    if (!ok) fails.push(`${name}: ${detail}`);
  };

  if (!fs.existsSync(left) || !fs.existsSync(right)) {
    throw { notMeasured: `a tree is not there: ${left} / ${right}` };
  }
  const rust = fs.readFileSync(rustFile, 'utf8');

  const names = [...new Set([...fs.readdirSync(left), ...fs.readdirSync(right)])].sort();

  // 1. file sets
  for (const name of names) {
    const inLeft = fs.existsSync(path.join(left, name));
    const inRight = fs.existsSync(path.join(right, name));
    if (inLeft && inRight) {
      want(`${name} is in both trees`, true, '');
      continue;
    }
    const side = ONE_SIDE[name];
    const ok = side && ((side === 'chromium' && inLeft && !inRight) || (side === 'firefox' && inRight && !inLeft));
    want(`${name} one-sided`, !!ok, ok ? '' : `only in ${inLeft ? 'chromium' : 'firefox'}, and the allowlist says ${side || 'nobody'}`);
  }

  // 2. every shared file
  const menuIds = { chromium: null, firefox: null };
  const routes = { chromium: new Set(), firefox: new Set() };
  const fetches = { chromium: new Set(), firefox: new Set() };
  const hosts = { chromium: null, firefox: null };

  for (const name of names) {
    const pa = path.join(left, name);
    const pb = path.join(right, name);
    if (!fs.existsSync(pa) || !fs.existsSync(pb)) continue;
    const ba = fs.readFileSync(pa);
    const bb = fs.readFileSync(pb);
    if (ba.equals(bb)) {
      want(`${name} byte-identical`, true, '');
      continue;
    }
    if (name === 'manifest.json') {
      let ma;
      let mb;
      try {
        ma = JSON.parse(ba.toString('utf8'));
        mb = JSON.parse(bb.toString('utf8'));
      } catch (e) {
        want('manifest.json parses', false, e.message);
        continue;
      }
      want('manifest.json parses', true, '');
      hosts.chromium = ma.host_permissions;
      hosts.firefox = mb.host_permissions;
      const keys = [...new Set([...Object.keys(ma), ...Object.keys(mb)])];
      for (const key of keys) {
        const allowed = MANIFEST_DELTAS[key];
        if (allowed) {
          const okA = sameJson(ma[key], allowed.chromium);
          const okB = sameJson(mb[key], allowed.firefox);
          want(`manifest ${key} differs only as documented`, okA && okB, okA && okB ? '' : `chromium ${JSON.stringify(ma[key])} / firefox ${JSON.stringify(mb[key])}`);
          if (okA && okB) fired.add(`manifest.json: ${key}`);
          continue;
        }
        want(`manifest ${key} is equal`, sameJson(ma[key], mb[key]), `chromium ${JSON.stringify(ma[key])} / firefox ${JSON.stringify(mb[key])}`);
      }
      continue;
    }
    if (!/\.(js|html)$/.test(name)) {
      want(`${name} differs`, false, `${ba.length} B vs ${bb.length} B, and a binary delta has no documented form`);
      continue;
    }
    const deltas = CODE_DELTAS[name];
    const firstCodeDiff = (x, y) => {
      const p = readCode(x);
      const q = readCode(y);
      const top = Math.max(p.length, q.length);
      for (let i = 0; i < top; i++) {
        if ((p[i] && p[i].t) !== (q[i] && q[i].t)) {
          return `first difference at ${name}:${p[i] ? p[i].n : 'end'} ${JSON.stringify(p[i] ? p[i].t : '<end>')} vs ${name}:${q[i] ? q[i].n : 'end'} ${JSON.stringify(q[i] ? q[i].t : '<end>')}`;
        }
      }
      return 'code matches once comments are ignored';
    };
    if (!deltas) {
      want(`${name} differs`, false, `${ba.length} B vs ${bb.length} B, and this file has no documented delta (${firstCodeDiff(pa, pb)})`);
      continue;
    }
    const a = readCode(pa);
    const b = normalizeFirefox(readCode(pb), deltas, fired, name);
    let firstDiff = null;
    const max = Math.max(a.length, b.length);
    for (let i = 0; i < max; i++) {
      if ((a[i] && a[i].t) !== (b[i] && b[i].t)) {
        firstDiff = `chromium ${name}:${a[i] ? a[i].n : 'end'} ${JSON.stringify(a[i] ? a[i].t : '<end>')} vs firefox ${name}:${b[i] ? b[i].n : 'end'} ${JSON.stringify(b[i] ? b[i].t : '<end>')}`;
        break;
      }
    }
    want(`${name} code matches once deltas are applied`, firstDiff === null, firstDiff || '');
    continue;
  }

  // 3. the shared contract, read out of both trees
  const grab = (dir) => {
    const out = { menus: [], routes: [], fetches: [] };
    for (const f of fs.readdirSync(dir)) {
      if (!/\.js$/.test(f)) continue;
      const s = fs
        .readFileSync(path.join(dir, f), 'utf8')
        .split(/\r?\n/)
        .filter((l) => !l.trim().startsWith('//'))
        .join('\n');
      for (const m of s.match(/id: *"(gf-[a-z-]+)"/g) || []) out.menus.push(m.match(/"(gf-[a-z-]+)"/)[1]);
      for (const r of s.match(/\/api\/[a-z_/-]+/gi) || []) out.routes.push(r);
      let m;
      const re = /fetch\(\s*[`'"]([^`'"]*)/g;
      while ((m = re.exec(s)) !== null) out.fetches.push(m[1]);
    }
    out.menus = [...new Set(out.menus)];
    out.routes = [...new Set(out.routes)];
    out.fetches = [...new Set(out.fetches)];
    return out;
  };
  const a = grab(left);
  const b = grab(right);

  want('context-menu ids match', sameJson(a.menus, b.menus), `chromium ${a.menus.join(',')} / firefox ${b.menus.join(',')}`);
  want('four context-menu ids, none missing', a.menus.length === 4, `found ${a.menus.length}: ${a.menus.join(',')}`);
  want('the routes each tree calls match', sameJson(a.routes, b.routes), `chromium ${a.routes.join(',')} / firefox ${b.routes.join(',')}`);
  want('the fetch call sites each tree makes match', sameJson(a.fetches, b.fetches), `chromium ${a.fetches.length} / firefox ${b.fetches.length}`);
  for (const f of a.fetches) {
    want(`fetch ${f} addresses loopback`, f.startsWith('http://127.0.0.1:'), 'not the local companion API');
  }
  for (const r of a.routes) {
    want(`route ${r} exists in companion.rs`, rust.includes(r), 'the extension calls a route the app does not name');
  }

  // 4. the host list, and the Rust side's knowledge of it
  if (!hosts.chromium) {
    const ma = JSON.parse(fs.readFileSync(path.join(left, 'manifest.json'), 'utf8'));
    const mb = JSON.parse(fs.readFileSync(path.join(right, 'manifest.json'), 'utf8'));
    hosts.chromium = ma.host_permissions;
    hosts.firefox = mb.host_permissions;
  }
  want('host_permissions match', sameJson(hosts.chromium, hosts.firefox), `chromium ${JSON.stringify(hosts.chromium)} / firefox ${JSON.stringify(hosts.firefox)}`);
  for (const h of hosts.chromium) {
    if (h.startsWith('http://')) {
      want(`loopback grant ${h}`, h === 'http://127.0.0.1/*' || h === 'http://localhost/*', 'a plain-http grant that is not loopback');
      continue;
    }
    const host = h.replace(/^https:\/\//, '').replace(/\/\*$/, '');
    want(`cookie host ${host} is named in companion.rs`, rust.includes(host), 'granted in the manifest, unknown to the app');
  }

  // 5. the cookie row (#121), structural, because nothing here opens a browser: the
  // button has to arm itself from one jar read (it shipped `disabled` and nothing
  // ever cleared it), zero has to be said as zero, the options page has to hold no
  // re-probe control, and the keys the popup names have to be the keys the app
  // requires - read out of cookies.rs, since a hand-copied list is how this row
  // came to advertise `xf_user`, which no code ever asked for.
  const required = requiredKeys();
  for (const [label, dir] of [
    ['chromium', left],
    ['firefox', right],
  ]) {
    const popup = fs.readFileSync(path.join(dir, 'popup.js'), 'utf8');
    const optionsJs = fs.readFileSync(path.join(dir, 'options.js'), 'utf8');
    const optionsHtml = fs.readFileSync(path.join(dir, 'options.html'), 'utf8');

    const at = popup.indexOf('if (res.ok && v.app === "TheGoonFlow") {');
    const block = at < 0 ? '' : popup.slice(at, popup.indexOf('} else {', at));
    want(
      `${label}: a paired popup arms the cookie button`,
      block.includes('primeCookie('),
      at < 0
        ? 'the branch that answers "paired" is not where this check expects it'
        : 'a paired popup leaves #cookie disabled, so a page with a real cookie reads as one with none',
    );
    want(
      `${label}: arming reads the jar and says the count`,
      /btn\.disabled = false;[\s\S]{0,160}cookie\(s\) for .*ready to send/.test(popup),
      'the button is enabled without naming what was found, or it is never enabled at all',
    );
    want(
      `${label}: zero cookies is said as zero`,
      /no cookies for /.test(popup),
      'a zero-cookie read has no sentence of its own, so it reads as a send',
    );
    want(
      `${label}: the options page holds no re-probe control`,
      !optionsHtml.includes('data-check') && !optionsJs.includes('recheck('),
      'a Check button is back: it re-asked what the page already asks when it opens',
    );

    const sites = loginSites(popup);
    want(
      `${label}: the popup names its login sites with what each needs`,
      !!sites && Object.keys(sites).length === 3,
      sites ? `read ${Object.keys(sites).join(',')}` : 'LOGIN_SITES is not shaped as this check expects',
    );
    for (const [host, hit] of Object.entries(sites || {})) {
      const needs = required[hit.site];
      want(
        `${label}: ${host} asks for exactly what the app requires (${hit.site})`,
        !!needs && sameJson(needs, hit.needs),
        needs
          ? `the app requires ${needs.join(' and ')}; the popup says ${hit.needs.join(' and ')}`
          : `cookies.rs names no required keys for ${hit.site}`,
      );
    }
  }

  return { cases, fails, fired, summary: { menus: a.menus.length, routes: a.routes.length, fetches: a.fetches.length, hosts: hosts.chromium.length } };
}

/// `cookies.rs::required` is the one list that decides whether a paste is a
/// session. Both arms' site names are read, so `ehentai | "exhentai"` counts twice.
function requiredKeys() {
  const src = fs.readFileSync(COOKIES, 'utf8');
  const at = src.indexOf('fn required(');
  if (at < 0) throw { notMeasured: `${COOKIES}: no "fn required(" - the required-key list cannot be read` };
  const body = src.slice(at, src.indexOf('\n}', at));
  const out = {};
  for (const line of body.split(/\r?\n/)) {
    const arrow = line.indexOf('=>');
    if (arrow < 0 || !line.includes('(&[')) continue;
    const sites = (line.slice(0, arrow).match(/"([a-z0-9_]+)"/g) || []).map((x) => x.slice(1, -1));
    const list = (line.slice(arrow).match(/\(&\[([^\]]*)\]/) || [])[1] || '';
    const keys = (list.match(/"([a-z0-9_]+)"/g) || []).map((x) => x.slice(1, -1));
    for (const s of sites) out[s] = keys;
  }
  if (Object.keys(out).length === 0) {
    throw { notMeasured: `${COOKIES}: fn required( is there but no arm of it parses` };
  }
  return out;
}

function loginSites(src) {
  const at = src.indexOf('const LOGIN_SITES = {');
  if (at < 0) return null;
  const body = src.slice(at, src.indexOf('};', at));
  const out = {};
  for (const m of body.matchAll(/"([a-z0-9.-]+)"\s*:\s*\{\s*site:\s*"([a-z0-9]+)"\s*,\s*needs:\s*"([^"]*)"/g)) {
    out[m[1]] = { site: m[2], needs: m[3].split(' and ') };
  }
  return Object.keys(out).length ? out : null;
}

function report(r, label) {
  const lines = [];
  lines.push(`${label}: ${r.cases.length} parity case(s), ${r.fired.size} documented delta(s), ${r.fails.length} failure(s)`);
  lines.push(`  contract: ${r.summary.menus} menu ids, ${r.summary.routes} routes, ${r.summary.fetches} fetch call sites, ${r.summary.hosts} host grants`);
  for (const d of [...r.fired].sort()) lines.push(`  delta in step: ${d}`);
  for (const f of r.fails) lines.push(`  FAIL ${f}`);
  return lines;
}

function selfCheck() {
  const scratch = path.join(process.env.TEMP || process.env.TMP || '.', `goon-ext-check-${process.pid}-${Math.floor(Math.random() * 1e6)}`);
  fs.mkdirSync(scratch, { recursive: true });
  const L = path.join(scratch, 'chromium');
  const R = path.join(scratch, 'firefox');
  const guard = [];
  const reset = () => {
    for (const d of [L, R]) fs.rmSync(d, { recursive: true, force: true });
    fs.cpSync(CHROMIUM, L, { recursive: true });
    fs.cpSync(FIREFOX, R, { recursive: true });
  };
  const expect = (name, mutate, expectFail) => {
    reset();
    if (mutate) mutate();
    let r;
    try {
      r = checkTrees(L, R, RUST);
    } catch (e) {
      const why = e.notMeasured || e.message || String(e);
      if (expectFail) guard.push(`${name}: fired as expected, by refusing to apply a delta (${why})`);
      else guard.push(`${name}: NOT MEASURED ${why}`);
      return;
    }
    if (expectFail) {
      const hit = r.fails.length > 0;
      guard.push(`${name}: ${hit ? 'fired as expected' : 'DID NOT FIRE'} (${r.fails.slice(0, 2).join(' | ') || `no failure in ${r.cases.length} cases`})`);
    } else {
      guard.push(`${name}: ${r.fails.length === 0 ? 'clean, as expected' : `UNEXPECTED FAILURE ${r.fails[0]}`}`);
    }
  };

  expect('control: untouched copies of both trees', null, false);
  expect('a fetch aimed at a remote host in the Firefox copy', () => {
    fs.appendFileSync(path.join(R, 'background.js'), '\nfetch("https://example.invalid/x");\n');
  }, true);
  expect('a context-menu id renamed in the Firefox copy', () => {
    const f = path.join(R, 'background.js');
    fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('gf-clip-selection', 'gf-clip-select'), 'utf8');
  }, true);
  expect('a cookie host swapped in the Firefox manifest', () => {
    const f = path.join(R, 'manifest.json');
    fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('exhentai.org', 'exhentai.example'), 'utf8');
  }, true);
  expect('a route only the Chromium copy calls', () => {
    const f = path.join(L, 'popup.js');
    fs.appendFileSync(f, '\nfetch(`http://127.0.0.1:${port}/api/brand-new`);\n');
  }, true);
  expect('a file that only the Firefox copy has', () => {
    fs.writeFileSync(path.join(R, 'extra.js'), '// new\n', 'utf8');
  }, true);
  expect('the api shim removed but its calls left behind', () => {
    const f = path.join(R, 'popup.js');
    fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('const api = typeof browser !== "undefined" ? browser : chrome;\n', ''), 'utf8');
  }, true);
  expect('a real fix landing in one tree only', () => {
    const f = path.join(L, 'background.js');
    fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace('Clip this page to GoonFlow', 'Clip this page to GoonFlow, please'), 'utf8');
  }, true);
  // Both trees at once, so parity stays green and only the cookie-row case can fire.
  const bothPopups = (from, to) => {
    for (const f of [path.join(L, 'popup.js'), path.join(R, 'popup.js')]) {
      fs.writeFileSync(f, fs.readFileSync(f, 'utf8').replace(from, to), 'utf8');
    }
  };
  expect('a paired popup that never arms the cookie button (#121)', () => {
    bothPopups('      if (login) await primeCookie(login, cookieBtn, cookieStatus);\n', '');
  }, true);
  expect('the popup advertising a key the app never requires (#121)', () => {
    bothPopups('needs: "xf_session"', 'needs: "xf_session and xf_user"');
  }, true);
  expect('the options page growing a re-probe button back (#121)', () => {
    for (const d of [L, R]) {
      const f = path.join(d, 'options.js');
      fs.writeFileSync(f, fs.readFileSync(f, 'utf8') + '\nasync function recheck(site) { return showState(site, "", site); }\n', 'utf8');
    }
  }, true);

  fs.rmSync(scratch, { recursive: true, force: true });
  for (const g of guard) console.log('  guard ' + g);
  const bad = guard.filter((g) => /DID NOT FIRE|UNEXPECTED|NOT MEASURED/.test(g));
  console.log(`guard: ${guard.length - bad.length}/${guard.length} guard cases OK`);
  return bad.length === 0 ? 0 : 1;
}

function main() {
  const argv = process.argv.slice(2);
  if (argv.includes('--self-check')) {
    const r = checkTrees(CHROMIUM, FIREFOX, RUST);
    for (const l of report(r, 'shipped trees')) console.log(l);
    console.log('--self-check: doctored copies under %TEMP%');
    const g = selfCheck();
    console.log(g === 0 ? 'VERDICT: all cases OK' : 'VERDICT: a guard case did not fire');
    return g === 0 && r.fails.length === 0 ? 0 : 1;
  }
  let r;
  try {
    r = checkTrees(CHROMIUM, FIREFOX, RUST);
  } catch (e) {
    console.log('NOT MEASURED ' + (e.notMeasured || e.message || e));
    return 4;
  }
  for (const l of report(r, 'shipped trees')) console.log(l);
  console.log(r.fails.length === 0 ? 'VERDICT: all cases OK' : `VERDICT: ${r.fails.length} parity failure(s)`);
  return r.fails.length === 0 ? 0 : 1;
}

if (require.main === module) process.exit(main());
module.exports = { checkTrees };
