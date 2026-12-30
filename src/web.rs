//! HTTP: the JSON API, live events, live audio, clips and the embedded UI.
//!
//! The newer screens (Species, Timeline, Collection, Stats, Local birds) get
//! their data from `web/screens.rs`, where every response is a named struct.

pub(crate) mod screens;

use crate::app::{self, App, LIVE_RATE};
use crate::db::{BirdState, Detection};
use crate::{names, pipeline};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, StatusCode, Uri};
use axum::middleware::Next;
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use base64::Engine;
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::convert::Infallible;
use std::net::SocketAddr;
use crate::signin::COOKIE;
use std::sync::Arc;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::services::ServeDir;

#[derive(rust_embed::RustEmbed)]
#[folder = "web/dist"]
struct Assets;

type S = State<Arc<App>>;

#[derive(Debug)]
pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}
impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        tracing::warn!("request failed: {e:#}");
        ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}"))
    }
}
fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}
type Api<T> = Result<T, ApiError>;

pub fn router(app: Arc<App>) -> Router {
    let clips = app.cfg().paths.clips_dir.join("By_Date");
    // Sign-in, sign-out and the session check stand outside the login, so a
    // browser that is not signed in can reach them.
    // These check for themselves: a signed-in admin, or a request from the
    // device itself (its screen app, launched by the button on the device).
    let public = Router::new()
        .route("/api/setup/start", post(crate::setup::start_api))
        .route("/api/setup", get(crate::setup::status_api))
        .route("/api/setup/stop", post(crate::setup::stop_api))
        .route("/api/setup/done", get(crate::setup::done_api))
        .route("/api/signin", post(signin))
        .route("/api/signout", post(signout))
        .route("/api/session", get(session));
    Router::new()
        .route("/api/status", get(status))
        .route("/api/day", get(day))
        .route("/api/days", get(days))
        .route("/api/birds/search", get(search))
        .route("/api/birds/star", post(star))
        .route("/api/birds/ignore", post(ignore))
        .route("/api/birds/add", post(add))
        .route("/api/birds/state", put(set_state))
        .route("/api/birds/seen", post(screens::seen))
        .route("/api/birds/skip", post(screens::skip))
        .route("/api/birds/local", get(screens::local_birds))
        .route("/api/birds/detections", get(screens::bird_detections))
        .route("/api/birds/card", get(screens::bird_card))
        .route("/api/birds/photo", get(crate::photos::photo))
        .route("/api/species", get(screens::species))
        .route("/api/species/ignored", get(screens::ignored))
        .route("/api/timeline/day", get(screens::timeline_day))
        .route("/api/timeline/week", get(screens::timeline_week))
        .route("/api/timeline/month", get(screens::timeline_month))
        .route("/api/collection", get(screens::collection))
        .route("/api/stats", get(screens::stats))
        .route("/api/detections/{id}", get(screens::detection).delete(delete_detection))
        .route("/api/settings", get(get_settings).put(put_settings))
        .route("/api/sources", get(screens::sources))
        .route("/api/sources/{id}", put(screens::set_source))
        .route("/api/credentials", put(credentials))
        .route("/api/location/preview", get(location_preview))
        .route("/api/activity", get(activity))
        .route("/api/system", get(system))
        .route("/api/hearing", get(hearing))
        .route("/api/events", get(events))
        .route("/api/live", get(live))
        .nest_service("/clips", ServeDir::new(clips))
        .fallback(static_file)
        .route_layer(axum::middleware::from_fn_with_state(app.clone(), auth))
        .merge(public)
        .with_state(app)
}

// ---- login -----------------------------------------------------------------

/// Who is asking: a browser with a live session, or a script with the owner's
/// name and passphrase. `None` for a request that carries neither.
fn bearer(app: &App, req: &Request) -> Option<Bearer> {
    bearer_from(app, req.headers())
}

fn bearer_from(app: &App, headers: &header::HeaderMap) -> Option<Bearer> {
    if !app.signin.enabled() {
        return Some(Bearer::Open);
    }
    if let Some(token) = cookie(headers, COOKIE) {
        return if app.signin.valid(&token) { Some(Bearer::Session(token)) } else { None };
    }
    let creds = headers

        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
        .and_then(|b| String::from_utf8(b).ok())?;
    let (user, password) = creds.split_once(':')?;
    app.signin.check(user, password).then_some(Bearer::Basic)
}

/// True when the request carries nothing that proves it is the owner: no live
/// session and not the owner's own credentials. The gate for owner actions.
pub(crate) fn require_headers(app: &App, headers: &header::HeaderMap) -> bool {
    bearer_from(app, headers).is_none()
}

enum Bearer {
    /// The device has no passphrase: anyone may use it.
    Open,
    Session(String),
    /// A script that presented the owner's name and passphrase.
    Basic,
}

fn cookie(headers: &header::HeaderMap, name: &str) -> Option<String> {
    let prefix = format!("{name}=");
    headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()).flat_map(|v| v.split(';')).find_map(|c| {
        let c = c.trim();
        c.starts_with(&prefix).then(|| c[prefix.len()..].to_string())
    })
}

#[derive(Deserialize)]
pub struct SigninRequest {
    #[serde(default)]
    user: String,
    #[serde(default)]
    password: String,
}

#[derive(Serialize)]
struct SigninAnswer {
    ok: bool,
    /// Seconds to wait before trying again; 0 when the answer is not "wait".
    wait: u64,
}

/// The address a request came from, for the sign-in rate limit. Behind Caddy
/// every request shares one address, so its forwarded header is trusted only
/// when `server.trusted_proxy` says so.
/// Every failed attempt from "unknown" counts together, which errs on the
/// side of slowing guesses down when the address cannot be learned.
fn peer(app: &App, headers: &header::HeaderMap, addr: Option<SocketAddr>) -> String {
    if app.cfg().server.trusted_proxy {
        if let Some(first) = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok()).and_then(|v| v.split(',').next()) {
            return first.trim().to_string();
        }
    }
    addr.map(|a| a.ip().to_string()).unwrap_or_else(|| "unknown".to_string())
}

/// The caller's address, copied out of the request without touching its body,
/// so it can sit before `Json` in a handler. Absent in tests: then "unknown".
#[derive(Clone, Copy)]
struct Peer(Option<SocketAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for Peer {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(Self(parts.extensions.get::<SocketAddr>().copied()))
    }
}

/// True when the browser reached us over HTTPS, directly or through the
/// trusted proxy, so the session cookie may be marked Secure.
fn is_secure(app: &App, req: &Request) -> bool {
    req.extensions().get::<crate::tls::OverTls>().is_some() || app.cfg().server.trusted_proxy
}

fn cookie_value(value: &str, secure: bool, days: Option<u64>) -> String {
    let age = days.map(|d| format!("; Max-Age={}", d * 86_400)).unwrap_or_default();
    // A cleared cookie is expired at once, so the browser drops it.
    let age = if value.is_empty() { "; Max-Age=0".to_string() } else { age };
    format!("{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax{}{}", if secure { "; Secure" } else { "" }, age)
}

/// Every request passes through here. A browser without a session, and a
/// script without the passphrase, gets 401; the UI then shows the sign-in page.
/// Deliberately NO `WWW-Authenticate` header: sending it makes browsers pop
/// their native Basic-auth modal on top of the HTML sign-in page (and scripts
/// that send `Authorization: Basic` explicitly still pass `bearer()` above).
async fn auth(State(app): S, req: Request, next: Next) -> Response {
    if bearer(&app, &req).is_some() {
        return next.run(req).await;
    }
    (StatusCode::UNAUTHORIZED, "Login required").into_response()
}

