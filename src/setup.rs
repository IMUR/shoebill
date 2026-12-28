//! Wi-Fi setup over the device's own hotspot.
//!
//! When the admin asks for it (from Settings, or from the Whisplay's screen),
//! the root helper brings up a hotspot named `shoebill`, and this module
//! serves the page a phone sees after joining it. The radio is the hotspot
//! for as long as this runs, so the device is not scanning or joining
//! anything meanwhile — there is one radio, and this is its only job.
//!
//! The gate is a one-time code shown on the device's screen: eight digits,
//! made when setup starts, gone when it ends. The hotspot password is a
//! separate, non-secret value (it is broadcast to anyone in radio range), so
//! the admin's passphrase is never put on the air.
//!
//! Everything that touches the network goes through the root helper
//! (`deploy/wifi.py`); this module only runs it and shows the result.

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
/// The hotspot's password is the one-time code: eight digits, made when setup
/// starts, shown only on the device's screen, gone when it ends. Joining the
/// hotspot is the proof that the person could see the screen — so the page
/// needs no login and no code. The admin's passphrase never goes on the air.
pub const HOTSPOT_IP: Ipv4Addr = Ipv4Addr::new(10, 99, 99, 1);
/// How long the setup hotspot stays up with nobody finishing it.
pub const IDLE_MINUTES: u64 = 10;
/// Where Caddy forwards the hotspot's requests. Loopback only.
pub const PORTAL_PORT: u16 = 8091;
const HELPER: &str = "/usr/local/bin/shoebill-wifi";

/// What the device is doing about Wi-Fi setup right now.
#[derive(Default)]
pub struct Setup {
    session: Mutex<Option<Session>>,
    /// Signals the page server to stop. Interior-mutable: `end` takes `&App`.
    stop: std::sync::Mutex<Option<oneshot::Sender<()>>>,
}

struct Session {
    code: String,
}

impl Setup {
    pub fn new() -> Setup {
        Setup::default()
    }

    pub fn active(&self) -> bool {
        self.session.lock().unwrap().is_some()
    }

    /// The code to show on the device's screen, when setup is running.
    pub fn code(&self) -> Option<String> {
        self.session.lock().unwrap().as_ref().map(|s| s.code.clone())
    }
}

/// The admin, signed in; or the device's own screen app, which runs on
/// loopback and is launched by a press of the button on the device.
fn owner_or_device(app: &App, headers: &axum::http::HeaderMap, peer: Option<SocketAddr>) -> bool {
    // From the device itself: its screen app, launched by the button on the device.
    if peer.map(|p| p.ip() == IpAddr::V4(Ipv4Addr::LOCALHOST)).unwrap_or(false) {
        return true;
    }
    !crate::web::require_headers(app, headers)
}

/// `POST /api/setup/start`: the admin, signed in, asks the device to open its
/// setup hotspot. Answers with the code to read off the screen.
pub async fn start_api(State(app): State<std::sync::Arc<App>>, parts: axum::http::request::Parts, headers: axum::http::HeaderMap) -> Response {
    // `into_make_service_with_connect_info` stores the peer wrapped in ConnectInfo.
    let peer = parts.extensions.get::<axum::extract::ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !owner_or_device(&app, &headers, peer) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if app.setup.active() {
        return Json(json!({ "ok": true, "code": app.setup.code(), "already": true })).into_response();
    }
    match start(app).await {
        Ok(code) => Json(json!({ "ok": true, "code": code })).into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, Json(json!({ "error": e }))).into_response(),
    }
}

/// `GET /api/setup`: whether setup is running, and the code if so.
pub async fn status_api(State(app): State<std::sync::Arc<App>>, parts: axum::http::request::Parts, headers: axum::http::HeaderMap) -> Response {
    // `into_make_service_with_connect_info` stores the peer wrapped in ConnectInfo.
    let peer = parts.extensions.get::<axum::extract::ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !owner_or_device(&app, &headers, peer) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    Json(json!({ "active": app.setup.active(), "code": app.setup.code() })).into_response()
}

/// `POST /api/setup/stop`: end it early.
pub async fn stop_api(State(app): State<std::sync::Arc<App>>, parts: axum::http::request::Parts, headers: axum::http::HeaderMap) -> Response {
    // `into_make_service_with_connect_info` stores the peer wrapped in ConnectInfo.
    let peer = parts.extensions.get::<axum::extract::ConnectInfo<SocketAddr>>().map(|c| c.0);
    if !owner_or_device(&app, &headers, peer) {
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
    }).await.map_err(|e| e.to_string())?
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
        Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches('{').trim_end_matches('}').to_string())
    }
}

/// Eight digits, in two groups of four, easy to read off a small screen.
fn new_code() -> String {
    let bytes = crate::signin::random_bytes(4);
    let n = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) % 100_000_000;
    format!("{n:08}")
}

