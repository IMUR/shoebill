//! The data behind the Species, Timeline, Collection and Stats screens, and
//! the Local birds page in Settings.
//!
//! Every response here is a named struct, and the same structs are written out
//! as TypeScript into `web/src/lib/api/` whenever `cargo test` runs, so the UI
//! and the server cannot drift apart. After changing a struct, run
//! `cargo test` and commit the regenerated files.
//!
//! Rules that hold for every screen:
//!   - an ignored bird is left out of every list and every count, except the
//!     Ignored list itself and its own bird card;
//!   - dates are `YYYY-MM-DD`, times `HH:MM:SS`, both in the device's time zone;
//!   - no sentence meant for the reader is built here. The UI words things.
//!
//! Each handler is a thin wrapper around a `build_*` function that takes
//! "today" as an argument, so the tests can pin the date. The wrapper runs it
//! on a blocking thread: some of these read a lot of rows, and the threads
//! that carry the microphone audio must never wait for that.

use super::{bad, check_bird, clip_url, kind, valid_date, Api, ApiError, BirdReq, S};
use crate::app::{self, App};
use crate::db::{BirdState, Detection, SourceRecord, SpeciesSummary};
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::Json;
use chrono::{Datelike, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Most rows in the "when each bird is heard" and "most heard" charts.
const CHART_BIRDS: usize = 8;

/// The name shown when a detection was saved before microphones were
/// recorded, or when source 1's row is somehow missing.
pub(crate) const BUILTIN_FALLBACK: &str = "This device\u{2019}s microphone";

// ---- shared shapes ---------------------------------------------------------

/// Where a bird stands against the list of birds expected at your location.
/// `local`: on the list. `added`: not on it, but you added it. `off`: neither,
/// so it is heard but not saved. `any`: there is no list, nothing is filtered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub enum Kind {
    Local,
    Added,
    Off,
    Any,
}

pub(super) fn kind_of(app: &App, sci: &str, state: BirdState) -> Kind {
    match kind(app, sci, state) {
        "local" => Kind::Local,
        "added" => Kind::Added,
        "off" => Kind::Off,
        _ => Kind::Any,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct When {
    pub date: String,
    pub time: String,
}

/// A bird and how many times it was heard in whatever the list is about.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BirdCount {
    pub sci: String,
    pub com: String,
    pub count: u32,
}

/// A bird and how often it was heard in each hour of the day.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct HourRow {
    pub sci: String,
    pub com: String,
    pub total: u32,
    /// Always 24 numbers: midnight to 1 am first.
    pub hours: Vec<u32>,
}

/// One saved detection. `clip` is the address of its recording. `heard_by`
/// names the microphones that heard it, best confidence first; a detection
/// saved before microphones were recorded shows the built-in microphone.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export, rename = "Detection"))]
pub struct DetectionOut {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub date: String,
    pub time: String,
    pub sci: String,
    pub com: String,
    /// 0 to 1.
    pub confidence: f64,
    pub cutoff: f64,
    pub sens: f64,
    pub file: String,
    pub clip: String,
    pub heard_by: Vec<String>,
}

impl From<&Detection> for DetectionOut {
    fn from(d: &Detection) -> Self {
        DetectionOut {
            id: d.id,
            date: d.date.clone(),
            time: d.time.clone(),
            sci: d.sci.clone(),
            com: d.com.clone(),
            confidence: d.confidence,
            cutoff: d.cutoff,
            sens: d.sens,
            file: d.file.clone(),
            clip: clip_url(d),
            heard_by: Vec::new(),
        }
    }
}

/// A detection response with the microphones that heard it (SB-42).
pub(crate) fn detection_out(app: &App, d: &Detection) -> DetectionOut {
    let mut out = DetectionOut::from(d);
    out.heard_by = app.db.heard_by(d.id).unwrap_or_else(|_| vec![BUILTIN_FALLBACK.to_string()]);
    out
}

/// The answer to star, ignore, add, seen, skip and the Undo call.
/// To undo, send `before` back to `PUT /api/birds/state` with the same `sci`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BirdChange {
    pub sci: String,
    pub com: String,
    pub before: BirdState,
    pub after: BirdState,
    pub kind: Kind,
}

// ---- helpers ---------------------------------------------------------------

struct Birds {
    states: HashMap<String, BirdState>,
    summaries: Arc<Vec<SpeciesSummary>>,
}

impl Birds {
    fn load(app: &App) -> Api<Birds> {
        Ok(Birds { states: app.db.bird_states(), summaries: app.db.species_summaries()? })
    }
    fn state(&self, sci: &str) -> BirdState {
        self.states.get(sci).copied().unwrap_or_default()
    }
    fn ignored(&self, sci: &str) -> bool {
        self.state(sci).ignored
    }
    /// Saved birds that are not ignored.
    fn shown(&self) -> impl Iterator<Item = &SpeciesSummary> {
        self.summaries.iter().filter(|b| !self.ignored(&b.sci))
    }
    fn summary(&self, sci: &str) -> Option<&SpeciesSummary> {
        self.summaries.iter().find(|b| b.sci == sci)
    }
    /// New birds waiting to be confirmed, newest first.
    fn queue(&self, since: &str) -> Vec<&SpeciesSummary> {
        if since.is_empty() {
            return Vec::new();
        }
        let mut q: Vec<&SpeciesSummary> = self
            .shown()
            .filter(|b| {
                let s = self.state(&b.sci);
                b.first_date.as_str() >= since && !s.seen && !s.skipped
            })
            .collect();
        q.sort_by(|a, b| b.first_date.cmp(&a.first_date).then_with(|| a.com.cmp(&b.com)));
        q
    }
}

fn queue_count(app: &App) -> u32 {
    match Birds::load(app) {
        Ok(b) => b.queue(&app.db.queue_since()).len() as u32,
        Err(_) => 0,
    }
}

fn parse_date(s: &str) -> Api<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|_| bad("date must look like 2026-12-17"))
}

fn fmt(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn not_found(msg: &str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, msg.into())
}

/// Run `build` on a blocking thread and answer with what it returns.
async fn off_thread<T, F>(app: Arc<App>, build: F) -> Api<Json<T>>
where
    T: Send + 'static,
    F: FnOnce(&App) -> Api<T> + Send + 'static,
{
    match tokio::task::spawn_blocking(move || build(&app)).await {
        Ok(result) => result.map(Json),
        Err(e) => Err(ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("the request did not finish: {e}"))),
    }
}

/// How many new birds are waiting, for the number on the Collection menu item.
pub(super) async fn queue_count_off_thread(app: Arc<App>) -> u32 {
    tokio::task::spawn_blocking(move || queue_count(&app)).await.unwrap_or(0)
}

// ---- microphones -------------------------------------------------------------

/// The safe, public view of a source. `SourceRecord` also holds the capture
/// command (and may later hold secrets); none of those fields cross the API.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SourceOut {
    #[cfg_attr(test, ts(type = "number"))]
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub enabled: bool,
    pub ok: bool,
    pub error: String,
    pub level_db: f32,
    pub silent_seconds: Option<u32>,
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SourcesOut {
    pub sources: Vec<SourceOut>,
    pub max_sources: u8,
    pub struggling: bool,
}

