//! Two SQLite files.
//!
//! birds.db    detections, in BirdNET-Pi's exact table layout, so an existing
//!             database is used in place and the old UI can still read it.
//! shoebill.db everything the old layout has no room for: per-bird choices
//!             (star, ignore, added, seen, set aside), rejected hits with the
//!             reason, a plain-language activity log, and a few named values.
//!
//! The rollups the Species, Timeline, Collection and Stats screens read are
//! in `db/rollups.rs`.

mod rollups;
pub use rollups::{BirdHourCount, SpeciesSummary};

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;

pub struct Db {
    birds: Mutex<Connection>,
    /// A second, read-only connection to birds.db, used by the rollups, so a
    /// slow read for a screen never makes the pipeline wait to save a
    /// detection. Only when the file is in WAL mode, where a reader and the
    /// writer do not block each other; otherwise the rollups share `birds`.
    reader: Mutex<Option<Connection>>,
    state: Mutex<Connection>,
    /// The per-bird summary, kept between requests. See `db/rollups.rs`.
    summaries: Mutex<Option<rollups::SummaryCache>>,
    /// Set when a change made here could not be applied to `summaries`.
    summaries_stale: AtomicBool,
    #[cfg(test)]
    pub(crate) summary_scans: std::sync::atomic::AtomicU32,
}

// Lock order, wherever more than one is held: summaries, reader, birds.
// Saving a detection takes `birds` alone, lets go, then only *tries* `summaries`.

#[derive(Debug, Clone, Serialize)]
pub struct Detection {
    pub id: i64,
    pub date: String,
    pub time: String,
    pub sci: String,
    pub com: String,
    pub confidence: f64,
    pub cutoff: f64,
    pub sens: f64,
    pub file: String,
}

/// A microphone as stored locally. This is deliberately not serializable:
/// capture commands and future pairing secrets must never reach an API response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceRecord {
    pub id: i64,
    pub kind: String,
    pub name: String,
    pub enabled: bool,
    pub device: String,
    pub channels: u16,
    pub command: String,
    pub removed: bool,
}

#[derive(Debug, Clone)]
pub struct NewDetection {
    pub date: String,
    pub time: String,
    pub sci: String,
    pub com: String,
    pub confidence: f64,
    pub lat: f64,
    pub lon: f64,
    pub cutoff: f64,
    pub week: u32,
    pub sens: f64,
    pub overlap: f64,
    pub file: String,
}

/// What you have chosen for one bird. A bird with no choices has no row.
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[cfg_attr(test, derive(ts_rs::TS), ts(export))]
pub struct BirdState {
    pub starred: bool,
    pub ignored: bool,
    pub added: bool,
    /// You have seen this bird yourself, so it shows in colour in the collection.
    pub seen: bool,
    /// You tapped Later on it in the new-birds queue.
    pub skipped: bool,
}

const STATE_COLS: &str = "starred, ignored, added, seen, skipped";

fn state_row(r: &rusqlite::Row, first: usize) -> rusqlite::Result<BirdState> {
    let on = |i: usize| -> rusqlite::Result<bool> { Ok(r.get::<_, i64>(first + i)? != 0) };
    Ok(BirdState { starred: on(0)?, ignored: on(1)?, added: on(2)?, seen: on(3)?, skipped: on(4)? })
}

#[derive(Debug, Clone, Serialize)]
pub struct Rejection {
    pub date: String,
    pub time: String,
    pub sci: String,
    pub com: String,
    pub confidence: f64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub ts: String,
    pub kind: String,
    pub text: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Day {
    pub date: String,
    pub detections: i64,
    pub species: i64,
}

const DET_COLS: &str = "rowid, Date, Time, Sci_Name, Com_Name, Confidence, Cutoff, Sens, File_Name";

fn source_row(r: &rusqlite::Row) -> rusqlite::Result<SourceRecord> {
    Ok(SourceRecord {
        id: r.get(0)?,
        kind: r.get(1)?,
        name: r.get(2)?,
        enabled: r.get::<_, i64>(3)? != 0,
        device: r.get(4)?,
        channels: r.get(5)?,
        command: r.get(6)?,
        removed: r.get::<_, i64>(7)? != 0,
    })
}

fn det_row(r: &rusqlite::Row) -> rusqlite::Result<Detection> {
    Ok(Detection {
        id: r.get(0)?,
        date: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        time: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        sci: r.get(3)?,
        com: r.get(4)?,
        confidence: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
        cutoff: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0),
        sens: r.get::<_, Option<f64>>(7)?.unwrap_or(1.0),
        file: r.get(8)?,
    })
}

