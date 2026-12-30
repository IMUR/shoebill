//! Shared state for every task in the process.

use crate::config::Config;
use crate::db::{Db, SourceRecord};
use crate::names::Names;
use crate::worker;
use chrono::{DateTime, Local};
use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Instant, SystemTime};
use tokio::sync::{broadcast, watch, Notify};

pub const RATE: u64 = 48_000;
/// The live stream is sent at half the capture rate: enough for a 0-12 kHz picture.
pub const LIVE_RATE: u32 = 24_000;
const RING_SECONDS: usize = 75;

pub struct App {
    pub cfg: RwLock<Config>,
    pub cfg_path: PathBuf,
    pub db: Db,
    pub names: Names,
    pub photos: crate::photos::Cache,
    /// (event name, JSON) for every connected browser.
    pub bus: broadcast::Sender<(String, String)>,
    /// One runtime per microphone: its record, ring, status, live audio and
    /// on/off watch. Keyed by source id, smallest first.
    pub sources: Mutex<BTreeMap<i64, Arc<SourceRuntime>>>,
    pub status: Mutex<Status>,
    pub species: RwLock<Species>,
    pub worker: OnceLock<worker::Handle>,
    /// Source 1's saved on/off state: a second handle on its watch in the
    /// registry, kept so the web layer and tests read one obvious thing.
    pub source1_enabled: watch::Sender<bool>,
    /// Serializes database + watch updates so concurrent rapid toggles cannot
    /// leave capture following a different value from the saved source row.
    pub source_update: tokio::sync::Mutex<()>,
    pub refresh_species: Notify,
    /// "What it is hearing" snapshots, one per source.
    pub last_hearing: Mutex<BTreeMap<i64, String>>,
    /// Who may use this device, and the live sessions (see `signin.rs`).
    pub signin: crate::signin::Signin,
    /// Wi-Fi setup over the device's hotspot (see `setup.rs`).
    pub setup: crate::setup::Setup,
    /// True once the HTTPS listener is up.
    pub https: std::sync::atomic::AtomicBool,
    pub started: Instant,
    pub ffmpeg: bool,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    pub worker_ok: bool,
    pub worker_runtime: String,
    pub worker_error: String,
    pub last_score_ms: u64,
    /// The most memory the worker has held, in MB.
    pub worker_peak_mb: Option<f64>,
    pub last_chunk: String,
    pub chunks: u64,
    /// Skipped chunks over every source, as `/api/status` has always shown it.
    pub dropped_chunks: u64,
}

/// One microphone's running state (SB-10): working or not, last error,
/// last audio, level, and the chunks it had to skip.
#[derive(Debug, Clone, Serialize)]
pub struct SourceStatus {
    pub ok: bool,
    pub error: String,
    #[serde(skip)]
    pub last_audio: Option<Instant>,
    pub level_db: f32,
    pub dropped_chunks: u64,
}

impl Default for SourceStatus {
    fn default() -> Self {
        SourceStatus { ok: false, error: String::new(), last_audio: None, level_db: -96.0, dropped_chunks: 0 }
    }
}

/// Everything one microphone needs while it runs. Created once, kept for the
/// process's life: capture writes the ring, the pipeline reads it, browsers
/// watch its live audio, and the on/off watch is the switch that governs it all.
pub struct SourceRuntime {
    pub record: SourceRecord,
    pub status: Mutex<SourceStatus>,
    pub ring: Mutex<Ring>,
    /// The saved on/off state. Capture follows the latest value.
    pub enabled: watch::Sender<bool>,
    /// Ask the running task to end this child and start a new one.
    pub restart: Notify,
    /// This source's live audio: 16-bit little-endian mono at LIVE_RATE.
    pub live: broadcast::Sender<Arc<Vec<u8>>>,
}

impl SourceRuntime {
    pub fn new(record: SourceRecord) -> Arc<SourceRuntime> {
        let (enabled, _) = watch::channel(record.enabled);
        let (live, _) = broadcast::channel(64);
        Arc::new(SourceRuntime { record, status: Mutex::new(SourceStatus::default()), ring: Mutex::new(Ring::released()), enabled, restart: Notify::new(), live })
    }

    pub fn id(&self) -> i64 {
        self.record.id
    }

}

#[derive(Default)]
pub struct Species {
    /// Every label the location model scored above its floor, highest first.
    pub scores: Vec<(String, f32)>,
    /// Those at or above the configured threshold.
    pub local: HashSet<String>,
    pub loaded: bool,
    pub lat: f64,
    pub lon: f64,
    pub week: u32,
    pub threshold: f32,
    pub meta_version: u8,
    pub error: String,
}

