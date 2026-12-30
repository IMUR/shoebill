//! Made-up birds, for working on the UI without a Pi, a microphone or the
//! bird model. `shoebill seed-demo --data-dir DIR` fills a folder with 60 days
//! of detections, short synthetic recordings, bird choices and a config; then
//! `shoebill run --config DIR/shoebill.toml` serves it like the real thing.
//!
//! The same generator feeds the tests, so it must stay deterministic: the same
//! date and hour always give the same rows.

use crate::app::App;
use crate::config::Config;
use crate::db::{BirdState, Db, NewDetection, Rejection};
use crate::names;
use anyhow::{Context, Result};
use chrono::NaiveDate;
use std::path::{Path, PathBuf};

pub const DAYS: u32 = 60;
const LABELS_FILE: &str = "BirdNET_GLOBAL_6K_V2.4_Model_FP16_Labels.txt";
const SPECIES_FILE: &str = "demo-species.json";

pub struct SeedBird {
    pub sci: &'static str,
    pub com: &'static str,
    /// Roughly how many detections in one of its busy hours.
    rate: f32,
    /// Its busy hours of the day.
    hours: &'static [u32],
    /// First heard this many days before "today".
    pub first_days_ago: u32,
    /// Share of days it stays silent.
    quiet: f32,
}

/// Birds of a Santa Monica garden, the same set as the design mockup.
pub const BIRDS: &[SeedBird] = &[
    SeedBird { sci: "Haemorhous mexicanus", com: "House Finch", rate: 3.0, hours: &[6, 7, 8, 9, 15, 16], first_days_ago: 59, quiet: 0.04 },
    SeedBird { sci: "Calypte anna", com: "Anna's Hummingbird", rate: 2.0, hours: &[7, 8, 9, 10, 11, 14, 15], first_days_ago: 59, quiet: 0.06 },
    SeedBird { sci: "Sayornis nigricans", com: "Black Phoebe", rate: 1.5, hours: &[8, 9, 10, 13, 14, 15, 16], first_days_ago: 59, quiet: 0.12 },
    SeedBird { sci: "Melozone crissalis", com: "California Towhee", rate: 1.5, hours: &[6, 7, 16, 17, 18], first_days_ago: 59, quiet: 0.1 },
    SeedBird { sci: "Spinus psaltria", com: "Lesser Goldfinch", rate: 1.5, hours: &[8, 9, 10, 11], first_days_ago: 59, quiet: 0.14 },
    SeedBird { sci: "Zenaida macroura", com: "Mourning Dove", rate: 1.5, hours: &[6, 7, 8, 15, 16, 17], first_days_ago: 59, quiet: 0.1 },
    SeedBird { sci: "Corvus brachyrhynchos", com: "American Crow", rate: 2.0, hours: &[7, 8, 9, 12, 15, 16], first_days_ago: 59, quiet: 0.08 },
    SeedBird { sci: "Mimus polyglottos", com: "Northern Mockingbird", rate: 1.2, hours: &[5, 6, 7, 19, 20, 21, 22], first_days_ago: 59, quiet: 0.15 },
    SeedBird { sci: "Thryomanes bewickii", com: "Bewick's Wren", rate: 1.0, hours: &[6, 7, 8, 9], first_days_ago: 59, quiet: 0.3 },
    SeedBird { sci: "Zonotrichia leucophrys", com: "White-crowned Sparrow", rate: 1.2, hours: &[7, 8, 9, 15, 16], first_days_ago: 55, quiet: 0.2 },
    SeedBird { sci: "Setophaga coronata", com: "Yellow-rumped Warbler", rate: 1.2, hours: &[8, 9, 10, 11, 14], first_days_ago: 52, quiet: 0.25 },
    SeedBird { sci: "Buteo lineatus", com: "Red-shouldered Hawk", rate: 0.6, hours: &[10, 11, 12, 13], first_days_ago: 47, quiet: 0.5 },
    SeedBird { sci: "Bubo virginianus", com: "Great Horned Owl", rate: 0.7, hours: &[0, 1, 2, 3, 4, 21, 22, 23], first_days_ago: 40, quiet: 0.45 },
    SeedBird { sci: "Junco hyemalis", com: "Dark-eyed Junco", rate: 0.9, hours: &[7, 8, 9, 15, 16], first_days_ago: 33, quiet: 0.3 },
    SeedBird { sci: "Psaltriparus minimus", com: "Bushtit", rate: 0.8, hours: &[9, 10, 11, 14, 15], first_days_ago: 28, quiet: 0.35 },
    SeedBird { sci: "Catharus guttatus", com: "Hermit Thrush", rate: 0.6, hours: &[6, 7, 16], first_days_ago: 3, quiet: 0.2 },
    SeedBird { sci: "Selasphorus sasin", com: "Allen's Hummingbird", rate: 0.6, hours: &[8, 9, 14], first_days_ago: 1, quiet: 0.0 },
];

