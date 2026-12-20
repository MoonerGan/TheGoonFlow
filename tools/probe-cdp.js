// The devtools half that more than one live probe needs, in **one** copy.
//
// Every live probe that asks the running app a question reaches it through the
// webview's devtools port, and that layer has three traps in it that cost real
// runs to find. They were each measured on 2026-12-20 during the #22 work:
//
// * the target list is not the window list - it can carry an `about:blank` page
//   belonging to no window of this app, and a page with no `__TAURI_INTERNALS__`
//   cannot answer a single question about this app, so it is not counted;
// * devtools keeps **one client per page**: a second connection to a page that
//   is already held neither opens nor fails, it waits, which hung a whole run
//   with the app alive;
// * a wedged app answers `Runtime.evaluate` with **nothing**, so every connect
//   and every command carries a deadline - without one a run sits there forever
//   and prints no verdict.
//
// `tools/probe-guard.js` is the one copy of the rule about which processes a
// probe may stop; this file is the one copy of the rule about how a probe talks
// to a page. A probe that grows its own copy of this is how #70's disease starts
// in the tools folder.
//
//   const cdp = require('./probe-cdp');
//   const pages = await cdp.goonPages(dbg, 2, 20);
//   const answer = await cdp.call(pages.pages[0], 'list_windows');
const net = require('net');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function freePort() {
  return new Promise((res, rej) => {
    const s = net.createServer();
    s.on('error', rej);
    s.listen(0, '127.0.0.1', () => {
      const p = s.address().port;
      s.close(() => res(p));
    });
  });
}

/** Every page devtools can see, in whatever order it feels like handing them out. */
async function pageTargets(dbg) {
  try {
    const r = await fetch(`http://127.0.0.1:${dbg}/json/list`);
    return (await r.json()).filter((x) => x.type === 'page' && x.webSocketDebuggerUrl);
  } catch {
    return [];
  }
}

/**
 * Everything devtools lists, unfiltered: pages, and in a Chromium that has an extension loaded, that
 * extension's own worker (`type: "service_worker"`, a `chrome-extension://` url). This is how a probe
 * tells "the extension is not in this browser" from "the extension is in it and said no" — a page
 * that stays silent looks identical from the outside, which is what one run of `pairing-probe.js`
 * found out the slow way.
 *
 * Returns **null** when the list did not answer. An empty list and an unreadable list are different
 * facts, and a probe that conflates them has a check that cannot fail. Window counting uses
 * `pageTargets`, never this.
 */
async function allTargets(dbg) {
  try {
    const r = await fetch(`http://127.0.0.1:${dbg}/json/list`);
    return await r.json();
  } catch {
    return null;
  }
}

/** One devtools connection. `ev` runs an expression in that page and hands back the value. */
async function attach(target, connectMs = 6000, commandMs = 15000) {
  const ws = new WebSocket(target.webSocketDebuggerUrl);
  await new Promise((res, rej) => {
    const to = setTimeout(() => rej(new Error(`devtools connect to ${target.url} took over ${connectMs} ms`)), connectMs);
    ws.addEventListener('open', () => {
      clearTimeout(to);
      res();
    });
    ws.addEventListener('error', () => {
      clearTimeout(to);
      rej(new Error(`devtools websocket failed for ${target.url}`));
    });
  });
  let id = 0;
  const pending = new Map();
  ws.addEventListener('message', (evData) => {
    const m = JSON.parse(evData.data);
    if (m.id && pending.has(m.id)) {
      const p = pending.get(m.id);
      pending.delete(m.id);
      if (m.error) p.rej(new Error(JSON.stringify(m.error)));
      else p.res(m.result);
    }
  });
  const send = (method, params) =>
    new Promise((res, rej) => {
      id += 1;
      const to = setTimeout(() => {
        pending.delete(id);
        rej(new Error(`${method} no answer within ${commandMs} ms`));
      }, commandMs);
      pending.set(id, {
        res: (v) => {
          clearTimeout(to);
          res(v);
        },
        rej: (e) => {
          clearTimeout(to);
          rej(e);
        },
      });
      ws.send(JSON.stringify({ id, method, params: params || {} }));
    });
  const ev = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error('page threw: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
    return r.result.value;
  };
  return {
    ev,
    send,
    close: () => {
      try {
        ws.close();
      } catch {
        /* already gone */
      }
    },
  };
}