pub(crate) fn source_snapshot(app: &App, source: &SourceRecord) -> Option<SourceOut> {
    let rt = app.source_runtime(source.id)?;
    let mut out = SourceOut {
        id: source.id,
        kind: source.kind.clone(),
        name: source.name.clone(),
        enabled: *rt.enabled.borrow(),
        ok: false,
        error: String::new(),
        level_db: -96.0,
        silent_seconds: None,
        removed: source.removed,
    };
    if out.enabled && !out.removed {
        let st = rt.status.lock().unwrap();
        out.ok = st.ok;
        out.error = st.error.clone();
        out.level_db = st.level_db;
        out.silent_seconds = st.last_audio.map(|t| t.elapsed().as_secs().min(u32::MAX as u64) as u32);
    }
    Some(out)
}

pub(super) fn source_out(app: &App, source: &SourceRecord) -> SourceOut {
    source_snapshot(app, source).unwrap_or(SourceOut {
        id: source.id,
        kind: source.kind.clone(),
        name: source.name.clone(),
        enabled: source.enabled,
        ok: false,
        error: String::new(),
        level_db: -96.0,
        silent_seconds: None,
        removed: source.removed,
    })
}

/// SB-22: the last scoring time multiplied by the sources against 80% of the
/// chunk length.
pub(crate) fn is_struggling(app: &App, enabled: usize) -> bool {
    if enabled == 0 {
        return false;
    }
    let (ms, chunk) = {
        let st = app.status.lock().unwrap();
        (st.last_score_ms, app.cfg().detection.chunk_seconds as u64)
    };
    ms.saturating_mul(enabled as u64) * 5 > chunk * 1000 * 4
}

pub(super) fn build_sources(app: &App) -> Api<SourcesOut> {
    let sources = app
        .db
        .sources()?
        .iter()
        .filter(|s| !s.removed)
        .map(|s| source_out(app, s))
        .collect::<Vec<_>>();
    let enabled = sources.iter().filter(|s| s.enabled).count();
    let max_sources = app.cfg().detection.max_sources;
    Ok(SourcesOut { sources, max_sources, struggling: is_struggling(app, enabled) })
}

pub(super) async fn sources(State(app): S) -> Api<Json<SourcesOut>> {
    Ok(Json(build_sources(&app)?))
}

/// Turn a microphone on, as the concurrency test does from two tasks at once.
#[cfg(test)]
pub(super) async fn set_source_on(app: Arc<App>, id: i64) -> Api<Json<SourceOut>> {
    set_source(State(app), Path(id), Json(SourceUpdate { enabled: true })).await
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceUpdate {
    enabled: bool,
}

/// Turn one microphone on or off immediately. Database first, then the
/// capture watcher, then the announcement to every open screen.
pub(super) async fn set_source(State(app): S, Path(id): Path<i64>, Json(update): Json<SourceUpdate>) -> Api<Json<SourceOut>> {
    let _guard = app.source_update.lock().await;
    if !app.cfg().capture.enabled {
        return Err(bad("Listening is not available while this device is only showing saved detections"));
    }
    let Some(source) = app.db.source(id)? else {
        return Err(not_found("no such microphone"));
    };
    if source.removed {
        return Err(not_found("no such microphone"));
    }
    if update.enabled {
        // A device listens to at most `detection.max_sources` microphones at
        // once (SB-6). Counting excludes the one being turned on, so a
        // repeated "on" for an on source stays allowed.
        let already = app.db.sources()?.iter().filter(|s| !s.removed && s.enabled && s.id != id).count();
        let max = app.cfg().detection.max_sources as usize;
        if already >= max {
            return Err(ApiError(
                StatusCode::CONFLICT,
                format!("This device can listen to {} microphone{} at once. Turn one off to use this one.", max, if max == 1 { "" } else { "s" }),
            ));
        }
    }
    if !app.db.set_source_enabled(id, update.enabled)? {
        return Err(not_found("no such microphone"));
    }
    if let Some(rt) = app.source_runtime(id) {
        rt.enabled.send_replace(update.enabled);
    }
    if id == 1 {
        app.source1_enabled.send_replace(update.enabled);
    }
    let source = app.db.source(id)?.ok_or_else(|| not_found("no such microphone"))?;
    let out = source_out(&app, &source);
    app.publish("source", &out);
    Ok(Json(out))
}

// ---- Species: the Activity tab -----------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SpeciesRow {
    pub sci: String,
    pub com: String,
    pub kind: Kind,
    pub starred: bool,
    /// Times saved, over all days.
    pub count: u32,
    pub last: When,
}

/// `GET /api/species`: every saved bird that is not ignored, most recently
/// heard first. The UI re-sorts and filters to favorites on its own.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct SpeciesList {
    pub today: String,
    pub favorites: u32,
    pub birds: Vec<SpeciesRow>,
}

pub(super) fn build_species(app: &App, today: &str) -> Api<SpeciesList> {
    let b = Birds::load(app)?;
    let mut birds: Vec<SpeciesRow> = b
        .shown()
        .map(|s| {
            let st = b.state(&s.sci);
            SpeciesRow {
                sci: s.sci.clone(),
                com: s.com.clone(),
                kind: kind_of(app, &s.sci, st),
                starred: st.starred,
                count: s.count,
                last: When { date: s.last_date.clone(), time: s.last_time.clone() },
            }
        })
        .collect();
    birds.sort_by(|x, y| (&y.last.date, &y.last.time).cmp(&(&x.last.date, &x.last.time)).then_with(|| x.com.cmp(&y.com)));
    let favorites = birds.iter().filter(|r| r.starred).count() as u32;
    Ok(SpeciesList { today: today.to_string(), favorites, birds })
}

pub(super) async fn species(State(app): S) -> Api<Json<SpeciesList>> {
    off_thread(app, |app| build_species(app, &app::today())).await
}

// ---- Species: the Ignored tab ------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct IgnoredRow {
    pub sci: String,
    pub com: String,
    pub kind: Kind,
    /// True: you ignored it. False: it is left out only because it is not
    /// expected at your location; un-ignoring it adds it to your birds.
    pub explicit: bool,
    /// Times heard and not saved in the last 30 days.
    pub count: u32,
    /// The last time it was heard, saved or not.
    pub last: Option<When>,
}

/// `GET /api/species/ignored`: birds you ignored, by name, then birds heard in
/// the last 30 days that are not expected here, most recent first.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct IgnoredList {
    pub birds: Vec<IgnoredRow>,
}

