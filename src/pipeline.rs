//! Chunk -> scores -> decisions -> rows, clips and events.
//!
//! One worker scores for every microphone in turn: the pipeline takes the
//! next ready chunk from each source round-robin, so no microphone starves
//! and only one score is outstanding at a time (SB-20, SB-21).

use crate::app::{App, SourceRuntime, RATE};
use crate::db::{NewDetection, Rejection};
use crate::notify::Notifier;
use crate::rules::{self, Verdict};
use crate::{clips, names};
use chrono::{DateTime, Datelike, Local};
use serde_json::json;
use std::collections::HashSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The week number handed to the location model.
pub fn model_week(scale: &str, now: DateTime<Local>) -> u32 {
    if scale == "birdnet48" {
        (now.month() - 1) * 4 + ((now.day() - 1) / 7 + 1).min(4)
    } else {
        now.iso_week().week()
    }
}

/// Turns raw audio into scores. The real one asks the Python worker; tests
/// hand over their own, which is how the pipeline is checked without a model.
#[derive(Clone)]
pub struct Scorer {
    f: Arc<dyn Fn(Vec<i16>) -> Pin<Box<dyn Future<Output = anyhow::Result<crate::worker::ScoreOut>> + Send>> + Send + Sync>,
}

impl Scorer {
    pub fn new<F, Fut>(f: F) -> Scorer
    where
        F: Fn(Vec<i16>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = anyhow::Result<crate::worker::ScoreOut>> + Send + 'static,
    {
        Scorer { f: Arc::new(move |pcm| Box::pin(f(pcm))) }
    }

    async fn score(&self, pcm: Vec<i16>) -> anyhow::Result<crate::worker::ScoreOut> {
        (self.f)(pcm).await
    }
}

/// Keeps the "expected here" list in step with the place, the threshold and the calendar.
pub async fn species_task(app: Arc<App>) {
    let Some(worker) = app.worker.get().cloned() else { return };
    loop {
        let cfg = app.cfg().location;
        let week = model_week(&cfg.week_scale, Local::now());
        let need_scores = {
            let sp = app.species.read().unwrap();
            !sp.loaded || sp.lat != cfg.latitude || sp.lon != cfg.longitude || sp.week != week || sp.meta_version != cfg.meta_model_version
        };
        let mut retry_soon = false;
        if need_scores {
            match worker.species(cfg.latitude, cfg.longitude, week).await {
                Ok(scores) => {
                    let mut sp = app.species.write().unwrap();
                    sp.scores = scores;
                    sp.loaded = true;
                    sp.lat = cfg.latitude;
                    sp.lon = cfg.longitude;
                    sp.week = week;
                    sp.meta_version = cfg.meta_model_version;
                    sp.error.clear();
                }
                Err(e) => {
                    tracing::warn!("could not build the local bird list: {e:#}");
                    app.species.write().unwrap().error = format!("{e:#}");
                    retry_soon = true;
                }
            }
        }
        let count = {
            let mut sp = app.species.write().unwrap();
            if sp.loaded && (need_scores || sp.threshold != cfg.threshold) {
                sp.threshold = cfg.threshold;
                sp.local = sp.scores.iter().filter(|(_, s)| *s >= cfg.threshold).map(|(n, _)| n.clone()).collect();
                Some(sp.local.len())
            } else {
                None
            }
        };
        if let Some(n) = count {
            tracing::info!("local bird list: {n} species (week {week}, threshold {})", cfg.threshold);
            app.publish("birds", &json!({ "local": n }));
        }
        let wait = if retry_soon { Duration::from_secs(20) } else { Duration::from_secs(1800) };
        tokio::select! {
            _ = app.refresh_species.notified() => {}
            _ = tokio::time::sleep(wait) => {}
        }
    }
}

/// Where each source's reading has reached, and whose turn is next.
/// A source that is off has no cursor: its audio may have been freed, so
/// when it comes back the pipeline simply starts from what it holds then.
#[derive(Default)]
struct Scheduler {
    cursors: std::collections::HashMap<i64, Option<u64>>,
    /// The ids in turn order, smallest first.
    turn: Vec<i64>,
    /// Where the last pick left the rotation.
    pos: usize,
}

impl Scheduler {
    /// Drop cursors of sources that are no longer enabled, so a turned-off
    /// microphone cannot accrue drops or leave a stale reading position.
    fn follow_switches(&mut self, enabled: &[i64]) {
        self.cursors.retain(|id, _| enabled.contains(id));
    }