/// `POST /api/signin`: exchange the name and passphrase for a session cookie.
/// A wrong answer is free the first few times, then costs a growing wait, so a
/// passphrase cannot be guessed quickly.
async fn signin(State(app): S, Peer(addr): Peer, req: Request) -> Response {
    if !app.signin.enabled() {
        return Json(SigninAnswer { ok: true, wait: 0 }).into_response();
    }
    // Read what the answer needs from the request before its body is consumed.
    let from = peer(&app, req.headers(), addr);
    let secure = is_secure(&app, &req);
    let r: SigninRequest = match axum::body::to_bytes(req.into_body(), 4096).await.ok().and_then(|b| serde_json::from_slice(&b).ok()) {
        Some(r) => r,
        None => return bad("Could not read the request").into_response(),
    };
    if app.signin.check(&r.user, &r.password) {
        app.signin.clear_failures(&from);
        let token = app.signin.issue();
        app.log("info", "Signed in", &from);
        return ([(header::SET_COOKIE, cookie_value(&token, secure, Some(30)))], Json(SigninAnswer { ok: true, wait: 0 })).into_response();
    }
    let wait = app.signin.failed(&from);
    app.log("warn", "Sign-in refused", &format!("from {from}{}", if wait.is_zero() { String::new() } else { format!(", wait {} s", wait.as_secs()) }));
    let status = if wait.is_zero() { StatusCode::UNAUTHORIZED } else { StatusCode::TOO_MANY_REQUESTS };
    (status, [(header::RETRY_AFTER, wait.as_secs().max(1).to_string())], Json(SigninAnswer { ok: false, wait: wait.as_secs() })).into_response()
}

/// `GET /api/session`: whether this browser is signed in, and as whom.
async fn session(State(app): S, req: Request) -> Response {
    match bearer(&app, &req) {
        Some(Bearer::Open) => Json(json!({ "open": true, "user": null })).into_response(),
        Some(_) => Json(json!({ "open": false, "user": app.signin.user() })).into_response(),
        None => StatusCode::UNAUTHORIZED.into_response(),
    }
}

/// `POST /api/signout`: end this browser's session.
async fn signout(State(app): S, req: Request) -> Response {
    if let Some(token) = cookie(req.headers(), COOKIE) {
        app.signin.revoke(&token);
    }
    ([(header::SET_COOKIE, cookie_value("", is_secure(&app, &req), None))], "").into_response()
}

#[derive(Deserialize)]
pub struct CredentialsRequest {
    #[serde(default)]
    user: String,
    /// The current passphrase, which any change must be confirmed with.
    #[serde(default)]
    current: String,
    /// A new passphrase; empty keeps the present one.
    #[serde(default)]
    password: String,
}

/// `PUT /api/credentials`: change the name and, if given, the passphrase.
/// A browser session is required (not Basic auth): this is an owner action.
async fn credentials(State(app): S, Peer(addr): Peer, headers: header::HeaderMap, Json(r): Json<CredentialsRequest>) -> Response {
    let Some(Bearer::Session(token)) = bearer_from(&app, &headers) else { return StatusCode::UNAUTHORIZED.into_response() };
    if !r.password.is_empty() && r.password.len() < 8 {
        return bad("A new passphrase needs at least 8 letters").into_response();
    }
    let from = peer(&app, &headers, addr);
    if !app.signin.check_password(&r.current) {
        let wait = app.signin.failed(&from);
        let status = if wait.is_zero() { StatusCode::UNAUTHORIZED } else { StatusCode::TOO_MANY_REQUESTS };
        return (status, [(header::RETRY_AFTER, wait.as_secs().max(1).to_string())], "Current passphrase is wrong").into_response();
    }
    app.signin.clear_failures(&from);
    let passphrase_changed = match app.signin.change(&app.db, &r.user, &r.password, Some(&token)) {
        Ok(c) => c,
        Err(e) => return bad(e).into_response(),
    };
    if passphrase_changed {
        app.log("info", "Passphrase changed", "other browsers signed out");
    } else {
        app.log("info", "Name changed", r.user.trim());
    }
    Json(json!({ "ok": true, "user": r.user.trim(), "passphrase_changed": passphrase_changed })).into_response()
}

// ---- helpers ---------------------------------------------------------------// ---- helpers ---------------------------------------------------------------// ---- helpers ---------------------------------------------------------------// ---- helpers ---------------------------------------------------------------

pub(crate) fn encode_segment(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn clip_url(d: &Detection) -> String {
    format!("/clips/{}/{}/{}", encode_segment(&d.date), encode_segment(&names::safe(&d.com)), encode_segment(&d.file))
}

/// "local": on the location list. "added": you added it. "off": neither.
/// "any": there is no location list, so nothing is filtered by place.
fn kind(app: &App, sci: &str, state: BirdState) -> &'static str {
    let sp = app.species.read().unwrap();
    if sp.local.contains(sci) {
        "local"
    } else if state.added {
        "added"
    } else if sp.local.is_empty() {
        "any"
    } else {
        "off"
    }
}

fn det_json(d: &Detection) -> Value {
    json!({ "id": d.id, "date": d.date, "time": d.time, "sci": d.sci, "com": d.com, "confidence": d.confidence,
            "cutoff": d.cutoff, "sens": d.sens, "file": d.file, "clip": clip_url(d) })
}

fn valid_date(s: &str) -> bool {
    chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").is_ok()
}

// ---- status ----------------------------------------------------------------

async fn status(State(app): S) -> Json<Value> {
    let queue = screens::queue_count_off_thread(app.clone()).await;
    let cfg = app.cfg();
    let st = app.status.lock().unwrap().clone();
    // The capture block keeps its shape and reports source 1 (SB-40).
    let source1 = app.source_runtime(1);
    let source1_enabled = source1.as_ref().map(|rt| *rt.enabled.borrow()).unwrap_or(false);
    let (ok, error, level_db, silent_for) = match &source1 {
        Some(rt) => {
            let s = rt.status.lock().unwrap();
            (s.ok, s.error.clone(), s.level_db, s.last_audio.map(|t| t.elapsed().as_secs()))
        }
        None => (false, String::new(), -96.0, None),
    };
    let (local, species_error, loaded) = {
        let sp = app.species.read().unwrap();
        (sp.local.len(), sp.error.clone(), sp.loaded)
    };
    let full = cfg.capture.enabled;
    let sources = screens::build_sources(&app).unwrap_or(screens::SourcesOut { sources: Vec::new(), max_sources: cfg.detection.max_sources, struggling: false });
    let capture_enabled = full && source1_enabled;
    let any_enabled = sources.sources.iter().any(|s| s.enabled);
    let hearing_audio = capture_enabled && ok && silent_for.map(|s| s < 5).unwrap_or(false);
    let any_hearing = sources.sources.iter().any(|s| s.enabled && s.ok && s.silent_seconds.map(|silent| silent < 5).unwrap_or(false));
    let listening = any_hearing && st.worker_ok && loaded;
    let problem = if !capture_enabled {
        String::new()
    } else if !hearing_audio {
        if error.is_empty() { "Waiting for the microphone".to_string() } else { format!("Microphone: {error}") }
    } else if !st.worker_ok {
        if st.worker_error.is_empty() { "The bird model is still loading".to_string() } else { format!("Bird model: {}", st.worker_error) }
    } else if !loaded {
        if species_error.is_empty() { "Building the local bird list".to_string() } else { format!("Local bird list: {species_error}") }
    } else {
        String::new()
    };
    let dropped_by_source: serde_json::Map<String, Value> = app
        .all_runtimes()
        .iter()
        .map(|rt| (rt.id().to_string(), json!(rt.status.lock().unwrap().dropped_chunks)))
        .collect();
    Json(json!({
        "site": cfg.site.name,
        "version": env!("CARGO_PKG_VERSION"),
        "mode": if full { "full" } else { "web-only" },
        "listening": listening,
        "problem": problem,
        "place": cfg.location.name,
        "local_species": local,
        "capture": { "enabled": capture_enabled, "ok": capture_enabled && ok, "device": cfg.capture.device,
                     "error": if capture_enabled { error } else { String::new() },
                     "level_db": level_db, "silent_seconds": if capture_enabled { silent_for } else { None } },
        "sources": sources.sources,
        "worker": { "enabled": cfg.worker.enabled, "ok": st.worker_ok, "runtime": st.worker_runtime, "error": st.worker_error,
                    "last_score_ms": st.last_score_ms, "peak_mb": st.worker_peak_mb, "xnnpack": cfg.worker.xnnpack },
        "pipeline": { "last_chunk": st.last_chunk, "chunks": st.chunks, "dropped_chunks": st.dropped_chunks,
                      "dropped_by_source": dropped_by_source, "chunk_seconds": cfg.detection.chunk_seconds },
        "live": cfg.live.enabled && capture_enabled,
        "live_any": cfg.live.enabled && full && any_enabled,
        "https": app.https.load(std::sync::atomic::Ordering::Relaxed),
        "public_url": cfg.server.public_url,
        "today": app::today(),
        "uptime_seconds": app.started.elapsed().as_secs(),
        "total_detections": app.db.total_detections(),
        "queue": queue,
    }))
}