pub(super) fn build_ignored(app: &App) -> Api<IgnoredList> {
    let b = Birds::load(app)?;
    let rejections = app.db.rejection_summaries()?;
    let mut birds: Vec<IgnoredRow> = Vec::new();

    let mut explicit: Vec<(&String, &BirdState)> = b.states.iter().filter(|(_, s)| s.ignored).collect();
    explicit.sort_by_key(|(sci, _)| app.names.common(sci).to_lowercase());
    for (sci, st) in explicit {
        let hits: Vec<_> = rejections.iter().filter(|r| &r.sci == sci).collect();
        let saved = b.summary(sci).map(|s| (s.last_date.clone(), s.last_time.clone()));
        let last = hits.iter().map(|r| (r.last_date.clone(), r.last_time.clone())).chain(saved).max();
        birds.push(IgnoredRow {
            sci: sci.clone(),
            com: app.names.common(sci),
            kind: kind_of(app, sci, *st),
            explicit: true,
            count: hits.iter().map(|r| r.count).sum(),
            last: last.map(|(date, time)| When { date, time }),
        });
    }

    let mut off: Vec<IgnoredRow> = Vec::new();
    for r in rejections.iter().filter(|r| r.reason == "not_local") {
        let st = b.state(&r.sci);
        let k = kind_of(app, &r.sci, st);
        // Skip birds handled above, birds you added since, and birds the
        // location list has since taken in: they would be saved now.
        if st.ignored || st.added || k == Kind::Local {
            continue;
        }
        off.push(IgnoredRow {
            sci: r.sci.clone(),
            com: r.com.clone(),
            kind: k,
            explicit: false,
            count: r.count,
            last: Some(When { date: r.last_date.clone(), time: r.last_time.clone() }),
        });
    }
    off.sort_by(|x, y| {
        let key = |r: &IgnoredRow| r.last.as_ref().map(|w| (w.date.clone(), w.time.clone()));
        key(y).cmp(&key(x)).then_with(|| x.com.cmp(&y.com))
    });
    birds.extend(off);
    Ok(IgnoredList { birds })
}

pub(super) async fn ignored(State(app): S) -> Api<Json<IgnoredList>> {
    off_thread(app, build_ignored).await
}

// ---- one bird's detections ---------------------------------------------------

#[derive(Deserialize)]
pub(super) struct BirdQuery {
    sci: String,
    limit: Option<u32>,
    offset: Option<u32>,
}

/// `GET /api/birds/detections?sci=&limit=&offset=`: one bird's detections,
/// newest first. `limit` defaults to 6 and stops at 100.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BirdDetections {
    pub sci: String,
    /// All of this bird's detections, not only the ones returned.
    pub total: u32,
    pub detections: Vec<DetectionOut>,
}

pub(super) fn build_bird_detections(app: &App, sci: &str, limit: u32, offset: u32) -> Api<BirdDetections> {
    if sci.is_empty() {
        return Err(bad("missing bird"));
    }
    let total = app.db.species_summaries()?.iter().find(|b| b.sci == sci).map(|b| b.count).unwrap_or(0);
    let rows = app.db.bird_detections(sci, limit.clamp(1, 100), offset)?;
    Ok(BirdDetections { sci: sci.to_string(), total, detections: rows.iter().map(|d| detection_out(app, d)).collect() })
}

pub(super) async fn bird_detections(State(app): S, Query(q): Query<BirdQuery>) -> Api<Json<BirdDetections>> {
    off_thread(app, move |app| build_bird_detections(app, q.sci.trim(), q.limit.unwrap_or(6), q.offset.unwrap_or(0))).await
}

/// `GET /api/detections/{id}`: one saved detection, for a page opened from
/// a link or after a reload.
pub(super) async fn detection(State(app): S, Path(id): Path<i64>) -> Api<Json<DetectionOut>> {
    off_thread(app, move |app| match app.db.detection(id)? {
        Some(d) => Ok(detection_out(app, &d)),
        None => Err(not_found("no such detection")),
    })
    .await
}

// ---- Timeline ----------------------------------------------------------------

/// Turn per-bird, per-hour counts into rows, leaving out ignored birds.
/// Most-heard bird first.
fn hour_rows(b: &Birds, counts: Vec<crate::db::BirdHourCount>) -> Vec<HourRow> {
    let mut by_bird: BTreeMap<String, HourRow> = BTreeMap::new();
    for c in counts {
        if b.ignored(&c.sci) {
            continue;
        }
        let row = by_bird.entry(c.sci.clone()).or_insert_with(|| HourRow { sci: c.sci.clone(), com: c.com.clone(), total: 0, hours: vec![0; 24] });
        row.hours[c.hour as usize % 24] += c.count;
        row.total += c.count;
    }
    let mut rows: Vec<HourRow> = by_bird.into_values().collect();
    rows.sort_by(|x, y| y.total.cmp(&x.total).then_with(|| x.com.cmp(&y.com)));
    rows
}

/// `GET /api/timeline/day?date=`: one day as a grid, a row per bird and a
/// column per hour. `date` defaults to today.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TimelineDay {
    pub date: String,
    pub is_today: bool,
    /// The nearest earlier and later days that have detections.
    pub prev: Option<String>,
    pub next: Option<String>,
    pub total: u32,
    /// The largest single number in the grid, for shading.
    pub max_cell: u32,
    pub birds: Vec<HourRow>,
}

pub(super) fn build_timeline_day(app: &App, date: &str, today: &str) -> Api<TimelineDay> {
    if !valid_date(date) {
        return Err(bad("date must look like 2026-12-17"));
    }
    let b = Birds::load(app)?;
    let birds = hour_rows(&b, app.db.hour_counts(date, date)?);
    let (prev, next) = app.db.neighbours(date)?;
    Ok(TimelineDay {
        date: date.to_string(),
        is_today: date == today,
        prev,
        next: next.filter(|n| n.as_str() <= today),
        total: birds.iter().map(|r| r.total).sum(),
        max_cell: birds.iter().flat_map(|r| r.hours.iter().copied()).max().unwrap_or(0),
        birds,
    })
}

#[derive(Deserialize)]
pub(super) struct DateQuery {
    date: Option<String>,
}

pub(super) async fn timeline_day(State(app): S, Query(q): Query<DateQuery>) -> Api<Json<TimelineDay>> {
    let today = app::today();
    off_thread(app, move |app| build_timeline_day(app, q.date.as_deref().unwrap_or(&today), &today)).await
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct WeekDay {
    pub date: String,
    pub total: u32,
    /// Every bird heard that day, most-heard first.
    pub birds: Vec<BirdCount>,
}

/// `GET /api/timeline/week?end=`: seven days ending on `end` (today if left
/// out), oldest first. Days with nothing heard are included, empty.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TimelineWeek {
    pub from: String,
    pub to: String,
    pub today: String,
    /// The first day with any detection at all, so the UI knows where to stop.
    pub earliest: Option<String>,
    pub days: Vec<WeekDay>,
}

/// Per-day bird counts for `from..=to`, one entry per day, ignored birds left out.
fn days_between(app: &App, b: &Birds, from: NaiveDate, to: NaiveDate) -> Api<Vec<WeekDay>> {
    let mut days: Vec<WeekDay> = from.iter_days().take_while(|d| *d <= to).map(|d| WeekDay { date: fmt(d), total: 0, birds: Vec::new() }).collect();
    let index: HashMap<String, usize> = days.iter().enumerate().map(|(i, d)| (d.date.clone(), i)).collect();
    for c in app.db.day_counts(&fmt(from), &fmt(to))? {
        if b.ignored(&c.sci) {
            continue;
        }
        if let Some(&i) = index.get(&c.date) {
            days[i].total += c.count;
            days[i].birds.push(BirdCount { sci: c.sci, com: c.com, count: c.count });
        }
    }
    Ok(days)
}