    /// The next ready chunk, taking turns across the enabled sources. Each
    /// call looks first at the source after the last one served.
    fn next(&mut self, app: &App, runtimes: &[Arc<SourceRuntime>], chunk: u64) -> Option<(Arc<SourceRuntime>, Vec<i16>, u64, DateTime<Local>)> {
        if runtimes.is_empty() {
            return None;
        }
        let ids: Vec<i64> = runtimes.iter().map(|rt| rt.id()).collect();
        if self.turn != ids {
            self.turn = ids.clone();
            self.pos = 0;
        }
        for i in 0..ids.len() {
            let idx = (self.pos + i) % ids.len();
            let rt = &runtimes[idx];
            let id = ids[idx];
            let cursor = *self.cursors.entry(id).or_insert(None);
            let Some(cursor) = cursor else {
                // First sight of this source (or it just caught up): start from now.
                let total = rt.ring.lock().unwrap().total;
                self.cursors.insert(id, Some(total));
                continue;
            };
            let outcome = {
                let ring = rt.ring.lock().unwrap();
                let mut start = cursor;
                if start > ring.total {
                    // Off→on can release and recreate a ring between two
                    // pipeline ticks. Its old absolute cursor is meaningless;
                    // start the new lifetime at zero rather than waiting for
                    // it to grow past the old ring's total.
                    start = 0;
                    self.cursors.insert(id, Some(0));
                }
                if start < ring.epoch {
                    start = ring.epoch; // capture restarted: do not mix audio from before the gap
                }
                if start < ring.oldest() || ring.total.saturating_sub(start) > 3 * chunk {
                    // Too far behind to catch up: skip to now rather than fall further back.
                    let skipped = ((ring.total - start) / chunk).max(1);
                    drop(ring);
                    rt.status.lock().unwrap().dropped_chunks += skipped;
                    app.status.lock().unwrap().dropped_chunks += skipped;
                    self.cursors.insert(id, None);
                    tracing::warn!("microphone {} fell behind; skipped {skipped} chunk(s) of audio", rt.record.id);
                    None
                } else if ring.total < start + chunk {
                    Some(None) // nothing whole to score yet
                } else {
                    let pcm = ring.get(start, start + chunk);
                    let when = ring.time_of(start);
                    Some(Some((pcm, start, when)))
                }
            };
            match outcome {
                Some(Some((pcm, start, when))) => {
                    self.cursors.insert(id, Some(start + chunk));
                    self.pos = (idx + 1) % ids.len();
                    return Some((rt.clone(), pcm, start, when));
                }
                // not ready, or skipped ahead: try the next source
                _ => continue,
            }
        }
        None
    }
}

pub async fn run(app: Arc<App>) {
    let Some(worker) = app.worker.get().cloned() else {
        tracing::error!("capture is on but the worker is off: nothing will be detected");
        return;
    };
    // Load the model before audio starts to queue.
    if let Err(e) = worker.warm().await {
        tracing::warn!("worker warm-up failed: {e:#}");
    }
    // The scoring settings are read at call time, so Save applies from the
    // next chunk without a restart.
    let cfg_app = app.clone();
    let scorer = Scorer::new(move |pcm| {
        let det = cfg_app.cfg().detection;
        let worker = worker.clone();
        async move { worker.score(pcm, det.overlap, det.sensitivity, det.privacy_threshold).await }
    });
    run_scheduled(app, scorer).await;
}

pub async fn run_scheduled(app: Arc<App>, scorer: Scorer) {
    let notifier = Notifier::new();
    let mut book = rules::MergeBook::new(app.cfg().detection.chunk_seconds);
    let mut sched = Scheduler::default();
    let mut claimed = ClaimNames::default();
    let mut struggling = false;
    let mut last_struggle_log = Instant::now() - Duration::from_secs(86_400);
    let mut last_prune = Instant::now() - Duration::from_secs(86_400);
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if !app.species.read().unwrap().loaded {
            // Never score without the location list: an empty list would let everything through.
            continue;
        }
        let det = app.cfg().detection;
        let chunk = det.chunk_seconds as u64 * RATE;
        book.set_window(det.chunk_seconds);
        let enabled_ids = app.enabled_source_ids();
        sched.follow_switches(&enabled_ids);
        let runtimes: Vec<_> = app.all_runtimes().into_iter().filter(|rt| enabled_ids.contains(&rt.id())).collect();
        let picked = sched.next(&app, &runtimes, chunk);
        check_struggle(&app, &mut struggling, &mut last_struggle_log);
        let Some((rt, pcm, start, start_time)) = picked else { continue };
        process(&app, &scorer, &notifier, &mut book, &mut claimed, &rt, pcm, start, start_time).await;

        if last_prune.elapsed() > Duration::from_secs(86_400) {
            last_prune = Instant::now();
            let cutoff = (Local::now() - chrono::Duration::days(30)).format("%Y-%m-%d").to_string();
            let _ = app.db.prune_rejections(&cutoff);
        }
    }
}