// ---- a day -----------------------------------------------------------------

#[derive(Deserialize)]
struct DayQuery {
    date: Option<String>,
}

async fn day(State(app): S, Query(q): Query<DayQuery>) -> Api<Json<Value>> {
    let today = app::today();
    let date = q.date.unwrap_or_else(|| today.clone());
    if !valid_date(&date) {
        return Err(bad("date must look like 2026-12-17"));
    }
    let rows = app.db.detections_on(&date)?;
    let rejections = app.db.rejections_on(&date)?;
    let states = app.db.bird_states();
    let state_of = |sci: &str| states.get(sci).copied().unwrap_or_default();

    // Species: every bird heard that day that is not ignored, newest first,
    // then favorites and added birds that have not been heard.
    let mut by_species: BTreeMap<String, Vec<&Detection>> = BTreeMap::new();
    for d in &rows {
        by_species.entry(d.sci.clone()).or_default().push(d);
    }
    let mut species: Vec<Value> = Vec::new();
    let mut order: Vec<(&String, &Vec<&Detection>)> = by_species.iter().filter(|(sci, _)| !state_of(sci).ignored).collect();
    order.sort_by(|a, b| b.1.last().map(|d| &d.time).cmp(&a.1.last().map(|d| &d.time)));
    for (sci, dets) in order {
        let st = state_of(sci);
        let best = dets.iter().map(|d| d.confidence).fold(0.0, f64::max);
        let newest: Vec<Value> = dets.iter().rev().map(|d| det_json(d)).collect();
        species.push(json!({
            "sci": sci, "com": dets[0].com, "kind": kind(&app, sci, st), "starred": st.starred,
            "count": dets.len(), "best": best, "last": dets.last().map(|d| d.time.clone()), "dets": newest,
        }));
    }
    let mut quiet: Vec<(&String, &BirdState)> =
        states.iter().filter(|(sci, s)| !s.ignored && (s.starred || s.added) && !by_species.contains_key(*sci)).collect();
    quiet.sort_by_key(|(sci, _)| app.names.common(sci));
    for (sci, st) in quiet {
        species.push(json!({
            "sci": sci, "com": app.names.common(sci), "kind": kind(&app, sci, *st), "starred": st.starred,
            "count": 0, "best": 0.0, "last": Value::Null, "dets": [],
        }));
    }

    let detections: Vec<Value> = rows
        .iter()
        .rev()
        .filter(|d| !state_of(&d.sci).ignored)
        .map(|d| {
            let mut v = det_json(d);
            v["starred"] = json!(state_of(&d.sci).starred);
            v
        })
        .collect();

    // Ignored: birds you ignored (always listed), and birds heard that day but
    // dropped because they are not expected here.
    let mut ignored: Vec<Value> = Vec::new();
    let mut explicit: Vec<(&String, &BirdState)> = states.iter().filter(|(_, s)| s.ignored).collect();
    explicit.sort_by_key(|(sci, _)| app.names.common(sci));
    for (sci, st) in explicit {
        let mut hits: Vec<Value> = rejections
            .iter()
            .filter(|r| &r.sci == sci)
            .map(|r| json!({ "time": r.time, "confidence": r.confidence, "why": if r.reason == "ignored" { "heard, not saved: you ignored this bird" } else { "heard, not saved: not expected here" } }))
            .collect();
        if let Some(dets) = by_species.get(sci) {
            hits.extend(dets.iter().rev().map(|d| json!({ "time": d.time, "confidence": d.confidence, "why": "saved before you ignored it" })));
        }
        let k = kind(&app, sci, *st);
        ignored.push(json!({
            "sci": sci, "com": app.names.common(sci), "kind": k, "explicit": true,
            "reason": if st.added { "You added it, then ignored it" } else { "You ignored this bird" },
            "count": hits.len(), "hits": hits,
        }));
    }
    let mut off: BTreeMap<String, Vec<&crate::db::Rejection>> = BTreeMap::new();
    for r in rejections.iter().filter(|r| r.reason == "not_local") {
        let st = state_of(&r.sci);
        if !st.ignored && !st.added {
            off.entry(r.sci.clone()).or_default().push(r);
        }
    }
    let mut off: Vec<_> = off.into_iter().collect();
    off.sort_by(|a, b| b.1[0].time.cmp(&a.1[0].time));
    let place = app.cfg().location.name;
    for (sci, hits) in off {
        let st = state_of(&sci);
        let k = kind(&app, &sci, st);
        if k == "local" {
            continue; // the list has changed since; it would be kept now
        }
        ignored.push(json!({
            "sci": sci, "com": hits[0].com, "kind": k, "explicit": false,
            "reason": if place.is_empty() { "Not expected here this week".to_string() } else { format!("Not expected in {} this week", place.split(',').next().unwrap_or(&place)) },
            "count": hits.len(),
            "hits": hits.iter().map(|r| json!({ "time": r.time, "confidence": r.confidence, "why": "heard, not saved: not expected here" })).collect::<Vec<_>>(),
        }));
    }

    let (prev, next) = app.db.neighbours(&date)?;
    let favorites = states.values().filter(|s| s.starred && !s.ignored).count();
    Ok(Json(json!({
        "date": date, "is_today": date == today, "prev": prev, "next": next.filter(|n| n <= &today),
        "species": species, "detections": detections, "ignored": ignored, "favorites": favorites,
    })))
}

async fn days(State(app): S) -> Api<Json<Value>> {
    Ok(Json(json!({ "days": app.db.days(400)? })))
}

// ---- birds -----------------------------------------------------------------

#[derive(Deserialize)]
struct SearchQuery {
    q: Option<String>,
}