pub(super) fn build_timeline_week(app: &App, end: &str, today: &str) -> Api<TimelineWeek> {
    let to = parse_date(end)?;
    let from = to - chrono::Duration::days(6);
    let b = Birds::load(app)?;
    Ok(TimelineWeek {
        from: fmt(from),
        to: fmt(to),
        today: today.to_string(),
        earliest: app.db.date_span()?.map(|(first, _)| first),
        days: days_between(app, &b, from, to)?,
    })
}

#[derive(Deserialize)]
pub(super) struct WeekQuery {
    end: Option<String>,
}

pub(super) async fn timeline_week(State(app): S, Query(q): Query<WeekQuery>) -> Api<Json<TimelineWeek>> {
    let today = app::today();
    off_thread(app, move |app| build_timeline_week(app, q.end.as_deref().unwrap_or(&today), &today)).await
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct MonthDay {
    pub date: String,
    pub total: u32,
    /// How many different birds were heard.
    pub species: u32,
    /// The most-heard bird of the day.
    pub top: Option<BirdCount>,
}

/// `GET /api/timeline/month?month=YYYY-MM`: every day of one month (this
/// month if left out), for a calendar shaded by `total`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct TimelineMonth {
    /// `YYYY-MM`.
    pub month: String,
    pub today: String,
    pub earliest: Option<String>,
    /// The busiest day's total, for shading.
    pub max_total: u32,
    pub days: Vec<MonthDay>,
}

pub(super) fn build_timeline_month(app: &App, month: &str, today: &str) -> Api<TimelineMonth> {
    let from = NaiveDate::parse_from_str(&format!("{month}-01"), "%Y-%m-%d").map_err(|_| bad("month must look like 2026-12"))?;
    let next_month = if from.month() == 12 { NaiveDate::from_ymd_opt(from.year() + 1, 1, 1) } else { NaiveDate::from_ymd_opt(from.year(), from.month() + 1, 1) };
    let to = next_month.ok_or_else(|| bad("month is out of range"))? - chrono::Duration::days(1);
    let b = Birds::load(app)?;
    let days: Vec<MonthDay> = days_between(app, &b, from, to)?
        .into_iter()
        .map(|d| MonthDay { date: d.date, total: d.total, species: d.birds.len() as u32, top: d.birds.into_iter().next() })
        .collect();
    Ok(TimelineMonth {
        month: from.format("%Y-%m").to_string(),
        today: today.to_string(),
        earliest: app.db.date_span()?.map(|(first, _)| first),
        max_total: days.iter().map(|d| d.total).max().unwrap_or(0),
        days,
    })
}

#[derive(Deserialize)]
pub(super) struct MonthQuery {
    month: Option<String>,
}

pub(super) async fn timeline_month(State(app): S, Query(q): Query<MonthQuery>) -> Api<Json<TimelineMonth>> {
    let today = app::today();
    let month = q.month.unwrap_or_else(|| today[..7].to_string());
    off_thread(app, move |app| build_timeline_month(app, &month, &today)).await
}

// ---- Collection --------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct CollectionBird {
    pub sci: String,
    pub com: String,
    /// False: heard but not seen, shown grey.
    pub seen: bool,
    pub starred: bool,
    pub first_date: String,
    pub count: u32,
}

/// A new bird waiting for you to say whether you have seen it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct QueueItem {
    pub sci: String,
    pub com: String,
    pub first_date: String,
    pub count: u32,
}

/// `GET /api/collection`: every saved bird, by name, and the queue of new
/// ones. A bird is in the queue when it was first heard on or after
/// `queue_since` and you have neither marked it seen nor tapped Later.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Collection {
    pub seen: u32,
    /// Heard but not yet seen.
    pub heard: u32,
    pub queue_since: String,
    pub queue: Vec<QueueItem>,
    pub birds: Vec<CollectionBird>,
}

pub(super) fn build_collection(app: &App) -> Api<Collection> {
    let b = Birds::load(app)?;
    let since = app.db.queue_since();
    let mut birds: Vec<CollectionBird> = b
        .shown()
        .map(|s| {
            let st = b.state(&s.sci);
            CollectionBird { sci: s.sci.clone(), com: s.com.clone(), seen: st.seen, starred: st.starred, first_date: s.first_date.clone(), count: s.count }
        })
        .collect();
    birds.sort_by_key(|c| c.com.to_lowercase());
    let seen = birds.iter().filter(|c| c.seen).count() as u32;
    let queue = b
        .queue(&since)
        .into_iter()
        .map(|s| QueueItem { sci: s.sci.clone(), com: s.com.clone(), first_date: s.first_date.clone(), count: s.count })
        .collect();
    Ok(Collection { seen, heard: birds.len() as u32 - seen, queue_since: since, queue, birds })
}

pub(super) async fn collection(State(app): S) -> Api<Json<Collection>> {
    off_thread(app, build_collection).await
}

// ---- the bird card -----------------------------------------------------------

/// `GET /api/birds/card?sci=`: everything about one bird. Works for an
/// ignored bird too, and for one that is known but has never been saved
/// (then `count` is 0 and the dated fields are empty).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BirdCard {
    pub sci: String,
    pub com: String,
    pub kind: Kind,
    pub state: BirdState,
    /// True while it waits in the new-birds queue.
    pub in_queue: bool,
    pub count: u32,
    /// Number of different days it was heard on.
    pub days: u32,
    pub first_date: Option<String>,
    pub last: Option<When>,
    /// The surest detection.
    pub best: Option<DetectionOut>,
    /// Always 24 numbers, over all time: midnight to 1 am first.
    pub hours: Vec<u32>,
    /// The six newest detections.
    pub recent: Vec<DetectionOut>,
}

pub(super) fn build_bird_card(app: &App, sci: &str) -> Api<BirdCard> {
    if sci.is_empty() {
        return Err(bad("missing bird"));
    }
    let b = Birds::load(app)?;
    let summary = b.summary(sci);
    if summary.is_none() && !app.names.knows(sci) {
        return Err(not_found("no such bird"));
    }
    let state = b.state(sci);
    let in_queue = b.queue(&app.db.queue_since()).iter().any(|q| q.sci == sci);
    let (hours, best) = app.db.bird_hours_and_best(sci)?;
    Ok(BirdCard {
        sci: sci.to_string(),
        com: summary.map(|s| s.com.clone()).unwrap_or_else(|| app.names.common(sci)),
        kind: kind_of(app, sci, state),
        state,
        in_queue,
        count: summary.map(|s| s.count).unwrap_or(0),
        days: summary.map(|s| s.days).unwrap_or(0),
        first_date: summary.map(|s| s.first_date.clone()),
        last: summary.map(|s| When { date: s.last_date.clone(), time: s.last_time.clone() }),
        best: best.as_ref().map(|d| detection_out(app, d)),
        hours: hours.to_vec(),
        recent: app.db.bird_detections(sci, 6, 0)?.iter().map(|d| detection_out(app, d)).collect(),
    })
}

#[derive(Deserialize)]
pub(super) struct SciQuery {
    sci: String,
}