fn check_struggle(app: &App, struggling: &mut bool, last_log: &mut Instant) {
    let enabled = app.enabled_source_ids().len() as u64;
    let (ms, chunk_seconds) = {
        let st = app.status.lock().unwrap();
        (st.last_score_ms, app.cfg().detection.chunk_seconds as u64)
    };
    // SB-22: scoring time multiplied by the sources against 80% of the chunk.
    let over = enabled > 0 && ms.saturating_mul(enabled) * 5 > chunk_seconds * 1000 * 4;
    if over != *struggling {
        *struggling = over;
        if over && last_log.elapsed() > Duration::from_secs(30 * 60) {
            *last_log = Instant::now();
            app.log("warn", "This device is struggling to keep up", &format!("checking {enabled} microphone(s) takes {ms} ms of every {chunk_seconds} s"));
        }
    }
}

fn ms(at: DateTime<Local>) -> i64 {
    at.timestamp_millis()
}

/// Clip names handed out today. Names from earlier days need no memory: by
/// then the files are on disk, so the directory check alone catches a repeat.
#[derive(Default)]
struct ClaimNames {
    day: Option<String>,
    names: HashSet<String>,
}

impl ClaimNames {
    fn claim(&mut self, day: &str, dir: &std::path::Path, base: String, ext: &str) -> String {
        if self.day.as_deref() != Some(day) {
            self.day = Some(day.to_string());
            self.names.clear();
        }
        let handed = &mut self.names;
        let file = names::clip_name(base, ext, &|n| handed.contains(n) || dir.join(n).exists());
        self.names.insert(file.clone());
        file
    }
}