/** One connection per page target, for the whole run, reused - see the header. */
const byTarget = new Map();
async function clientFor(target) {
  const held = byTarget.get(target.id);
  if (held) return held.client;
  const client = await attach(target);
  const rec = { client, url: target.url, targetId: target.id };
  byTarget.set(target.id, rec);
  return client;
}

function closeAllClients() {
  for (const rec of byTarget.values()) rec.client.close();
  byTarget.clear();
}

/**
 * Attaches to every page devtools can see and says what each one is. A page is a **GoonFlow
 * window** only if it answers `__TAURI_INTERNALS__.invoke` - that is the app's own page, and
 * anything else in the list cannot answer a single question about this app, so counting it as
 * "a window" would make a fake measurement of window count. Every page's own facts come back in
 * the `raw` lines: a page that is not the app is named there rather than quietly dropped.
 */
async function goonPages(dbg, want, seconds) {
  const rounds = Math.max(0, seconds * 4);
  let raw = [];
  let found = [];
  for (let i = 0; i <= rounds; i += 1) {
    const all = [];
    for (const t of await pageTargets(dbg)) {
      let client = null;
      try {
        client = await clientFor(t);
      } catch (e) {
        all.push({ client: null, url: t.url, label: null, goon: false, note: e.message });
        continue;
      }
      const probe = await client
        .ev(
          '(()=>{const I=window.__TAURI_INTERNALS__||{};const m=I.metadata||{};' +
            'const w=m.currentWebview||m.currentWindow||{};' +
            'return {invoke:!!I.invoke,label:w.label||null,href:String(location.href),' +
            'ready:document.readyState,body:document.body?document.body.innerHTML.length:-1,' +
            'title:document.title}})()',
        )
        .catch(() => null);
      if (!probe) {
        all.push({ client, url: t.url, label: null, goon: false, note: 'no answer within 15 s' });
        continue;
      }
      all.push({
        client,
        url: t.url,
        label: probe.label,
        goon: probe.invoke,
        href: probe.href,
        ready: probe.ready,
        body: probe.body,
        title: probe.title,
      });
    }
    raw = all.map(
      (p) =>
        `${String(p.href || p.url).slice(0, 46)} label=${p.label} tauri=${p.goon}` +
        ` ready=${p.ready} body=${p.body}${p.note ? ` (${p.note})` : ''}`,
    );
    found = all.filter((p) => p.goon);
    if (found.length >= want) break;
    if (i < rounds) await sleep(250);
  }
  return { pages: found, raw };
}

/** The app's own command, called from inside a page - the same path the UI uses. */
const inv = (cmd, args) =>
  `window.__TAURI_INTERNALS__.invoke(${JSON.stringify(cmd)}, ${JSON.stringify(args || {})}, {})`;

/**
 * Calls one of the app's commands and hands back the answer or the reason it did not answer.
 * A wedged app never answers a command, and a bare `await` there throws out of the whole probe,
 * so the run ends with "probe failed" instead of a line naming the question the app refused.
 * A refused command is a **failed check**, not a broken run.
 */
async function call(page, cmd, args) {
  try {
    return { ok: true, value: await page.ev(inv(cmd, args)) };
  } catch (e) {
    return { ok: false, err: String((e && e.message) || e) };
  }
}

module.exports = {
  sleep,
  freePort,
  pageTargets,
  allTargets,
  attach,
  clientFor,
  closeAllClients,
  goonPages,
  inv,
  call,
};