impl Db {
    /// `own_birds` is true when shoebill is the one writing detections. Only
    /// then may the journal be switched to WAL (if `wal` says so); in web-only
    /// mode the file is left exactly as its owner keeps it.
    pub fn open(birds_path: &Path, state_path: &Path, own_birds: bool, wal: bool) -> Result<Db> {
        if let Some(dir) = birds_path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        if let Some(dir) = state_path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let birds = Connection::open(birds_path)
            .with_context(|| format!("cannot open {}", birds_path.display()))?;
        birds.busy_timeout(Duration::from_secs(5))?;
        if own_birds {
            birds.execute_batch(
                "CREATE TABLE IF NOT EXISTS detections (
                   Date DATE,
                   Time TIME,
                   Sci_Name VARCHAR(100) NOT NULL,
                   Com_Name VARCHAR(100) NOT NULL,
                   Confidence FLOAT,
                   Lat FLOAT,
                   Lon FLOAT,
                   Cutoff FLOAT,
                   Week INT,
                   Sens FLOAT,
                   Overlap FLOAT,
                   File_Name VARCHAR(100) NOT NULL);
                 CREATE INDEX IF NOT EXISTS \"detections_Com_Name\" ON \"detections\" (\"Com_Name\");
                 CREATE INDEX IF NOT EXISTS \"detections_Sci_Name\" ON \"detections\" (\"Sci_Name\");
                 CREATE INDEX IF NOT EXISTS \"detections_Date_Time\" ON \"detections\" (\"Date\" DESC, \"Time\" DESC);",
            )?;
            if wal {
                let _: String = birds.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
            }
        }

        let mode: String = birds.query_row("PRAGMA journal_mode", [], |r| r.get(0))?;
        let reader = if mode.eq_ignore_ascii_case("wal") {
            let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI;
            match Connection::open_with_flags(birds_path, flags).and_then(|c| c.busy_timeout(Duration::from_secs(5)).map(|_| c)) {
                Ok(c) => Some(c),
                Err(e) => {
                    tracing::warn!("no second connection to {}: {e}; screens will share the main one", birds_path.display());
                    None
                }
            }
        } else {
            None
        };