/// Expected at the location but never heard, so the Local birds page has
/// both kinds of row.
pub const LOCAL_NOT_HEARD: &[(&str, &str)] = &[
    ("Aphelocoma californica", "California Scrub-Jay"),
    ("Accipiter cooperii", "Cooper's Hawk"),
    ("Pipilo maculatus", "Spotted Towhee"),
    ("Melospiza melodia", "Song Sparrow"),
    ("Baeolophus inornatus", "Oak Titmouse"),
    ("Sialia mexicana", "Western Bluebird"),
    ("Bombycilla cedrorum", "Cedar Waxwing"),
    ("Icterus cucullatus", "Hooded Oriole"),
    ("Leiothlypis celata", "Orange-crowned Warbler"),
    ("Turdus migratorius", "American Robin"),
    ("Columba livia", "Rock Pigeon"),
];

/// Known to the model but not expected here: what you can find and add.
pub const NOT_LOCAL: &[(&str, &str)] = &[
    ("Pica pica", "Eurasian Magpie"),
    ("Meleagris gallopavo", "Wild Turkey"),
    ("Amazona viridigenalis", "Red-crowned Parrot"),
    ("Cyanocitta cristata", "Blue Jay"),
    ("Corvus corax", "Common Raven"),
    ("Cardinalis cardinalis", "Northern Cardinal"),
    ("Passerina ciris", "Painted Bunting"),
    ("Antigone canadensis", "Sandhill Crane"),
];

/// A small repeatable random source (SplitMix64).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// 0 up to, not including, 1.
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

fn file_name(com: &str, confidence: f64, date: &str, time: &str) -> String {
    format!("{}-{}-{date}-birdnet-{time}.wav", names::safe(com), (confidence * 100.0).round() as u32)
}

/// Every made-up detection for the `DAYS` days ending on `today`, oldest
/// first. On `today` itself nothing is later than `now_hour`.
pub fn detections(today: NaiveDate, now_hour: u32) -> Vec<NewDetection> {
    let mut rng = Rng(20_261_217);
    let mut out = Vec::new();
    for bird in BIRDS {
        for ago in (0..DAYS).rev() {
            let quiet = rng.unit() < bird.quiet;
            let day_factor = 0.5 + rng.unit();
            let date = (today - chrono::Duration::days(ago as i64)).format("%Y-%m-%d").to_string();
            let mut made = 0;
            for hour in 0..24u32 {
                // Draw the same numbers whether or not they are used, so one
                // bird's rows do not depend on another's.
                let roll = rng.unit();
                let (minute, second, sure) = (rng.next() % 60, rng.next() % 60, rng.unit());
                if ago > bird.first_days_ago || (quiet && ago != bird.first_days_ago) || (ago == 0 && hour > now_hour) {
                    continue;
                }
                let near = bird.hours.contains(&(hour + 1)) || (hour > 0 && bird.hours.contains(&(hour - 1)));
                let weight = if bird.hours.contains(&hour) { 1.0 } else if near { 0.3 } else { 0.02 };
                let n = (bird.rate * weight * day_factor * (0.3 + roll * 1.4)) as u32;
                for k in 0..n {
                    let time = format!("{hour:02}:{:02}:{:02}", (minute + 7 * k as u64) % 60, (second + 13 * k as u64) % 60);
                    let confidence = ((0.70 + 0.29 * ((sure + 0.37 * k as f32) % 1.0)) as f64 * 10_000.0).round() / 10_000.0;
                    out.push(NewDetection {
                        file: file_name(bird.com, confidence, &date, &time),
                        date: date.clone(),
                        time,
                        sci: bird.sci.into(),
                        com: bird.com.into(),
                        confidence,
                        lat: 34.0349,
                        lon: -118.503,
                        cutoff: 0.7,
                        week: 48,
                        sens: 1.25,
                        overlap: 0.0,
                    });
                    made += 1;
                }
            }
            // A bird is always heard on its first day, in its first busy hour
            // that has already happened.
            if ago == bird.first_days_ago && made == 0 {
                let hour = if ago == 0 { bird.hours[0].min(now_hour) } else { bird.hours[0] };
                let time = format!("{hour:02}:12:30");
                out.push(NewDetection {
                    file: file_name(bird.com, 0.8, &date, &time),
                    date,
                    time,
                    sci: bird.sci.into(),
                    com: bird.com.into(),
                    confidence: 0.8,
                    lat: 34.0349,
                    lon: -118.503,
                    cutoff: 0.7,
                    week: 48,
                    sens: 1.25,
                    overlap: 0.0,
                });
            }
        }
    }
    out.sort_by(|a, b| (&a.date, &a.time, &a.sci).cmp(&(&b.date, &b.time, &b.sci)));
    out
}

