//! Chunk -> scores -> decisions -> rows, clips and events.

use crate::app::{App, RATE};
use crate::db::{NewDetection, Rejection};
use crate::notify::Notifier;
use crate::rules::{self, Verdict};
use crate::{clips, names};
use chrono::{DateTime, Datelike, Local};
use serde_json::json;
use std::collections::HashSet;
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

pub async fn run(app: Arc<App>) {
    let Some(worker) = app.worker.get().cloned() else {
        tracing::error!("capture is on but the worker is off: nothing will be detected");
        return;
    };
    let notifier = Notifier::new();
    // Load the model before audio starts to queue.
    if let Err(e) = worker.warm().await {
        tracing::warn!("worker warm-up failed: {e:#}");
    }
    let mut next: Option<u64> = None;
    let mut last_prune = Instant::now() - Duration::from_secs(86_400);
    loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if !app.species.read().unwrap().loaded {
            // Never score without the location list: an empty list would let everything through.
            continue;
        }
        let det = app.cfg().detection;
        let chunk = det.chunk_seconds as u64 * RATE;
        let (pcm, start, start_time) = {
            let ring = app.ring.lock().unwrap();
            let mut start = match next {
                Some(s) => s,
                None => {
                    next = Some(ring.total);
                    continue;
                }
            };
            if start < ring.epoch {
                start = ring.epoch; // capture restarted: do not mix audio from before the gap
                next = Some(start);
            }
            if start < ring.oldest() || ring.total.saturating_sub(start) > 3 * chunk {
                // Too far behind to catch up: skip to now rather than fall further back.
                let skipped = (ring.total - start) / chunk;
                drop(ring);
                app.status.lock().unwrap().dropped_chunks += skipped.max(1);
                tracing::warn!("scoring fell behind; skipped {skipped} chunk(s) of audio");
                next = None;
                continue;
            }
            if ring.total < start + chunk {
                continue;
            }
            (ring.get(start, start + chunk), start, ring.time_of(start))
        };
        next = Some(start + chunk);
        process(&app, &worker, &notifier, pcm, start, start_time).await;

        if last_prune.elapsed() > Duration::from_secs(86_400) {
            last_prune = Instant::now();
            let cutoff = (Local::now() - chrono::Duration::days(30)).format("%Y-%m-%d").to_string();
            let _ = app.db.prune_rejections(&cutoff);
        }
    }
}

async fn process(app: &Arc<App>, worker: &crate::worker::Handle, notifier: &Notifier, pcm: Vec<i16>, chunk_start: u64, start_time: DateTime<Local>) {
    let cfg = app.cfg();
    let det = &cfg.detection;
    let out = match worker.score(pcm, det.overlap, det.sensitivity, det.privacy_threshold).await {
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
                    let r = Rejection { date: date.clone(), time: time.clone(), sci: sci.clone(), com: com.clone(), confidence: (*p as f64 * 10_000.0).round() / 10_000.0, reason: verdict.reason().into() };
                    if let Err(e) = app.db.insert_rejection(&r) {
                        tracing::warn!("could not record a rejected hit: {e:#}");
                    }
                    app.publish("rejection", &r);
                }
                Verdict::Keep => {
                    let safe = names::safe(&com);
                    let pct = (*p * 100.0).round() as i32;
                    let file = format!("{safe}-{pct}-{date}-birdnet-{time}.{ext}");
                    let confidence = (*p as f64 * 10_000.0).round() / 10_000.0;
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
                            kept += 1;
                            let starred = states.get(sci).map(|s| s.starred).unwrap_or(false);
                            app.publish("detection", &json!({ "id": id, "date": date, "time": time, "sci": sci, "com": com, "confidence": confidence, "starred": starred }));
                            notifier.detection(app, sci, &com, *p, &time, starred);
                            let path = cfg.paths.clips_dir.join("By_Date").join(&date).join(&safe).join(&file);
                            let a = chunk_start as i64 + ((slice.start - spacer) * RATE as f32) as i64;
                            let b = chunk_start as i64 + ((slice.end + spacer) * RATE as f32) as i64;
                            spawn_clip(app.clone(), path, a.max(0) as u64, b.max(0) as u64);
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
        "ts": start_time.format("%Y-%m-%d %H:%M:%S").to_string(),
        "seconds": det.chunk_seconds, "ms": out.ms, "cutoff": (det.confidence as f64 * 10_000.0).round() / 10_000.0, "kept": kept, "slices": hearing,
    });
    *app.last_hearing.lock().unwrap() = Some(snapshot.to_string());
    app.publish("hearing", &snapshot);
}

/// The audio after a slice may not have been heard yet; wait for it, then cut.
fn spawn_clip(app: Arc<App>, path: std::path::PathBuf, a: u64, b: u64) {
    tokio::spawn(async move {
        if path.exists() {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            if app.ring.lock().unwrap().total >= b || Instant::now() >= deadline {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let pcm = app.ring.lock().unwrap().get(a, b);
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
    use chrono::TimeZone;

    #[test]
    fn weeks() {
        let d = Local.with_ymd_and_hms(2026, 12, 17, 12, 0, 0).unwrap();
        assert_eq!(model_week("iso", d), 51);
        assert_eq!(model_week("birdnet48", d), 47);
        let jan = Local.with_ymd_and_hms(2026, 1, 3, 12, 0, 0).unwrap();
        assert_eq!(model_week("birdnet48", jan), 1);
        let end = Local.with_ymd_and_hms(2026, 3, 31, 12, 0, 0).unwrap();
        assert_eq!(model_week("birdnet48", end), 12);
    }
}
