//! Wi-Fi setup over the device's own hotspot.
//!
//! When the admin asks for it (from the Whisplay's screen app, or signed in on
//! the API), the root helper brings up a hotspot named `shoebill` whose password
//! is an eight-digit one-time code. The code is shown on the device's screen;
//! joining the hotspot is the proof that the person can see it, so the portal
//! page itself has no login.
//!
//! On the hotspot, `wifi.py` points every DNS answer at the device and adds a
//! small nftables rule that sends port-80 traffic arriving on `wlan0` straight
//! to this module's portal server on `10.99.99.1:8091`. Caddy is not involved,
//! so every captive-portal probe reaches the page whatever its `Host` header is.
//!
//! Everything that touches the radio goes through the root helper
//! (`deploy/wifi.py`). `Setup` keeps one explicit record of what is happening
//! (hotspot up, joining a network, or ended) so status and outcome answers come
//! from what the server actually did, never from the activity log.

use crate::app::App;
use axum::extract::State;
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::Duration;
use tokio::sync::oneshot;

pub const HOTSPOT_SSID: &str = "shoebill";
pub const HOTSPOT_IP: Ipv4Addr = Ipv4Addr::new(10, 99, 99, 1);
/// How long the setup hotspot stays up with nobody finishing it.
pub const IDLE_MINUTES: u64 = 10;
/// Where the portal page listens on the hotspot address; `wifi.py` redirects
/// the hotspot's port-80 traffic here.
pub const PORTAL_PORT: u16 = 8091;
const HELPER: &str = "/usr/local/bin/shoebill-wifi";

#[derive(Default)]
pub struct Setup {
    inner: Mutex<Inner>,
    /// One radio: never run two helper operations at the same time.
    radio: tokio::sync::Mutex<()>,
    /// Tells the page server (and its idle timer) to stop. The caller of
    /// `end` (or a successful `join`) owns the radio teardown itself.
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

#[derive(Default)]
struct Inner {
    session: Option<Session>,
    /// How the last session ended, so a phone that reaches the main app on the
    /// new Wi-Fi can still learn the result.
    last_end: Option<End>,
}

struct Session {
    code: String,
    /// True while the helper is trying to join a chosen network. The hotspot
    /// is down for the duration of this attempt.
    joining: bool,
    /// Why the last join attempt failed, when the hotspot is back up.
    error: Option<String>,
    /// When the person chose a network on the device before starting the
    /// hotspot, the portal is locked to it: the phone only enters that
    /// network's password and the server refuses any other SSID.
    target: Option<Target>,
}

#[derive(Clone)]
struct Target {
    ssid: String,
    protected: bool,
}

struct End {
    joined: bool,
}

impl Setup {
    pub fn new() -> Setup {
        Setup::default()
    }

    pub fn active(&self) -> bool {
        self.inner.lock().unwrap().session.is_some()
    }

    fn status_value(&self) -> Value {
        match self.inner.lock().unwrap().session.as_ref() {
            Some(s) => json!({
                "active": true,
                "code": s.code,
                "phase": if s.joining { "joining" } else { "hotspot" },
                "target_ssid": s.target.as_ref().map(|t| t.ssid.as_str()),
            }),
            None => json!({ "active": false, "code": Value::Null }),
        }
    }

