//! Shared state for every task in the process.

use crate::config::Config;
use crate::db::Db;
use crate::names::Names;
use crate::worker;
use chrono::{DateTime, Local};
use serde::Serialize;
use std::collections::HashSet;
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
    /// Live audio frames: 16-bit little-endian mono at LIVE_RATE.
    pub live: broadcast::Sender<Arc<Vec<u8>>>,
    pub ring: Mutex<Ring>,
    pub status: Mutex<Status>,
    pub species: RwLock<Species>,
    pub worker: OnceLock<worker::Handle>,
    pub restart_capture: Notify,
    /// Source 1's saved on/off state. Capture follows the latest value.
    pub source1_enabled: watch::Sender<bool>,
    /// Serializes database + watch updates so concurrent rapid toggles cannot
    /// leave capture following a different value from the saved source row.
    pub source_update: tokio::sync::Mutex<()>,
    pub refresh_species: Notify,
    pub last_hearing: Mutex<Option<String>>,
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
    pub capture_ok: bool,
    pub capture_error: String,
    /// Peak level of the last second of audio, in dB below full scale.
    pub level_db: f32,
    #[serde(skip)]
    pub last_audio: Option<Instant>,
    pub worker_ok: bool,
    pub worker_runtime: String,
    pub worker_error: String,
    pub last_score_ms: u64,
    /// The most memory the worker has held, in MB.
    pub worker_peak_mb: Option<f64>,
    pub last_chunk: String,
    pub chunks: u64,
    pub dropped_chunks: u64,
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
pub struct Ring {
    buf: Vec<i16>,
    /// Samples written since the process started.
    pub total: u64,
    /// Where the current unbroken stretch of audio began.
    pub epoch: u64,
    last_push: SystemTime,
}

impl Ring {
    pub fn new() -> Ring {
        Ring { buf: vec![0; RING_SECONDS * RATE as usize], total: 0, epoch: 0, last_push: SystemTime::now() }
    }

    pub fn push(&mut self, samples: &[i16]) {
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
    }

    pub fn oldest(&self) -> u64 {
        self.total.saturating_sub(self.buf.len() as u64)
    }

    /// Samples in [start, end), clipped to what the ring still holds.
    pub fn get(&self, start: u64, end: u64) -> Vec<i16> {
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
        let (live, _) = broadcast::channel(64);
        // Before the config and database move into the struct: the first start
        // copies the file's credentials into the database.
        let signin = crate::signin::Signin::load(&db, &cfg.auth.user, &cfg.auth.password);
        let source1_enabled = db.source(1).ok().flatten().map(|s| s.enabled).unwrap_or(cfg.capture.enabled);
        let (source1_enabled, _) = watch::channel(source1_enabled);
        App {
            photos: crate::photos::Cache::new(cfg.paths.data_dir.join("photos")),
            cfg: RwLock::new(cfg),
            cfg_path,
            db,
            names,
            bus,
            live,
            ring: Mutex::new(Ring::new()),
            status: Mutex::new(Status::default()),
            species: RwLock::new(Species::default()),
            worker: OnceLock::new(),
            restart_capture: Notify::new(),
            source1_enabled,
            source_update: tokio::sync::Mutex::new(()),
            refresh_species: Notify::new(),
            last_hearing: Mutex::new(None),
            signin,
            setup: crate::setup::Setup::new(),
            https: std::sync::atomic::AtomicBool::new(false),
            started: Instant::now(),
            ffmpeg,
        }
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
        let ts = now_ts();
        self.db.log_event(&ts, kind, text, detail);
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
}
