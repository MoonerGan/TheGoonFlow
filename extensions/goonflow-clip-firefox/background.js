// GoonFlow Clip — MV3 background worker (#19).
//
// One job: right-click → send a URL to the local GoonFlow companion API
// (http://127.0.0.1:<port>/api/clip, bearer token from the app's Settings
// panel). Every network call this extension makes goes to that loopback API
// — no analytics, no remote fetching, nothing behind your back. The manifest
// also names three https hosts (f95zone.to, e-hentai.org, exhentai.org) for one
// purpose: reading *this browser's* own sign-in cookie when you press
// "Send this page's sign-in cookie". It never sends anything to those hosts, and
// companion.rs::extension_sends_to_loopback_only_and_its_cookie_hosts_match_the_app
// fails the build if either half of that sentence stops being true.

const MENUS = [
  { id: "gf-clip-page", title: "Clip this page to GoonFlow", contexts: ["page", "editable"] },
  { id: "gf-clip-link", title: "Clip link to GoonFlow", contexts: ["link"] },
  { id: "gf-clip-image", title: "Clip image to GoonFlow", contexts: ["image"] },
  { id: "gf-clip-selection", title: "Clip selected URL to GoonFlow", contexts: ["selection"] },
];

chrome.runtime.onInstalled.addListener(() => {
  for (const m of MENUS) chrome.contextMenus.create(m);
});

// #66: one-click pairing. The app opened http://127.0.0.1:<port>/pair/<code> in
// this browser, pair.js read the code off that page and asked us to spend it.
// The call happens here rather than on the page because it comes from this
// extension's own origin — the only origin the companion API answers — and it is
// the same two calls in Chromium and Firefox.
//
// What we get back is the app's session token for this launch, and it goes
// exactly one place: chrome.storage.local, where the clip and cookie calls read
// it. It is never put on a page, never sent on again, and it dies with the app's
// next start like the rest of the session does.
chrome.runtime.onMessage.addListener((msg, _sender, sendResponse) => {
  if (!msg || msg.type !== "pair") return; // somebody else's message, nobody's business
  const port = Number(msg.port) || 0;
  const code = String(msg.code || "");
  if (!port || !/^[0-9a-f]{32}$/.test(code)) {
    sendResponse({ ok: false, note: "that is not a pairing offer" });
    return;
  }
  pairWith(port, code).then(sendResponse);
  return true; // the answer comes after the fetch settles
});

async function pairWith(port, code) {
  let res;
  try {
    res = await fetch(`http://127.0.0.1:${port}/api/pair/${code}`, { method: "POST" });
  } catch {
    return { ok: false, note: "nothing answered on that port - is the desktop app running?" };
  }
  const v = await res.json().catch(() => ({}));
  if (!res.ok || !v.ok || !v.token) {
    // 404 is the app's one answer for expired, spent and never-existed, and this
    // repeats its words rather than guessing which of the three it was.
    return { ok: false, note: v.error || `the app refused it (http ${res.status})` };
  }
  await chrome.storage.local.set({ port, token: v.token, pairedAt: Date.now() });
  // And tell the app what we are, with the token it just handed over: that is the
  // half of the handshake that shows the Settings panel a browser really paired,
  // and the only reason /api/pair/report is a protected route. Losing this call
  // loses the label, not the pairing.
  try {
    await fetch(`http://127.0.0.1:${port}/api/pair/report`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${v.token}` },
      body: JSON.stringify({ version: chrome.runtime.getManifest().version }),
    });
  } catch {
    /* already paired; nothing to undo */
  }
  return { ok: true };
}

async function settings() {
  const { port, token } = await chrome.storage.local.get(["port", "token"]);
  return { port: Number(port) || 0, token: token || "" };
}

function targetUrl(info, tab) {
  const sel = (info.selectionText || "").trim();
  return (
    info.srcUrl || // image context
    info.linkUrl || // link context
    (isUrl(sel) ? sel : "") || // selection that is itself a URL
    tab?.url || // page context
    ""
  );
}

function isUrl(s) {
  return /^https?:\/\//i.test(s) || /^file:\/\/\//i.test(s);
}

chrome.contextMenus.onClicked.addListener(async (info, tab) => {
  const url = targetUrl(info, tab);
  if (!url) return notify("GoonFlow", "Nothing clippable there.");
  const { port, token } = await settings();
  if (!port || !token) {
    chrome.runtime.openOptionsPage();
    return notify("GoonFlow", "Pair me first: press Pair a browser in GoonFlow.");
  }
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/clip`, {
      method: "POST",
      headers: { "content-type": "application/json", authorization: `Bearer ${token}` },
      body: JSON.stringify({ url }),
    });
    const v = await res.json().catch(() => ({}));
    if (res.ok && v.ok) {
      const r = v.report || {};
      notify(
        r.created ? "Clipped to GoonFlow" : "Already in your flow",
        `${r.site || "?"}${r.title ? ` — ${r.title}` : ""}`,
      );
    } else {
      notify("GoonFlow could not clip", v.error || `http ${res.status} — is the vault unlocked?`);
    }
  } catch (e) {
    notify("GoonFlow is not answering", "Start the desktop app, then press Pair a browser in GoonFlow (its port changes every start).");
  }
});

function notify(title, message) {
  chrome.notifications.create({
    type: "basic",
    iconUrl: "icon48.png",
    title,
    message,
  });
}