pub(super) async fn bird_card(State(app): S, Query(q): Query<SciQuery>) -> Api<Json<BirdCard>> {
    off_thread(app, move |app| build_bird_card(app, q.sci.trim())).await
}

// ---- Stats -------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct GrowthDay {
    pub date: String,
    /// How many different birds had been heard by the end of this day.
    pub known: u32,
    /// How many of them were heard for the first time on this day.
    pub new: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Arrival {
    pub date: String,
    pub sci: String,
    pub com: String,
}

/// `GET /api/stats?days=`: the three charts over the last `days` days,
/// today included (30 if left out; 1 to 366).
///
/// A bird counts as "new" on the day it was first heard, except on the very
/// first day of recordings, when every bird would be.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct Stats {
    pub days: u32,
    pub from: String,
    pub to: String,
    pub detections: u32,
    pub species: u32,
    /// 0 to 23; empty when nothing was heard.
    pub busiest_hour: Option<u32>,
    /// When each bird is heard: the most-heard birds, a row each.
    pub by_hour: Vec<HourRow>,
    /// The largest single number in `by_hour`, for shading.
    pub max_cell: u32,
    /// Most heard, in the same order as `by_hour`.
    pub top: Vec<BirdCount>,
    /// New birds over time: one entry per day, oldest first.
    pub growth: Vec<GrowthDay>,
    /// The birds first heard in this period, newest first.
    pub arrivals: Vec<Arrival>,
}

pub(super) fn build_stats(app: &App, days: u32, today: &str) -> Api<Stats> {
    let days = days.clamp(1, 366);
    let to = parse_date(today)?;
    let from = to - chrono::Duration::days(days as i64 - 1);
    let b = Birds::load(app)?;

    let rows = hour_rows(&b, app.db.hour_counts(&fmt(from), &fmt(to))?);
    let mut all_hours = [0u32; 24];
    for r in &rows {
        for (h, n) in r.hours.iter().enumerate() {
            all_hours[h] += n;
        }
    }
    let detections: u32 = rows.iter().map(|r| r.total).sum();
    // the earliest hour wins a tie
    let busiest_hour = (detections > 0).then(|| (0..24u32).rev().max_by_key(|h| all_hours[*h as usize]).unwrap_or(0));
    let species = rows.len() as u32;
    let by_hour: Vec<HourRow> = rows.into_iter().take(CHART_BIRDS).collect();
    let top = by_hour.iter().map(|r| BirdCount { sci: r.sci.clone(), com: r.com.clone(), count: r.total }).collect();

    let very_first = b.shown().map(|s| s.first_date.as_str()).min().unwrap_or("").to_string();
    let mut first_dates: Vec<&str> = b.shown().map(|s| s.first_date.as_str()).collect();
    first_dates.sort_unstable();
    let growth = from
        .iter_days()
        .take_while(|d| *d <= to)
        .map(|d| {
            let date = fmt(d);
            let known = first_dates.partition_point(|f| *f <= date.as_str()) as u32;
            let new = if date == very_first { 0 } else { first_dates.iter().filter(|f| **f == date.as_str()).count() as u32 };
            GrowthDay { date, known, new }
        })
        .collect();
    let (from_s, to_s) = (fmt(from), fmt(to));
    let mut arrivals: Vec<Arrival> = b
        .shown()
        .filter(|s| s.first_date >= from_s && s.first_date <= to_s && s.first_date != very_first)
        .map(|s| Arrival { date: s.first_date.clone(), sci: s.sci.clone(), com: s.com.clone() })
        .collect();
    arrivals.sort_by(|x, y| y.date.cmp(&x.date).then_with(|| x.com.cmp(&y.com)));

    Ok(Stats {
        days,
        from: from_s,
        to: to_s,
        detections,
        species,
        busiest_hour,
        max_cell: by_hour.iter().flat_map(|r| r.hours.iter().copied()).max().unwrap_or(0),
        by_hour,
        top,
        growth,
        arrivals,
    })
}

#[derive(Deserialize)]
pub(super) struct StatsQuery {
    days: Option<u32>,
}

pub(super) async fn stats(State(app): S, Query(q): Query<StatsQuery>) -> Api<Json<Stats>> {
    off_thread(app, move |app| build_stats(app, q.days.unwrap_or(30), &app::today())).await
}

// ---- Settings: Local birds -----------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LocalBird {
    pub sci: String,
    pub com: String,
    /// `local` or `added`.
    pub kind: Kind,
    /// True once it has been saved at least once.
    pub heard: bool,
    pub starred: bool,
    pub ignored: bool,
}

/// `GET /api/birds/local`: the birds expected at your location this week,
/// plus the ones you added, by name. To find a bird that is on neither list,
/// use `GET /api/birds/search?q=` and add it with `POST /api/birds/add`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct LocalBirds {
    /// False while the list is still being worked out, or when there is none.
    pub loaded: bool,
    pub place: String,
    /// Week of the year the list is for, as the bird model counts it (1 to 48).
    pub week: u32,
    pub birds: Vec<LocalBird>,
}

pub(super) fn build_local_birds(app: &App) -> Api<LocalBirds> {
    let b = Birds::load(app)?;
    let sp = app.species.read().unwrap();
    let row = |sci: &String, kind: Kind| {
        let st = b.state(sci);
        LocalBird { sci: sci.clone(), com: app.names.common(sci), kind, heard: b.summary(sci).is_some(), starred: st.starred, ignored: st.ignored }
    };
    let mut birds: Vec<LocalBird> = sp.local.iter().map(|sci| row(sci, Kind::Local)).collect();
    birds.extend(b.states.iter().filter(|(sci, s)| s.added && !sp.local.contains(*sci)).map(|(sci, _)| row(sci, Kind::Added)));
    birds.sort_by(|x, y| x.com.to_lowercase().cmp(&y.com.to_lowercase()).then_with(|| x.sci.cmp(&y.sci)));
    Ok(LocalBirds { loaded: sp.loaded, place: app.cfg().location.name, week: sp.week, birds })
}

pub(super) async fn local_birds(State(app): S) -> Api<Json<LocalBirds>> {
    off_thread(app, build_local_birds).await
}

// ---- seen, and Later ---------------------------------------------------------

/// `POST /api/birds/seen {sci, on}`: you have seen this bird (or, with
/// `on: false`, you have not after all). Marking it seen takes it out of the queue.
pub(super) async fn seen(State(app): S, Json(r): Json<BirdReq>) -> Api<Json<BirdChange>> {
    check_bird(&app, &r.sci)?;
    let mut s = app.db.bird_state(&r.sci);
    s.seen = r.on.unwrap_or(true);
    if s.seen {
        s.skipped = false;
    }
    let text = if s.seen { "You marked {} as seen" } else { "You marked {} as not seen" };
    super::change_bird(&app, &r.sci, s, text.into())
}

