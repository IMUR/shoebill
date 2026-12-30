//! Read-only rollups over detections, for the Species, Timeline, Collection
//! and Stats screens.
//!
//! Queries limited to a range of days use the Date index and stay fast however
//! large the table grows. The one query that must read every row, the per-bird
//! summary, is kept in memory: see `SummaryCache`.
//!
//! These reads can be slow on a large table, so call them from a blocking
//! thread (`tokio::task::spawn_blocking`), never straight from async code.
//!
//! Nothing here knows which birds are ignored: that lives in the other file.
//! Callers drop ignored birds from what they show.

use super::{det_row, Db, Detection, NewDetection, DET_COLS};
use anyhow::Result;
use rusqlite::{params, Connection, OptionalExtension};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// One bird over the whole table.
#[derive(Debug, Clone, PartialEq)]
pub struct SpeciesSummary {
    pub sci: String,
    pub com: String,
    pub count: u32,
    /// Number of different days it was heard on.
    pub days: u32,
    pub first_date: String,
    pub last_date: String,
    pub last_time: String,
}

/// How often one bird was heard in one hour of the day (0-23).
#[derive(Debug, Clone, PartialEq)]
pub struct BirdHourCount {
    pub sci: String,
    pub com: String,
    pub hour: u8,
    pub count: u32,
}

/// How often one bird was heard on one day.
#[derive(Debug, Clone, PartialEq)]
pub struct BirdDayCount {
    pub date: String,
    pub sci: String,
    pub com: String,
    pub count: u32,
}

/// Hits that were heard but not saved, per bird and reason.
#[derive(Debug, Clone, PartialEq)]
pub struct RejectionSummary {
    pub sci: String,
    pub com: String,
    pub reason: String,
    pub count: u32,
    pub last_date: String,
    pub last_time: String,
}

/// The per-bird summary is the one rollup that has to read the whole table,
/// which takes seconds on a Pi once the table is large. So it is read once
/// and then kept up to date:
///   - a detection saved by this process is added to it in place;
///   - anything else that changes the table (a delete here, another program
///     writing the file) makes the next request read the table again.
pub(super) struct SummaryCache {
    /// SQLite's own counter, as the writing connection sees it: it moves
    /// when another program changes the file, and not for our own changes.
    data_version: i64,
    /// Every row up to this one is counted in `rows`.
    max_rowid: i64,
    rows: Arc<Vec<SpeciesSummary>>,
}

/// The hour of the day in a stored time, or -1 when the time is unreadable.
const HOUR: &str = "CASE WHEN Time GLOB '[0-2][0-9]:*' THEN CAST(substr(Time, 1, 2) AS INTEGER) ELSE -1 END";

impl Db {
    /// Run a read on the second connection when there is one.
    fn read<T>(&self, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
        let reader = self.reader.lock().unwrap();
        match reader.as_ref() {
            Some(c) => f(c),
            None => {
                drop(reader);
                f(&self.birds.lock().unwrap())
            }
        }
    }

    /// Every bird ever saved, alphabetical by scientific name.
    pub fn species_summaries(&self) -> Result<Arc<Vec<SpeciesSummary>>> {
        let mut cache = self.summaries.lock().unwrap();
        let data_version: i64 = self.birds.lock().unwrap().query_row("PRAGMA data_version", [], |r| r.get(0))?;
        // Cleared before the table is read: a change that lands during the
        // read sets it again, and the request after this one reads again.
        let stale = self.summaries_stale.swap(false, Ordering::AcqRel);
        if let Some(s) = cache.as_ref() {
            if !stale && s.data_version == data_version {
                return Ok(s.rows.clone());
            }
        }
        let scanned = self.read(|c| {
            // One transaction, so the newest row number and the summary
            // describe the same moment.
            let tx = c.unchecked_transaction()?;
            let max_rowid: i64 = tx.query_row("SELECT COALESCE(MAX(rowid), 0) FROM detections", [], |r| r.get(0))?;
            let rows = {
                let mut st = tx.prepare(
                    "SELECT Sci_Name, MAX(Com_Name), COUNT(*), COUNT(DISTINCT Date), MIN(Date),
                            MAX(Date || ' ' || COALESCE(Time, ''))
                     FROM detections WHERE Date IS NOT NULL GROUP BY Sci_Name ORDER BY Sci_Name",
                )?;
                let rows = st.query_map([], |r| {
                    let last: String = r.get(5)?;
                    let (last_date, last_time) = last.split_once(' ').unwrap_or((last.as_str(), ""));
                    Ok(SpeciesSummary {
                        sci: r.get(0)?,
                        com: r.get(1)?,
                        count: r.get(2)?,
                        days: r.get(3)?,
                        first_date: r.get(4)?,
                        last_date: last_date.to_string(),
                        last_time: last_time.to_string(),
                    })
                })?;
                rows.collect::<rusqlite::Result<Vec<_>>>()?
            };
            tx.finish()?;
            Ok((max_rowid, rows))
        });
        let (max_rowid, rows) = match scanned {
            Ok(v) => v,
            Err(e) => {
                self.summaries_stale.store(true, Ordering::Release);
                return Err(e);
            }
        };
        #[cfg(test)]
        self.summary_scans.fetch_add(1, Ordering::Relaxed);
        let rows = Arc::new(rows);
        *cache = Some(SummaryCache { data_version, max_rowid, rows: rows.clone() });
        Ok(rows)
    }

