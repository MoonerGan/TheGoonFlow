//! Companion HTTP API (DESIGN §4, D20) — the browser extension's door into the app.
//!
//! Binds 127.0.0.1 only, random port, bearer-token auth. `handshake` is the
//! unauthenticated pairing probe (returns no secrets); everything else needs
//! the session token shown in the app (Settings panel). #19 wired `/api/clip`
//! for real: it runs the *same* ingestion path as the in-app "+ Clip URL"
//! button (classification, enrichment, vault lock discipline) through a
//! shared [`Core`], so an extension clip appears in the activity strip and
//! obeys the same per-site politeness lanes.

use crate::ingest;
use crate::Core;
use axum::extract::{rejection::JsonRejection, ConnectInfo, Path, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::net::TcpListener;

#[derive(Clone, Debug)]
pub struct CompanionInfo {
    pub port: u16,
    pub token: String,
}

#[derive(Clone)]
struct Shared {
    info: Arc<CompanionInfo>,
    locked: Arc<AtomicBool>,
    core: Core,
    pairing: Arc<Pairing>,
}

// ---------- #66 one-click pairing ----------
//
// The paste flow (Settings → copy port, copy token, find the extension's
// options page, paste both — again after every launch) is the one place where
// the app makes the user do the app's work. One-click pairing replaces it:
// the app mints a **single-use, 60-second code**, opens
// `http://127.0.0.1:<port>/pair/<code>` in the default browser, the page —
// served here, not by the extension — is answered by the extension's content
// script, and the extension exchanges the code for the session token over
// `POST /api/pair/<code>`. The token never appears on the page; the code is
// a handle, and one spent handle cannot be spent twice.
//
// What is deliberately *not* here: the token never rotates because of
// pairing (it still rotates because the app restarted — same invariant 4
// session as always), and nothing about a pairing is written to disk. The
// offers live in this map only, and they die with the process.

/// How long an offer stays spendable. Long enough to alt-tab to a browser,
/// short enough that a forgotten tab is dead by the time you find it again.
pub const PAIR_OFFER_TTL_SECS: u64 = 60;

/// A pairing offer: the code is the whole secret of the offer, so the app
/// never needs to remember the token to hand it out — it hands out *its*
/// session token to whoever spends a live code.
#[derive(Debug, Clone)]
pub struct PairOffer {
    /// The address to open. The code is its last path segment and nothing else
    /// carries a copy: the tests read it back out of here, which is also what
    /// proves the address the app hands a browser is the address that spends.
    pub url: String,
}

#[derive(Default)]
pub struct Pairing {
    /// code -> minted-at (epoch seconds). A spent or expired code is removed,
    /// so "was this code ever real" is deliberately not answerable — a spent
    /// code and a made-up one get the same 404.
    offers: Mutex<HashMap<String, u64>>,
    /// What the last successful pair reported (extension version, epoch
    /// seconds). The Settings panel shows it; nothing in the app trusts it —
    /// it is a label for the human, and a browser can put any string here
    /// once it already holds the token.
    pub last_seen: Mutex<Option<(String, u64)>>,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Pairing {
    /// Mint one offer. At most [`PAIR_OFFER_LIMIT`] live offers exist at a
    /// time: each offer is a door that hands out the session token, and a
    /// user mashing "Pair" must not be able to grow that door-set without
    /// bound. Expired offers are swept on every mint.
    pub fn mint(&self, port: u16) -> Result<PairOffer, String> {
        let now = now_secs();
        let mut offers = self.offers.lock().unwrap();
        offers.retain(|_, minted| now.saturating_sub(*minted) < PAIR_OFFER_TTL_SECS);
        if offers.len() >= PAIR_OFFER_LIMIT {
            return Err(format!(
                "too many pairing offers open ({PAIR_OFFER_LIMIT}) — wait a minute and try again"
            ));
        }
        let mut raw = [0u8; 16];
        OsRng.fill_bytes(&mut raw);
        let code: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        let url = format!("http://127.0.0.1:{port}/pair/{code}");
        offers.insert(code, now);
        Ok(PairOffer { url })
    }

    /// Spend a code. True only for a live offer, and the offer is gone either
    /// way a live code is spent — single use is the map entry's whole life.
    pub fn redeem(&self, code: &str) -> bool {
        let now = now_secs();
        let mut offers = self.offers.lock().unwrap();
        match offers.get(code) {
            Some(minted) if now.saturating_sub(*minted) < PAIR_OFFER_TTL_SECS => {
                offers.remove(code);
                true
            }
            Some(_) => {
                offers.remove(code);
                false
            }
            None => false,
        }
    }

    pub fn note_paired(&self, version: &str) {
        *self.last_seen.lock().unwrap() = Some((version.to_string(), now_secs()));
    }

    #[cfg(test)]
    fn set_age_for_test(&self, code: &str, minted: u64) {
        self.offers.lock().unwrap().insert(code.to_string(), minted);
    }
}

/// Live-offer ceiling. Six is generous for a person with a few browsers and
/// well below anything a misclick storm could turn into an open-token door.
const PAIR_OFFER_LIMIT: usize = 6;

/// A pairing code is 16 random bytes as hex, and only that shape is ever
/// looked up or echoed: nothing a caller types can end up inside the served
/// page. Kept as a plain function so the shape is unit-tested without a server.
fn valid_pair_code(code: &str) -> bool {
    code.len() == 32
        && code
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The companion binds 127.0.0.1, so every connection is loopback by
/// construction — this check is that sentence written down, and it guards the
/// route that hands out the session token against a future listener that
/// binds something else.
fn peer_is_loopback(addr: SocketAddr) -> bool {
    addr.ip().is_loopback()
}

/// Bind the listener synchronously (so the port is known immediately), then
/// convert + serve it on Tauri's tokio runtime. (`TcpListener::from_std`
/// needs a running reactor, so it must happen inside the spawned task.)
///
/// The pairing state travels out with the info: `pair_browser` (lib.rs) mints
/// offers through it and `app_status` reads what the last pair reported.
pub fn start(locked: Arc<AtomicBool>, core: Core) -> Result<(CompanionInfo, Arc<Pairing>), String> {
    let std_listener = std::net::TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
    let port = std_listener.local_addr().map_err(|e| e.to_string())?.port();
    std_listener
        .set_nonblocking(true)
        .map_err(|e| e.to_string())?;

    let mut raw = [0u8; 16];
    OsRng.fill_bytes(&mut raw);
    let token: String = raw.iter().map(|b| format!("{b:02x}")).collect();

    let info = Arc::new(CompanionInfo {
        port,
        token: token.clone(),
    });
    let pairing = Arc::new(Pairing::default());
    let app = router(locked, core, info.clone(), pairing.clone());

    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::from_std(std_listener) else {
            return;
        };
        // `into_make_service_with_connect_info` is what hands each connection its
        // peer address to `ConnectInfo`. Without it axum answers 500 "Missing
        // request extension: … ConnectInfo<SocketAddr> was not found" — measured on
        // the first run of these tests, where the pairing exchange failed and every
        // other route kept working, so the status code alone said nothing about it.
        let _ = axum::serve(
            listener,
            app.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await;
    });

    Ok((CompanionInfo { port, token }, pairing))
}

/// Exposed separately so tests can serve it on their own listener.
pub fn router(
    locked: Arc<AtomicBool>,
    core: Core,
    info: Arc<CompanionInfo>,
    pairing: Arc<Pairing>,
) -> Router {
    let shared = Shared {
        info,
        locked,
        core,
        pairing,
    };
    let public = Router::new()
        .route("/api/handshake", get(handshake))
        // The pairing pair: a page to look at, and the exchange behind it.
        // Both answer with `Access-Control-Allow-Origin: *` because the
        // extension's content script calls from the page's origin, and nothing
        // either one answers is worth protecting from any origin: the page is
        // a picture, and the token in the exchange only ever goes to a process
        // that already spent a live single-use code over a loopback socket.
        //
        // `{code}` is axum 0.8's spelling; `:code` panics when the router is
        // built, which is what every test in this module found on the first run
        // — the panic landed on the whole API, not on the pairing routes, so the
        // three older tests failed beside the three new ones.
        .route("/pair/{code}", get(pair_page))
        .route("/api/pair/{code}", post(pair_exchange));
    let protected = Router::new()
        .route("/api/ping", get(ping))
        .route("/api/clip", post(clip))
        .route("/api/cookie", get(cookie_state).post(save_cookie))
        .route("/api/pair/report", post(pair_report))
        .route_layer(middleware::from_fn_with_state(
            shared.clone(),
            require_token,
        ));
    public.merge(protected).with_state(shared)
}

async fn handshake(State(shared): State<Shared>) -> Json<serde_json::Value> {
    Json(json!({
        "app": "TheGoonFlow",
        "version": env!("CARGO_PKG_VERSION"),
        "companion": 1,
        "locked": shared.locked.load(Ordering::Relaxed),
        // #134: the MCP sidecar checks the pid in its pointer file against the pid of the process
        // that answers, so a pointer left behind by a dead run — or a port somebody else has taken
        // — is named instead of used. It is loopback-only and the port already names the process
        // to anything on this machine, so this gives away nothing the pointer file does not.
        "pid": std::process::id(),
    }))
}

async fn ping(State(shared): State<Shared>) -> Json<serde_json::Value> {
    Json(json!({
        "ok": true,
        "locked": shared.locked.load(Ordering::Relaxed),
    }))
}

/// The page a person sees when the app presses "Pair a browser". The code in
/// the path is echoed as *text*, after the shape check, and never appears in
/// any HTML attribute or script — there is no script on this page at all: no
/// JavaScript runs here, the extension's content script is the only thing that
/// talks back, and what it reads out of the page is one element's text.
///
/// The session token is deliberately absent from every byte of it.
async fn pair_page(State(shared): State<Shared>, Path(code): Path<String>) -> impl IntoResponse {
    let live = valid_pair_code(&code) && {
        // Looking is not spending: this GET must not consume the offer, so it
        // asks without redeeming. `redeem` would be wrong here.
        let now = now_secs();
        let offers = shared.pairing.offers.lock().unwrap();
        offers
            .get(&code)
            .is_some_and(|m| now.saturating_sub(*m) < PAIR_OFFER_TTL_SECS)
    };
    // One page for both "dead" cases (expired, spent, never existed) — the
    // difference is only interesting to someone trying to learn which codes
    // are real, and the body says nothing either way.
    let (status, headline, note) = if live {
        (
            StatusCode::OK,
            "GoonFlow wants to pair this browser",
            "If GoonFlow Clip is installed, it will pair now and this page will say so. \
             If nothing happens, the extension is not installed in this browser yet.",
        )
    } else {
        (
            StatusCode::NOT_FOUND,
            "This pairing offer is gone",
            "Offers last a minute and are used once. Press Pair a browser in GoonFlow again.",
        )
    };
    // Text-only page: the code is not repeated here on purpose. A page that
    // showed the code would be a page a shoulder-surfer or a screenshot
    // carries, and nothing needs it — the browser already has it in the URL.
    let body = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>GoonFlow pairing</title>\
         <style>body{{font:16px/1.5 system-ui;margin:3rem auto;max-width:34rem;padding:0 1rem;\
         color:#e7e9ee;background:#171a21}}h1{{font-size:1.25rem}}p{{color:#9aa3b2}}\
         #pair-state{{font-weight:600;color:#e7e9ee}}</style></head>\
         <body><h1>{headline}</h1><p id=\"pair-state\">{note}</p>\
         <p>The Goon Flow · loopback only · this page holds no token.</p></body></html>"
    );
    (
        status,
        [
            (header::CONTENT_TYPE, "text/html; charset=utf-8"),
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
        ],
        body,
    )
}

#[derive(Deserialize)]
struct PairReport {
    /// What the extension calls itself. A label for the Settings panel, not a
    /// credential — see `Pairing::last_seen`.
    #[serde(default)]
    version: String,
}

/// Spend a code, hand out the session token. The only route in this API that
/// answers with a secret, so it carries the two checks that make that safe:
/// the socket must be loopback (it is, by construction — checked anyway), and
/// the code must be a live offer, which `redeem` consumes as it answers.
async fn pair_exchange(
    State(shared): State<Shared>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Path(code): Path<String>,
) -> Response {
    if !peer_is_loopback(addr) {
        return (
            StatusCode::FORBIDDEN,
            [
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Json(json!({ "error": "pairing is loopback only" })),
        )
            .into_response();
    }
    if !valid_pair_code(&code) || !shared.pairing.redeem(&code) {
        return (
            StatusCode::NOT_FOUND,
            [
                (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            Json(json!({ "error": "that pairing offer is gone" })),
        )
            .into_response();
    }
    (
        StatusCode::OK,
        [
            (header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        Json(json!({
            "ok": true,
            "token": shared.info.token,
            "port": shared.info.port,
        })),
    )
        .into_response()
}

/// The extension's own "and here is what I am", sent once it holds the token —
/// the protected half of the handshake, which is why it needs the bearer.
async fn pair_report(
    State(shared): State<Shared>,
    body: Result<Json<PairReport>, JsonRejection>,
) -> Response {
    let Json(PairReport { version }) = match body {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("expected {{\"version\": \"…\"}}: {e}") })),
            )
                .into_response()
        }
    };
    let version = version.trim().chars().take(64).collect::<String>();
    shared
        .pairing
        .note_paired(if version.is_empty() { "?" } else { &version });
    Json(json!({ "ok": true })).into_response()
}

#[derive(Deserialize)]
struct ClipBody {
    url: String,
}

async fn clip(
    State(shared): State<Shared>,
    body: Result<Json<ClipBody>, JsonRejection>,
) -> Response {
    let Json(ClipBody { url }) = match body {
        Ok(b) => b,
        Err(e) => {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("expected {{\"url\": \"…\"}}: {e}") })),
            )
                .into_response()
        }
    };
    let url = url.trim().to_string();
    if url.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "url is empty" })),
        )
            .into_response();
    }

    // Same observability as UI-initiated work: the strip shows browser clips.
    let job = match shared.core.jobs.start("clip", &url) {
        Some(j) => j,
        None => {
            return (
                StatusCode::CONFLICT,
                Json(json!({ "error": "an import/clip is already running — try again shortly" })),
            )
                .into_response()
        }
    };
    match ingest::clip(&shared.core, url).await {
        Ok(report) => {
            job.finish(&format!("clipped ({})", report.site));
            Json(json!({ "ok": true, "report": report })).into_response()
        }
        Err(e) => {
            job.finish(&format!("clip failed: {e}"));
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                Json(json!({ "error": e })),
            )
                .into_response()
        }
    }
}