/// `POST /api/birds/skip {sci, on}`: Later. Takes the bird out of the
/// new-birds queue without marking it seen; `on: false` puts it back.
pub(super) async fn skip(State(app): S, Json(r): Json<BirdReq>) -> Api<Json<BirdChange>> {
    check_bird(&app, &r.sci)?;
    let mut s = app.db.bird_state(&r.sci);
    s.skipped = r.on.unwrap_or(true);
    let text = if s.skipped { "You set {} aside for later" } else { "You put {} back in the new-birds queue" };
    super::change_bird(&app, &r.sci, s, text.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::*;
    use axum::body::Body;
    use axum::http::Request;
    use serde_json::{json, Value};
    use tower::ServiceExt;

    fn names<T>(rows: &[T], com: impl Fn(&T) -> &str) -> Vec<&str> {
        rows.iter().map(com).collect()
    }

    fn ok<T>(r: Api<T>) -> T {
        r.unwrap_or_else(|e| panic!("request failed: {} {}", e.0, e.1))
    }

    fn status_of<T>(r: Api<T>) -> StatusCode {
        match r {
            Ok(_) => StatusCode::OK,
            Err(e) => e.0,
        }
    }

    fn when(date: &str, time: &str) -> When {
        When { date: date.into(), time: time.into() }
    }

    #[test]
    fn species_newest_first_without_ignored_birds() {
        let w = world("species");
        let s = ok(build_species(&w.app, TODAY));
        assert_eq!(names(&s.birds, |b| &b.com), ["House Finch", "Allen's Hummingbird", "Anna's Hummingbird", "Hermit Thrush", "Great Horned Owl"]);
        assert_eq!(s.favorites, 2);
        let finch = &s.birds[0];
        assert_eq!((finch.count, finch.starred, finch.kind), (5, true, Kind::Local));
        assert_eq!(finch.last, when("2026-12-17", "09:00:00"));
        assert_eq!(s.today, TODAY);
    }

    #[test]
    fn ignored_list_has_both_kinds() {
        let w = world("ignored");
        let l = ok(build_ignored(&w.app));
        assert_eq!(names(&l.birds, |b| &b.com), ["American Crow", "Eurasian Magpie", "Wild Turkey"]);
        let crow = &l.birds[0];
        // heard once since it was ignored; that hit is later than its last saved detection
        assert_eq!((crow.explicit, crow.count, crow.kind), (true, 1, Kind::Local));
        assert_eq!(crow.last, Some(when("2026-12-17", "10:00:00")));
        let magpie = &l.birds[1];
        assert_eq!((magpie.explicit, magpie.count, magpie.kind), (false, 2, Kind::Off));
        assert_eq!(magpie.last, Some(when("2026-12-17", "06:30:00")));

        // adding the magpie means it would be saved from now on: it leaves the list
        w.app.db.set_bird_state(MAGPIE, BirdState { added: true, ..Default::default() }, "now").unwrap();
        // an ignored bird that was never heard at all is still listed
        w.app.db.set_bird_state(PHOEBE, BirdState { ignored: true, ..Default::default() }, "now").unwrap();
        let l = ok(build_ignored(&w.app));
        assert_eq!(names(&l.birds, |b| &b.com), ["American Crow", "Black Phoebe", "Wild Turkey"]);
        assert_eq!((l.birds[1].count, l.birds[1].last.clone()), (0, None));
    }

    #[test]
    fn one_birds_detections_in_pages() {
        let w = world("detections");
        let d = ok(build_bird_detections(&w.app, FINCH, 2, 0));
        assert_eq!(d.total, 5);
        assert_eq!(d.detections.iter().map(|x| (x.date.as_str(), x.time.as_str())).collect::<Vec<_>>(), [("2026-12-17", "09:00:00"), ("2026-12-16", "07:05:00")]);
        assert_eq!(d.detections[0].clip, "/clips/2026-12-17/House_Finch/House_Finch-79-2026-12-17-birdnet-09%3A00%3A00.wav");
        assert_eq!(ok(build_bird_detections(&w.app, FINCH, 100, 4)).detections.len(), 1);
        let none = ok(build_bird_detections(&w.app, PHOEBE, 6, 0));
        assert_eq!((none.total, none.detections.len()), (0, 0));
        assert_eq!(status_of(build_bird_detections(&w.app, "", 6, 0)), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn a_day_as_a_grid() {
        let w = world("day");
        let d = ok(build_timeline_day(&w.app, TODAY, TODAY));
        // the crow at 09:30 is ignored, so it is neither a row nor in the total
        assert_eq!(names(&d.birds, |b| &b.com), ["Allen's Hummingbird", "Anna's Hummingbird", "House Finch"]);
        assert_eq!((d.total, d.max_cell, d.is_today), (3, 1, true));
        assert_eq!((d.prev.as_deref(), d.next.as_deref()), (Some("2026-12-16"), None));
        assert!(d.birds.iter().all(|b| b.hours.len() == 24));
        assert_eq!((d.birds[0].hours[8], d.birds[2].hours[9]), (1, 1));

        let d = ok(build_timeline_day(&w.app, "2026-12-10", TODAY));
        assert_eq!(names(&d.birds, |b| &b.com), ["House Finch", "Anna's Hummingbird"]);
        assert_eq!((d.birds[0].total, d.birds[0].hours[7], d.max_cell, d.is_today), (2, 2, 2, false));
        assert_eq!(d.prev.as_deref(), Some("2026-12-01"));

        let empty = ok(build_timeline_day(&w.app, "2026-12-11", TODAY));
        assert_eq!((empty.total, empty.max_cell, empty.birds.len()), (0, 0, 0));
        // a later day exists, but not later than today
        assert_eq!(ok(build_timeline_day(&w.app, "2026-12-16", "2026-12-16")).next, None);
        assert_eq!(status_of(build_timeline_day(&w.app, "yesterday", TODAY)), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn a_week_of_columns() {
        let w = world("week");
        let k = ok(build_timeline_week(&w.app, TODAY, TODAY));
        assert_eq!((k.from.as_str(), k.to.as_str(), k.days.len()), ("2026-12-11", "2026-12-17", 7));
        assert_eq!(k.earliest.as_deref(), Some("2026-12-01"));
        assert_eq!(k.days.iter().map(|d| d.total).collect::<Vec<_>>(), [0, 0, 0, 0, 0, 2, 3]);
        assert_eq!(k.days[4].date, "2026-12-15"); // only the ignored crow that day
        assert!(k.days[4].birds.is_empty());
        assert_eq!(names(&k.days[5].birds, |b| &b.com), ["Hermit Thrush", "House Finch"]);
        // a week that crosses a month and a year
        let k = ok(build_timeline_week(&w.app, "2027-01-02", TODAY));
        assert_eq!((k.from.as_str(), k.days.len(), k.days.iter().map(|d| d.total).sum::<u32>()), ("2026-12-27", 7, 0));
        assert_eq!(status_of(build_timeline_week(&w.app, "2026-02-30", TODAY)), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn a_month_of_days() {
        let w = world("month");
        let m = ok(build_timeline_month(&w.app, "2026-12", TODAY));
        assert_eq!((m.month.as_str(), m.days.len(), m.max_total), ("2026-12", 31, 3));
        assert_eq!((m.days[0].date.as_str(), m.days[30].date.as_str()), ("2026-12-01", "2026-12-31"));
        let tenth = &m.days[9];
        assert_eq!((tenth.total, tenth.species), (3, 2));
        assert_eq!(tenth.top, Some(BirdCount { sci: FINCH.into(), com: "House Finch".into(), count: 2 }));
        assert_eq!((m.days[14].total, m.days[14].top.clone()), (0, None));
        assert_eq!(ok(build_timeline_month(&w.app, "2028-02", TODAY)).days.len(), 29);
        assert_eq!(ok(build_timeline_month(&w.app, "2026-11", TODAY)).max_total, 0);
        for bad in ["2026-13", "2026", "december"] {
            assert_eq!(status_of(build_timeline_month(&w.app, bad, TODAY)), StatusCode::BAD_REQUEST, "{bad}");
        }
    }

    #[test]
    fn collection_and_its_queue() {
        let w = world("collection");
        let c = ok(build_collection(&w.app));
        assert_eq!(names(&c.birds, |b| &b.com), ["Allen's Hummingbird", "Anna's Hummingbird", "Great Horned Owl", "Hermit Thrush", "House Finch"]);
        assert_eq!((c.seen, c.heard, c.queue_since.as_str()), (1, 4, "2026-12-12"));
        // Anna's was first heard on the 10th, before the queue began
        assert_eq!(names(&c.queue, |q| &q.com), ["Allen's Hummingbird", "Hermit Thrush"]);
        assert_eq!((c.queue[0].first_date.as_str(), c.queue[0].count), ("2026-12-17", 1));
        assert_eq!(queue_count(&w.app), 2);

        let set = |sci: &str, f: fn(&mut BirdState)| {
            let mut s = w.app.db.bird_state(sci);
            f(&mut s);
            w.app.db.set_bird_state(sci, s, "now").unwrap();
        };
        set(ALLEN, |s| s.seen = true);
        set(THRUSH, |s| s.skipped = true);
        let c = ok(build_collection(&w.app));
        assert_eq!((c.seen, c.heard, c.queue.len()), (2, 3, 0));
        // Later does not make it seen
        assert!(!c.birds.iter().find(|b| b.sci == THRUSH).unwrap().seen);
        // an ignored new bird does not wait in the queue either
        set(THRUSH, |s| (s.skipped, s.ignored) = (false, true));
        assert_eq!(queue_count(&w.app), 0);
    }

    #[test]
    fn the_bird_card() {
        let w = world("card");
        let c = ok(build_bird_card(&w.app, FINCH));
        assert_eq!((c.com.as_str(), c.count, c.days, c.kind, c.in_queue), ("House Finch", 5, 4, Kind::Local, false));
        assert!(c.state.starred && c.state.seen);
        assert_eq!((c.first_date.as_deref(), c.last.clone()), (Some("2026-12-01"), Some(when("2026-12-17", "09:00:00"))));
        let best = c.best.unwrap();
        assert_eq!((best.confidence, best.date.as_str(), best.time.as_str()), (0.93, "2026-12-10", "07:45:00"));
        assert_eq!((c.hours.len(), c.hours[7], c.hours[9], c.hours.iter().sum::<u32>()), (24, 4, 1, 5));
        assert_eq!(c.recent.len(), 5);

        assert!(ok(build_bird_card(&w.app, ALLEN)).in_queue);
        // an ignored bird still has a card
        let crow = ok(build_bird_card(&w.app, CROW));
        assert!(crow.state.ignored && crow.count == 3);
        // known to the model, never saved
        let phoebe = ok(build_bird_card(&w.app, PHOEBE));
        assert_eq!((phoebe.com.as_str(), phoebe.count, phoebe.first_date.clone(), phoebe.best.clone(), phoebe.recent.len()), ("Black Phoebe", 0, None, None, 0));
        assert_eq!(ok(build_bird_card(&w.app, PARROT)).kind, Kind::Added);
        assert_eq!(ok(build_bird_card(&w.app, MAGPIE)).kind, Kind::Off);
        assert_eq!(status_of(build_bird_card(&w.app, "Nemo nemo")), StatusCode::NOT_FOUND);
        assert_eq!(status_of(build_bird_card(&w.app, "")), StatusCode::BAD_REQUEST);
    }

    #[test]
    fn stats_over_a_week() {
        let w = world("stats7");
        let s = ok(build_stats(&w.app, 7, TODAY));
        assert_eq!((s.days, s.from.as_str(), s.to.as_str()), (7, "2026-12-11", "2026-12-17"));
        assert_eq!((s.detections, s.species, s.busiest_hour, s.max_cell), (5, 4, Some(8), 1));
        assert_eq!(names(&s.by_hour, |r| &r.com), ["House Finch", "Allen's Hummingbird", "Anna's Hummingbird", "Hermit Thrush"]);
        assert_eq!(s.top.iter().map(|t| t.count).collect::<Vec<_>>(), [2, 1, 1, 1]);
        assert_eq!(s.growth.len(), 7);
        assert_eq!(s.growth.iter().map(|g| (g.known, g.new)).collect::<Vec<_>>(), [(3, 0), (3, 0), (3, 0), (3, 0), (3, 0), (4, 1), (5, 1)]);
        assert_eq!(names(&s.arrivals, |a| &a.com), ["Allen's Hummingbird", "Hermit Thrush"]);
    }

    #[test]
    fn stats_over_longer_and_empty_periods() {
        let w = world("stats30");
        let s = ok(build_stats(&w.app, 30, TODAY));
        assert_eq!((s.from.as_str(), s.growth.len(), s.detections, s.species), ("2026-11-18", 30, 10, 5));
        // 07:xx has four finch detections; no other hour has more
        assert_eq!(s.busiest_hour, Some(7));
        // the finch and the owl were heard on the first day of recordings: known, but not "new"
        let first = s.growth.iter().find(|g| g.date == "2026-12-01").unwrap();
        assert_eq!((first.known, first.new), (2, 0));
        assert_eq!(names(&s.arrivals, |a| &a.com), ["Allen's Hummingbird", "Hermit Thrush", "Anna's Hummingbird"]);
        assert_eq!(s.growth.last().unwrap().known, 5);

        // out-of-range lengths are pulled into range
        assert_eq!(ok(build_stats(&w.app, 0, TODAY)).days, 1);
        assert_eq!(ok(build_stats(&w.app, 9_999, TODAY)).growth.len(), 366);

        let e = empty("stats-empty");
        let s = ok(build_stats(&e.app, 7, TODAY));
        assert_eq!((s.detections, s.species, s.busiest_hour, s.by_hour.len(), s.arrivals.len()), (0, 0, None, 0, 0));
        assert!(s.growth.iter().all(|g| g.known == 0 && g.new == 0));
        assert!(ok(build_species(&e.app, TODAY)).birds.is_empty());
        assert!(ok(build_collection(&e.app)).birds.is_empty());
    }

    #[test]
    fn local_birds_and_added_ones() {
        let w = world("local");
        let l = ok(build_local_birds(&w.app));
        assert!(l.loaded);
        assert_eq!((l.week, l.place.as_str()), (48, "Santa Monica, CA 90402"));
        assert_eq!(
            names(&l.birds, |b| &b.com),
            ["Allen's Hummingbird", "American Crow", "Anna's Hummingbird", "Black Phoebe", "Great Horned Owl", "Hermit Thrush", "House Finch", "Red-crowned Parrot"]
        );
        let by = |sci: &str| l.birds.iter().find(|b| b.sci == sci).unwrap();
        assert_eq!((by(CROW).heard, by(CROW).ignored, by(CROW).kind), (true, true, Kind::Local));
        assert_eq!((by(PHOEBE).heard, by(PHOEBE).kind), (false, Kind::Local));
        assert_eq!((by(PARROT).heard, by(PARROT).kind), (false, Kind::Added));
        assert!(by(FINCH).starred);
    }

    // ---- through the router, as the browser calls it ---------------------------

    async fn call(w: &World, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let req = Request::builder().method(method).uri(path).header("content-type", "application/json");
        let req = req.body(body.map(|b| Body::from(b.to_string())).unwrap_or_else(Body::empty)).unwrap();
        let resp = crate::web::router(w.app.clone()).oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    #[tokio::test]
    async fn every_new_address_answers() {
        let w = world("routes");
        for path in [
            "/api/species",
            "/api/species/ignored",
            "/api/birds/local",
            "/api/birds/detections?sci=Haemorhous%20mexicanus",
            "/api/birds/detections?sci=Haemorhous%20mexicanus&limit=2&offset=1",
            "/api/birds/card?sci=Calypte%20anna",
            "/api/timeline/day",
            "/api/timeline/day?date=2026-12-10",
            "/api/timeline/week",
            "/api/timeline/week?end=2026-12-10",
            "/api/timeline/month",
            "/api/timeline/month?month=2026-11",
            "/api/collection",
            "/api/stats",
            "/api/stats?days=7",
        ] {
            let (status, body) = call(&w, "GET", path, None).await;
            assert_eq!(status, StatusCode::OK, "{path}: {body}");
            assert!(body.is_object(), "{path}");
        }
        for (path, expect) in [
            ("/api/timeline/day?date=tomorrow", StatusCode::BAD_REQUEST),
            ("/api/timeline/month?month=13", StatusCode::BAD_REQUEST),
            ("/api/birds/card?sci=Nemo%20nemo", StatusCode::NOT_FOUND),
            ("/api/birds/card", StatusCode::BAD_REQUEST),
            ("/api/stats?days=many", StatusCode::BAD_REQUEST),
        ] {
            assert_eq!(call(&w, "GET", path, None).await.0, expect, "{path}");
        }
        let (_, status) = call(&w, "GET", "/api/status", None).await;
        assert_eq!(status["queue"], 2);

        let id = w.app.db.recent_detections(1).unwrap()[0].id;
        let (status, det) = call(&w, "GET", &format!("/api/detections/{id}"), None).await;
        assert_eq!((status, det["com"].as_str(), det["time"].as_str()), (StatusCode::OK, Some("American Crow"), Some("09:30:00")));
        assert!(det["clip"].as_str().unwrap().starts_with("/clips/2026-12-17/American_Crow/"));
        assert_eq!(call(&w, "GET", "/api/detections/999999", None).await.0, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn seen_later_and_undo() {
        let w = world("seen");
        let mut announced = w.app.bus.subscribe();
        let (status, r) = call(&w, "POST", "/api/birds/seen", Some(json!({ "sci": ALLEN }))).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        // every open screen is told, with the bird's new choices
        let event = std::iter::from_fn(|| announced.try_recv().ok()).find(|(name, _)| name == "birds").expect("a birds event");
        let event: Value = serde_json::from_str(&event.1).unwrap();
        assert_eq!((event["sci"].as_str(), event["state"]["seen"].as_bool()), (Some(ALLEN), Some(true)));
        assert_eq!((r["com"].as_str(), r["before"]["seen"].as_bool(), r["after"]["seen"].as_bool()), (Some("Allen's Hummingbird"), Some(false), Some(true)));
        assert_eq!(queue_count(&w.app), 1);

        let (_, later) = call(&w, "POST", "/api/birds/skip", Some(json!({ "sci": THRUSH }))).await;
        assert_eq!(later["after"]["skipped"], true);
        assert_eq!(queue_count(&w.app), 0);
        // marking a bird seen clears an earlier Later
        let (_, r) = call(&w, "POST", "/api/birds/seen", Some(json!({ "sci": THRUSH }))).await;
        assert_eq!((r["after"]["seen"].as_bool(), r["after"]["skipped"].as_bool()), (Some(true), Some(false)));

        // Undo: send `before` back
        let mut undo = later["before"].clone();
        undo["sci"] = json!(THRUSH);
        let (status, _) = call(&w, "PUT", "/api/birds/state", Some(undo)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(w.app.db.bird_state(THRUSH), BirdState::default());
        assert_eq!(queue_count(&w.app), 1);

        let (_, r) = call(&w, "POST", "/api/birds/seen", Some(json!({ "sci": ALLEN, "on": false }))).await;
        assert_eq!(r["after"]["seen"], false);
        assert_eq!(call(&w, "POST", "/api/birds/seen", Some(json!({ "sci": "Nemo nemo" }))).await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn local_list_edits_do_not_change_favorites() {
        let w = world("local-edits");
        let edit = |body| call(&w, "POST", "/api/birds/add", Some(body));
        let (status, added) = edit(json!({ "sci": MAGPIE, "starred": false })).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(added["after"]["added"], true);
        assert_eq!(added["after"]["starred"], false);
        let (_, removed) = edit(json!({ "sci": MAGPIE, "on": false })).await;
        assert_eq!(removed["after"], added["before"]);
        assert_eq!(removed["before"], added["after"]);

        // Older clients still get a favorite. Removing and re-adding from
        // the new Local birds screen must preserve it.
        edit(json!({ "sci": MAGPIE })).await;
        let (_, removed) = edit(json!({ "sci": MAGPIE, "on": false })).await;
        assert_eq!(removed["after"]["starred"], true);
        let (_, added) = edit(json!({ "sci": MAGPIE, "starred": false })).await;
        assert_eq!(added["after"]["starred"], true);
    }

    #[tokio::test]
    async fn the_older_ui_cannot_wipe_seen() {
        let w = world("older-ui");
        // Version 0.2.0's Undo sends only the three choices it knows about.
        let old_undo = json!({ "sci": FINCH, "starred": false, "ignored": false, "added": false });
        let (status, r) = call(&w, "PUT", "/api/birds/state", Some(old_undo)).await;
        assert_eq!(status, StatusCode::OK, "{r}");
        let s = w.app.db.bird_state(FINCH);
        assert!(!s.starred && s.seen, "seen must survive: {s:?}");
        // and its star and ignore calls leave seen alone too
        call(&w, "POST", "/api/birds/ignore", Some(json!({ "sci": FINCH, "on": true }))).await;
        call(&w, "POST", "/api/birds/ignore", Some(json!({ "sci": FINCH, "on": false }))).await;
        call(&w, "POST", "/api/birds/star", Some(json!({ "sci": FINCH, "on": true }))).await;
        let s = w.app.db.bird_state(FINCH);
        assert!(s.starred && s.seen && !s.ignored, "{s:?}");
    }
}