    /// What `/api/setup/done` answers, on both the portal and the main server:
    /// - `joining`: a join is still running; keep waiting.
    /// - `hotspot`: hotspot is up and nobody has submitted a network; keep waiting.
    /// - `failed`: join failed and the hotspot is back with the same code (`retry`).
    /// - `joined`: device joined a network and left setup (`joined`).
    /// - `ended`: setup ended (timeout, cancel) without joining.
    fn done_value(&self) -> Value {
        let inner = self.inner.lock().unwrap();
        match inner.session.as_ref() {
            Some(s) if s.joining => json!({"joined": false, "joining": true, "retry": false, "state": "joining"}),
            Some(s) => match s.error.as_ref() {
                Some(e) => json!({"joined": false, "joining": false, "retry": true, "state": "failed", "error": e}),
                None => json!({"joined": false, "joining": false, "retry": false, "state": "hotspot"}),
            },
            None => match inner.last_end.as_ref() {
                Some(e) if e.joined => json!({"joined": true, "joining": false, "retry": false, "state": "joined"}),
                _ => json!({"joined": false, "joining": false, "retry": false, "state": "ended"}),
            },
        }
    }
}

/// The admin, signed in; or the device's own screen app on loopback.
fn owner_or_device(app: &App, headers: &axum::http::HeaderMap, peer: Option<SocketAddr>) -> bool {
    if peer.map(|p| p.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap_or(false) {
        return true;
    }
    !crate::web::require_headers(app, headers)
}

fn peer_of(parts: &axum::http::request::Parts) -> Option<SocketAddr> {
    parts.extensions.get::<axum::extract::ConnectInfo<SocketAddr>>().map(|c| c.0)
}

pub async fn start_api(State(app): State<std::sync::Arc<App>>, parts: axum::http::request::Parts, headers: axum::http::HeaderMap, body: axum::body::Bytes) -> Response {
    if !owner_or_device(&app, &headers, peer_of(&parts)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let target_ssid = v.get("ssid").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let target_protected = v.get("protected").and_then(Value::as_bool).unwrap_or(true);
    match start_target(app, target_ssid.map(|ssid| Target { ssid, protected: target_protected })).await {
        Ok(code) => Json(json!({ "ok": true, "code": code })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

pub async fn status_api(State(app): State<std::sync::Arc<App>>, parts: axum::http::request::Parts, headers: axum::http::HeaderMap) -> Response {
    if !owner_or_device(&app, &headers, peer_of(&parts)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(app.setup.status_value()).into_response()
}

pub async fn stop_api(State(app): State<std::sync::Arc<App>>, parts: axum::http::request::Parts, headers: axum::http::HeaderMap) -> Response {
    if !owner_or_device(&app, &headers, peer_of(&parts)) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    match end(app).await {
        Ok(()) => Json(json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

/// Run the helper off the async runtime: it blocks on a child process.
async fn wifi_async(args: Vec<String>, stdin: Option<String>) -> Result<Value, String> {
    tokio::task::spawn_blocking(move || {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        wifi(&refs, stdin.as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Ask the helper for something. Passphrase, when there is one, goes in on
/// stdin and never appears in a process listing.
fn wifi(args: &[&str], stdin: Option<&str>) -> Result<Value, String> {
    use std::io::Write;
    let mut cmd = std::process::Command::new(HELPER);
    cmd.args(args).stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| format!("cannot run the Wi-Fi helper: {e}"))?;
    if let Some(s) = stdin {
        child.stdin.take().unwrap().write_all(s.as_bytes()).map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        serde_json::from_slice(&out.stdout).map_err(|e| format!("helper answer not understood: {e}"))
    } else {
        let text = String::from_utf8_lossy(&out.stderr);
        let trimmed = text.trim();
        if let Ok(v) = serde_json::from_str::<Value>(trimmed) {
            if let Some(msg) = v.get("error").and_then(Value::as_str) {
                return Err(msg.to_string());
            }
        }
        Err(if trimmed.is_empty() { format!("helper exited with {}", out.status) } else { trimmed.to_string() })
    }
}

/// Eight digits, no spaces, typed exactly as shown on the screen.
fn new_code() -> String {
    let bytes = crate::signin::random_bytes(4);
    let n = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 100_000_000;
    format!("{n:08}")
}

/// Bring the hotspot up and start the portal. Returns once the radio is the
/// hotspot and the page is listening. Calling it again while it runs returns
/// the current code.
async fn start_target(app: std::sync::Arc<App>, target: Option<Target>) -> Result<String, String> {
    if let Some(s) = app.setup.inner.lock().unwrap().session.as_ref() {
        if !s.joining {
            let code = s.code.clone();
            if target.is_some() {
                let mut inner = app.setup.inner.lock().unwrap();
                if let Some(s) = inner.session.as_mut() {
                    if !s.joining {
                        s.target = target;
                    }
                }
            }
            return Ok(code);
        }
    }
    let _guard = app.setup.radio.lock().await;
    // Someone else may have started while we waited for the radio.
    if let Some(s) = app.setup.inner.lock().unwrap().session.as_ref() {
        if !s.joining && target.is_some() {
            let mut inner = app.setup.inner.lock().unwrap();
            if let Some(s) = inner.session.as_mut() {
                if !s.joining {
                    s.target = target;
                }
            }
        }
        return Ok(s.code.clone());
    }

    let code = new_code();
    wifi_async(vec!["hotspot".into(), HOTSPOT_SSID.into(), code.clone()], None).await?;

    // Bind before declaring setup active so a listen failure cleans up instead
    // of leaving a hotspot nobody can reach.
    let addr = SocketAddr::new(IpAddr::V4(HOTSPOT_IP), PORTAL_PORT);
    let listener = match tokio::net::TcpListener::bind(addr).await {
        Ok(l) => l,
        Err(e) => {
            let _ = wifi_async(vec!["stop".into()], None).await;
            return Err(format!("setup page could not listen on {addr}: {e}"));
        }
    };

    {
        let mut inner = app.setup.inner.lock().unwrap();
        inner.session = Some(Session { code: code.clone(), joining: false, error: None, target });
        inner.last_end = None;
    }
    let (tx, rx) = oneshot::channel::<()>();
    *app.setup.stop.lock().unwrap() = Some(tx);

    let a = app.clone();
    tokio::spawn(async move {
        let server = axum::serve(listener, portal(a.clone()).into_make_service_with_connect_info::<SocketAddr>());
        tokio::select! {
            _ = server => {}
            // An explicit end or a successful join owns teardown; just stop serving.
            _ = rx => {}
            _ = tokio::time::sleep(Duration::from_secs(IDLE_MINUTES * 60)) => {
                tracing::info!("Wi-Fi setup: nobody finished, ending");
                let _ = end(a).await;
            }
        }
    });
    app.log("info", "Wi-Fi setup started", "hotspot 'shoebill' is up; the code is on the device's screen");
    Ok(code)
}

/// End setup and return the radio to a registered network. Idempotent: only
/// the first caller tears anything down, and it waits for the helper to
/// finish. Safe to call even if setup is not running.
pub async fn end(app: std::sync::Arc<App>) -> Result<(), String> {
    if let Some(tx) = app.setup.stop.lock().unwrap().take() {
        let _ = tx.send(());
    }
    let taken = {
        let mut inner = app.setup.inner.lock().unwrap();
        let had = inner.session.take().is_some();
        if had {
            inner.last_end = Some(End { joined: false });
        }
        had
    };
    if !taken {
        return Ok(());
    }
    // Run inside its own task so teardown finishes even if the HTTP caller
    // hangs up early; wait on it here so /stop returns when it is really done.
    let a = app.clone();
    tokio::spawn(async move {
        let _guard = a.setup.radio.lock().await;
        let r = wifi_async(vec!["stop".into()], None).await;
        a.log("info", "Wi-Fi setup ended", &r.as_ref().map(|v| v.to_string()).unwrap_or_else(|e| e.clone()));
        r.map(|_| ())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---- the page and its actions ----------------------------------------------

fn portal(app: std::sync::Arc<App>) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/setup.js", get(script))
        .route("/api/setup/scan", get(scan))
        .route("/api/setup/join", post(join))
        .route("/api/setup/done", get(done_api))
        .route("/api/setup/target", get(target_api))
        .route("/{*rest}", get(probe))
        .with_state(app)
}

/// Captive-portal probes: iOS asks for `hotspot-detect.html` and expects
/// anything but "Success"; Android asks for `generate_204` and expects a
/// redirect. Anything else unknown gets the page.
async fn probe(State(app): State<std::sync::Arc<App>>, axum::extract::OriginalUri(uri): axum::extract::OriginalUri) -> Response {
    let path = uri.path();
    if path.ends_with("generate_204") || path.ends_with("gen_204") {
        return Redirect::to("http://10.99.99.1/").into_response();
    }
    page(State(app)).await
}

async fn page(State(app): State<std::sync::Arc<App>>) -> Response {
    let site = app.cfg().site.name.clone();
    let html = include_str!("../web/setup/index.html").replace("__SITE__", &html_escape(&site));
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], html).into_response()
}

async fn script() -> Response {
    ([(header::CONTENT_TYPE, "text/javascript; charset=utf-8"), (header::CACHE_CONTROL, "no-store")], include_str!("../web/setup/setup.js")).into_response()
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

async fn scan(State(app): State<std::sync::Arc<App>>) -> Response {
    if !app.setup.active() {
        return (StatusCode::GONE, Json(json!({"error": "Wi-Fi setup is not running on the device"}))).into_response();
    }
    match wifi_async(vec!["scan".into()], None).await {
        Ok(v) => Json(v).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(Deserialize)]
struct JoinBody {
    ssid: String,
    /// Empty for an open network.
    password: String,
}

/// Try the network. The helper leaves the hotspot, tries to join, and brings
/// the hotspot back (with the same code) if it cannot. Answer the phone right
/// away: the radio leaves the hotspot next.
async fn target_api(State(app): State<std::sync::Arc<App>>) -> Response {
    let inner = app.setup.inner.lock().unwrap();
    match inner.session.as_ref().and_then(|s| s.target.as_ref()) {
        Some(t) => Json(json!({"ssid": t.ssid, "protected": t.protected})).into_response(),
        None => Json(json!({"ssid": Value::Null})).into_response(),
    }
}

async fn join(State(app): State<std::sync::Arc<App>>, Json(b): Json<JoinBody>) -> Response {
    let ssid = b.ssid.trim().to_string();
    if ssid.is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Choose a network"}))).into_response();
    }
    {
        let mut inner = app.setup.inner.lock().unwrap();
        match inner.session.as_mut() {
            None => return (StatusCode::GONE, Json(json!({"error": "Wi-Fi setup is not running on the device"}))).into_response(),
            Some(s) if s.joining => return (StatusCode::CONFLICT, Json(json!({"error": "Already trying a network"}))).into_response(),
            Some(s) => {
                // A target chosen on the device cannot be changed from the phone:
                // no accidental joins of a neighbouring network from the popup.
                if let Some(t) = s.target.as_ref() {
                    if t.ssid != ssid {
                        return (StatusCode::FORBIDDEN, Json(json!({"error": format!("This setup is only for {}", t.ssid)}))).into_response();
                    }
                }
                s.joining = true;
                s.error = None;
            }
        }
    }
    let a = app.clone();
    tokio::spawn(async move {
        let r = {
            let _guard = a.setup.radio.lock().await;
            wifi_async(vec!["join".into(), ssid], Some(b.password)).await
        };
        let mut inner = a.setup.inner.lock().unwrap();
        // A long-press cancel while the join was running already claimed the session.
        if inner.session.is_none() {
            return;
        }
        match r {
            Ok(v) => {
                inner.session = None;
                inner.last_end = Some(End { joined: true });
                drop(inner);
                if let Some(tx) = a.setup.stop.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                a.log("info", "Wi-Fi joined", &v.to_string());
            }
            Err(e) => {
                if let Some(s) = inner.session.as_mut() {
                    s.joining = false;
                    s.error = Some(e.clone());
                }
                drop(inner);
                a.log("info", "Wi-Fi could not be joined", &e);
            }
        }
    });
    Json(json!({"started": true})).into_response()
}

/// `GET /api/setup/done` (both on the portal on the hotspot and on the main
/// app, where a phone lands once it is on the new Wi-Fi). Public, CORS-open,
/// and answers only how setup ended — nothing about the network or code.
pub async fn done_api(State(app): State<std::sync::Arc<App>>) -> Response {
    ([(header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"), (header::CACHE_CONTROL, "no-store")], Json(app.setup.done_value())).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use tower::ServiceExt;

    async fn get_portal(app: std::sync::Arc<App>, path: &str) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
        let req = Request::builder().method("GET").uri(path).body(Body::empty()).unwrap();
        let resp = portal(app).oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap().to_vec();
        (status, headers, bytes)
    }

    #[tokio::test]
    async fn portal_answers_done_as_json_not_as_the_html_catch_all() {
        let w = crate::testkit::empty("portal-done-json");
        let (status, headers, body) = get_portal(w.app.clone(), "/api/setup/done").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(headers.get(header::CONTENT_TYPE).unwrap(), "application/json");
        assert_eq!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(), "*");
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["state"], "ended");
        assert_eq!(v["joined"], false);
    }

    #[tokio::test]
    async fn portal_answers_captive_probes_and_unknown_paths_with_the_page() {
        let w = crate::testkit::empty("portal-probes");
        for path in ["/hotspot-detect.html", "/", "/some/random/url"] {
            let (status, headers, body) = get_portal(w.app.clone(), path).await;
            assert_eq!(status, StatusCode::OK);
            assert!(headers.get(header::CONTENT_TYPE).unwrap().to_str().unwrap().starts_with("text/html"));
            let text = String::from_utf8(body).unwrap();
            assert!(text.contains("Set up Wi-Fi"), "{path}");
            assert!(!text.contains("Success"), "{path}");
        }
        let (status, headers, _) = get_portal(w.app.clone(), "/generate_204").await;
        assert!(status.is_redirection());
        assert_eq!(headers.get(header::LOCATION).unwrap(), "http://10.99.99.1/");
    }

    #[tokio::test]
    async fn done_state_comes_from_setup_not_from_later_log_lines() {
        let w = crate::testkit::empty("done-state");
        let s = &w.app.setup;
        {
            let mut inner = s.inner.lock().unwrap();
            inner.session = Some(Session { code: "12345678".into(), joining: false, error: None, target: None });
        }
        assert_eq!(s.status_value()["phase"], "hotspot");
        assert_eq!(s.done_value()["state"], "hotspot");
        assert_eq!(s.done_value()["retry"], false);

        s.inner.lock().unwrap().session.as_mut().unwrap().joining = true;
        assert_eq!(s.status_value()["phase"], "joining");
        assert_eq!(s.done_value()["joining"], true);
        assert_eq!(s.done_value()["retry"], false);

        {
            let mut inner = s.inner.lock().unwrap();
            let sess = inner.session.as_mut().unwrap();
            sess.joining = false;
            sess.error = Some("could not join".into());
        }
        assert_eq!(s.done_value()["retry"], true);
        assert_eq!(s.done_value()["state"], "failed");

        {
            let mut inner = s.inner.lock().unwrap();
            inner.session = None;
            inner.last_end = Some(End { joined: true });
        }
        // Unrelated activity after the join must not change the answer.
        w.app.log("info", "Signed in", "test");
        assert_eq!(s.done_value()["joined"], true);
        assert_eq!(s.done_value()["state"], "joined");
        assert_eq!(s.active(), false);
    }

    #[tokio::test]
    async fn a_locked_target_refuses_any_other_ssid_from_the_phone() {
        use axum::routing::post;
        let w = crate::testkit::empty("target-lock");
        {
            let mut inner = w.app.setup.inner.lock().unwrap();
            inner.session = Some(Session {
                code: "12345678".into(),
                joining: false,
                error: None,
                target: Some(Target { ssid: "Internet Tube".into(), protected: true }),
            });
        }
        let router = Router::new().route("/api/setup/join", post(join)).with_state(w.app.clone());

        // Another SSID (e.g. a neighbour's open network) is refused before any radio work.
        let req = Request::builder()
            .method("POST").uri("/api/setup/join").header("content-type", "application/json")
            .body(Body::from(json!({"ssid": "NeighborOpen", "password": ""}).to_string())).unwrap();
        let resp = router.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        assert!(!w.app.setup.done_value()["joining"].as_bool().unwrap());

        // Target info is exposed to the page so it only asks for that password.
        let (_, _, body) = get_portal(w.app.clone(), "/api/setup/target").await;
        let v: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(v["ssid"], "Internet Tube");
        assert_eq!(v["protected"], true);
    }

    #[tokio::test]
    async fn ending_when_nothing_is_running_is_a_no_op() {
        let w = crate::testkit::empty("end-noop");
        // If this tried to run the helper it would fail on a dev machine.
        assert_eq!(end(w.app.clone()).await, Ok(()));
        assert_eq!(end(w.app.clone()).await, Ok(()));
        assert_eq!(w.app.setup.done_value()["state"], "ended");
    }
}
