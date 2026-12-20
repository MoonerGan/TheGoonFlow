// #66 one-click pairing — the half that runs on the page the app opened.
//
// The app served http://127.0.0.1:<port>/pair/<code> in the default browser and
// this script is the only thing on that page that answers: it reads the code out
// of the URL of its own page and asks the background worker to spend it. The
// worker is the one that talks to the app, because that call comes from the
// extension's own origin and not from a page.
//
// There is no token in sight of this file, and nothing here can put one on
// screen: what comes back from the exchange is stored by the worker and the page
// only ever gets a word about how it went.
//
// The same file is in both extension copies (Chromium and Firefox). Nothing here
// is Chromium-only: sendMessage is the same call in both, which is why pairing
// went this way instead of through `externally_connectable`.

(() => {
  const OFFER = /^\/pair\/([0-9a-f]{32})$/;
  const found = OFFER.exec(location.pathname);
  if (!found) return; // every other page on this port is somebody else's

  const code = found[1];
  const port = Number(location.port) || 0;
  const line = document.getElementById("pair-state");

  // The app's page holds one element this script is allowed to write to. If it
  // is not there, the page is not the app's page any more (a proxy, an
  // extension-less browser that saved it), so there is nothing to say to.
  if (!line) return;
  line.textContent = "Pairing…";

  chrome.runtime
    .sendMessage({ type: "pair", code, port })
    .then((reply) => {
      if (reply && reply.ok) {
        line.textContent = "Paired. You can close this tab and clip from GoonFlow Clip.";
        line.style.color = "#111";
      } else {
        line.textContent = `Not paired: ${(reply && reply.note) || "the extension did not answer"}`;
        line.style.color = "#a00";
      }
    })
    .catch(() => {
      // The usual reason: this browser has no GoonFlow Clip in it. The app's own
      // page already says that; this says which half was missing.
      line.textContent = "GoonFlow Clip is not installed in this browser, so nothing answered.";
      line.style.color = "#a00";
    });
})();