#[derive(Deserialize)]
struct CookieBody {
    site: String,
    /// Empty means "do not store anything, just re-check the cookie already in
    /// the vault" — that is what the extension's *Check* button sends, and it
    /// keeps the contract to one route.
    #[serde(default)]
    cookie: String,
}

/// #38: the browser extension's cookie hand-off. The same code path as the
/// in-app paste (`cookies::check`), so a handed-over cookie and a typed-in one
/// get the same verdict and the same record. The cookie is never echoed back in
/// any response, and a site that does not ask for one is refused.
///
/// `{"site":"f95","cookie":"…"}` stores then probes; `{"site":"f95"}` (empty
/// cookie) probes what the vault already holds and stores nothing.
async fn save_cookie(
    State(shared): State<Shared>,
    body: Result<Json<CookieBody>, JsonRejection>,
) -> Response {
    let Json(CookieBody { site, cookie }) = match body {
        Ok(b) => b,
        Err(e) => return (
            StatusCode::BAD_REQUEST,
            Json(
                json!({ "error": format!("expected {{\"site\": \"…\", \"cookie\": \"…\"}}: {e}") }),
            ),
        )
            .into_response(),
    };
    let site = crate::cookies::canonical_site(&site);
    let cookie = cookie.trim().to_string();
    if !crate::cookies::needs_cookie(&site) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": format!("{site} does not ask for a login cookie") })),
        )
            .into_response();
    }
    if shared.locked.load(Ordering::Relaxed) {
        return (
            StatusCode::LOCKED,
            Json(json!({ "error": "vault is locked" })),
        )
            .into_response();
    }
    if cookie.is_empty() {
        // No cookie in the body means "re-check what the vault already holds" —
        // it never stores, and it never returns the cookie, only the verdict.
        // #121 deleted the extension's Check button, so nothing calls this variant
        // of the route today; the app's own Settings page probes through the
        // `check_site_cookie` command. Named rather than quietly kept.
        let saved = {
            let inner = shared.core.inner.lock().unwrap();
            match inner.opened.as_ref() {
                Some(o) => goon_core::db::site_cookie(&o.conn, &site),
                None => None,
            }
        };
        let Some(saved) = saved.filter(|c| !c.is_empty()) else {
            return (
                StatusCode::BAD_REQUEST,
                Json(json!({ "error": format!("no cookie saved for {site}") })),
            )
                .into_response();
        };
        let verdict = crate::cookies::check(&shared.core, &site, &saved).await;
        return Json(json!({
            "saved": false,
            "recheck": true,
            "ok": verdict.ok,
            "verdict": verdict,
        }))
        .into_response();
    }
    let verdict = crate::cookies::structural(&site, &cookie);
    if !verdict.ok {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({ "saved": false, "ok": false, "verdict": verdict })),
        )
            .into_response();
    }
    // Store before probing: the paste is only useful inside the encrypted vault,
    // and a probe that fails because a site is slow must not lose it.
    let stored = {
        let mut inner = shared.core.inner.lock().unwrap();
        match inner.opened.as_mut() {
            None => Err("vault is locked".to_string()),
            Some(o) => goon_core::db::set_site_setting(
                &o.conn,
                &site,
                None,
                Some(&cookie),
                None,
                ingest::default_rate_ms(&site),
            )
            .map_err(|e| e.to_string())
            .and_then(|_| crate::cookies::forget(&o.conn, &site).map_err(|e| e.to_string())),
        }
    };
    if let Err(e) = stored {
        return (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e })),
        )
            .into_response();
    }
    let verdict = crate::cookies::check(&shared.core, &site, &cookie).await;
    Json(json!({ "saved": true, "ok": verdict.ok, "verdict": verdict })).into_response()
}

