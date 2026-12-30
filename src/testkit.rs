//! A small, hand-written world for tests: a real `App` on temporary files,
//! with a handful of detections whose every number is known.
//!
//! "Today" in this world is 2026-12-17, and the new-birds queue starts on
//! 2026-12-12. The bird model is not running; the local list is set by hand.

use crate::app::App;
use crate::config::Config;
use crate::db::{BirdState, Db, NewDetection, Rejection, SourceRecord};
use crate::names::Names;
use crate::seed;
use std::path::PathBuf;
use std::sync::Arc;

pub const TODAY: &str = "2026-12-17";

pub const FINCH: &str = "Haemorhous mexicanus";
pub const OWL: &str = "Bubo virginianus";
pub const ANNA: &str = "Calypte anna";
pub const CROW: &str = "Corvus brachyrhynchos";
pub const THRUSH: &str = "Catharus guttatus";
pub const ALLEN: &str = "Selasphorus sasin";
pub const PHOEBE: &str = "Sayornis nigricans";
pub const PARROT: &str = "Amazona viridigenalis";
pub const MAGPIE: &str = "Pica pica";
pub const TURKEY: &str = "Meleagris gallopavo";

/// Removes the temporary folder when the test ends.
pub struct World {
    pub dir: PathBuf,
    pub app: Arc<App>,
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

pub fn det(date: &str, time: &str, sci: &str, com: &str, confidence: f64) -> NewDetection {
    NewDetection {
        date: date.into(),
        time: time.into(),
        sci: sci.into(),
        com: com.into(),
        confidence,
        lat: 34.0349,
        lon: -118.503,
        cutoff: 0.7,
        week: 48,
        sens: 1.25,
        overlap: 0.0,
        file: format!("{}-{}-{date}-birdnet-{time}.wav", crate::names::safe(com), (confidence * 100.0).round()),
    }
}

/// An `App` with names and a local list but no detections. `tag` must be
/// different in every test, because tests run side by side.
pub fn empty(tag: &str) -> World {
    empty_as(tag, "", "")
}

/// `empty`, with a device owner: the first start copies these into the
/// database, exactly as on a device with a passphrase in its config.
pub fn empty_as(tag: &str, user: &str, password: &str) -> World {
    let dir = std::env::temp_dir().join(format!("shoebill-world-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut cfg = Config::default();
    cfg.auth.user = user.to_string();
    cfg.auth.password = password.to_string();
    cfg.paths.data_dir = dir.clone();
    cfg.paths.birds_db = dir.join("birds.db");
    cfg.paths.clips_dir = dir.join("clips");
    cfg.paths.model_dir = dir.join("model");
    cfg.capture.enabled = false;
    cfg.worker.enabled = false;
    cfg.location.name = "Santa Monica, CA 90402".into();
    seed::write_labels(&cfg.paths.model_dir).unwrap();
    let db = Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), true, true).unwrap();
    db.ensure_builtin_source(&cfg.capture).unwrap();
    db.set_meta("queue_since", "2026-12-12").unwrap();
    let names = Names::load(&cfg.paths.model_dir, "en");
    let app = Arc::new(App::new(cfg, dir.join("shoebill.toml"), db, names, false));
    {
        let mut sp = app.species.write().unwrap();
        sp.local = [FINCH, OWL, ANNA, CROW, THRUSH, ALLEN, PHOEBE].iter().map(|s| s.to_string()).collect();
        sp.loaded = true;
        sp.week = 48;
    }
    World { dir, app }
}

/// `world`, with a device owner (see `empty_as`).
pub fn world_with(tag: &str, user: &str, password: &str) -> World {
    let w = empty_as(tag, user, password);
    let db = &w.app.db;
    for d in [
        det("2026-12-10", "07:15:00", FINCH, "House Finch", 0.85),
        det("2026-12-17", "08:10:00", ANNA, "Anna's Hummingbird", 0.91),
    ] {
        db.insert_detection(&d).unwrap();
    }
    w
}

/// The world most tests use.
///
/// Saved detections:
///   12-01  07:10 Finch .81   08:00 Crow .90    22:30 Owl .77     <- the first day of recordings
///   12-10  07:15 Finch .85   07:45 Finch .93   09:00 Anna .88
///   12-15  06:00 Crow .80
///   12-16  07:05 Finch .80   16:20 Thrush .90
///   12-17  08:10 Anna .91    08:40 Allen .86   09:00 Finch .79   09:30 Crow .95
///
/// Choices: Finch starred and seen, Anna starred, Crow ignored, Parrot added
/// (never heard). Heard but not saved: Magpie twice and Turkey once (not
/// expected here), Crow once (ignored).
pub fn world(tag: &str) -> World {
    let w = empty(tag);
    let db = &w.app.db;
    for d in [
        det("2026-12-01", "07:10:00", FINCH, "House Finch", 0.81),
        det("2026-12-01", "08:00:00", CROW, "American Crow", 0.90),
        det("2026-12-01", "22:30:00", OWL, "Great Horned Owl", 0.77),
        det("2026-12-10", "07:15:00", FINCH, "House Finch", 0.85),
        det("2026-12-10", "07:45:00", FINCH, "House Finch", 0.93),
        det("2026-12-10", "09:00:00", ANNA, "Anna's Hummingbird", 0.88),
        det("2026-12-15", "06:00:00", CROW, "American Crow", 0.80),
        det("2026-12-16", "07:05:00", FINCH, "House Finch", 0.80),
        det("2026-12-16", "16:20:00", THRUSH, "Hermit Thrush", 0.90),
        det("2026-12-17", "08:10:00", ANNA, "Anna's Hummingbird", 0.91),
        det("2026-12-17", "08:40:00", ALLEN, "Allen's Hummingbird", 0.86),
        det("2026-12-17", "09:00:00", FINCH, "House Finch", 0.79),
        det("2026-12-17", "09:30:00", CROW, "American Crow", 0.95),
    ] {
        db.insert_detection(&d).unwrap();
    }
    let now = "2026-12-17 12:00:00";
    db.set_bird_state(FINCH, BirdState { starred: true, seen: true, ..Default::default() }, now).unwrap();
    db.set_bird_state(ANNA, BirdState { starred: true, ..Default::default() }, now).unwrap();
    db.set_bird_state(CROW, BirdState { ignored: true, ..Default::default() }, now).unwrap();
    db.set_bird_state(PARROT, BirdState { added: true, ..Default::default() }, now).unwrap();
    for (date, time, sci, com, reason) in [
        ("2026-12-05", "12:00:00", TURKEY, "Wild Turkey", "not_local"),
        ("2026-12-16", "08:00:00", MAGPIE, "Eurasian Magpie", "not_local"),
        ("2026-12-17", "06:30:00", MAGPIE, "Eurasian Magpie", "not_local"),
        ("2026-12-17", "10:00:00", CROW, "American Crow", "ignored"),
    ] {
        db.insert_rejection(&Rejection { date: date.into(), time: time.into(), sci: sci.into(), com: com.into(), confidence: 0.8, reason: reason.into(), source: None }).unwrap();
    }
    w
}

/// Register an extra command source on a running world, the way a start-up
/// with `[[command_sources]]` in its config would. Returns its id.
pub fn add_command_source(w: &World, id: i64, name: &str, command: &str, channels: u16, enabled: bool) -> i64 {
    let rec = SourceRecord { id, kind: "command".into(), name: name.into(), enabled, device: String::new(), channels, command: command.into(), removed: false };
    w.app.db.add_source(&rec).unwrap();
    let rt = w.app.add_runtime(rec.clone());
    rt.enabled.send_replace(enabled);
    id
}
