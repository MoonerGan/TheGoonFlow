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
use axum::extract::{rejection::JsonRejection, Request, State};
use axum::http::{header, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rand::rngs::OsRng;
use rand::RngCore;
use serde::Deserialize;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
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
}

/// Bind the listener synchronously (so the port is known immediately), then
/// convert + serve it on Tauri's tokio runtime. (`TcpListener::from_std`
/// needs a running reactor, so it must happen inside the spawned task.)
pub fn start(locked: Arc<AtomicBool>, core: Core) -> Result<CompanionInfo, String> {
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
    let app = router(locked, core, info.clone());

    tauri::async_runtime::spawn(async move {
        let Ok(listener) = TcpListener::from_std(std_listener) else {
            return;
        };
        let _ = axum::serve(listener, app).await;
    });

    Ok(CompanionInfo { port, token })
}

/// Exposed separately so tests can serve it on their own listener.
pub fn router(locked: Arc<AtomicBool>, core: Core, info: Arc<CompanionInfo>) -> Router {
    let shared = Shared { info, locked, core };
    let public = Router::new().route("/api/handshake", get(handshake));
    let protected = Router::new()
        .route("/api/ping", get(ping))
        .route("/api/clip", post(clip))
        .route("/api/cookie", get(cookie_state).post(save_cookie))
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
    }))
}

async fn ping(State(shared): State<Shared>) -> Json<serde_json::Value> {
    Json(json!({
        "ok": true,
        "locked": shared.locked.load(Ordering::Relaxed),
    }))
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
        // the extension's Check button. It never stores, and it never returns
        // the cookie, only the verdict.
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
    ) -> (reqwest::Client, CompanionInfo, crate::Scratch) {
        let (core, tmp) = temp_core(if unlocked { "open" } else { "shut" }, unlocked);
        let info = Arc::new(CompanionInfo {
            port: 0, // tests don't dial by port; the caller holds the client
            token: "testtoken".into(),
        });
        let app = router(Arc::new(AtomicBool::new(locked)), core, info.clone());
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(10))
            .build()
            .unwrap();
        let mut info = (*info).clone();
        info.port = addr.port();
        (client, info, tmp)
    }

    #[tokio::test]
    async fn auth_ladder_handshake_ping_clip() {
        let (client, info, _vault) = serve(true, false).await;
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
        let (client, info, _vault) = serve(false, true).await;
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
        let (client, info, _vault) = serve(false, true).await;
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
        let (client, info, _vault) = serve(true, false).await;
        let base = format!("http://127.0.0.1:{}", info.port);
        let r = client
            .get(format!("{base}/api/cookie?site=f95"))
            .header("Authorization", format!("Bearer {}", info.token))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), StatusCode::LOCKED);
    }
}
