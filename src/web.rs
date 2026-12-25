//! HTTP: the JSON API, live events, live audio, clips and the embedded UI.
//!
//! The newer screens (Species, Timeline, Collection, Stats, Local birds) get
//! their data from `web/screens.rs`, where every response is a named struct.

mod screens;

use crate::app::{self, App, LIVE_RATE};
use crate::db::{BirdState, Detection};
use crate::{names, pipeline};
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, Request, State};
use axum::http::{header, HeaderValue, StatusCode, Uri};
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
use std::sync::Arc;
use tokio_stream::wrappers::BroadcastStream;
use tower_http::services::ServeDir;

#[derive(rust_embed::RustEmbed)]
#[folder = "web/dist"]
struct Assets;

type S = State<Arc<App>>;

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
        .route("/api/location/preview", get(location_preview))
        .route("/api/activity", get(activity))
        .route("/api/system", get(system))
        .route("/api/hearing", get(hearing))
        .route("/api/events", get(events))
        .route("/api/live", get(live))
        .nest_service("/clips", ServeDir::new(clips))
        .fallback(static_file)
        .layer(axum::middleware::from_fn_with_state(app.clone(), auth))
        .with_state(app)
}

// ---- login -----------------------------------------------------------------

fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as usize;
    }
    diff == 0
}

/// Basic authentication, plus a session cookie so that requests which cannot
/// carry the Authorization header (WebSockets in some browsers) still pass.
async fn auth(State(app): S, req: Request, next: Next) -> Response {
    let (user, password) = {
        let c = app.cfg.read().unwrap();
        (c.auth.user.clone(), c.auth.password.clone())
    };
    if password.is_empty() {
        return next.run(req).await;
    }
    let cookie = format!("shoebill_session={}", app.session);
    let has_cookie = req
        .headers()
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .any(|c| same(c.trim(), &cookie));
    if has_cookie {
        return next.run(req).await;
    }
    let basic_ok = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Basic "))
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b.trim()).ok())
        .and_then(|b| String::from_utf8(b).ok())
        .map(|creds| match creds.split_once(':') {
            Some((u, p)) => same(u, &user) & same(p, &password),
            None => false,
        })
        .unwrap_or(false);
    if basic_ok {
        let secure = if req.extensions().get::<crate::tls::OverTls>().is_some() { "; Secure" } else { "" };
        let mut resp = next.run(req).await;
        if let Ok(v) = HeaderValue::from_str(&format!("{cookie}; Path=/; HttpOnly; SameSite=Lax{secure}")) {
            resp.headers_mut().append(header::SET_COOKIE, v);
        }
        return resp;
    }
    (StatusCode::UNAUTHORIZED, [(header::WWW_AUTHENTICATE, "Basic realm=\"shoebill\"")], "Login required").into_response()
}

// ---- helpers ---------------------------------------------------------------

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
    let silent_for = st.last_audio.map(|t| t.elapsed().as_secs());
    let (local, species_error, loaded) = {
        let sp = app.species.read().unwrap();
        (sp.local.len(), sp.error.clone(), sp.loaded)
    };
    let full = cfg.capture.enabled;
    let hearing_audio = st.capture_ok && silent_for.map(|s| s < 5).unwrap_or(false);
    let listening = full && hearing_audio && st.worker_ok && loaded;
    let problem = if !full {
        String::new()
    } else if !hearing_audio {
        if st.capture_error.is_empty() { "Waiting for the microphone".to_string() } else { format!("Microphone: {}", st.capture_error) }
    } else if !st.worker_ok {
        if st.worker_error.is_empty() { "The bird model is still loading".to_string() } else { format!("Bird model: {}", st.worker_error) }
    } else if !loaded {
        if species_error.is_empty() { "Building the local bird list".to_string() } else { format!("Local bird list: {species_error}") }
    } else {
        String::new()
    };
    Json(json!({
        "site": cfg.site.name,
        "version": env!("CARGO_PKG_VERSION"),
        "mode": if full { "full" } else { "web-only" },
        "listening": listening,
        "problem": problem,
        "place": cfg.location.name,
        "local_species": local,
        "capture": { "enabled": full, "ok": st.capture_ok, "device": cfg.capture.device, "error": st.capture_error,
                     "level_db": st.level_db, "silent_seconds": silent_for },
        "worker": { "enabled": cfg.worker.enabled, "ok": st.worker_ok, "runtime": st.worker_runtime, "error": st.worker_error,
                    "last_score_ms": st.last_score_ms, "peak_mb": st.worker_peak_mb, "xnnpack": cfg.worker.xnnpack },
        "pipeline": { "last_chunk": st.last_chunk, "chunks": st.chunks, "dropped_chunks": st.dropped_chunks,
                      "chunk_seconds": cfg.detection.chunk_seconds },
        "live": cfg.live.enabled && full,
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

async fn hearing(State(app): S) -> Response {
    let body = app.last_hearing.lock().unwrap().clone().unwrap_or_else(|| "null".into());
    ([(header::CONTENT_TYPE, "application/json")], body).into_response()
}

// ---- live events and audio -------------------------------------------------

async fn events(State(app): S) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let stream = BroadcastStream::new(app.bus.subscribe())
        .filter_map(|m| async move { m.ok().map(|(name, data)| Ok(Event::default().event(name).data(data))) });
    Sse::new(stream).keep_alive(KeepAlive::default())
}

async fn live(State(app): S, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| live_socket(app, socket))
}

async fn live_socket(app: Arc<App>, mut socket: WebSocket) {
    let hello = json!({ "rate": LIVE_RATE, "format": "s16le", "channels": 1 }).to_string();
    if socket.send(Message::Text(hello.into())).await.is_err() {
        return;
    }
    let mut rx = app.live.subscribe();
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

async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if path.starts_with("api/") {
        return (StatusCode::NOT_FOUND, Json(json!({ "error": "no such endpoint" }))).into_response();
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

    #[test]
    fn segments_are_encoded() {
        assert_eq!(encode_segment("Australian_Magpie-82-2026-12-17-birdnet-03:44:24.mp3"), "Australian_Magpie-82-2026-12-17-birdnet-03%3A44%3A24.mp3");
        assert_eq!(encode_segment("a b/c"), "a%20b%2Fc");
    }

    #[test]
    fn constant_time_compare() {
        assert!(same("abc", "abc"));
        assert!(!same("abc", "abd"));
        assert!(!same("abc", "abcd"));
        assert!(!same("", "a"));
    }
}