async fn process(
    app: &Arc<App>,
    scorer: &Scorer,
    notifier: &Notifier,
    book: &mut rules::MergeBook,
    claimed: &mut ClaimNames,
    rt: &Arc<SourceRuntime>,
    pcm: Vec<i16>,
    chunk_start: u64,
    start_time: DateTime<Local>,
) {
    let cfg = app.cfg();
    let det = &cfg.detection;
    let source = rt.id();
    let out = match scorer.score(pcm).await {
        Ok(o) => o,
        Err(e) => {
            tracing::warn!("chunk not scored: {e:#}");
            return;
        }
    };

    let states = app.db.bird_states();
    let ignored: HashSet<String> = states.iter().filter(|(_, s)| s.ignored).map(|(k, _)| k.clone()).collect();
    let added: HashSet<String> = states.iter().filter(|(_, s)| s.added).map(|(k, _)| k.clone()).collect();
    let local = app.species.read().unwrap().local.clone();
    let ctx = rules::Ctx { cutoff: det.confidence, local: &local, ignored: &ignored, added: &added };
    let human = rules::human_mask(&out.slices.iter().map(|s| s.human).collect::<Vec<_>>());

    let ext = if cfg.clips.format != "wav" && !app.ffmpeg { "wav" } else { cfg.clips.format.as_str() };
    let spacer = (cfg.clips.length_seconds as f32 - 3.0).max(0.0) / 2.0;
    let mut hearing = Vec::new();
    let mut kept = 0;

    for (i, slice) in out.slices.iter().enumerate() {
        let when = start_time + chrono::Duration::milliseconds((slice.start * 1000.0) as i64);
        let date = when.format("%Y-%m-%d").to_string();
        let time = when.format("%H:%M:%S").to_string();
        let mut top = Vec::new();
        for (rank, (sci, p)) in slice.top.iter().enumerate() {
            let com = app.names.common(sci);
            let verdict = if human[i] { Verdict::Below } else { rules::decide(sci, *p, &ctx) };
            if rank < 4 {
                top.push(json!({
                    "sci": sci, "com": com, "p": (*p as f64 * 10_000.0).round() / 10_000.0,
                    "expected": local.is_empty() || local.contains(sci) || added.contains(sci),
                    "verdict": verdict.reason(),
                }));
            }
            match verdict {
                Verdict::Below => {}
                Verdict::Ignored | Verdict::NotLocal => {
                    let r = Rejection {
                        date: date.clone(),
                        time: time.clone(),
                        sci: sci.clone(),
                        com: com.clone(),
                        confidence: (*p as f64 * 10_000.0).round() / 10_000.0,
                        reason: verdict.reason().into(),
                        source: Some(source),
                    };
                    if let Err(e) = app.db.insert_rejection(&r) {
                        tracing::warn!("could not record a rejected hit: {e:#}");
                    }
                    app.publish("rejection", &r);
                }
                Verdict::Keep => {
                    let confidence = (*p as f64 * 10_000.0).round() / 10_000.0;
                    // A bird another microphone saved within one chunk length
                    // is the same bird: this source is recorded as hearing it
                    // too, with no second row, clip or notification (SB-23).
                    if let Some(owner) = book.owner(sci, ms(start_time), source) {
                        if let Err(e) = app.db.link_detection_source(owner, source, confidence) {
                            tracing::warn!("could not record that {} also heard {}: {e:#}", rt.record.name, com);
                        } else {
                            tracing::info!("{} also heard {} (row {owner})", rt.record.name, com);
                        }
                        continue;
                    }
                    let safe = names::safe(&com);
                    let pct = (*p * 100.0).round() as i32;
                    let dir = cfg.paths.clips_dir.join("By_Date").join(&date).join(&safe);
                    let base = format!("{safe}-{pct}-{date}-birdnet-{time}");
                    let file = claimed.claim(&date, &dir, base, ext);
                    let row = NewDetection {
                        date: date.clone(),
                        time: time.clone(),
                        sci: sci.clone(),
                        com: com.clone(),
                        confidence,
                        lat: cfg.location.latitude,
                        lon: cfg.location.longitude,
                        cutoff: (det.confidence as f64 * 10_000.0).round() / 10_000.0,
                        week: when.iso_week().week(),
                        sens: (det.sensitivity as f64 * 10_000.0).round() / 10_000.0,
                        overlap: (det.overlap as f64 * 10_000.0).round() / 10_000.0,
                        file: file.clone(),
                    };
                    match app.db.insert_detection(&row) {
                        Ok(id) => {
                            // The first microphone to save owns the row, the
                            // clip and the notification (SB-24).
                            let _ = app.db.link_detection_source(id, source, confidence);
                            book.note(id, sci, ms(start_time), source);
                            kept += 1;
                            let starred = states.get(sci).map(|s| s.starred).unwrap_or(false);
                            app.publish("detection", &json!({ "id": id, "date": date, "time": time, "sci": sci, "com": com, "confidence": confidence, "starred": starred }));
                            notifier.detection(app, sci, &com, *p, &time, starred);
                            let path = dir.join(&file);
                            let a = chunk_start as i64 + ((slice.start - spacer) * RATE as f32) as i64;
                            let b = chunk_start as i64 + ((slice.end + spacer) * RATE as f32) as i64;
                            spawn_clip(rt.clone(), path, a.max(0) as u64, b.max(0) as u64);
                        }
                        Err(e) => tracing::error!("could not save a detection of {com}: {e:#}"),
                    }
                }
            }
        }
        hearing.push(json!({ "start": slice.start, "end": slice.end, "time": time, "human": human[i], "top": top }));
    }

    {
        let mut st = app.status.lock().unwrap();
        st.last_score_ms = out.ms;
        if out.peak_mb.is_some() {
            st.worker_peak_mb = out.peak_mb;
        }
        st.last_chunk = start_time.format("%Y-%m-%d %H:%M:%S").to_string();
        st.chunks += 1;
    }
    let snapshot = json!({
        "source": source, "source_name": rt.record.name,
        "ts": start_time.format("%Y-%m-%d %H:%M:%S").to_string(),
        "seconds": det.chunk_seconds, "ms": out.ms, "cutoff": (det.confidence as f64 * 10_000.0).round() / 10_000.0, "kept": kept, "slices": hearing,
    });
    app.last_hearing.lock().unwrap().insert(source, snapshot.to_string());
    app.publish("hearing", &snapshot);
}