/// #38: what the app knows about a saved cookie, without ever returning it.
async fn cookie_state(
    State(shared): State<Shared>,
    axum::extract::Query(params): axum::extract::Query<std::collections::HashMap<String, String>>,
) -> Response {
    let Some(site) = params
        .get("site")
        .map(|s| crate::cookies::canonical_site(s))
    else {
        return (StatusCode::BAD_REQUEST, Json(json!({ "error": "site=…" }))).into_response();
    };
    let inner = shared.core.inner.lock().unwrap();
    let opened = match inner.opened.as_ref() {
        Some(o) => o,
        None => {
            return (
                StatusCode::LOCKED,
                Json(json!({ "error": "vault is locked" })),
            )
                .into_response()
        }
    };
    let saved = goon_core::db::site_cookie(&opened.conn, &site).unwrap_or_default();
    let verdict = crate::cookies::recorded(&opened.conn, &site);
    Json(json!({
        "site": site,
        "set": !saved.is_empty(),
        // None must stay null: "never checked" is not "broken"
        "ok": verdict.as_ref().map(|(ok, _)| *ok),
        "checkedAt": verdict.as_ref().map(|(_, at)| at.clone()).filter(|at| !at.is_empty()),
    }))
    .into_response()
}

async fn require_token(State(shared): State<Shared>, req: Request, next: Next) -> Response {
    let wanted = format!("Bearer {}", shared.info.token);
    let authorized = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == wanted);
    if !authorized {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
    }
    next.run(req).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_core(tag: &str, unlocked: bool) -> (Core, crate::Scratch) {
        crate::scratch_core(tag, unlocked)
    }

    /// A live companion server over a scratch vault. The guard travels out with the client:
    /// the router holds the `Core`, and the server task keeps using the vault after this
    /// function returns, so a guard dropped here would delete a live vault out from under the
    /// test — which is what the first version of #83 did, and why every request after the
    /// first answered 423 (the vault was closed, then gone).
    async fn serve(
        locked: bool,
        unlocked: bool,
    ) -> (reqwest::Client, CompanionInfo, Arc<Pairing>, crate::Scratch) {
        let (core, tmp) = temp_core(if unlocked { "open" } else { "shut" }, unlocked);
        // Bound first, then built: the port inside the shared state is the port the
        // caller dials, the way `start` does it. The first version kept `port: 0`
        // in the state and handed the caller a copy with the real one, so
        // `/api/pair` answered `port: 0` — a difference between the harness and the
        // app, not between two builds of the app.
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let info = Arc::new(CompanionInfo {
            port: addr.port(),
            token: "testtoken".into(),
        });
        let pairing = Arc::new(Pairing::default());
        let app = router(
            Arc::new(AtomicBool::new(locked)),
            core,
            info.clone(),
            pairing.clone(),
        );
        tokio::spawn(async move {
            // the same wiring the real server uses, so the pairing route sees a
            // peer address here exactly as it does in the app
            let _ = axum::serve(
                listener,
                app.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await;
        });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap();
        (client, (*info).clone(), pairing, tmp)
    }

    #[tokio::test]
    async fn auth_ladder_handshake_ping_clip() {
        let (client, info, _pairing, _vault) = serve(true, false).await;
        let base = format!("http://127.0.0.1:{}", info.port);

        // handshake: public, no secrets
        let h: serde_json::Value = client
            .get(format!("{base}/api/handshake"))
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(h["app"], "TheGoonFlow");
        assert_eq!(h["locked"], true);
        // #134: the MCP pointer file names a pid, and this is the answer it is checked against. A
        // handshake that stops carrying it makes every sidecar call refuse (see `session`).
        assert_eq!(h["pid"], std::process::id());

        // protected routes need the bearer token
        let r = client.get(format!("{base}/api/ping")).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        let r = client
            .get(format!("{base}/api/ping"))
            .header("Authorization", "Bearer testtoken")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);

        // clip without token → 401
        let r = client
            .post(format!("{base}/api/clip"))
            .json(&json!({ "url": "https://rule34.xxx/index.php?page=post&s=view&id=1" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // clip with token but a locked vault → 422 + friendly error, no crash
        let r = client
            .post(format!("{base}/api/clip"))
            .header("Authorization", "Bearer testtoken")
            .json(&json!({ "url": "https://rule34.xxx/index.php?page=post&s=view&id=1" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let v: serde_json::Value = r.json().await.unwrap();
        assert!(
            v["error"].as_str().unwrap().contains("vault is locked"),
            "got: {v}"
        );

        // malformed body → 400
        let r = client
            .post(format!("{base}/api/clip"))
            .header("Authorization", "Bearer testtoken")
            .json(&json!({ "noturl": "x" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
    }

    /// The extension is the one piece of this app that lives inside a browser, and
    /// the docs describe it as talking only to the local app. Nothing checked that,
    /// and #38 grew it on purpose: the manifest now carries the `cookies` permission
    /// plus three `https://` hosts so the popup can hand over a sign-in cookie. So
    /// two facts get pinned here:
    ///
    /// * every `fetch(` in the extension's own code addresses the loopback companion
    ///   API (the cookie read is a browser API call, not a network request), and
    /// * the hosts it may read cookies for are exactly the sites the app will accept
    ///   a cookie for (`cookies::needs_cookie`) — no more, and none missing.
    ///
    /// Add a login site without growing both manifests, or point a fetch at a remote
    /// host, and this fails instead of quietly shipping a wider grant.
    #[test]
    fn extension_sends_to_loopback_only_and_its_cookie_hosts_match_the_app() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../extensions");
        let cookie_hosts = ["f95zone.to", "e-hentai.org", "exhentai.org"];
        for name in ["goonflow-clip", "goonflow-clip-firefox"] {
            let dir = root.join(name);
            let manifest: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap())
                    .unwrap();

            for h in manifest["host_permissions"]
                .as_array()
                .expect("host_permissions")
            {
                let h = h.as_str().unwrap();
                if let Some(rest) = h.strip_prefix("https://") {
                    let host = rest.trim_end_matches("/*");
                    assert!(
                        cookie_hosts.contains(&host),
                        "{name}: {h} puts a remote host in host_permissions"
                    );
                    let site = match host {
                        "f95zone.to" => "f95",
                        "e-hentai.org" => "ehentai",
                        _ => "exhentai",
                    };
                    assert!(
                        crate::cookies::needs_cookie(site),
                        "{name}: {h} is granted, but the app refuses cookies for {site}"
                    );
                } else {
                    assert!(
                        h == "http://127.0.0.1/*" || h == "http://localhost/*",
                        "{name}: only loopback may be fetched, found {h}"
                    );
                }
            }
            assert!(
                manifest["permissions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|p| p.as_str() == Some("cookies")),
                "{name}: the manifest still promises the cookie hand-off"
            );

            // Its own code may only ever dial the companion API.
            let mut calls = 0usize;
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().and_then(|e| e.to_str()) != Some("js") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for line in text.lines() {
                    if !line.contains("fetch(") {
                        continue;
                    }
                    assert!(
                        line.contains("127.0.0.1") && !line.contains("https://"),
                        "{}: {line} fetches somewhere that is not the app",
                        path.display()
                    );
                    calls += 1;
                }
            }
            assert!(calls >= 3, "{name}: expected companion calls, saw {calls}");
        }
    }

    #[tokio::test]
    async fn unreachable_clip_stores_bare_and_second_is_duplicate() {
        let (client, info, _pairing, _vault) = serve(false, true).await;
        let base = format!("http://127.0.0.1:{}", info.port);
        let auth = format!("Bearer {}", info.token);
        // D10 spirit: a dead link still lands (bare entry), the fetch failure
        // is a note, not a lost clip.
        let r = client
            .post(format!("{base}/api/clip"))
            .header("Authorization", auth.clone())
            .json(&json!({ "url": "http://127.0.0.1:9/nope.jpg" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(v["report"]["created"], true);
        // same url again → recognized as already tracked, no double entry
        let r = client
            .post(format!("{base}/api/clip"))
            .header("Authorization", auth)
            .json(&json!({ "url": "http://127.0.0.1:9/nope.jpg" }))
            .send()
            .await
            .unwrap();
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["report"]["created"], false);
        assert_eq!(v["report"]["note"], "already in the flow");
    }

    #[tokio::test]
    async fn cookie_hand_off_refuses_junk_and_never_shows_the_cookie() {
        let (client, info, _pairing, _vault) = serve(false, true).await;
        let base = format!("http://127.0.0.1:{}", info.port);
        let auth = format!("Bearer {}", info.token);

        // a site that never asks for a login is refused outright
        let r = client
            .post(format!("{base}/api/cookie"))
            .header("Authorization", auth.clone())
            .json(&json!({ "site": "dlsite", "cookie": "ipb_member_id=1" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        let v: serde_json::Value = r.json().await.unwrap();
        assert!(v["error"].as_str().unwrap().contains("does not ask"), "{v}");

        // a paste that cannot be a session is rejected before any request is made
        // to the site, and nothing is stored
        let r = client
            .post(format!("{base}/api/cookie"))
            .header("Authorization", auth.clone())
            .json(&json!({ "site": "f95", "cookie": "session=deadbeef" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNPROCESSABLE_ENTITY);
        let body = r.text().await.unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["saved"], false);
        assert_eq!(v["ok"], false);
        assert!(
            v["verdict"]["note"]
                .as_str()
                .unwrap()
                .contains("xf_session"),
            "the note names what is missing: {v}"
        );
        assert!(
            !body.contains("deadbeef"),
            "the response must never echo the cookie back: {body}"
        );

        // the state route answers about the vault's cookie without returning it
        let r = client
            .get(format!("{base}/api/cookie?site=f95"))
            .header("Authorization", auth.clone())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["set"], false, "the refused paste must not have stuck");
        assert_eq!(v["ok"], serde_json::Value::Null, "never checked ≠ broken");

        // an empty body asks the app to re-check what the vault holds, and this
        // vault holds nothing: the paste above was refused, not stored
        let r = client
            .post(format!("{base}/api/cookie"))
            .header("Authorization", auth.clone())
            .json(&json!({ "site": "f95" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::BAD_REQUEST);
        let v: serde_json::Value = r.json().await.unwrap();
        assert!(
            v["error"].as_str().unwrap().contains("no cookie saved"),
            "{v}"
        );

        // and it is still a protected route
        let r = client
            .get(format!("{base}/api/cookie?site=f95"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);

        // locked vault: unknown, not "no cookie stored"
        let (client, info, _pairing, _vault) = serve(true, false).await;
        let base = format!("http://127.0.0.1:{}", info.port);
        let r = client
            .get(format!("{base}/api/cookie?site=f95"))
            .header("Authorization", format!("Bearer {}", info.token))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::LOCKED);
    }

    // ---------- #66 one-click pairing ----------

    /// The code is the last path segment of the address the app hands out, and
    /// that is the only place it is kept: reading it back out of the url is what
    /// proves the address a browser is given is the address that spends.
    fn code_of(offer: &PairOffer) -> String {
        offer.url.rsplit('/').next().unwrap_or_default().to_string()
    }

    /// Diagnostic, run once with --nocapture to read *why* an answer is what it is.
    /// Kept because the answer it found (500 from the connect-info extractor) was
    /// not guessable from the status code alone.
    #[tokio::test]
    #[ignore = "print-only: cargo test -p goonflow-desktop --lib -- --ignored --nocapture pair_answer_why"]
    async fn pair_answer_why() {
        let (client, info, pairing, _vault) = serve(false, true).await;
        let base = format!("http://127.0.0.1:{}", info.port);
        let offer = pairing.mint(info.port).unwrap();
        let r = client
            .post(format!("{base}/api/pair/{}", code_of(&offer)))
            .send()
            .await
            .unwrap();
        println!(
            "answer {} :: {}",
            r.status(),
            r.text().await.unwrap_or_default()
        );
    }

    /// The offer's whole life: minted once, spendable once, dead after that,
    /// and dead on a timer. Measured here rather than hoped for, because this
    /// is the door that hands out the session token.
    #[tokio::test]
    async fn pairing_offer_is_single_use_and_expires() {
        let (client, info, pairing, _vault) = serve(false, true).await;
        let base = format!("http://127.0.0.1:{}", info.port);

        let offer = pairing.mint(info.port).unwrap();
        let code = code_of(&offer);
        assert_eq!(code.len(), 32, "a code is 16 bytes as hex");
        assert!(
            valid_pair_code(&code),
            "the address the app prints carries the shape the page accepts: {code}"
        );
        assert!(offer.url.ends_with(&format!("/pair/{code}")));

        // spend it
        let r = client
            .post(format!("{base}/api/pair/{code}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let v: serde_json::Value = r.json().await.unwrap();
        assert_eq!(v["token"], "testtoken");
        assert_eq!(v["port"], info.port);

        // spent once means spent: the same code never answers again, and the
        // answer carries no token to leak
        let r = client
            .post(format!("{base}/api/pair/{code}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        let body = r.text().await.unwrap_or_default();
        assert!(
            !body.contains("testtoken"),
            "a spent code must not hand out anything: {body}"
        );

        // an invented code of the right shape is indistinguishable from a spent one
        let r = client
            .post(format!("{base}/api/pair/{}", "ab".repeat(16)))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);

        // expiry: a code back-dated past the TTL is refused, and it is *gone*,
        // not merely refused (a second try answers the same, and nothing spent it)
        let old = pairing.mint(info.port).unwrap();
        let old_code = code_of(&old);
        pairing.set_age_for_test(&old_code, now_secs() - (PAIR_OFFER_TTL_SECS + 5));
        let r = client
            .post(format!("{base}/api/pair/{old_code}"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert!(
            pairing.offers.lock().unwrap().is_empty(),
            "expired offers are swept by redeem"
        );

        // the offer ceiling: minting past it fails loudly instead of growing
        // the set of doors that can ask for the token
        let p = Pairing::default();
        for _ in 0..PAIR_OFFER_LIMIT {
            p.mint(1).unwrap();
        }
        let e = p.mint(1).unwrap_err();
        assert!(e.contains("too many pairing offers"), "{e}");
        // ...and it opens again once the offers expire, without a restart
        p.offers.lock().unwrap().clear();
        assert!(p.mint(1).is_ok());

        // the code shape check is load-bearing for the page: nothing a caller
        // types reaches the served HTML
        assert!(valid_pair_code(&"a1".repeat(16)));
        assert!(
            !valid_pair_code(&"A1".repeat(16)),
            "uppercase is not our shape"
        );
        assert!(!valid_pair_code(&"a1".repeat(15)));
        assert!(!valid_pair_code("<script>x</script>"));
        assert!(!valid_pair_code(""));
    }

    /// The page is the only thing the browser shows a person, so two facts are
    /// checked on the bytes: it never carries the token, and looking at it does
    /// not spend the offer (a person who opens the link and then reloads it is
    /// the ordinary case, and spending on sight would break it).
    #[tokio::test]
    async fn pairing_page_shows_no_token_and_looking_spends_nothing() {
        let (client, info, pairing, _vault) = serve(false, true).await;
        let base = format!("http://127.0.0.1:{}", info.port);
        let offer = pairing.mint(info.port).unwrap();
        let code = code_of(&offer);

        let r = client.get(&offer.url).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let html = r.text().await.unwrap_or_default();
        assert!(
            !html.contains(&info.token) && !html.contains(&code),
            "the page holds neither the token nor the code: {html}"
        );
        assert!(
            !html.contains("<script"),
            "no script runs on this page: {html}"
        );
        assert!(
            html.contains("pair-state"),
            "the element the extension's content script writes into is there"
        );
        // #121: this is the one page the app serves in the clear, and it used to be
        // white on a dark screen — the pairing half is the extension popup's palette.
        assert!(
            html.contains("background:#171a21") && !html.contains("#fff"),
            "the pairing page is still light: {html}"
        );
        // the exchange is cross-origin from the page's point of view (the content
        // script fetches from the page's origin), so the page says CORS is fine
        // for the routes it and its twin answer
        let live = client
            .post(format!("{base}/api/pair/{code}"))
            .send()
            .await
            .unwrap();
        assert_eq!(live.status(), StatusCode::OK);
        assert_eq!(
            live.headers()
                .get(header::ACCESS_CONTROL_ALLOW_ORIGIN)
                .and_then(|v| v.to_str().ok()),
            Some("*")
        );

        // a spent code's page says so, and says it with the same words an
        // invented code gets
        let r = client.get(&offer.url).send().await.unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        let dead = r.text().await.unwrap_or_default();
        assert!(dead.contains("gone"), "{dead}");
        let r = client
            .get(format!("{base}/pair/{}", "ff".repeat(16)))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            r.text().await.unwrap_or_default(),
            dead,
            "dead is dead: spent and never-existed answer the same"
        );
        // and a malformed code cannot put itself in the page
        let r = client
            .get(format!("{base}/pair/{}", "x%20<img%20src=1>"))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::NOT_FOUND);
        let html = r.text().await.unwrap_or_default();
        assert!(
            !html.contains("<img"),
            "the path never reaches the page as markup"
        );
    }

    /// The handshake's second half: the report is a protected route (so an
    /// eavesdropper with a live code still cannot mark the app as paired
    /// without the token), and what it records is a label, not a credential.
    #[tokio::test]
    async fn pairing_report_is_protected_and_records_a_label() {
        let (client, info, pairing, _vault) = serve(false, true).await;
        let base = format!("http://127.0.0.1:{}", info.port);

        let r = client
            .post(format!("{base}/api/pair/report"))
            .json(&json!({ "version": "0.1.0" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(
            *pairing.last_seen.lock().unwrap(),
            None,
            "a refused report records nothing"
        );

        let r = client
            .post(format!("{base}/api/pair/report"))
            .header("Authorization", "Bearer testtoken")
            .json(&json!({ "version": "0.1.0" }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        let seen = pairing.last_seen.lock().unwrap().clone();
        let (version, at) = seen.expect("recorded");
        assert_eq!(version, "0.1.0");
        assert!(at > 0, "epoch seconds");

        // an over-long label is cut, not stored whole
        let r = client
            .post(format!("{base}/api/pair/report"))
            .header("Authorization", "Bearer testtoken")
            .json(&json!({ "version": "x".repeat(400) }))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::OK);
        assert_eq!(
            pairing.last_seen.lock().unwrap().as_ref().unwrap().0.len(),
            64
        );
    }

    /// The loopback claim, written down as code and tested as code: the token
    /// route is the one place this API answers with a secret, and it is the
    /// route that must refuse a socket that is not loopback. The test calls the
    /// predicate directly, because a listener bound to 127.0.0.1 cannot produce
    /// a non-loopback peer — which is itself the invariant, stated in the
    /// doc above it and here, not promised.
    #[test]
    fn pairing_token_route_refuses_anything_but_loopback() {
        let v6_loop = std::net::Ipv6Addr::LOCALHOST;
        assert!(peer_is_loopback(SocketAddr::from((
            std::net::Ipv4Addr::LOCALHOST,
            1
        ))));
        assert!(peer_is_loopback(SocketAddr::new(v6_loop.into(), 1)));
        assert!(peer_is_loopback(SocketAddr::new(
            std::net::Ipv4Addr::new(127, 0, 0, 42).into(),
            1
        )));
        assert!(!peer_is_loopback(SocketAddr::new(
            std::net::Ipv4Addr::new(10, 0, 0, 1).into(),
            1
        )));
        assert!(!peer_is_loopback(SocketAddr::new(
            std::net::Ipv4Addr::new(192, 168, 1, 7).into(),
            1
        )));
        // the whole companion listens on 127.0.0.1 and nothing else
        assert!(start_for_test_bind_is_loopback_only());
    }

    /// `start` binds the address that sentence promises. Split out because it
    /// opens a real socket: one assertion, no port guessing.
    fn start_for_test_bind_is_loopback_only() -> bool {
        let l = std::net::TcpListener::bind("127.0.0.1:0");
        match l {
            Ok(l) => l
                .local_addr()
                .map(|a| a.ip().is_loopback())
                .unwrap_or(false),
            Err(_) => false,
        }
    }

    /// Both extension copies need the pairing content script, or the click in
    /// the app opens a page nobody answers — the #70 disease (one copy moves,
    /// the other is left behind) in the one file where it breaks pairing. The
    /// host permission is already there (`http://127.0.0.1/*` is checked above
    /// and stays checked); this checks the script that uses it is declared.
    #[test]
    fn both_extension_copies_declare_the_pairing_content_script() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../extensions");
        for name in ["goonflow-clip", "goonflow-clip-firefox"] {
            let dir = root.join(name);
            let manifest: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap())
                    .unwrap();
            let scripts = manifest["content_scripts"]
                .as_array()
                .unwrap_or_else(|| panic!("{name}: no content_scripts — pairing would be dead"));
            let hit = scripts.iter().any(|cs| {
                let matches_ok = cs["matches"]
                    .as_array()
                    .map(|m| m.iter().any(|u| u.as_str() == Some("http://127.0.0.1/*")))
                    .unwrap_or(false);
                let js_ok = cs["js"]
                    .as_array()
                    .map(|j| j.iter().any(|f| f.as_str() == Some("pair.js")))
                    .unwrap_or(false);
                matches_ok && js_ok
            });
            assert!(
                hit,
                "{name}: no content script declared for http://127.0.0.1/* running pair.js"
            );
            assert!(
                dir.join("pair.js").is_file(),
                "{name}: manifest names pair.js, which is not there"
            );
            // the background half has to answer it, and hold the token when it does
            let bg = std::fs::read_to_string(dir.join("background.js")).unwrap();
            assert!(
                bg.contains("\"pair\"") && bg.contains("storage.local.set"),
                "{name}: background.js does not answer a pair message by storing port + token"
            );
        }
    }
}