async fn search(State(app): S, Query(q): Query<SearchQuery>) -> Json<Value> {
    let needle = q.q.unwrap_or_default().trim().to_lowercase();
    if needle.len() < 2 {
        return Json(json!({ "matches": [] }));
    }
    let states = app.db.bird_states();
    let mut found: Vec<(u8, &(String, String, String, String))> = Vec::new();
    {
        let sp = app.species.read().unwrap();
        for entry in &app.names.all {
            let (sci, _, sci_l, com_l) = entry;
            let hit = if com_l.starts_with(&needle) || com_l.split(' ').any(|w| w.starts_with(&needle)) {
                Some(0)
            } else if com_l.contains(&needle) || sci_l.contains(&needle) {
                Some(2)
            } else {
                None
            };
            if let Some(rank) = hit {
                // birds expected here, or already touched by you, come first
                let near = sp.local.contains(sci) || states.contains_key(sci);
                found.push((rank + if near { 0 } else { 1 }, entry));
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0).then(a.1 .1.len().cmp(&b.1 .1.len())));
    let matches: Vec<Value> = found
        .into_iter()
        .take(8)
        .map(|(_, (sci, com, _, _))| {
            let st = states.get(sci).copied().unwrap_or_default();
            let k = kind(&app, sci, st);
            let status = if st.ignored { "ignored" } else if k == "off" { "new" } else { "listening" };
            json!({ "sci": sci, "com": com, "kind": k, "status": status, "starred": st.starred })
        })
        .collect();
    Json(json!({ "matches": matches }))
}

#[derive(Deserialize)]
struct BirdReq {
    sci: String,
    on: Option<bool>,
    starred: Option<bool>,
    ignored: Option<bool>,
    added: Option<bool>,
    seen: Option<bool>,
    skipped: Option<bool>,
}

fn check_bird(app: &App, sci: &str) -> Api<()> {
    if sci.is_empty() || sci.len() > 100 {
        return Err(bad("missing bird"));
    }
    if app.names.len() > 0 && !app.names.knows(sci) {
        return Err(bad(format!("\"{sci}\" is not a bird the model knows")));
    }
    Ok(())
}

fn change_bird(app: &Arc<App>, sci: &str, after: BirdState, text: String) -> Api<Json<screens::BirdChange>> {
    let before = app.db.bird_state(sci);
    app.db.set_bird_state(sci, after, &app::now_ts())?;
    let com = app.names.common(sci);
    if before != after {
        app.log("bird", &text.replace("{}", &com), "");
        // `state` lets every open screen show the change without asking again.
        app.publish("birds", &json!({ "sci": sci, "state": after }));
        sync_legacy_lists(app);
    }
    Ok(Json(screens::BirdChange { sci: sci.to_string(), com, before, after, kind: screens::kind_of(app, sci, after) }))
}

async fn star(State(app): S, Json(r): Json<BirdReq>) -> Api<Json<screens::BirdChange>> {
    check_bird(&app, &r.sci)?;
    let mut s = app.db.bird_state(&r.sci);
    s.starred = r.on.unwrap_or(true);
    let text = if s.starred { "You starred {}" } else { "You removed {} from favorites" };
    change_bird(&app, &r.sci, s, text.into())
}

async fn ignore(State(app): S, Json(r): Json<BirdReq>) -> Api<Json<screens::BirdChange>> {
    check_bird(&app, &r.sci)?;
    let mut s = app.db.bird_state(&r.sci);
    let on = r.on.unwrap_or(true);
    let text;
    if on {
        s.ignored = true;
        s.starred = false;
        text = "You ignored {}";
    } else {
        s.ignored = false;
        // Bringing back a bird that is not expected here means: keep it from now on.
        if kind(&app, &r.sci, BirdState::default()) == "off" {
            s.added = true;
            text = "You added {} to your birds";
        } else {
            text = "You stopped ignoring {}";
        }
    }
    change_bird(&app, &r.sci, s, text.into())
}

async fn add(State(app): S, Json(r): Json<BirdReq>) -> Api<Json<screens::BirdChange>> {
    check_bird(&app, &r.sci)?;
    let mut s = app.db.bird_state(&r.sci);
    if r.on == Some(false) {
        s.added = false;
        return change_bird(&app, &r.sci, s, "You removed {} from your added birds".into());
    }
    s.ignored = false;
    // The first UI's Add also starred the bird. In Local birds, adding it
    // changes what is saved without changing an existing favorite choice.
    let star = r.starred.unwrap_or(true);
    if star {
        s.starred = true;
    }
    if kind(&app, &r.sci, BirdState::default()) == "off" {
        s.added = true;
    }
    let text = if star { "You added {} and starred it" } else { "You added {} to your birds" };
    change_bird(&app, &r.sci, s, text.into())
}

/// Sets a bird's choices exactly; the UI uses it for Undo. A choice that is
/// left out of the request stays as it is, except the first three, which an
/// older UI always sends and which default to off.
async fn set_state(State(app): S, Json(r): Json<BirdReq>) -> Api<Json<screens::BirdChange>> {
    check_bird(&app, &r.sci)?;
    let now = app.db.bird_state(&r.sci);
    let s = BirdState {
        starred: r.starred.unwrap_or(false),
        ignored: r.ignored.unwrap_or(false),
        added: r.added.unwrap_or(false),
        seen: r.seen.unwrap_or(now.seen),
        skipped: r.skipped.unwrap_or(now.skipped),
    };
    change_bird(&app, &r.sci, s, "You undid a change to {}".into())
}

/// Web-only mode: mirror ignored/added birds into BirdNET-Pi's own list files
/// so its analysis follows the choices made here.
fn sync_legacy_lists(app: &App) {
    let dir = app.cfg().legacy.birdnet_dir;
    if dir.is_empty() {
        return;
    }
    let states = app.db.bird_states();
    let line = |sci: &String| format!("{}_{}\n", sci, app.names.common(sci));
    let mut ignored: Vec<&String> = states.iter().filter(|(_, s)| s.ignored).map(|(k, _)| k).collect();
    let mut added: Vec<&String> = states.iter().filter(|(_, s)| s.added && !s.ignored).map(|(k, _)| k).collect();
    ignored.sort();
    added.sort();
    let dir = std::path::Path::new(&dir);
    for (file, list) in [("exclude_species_list.txt", ignored), ("whitelist_species_list.txt", added)] {
        let text: String = list.into_iter().map(line).collect();
        if let Err(e) = std::fs::write(dir.join(file), text) {
            tracing::warn!("could not update {file}: {e}");
        }
    }
}

async fn delete_detection(State(app): S, Path(id): Path<i64>) -> Api<Json<Value>> {
    let Some(d) = app.db.detection(id)? else {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such detection".into()));
    };
    app.db.delete_detection(id)?;
    let clip = app.cfg().paths.clips_dir.join("By_Date").join(&d.date).join(names::safe(&d.com)).join(&d.file);
    let _ = std::fs::remove_file(&clip);
    let _ = std::fs::remove_file(format!("{}.png", clip.display()));
    app.log("detection", &format!("You deleted a {} detection from {} {}", d.com, d.date, d.time), "");
    app.publish("birds", &json!({ "deleted": id }));
    Ok(Json(json!({ "deleted": id })))
}

// ---- settings --------------------------------------------------------------

/// What the Settings page edits. Fractions travel as f64 rounded to four
/// places so the browser sees 0.7, not the nearest 32-bit float.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
struct Settings {
    site_name: String,
    place: String,
    latitude: f64,
    longitude: f64,
    threshold: f64,
    confidence: f64,
    sensitivity: f64,
    overlap: f64,
    chunk_seconds: u32,
    clip_format: String,
    clip_seconds: u32,
    notify_enabled: bool,
    notify_url: String,
    notify_favorites_only: bool,
    notify_gap_seconds: u32,
}

fn r4(v: f32) -> f64 {
    (v as f64 * 10_000.0).round() / 10_000.0
}

impl Settings {
    fn from(c: &crate::config::Config) -> Settings {
        Settings {
            site_name: c.site.name.clone(),
            place: c.location.name.clone(),
            latitude: c.location.latitude,
            longitude: c.location.longitude,
            threshold: r4(c.location.threshold),
            confidence: r4(c.detection.confidence),
            sensitivity: r4(c.detection.sensitivity),
            overlap: r4(c.detection.overlap),
            chunk_seconds: c.detection.chunk_seconds,
            clip_format: c.clips.format.clone(),
            clip_seconds: c.clips.length_seconds,
            notify_enabled: c.notifications.enabled,
            notify_url: c.notifications.url.clone(),
            notify_favorites_only: c.notifications.favorites_only,
            notify_gap_seconds: c.notifications.min_seconds_between,
        }
    }
    fn apply(&self, c: &mut crate::config::Config) {
        c.site.name = self.site_name.trim().to_string();
        c.location.name = self.place.trim().to_string();
        c.location.latitude = self.latitude;
        c.location.longitude = self.longitude;
        c.location.threshold = self.threshold as f32;
        c.detection.confidence = self.confidence as f32;
        c.detection.sensitivity = self.sensitivity as f32;
        c.detection.overlap = self.overlap as f32;
        c.detection.chunk_seconds = self.chunk_seconds;
        c.clips.format = self.clip_format.clone();
        c.clips.length_seconds = self.clip_seconds;
        c.notifications.enabled = self.notify_enabled;
        c.notifications.url = self.notify_url.trim().to_string();
        c.notifications.favorites_only = self.notify_favorites_only;
        c.notifications.min_seconds_between = self.notify_gap_seconds;
    }
}

fn settings_payload(app: &App) -> Value {
    let cfg = app.cfg();
    let sp = app.species.read().unwrap();
    json!({
        "settings": Settings::from(&cfg),
        "info": {
            "local_species": if sp.loaded { json!(sp.local.len()) } else { Value::Null },
            "known_species": app.names.len(),
            "ffmpeg": app.ffmpeg,
            "mode": if cfg.capture.enabled { "full" } else { "web-only" },
            "device": cfg.capture.device,
            "week": sp.week,
            "https": app.https.load(std::sync::atomic::Ordering::Relaxed),
            "public_url": cfg.server.public_url,
        }
    })
}

async fn get_settings(State(app): S) -> Json<Value> {
    Json(settings_payload(&app))
}

async fn put_settings(State(app): S, Json(new): Json<Settings>) -> Api<Json<Value>> {
    let old_cfg = app.cfg();
    let old = Settings::from(&old_cfg);
    let mut cfg = old_cfg.clone();
    new.apply(&mut cfg);
    if cfg.site.name.is_empty() {
        return Err(bad("The name cannot be empty"));
    }
    cfg.validate().map_err(|e| bad(e.to_string()))?;
    if cfg.clips.format != "wav" && !app.ffmpeg {
        return Err(bad("ffmpeg is not installed, so clips can only be saved as wav"));
    }
    let new = Settings::from(&cfg);
    let mut changed: Vec<&str> = Vec::new();
    let mut effects: Vec<String> = Vec::new();
    let place = new.place != old.place || new.latitude != old.latitude || new.longitude != old.longitude;
    if place {
        changed.push("location");
    }
    if new.threshold != old.threshold {
        changed.push("how common a bird must be");
    }
    if place || new.threshold != old.threshold {
        effects.push("The local bird list is rebuilt".into());
    }
    if new.confidence != old.confidence || new.sensitivity != old.sensitivity || new.overlap != old.overlap {
        changed.push("detection cutoff");
        effects.push("Applies from the next stretch of audio; past detections stay".into());
    }
    if new.chunk_seconds != old.chunk_seconds {
        changed.push("how often it checks");
        effects.push("Takes effect on the next check; nothing restarts".into());
    }
    if new.clip_format != old.clip_format || new.clip_seconds != old.clip_seconds {
        changed.push("clips");
        effects.push("New clips use the new format and length".into());
    }
    if new.notify_enabled != old.notify_enabled || new.notify_url != old.notify_url || new.notify_favorites_only != old.notify_favorites_only || new.notify_gap_seconds != old.notify_gap_seconds {
        changed.push("notifications");
    }
    if new.site_name != old.site_name {
        changed.push("name");
    }
    if changed.is_empty() {
        return Ok(Json(json!({ "changed": [], "effects": [], "saved": settings_payload(&app) })));
    }
    cfg.save(&app.cfg_path).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("Could not save settings: {e:#}")))?;
    *app.cfg.write().unwrap() = cfg;
    app.refresh_species.notify_one();
    app.log("settings", &format!("You changed {}", changed.join(", ")), &effects.join(". "));
    app.publish("settings", &json!({ "changed": changed }));
    Ok(Json(json!({ "changed": changed, "effects": effects, "saved": settings_payload(&app) })))
}