    /// Add a detection this process has just saved to the kept summary.
    /// Never waits: when it cannot be applied exactly, the summary is marked
    /// stale and the next request reads the table again.
    pub(super) fn note_insert(&self, rowid: i64, d: &NewDetection) {
        let stale = || self.summaries_stale.store(true, Ordering::Release);
        let Ok(mut guard) = self.summaries.try_lock() else {
            return stale(); // the table is being read right now
        };
        let Some(cache) = guard.as_mut() else {
            return; // nothing kept yet; the first read will include this row
        };
        if rowid <= cache.max_rowid {
            return; // the read that built the summary already saw this row
        }
        if rowid != cache.max_rowid + 1 {
            return stale(); // rows we have not seen lie in between
        }
        let rows = Arc::make_mut(&mut cache.rows);
        match rows.binary_search_by(|s| s.sci.as_str().cmp(d.sci.as_str())) {
            Ok(i) => {
                let s = &mut rows[i];
                if d.date < s.last_date {
                    // An old date: whether it is a new day for this bird
                    // cannot be told without reading the table.
                    return stale();
                }
                if d.date > s.last_date {
                    s.days += 1;
                }
                s.count += 1;
                if (d.date.as_str(), d.time.as_str()) > (s.last_date.as_str(), s.last_time.as_str()) {
                    s.last_date = d.date.clone();
                    s.last_time = d.time.clone();
                }
                if d.com > s.com {
                    s.com = d.com.clone();
                }
            }
            Err(i) => rows.insert(
                i,
                SpeciesSummary {
                    sci: d.sci.clone(),
                    com: d.com.clone(),
                    count: 1,
                    days: 1,
                    first_date: d.date.clone(),
                    last_date: d.date.clone(),
                    last_time: d.time.clone(),
                },
            ),
        }
        cache.max_rowid = rowid;
    }