/// The label file the server reads bird names from, holding every demo bird.
pub fn write_labels(model_dir: &Path) -> Result<()> {
    std::fs::create_dir_all(model_dir)?;
    let mut text = String::new();
    for (sci, com) in BIRDS.iter().map(|b| (b.sci, b.com)).chain(LOCAL_NOT_HEARD.iter().copied()).chain(NOT_LOCAL.iter().copied()) {
        text.push_str(&format!("{sci}_{com}\n"));
    }
    std::fs::write(model_dir.join(LABELS_FILE), text)?;
    Ok(())
}

/// The birds "expected here" in the demo: everything heard, plus a few that are not.
pub fn local_species() -> Vec<String> {
    BIRDS.iter().map(|b| b.sci.to_string()).chain(LOCAL_NOT_HEARD.iter().map(|(sci, _)| sci.to_string())).collect()
}

/// Without the bird model there is no "expected here" list. A demo folder
/// carries its own, written by `write_demo`; anywhere else this does nothing.
pub fn load_demo_species(app: &App) {
    let path = app.cfg().paths.data_dir.join(SPECIES_FILE);
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    let Ok(local) = serde_json::from_str::<Vec<String>>(&text) else {
        tracing::warn!("{} is not a list of names; ignoring it", path.display());
        return;
    };
    let mut sp = app.species.write().unwrap();
    sp.scores = local.iter().map(|s| (s.clone(), 1.0)).collect();
    sp.local = local.into_iter().collect();
    sp.loaded = true;
    sp.week = 48;
    tracing::info!("demo data: {} birds on the made-up local list", sp.local.len());
}

/// A few seconds of chirps, different for each bird: enough to play and to
/// draw as a spectrogram. 16-bit mono WAV at 24 kHz.
fn chirp_wav(seed: &str) -> Vec<u8> {
    const RATE: u32 = 24_000;
    const SECONDS: u32 = 3;
    let mut rng = Rng(seed.bytes().fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01B3)));
    let total = (RATE * SECONDS) as usize;
    let mut samples = vec![0f32; total];
    for s in samples.iter_mut() {
        *s = (rng.unit() - 0.5) * 0.02; // a little hiss, as a real recording has
    }
    let chirps = 5 + (rng.next() % 5) as usize;
    let base = 1_800.0 + rng.unit() * 3_500.0;
    for i in 0..chirps {
        let start = (i as f32 + 0.15 + rng.unit() * 0.5) / chirps as f32 * total as f32;
        let len = RATE as f32 * (0.06 + rng.unit() * 0.16);
        let (f0, f1) = (base * (0.8 + rng.unit() * 0.5), base * (0.8 + rng.unit() * 0.9));
        let mut phase = 0f32;
        for j in 0..len as usize {
            let at = start as usize + j;
            if at >= total {
                break;
            }
            let t = j as f32 / len;
            phase += std::f32::consts::TAU * (f0 + (f1 - f0) * t) / RATE as f32;
            samples[at] += phase.sin() * (std::f32::consts::PI * t).sin() * 0.45;
        }
    }
    let data_len = (total * 2) as u32;
    let mut wav = Vec::with_capacity(44 + total * 2);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_len).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&RATE.to_le_bytes());
    wav.extend_from_slice(&(RATE * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        wav.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32_000.0) as i16).to_le_bytes());
    }
    wav
}

