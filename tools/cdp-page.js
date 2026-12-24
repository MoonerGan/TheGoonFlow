// One rule, one copy: attach to **the app's own page**, and only once that page has a live
// execution context.
//
// The target list answers as soon as the DevTools port is up, and WebView2 lists its first page
// target **before it has navigated** — `url: "about:blank"`, no execution context. Every probe that
// grabbed `t[0]` used to get away with that, because the profile was already warm and the navigation
// had happened by the time the port answered. Since #61 the app's data lives beside the exe, so a
// probe's throwaway copy builds a **new** profile in its own scratch folder and the first paint takes
// longer — measured on 2026-12-24: `tools\filter-ui-probe.js` attached to the blank target and died
// on `{"code":-32000,"message":"Execution context was destroyed."}` while the real page loaded behind
// it (exit 3, `%TEMP%\goon-dev\filterui61.log`). A probe that measures the blank page measures nothing.
//
// So the wait is here rather than in each probe: the same three-line loop copied three times is three
// chances to fix it in only one of them.
//
//   const { attachAppPage } = require('./cdp-page');
//   const page = await attachAppPage(port);           // { send, ev, close, url, title, pid? }
//
// `ev` retries a context that was destroyed **under it** — which is what a probe's own `Page.reload`
// does — and rethrows anything else, so a page that is genuinely broken still fails the probe rather
// than being retried into silence.
'use strict';

/** A page target the probe can work with: a real URL, and an execution context that answers. */
const BLANK = /^about:blank$/i;

async function pageTargets(port) {
  const r = await fetch(`http://127.0.0.1:${port}/json/list`);
  return (await r.json()).filter((x) => x.type === 'page' && x.webSocketDebuggerUrl);
}

/** Opens the socket and returns `send`/`ev`. Split out so the caller can pick the target it wants. */
function openSocket(wsUrl) {
  const ws = new WebSocket(wsUrl);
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
  return {
    ws,
    send: (method, params) =>
      new Promise((res, rej) => {
        id += 1;
        pending.set(id, { res, rej });
        ws.send(JSON.stringify({ id, method, params: params || {} }));
      }),
    opened: new Promise((res, rej) => {
      ws.addEventListener('open', res);
      ws.addEventListener('error', () => rej(new Error('devtools websocket failed')));
    }),
  };
}

const DESTROYED = /Execution context was destroyed|Cannot find context/i;
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/**
 * Attaches to the app's page on `port`.
 *
 * @param {number} port          the `--remote-debugging-port` the app was started with
 * @param {object} [opts]        `timeoutMs` (default 60 s) and `log` (default none) for what it waited on
 * @returns {{send, ev, close, url: string, title: string, waited: object}}
 */
async function attachAppPage(port, { timeoutMs = 60000, log = null } = {}) {
  const deadline = Date.now() + timeoutMs;
  const waited = { blanks: 0, pages: 0, contexts: 0 };
  let opened = null;
  let target = null;
  while (Date.now() < deadline) {
    let list = [];
    try {
      list = await pageTargets(port);
    } catch {
      /* the port is not up yet */
    }
    const real = list.filter((t) => !BLANK.test(t.url));
    waited.pages = list.length;
    if (real.length) {
      target = real[0];
      const sock = openSocket(target.webSocketDebuggerUrl);
      try {
        await sock.opened;
      } catch (e) {
        if (log) log(`devtools socket on ${target.url} refused: ${e.message}`);
        await sleep(400);
        continue;
      }
      // The URL is not enough: a target can name its page and still be mid-navigation, which is
      // where "Execution context was destroyed" comes from. Ask the page something and believe the
      // answer only when it is the app.
      const alive = await isAlive(sock.send);
      if (alive) {
        opened = sock;
        waited.contexts = alive;
        break;
      }
      sock.ws.close();
      waited.blanks += 1;
    } else if (list.length) {
      waited.blanks += 1;
    }
    await sleep(400);
  }
  if (!opened) {
    throw new Error(
      `devtools port ${port} never reported a live app page within ${timeoutMs} ms ` +
        `(targets seen ${waited.pages}, not-yet-navigated ${waited.blanks})`,
    );
  }
  const { send } = opened;
  const raw = async (expression) => {
    const r = await send('Runtime.evaluate', { expression, awaitPromise: true, returnByValue: true });
    if (r.exceptionDetails) throw new Error('page threw: ' + JSON.stringify(r.exceptionDetails).slice(0, 400));
    return r.result.value;
  };
  const ev = async (expression, attempts = 3) => {
    for (let i = 0; ; i += 1) {
      try {
        return await raw(expression);
      } catch (e) {
        if (i >= attempts - 1 || !DESTROYED.test(e && e.message ? e.message : String(e))) throw e;
        await sleep(500);
      }
    }
  };
  const title = await ev('document.title').catch(() => '');
  return {
    send,
    ev,
    close: () => opened.ws.close(),
    url: target.url,
    title,
    waited,
  };
}

/** Asks the page one thing and accepts only an answer that says the app is there. Returns the ready
 *  state it read, or null. `location.href` rather than `document.location` because a target with no
 *  context answers with an error, and an error is a "no". */
async function isAlive(send) {
  try {
    const r = await send('Runtime.evaluate', {
      expression: '({ ready: document.readyState, href: String(location.href) })',
      returnByValue: true,
    });
    const v = r && r.result && r.result.value;
    if (!v || !v.href || BLANK.test(v.href)) return null;
    return v.ready || 'unknown';
  } catch {
    return null;
  }
}

module.exports = { attachAppPage, pageTargets };