/// The last RING_SECONDS of mono audio, addressed by absolute sample number.
/// A released ring holds no memory: that is how a turned-off microphone frees
/// its 7.2 MB (SB-13). Pushing into one does nothing; asking it for audio
/// returns none, so a clip waiting on a freed ring gives up cleanly.
pub struct Ring {
    buf: Vec<i16>,
    /// Changes whenever the buffer is reallocated or a gap is marked. Clip
    /// jobs use it to refuse cutting audio from a different capture lifetime.
    generation: u64,
    /// Samples written since the ring was created (or released and re-created).
    pub total: u64,
    /// Where the current unbroken stretch of audio began.
    pub epoch: u64,
    last_push: SystemTime,
}

impl Ring {
    pub fn new() -> Ring {
        Ring { buf: vec![0; RING_SECONDS * RATE as usize], generation: 0, total: 0, epoch: 0, last_push: SystemTime::now() }
    }

    /// An empty ring that holds no buffer.
    pub fn released() -> Ring {
        Ring { buf: Vec::new(), generation: 0, total: 0, epoch: 0, last_push: SystemTime::now() }
    }

    /// Take the memory back before (re)starting capture.
    pub fn allocate(&mut self) {
        if self.buf.is_empty() {
            let generation = self.generation + 1;
            *self = Ring { generation, ..Ring::new() };
        }
    }

    /// Give the memory back: the source is off.
    pub fn release(&mut self) {
        let generation = self.generation + 1;
        *self = Ring { generation, ..Ring::released() };
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    fn live(&self) -> bool {
        !self.buf.is_empty()
    }

    pub fn push(&mut self, samples: &[i16]) {
        if !self.live() {
            return;
        }
        let cap = self.buf.len();
        let mut pos = (self.total % cap as u64) as usize;
        for &s in samples {
            self.buf[pos] = s;
            pos += 1;
            if pos == cap {
                pos = 0;
            }
        }
        self.total += samples.len() as u64;
        self.last_push = SystemTime::now();
    }

    /// Called when capture (re)starts: audio before this point is not contiguous with what follows.
    pub fn mark_gap(&mut self) {
        self.epoch = self.total;
        self.generation += 1;
    }

    pub fn oldest(&self) -> u64 {
        self.total.saturating_sub(self.buf.len() as u64)
    }

    /// Samples in [start, end), clipped to what the ring still holds.
    pub fn get(&self, start: u64, end: u64) -> Vec<i16> {
        if !self.live() {
            return Vec::new();
        }
        let start = start.max(self.oldest());
        let end = end.min(self.total);
        if end <= start {
            return Vec::new();
        }
        let cap = self.buf.len() as u64;
        (start..end).map(|i| self.buf[(i % cap) as usize]).collect()
    }

    /// Wall-clock time at which sample `index` was heard.
    pub fn time_of(&self, index: u64) -> DateTime<Local> {
        let t: DateTime<Local> = self.last_push.into();
        let behind_ms = (self.total as i64 - index as i64) * 1000 / RATE as i64;
        t - chrono::Duration::milliseconds(behind_ms)
    }
}

impl App {
    /// The shared state as it is at start-up: nothing captured, no worker yet.
    pub fn new(cfg: Config, cfg_path: PathBuf, db: Db, names: Names, ffmpeg: bool) -> App {
        let (bus, _) = broadcast::channel(256);
        // Before the config and database move into the struct: the first start
        // copies the file's credentials into the database.
        let signin = crate::signin::Signin::load(&db, &cfg.auth.user, &cfg.auth.password);
        let mut sources = BTreeMap::new();
        let records = match db.sources() {
            Ok(records) => records,
            Err(e) => {
                // Never disguise a startup database failure as a deliberate
                // all-microphones-off configuration.
                tracing::error!("could not load microphone sources: {e:#}");
                Vec::new()
            }
        };
        for record in records.into_iter().filter(|s| !s.removed) {
            sources.insert(record.id, SourceRuntime::new(record));
        }
        // Source 1's watch lives in the registry; the named field is a second
        // handle on the same channel, so either write is seen by every reader.
        let source1_enabled = match sources.get(&1) {
            Some(rt) => rt.enabled.clone(),
            None => {
                let (tx, _) = watch::channel(false);
                tx
            }
        };
        App {
            photos: crate::photos::Cache::new(cfg.paths.data_dir.join("photos")),
            cfg: RwLock::new(cfg),
            cfg_path,
            db,
            names,
            bus,
            sources: Mutex::new(sources),
            status: Mutex::new(Status::default()),
            species: RwLock::new(Species::default()),
            worker: OnceLock::new(),
            source1_enabled,
            source_update: tokio::sync::Mutex::new(()),
            refresh_species: Notify::new(),
            last_hearing: Mutex::new(BTreeMap::new()),
            signin,
            setup: crate::setup::Setup::new(),
            https: std::sync::atomic::AtomicBool::new(false),
            started: Instant::now(),
            ffmpeg,
        }
    }