/// Fill `dir` with a complete demo and return the path of its config file.
/// An earlier demo in the same folder is replaced. Any other folder that
/// already holds something is refused: this deletes databases and recordings,
/// and must never be pointed at a real install by mistake.
pub fn write_demo(dir: &Path, today: NaiveDate, now_hour: u32, listen: Option<&str>) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let dir = dir.canonicalize()?;
    let empty = std::fs::read_dir(&dir)?.next().is_none();
    if !empty && !dir.join(SPECIES_FILE).exists() {
        anyhow::bail!("{} is not empty and was not made by seed-demo; give an empty or new folder", dir.display());
    }
    for name in ["birds.db", "birds.db-wal", "birds.db-shm", "shoebill.db", "shoebill.db-wal", "shoebill.db-shm"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    let clips = dir.join("clips");
    let _ = std::fs::remove_dir_all(&clips);

    let mut cfg = Config::default();
    cfg.site.name = "shoebill (demo)".into();
    cfg.server.listen = listen.unwrap_or("127.0.0.1:8090").into();
    cfg.paths.data_dir = dir.clone();
    cfg.paths.birds_db = dir.join("birds.db");
    cfg.paths.clips_dir = clips.clone();
    cfg.paths.model_dir = dir.join("model");
    cfg.capture.enabled = false;
    cfg.capture.device = "none (demo)".into();
    cfg.worker.enabled = false;
    cfg.location.name = "Santa Monica, CA 90402".into();
    cfg.location.latitude = 34.0349;
    cfg.location.longitude = -118.503;

    write_labels(&cfg.paths.model_dir)?;
    std::fs::write(dir.join(SPECIES_FILE), serde_json::to_string_pretty(&local_species())?)?;

    let rows = detections(today, now_hour);
    let db = Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), true, true)?;
    db.insert_detections(&rows)?;

    let day = |ago: i64| (today - chrono::Duration::days(ago)).format("%Y-%m-%d").to_string();
    let now = format!("{} 00:00:00", day(0));
    let with = |f: fn(&mut BirdState)| {
        let mut s = BirdState::default();
        f(&mut s);
        s
    };
    for sci in ["Haemorhous mexicanus", "Calypte anna"] {
        db.set_bird_state(sci, with(|s| (s.starred, s.seen) = (true, true)), &now)?;
    }
    db.set_bird_state("Bubo virginianus", with(|s| s.starred = true), &now)?;
    for sci in ["Sayornis nigricans", "Melozone crissalis", "Spinus psaltria", "Zenaida macroura", "Corvus brachyrhynchos", "Mimus polyglottos", "Zonotrichia leucophrys"] {
        db.set_bird_state(sci, with(|s| s.seen = true), &now)?;
    }
    // One of each kind of row for the Ignored tab.
    db.set_bird_state("Columba livia", with(|s| s.ignored = true), &now)?;
    db.set_bird_state("Amazona viridigenalis", with(|s| (s.ignored, s.added) = (true, true)), &now)?;
    db.set_bird_state("Corvus corax", with(|s| s.added = true), &now)?;
    let heard = |ago: i64, time: &str, sci: &str, com: &str, reason: &str| Rejection {
        date: day(ago),
        time: time.into(),
        sci: sci.into(),
        com: com.into(),
        confidence: 0.82,
        reason: reason.into(),
        source: None,
    };
    for r in [
        heard(0, "06:40:10", "Columba livia", "Rock Pigeon", "ignored"),
        heard(1, "15:40:02", "Columba livia", "Rock Pigeon", "ignored"),
        heard(5, "11:20:44", "Amazona viridigenalis", "Red-crowned Parrot", "ignored"),
        heard(8, "07:02:19", "Pica pica", "Eurasian Magpie", "not_local"),
        heard(3, "07:30:51", "Pica pica", "Eurasian Magpie", "not_local"),
        heard(19, "09:15:00", "Meleagris gallopavo", "Wild Turkey", "not_local"),
    ] {
        db.insert_rejection(&r)?;
    }
    db.set_meta("queue_since", &day(7))?;
    db.log_event(&now, "start", "Demo data written", "Every bird here is made up", None);
    drop(db);

    // Recordings for the last three days: one sound per bird, linked into
    // place for each detection so the folder stays small.
    let since = day(2);
    for bird in BIRDS {
        let mut master: Option<PathBuf> = None;
        for d in rows.iter().filter(|d| d.sci == bird.sci && d.date >= since) {
            let folder = clips.join("By_Date").join(&d.date).join(names::safe(&d.com));
            std::fs::create_dir_all(&folder)?;
            let path = folder.join(&d.file);
            match &master {
                Some(m) => {
                    if std::fs::hard_link(m, &path).is_err() {
                        std::fs::copy(m, &path)?;
                    }
                }
                None => {
                    std::fs::write(&path, chirp_wav(bird.sci))?;
                    master = Some(path);
                }
            }
        }
    }

    let config = dir.join("shoebill.toml");
    cfg.save(&config)?;
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn today() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 17).unwrap()
    }

    #[test]
    fn the_same_day_gives_the_same_birds() {
        let (a, b) = (detections(today(), 16), detections(today(), 16));
        assert_eq!(a.len(), b.len());
        assert!(a.len() > 3_000, "only {} rows", a.len());
        assert!(a.iter().zip(&b).all(|(x, y)| x.file == y.file && x.confidence == y.confidence));
    }

    #[test]
    fn rows_are_plausible() {
        let rows = detections(today(), 16);
        for d in &rows {
            assert!((0.7..=0.99).contains(&d.confidence), "{} {}", d.com, d.confidence);
            assert!(d.date.as_str() >= "2026-10-19" && d.date.as_str() <= "2026-12-17", "{}", d.date);
            assert!(d.date != "2026-12-17" || d.time.as_str() < "17:00:00", "{} is after now", d.time);
        }
        assert!(rows.windows(2).all(|w| (&w[0].date, &w[0].time) <= (&w[1].date, &w[1].time)), "oldest first");
        for bird in BIRDS {
            let first = rows.iter().find(|d| d.sci == bird.sci).unwrap_or_else(|| panic!("{} was never heard", bird.com));
            let expected = (today() - chrono::Duration::days(bird.first_days_ago as i64)).format("%Y-%m-%d").to_string();
            assert_eq!(first.date, expected, "{} first heard", bird.com);
        }
    }

    #[test]
    fn a_demo_folder_is_complete() {
        let dir = std::env::temp_dir().join(format!("shoebill-seed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let config = write_demo(&dir, today(), 16, None).unwrap();
        // twice: a second run replaces the first instead of adding to it
        let config2 = write_demo(&dir, today(), 16, Some("127.0.0.1:9000")).unwrap();
        assert_eq!(config, config2);
        let cfg = Config::load(&config).unwrap();
        assert_eq!(cfg.server.listen, "127.0.0.1:9000");
        assert!(!cfg.capture.enabled && !cfg.worker.enabled);

        let db = Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), false, false).unwrap();
        assert_eq!(db.total_detections() as usize, detections(today(), 16).len());
        assert_eq!(db.queue_since(), "2026-12-10");
        assert!(db.bird_state("Columba livia").ignored);
        let names = names::Names::load(&cfg.paths.model_dir, "en");
        assert_eq!(names.common("Selasphorus sasin"), "Allen's Hummingbird");
        assert_eq!(names.len(), BIRDS.len() + LOCAL_NOT_HEARD.len() + NOT_LOCAL.len());

        // the newest detection has a playable recording where the server looks for it
        let newest = &db.recent_detections(1).unwrap()[0];
        let clip = cfg.paths.clips_dir.join("By_Date").join(&newest.date).join(names::safe(&newest.com)).join(&newest.file);
        let bytes = std::fs::read(&clip).unwrap_or_else(|_| panic!("no recording at {}", clip.display()));
        assert_eq!(&bytes[..4], b"RIFF");
        assert_eq!(bytes.len(), 44 + 24_000 * 3 * 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_folder_with_real_data_is_refused() {
        let dir = std::env::temp_dir().join(format!("shoebill-seed-refuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("shoebill.db"), b"someone's real choices").unwrap();
        let err = write_demo(&dir, today(), 16, None).unwrap_err().to_string();
        assert!(err.contains("not empty"), "{err}");
        assert_eq!(std::fs::read(dir.join("shoebill.db")).unwrap(), b"someone's real choices");
        let _ = std::fs::remove_dir_all(dir);
    }
}