        let state = Connection::open(state_path)
            .with_context(|| format!("cannot open {}", state_path.display()))?;
        state.busy_timeout(Duration::from_secs(5))?;
        let _: String = state.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        state.execute_batch(
            "CREATE TABLE IF NOT EXISTS birds (
               sci TEXT PRIMARY KEY,
               starred INTEGER NOT NULL DEFAULT 0,
               ignored INTEGER NOT NULL DEFAULT 0,
               added INTEGER NOT NULL DEFAULT 0,
               updated TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS rejections (
               id INTEGER PRIMARY KEY,
               date TEXT NOT NULL,
               time TEXT NOT NULL,
               sci TEXT NOT NULL,
               com TEXT NOT NULL,
               confidence REAL NOT NULL,
               reason TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS rejections_date ON rejections (date, sci);
             CREATE TABLE IF NOT EXISTS events (
               id INTEGER PRIMARY KEY,
               ts TEXT NOT NULL,
               kind TEXT NOT NULL,
               text TEXT NOT NULL,
               detail TEXT NOT NULL DEFAULT '');
             CREATE TABLE IF NOT EXISTS meta (
               key TEXT PRIMARY KEY,
               value TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS sources (
               id INTEGER PRIMARY KEY,
               kind TEXT NOT NULL,
               name TEXT NOT NULL,
               enabled INTEGER NOT NULL DEFAULT 1,
               device TEXT NOT NULL DEFAULT '',
               channels INTEGER NOT NULL DEFAULT 2,
               command TEXT NOT NULL DEFAULT '',
               removed INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE IF NOT EXISTS detection_sources (
               detection_id INTEGER NOT NULL,
               source_id INTEGER NOT NULL,
               confidence REAL NOT NULL,
               PRIMARY KEY (detection_id, source_id));
             CREATE INDEX IF NOT EXISTS detection_sources_source ON detection_sources (source_id, detection_id);",
        )?;
        // Columns added after the first release. An older shoebill still reads
        // and writes this table correctly with them present.
        let mut have: Vec<String> = Vec::new();
        {
            let mut st = state.prepare("SELECT name FROM pragma_table_info('birds')")?;
            for name in st.query_map([], |r| r.get::<_, String>(0))? {
                have.push(name?);
            }
        }
        for col in ["seen", "skipped"] {
            if !have.iter().any(|c| c == col) {
                state.execute_batch(&format!("ALTER TABLE birds ADD COLUMN {col} INTEGER NOT NULL DEFAULT 0"))?;
            }
        }
        // The new-birds queue starts on the day this version first runs, so an
        // existing database does not open with every bird waiting in it.
        state.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('queue_since', ?1)",
            [chrono::Local::now().format("%Y-%m-%d").to_string()],
        )?;
        Ok(Db {
            birds: Mutex::new(birds),
            reader: Mutex::new(reader),
            state: Mutex::new(state),
            summaries: Mutex::new(None),
            summaries_stale: AtomicBool::new(false),
            #[cfg(test)]
            summary_scans: Default::default(),
        })
    }

    pub fn has_detections_table(&self) -> bool {
        let c = self.birds.lock().unwrap();
        c.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='detections'", [], |_| Ok(()))
            .optional()
            .ok()
            .flatten()
            .is_some()
    }

    // ---- detections -------------------------------------------------------

    pub fn insert_detection(&self, d: &NewDetection) -> Result<i64> {
        let id = {
            let c = self.birds.lock().unwrap();
            c.execute(
                "INSERT INTO detections VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![d.date, d.time, d.sci, d.com, d.confidence, d.lat, d.lon, d.cutoff, d.week, d.sens, d.overlap, d.file],
            )?;
            c.last_insert_rowid()
        };
        self.note_insert(id, d);
        Ok(id)
    }

    /// Many rows at once, in one transaction. Used for demo data.
    pub fn insert_detections(&self, rows: &[NewDetection]) -> Result<()> {
        let mut c = self.birds.lock().unwrap();
        let tx = c.transaction()?;
        {
            let mut st = tx.prepare("INSERT INTO detections VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)")?;
            for d in rows {
                st.execute(params![d.date, d.time, d.sci, d.com, d.confidence, d.lat, d.lon, d.cutoff, d.week, d.sens, d.overlap, d.file])?;
            }
        }
        tx.commit()?;
        self.summaries_stale.store(true, Ordering::Release);
        Ok(())
    }

    pub fn detections_on(&self, date: &str) -> Result<Vec<Detection>> {
        let c = self.birds.lock().unwrap();
        let mut st = c.prepare(&format!("SELECT {DET_COLS} FROM detections WHERE Date = ?1 ORDER BY Time ASC, rowid ASC"))?;
        let rows = st.query_map([date], det_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn recent_detections(&self, limit: u32) -> Result<Vec<Detection>> {
        let c = self.birds.lock().unwrap();
        let mut st = c.prepare(&format!("SELECT {DET_COLS} FROM detections ORDER BY Date DESC, Time DESC LIMIT ?1"))?;
        let rows = st.query_map([limit], det_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn detection(&self, id: i64) -> Result<Option<Detection>> {
        let c = self.birds.lock().unwrap();
        Ok(c.query_row(&format!("SELECT {DET_COLS} FROM detections WHERE rowid = ?1"), [id], det_row).optional()?)
    }

    pub fn delete_detection(&self, id: i64) -> Result<bool> {
        let c = self.birds.lock().unwrap();
        let gone = c.execute("DELETE FROM detections WHERE rowid = ?1", [id])? > 0;
        self.summaries_stale.store(true, Ordering::Release);
        Ok(gone)
    }

    pub fn days(&self, limit: u32) -> Result<Vec<Day>> {
        let c = self.birds.lock().unwrap();
        let mut st = c.prepare(
            "SELECT Date, COUNT(*), COUNT(DISTINCT Sci_Name) FROM detections
             WHERE Date IS NOT NULL GROUP BY Date ORDER BY Date DESC LIMIT ?1",
        )?;
        let rows = st
            .query_map([limit], |r| Ok(Day { date: r.get(0)?, detections: r.get(1)?, species: r.get(2)? }))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The nearest day with detections before / after `date`.
    pub fn neighbours(&self, date: &str) -> Result<(Option<String>, Option<String>)> {
        let c = self.birds.lock().unwrap();
        let prev = c
            .query_row("SELECT MAX(Date) FROM detections WHERE Date < ?1", [date], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten();
        let next = c
            .query_row("SELECT MIN(Date) FROM detections WHERE Date > ?1", [date], |r| r.get::<_, Option<String>>(0))
            .optional()?
            .flatten();
        Ok((prev, next))
    }

    pub fn total_detections(&self) -> i64 {
        let c = self.birds.lock().unwrap();
        c.query_row("SELECT COUNT(*) FROM detections", [], |r| r.get(0)).unwrap_or(0)
    }

    pub fn birds_journal_mode(&self, mode: Option<&str>) -> Result<String> {
        let mut reader = self.reader.lock().unwrap();
        if mode.is_some() {
            // The mode can only change while nothing else has the file open.
            *reader = None;
        }
        let c = self.birds.lock().unwrap();
        let sql = match mode {
            Some("wal") => "PRAGMA journal_mode=WAL",
            Some("delete") => "PRAGMA journal_mode=DELETE",
            _ => "PRAGMA journal_mode",
        };
        Ok(c.query_row(sql, [], |r| r.get(0))?)
    }

    // ---- per-bird choices -------------------------------------------------

    pub fn bird_states(&self) -> HashMap<String, BirdState> {
        let c = self.state.lock().unwrap();
        let mut out = HashMap::new();
        if let Ok(mut st) = c.prepare(&format!("SELECT sci, {STATE_COLS} FROM birds")) {
            let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, state_row(r, 1)?)));
            if let Ok(rows) = rows {
                for row in rows.flatten() {
                    out.insert(row.0, row.1);
                }
            }
        }
        out
    }

    pub fn bird_state(&self, sci: &str) -> BirdState {
        let c = self.state.lock().unwrap();
        c.query_row(&format!("SELECT {STATE_COLS} FROM birds WHERE sci = ?1"), [sci], |r| state_row(r, 0))
            .optional()
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    pub fn set_bird_state(&self, sci: &str, s: BirdState, now: &str) -> Result<()> {
        let c = self.state.lock().unwrap();
        if s == BirdState::default() {
            c.execute("DELETE FROM birds WHERE sci = ?1", [sci])?;
        } else {
            c.execute(
                "INSERT INTO birds (sci, starred, ignored, added, seen, skipped, updated) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(sci) DO UPDATE SET starred = ?2, ignored = ?3, added = ?4, seen = ?5, skipped = ?6, updated = ?7",
                params![sci, s.starred as i64, s.ignored as i64, s.added as i64, s.seen as i64, s.skipped as i64, now],
            )?;
        }
        Ok(())
    }

    // ---- microphones ------------------------------------------------------

    /// Add source 1 once, copying the original capture settings. Later starts
    /// must not overwrite the name, on/off state or anything else saved here.
    pub fn ensure_builtin_source(&self, capture: &crate::config::Capture) -> Result<SourceRecord> {
        let c = self.state.lock().unwrap();
        c.execute(
            "INSERT OR IGNORE INTO sources (id, kind, name, enabled, device, channels, command, removed)
             VALUES (1, 'builtin', 'This device’s microphone', ?1, ?2, ?3, ?4, 0)",
            params![capture.enabled, capture.device, capture.channels, capture.command],
        )?;
        c.query_row(
            "SELECT id, kind, name, enabled, device, channels, command, removed FROM sources WHERE id = 1",
            [],
            source_row,
        )
        .map_err(Into::into)
    }

    /// All sources, including removed ones whose names old detections still need.
    pub fn sources(&self) -> Result<Vec<SourceRecord>> {
        let c = self.state.lock().unwrap();
        let mut st = c.prepare("SELECT id, kind, name, enabled, device, channels, command, removed FROM sources ORDER BY id")?;
        let rows = st.query_map([], source_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn source(&self, id: i64) -> Result<Option<SourceRecord>> {
        let c = self.state.lock().unwrap();
        Ok(c.query_row(
            "SELECT id, kind, name, enabled, device, channels, command, removed FROM sources WHERE id = ?1",
            [id],
            source_row,
        )
        .optional()?)
    }

    /// Change only the on/off state. Removed sources are not brought back.
    pub fn set_source_enabled(&self, id: i64, enabled: bool) -> Result<bool> {
        let c = self.state.lock().unwrap();
        Ok(c.execute("UPDATE sources SET enabled = ?2 WHERE id = ?1 AND removed = 0", params![id, enabled])? > 0)
    }

    #[cfg(test)]
    pub(crate) fn set_source_removed_for_test(&self, id: i64, removed: bool) {
        let c = self.state.lock().unwrap();
        c.execute("UPDATE sources SET removed = ?2 WHERE id = ?1", params![id, removed]).unwrap();
    }

    // ---- named values -----------------------------------------------------

    pub fn meta(&self, key: &str) -> Option<String> {
        let c = self.state.lock().unwrap();
        c.query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0)).optional().ok().flatten()
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        let c = self.state.lock().unwrap();
        c.execute("INSERT INTO meta (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = ?2", params![key, value])?;
        Ok(())
    }

    /// Birds first heard on or after this day wait in the new-birds queue.
    pub fn queue_since(&self) -> String {
        self.meta("queue_since").unwrap_or_default()
    }

    // ---- rejected hits ----------------------------------------------------

    pub fn insert_rejection(&self, r: &Rejection) -> Result<()> {
        let c = self.state.lock().unwrap();
        c.execute(
            "INSERT INTO rejections (date, time, sci, com, confidence, reason) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![r.date, r.time, r.sci, r.com, r.confidence, r.reason],
        )?;
        Ok(())
    }

    pub fn rejections_on(&self, date: &str) -> Result<Vec<Rejection>> {
        let c = self.state.lock().unwrap();
        let mut st = c.prepare(
            "SELECT date, time, sci, com, confidence, reason FROM rejections WHERE date = ?1 ORDER BY time DESC, id DESC",
        )?;
        let rows = st
            .query_map([date], |r| {
                Ok(Rejection { date: r.get(0)?, time: r.get(1)?, sci: r.get(2)?, com: r.get(3)?, confidence: r.get(4)?, reason: r.get(5)? })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn prune_rejections(&self, before_date: &str) -> Result<usize> {
        let c = self.state.lock().unwrap();
        Ok(c.execute("DELETE FROM rejections WHERE date < ?1", [before_date])?)
    }

    // ---- activity log -----------------------------------------------------

    pub fn log_event(&self, ts: &str, kind: &str, text: &str, detail: &str) {
        let c = self.state.lock().unwrap();
        let _ = c.execute("INSERT INTO events (ts, kind, text, detail) VALUES (?1, ?2, ?3, ?4)", params![ts, kind, text, detail]);
        let _ = c.execute("DELETE FROM events WHERE id <= (SELECT MAX(id) FROM events) - 2000", []);
    }

    pub fn recent_events(&self, limit: u32) -> Vec<Event> {
        let c = self.state.lock().unwrap();
        let mut out = Vec::new();
        if let Ok(mut st) = c.prepare("SELECT ts, kind, text, detail FROM events ORDER BY id DESC LIMIT ?1") {
            if let Ok(rows) = st.query_map([limit], |r| Ok(Event { ts: r.get(0)?, kind: r.get(1)?, text: r.get(2)?, detail: r.get(3)? })) {
                out.extend(rows.flatten());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("shoebill-test-{}-{:?}", std::process::id(), std::thread::current().id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn source_migration_is_additive_idempotent_and_preserves_choices() {
        let d = temp();
        let db = Db::open(&d.join("birds.db"), &d.join("shoebill.db"), true, true).unwrap();
        let before: Vec<String> = {
            let c = db.birds.lock().unwrap();
            let mut st = c.prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name").unwrap();
            st.query_map([], |r| Ok(format!("{}:{}:{}:{:?}", r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        let capture = crate::config::Capture {
            enabled: true,
            device: "garden mic".into(),
            channels: 1,
            command: "custom capture".into(),
        };
        let first = db.ensure_builtin_source(&capture).unwrap();
        assert_eq!(first.id, 1);
        assert_eq!(first.kind, "builtin");
        assert_eq!(first.name, "This device’s microphone");
        assert!(first.enabled);
        assert_eq!((first.device.as_str(), first.channels, first.command.as_str()), ("garden mic", 1, "custom capture"));
        assert!(db.set_source_enabled(1, false).unwrap());
        {
            let c = db.state.lock().unwrap();
            c.execute("UPDATE sources SET name = 'Patio' WHERE id = 1", []).unwrap();
            assert_eq!(c.query_row("SELECT COUNT(*) FROM detection_sources", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
        }
        let second = db.ensure_builtin_source(&crate::config::Capture::default()).unwrap();
        assert_eq!(second.name, "Patio");
        assert!(!second.enabled, "a restart must preserve the microphone switch");
        assert_eq!((second.device.as_str(), second.channels, second.command.as_str()), ("garden mic", 1, "custom capture"));
        assert_eq!(db.sources().unwrap().len(), 1);
        let after: Vec<String> = {
            let c = db.birds.lock().unwrap();
            let mut st = c.prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name").unwrap();
            st.query_map([], |r| Ok(format!("{}:{}:{}:{:?}", r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<String>>(3)?)))
                .unwrap()
                .collect::<rusqlite::Result<Vec<_>>>()
                .unwrap()
        };
        assert_eq!(after, before, "sources must never alter birds.db's schema");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn detections_and_birds() {
        let d = temp();
        let db = Db::open(&d.join("birds.db"), &d.join("shoebill.db"), true, true).unwrap();
        assert!(db.has_detections_table());
        assert_eq!(db.birds_journal_mode(None).unwrap(), "wal");
        let id = db
            .insert_detection(&NewDetection {
                date: "2026-12-17".into(),
                time: "03:44:24".into(),
                sci: "Gymnorhina tibicen".into(),
                com: "Australian Magpie".into(),
                confidence: 0.8151,
                lat: 34.0349,
                lon: -118.503,
                cutoff: 0.7,
                week: 51,
                sens: 1.25,
                overlap: 0.0,
                file: "Australian_Magpie-82-2026-12-17-birdnet-03:44:24.wav".into(),
            })
            .unwrap();
        let rows = db.detections_on("2026-12-17").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, id);
        assert_eq!(db.days(10).unwrap()[0].species, 1);

        let s = BirdState { starred: true, added: true, seen: true, ..BirdState::default() };
        db.set_bird_state("Gymnorhina tibicen", s, "now").unwrap();
        assert_eq!(db.bird_state("Gymnorhina tibicen"), s);
        db.set_bird_state("Gymnorhina tibicen", BirdState::default(), "now").unwrap();
        assert!(db.bird_states().is_empty());

        assert!(db.delete_detection(id).unwrap());
        assert_eq!(db.total_detections(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