    /// Per bird and hour of the day, over the days `from..=to`.
    pub fn hour_counts(&self, from: &str, to: &str) -> Result<Vec<BirdHourCount>> {
        self.read(|c| {
            let mut st = c.prepare(&format!(
                "SELECT Sci_Name, MAX(Com_Name), {HOUR} AS h, COUNT(*) FROM detections
                 WHERE Date BETWEEN ?1 AND ?2 GROUP BY Sci_Name, h HAVING h BETWEEN 0 AND 23 ORDER BY Sci_Name, h"
            ))?;
            let rows = st.query_map([from, to], |r| Ok(BirdHourCount { sci: r.get(0)?, com: r.get(1)?, hour: r.get(2)?, count: r.get(3)? }))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// Per day and bird, over the days `from..=to`: oldest day first, and
    /// within a day the most-heard bird first.
    pub fn day_counts(&self, from: &str, to: &str) -> Result<Vec<BirdDayCount>> {
        self.read(|c| {
            let mut st = c.prepare(
                "SELECT Date, Sci_Name, MAX(Com_Name), COUNT(*) AS n FROM detections
                 WHERE Date BETWEEN ?1 AND ?2 GROUP BY Date, Sci_Name ORDER BY Date ASC, n DESC, Sci_Name ASC",
            )?;
            let rows = st.query_map([from, to], |r| Ok(BirdDayCount { date: r.get(0)?, sci: r.get(1)?, com: r.get(2)?, count: r.get(3)? }))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// The first and last day with any detection.
    pub fn date_span(&self) -> Result<Option<(String, String)>> {
        self.read(|c| {
            // Two single-row lookups on the Date index, not one scan.
            let first: Option<String> =
                c.query_row("SELECT Date FROM detections WHERE Date IS NOT NULL ORDER BY Date ASC LIMIT 1", [], |r| r.get(0)).optional()?;
            let last: Option<String> =
                c.query_row("SELECT Date FROM detections WHERE Date IS NOT NULL ORDER BY Date DESC LIMIT 1", [], |r| r.get(0)).optional()?;
            Ok(first.zip(last))
        })
    }

    /// One bird's detections, newest first.
    pub fn bird_detections(&self, sci: &str, limit: u32, offset: u32) -> Result<Vec<Detection>> {
        self.read(|c| {
            let mut st = c.prepare(&format!(
                "SELECT {DET_COLS} FROM detections WHERE Sci_Name = ?1 ORDER BY Date DESC, Time DESC, rowid DESC LIMIT ?2 OFFSET ?3"
            ))?;
            let rows = st.query_map(params![sci, limit, offset], det_row)?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    /// For one bird over all time: how often it was heard in each hour of the
    /// day, and its surest detection. One pass over that bird's rows.
    pub fn bird_hours_and_best(&self, sci: &str) -> Result<([u32; 24], Option<Detection>)> {
        self.read(|c| {
            // With a single MAX(), SQLite takes the other plain columns of
            // each group from the row that holds the maximum: here, its rowid.
            let mut st = c.prepare(&format!("SELECT {HOUR} AS h, COUNT(*), MAX(Confidence), rowid FROM detections WHERE Sci_Name = ?1 GROUP BY h"))?;
            let mut hours = [0u32; 24];
            let mut best: Option<(f64, i64)> = None;
            for row in st.query_map([sci], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, u32>(1)?, r.get::<_, Option<f64>>(2)?, r.get::<_, i64>(3)?)))? {
                let (h, n, confidence, rowid) = row?;
                if (0..24).contains(&h) {
                    hours[h as usize] = n;
                }
                let confidence = confidence.unwrap_or(0.0);
                if best.map(|(c, _)| confidence > c).unwrap_or(true) {
                    best = Some((confidence, rowid));
                }
            }
            let best = match best {
                Some((_, rowid)) => c.query_row(&format!("SELECT {DET_COLS} FROM detections WHERE rowid = ?1"), [rowid], det_row).optional()?,
                None => None,
            };
            Ok((hours, best))
        })
    }

    /// Hits heard but not saved, grouped by bird and reason. The table only
    /// holds the last 30 days, so this is small.
    pub fn rejection_summaries(&self) -> Result<Vec<RejectionSummary>> {
        let c = self.state.lock().unwrap();
        let mut st = c.prepare(
            "SELECT sci, MAX(com), reason, COUNT(*), MAX(date || ' ' || time) FROM rejections GROUP BY sci, reason ORDER BY sci, reason",
        )?;
        let rows = st
            .query_map([], |r| {
                let last: String = r.get(4)?;
                let (last_date, last_time) = last.split_once(' ').unwrap_or((last.as_str(), ""));
                Ok(RejectionSummary {
                    sci: r.get(0)?,
                    com: r.get(1)?,
                    reason: r.get(2)?,
                    count: r.get(3)?,
                    last_date: last_date.to_string(),
                    last_time: last_time.to_string(),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{NewDetection, Rejection};
    use rusqlite::Connection;
    use std::sync::atomic::Ordering;

    fn det(date: &str, time: &str, sci: &str, com: &str, confidence: f64) -> NewDetection {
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
            file: format!("{}-{}-{date}-birdnet-{time}.mp3", com.replace(' ', "_"), (confidence * 100.0).round()),
        }
    }

    fn open(name: &str) -> (std::path::PathBuf, Db) {
        open_as(name, true)
    }

    /// `wal` false: the older journal, where the rollups share the one connection.
    fn open_as(name: &str, wal: bool) -> (std::path::PathBuf, Db) {
        let d = std::env::temp_dir().join(format!("shoebill-rollups-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = Db::open(&d.join("birds.db"), &d.join("shoebill.db"), true, wal).unwrap();
        assert_eq!(db.reader.lock().unwrap().is_some(), wal, "a second connection exactly when the journal is WAL");
        (d, db)
    }

    fn scans(db: &Db) -> u32 {
        db.summary_scans.load(Ordering::Relaxed)
    }

    fn fill(db: &Db) {
        for d in [
            det("2026-12-15", "07:10:00", "Haemorhous mexicanus", "House Finch", 0.81),
            det("2026-12-15", "07:40:00", "Haemorhous mexicanus", "House Finch", 0.92),
            det("2026-12-15", "23:59:59", "Bubo virginianus", "Great Horned Owl", 0.77),
            det("2026-12-16", "00:00:03", "Bubo virginianus", "Great Horned Owl", 0.95),
            det("2026-12-17", "09:05:00", "Haemorhous mexicanus", "House Finch", 0.92),
            det("2026-12-17", "09:30:00", "Calypte anna", "Anna's Hummingbird", 0.88),
        ] {
            db.insert_detection(&d).unwrap();
        }
    }

    #[test]
    fn summaries_per_bird() {
        let (dir, db) = open("summaries");
        assert!(db.species_summaries().unwrap().is_empty());
        assert_eq!(db.date_span().unwrap(), None);
        fill(&db);
        let s = db.species_summaries().unwrap();
        assert_eq!(s.iter().map(|b| b.sci.as_str()).collect::<Vec<_>>(), ["Bubo virginianus", "Calypte anna", "Haemorhous mexicanus"]);
        let finch = &s[2];
        assert_eq!((finch.count, finch.days), (3, 2));
        assert_eq!((finch.first_date.as_str(), finch.last_date.as_str(), finch.last_time.as_str()), ("2026-12-15", "2026-12-17", "09:05:00"));
        assert_eq!(finch.com, "House Finch");
        let owl = &s[0];
        assert_eq!((owl.count, owl.days, owl.last_date.as_str(), owl.last_time.as_str()), (2, 2, "2026-12-16", "00:00:03"));
        assert_eq!(db.date_span().unwrap(), Some(("2026-12-15".into(), "2026-12-17".into())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn summaries_follow_every_kind_of_change() {
        for wal in [true, false] {
            let (dir, db) = open_as(if wal { "cache-wal" } else { "cache-delete" }, wal);
            fill(&db);
            let first = db.species_summaries().unwrap();
            // unchanged table: the very same list is handed back, and the table is not read again
            assert!(Arc::ptr_eq(&first, &db.species_summaries().unwrap()));
            assert_eq!(scans(&db), 1);

            // our own insert is added in place, without reading the table again
            let id = db.insert_detection(&det("2026-12-17", "10:00:00", "Sayornis nigricans", "Black Phoebe", 0.9)).unwrap();
            assert_eq!(db.species_summaries().unwrap().len(), 4);
            assert_eq!(scans(&db), 1);
            // our own delete makes the next request read the table
            assert!(db.delete_detection(id).unwrap());
            assert_eq!(db.species_summaries().unwrap().len(), 3);
            assert_eq!(scans(&db), 2);

            // another program writing the same file, as BirdNET-Pi does in web-only mode
            let other = Connection::open(dir.join("birds.db")).unwrap();
            other
                .execute(
                    "INSERT INTO detections VALUES ('2026-12-17', '11:00:00', 'Corvus brachyrhynchos', 'American Crow', 0.8, 0, 0, 0.7, 48, 1.25, 0, 'x.mp3')",
                    [],
                )
                .unwrap();
            let after = db.species_summaries().unwrap();
            assert_eq!(after.len(), 4, "wal={wal}");
            assert!(after.iter().any(|b| b.com == "American Crow"));
            assert_eq!(scans(&db), 3);
            // and our own insert right after theirs is still counted exactly once
            db.insert_detection(&det("2026-12-17", "11:05:00", "Corvus brachyrhynchos", "American Crow", 0.8)).unwrap();
            let crow = db.species_summaries().unwrap().iter().find(|b| b.com == "American Crow").unwrap().clone();
            assert_eq!((crow.count, crow.last_time.as_str()), (2, "11:05:00"));
            drop(other);
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// The summary kept up to date row by row must equal one read from the
    /// finished table, whatever order the rows arrive in.
    #[test]
    fn summaries_kept_in_place_match_a_fresh_read() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let rows: Vec<NewDetection> = crate::seed::detections(today, 16).into_iter().step_by(7).collect();
        assert!(rows.len() > 400);
        let fresh = |dir: &std::path::Path| Db::open(&dir.join("birds.db"), &dir.join("shoebill.db"), true, true).unwrap().species_summaries().unwrap();

        // oldest first, as the pipeline saves them: every row is added in place
        let (dir, db) = open("in-place");
        db.species_summaries().unwrap();
        for d in &rows {
            db.insert_detection(d).unwrap();
        }
        let kept = db.species_summaries().unwrap();
        assert_eq!(scans(&db), 1, "no row should have forced the table to be read again");
        assert_eq!(*kept, *fresh(&dir));
        assert_eq!(kept.iter().map(|b| b.count as usize).sum::<usize>(), rows.len());
        let _ = std::fs::remove_dir_all(dir);

        // newest first: old dates cannot be added in place, and the answer is still right
        let (dir, db) = open("out-of-order");
        db.species_summaries().unwrap();
        for d in rows.iter().rev() {
            db.insert_detection(d).unwrap();
            if d.time.ends_with('0') {
                db.species_summaries().unwrap(); // requests arriving in between
            }
        }
        assert!(scans(&db) > 1);
        assert_eq!(*db.species_summaries().unwrap(), *fresh(&dir));
        let _ = std::fs::remove_dir_all(dir);

        // many rows at once
        let (dir, db) = open("bulk");
        db.species_summaries().unwrap();
        db.insert_detections(&rows).unwrap();
        assert_eq!(*db.species_summaries().unwrap(), *fresh(&dir));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Saving on one thread while screens ask on others: no row may be
    /// counted twice or missed, however the two interleave.
    #[test]
    fn summaries_stay_exact_while_saving_and_reading_at_once() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let rows: Vec<NewDetection> = crate::seed::detections(today, 16).into_iter().step_by(5).collect();
        for round in 0..3 {
            let (dir, db) = open(&format!("threads-{round}"));
            let db = Arc::new(db);
            let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let readers: Vec<_> = (0..3)
                .map(|_| {
                    let (db, done, expected) = (db.clone(), done.clone(), rows.len());
                    std::thread::spawn(move || {
                        while !done.load(Ordering::Acquire) {
                            let total: usize = db.species_summaries().unwrap().iter().map(|b| b.count as usize).sum();
                            assert!(total <= expected, "{total} counted, but only {expected} rows exist");
                        }
                    })
                })
                .collect();
            for (i, d) in rows.iter().enumerate() {
                let id = db.insert_detection(d).unwrap();
                if i % 97 == 50 {
                    // a delete now and then, and the same row saved again
                    assert!(db.delete_detection(id).unwrap());
                    db.insert_detection(d).unwrap();
                }
            }
            done.store(true, Ordering::Release);
            for r in readers {
                r.join().unwrap();
            }
            let kept = db.species_summaries().unwrap();
            let fresh = Db::open(&dir.join("birds.db"), &dir.join("shoebill.db"), true, true).unwrap().species_summaries().unwrap();
            assert_eq!(*kept, *fresh, "round {round}");
            assert_eq!(kept.iter().map(|b| b.count as usize).sum::<usize>(), rows.len());
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    #[test]
    fn saving_does_not_wait_for_a_reader() {
        // While something holds the summary (a slow read of the table), saving
        // a detection must go straight through; the summary catches up after.
        let (dir, db) = open("no-wait");
        fill(&db);
        db.species_summaries().unwrap();
        let held = db.summaries.lock().unwrap();
        db.insert_detection(&det("2026-12-17", "12:00:00", "Sayornis nigricans", "Black Phoebe", 0.9)).unwrap();
        drop(held);
        assert_eq!(db.species_summaries().unwrap().len(), 4);
        assert_eq!(scans(&db), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn counts_by_hour_and_by_day() {
        let (dir, db) = open("counts");
        fill(&db);
        // a row with no usable time is counted by day but has no hour
        db.insert_detection(&det("2026-12-17", "", "Calypte anna", "Anna's Hummingbird", 0.8)).unwrap();

        let hours = db.hour_counts("2026-12-15", "2026-12-15").unwrap();
        assert_eq!(
            hours.iter().map(|h| (h.com.as_str(), h.hour, h.count)).collect::<Vec<_>>(),
            [("Great Horned Owl", 23, 1), ("House Finch", 7, 2)]
        );
        let all = db.hour_counts("2026-12-01", "2026-12-31").unwrap();
        assert_eq!(all.iter().map(|h| h.count).sum::<u32>(), 6);
        assert!(all.iter().any(|h| h.com == "Great Horned Owl" && h.hour == 0 && h.count == 1));

        let days = db.day_counts("2026-12-16", "2026-12-17").unwrap();
        assert_eq!(
            days.iter().map(|d| (d.date.as_str(), d.com.as_str(), d.count)).collect::<Vec<_>>(),
            [("2026-12-16", "Great Horned Owl", 1), ("2026-12-17", "Anna's Hummingbird", 2), ("2026-12-17", "House Finch", 1)]
        );
        assert!(db.day_counts("2027-01-01", "2027-01-31").unwrap().is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn one_bird() {
        let (dir, db) = open("bird");
        fill(&db);
        let finch = "Haemorhous mexicanus";
        let dets = db.bird_detections(finch, 2, 0).unwrap();
        assert_eq!(dets.iter().map(|d| (d.date.as_str(), d.time.as_str())).collect::<Vec<_>>(), [("2026-12-17", "09:05:00"), ("2026-12-15", "07:40:00")]);
        assert_eq!(db.bird_detections(finch, 2, 2).unwrap().len(), 1);
        let (hours, best) = db.bird_hours_and_best(finch).unwrap();
        assert_eq!((hours[7], hours[9], hours.iter().sum::<u32>()), (2, 1, 3));
        // two detections tie at 0.92; either may be given
        let best = best.unwrap();
        assert_eq!((best.confidence, best.sci.as_str()), (0.92, finch));
        // a row with no usable time still counts towards the best, not towards an hour
        db.insert_detection(&det("2026-12-17", "", finch, "House Finch", 0.99)).unwrap();
        let (hours, best) = db.bird_hours_and_best(finch).unwrap();
        assert_eq!((hours.iter().sum::<u32>(), best.unwrap().confidence), (3, 0.99));
        let (hours, best) = db.bird_hours_and_best("Pica pica").unwrap();
        assert!(best.is_none() && hours.iter().all(|n| *n == 0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rejections_by_bird_and_reason() {
        let (dir, db) = open("rejections");
        for (date, time, reason) in [("2026-12-16", "08:00:00", "not_local"), ("2026-12-17", "06:30:00", "not_local"), ("2026-12-17", "06:31:00", "ignored")] {
            db.insert_rejection(&Rejection { date: date.into(), time: time.into(), sci: "Pica pica".into(), com: "Eurasian Magpie".into(), confidence: 0.8, reason: reason.into(), source: None })
                .unwrap();
        }
        let r = db.rejection_summaries().unwrap();
        assert_eq!(r.len(), 2);
        assert_eq!((r[1].reason.as_str(), r[1].count, r[1].last_date.as_str(), r[1].last_time.as_str()), ("not_local", 2, "2026-12-17", "06:30:00"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn new_columns_are_added_to_an_older_database() {
        let d = std::env::temp_dir().join(format!("shoebill-rollups-{}-upgrade", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        {
            // shoebill.db exactly as version 0.2.0 made it
            let old = Connection::open(d.join("shoebill.db")).unwrap();
            old.execute_batch(
                "CREATE TABLE birds (sci TEXT PRIMARY KEY, starred INTEGER NOT NULL DEFAULT 0, ignored INTEGER NOT NULL DEFAULT 0,
                   added INTEGER NOT NULL DEFAULT 0, updated TEXT NOT NULL DEFAULT '');
                 INSERT INTO birds (sci, starred) VALUES ('Calypte anna', 1);",
            )
            .unwrap();
        }
        for _ in 0..2 {
            // twice: the second open must find nothing left to do
            let db = Db::open(&d.join("birds.db"), &d.join("shoebill.db"), true, true).unwrap();
            let s = db.bird_state("Calypte anna");
            assert!(s.starred && !s.seen && !s.skipped);
            assert_eq!(db.queue_since().len(), 10);
        }
        let db = Db::open(&d.join("birds.db"), &d.join("shoebill.db"), true, true).unwrap();
        db.set_meta("queue_since", "2026-12-01").unwrap();
        drop(db);
        let db = Db::open(&d.join("birds.db"), &d.join("shoebill.db"), true, true).unwrap();
        assert_eq!(db.queue_since(), "2026-12-01", "the start day is set once and kept");
        let _ = std::fs::remove_dir_all(d);
    }
}