#[derive(Deserialize)]
struct PreviewQuery {
    lat: f64,
    lon: f64,
    threshold: f32,
}

/// How many birds the location model expects at a place, for the settings preview.
async fn location_preview(State(app): S, Query(q): Query<PreviewQuery>) -> Api<Json<Value>> {
    if !(-90.0..=90.0).contains(&q.lat) || !(-180.0..=180.0).contains(&q.lon) {
        return Err(bad("latitude or longitude out of range"));
    }
    let cfg = app.cfg().location;
    let week = pipeline::model_week(&cfg.week_scale, chrono::Local::now());
    let cached: Option<Vec<(String, f32)>> = {
        let sp = app.species.read().unwrap();
        (sp.loaded && sp.lat == q.lat && sp.lon == q.lon && sp.week == week).then(|| sp.scores.clone())
    };
    let scores = match cached {
        Some(s) => s,
        None => match app.worker.get() {
            Some(w) => w.species(q.lat, q.lon, week).await?,
            None => return Ok(Json(json!({ "count": Value::Null, "top": [] }))),
        },
    };
    let count = scores.iter().filter(|(_, s)| *s >= q.threshold).count();
    let top: Vec<String> = scores.iter().take(5).map(|(n, _)| app.names.common(n)).collect();
    Ok(Json(json!({ "count": count, "top": top, "week": week })))
}

// ---- activity and system ---------------------------------------------------

async fn activity(State(app): S) -> Api<Json<Value>> {
    let mut items: Vec<Value> = app.db.recent_events(80).into_iter().map(|e| json!({ "ts": e.ts, "kind": e.kind, "text": e.text, "detail": e.detail })).collect();
    for d in app.db.recent_detections(40)? {
        let article = if d.com.starts_with(|c: char| "AEIOaeio".contains(c)) && !d.com.starts_with("Eu") { "an" } else { "a" };
        items.push(json!({
            "ts": format!("{} {}", d.date, d.time), "kind": "heard",
            "text": format!("Heard {article} {}", d.com),
            "detail": format!("{}% sure · saved", (d.confidence * 100.0).round() as i64),
        }));
    }
    items.sort_by(|a, b| b["ts"].as_str().cmp(&a["ts"].as_str()));
    items.truncate(100);
    Ok(Json(json!({ "items": items })))
}

fn meminfo() -> HashMap<String, u64> {
    let mut out = HashMap::new();
    if let Ok(text) = std::fs::read_to_string("/proc/meminfo") {
        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':') {
                if let Some(n) = v.trim().split(' ').next().and_then(|n| n.parse::<u64>().ok()) {
                    out.insert(k.to_string(), n * 1024);
                }
            }
        }
    }
    out
}

fn disk(path: &std::path::Path) -> Option<(u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    // SAFETY: `c` is a valid NUL-terminated path and `s` is a properly sized, writable statvfs.
    let rc = unsafe { libc::statvfs(c.as_ptr(), &mut s) };
    (rc == 0).then(|| (s.f_blocks as u64 * s.f_frsize as u64, s.f_bavail as u64 * s.f_frsize as u64))
}

