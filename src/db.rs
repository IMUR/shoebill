//! Two SQLite files.
//!
//! birds.db    detections, in BirdNET-Pi's exact table layout, so an existing
//!             database is used in place and the old UI can still read it.
//! shoebill.db everything the old layout has no room for: per-bird choices
//!             (star, ignore, added), rejected hits with the reason, and a
//!             plain-language activity log.

use anyhow::{Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

pub struct Db {
    birds: Mutex<Connection>,
    state: Mutex<Connection>,
}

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

#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
pub struct BirdState {
    pub starred: bool,
    pub ignored: bool,
    pub added: bool,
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
               detail TEXT NOT NULL DEFAULT '');",
        )?;
        Ok(Db { birds: Mutex::new(birds), state: Mutex::new(state) })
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
        let c = self.birds.lock().unwrap();
        c.execute(
            "INSERT INTO detections VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![d.date, d.time, d.sci, d.com, d.confidence, d.lat, d.lon, d.cutoff, d.week, d.sens, d.overlap, d.file],
        )?;
        Ok(c.last_insert_rowid())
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
        Ok(c.execute("DELETE FROM detections WHERE rowid = ?1", [id])? > 0)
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
        if let Ok(mut st) = c.prepare("SELECT sci, starred, ignored, added FROM birds") {
            let rows = st.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    BirdState { starred: r.get::<_, i64>(1)? != 0, ignored: r.get::<_, i64>(2)? != 0, added: r.get::<_, i64>(3)? != 0 },
                ))
            });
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
        c.query_row("SELECT starred, ignored, added FROM birds WHERE sci = ?1", [sci], |r| {
            Ok(BirdState { starred: r.get::<_, i64>(0)? != 0, ignored: r.get::<_, i64>(1)? != 0, added: r.get::<_, i64>(2)? != 0 })
        })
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
                "INSERT INTO birds (sci, starred, ignored, added, updated) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(sci) DO UPDATE SET starred = ?2, ignored = ?3, added = ?4, updated = ?5",
                params![sci, s.starred as i64, s.ignored as i64, s.added as i64, now],
            )?;
        }
        Ok(())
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

        let s = BirdState { starred: true, ignored: false, added: true };
        db.set_bird_state("Gymnorhina tibicen", s, "now").unwrap();
        assert_eq!(db.bird_state("Gymnorhina tibicen"), s);
        db.set_bird_state("Gymnorhina tibicen", BirdState::default(), "now").unwrap();
        assert!(db.bird_states().is_empty());

        assert!(db.delete_detection(id).unwrap());
        assert_eq!(db.total_detections(), 0);
        let _ = std::fs::remove_dir_all(&d);
    }
}