/// Bring the hotspot up and start the portal. Returns once the radio is the
/// hotspot. Calling it again while it runs just returns the current code.
pub async fn start(app: std::sync::Arc<App>) -> Result<String, String> {
    {
        let s = app.setup.session.lock().unwrap();
        if let Some(s) = s.as_ref() {
            return Ok(s.code.clone());
        }
    }
    let status = wifi_async(vec!["status".into()], None).await?;
    tracing::info!("Wi-Fi setup: radio is {:?}", status);
    let code = new_code();
    wifi_async(vec!["hotspot".into(), HOTSPOT_SSID.into(), code.clone()], None).await?;
    *app.setup.session.lock().unwrap() = Some(Session { code: code.clone() });
    let (tx, rx) = oneshot::channel::<()>();
    *app.setup.stop.lock().unwrap() = Some(tx);
    let a = app.clone();
    tokio::spawn(async move {
        // Loopback only: Caddy owns port 80 on every interface and forwards the
        // hotspot's requests here (see the portal block in the Caddyfile). The
        // page is thus reachable only through Caddy, only on the hotspot.
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), PORTAL_PORT);
        match tokio::net::TcpListener::bind(addr).await {
            Ok(l) => {
                tracing::info!("Wi-Fi setup page on http://{HOTSPOT_IP} (served via 127.0.0.1:{PORTAL_PORT})");
                let server = axum::serve(l, portal(a.clone()).into_make_service_with_connect_info::<SocketAddr>());
                tokio::select! {
                    _ = server => {}
                    _ = rx => {}
                    _ = tokio::time::sleep(Duration::from_secs(IDLE_MINUTES * 60)) => {
                        tracing::info!("Wi-Fi setup: nobody finished, ending");
                    }
                }
            }
            Err(e) => tracing::error!("Wi-Fi setup page could not listen on {addr}: {e}"),
        }
        finish(&a).await;
    });
    app.log("info", "Wi-Fi setup started", "hotspot 'shoebill' is up; the code is on the device's screen");
    Ok(code)
}

/// End setup: the page stops, the hotspot goes, the radio goes back to a
/// registered network if one is in reach. Safe to call at any time.
pub async fn end(app: std::sync::Arc<App>) -> Result<(), String> {
    // Take the sender out and drop the lock before awaiting: a MutexGuard is
    // not Send, and this future runs on the multithreaded runtime.
    let tx = app.setup.stop.lock().unwrap().take();
    if let Some(tx) = tx {
        let _ = tx.send(());
        Ok(())
    } else {
        finish(&app).await;
        Ok(())
    }
}

async fn finish(app: &std::sync::Arc<App>) {
    let had = app.setup.session.lock().unwrap().take().is_some();
    if had {
        let r = wifi_async(vec!["stop".into()], None).await;
        app.log("info", "Wi-Fi setup ended", &r.map(|v| v.to_string()).unwrap_or_else(|e| e));
    }
}

// ---- the page and its three actions ----------------------------------------

fn portal(app: std::sync::Arc<App>) -> Router {
    Router::new()
        .route("/", get(page))
        .route("/setup.js", get(script))
        .route("/api/setup/scan", get(scan))
        .route("/api/setup/join", post(join))
        .route("/{*rest}", get(probe))
        .with_state(app)
}

/// The captive-portal probes: iOS asks for `hotspot-detect.html` and expects
/// anything but "Success"; Android asks for `generate_204` and expects a
/// redirect. Anything else under an unknown path gets the page.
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

/// True while the device is in setup mode; the page is otherwise a dead end.
fn running(app: &App) -> bool {
    app.setup.active()
}

async fn scan(State(app): State<std::sync::Arc<App>>) -> Response {
    if !running(&app) {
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

/// Try the network. The helper verifies the connection before trusting it and
/// brings the hotspot back if it fails, so the phone keeps its link to the
/// device either way and the page can say what happened.
async fn join(State(app): State<std::sync::Arc<App>>, Json(b): Json<JoinBody>) -> Response {
    if !running(&app) {
        return (StatusCode::GONE, Json(json!({"error": "Wi-Fi setup is not running on the device"}))).into_response();
    }
    if b.ssid.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Json(json!({"error": "Choose a network"}))).into_response();
    }
    // The radio leaves the hotspot for this, so answer first, then act. The page
    // polls `/done` once its Wi-Fi reconnects to the new network (or to the
    // hotspot again, after a failure).
    let a = app.clone();
    tokio::spawn(async move {
        let r = wifi_async(vec!["join".into(), b.ssid.trim().to_string()], Some(b.password.clone())).await;
        let ok = r.is_ok();
        a.log("info", if ok { "Wi-Fi joined" } else { "Wi-Fi could not be joined" }, &r.map(|v| v.to_string()).unwrap_or_else(|e| e));
        if ok {
            // The radio is on the new network now, so this page is gone from the
            // phone's reach; end setup here rather than wait for the timer.
            *a.setup.session.lock().unwrap() = None;
            if let Some(tx) = a.setup.stop.lock().unwrap().take() { let _ = tx.send(()); }
        }
    });
    Json(json!({"started": true})).into_response()
}

/// `GET /api/setup/done`: what became of the last join attempt. Served by the
/// main app, which the phone can reach once it is on the new network — the
/// portal on the hotspot cannot be, by then. Public: it says only whether the
/// device joined a network, nothing about which.
pub async fn done_api(State(app): State<std::sync::Arc<App>>) -> Response {
    let last = app.db.recent_events(1).pop();
    let joined = last.as_ref().map(|e| e.text == "Wi-Fi joined").unwrap_or(false);
    let still_setup = app.setup.active();
    Json(json!({"joined": joined && !still_setup, "retry": still_setup})).into_response()
}