async fn system(State(app): S) -> Json<Value> {
    let cfg = app.cfg();
    let mem = meminfo();
    let get = |k: &str| mem.get(k).copied();
    let mut dir = cfg.paths.clips_dir.clone();
    while !dir.exists() {
        if !dir.pop() {
            break;
        }
    }
    let disk = disk(&dir);
    let temp = std::fs::read_to_string("/sys/class/thermal/thermal_zone0/temp").ok().and_then(|t| t.trim().parse::<f64>().ok()).map(|t| t / 1000.0);
    let load = std::fs::read_to_string("/proc/loadavg").ok().and_then(|t| t.split(' ').next().and_then(|n| n.parse::<f64>().ok()));
    let rss = std::fs::read_to_string("/proc/self/statm").ok().and_then(|t| t.split(' ').nth(1).and_then(|n| n.parse::<u64>().ok())).map(|pages| pages * 4096);
    Json(json!({
        "memory": { "total": get("MemTotal"), "available": get("MemAvailable"), "swap_total": get("SwapTotal"), "swap_free": get("SwapFree") },
        "disk": disk.map(|(total, free)| json!({ "total": total, "free": free })),
        "temperature_c": temp,
        "load": load,
        "shoebill_rss": rss,
        "paths": { "config": app.cfg_path, "birds_db": cfg.paths.birds_db, "clips": cfg.paths.clips_dir, "model": cfg.paths.model_dir },
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

async fn hearing(State(app): S, Query(q): Query<HearingQuery>) -> Response {
    let id = q.source.unwrap_or(1);
    let body = app.last_hearing.lock().unwrap().get(&id).cloned().unwrap_or_else(|| "null".into());
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

// ---- live events and audio -------------------------------------------------

async fn events(State(app): S) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(app.bus.subscribe())
        .filter_map(|m| async move { m.ok().map(|(name, data)| Ok(Event::default().event(name).data(data))) });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

#[derive(Deserialize)]
struct HearingQuery {
    source: Option<i64>,
}

#[derive(Deserialize)]
struct LiveQuery {
    source: Option<i64>,
}

/// The source a live listener will watch. Only that source's audio is
/// prepared: capture feeds a source's stream only while someone watches it.
fn live_target(app: &App, source: Option<i64>) -> Result<Arc<crate::app::SourceRuntime>, ApiError> {
    let id = source.unwrap_or(1);
    app.source_runtime(id).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no such microphone".into()))
}

async fn live(State(app): S, ws: WebSocketUpgrade, Query(q): Query<LiveQuery>) -> Response {
    match live_target(&app, q.source) {
        Ok(rt) => ws.on_upgrade(move |socket| live_socket(rt, socket)),
        Err(e) => e.into_response(),
    }
}

async fn live_socket(rt: Arc<crate::app::SourceRuntime>, mut socket: WebSocket) {
    let hello = json!({ "rate": LIVE_RATE, "format": "s16le", "channels": 1, "source": rt.id(), "source_name": rt.record.name }).to_string();
    if socket.send(Message::Text(hello.into())).await.is_err() {
        return;
    }
    let mut rx = rt.live.subscribe();
    loop {
        tokio::select! {
            frame = rx.recv() => match frame {
                Ok(bytes) => {
                    if socket.send(Message::Binary(bytes.as_ref().clone().into())).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
}

// ---- the UI ----------------------------------------------------------------

async fn static_file(State(app): S, headers: header::HeaderMap, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    // The shell is public so the sign-in page can load; an API path is never
    // answered without a session, so which endpoints exist is not revealed.
    if path.starts_with("api/") {
        return if bearer_from(&app, &headers).is_none() {
            StatusCode::UNAUTHORIZED.into_response()
        } else {
            (StatusCode::NOT_FOUND, Json(json!({ "error": "no such endpoint" }))).into_response()
        };
    }
    let (name, file) = match Assets::get(path) {
        Some(f) if !path.is_empty() => (path, Some(f)),
        _ => ("index.html", Assets::get("index.html")),
    };
    match file {
        Some(f) => {
            let mime = mime_guess::from_path(name).first_or_octet_stream();
            let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
            Response::builder()
                .header(header::CONTENT_TYPE, mime.as_ref())
                .header(header::CACHE_CONTROL, cache)
                .body(Body::from(f.data.into_owned()))
                .unwrap()
        }
        None => (StatusCode::NOT_FOUND, "The UI is not built into this binary. Run `npm run build` in web/ and rebuild.").into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tower::util::ServiceExt;

    #[test]
    fn segments_are_encoded() {
        assert_eq!(encode_segment("Australian_Magpie-82-2026-12-17-birdnet-03:44:24.mp3"), "Australian_Magpie-82-2026-12-17-birdnet-03%3A44%3A24.mp3");
        assert_eq!(encode_segment("a b/c"), "a%20b%2Fc");
    }


    // ---- sign-in ---------------------------------------------------------

    /// A world whose device has an owner: name "fella", passphrase "pancakes".
    /// The credentials are seeded before the server is built, as on a device.
    fn owned(tag: &str) -> crate::testkit::World {
        crate::testkit::world_with(tag, "fella", "pancakes")
    }

    /// Send a request as from one address, keeping the status, headers and body.
    async fn send(w: &crate::testkit::World, method: &str, path: &str, body: Option<Value>, headers: &[(&str, String)]) -> (StatusCode, header::HeaderMap, Value) {
        let mut req = Request::builder().method(method).uri(path);
        if body.is_some() {
            req = req.header(header::CONTENT_TYPE, "application/json");
        }
        for (k, v) in headers {
            req = req.header(*k, v);
        }
        let req = req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
        let resp = router(w.app.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let headers = resp.headers().clone();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, headers, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    fn cookie_of(headers: &header::HeaderMap) -> String {
        headers.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string()
    }

    #[tokio::test]
    async fn without_a_session_nothing_is_read_but_the_signin_is_reachable() {
        let w = owned("signin-closed");
        let (st, hdrs, _) = send(&w, "GET", "/api/status", None, &[]).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        assert!(hdrs.get(header::WWW_AUTHENTICATE).is_none(), "401 must never trigger the browser's native Basic modal");
        // The app shell is public: the sign-in page lives inside it, and it holds no
        // data. Everything that is data answers 401 until signed in.
        let (root, _, body) = send(&w, "GET", "/", None, &[]).await;
        assert_eq!(root, StatusCode::OK);
        assert!(body.is_null() || format!("{body}").is_empty(), "the shell is HTML, not JSON data");
        for path in ["/api/settings", "/api/species", "/api/collection", "/api/activity", "/api/system", "/api/events", "/api/live", "/clips/nothing.mp3"] {
            let (st, hdrs, _) = send(&w, "GET", path, None, &[]).await;
            assert_eq!(st, StatusCode::UNAUTHORIZED, "{path}");
            assert!(hdrs.get(header::WWW_AUTHENTICATE).is_none(), "no WWW-Authenticate on {path}");
        }
        // An unknown API path is not silently answered with the shell.
        let (status, _, _) = send(&w, "GET", "/api/does-not-exist", None, &[]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        // The session check answers 401 too, so the UI knows to show the sign-in page.
        assert_eq!(send(&w, "GET", "/api/session", None, &[]).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn signing_in_grants_a_session_cookie_that_opens_the_device() {
        let w = owned("signin-ok");
        let (status, headers, body) = send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["ok"], true);
        let cookie = cookie_of(&headers);
        assert!(cookie.starts_with("shoebill_session="));
        let set = headers.get(header::SET_COOKIE).unwrap().to_str().unwrap();
        assert!(set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("Max-Age=2592000"), "{set}");
        // Not Secure here: this listener is plain HTTP and no proxy is trusted.
        assert!(!set.contains("Secure"), "{set}");
        // The same password is never stored: the token is not derived from it.
        assert!(!cookie.contains("pancakes"));

        let (status, _, _) = send(&w, "GET", "/api/status", None, &[("cookie", cookie.clone())]).await;
        assert_eq!(status, StatusCode::OK);
        let (_, _, who) = send(&w, "GET", "/api/session", None, &[("cookie", cookie.clone())]).await;
        assert_eq!(who["user"], "fella");
    }

    #[tokio::test]
    async fn a_wrong_passphrase_is_refused_and_does_not_yield_a_cookie() {
        let w = owned("signin-wrong");
        let (status, headers, body) = send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"waffles"})), &[]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert_eq!(body["ok"], false);
        assert!(headers.get(header::SET_COOKIE).is_none());
        // A wrong name with the right passphrase is refused too.
        let (status, _, _) = send(&w, "POST", "/api/signin", Some(json!({"user":"nope","password":"pancakes"})), &[]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn guessing_fast_is_slowed_down() {
        let w = owned("signin-rate");
        for _ in 0..5 {
            let (status, _, body) = send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"x"})), &[]).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
            assert_eq!(body["wait"], 0);
        }
        let (status, headers, body) = send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"x"})), &[]).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS, "{body}");
        assert!(body["wait"].as_u64().unwrap() >= 1);
        assert!(headers.get(header::RETRY_AFTER).is_some());
    }

    #[tokio::test]
    async fn signing_out_ends_the_session() {
        let w = owned("signin-out");
        let (_, headers, _) = send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]).await;
        let cookie = cookie_of(&headers);
        assert_eq!(send(&w, "GET", "/api/status", None, &[("cookie", cookie.clone())]).await.0, StatusCode::OK);
        let (status, cleared, _) = send(&w, "POST", "/api/signout", None, &[("cookie", cookie.clone())]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(cleared.get(header::SET_COOKIE).unwrap().to_str().unwrap().contains("Max-Age=0"));
        // The old cookie is now worthless.
        assert_eq!(send(&w, "GET", "/api/status", None, &[("cookie", cookie)]).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_made_up_cookie_is_refused() {
        let w = owned("signin-forged");
        let forged = format!("shoebill_session={}", "a".repeat(64));
        assert_eq!(send(&w, "GET", "/api/status", None, &[("cookie", forged)]).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn scripts_may_still_use_basic_auth_and_get_no_cookie() {
        let w = owned("signin-basic");
        let basic = base64::engine::general_purpose::STANDARD.encode("fella:pancakes");
        let (status, headers, _) = send(&w, "GET", "/api/status", None, &[("authorization", format!("Basic {basic}"))]).await;
        assert_eq!(status, StatusCode::OK);
        assert!(headers.get(header::SET_COOKIE).is_none(), "Basic auth must not mint a session");
        let wrong = base64::engine::general_purpose::STANDARD.encode("fella:waffles");
        assert_eq!(send(&w, "GET", "/api/status", None, &[("authorization", format!("Basic {wrong}"))]).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn changing_the_passphrase_needs_the_current_one_and_locks_out_other_browsers() {
        let w = owned("signin-change");
        let sign = || send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]);
        let phone = cookie_of(&sign().await.1);
        let other_phone = cookie_of(&sign().await.1);

        // Not with Basic auth: this is an owner action from a browser.
        let basic = base64::engine::general_purpose::STANDARD.encode("fella:pancakes");
        let (status, _, _) = send(&w, "PUT", "/api/credentials", Some(json!({"user":"fella","current":"pancakes","password":"stack-of-pancakes"})), &[("authorization", format!("Basic {basic}"))]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Not with the wrong current passphrase.
        let (status, _, _) = send(&w, "PUT", "/api/credentials", Some(json!({"user":"fella","current":"waffles","password":"stack-of-pancakes"})), &[("cookie", phone.clone())]).await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        // Not with a too-short new one.
        let (status, _, _) = send(&w, "PUT", "/api/credentials", Some(json!({"user":"fella","current":"pancakes","password":"short"})), &[("cookie", phone.clone())]).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        // Right: this browser stays signed in, the other is locked out, the old passphrase is dead.
        let (status, _, body) = send(&w, "PUT", "/api/credentials", Some(json!({"user":"fella","current":"pancakes","password":"stack-of-pancakes"})), &[("cookie", phone.clone())]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["passphrase_changed"], true);
        assert_eq!(send(&w, "GET", "/api/status", None, &[("cookie", phone.clone())]).await.0, StatusCode::OK);
        assert_eq!(send(&w, "GET", "/api/status", None, &[("cookie", other_phone)]).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"stack-of-pancakes"})), &[]).await.0, StatusCode::OK);
        // Only a hash is stored.
        let stored = w.app.db.meta("signin").unwrap();
        assert!(stored.contains("pbkdf2$") && !stored.contains("stack-of-pancakes"), "{stored}");
    }

    #[tokio::test]
    async fn changing_only_the_name_keeps_every_session() {
        let w = owned("signin-rename");
        let phone = cookie_of(&send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]).await.1);
        let other = cookie_of(&send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]).await.1);
        let (status, _, body) = send(&w, "PUT", "/api/credentials", Some(json!({"user":"fella-the-younger","current":"pancakes","password":""}), ), &[("cookie", phone.clone())]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["passphrase_changed"], false);
        assert_eq!(send(&w, "GET", "/api/session", None, &[("cookie", other.clone())]).await.2["user"], "fella-the-younger");
        assert_eq!(send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[]).await.0, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn a_trusted_proxy_makes_the_cookie_secure_and_names_the_caller() {
        let w = owned("signin-proxy");
        w.app.cfg.write().unwrap().server.trusted_proxy = true;
        let (_, headers, _) = send(&w, "POST", "/api/signin", Some(json!({"user":"fella","password":"pancakes"})), &[("x-forwarded-for", "203.0.113.9, 127.0.0.1".into())]).await;
        assert!(headers.get(header::SET_COOKIE).unwrap().to_str().unwrap().contains("Secure"));
        // The log names the phone, not the proxy.
        let last = w.app.db.recent_events(1).pop().unwrap();
        assert_eq!(last.detail, "203.0.113.9");
    }

    #[tokio::test]
    async fn wifi_setup_is_for_the_owner_or_the_device_itself() {
        let w = owned("setup-gate");
        // No credentials, not from loopback: refused. (The test harness has no peer
        // address, so it is the "stranger on the LAN" case.)
        assert_eq!(send(&w, "POST", "/api/setup/start", Some(json!({})), &[]).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(send(&w, "GET", "/api/setup", None, &[]).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(send(&w, "POST", "/api/setup/stop", Some(json!({})), &[]).await.0, StatusCode::UNAUTHORIZED);
        // The owner's own credentials: allowed (it will fail to find the helper on a
        // dev box, but the gate must let it through to try).
        let basic = base64::engine::general_purpose::STANDARD.encode("fella:pancakes");
        let (status, _, _) = send(&w, "GET", "/api/setup", None, &[("authorization", format!("Basic {basic}"))]).await;
        assert_eq!(status, StatusCode::OK, "the owner may ask the setup status");
        // `/done` is public by design: it says only whether a network was joined.
        assert_eq!(send(&w, "GET", "/api/setup/done", None, &[]).await.0, StatusCode::OK);
    }

    #[tokio::test]
    async fn source_api_is_authenticated_safe_and_announces_changes() {
        let w = owned("sources-api");
        w.app.cfg.write().unwrap().capture.enabled = true;
        let basic = base64::engine::general_purpose::STANDARD.encode("fella:pancakes");
        let auth = [("authorization", format!("Basic {basic}"))];
        assert_eq!(send(&w, "GET", "/api/sources", None, &[]).await.0, StatusCode::UNAUTHORIZED);
        assert_eq!(send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true})), &[]).await.0, StatusCode::UNAUTHORIZED);

        let (status, _, list) = send(&w, "GET", "/api/sources", None, &auth).await;
        assert_eq!(status, StatusCode::OK, "{list}");
        assert_eq!(list["max_sources"], 2);
        assert_eq!(list["struggling"], false);
        assert_eq!(list["sources"].as_array().unwrap().len(), 1);
        let source = &list["sources"][0];
        let mut keys: Vec<_> = source.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["enabled", "error", "id", "kind", "level_db", "name", "ok", "removed", "silent_seconds"]);
        assert_eq!(source["name"], "This device’s microphone");
        for private in ["device", "channels", "command", "secret", "pairing_secret", "address"] {
            assert!(source.get(private).is_none(), "private field {private} leaked");
        }

        let mut events = w.app.bus.subscribe();
        let (status, _, changed) = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::OK, "{changed}");
        assert_eq!(changed["enabled"], true);
        assert!(*w.app.source1_enabled.borrow());
        assert!(w.app.db.source(1).unwrap().unwrap().enabled);
        assert!(w.app.cfg().capture.enabled, "source control must not rewrite global full/web-only mode");
        let (_, data) = std::iter::from_fn(|| events.try_recv().ok()).find(|(name, _)| name == "source").expect("source SSE");
        let announced: Value = serde_json::from_str(&data).unwrap();
        assert_eq!(announced, changed);
        assert!(announced.get("command").is_none());

        let (status, _, _) = send(&w, "PUT", "/api/sources/999", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _, _) = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true,"command":"secret"})), &auth).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
        w.app.db.set_source_removed_for_test(1, true);
        let (status, _, _) = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":false})), &auth).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    /// SB-6: turning on one more microphone than the device can listen to is
    /// refused with the plain message. Enabling a source that is already on
    /// stays allowed.
    #[tokio::test]
    async fn more_than_the_limit_is_refused_in_plain_words() {
        let w = crate::testkit::empty("sources-limit");
        w.app.cfg.write().unwrap().capture.enabled = true;
        let basic = base64::engine::general_purpose::STANDARD.encode("fella:pancakes");
        let auth = [("authorization", format!("Basic {basic}"))];
        crate::testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, false);
        crate::testkit::add_command_source(&w, 3, "Back fence", "cmd-b", 1, false);

        // Two microphones may listen together.
        let (status, _, body) = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, _, body) = send(&w, "PUT", "/api/sources/2", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // Repeating "on" for a source that is on is not a third microphone.
        let (status, _, body) = send(&w, "PUT", "/api/sources/2", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        // A third is refused, with the plain message on the screen.
        let (status, _, body) = send(&w, "PUT", "/api/sources/3", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"], "This device can listen to 2 microphones at once. Turn one off to use this one.");
        assert!(!w.app.db.source(3).unwrap().unwrap().enabled);
        // Turning one off makes room.
        let _ = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":false})), &auth).await;
        let (status, _, body) = send(&w, "PUT", "/api/sources/3", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert!(w.app.db.source(3).unwrap().unwrap().enabled);
        assert!(*w.app.source_runtime(3).unwrap().enabled.borrow(), "the runtime switch follows the saved one");
    }

    /// Two microphones switched on at the same instant: the updates are
    /// serialized, and only one of them may win.
    #[tokio::test]
    async fn concurrent_enables_are_serialized_and_limited() {
        let w = crate::testkit::empty("sources-race");
        w.app.cfg.write().unwrap().capture.enabled = true;
        crate::testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, false);
        crate::testkit::add_command_source(&w, 3, "Back fence", "cmd-b", 1, false);
        let _ = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true})), &[]).await;
        let first_app = w.app.clone();
        let second_app = w.app.clone();
        let first = tokio::spawn(async move { screens::set_source_on(first_app, 2).await });
        let second = tokio::spawn(async move { screens::set_source_on(second_app, 3).await });
        let (a, b) = tokio::join!(first, second);
        let outcomes: Vec<bool> = [a.unwrap().is_ok(), b.unwrap().is_ok()].into();
        assert_eq!(outcomes.iter().filter(|ok| **ok).count(), 1, "only one enable fits beside source 1: {outcomes:?}");
        let enabled = w.app.db.sources().unwrap().iter().filter(|s| s.enabled).count();
        assert_eq!(enabled, 2);
    }

    /// SB-14: the live audio socket names the source it watches, and only a
    /// source that exists can be watched. Hearing snapshots are kept per
    /// source (SB-26).
    #[tokio::test]
    async fn live_and_hearing_follow_the_asked_source() {
        let w = crate::testkit::empty("live-source");
        crate::testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, true);
        assert_eq!(live_target(&w.app, None).unwrap().id(), 1, "no source named means source 1");
        assert_eq!(live_target(&w.app, Some(2)).unwrap().id(), 2);
        assert_eq!(live_target(&w.app, Some(999)).err().map(|e| e.0), Some(StatusCode::NOT_FOUND));

        let hearing = json!({"source": 2, "ts": "x", "slices": []}).to_string();
        w.app.last_hearing.lock().unwrap().insert(2, hearing.clone());
        let (status, _, body) = send(&w, "GET", "/api/hearing?source=2", None, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["source"], 2);
        let (_, _, body) = send(&w, "GET", "/api/hearing", None, &[]).await;
        assert!(body.is_null(), "a source with nothing heard yet answers null: {body}");
    }

    /// SB-42: detection responses name the microphones that heard them.
    /// A detection saved before microphones were recorded shows the built-in.
    #[tokio::test]
    async fn detections_name_their_microphones() {
        let w = crate::testkit::empty("heard-by");
        crate::testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, false);
        let id = w.app.db.insert_detection(&crate::testkit::det("2026-12-17", "12:00:00", crate::testkit::FINCH, "House Finch", 0.9)).unwrap();
        w.app.db.link_detection_source(id, 2, 0.88).unwrap();
        let id2 = w.app.db.insert_detection(&crate::testkit::det("2026-12-17", "12:30:00", crate::testkit::OWL, "Great Horned Owl", 0.8)).unwrap();
        let (status, _, body) = send(&w, "GET", &format!("/api/detections/{id}"), None, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["heard_by"], json!(["Garden"]));
        let (_, _, body) = send(&w, "GET", &format!("/api/detections/{id2}"), None, &[]).await;
        assert_eq!(body["heard_by"], json!(["This device\u{2019}s microphone"]), "no link means the built-in microphone");
        // A bird's card and its list of detections carry the names too.
        let (_, _, body) = send(&w, "GET", &format!("/api/birds/detections?sci={}", crate::testkit::FINCH.replace(' ', "%20")), None, &[]).await;
        assert_eq!(body["detections"][0]["heard_by"], json!(["Garden"]));
        let (_, _, body) = send(&w, "GET", &format!("/api/birds/card?sci={}", crate::testkit::OWL.replace(' ', "%20")), None, &[]).await;
        assert_eq!(body["recent"][0]["heard_by"], json!(["This device\u{2019}s microphone"]));
    }

    /// SB-22: when the scoring time multiplied by the sources passes 80% of
    /// the chunk, the Microphones page says the device is struggling.
    #[tokio::test]
    async fn the_device_says_when_it_cannot_keep_up() {
        let w = crate::testkit::empty("struggling");
        w.app.cfg.write().unwrap().capture.enabled = true;
        crate::testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, true);
        let (status, _, _) = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true})), &[]).await;
        assert_eq!(status, StatusCode::OK);
        let (sources, _) = {
            let out = screens::build_sources(&w.app).unwrap();
            let flag = out.struggling;
            drop(out);
            let mut st = w.app.status.lock().unwrap();
            st.last_score_ms = 7_000; // 7 s x 2 = 14 s of the 15 s chunk budget
            (flag, ())
        };
        assert!(!sources, "half the chunk budget is fine");
        let out = screens::build_sources(&w.app).unwrap();
        assert!(out.struggling, "14 s of scoring in a 15 s chunk is past 80% of the budget");
        // one microphone alone does not struggle at the same speed
        let _ = send(&w, "PUT", "/api/sources/2", Some(json!({"enabled":false})), &[]).await;
        let out = screens::build_sources(&w.app).unwrap();
        assert!(!out.struggling, "7 s of one microphone is inside the budget");
    }

    #[tokio::test]
    async fn source_switch_is_unavailable_while_only_showing_saved_detections() {
        let w = owned("sources-web-only");
        let basic = base64::engine::general_purpose::STANDARD.encode("fella:pancakes");
        let auth = [("authorization", format!("Basic {basic}"))];
        let (status, _, _) = send(&w, "PUT", "/api/sources/1", Some(json!({"enabled":true})), &auth).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(!*w.app.source1_enabled.borrow());
        assert!(!w.app.db.source(1).unwrap().unwrap().enabled);
    }

    #[tokio::test]
    async fn intentional_source_off_is_quiet_in_status() {
        let w = crate::testkit::empty("sources-off-status");
        w.app.cfg.write().unwrap().capture.enabled = true;
        let rt = w.app.source_runtime(1).unwrap();
        {
            let mut st = rt.status.lock().unwrap();
            st.ok = true;
            st.error = "old failure".into();
            st.last_audio = Some(std::time::Instant::now());
        }
        let (status, _, body) = send(&w, "GET", "/api/status", None, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["mode"], "full");
        assert_eq!(body["capture"]["enabled"], false);
        assert_eq!(body["capture"]["ok"], false);
        assert_eq!(body["capture"]["error"], "");
        assert_eq!(body["capture"]["silent_seconds"], Value::Null);
        assert_eq!(body["sources"][0]["enabled"], false);
        assert_eq!(body["problem"], "");
        assert_eq!(body["listening"], false);
    }

    /// SB-40: whatever else changes, the `capture` block keeps its keys and
    /// reports source 1, so nothing breaks part-way through the work.
    #[tokio::test]
    async fn status_capture_keeps_its_shape_and_reports_source_one() {
        let w = crate::testkit::empty("capture-shape");
        w.app.cfg.write().unwrap().capture.enabled = true;
        let rt = w.app.source_runtime(1).unwrap();
        {
            let mut st = rt.status.lock().unwrap();
            st.ok = true;
            st.last_audio = Some(std::time::Instant::now());
            st.level_db = -31.0;
        }
        rt.enabled.send_replace(true);
        let (status, _, body) = send(&w, "GET", "/api/status", None, &[]).await;
        assert_eq!(status, StatusCode::OK);
        let capture = body["capture"].as_object().unwrap();
        let mut keys: Vec<_> = capture.keys().map(String::as_str).collect();
        keys.sort_unstable();
        assert_eq!(keys, ["device", "enabled", "error", "level_db", "ok", "silent_seconds"]);
        assert_eq!(capture["enabled"], true);
        assert_eq!(capture["ok"], true);
        assert_eq!(capture["level_db"], -31.0, "the block reports source 1's level");
        assert_eq!(capture["device"], "default", "and source 1's device");
        // A second microphone running does not leak into the capture block.
        let second = crate::testkit::add_command_source(&w, 2, "Garden", "exec cat /dev/zero", 1, true);
        let rt2 = w.app.source_runtime(second).unwrap();
        rt2.enabled.send_replace(true);
        {
            let mut st = rt2.status.lock().unwrap();
            st.ok = true;
            st.level_db = -3.0;
            st.error = "not used here".into();
        }
        let (_, _, body) = send(&w, "GET", "/api/status", None, &[]).await;
        assert_eq!(body["capture"]["level_db"], -31.0);
        assert_eq!(body["capture"]["error"], "");
        assert_eq!(body["sources"].as_array().unwrap().len(), 2);
        // Skipped audio is counted per source beside the total (SB-21).
        rt2.status.lock().unwrap().dropped_chunks = 4;
        w.app.status.lock().unwrap().dropped_chunks = 4;
        let (_, _, body) = send(&w, "GET", "/api/status", None, &[]).await;
        assert_eq!(body["pipeline"]["dropped_chunks"], 4);
        assert_eq!(body["pipeline"]["dropped_by_source"]["2"], 4);
        assert_eq!(body["pipeline"]["dropped_by_source"]["1"], 0);
    }

    #[tokio::test]
    async fn a_second_source_can_make_the_device_listening_while_the_builtin_is_off() {
        let w = crate::testkit::empty("second-source-listening");
        w.app.cfg.write().unwrap().capture.enabled = true;
        let second = crate::testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, true);
        let rt2 = w.app.source_runtime(second).unwrap();
        rt2.enabled.send_replace(true);
        {
            let mut st = rt2.status.lock().unwrap();
            st.ok = true;
            st.last_audio = Some(std::time::Instant::now());
        }
        w.app.status.lock().unwrap().worker_ok = true;
        let (status, _, body) = send(&w, "GET", "/api/status", None, &[]).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["capture"]["enabled"], false, "source 1 remains off in its own block");
        assert_eq!(body["sources"][1]["ok"], true);
        assert_eq!(body["listening"], true, "the healthy second source counts as listening");
    }

    #[tokio::test]
    async fn without_a_passphrase_anyone_may_use_the_device() {
        let w = crate::testkit::world_with("signin-open", "", "");
        assert_eq!(send(&w, "GET", "/api/status", None, &[]).await.0, StatusCode::OK);
    }
}