    /// One source's runtime, if it exists.
    pub fn source_runtime(&self, id: i64) -> Option<Arc<SourceRuntime>> {
        self.sources.lock().unwrap().get(&id).cloned()
    }

    /// Every runtime, smallest id first.
    pub fn all_runtimes(&self) -> Vec<Arc<SourceRuntime>> {
        self.sources.lock().unwrap().values().cloned().collect()
    }

    /// The ids of the sources whose saved switch is on, smallest first.
    pub fn enabled_source_ids(&self) -> Vec<i64> {
        self.all_runtimes().iter().filter(|rt| *rt.enabled.borrow()).map(|rt| rt.id()).collect()
    }

    /// Add a runtime for `record` (or return the one already there). Used by
    /// tests and, later, when a birdcall is paired.
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn add_runtime(&self, record: SourceRecord) -> Arc<SourceRuntime> {
        let mut sources = self.sources.lock().unwrap();
        if let Some(rt) = sources.get(&record.id) {
            return rt.clone();
        }
        let rt = SourceRuntime::new(record);
        sources.insert(rt.id(), rt.clone());
        rt
    }

    pub fn cfg(&self) -> Config {
        self.cfg.read().unwrap().clone()
    }

    pub fn publish<T: Serialize>(&self, event: &str, data: &T) {
        if let Ok(json) = serde_json::to_string(data) {
            let _ = self.bus.send((event.to_string(), json));
        }
    }

    pub fn log(&self, kind: &str, text: &str, detail: &str) {
        self.log_for(None, kind, text, detail);
    }

    /// An activity-log line that belongs to one microphone.
    pub fn log_for(&self, source: Option<i64>, kind: &str, text: &str, detail: &str) {
        let ts = now_ts();
        self.db.log_event(&ts, kind, text, detail, source);
        self.publish("activity", &serde_json::json!({ "ts": ts, "kind": kind, "text": text, "detail": detail }));
    }
}

pub fn now_ts() -> String {
    Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn today() -> String {
    Local::now().format("%Y-%m-%d").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_wraps_and_clips() {
        let mut r = Ring::new();
        let cap = RING_SECONDS as u64 * RATE;
        let block: Vec<i16> = (0..48_000).map(|i| (i % 1000) as i16).collect();
        for _ in 0..(RING_SECONDS + 5) {
            r.push(&block);
        }
        assert_eq!(r.total, cap + 5 * RATE);
        assert_eq!(r.oldest(), 5 * RATE);
        // asking for audio that has been overwritten returns only what is left
        let got = r.get(0, 6 * RATE);
        assert_eq!(got.len(), RATE as usize);
        assert_eq!(got[0], 0);
        assert_eq!(got[999], 999);
        let tail = r.get(r.total - 10, r.total + 100);
        assert_eq!(tail.len(), 10);
    }

    #[test]
    fn a_released_ring_holds_nothing_until_reallocated() {
        let mut r = Ring::new();
        let initial = r.generation();
        r.push(&[1, 2, 3]);
        assert_eq!(r.total, 3);
        r.release();
        assert!(r.generation() > initial, "a clip from the old lifetime must be refused");
        assert_eq!(r.total, 0);
        assert!(r.get(0, 3).is_empty());
        r.push(&[4, 5]);
        assert_eq!(r.total, 0, "a released ring must not take audio");
        // starting capture again takes the memory back and begins at zero
        r.allocate();
        r.push(&[6, 7, 8]);
        assert_eq!(r.total, 3);
        assert_eq!(r.get(0, 3), vec![6, 7, 8]);
        let before_gap = r.generation();
        r.mark_gap();
        assert!(r.generation() > before_gap, "a restart gap also invalidates pending clips");
    }
}