/// The audio after a slice may not have been heard yet; wait for it, then cut
/// it from the ring of the microphone that made the save (SB-24).
fn spawn_clip(rt: Arc<SourceRuntime>, path: std::path::PathBuf, a: u64, b: u64) {
    tokio::spawn(async move {
        if path.exists() {
            return;
        }
        let generation = rt.ring.lock().unwrap().generation();
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let ready = {
                let ring = rt.ring.lock().unwrap();
                if ring.generation() != generation {
                    return; // the owning ring was restarted or freed: never cut another lifetime
                }
                ring.total >= b || Instant::now() >= deadline
            };
            if ready {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let pcm = {
            let ring = rt.ring.lock().unwrap();
            if ring.generation() != generation {
                return;
            }
            ring.get(a, b)
        };
        if pcm.is_empty() {
            tracing::warn!("no audio left for {}", path.display());
            return;
        }
        let shown = path.display().to_string();
        match tokio::task::spawn_blocking(move || clips::write(&path, &pcm)).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => tracing::warn!("clip {shown} not written: {e:#}"),
            Err(e) => tracing::warn!("clip {shown} not written: {e}"),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit;
    use crate::worker::ScoreOut;

    fn slice(sci: &str, p: f32, start: f32) -> crate::worker::Slice {
        crate::worker::Slice { start, end: start + 3.0, human: false, top: vec![(sci.to_string(), p)] }
    }

    fn push(rt: &SourceRuntime, samples: usize) {
        rt.ring.lock().unwrap().allocate();
        rt.ring.lock().unwrap().push(&vec![100i16; samples]);
    }

    /// The first sight of a source starts reading from now, so tests open the
    /// cursors once before audio can complete a chunk.
    fn open_cursors(sched: &mut Scheduler, app: &App, rts: &[Arc<SourceRuntime>], chunk: u64) {
        sched.follow_switches(&rts.iter().map(|rt| rt.id()).collect::<Vec<_>>());
        assert!(sched.next(app, rts, chunk).is_none(), "a fresh source has nothing whole to score yet");
    }

    #[test]
    fn the_scheduler_takes_turns_and_never_starves_a_source() {
        let w = testkit::empty("sched-fair");
        let a = testkit::add_command_source(&w, 2, "A", "cmd-a", 1, true);
        let b = testkit::add_command_source(&w, 3, "B", "cmd-b", 1, true);
        let rts: Vec<_> = [a, b].iter().map(|&id| w.app.source_runtime(id).unwrap()).collect();
        let chunk = RATE; // one second: keeps the growing backlog well inside the 75 s ring
        let mut sched = Scheduler::default();
        open_cursors(&mut sched, &w.app, &rts, chunk);
        // Both sources always have a full chunk waiting: perfect alternation
        // proves neither starves even when the other is ready too.
        let mut order = Vec::new();
        for _round in 0..4 {
            push(&rts[0], chunk as usize);
            push(&rts[1], chunk as usize);
            let (rt, pcm, _start, _when) = sched.next(&w.app, &rts, chunk).expect("a whole chunk was waiting");
            assert_eq!(pcm.len() as u64, chunk);
            order.push(rt.id());
        }
        assert_eq!(order, [a, b, a, b]);
    }

    #[test]
    fn a_disabled_source_is_followed_no_more_and_accrues_no_drops() {
        let w = testkit::empty("sched-off");
        let a = testkit::add_command_source(&w, 2, "A", "cmd-a", 1, true);
        let b = testkit::add_command_source(&w, 3, "B", "cmd-b", 1, true);
        let rts: Vec<_> = [a, b].iter().map(|&id| w.app.source_runtime(id).unwrap()).collect();
        let chunk = 15 * RATE;
        let mut sched = Scheduler::default();
        open_cursors(&mut sched, &w.app, &rts, chunk);
        // One chunk each.
        push(&rts[0], chunk as usize);
        assert_eq!(sched.next(&w.app, &rts, chunk).map(|(rt, ..)| rt.id()), Some(a));
        push(&rts[1], chunk as usize);
        assert_eq!(sched.next(&w.app, &rts, chunk).map(|(rt, ..)| rt.id()), Some(b));
        // A goes off: its cursor is dropped, its ring is freed (as capture
        // does), and it is not served any more.
        rts[0].ring.lock().unwrap().release();
        let live: Vec<_> = rts.iter().filter(|rt| rt.id() == b).cloned().collect();
        sched.follow_switches(&[b]);
        push(&rts[1], chunk as usize);
        assert_eq!(sched.next(&w.app, &live, chunk).map(|(rt, ..)| rt.id()), Some(b));
        assert!(sched.next(&w.app, &live, chunk).is_none());
        assert_eq!(rts[0].status.lock().unwrap().dropped_chunks, 0, "an off source is not accused of falling behind");
        assert_eq!(w.app.status.lock().unwrap().dropped_chunks, 0);
        // A comes back on: scoring starts from what it holds then, catching
        // up nothing from before the switch. Its freed ring begins at zero.
        sched.follow_switches(&[a, b]);
        assert!(sched.next(&w.app, &rts, chunk).is_none(), "returning starts from what it holds then");
        push(&rts[0], (chunk * 2) as usize);
        let (rt, pcm, start, _when) = sched.next(&w.app, &rts, chunk).unwrap();
        assert_eq!(rt.id(), a);
        assert_eq!(start, 0, "the reading began at what the ring held when it returned");
        assert_eq!(pcm.len() as u64, chunk);
    }

    #[test]
    fn a_cursor_from_a_released_ring_restarts_at_zero_instead_of_stalling() {
        let w = testkit::empty("sched-fast-toggle");
        let a = testkit::add_command_source(&w, 2, "A", "cmd-a", 1, true);
        let rt = w.app.source_runtime(a).unwrap();
        let chunk = RATE;
        let mut sched = Scheduler::default();
        open_cursors(&mut sched, &w.app, &[rt.clone()], chunk);
        push(&rt, chunk as usize);
        assert_eq!(sched.next(&w.app, &[rt.clone()], chunk).map(|(.., start, _)| start), Some(0));
        // The source goes off and on before the pipeline ever gets a tick in
        // which to drop its cursor. The new ring is shorter than that cursor.
        rt.ring.lock().unwrap().release();
        rt.ring.lock().unwrap().allocate();
        assert!(sched.next(&w.app, &[rt.clone()], chunk).is_none(), "the new ring has no whole chunk yet");
        push(&rt, chunk as usize);
        let (_rt, pcm, start, _when) = sched.next(&w.app, &[rt.clone()], chunk).unwrap();
        assert_eq!(start, 0, "the dead cursor was discarded, not waited out");
        assert_eq!(pcm.len() as u64, chunk);
        assert_eq!(rt.status.lock().unwrap().dropped_chunks, 0);
    }

    #[test]
    fn gaps_jump_ahead_per_source_without_counting_drops() {
        let w = testkit::empty("sched-gap");
        let a = testkit::add_command_source(&w, 2, "A", "cmd-a", 1, true);
        let rt = w.app.source_runtime(a).unwrap();
        let chunk = 15 * RATE;
        let mut sched = Scheduler::default();
        open_cursors(&mut sched, &w.app, &[rt.clone()], chunk);
        push(&rt, (chunk * 2) as usize);
        assert_eq!(sched.next(&w.app, &[rt.clone()], chunk).map(|(.., start, _)| start), Some(0));
        // capture restarts: the gap must not be scored across
        rt.ring.lock().unwrap().mark_gap();
        push(&rt, (chunk * 2) as usize);
        let (_rt, pcm, start, _when) = sched.next(&w.app, &[rt.clone()], chunk).unwrap();
        assert_eq!(start, chunk * 2, "the next chunk begins after the gap, not before it");
        assert_eq!(pcm.len() as u64, chunk);
        assert_eq!(rt.status.lock().unwrap().dropped_chunks, 0, "a marked gap is not a dropped chunk");
        assert_eq!(w.app.status.lock().unwrap().dropped_chunks, 0);
    }

    #[test]
    fn falling_far_behind_skips_to_now_and_counts_drops() {
        let w = testkit::empty("sched-behind");
        let a = testkit::add_command_source(&w, 2, "A", "cmd-a", 1, true);
        let rt = w.app.source_runtime(a).unwrap();
        let chunk = 15 * RATE;
        let mut sched = Scheduler::default();
        open_cursors(&mut sched, &w.app, &[rt.clone()], chunk);
        push(&rt, (chunk * 2) as usize);
        assert!(sched.next(&w.app, &[rt.clone()], chunk).is_some(), "the first chunk is scored");
        // Far more than three chunks of backlog piles up: the reader gives up
        // on it and skips to now, counting what was skipped (SB-21).
        push(&rt, (chunk * 4) as usize);
        assert!(sched.next(&w.app, &[rt.clone()], chunk).is_none(), "too far back: it skips to now");
        assert!(sched.next(&w.app, &[rt.clone()], chunk).is_none(), "the next lap begins from now");
        push(&rt, chunk as usize);
        let (_rt, pcm, start, _when) = sched.next(&w.app, &[rt.clone()], chunk).unwrap();
        assert_eq!(start, chunk * 6, "the skip landed on the newest chunk");
        assert_eq!(pcm.len() as u64, chunk);
        assert_eq!(rt.status.lock().unwrap().dropped_chunks, 5);
        assert_eq!(w.app.status.lock().unwrap().dropped_chunks, 5, "the device total counts it too");
    }

    /// One full lap of the pipeline with a fake scorer: chunks from both
    /// microphones are scored in turn, exactly one score at a time, and the
    /// same bird heard by both lands in one row with two hearers.
    #[tokio::test]
    async fn two_sources_are_scored_in_turn_one_score_at_a_time() {
        let w = testkit::empty("pipeline-fair");
        let a = testkit::add_command_source(&w, 2, "Garden", "cmd-a", 1, true);
        let b = testkit::add_command_source(&w, 3, "Back fence", "cmd-b", 1, true);
        let rts: Vec<_> = [a, b].iter().map(|&id| w.app.source_runtime(id).unwrap()).collect();
        let chunk = 15 * RATE;
        let outstanding = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let max_outstanding = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let o = outstanding.clone();
        let m = max_outstanding.clone();
        let scorer = Scorer::new(move |_| {
            o.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            m.fetch_max(o.load(std::sync::atomic::Ordering::SeqCst), std::sync::atomic::Ordering::SeqCst);
            let o2 = o.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(5)).await;
                o2.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
                let out = ScoreOut { ms: 5, peak_mb: None, slices: vec![slice(testkit::FINCH, 0.9, 3.0)] };
                Ok(out)
            }
        });
        let app = w.app.clone();
        let notifier = Notifier::new();
        let mut book = rules::MergeBook::new(15);
        let mut sched = Scheduler::default();
        let mut claimed = ClaimNames::default();
        open_cursors(&mut sched, &app, &rts, chunk);
        let mut order = Vec::new();
        for round in 0..4 {
            push(&rts[round % 2], chunk as usize);
            let (rt, pcm, start, start_time) = sched.next(&app, &rts, chunk).expect("a whole chunk was waiting");
            order.push(rt.id());
            process(&app, &scorer, &notifier, &mut book, &mut claimed, &rt, pcm, start, start_time).await;
        }
        // Perfect alternation; only one score was outstanding at any moment.
        assert_eq!(order, [a, b, a, b]);
        assert_eq!(outstanding.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert_eq!(max_outstanding.load(std::sync::atomic::Ordering::SeqCst), 1, "exactly one score at a time");
        // The two rings began at the same minute, so each stretch of audio is
        // the same finch heard by both microphones: one row per stretch, the
        // second microphone joining as a hearer (SB-23, SB-24) with no
        // duplicate row, and one clip file per row.
        let rows = w.app.db.recent_detections(10).unwrap();
        assert_eq!(rows.len(), 2, "no duplicate rows across microphones");
        let mut files: Vec<&str> = Vec::new();
        let mut hearers: Vec<String> = Vec::new();
        for row in &rows {
            let heard = w.app.db.heard_by(row.id).unwrap();
            assert!(heard.contains(&"Garden".to_string()), "the owning microphone is among the hearers");
            hearers.extend(heard);
            files.push(row.file.as_str());
        }
        assert!(hearers.contains(&"Back fence".to_string()), "the second microphone is recorded as a hearer: {hearers:?}");
        assert_ne!(files[0], files[1], "clip file names stay unique (SB-25)");
        // "What it is hearing" is kept per source (SB-26).
        let hearing = w.app.last_hearing.lock().unwrap();
        assert!(hearing.contains_key(&a) && hearing.contains_key(&b));
        // Rejections carry their microphone too, though none happened here.
        assert_eq!(w.app.db.rejections_on("1999-01-01").unwrap().len(), 0);
    }
}