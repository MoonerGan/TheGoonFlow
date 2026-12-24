// `tools/cdp-page.js`'s own check: no vault, no exe, no window. It stubs the DevTools port and the
// websocket, so all five answers are forced on purpose — including the two the probes must not get:
// attaching to an unnavigated `about:blank` target, and deciding a page is dead when it is only
// mid-reload. A helper that decides **which page gets measured** cannot be trusted because it looks
// right; the same rule `tools\probe-guard-check.js` states for the process guard.
//
//   node tools/cdp-page-check.js          # prints "N/5 attach cases OK", exit 0 or 1
'use strict';

const { attachAppPage } = require('./cdp-page');

const cases = [];
const check = (name, fn) => cases.push({ name, fn });

/** A fake DevTools port. `targets` is what `/json/list` answers; `replies` says what the page answers
 *  a `Runtime.evaluate`, by count, so one case can be blank for two polls and alive on the third. */
function stub({ targets, replies }) {
  const sent = [];
  let evals = 0;
  globalThis.fetch = async () => ({ json: async () => targets });
  globalThis.WebSocket = class {
    constructor(url) {
      this.url = url;
      this.listeners = {};
      this.closed = false;
      setTimeout(() => this.emit('open'), 0);
    }
    addEventListener(type, fn) {
      (this.listeners[type] = this.listeners[type] || []).push(fn);
    }
    emit(type, payload) {
      (this.listeners[type] || []).forEach((f) => f(payload));
    }
    send(raw) {
      const msg = JSON.parse(raw);
      sent.push(msg);
      let reply;
      if (msg.method === 'Runtime.evaluate') {
        evals += 1;
        const step = replies[Math.min(evals, replies.length) - 1];
        if (step && typeof step === 'object' && 'err' in step) {
          reply = { id: msg.id, error: { code: -32000, message: step.err } };
        } else if (step === 'error') {
          reply = { id: msg.id, error: { code: -32000, message: 'Execution context was destroyed' } };
        } else {
          reply = { id: msg.id, result: { result: { value: step } } };
        }
      } else {
        reply = { id: msg.id, result: {} };
      }
      setTimeout(() => this.emit('message', { data: JSON.stringify(reply) }), 0);
    }
    close() {
      this.closed = true;
    }
  };
  return { sent, evals: () => evals };
}

const ALIVE = { ready: 'complete', href: 'http://tauri.localhost/' };

check('an unnavigated target is never attached', async () => {
  stub({ targets: [{ type: 'page', url: 'about:blank', webSocketDebuggerUrl: 'ws://x/1' }], replies: [ALIVE] });
  try {
    await attachAppPage(1, { timeoutMs: 900 });
  } catch (e) {
    if (!/never reported a live app page/.test(e.message)) return `wrong refusal: ${e.message}`;
    if (!/not-yet-navigated [1-9]/.test(e.message)) return `refusal does not say why: ${e.message}`;
    return null;
  }
  return 'attached to a page that was never navigated';
});

check('a target whose context does not answer is not attached', async () => {
  // A url that looks real and a page that answers nothing: the same trap, one step further in.
  stub({
    targets: [{ type: 'page', url: 'http://tauri.localhost/', webSocketDebuggerUrl: 'ws://x/2' }],
    replies: ['error', 'error', 'error', 'error'],
  });
  try {
    await attachAppPage(2, { timeoutMs: 900 });
  } catch (e) {
    if (!/never reported a live app page/.test(e.message)) return `wrong refusal: ${e.message}`;
    return null;
  }
  return 'attached to a page with no execution context';
});

check('the first live page is attached, and its url is reported', async () => {
  const s = stub({
    targets: [
      { type: 'page', url: 'about:blank', webSocketDebuggerUrl: 'ws://x/3a' },
      { type: 'page', url: 'http://tauri.localhost/', webSocketDebuggerUrl: 'ws://x/3b' },
    ],
    replies: [ALIVE, 'Flow'],
  });
  const page = await attachAppPage(3, { timeoutMs: 4000 });
  const problems = [];
  if (page.url !== 'http://tauri.localhost/') problems.push(`attached to ${page.url}`);
  if (page.title !== 'Flow') problems.push(`title read ${JSON.stringify(page.title)}`);
  if (s.evals() < 2) problems.push(`asked the page ${s.evals()} time(s), too few to know it was alive`);
  page.close();
  return problems.length ? problems.join('; ') : null;
});

check('a context destroyed under ev is retried, and the answer still arrives', async () => {
  stub({
    targets: [{ type: 'page', url: 'http://tauri.localhost/', webSocketDebuggerUrl: 'ws://x/4' }],
    replies: [ALIVE, 'error', { ready: 'complete', href: 'http://tauri.localhost/' }, 'after the reload'],
  });
  const page = await attachAppPage(4, { timeoutMs: 4000 });
  const got = await page.ev('document.title');
  page.close();
  return got === 'after the reload' ? null : `ev gave up on a reload and returned ${JSON.stringify(got)}`;
});

check('a page error is failed, not retried into silence', async () => {
  const s = stub({
    targets: [{ type: 'page', url: 'http://tauri.localhost/', webSocketDebuggerUrl: 'ws://x/5' }],
    // The attach answer, then an error that is not a lost context: the app's page is broken, and a
    // retry loop would turn that into a slow pass.
    replies: [ALIVE, { err: 'Runtime evaluation has an exception' }],
  });
  const page = await attachAppPage(5, { timeoutMs: 4000 });
  const before = s.evals();
  let threw = '';
  try {
    threw = `returned ${JSON.stringify(await page.ev('nope'))}`;
  } catch (e) {
    threw = `threw: ${e.message}`;
  }
  const after = s.evals();
  page.close();
  if (!threw.startsWith('threw:')) return `a page error came back as a result: ${threw}`;
  if (after !== before + 1) return `asked the page ${after - before} times for one error — it retried`;
  return null;
});

async function main() {
  let failed = 0;
  for (const c of cases) {
    let problem = null;
    try {
      problem = await c.fn();
    } catch (e) {
      problem = `the case itself threw: ${e && e.message ? e.message : e}`;
    }
    if (problem) {
      failed += 1;
      console.log(`FAIL ${c.name}: ${problem}`);
    } else {
      console.log(`ok   ${c.name}`);
    }
  }
  console.log(`${cases.length - failed}/${cases.length} attach cases OK`);
  return failed ? 1 : 0;
}

main()
  .then((code) => process.exit(code))
  .catch((e) => {
    console.error(`check failed: ${e && e.stack ? e.stack : e}`);
    process.exit(3);
  });
