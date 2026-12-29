//! One read of the microphone.
//!
//! A child process (arecord by default) writes raw PCM to its stdout. Every
//! consumer feeds off that single stream: the ring buffer the detector cuts
//! chunks and clips from, and the live stream sent to browsers.

use crate::app::{App, LIVE_RATE, RATE};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

pub fn command_line(cfg: &crate::config::Capture) -> String {
    if !cfg.command.trim().is_empty() {
        cfg.command.clone()
    } else {
        format!("exec arecord -q -D '{}' -f S16_LE -c {} -r {} -t raw", cfg.device.replace('\'', ""), cfg.channels, RATE)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Stop {
    Off,
    Restart,
    Ended(String),
}

fn clear_off_status(app: &App) {
    let mut st = app.status.lock().unwrap();
    st.capture_ok = false;
    st.capture_error.clear();
    st.last_audio = None;
    st.level_db = -96.0;
}

pub async fn run(app: Arc<App>) {
    if !app.cfg().capture.enabled {
        return; // capture.enabled=false remains web-only mode.
    }
    let mut enabled = app.source1_enabled.subscribe();
    loop {
        // Web-only mode never starts this task. In full mode an intentionally
        // off source waits here, without a child and without failure retries.
        while !*enabled.borrow_and_update() {
            clear_off_status(&app);
            if enabled.changed().await.is_err() {
                return;
            }
        }
        // Re-read after every restart: Save may have changed the device,
        // channel count or custom capture command while this task was alive.
        let cfg = app.cfg().capture;
        let line = command_line(&cfg);
        let channels = cfg.channels as usize;
        tracing::info!("capture: {line}");
        let result = run_once(&app, &line, channels, &mut enabled).await;
        match result {
            Ok(Stop::Off) => {
                clear_off_status(&app);
                continue;
            }
            Ok(Stop::Restart) => continue,
            Ok(Stop::Ended(msg)) => {
                // Off may have raced with stdout closing. The latest watch
                // value wins, so an intentional stop never becomes an error.
                if !*enabled.borrow_and_update() {
                    clear_off_status(&app);
                    continue;
                }
                tracing::warn!("capture stopped: {msg}");
                let mut st = app.status.lock().unwrap();
                st.capture_ok = false;
                st.capture_error = msg;
            }
            Err(e) => {
                if !*enabled.borrow_and_update() {
                    clear_off_status(&app);
                    continue;
                }
                tracing::warn!("capture failed: {e}");
                let mut st = app.status.lock().unwrap();
                st.capture_ok = false;
                st.capture_error = e.to_string();
            }
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(3)) => {}
            _ = enabled.changed() => {}
        }
    }
}

async fn run_once(
    app: &Arc<App>,
    line: &str,
    channels: usize,
    enabled: &mut tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<Stop> {
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(line)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut out = child.stdout.take().expect("piped stdout");
    let mut err = child.stderr.take().expect("piped stderr");
    let stderr_task = tokio::spawn(async move {
        let mut text = String::new();
        let _ = err.read_to_string(&mut text).await;
        text
    });

    app.ring.lock().unwrap().mark_gap();
    let frame = channels * 2;
    let mut buf = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let mut mono: Vec<i16> = Vec::with_capacity(8192);
    let mut live = Decimator::new();
    let mut live_out: Vec<u8> = Vec::with_capacity(8192);
    let mut peak: i32 = 0;
    let mut peak_since = Instant::now();
    let mut first = true;

    loop {
        let n = tokio::select! {
            r = out.read(&mut buf) => r?,
            changed = enabled.changed() => {
                changed?;
                if !*enabled.borrow_and_update() {
                    child.kill().await?;
                    stderr_task.abort();
                    return Ok(Stop::Off);
                }
                continue;
            }
            _ = app.restart_capture.notified() => {
                child.kill().await?;
                stderr_task.abort();
                return Ok(Stop::Restart);
            }
        };
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&buf[..n]);
        let whole = carry.len() / frame * frame;
        mono.clear();
        for f in carry[..whole].chunks_exact(frame) {
            let mut sum: i32 = 0;
            for c in 0..channels {
                sum += i16::from_le_bytes([f[c * 2], f[c * 2 + 1]]) as i32;
            }
            let s = (sum / channels as i32) as i16;
            peak = peak.max((s as i32).abs());
            mono.push(s);
        }
        carry.drain(..whole);
        if mono.is_empty() {
            continue;
        }
        app.ring.lock().unwrap().push(&mono);

        if first || peak_since.elapsed() >= Duration::from_secs(1) {
            let mut st = app.status.lock().unwrap();
            st.capture_ok = true;
            st.capture_error.clear();
            st.last_audio = Some(Instant::now());
            st.level_db = if peak > 0 { 20.0 * (peak as f32 / 32768.0).log10() } else { -96.0 };
            peak = 0;
            peak_since = Instant::now();
            first = false;
        }

        if app.live.receiver_count() > 0 {
            live.feed(&mono, &mut live_out);
            // about a tenth of a second per frame
            if live_out.len() >= (LIVE_RATE as usize / 10) * 2 {
                let _ = app.live.send(Arc::new(std::mem::take(&mut live_out)));
            }
        } else if !live_out.is_empty() {
            live_out.clear();
        }
    }

    let status = child.wait().await?;
    let stderr = stderr_task.await.unwrap_or_default();
    let last = stderr.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
    Ok(Stop::Ended(if last.is_empty() { format!("the capture command ended ({status})") } else { last }))
}

/// Halves the sample rate behind a low-pass filter, keeping its state between blocks.
struct Decimator {
    taps: Vec<f32>,
    hist: Vec<f32>,
    odd: bool,
}

impl Decimator {
    fn new() -> Decimator {
        // 31-tap windowed-sinc low-pass, cutoff a little under the new Nyquist (10.5 kHz at 48 kHz).
        let n = 31usize;
        let fc = 10_500.0 / RATE as f32;
        let mid = (n - 1) as f32 / 2.0;
        let mut taps: Vec<f32> = (0..n)
            .map(|i| {
                let x = i as f32 - mid;
                let sinc = if x == 0.0 { 2.0 * fc } else { (2.0 * std::f32::consts::PI * fc * x).sin() / (std::f32::consts::PI * x) };
                let window = 0.54 - 0.46 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos();
                sinc * window
            })
            .collect();
        let sum: f32 = taps.iter().sum();
        for t in &mut taps {
            *t /= sum;
        }
        Decimator { hist: vec![0.0; n - 1], taps, odd: false }
    }

    fn feed(&mut self, input: &[i16], out: &mut Vec<u8>) {
        let n = self.taps.len();
        let mut work: Vec<f32> = Vec::with_capacity(self.hist.len() + input.len());
        work.extend_from_slice(&self.hist);
        work.extend(input.iter().map(|&s| s as f32));
        for i in 0..input.len() {
            if !self.odd {
                let window = &work[i..i + n];
                let y: f32 = window.iter().zip(&self.taps).map(|(a, b)| a * b).sum();
                out.extend_from_slice(&(y.clamp(-32768.0, 32767.0) as i16).to_le_bytes());
            }
            self.odd = !self.odd;
        }
        let keep = work.len() - (n - 1);
        self.hist.copy_from_slice(&work[keep..]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decimator_halves_and_keeps_low_tones() {
        let mut d = Decimator::new();
        let mut out = Vec::new();
        // 1 kHz tone, fed in uneven blocks
        let tone: Vec<i16> = (0..48_000).map(|i| ((i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 48_000.0).sin() * 10_000.0) as i16).collect();
        for block in tone.chunks(777) {
            d.feed(block, &mut out);
        }
        assert_eq!(out.len(), 24_000 * 2);
        let peak = out.chunks_exact(2).skip(100).map(|b| i16::from_le_bytes([b[0], b[1]]).abs()).max().unwrap();
        assert!(peak > 9_000 && peak < 10_500, "peak {peak}");

        // 20 kHz would alias to 4 kHz; the filter must remove nearly all of it
        let mut d = Decimator::new();
        let mut out = Vec::new();
        let high: Vec<i16> = (0..48_000).map(|i| ((i as f32 * 2.0 * std::f32::consts::PI * 20_000.0 / 48_000.0).sin() * 10_000.0) as i16).collect();
        d.feed(&high, &mut out);
        let peak = out.chunks_exact(2).skip(100).map(|b| i16::from_le_bytes([b[0], b[1]]).abs()).max().unwrap();
        assert!(peak < 300, "alias peak {peak}");
    }

    #[tokio::test]
    async fn rapid_watch_changes_apply_only_the_latest_state() {
        let w = crate::testkit::empty("capture-watch-latest");
        {
            let mut cfg = w.app.cfg.write().unwrap();
            cfg.capture.enabled = true;
            cfg.capture.channels = 2;
            cfg.capture.command = "while true; do dd if=/dev/zero bs=4096 count=1 2>/dev/null; sleep 0.02; done".into();
        }
        let task = tokio::spawn(run(w.app.clone()));
        let wait_for = async |yes: bool| {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let ready = {
                        let st = w.app.status.lock().unwrap();
                        if yes { st.capture_ok } else { !st.capture_ok && st.last_audio.is_none() }
                    };
                    if ready { return; }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("capture did not follow the source switch");
        };

        w.app.source1_enabled.send_replace(true);
        wait_for(true).await;
        assert!(w.app.ring.lock().unwrap().total > 0);

        // No awaits between sends: the capture task can only observe the
        // latest value. Off must still stop quietly, never as a child failure.
        w.app.source1_enabled.send_replace(false);
        w.app.source1_enabled.send_replace(true);
        w.app.source1_enabled.send_replace(false);
        wait_for(false).await;
        let st = w.app.status.lock().unwrap().clone();
        assert_eq!(st.capture_error, "");
        assert!(st.last_audio.is_none());
        let total = w.app.ring.lock().unwrap().total;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(w.app.ring.lock().unwrap().total, total, "off must stop the writer");

        // On wakes the waiting task immediately and starts a fresh epoch.
        w.app.source1_enabled.send_replace(true);
        wait_for(true).await;
        assert!(w.app.ring.lock().unwrap().total > total);
        task.abort();
        let _ = task.await;
    }

    #[test]
    fn default_command_uses_arecord() {
        let c = crate::config::Capture { device: "whisplaysound".into(), ..Default::default() };
        assert_eq!(command_line(&c), "exec arecord -q -D 'whisplaysound' -f S16_LE -c 2 -r 48000 -t raw");
    }
}
