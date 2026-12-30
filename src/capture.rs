//! One read of a microphone.
//!
//! Every source that is on runs its own task here. A child process (arecord
//! for the built-in microphone, a configured command for a test source)
//! writes raw PCM to its stdout. Whatever feeds off a source gets it from the
//! source's own runtime: its ring, its status, its live stream.
//!
//! Turning a source off kills its child (and the child's children, so nothing
//! is left behind), frees its ring and leaves the task waiting on the switch.
//! Turning it on starts a fresh child.

use crate::app::{App, SourceRuntime, LIVE_RATE, RATE};
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

/// A command source that sends nothing for this long is restarted (SB-11).
pub const WATCHDOG: Duration = Duration::from_secs(10);

/// The built-in microphone's command line, from the live config: Save edits
/// the device, channel count or custom command without a restart.
pub fn command_line(cfg: &crate::config::Capture) -> String {
    if !cfg.command.trim().is_empty() {
        cfg.command.clone()
    } else {
        format!("exec arecord -q -D '{}' -f S16_LE -c {} -r {} -t raw", cfg.device.replace('\'', ""), cfg.channels, RATE)
    }
}

/// The command for one source. The built-in microphone follows the config;
/// a command source runs the line its config entry declares.
fn command_for(rt: &SourceRuntime, cfg: &crate::config::Config) -> (String, usize) {
    if rt.record.id == 1 {
        (command_line(&cfg.capture), cfg.capture.channels as usize)
    } else {
        (rt.record.command.clone(), rt.record.channels.max(1) as usize)
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Stop {
    Off,
    Restart,
    Ended(String),
}

fn clear_off_status(app: &App, rt: &SourceRuntime) {
    {
        let mut st = rt.status.lock().unwrap();
        *st = crate::app::SourceStatus::default();
    }
    announce(app, rt);
}

/// Tell every open screen a source's state changed (SB-41).
fn announce(app: &App, rt: &SourceRuntime) {
    if let Some(out) = crate::web::screens::source_snapshot(app, &rt.record) {
        app.publish("source", &out);
    }
}

/// Kill the child and everything it started. The child leads its own process
/// group, so one signal reaches the whole tree; no grandchild is left behind.
async fn stop_child(_child: &mut tokio::process::Child, process_group: Option<u32>) {
    if let Some(id) = process_group {
        #[cfg(unix)]
        unsafe {
            libc::kill(-(id as libc::pid_t), libc::SIGKILL);
        }
        #[cfg(not(unix))]
        {
            let _ = id;
        }
    }
}

pub async fn run(app: Arc<App>) {
    if !app.cfg().capture.enabled {
        return; // capture.enabled=false remains web-only mode.
    }
    let runtimes = app.all_runtimes();
    let mut tasks = Vec::new();
    for rt in runtimes {
        tasks.push(tokio::spawn(source_task(app.clone(), rt, WATCHDOG)));
    }
    for task in tasks {
        let _ = task.await;
    }
}

async fn source_task(app: Arc<App>, rt: Arc<SourceRuntime>, watchdog: Duration) {
    let mut enabled = rt.enabled.subscribe();
    loop {
        // An intentionally off source waits here, without a child and without
        // failure retries. Its ring holds no memory while it waits.
        while !*enabled.borrow_and_update() {
            clear_off_status(&app, &rt);
            rt.ring.lock().unwrap().release();
            if enabled.changed().await.is_err() {
                return;
            }
        }
        // Re-read after every restart: Save may have changed the device,
        // channel count or custom capture command while this task was alive.
        let cfg = app.cfg();
        let (line, channels) = command_for(&rt, &cfg);
        let is_command = rt.record.kind == "command";
        tracing::info!("capture (microphone {}): {line}", rt.record.id);
        rt.ring.lock().unwrap().allocate();
        let result = run_once(&app, &rt, &line, channels, is_command, watchdog, &mut enabled).await;
        match result {
            Ok(Stop::Off) => {
                clear_off_status(&app, &rt);
                rt.ring.lock().unwrap().release();
                continue;
            }
            Ok(Stop::Restart) => {
                // A stalled child gets the same three-second breathing space
                // as a failed one instead of tight-looping a slow starter.
            }
            Ok(Stop::Ended(msg)) => {
                // Off may have raced with stdout closing. The latest watch
                // value wins, so an intentional stop never becomes an error.
                if !*enabled.borrow_and_update() {
                    clear_off_status(&app, &rt);
                    rt.ring.lock().unwrap().release();
                    continue;
                }
                tracing::warn!("microphone {} stopped: {msg}", rt.record.id);
                {
                    let mut st = rt.status.lock().unwrap();
                    st.ok = false;
                    st.error = msg;
                }
                announce(&app, &rt);
            }
            Err(e) => {
                if !*enabled.borrow_and_update() {
                    clear_off_status(&app, &rt);
                    rt.ring.lock().unwrap().release();
                    continue;
                }
                tracing::warn!("capture failed: {e}");
                {
                    let mut st = rt.status.lock().unwrap();
                    st.ok = false;
                    st.error = e.to_string();
                }
                announce(&app, &rt);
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
    rt: &Arc<SourceRuntime>,
    line: &str,
    channels: usize,
    watched: bool,
    watchdog: Duration,
    enabled: &mut tokio::sync::watch::Receiver<bool>,
) -> anyhow::Result<Stop> {
    let mut command = Command::new("sh");
    command.arg("-c").arg(line).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    // A new process group: killing the group also kills anything the command
    // started, so no grandchild is orphaned.
    #[cfg(unix)]
    command.process_group(0);
    let mut child = command.spawn()?;
    // Retain the group id even if the direct shell exits before cleanup; its
    // grandchildren may still be holding the pipes open.
    let process_group = child.id();
    let mut out = child.stdout.take().expect("piped stdout");
    let mut err = child.stderr.take().expect("piped stderr");
    let stderr_task = tokio::spawn(async move {
        let mut text = String::new();
        let _ = err.read_to_string(&mut text).await;
        text
    });

    rt.ring.lock().unwrap().mark_gap();
    let frame = channels * 2;
    let mut buf = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let mut mono: Vec<i16> = Vec::with_capacity(8192);
    let mut live = Decimator::new();
    let mut live_out: Vec<u8> = Vec::with_capacity(8192);
    let mut peak: i32 = 0;
    let mut peak_since = Instant::now();
    let mut first = true;
    let mut last_byte = tokio::time::Instant::now();

    loop {
        let n = tokio::select! {
            r = out.read(&mut buf) => r?,
            changed = enabled.changed() => {
                changed?;
                if !*enabled.borrow_and_update() {
                    stop_child(&mut child, process_group).await;
                    child.kill().await?;
                    stderr_task.abort();
                    return Ok(Stop::Off);
                }
                continue;
            }
            _ = rt.restart.notified() => {
                stop_child(&mut child, process_group).await;
                child.kill().await?;
                stderr_task.abort();
                return Ok(Stop::Restart);
            }
            _ = tokio::time::sleep_until(last_byte + watchdog), if watched => {
                tracing::warn!("microphone {} sent nothing for {} s; restarting it", rt.record.id, watchdog.as_secs());
                stop_child(&mut child, process_group).await;
                child.kill().await?;
                stderr_task.abort();
                {
                    let mut st = rt.status.lock().unwrap();
                    st.ok = false;
                    st.error = format!("Nothing arrived for {} seconds, so it was started again", watchdog.as_secs());
                }
                announce(app, rt);
                return Ok(Stop::Restart);
            }
        };
        last_byte = tokio::time::Instant::now();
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
        rt.ring.lock().unwrap().push(&mono);

        if first || peak_since.elapsed() >= Duration::from_secs(1) {
            {
                let mut st = rt.status.lock().unwrap();
                st.ok = true;
                st.error.clear();
                st.last_audio = Some(Instant::now());
                st.level_db = if peak > 0 { 20.0 * (peak as f32 / 32768.0).log10() } else { -96.0 };
            }
            if first {
                announce(app, rt);
            }
            peak = 0;
            peak_since = Instant::now();
            first = false;
        }

        if rt.live.receiver_count() > 0 {
            live.feed(&mono, &mut live_out);
            // about a tenth of a second per frame
            if live_out.len() >= (LIVE_RATE as usize / 10) * 2 {
                let _ = rt.live.send(Arc::new(std::mem::take(&mut live_out)));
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
    use crate::db::SourceRecord;
    use crate::testkit;
    use std::time::Duration;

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

    /// Writes forever (`cat /dev/zero`), so the test must turn the source off.
    #[tokio::test]
    async fn a_source_off_stops_its_child_frees_its_ring_and_on_resumes() {
        let w = testkit::empty("capture-source-off");
        w.app.cfg.write().unwrap().capture.enabled = true;
        // Writes about as fast as a real microphone: 50 ms worth every 50 ms.
        // (A firehose like `cat /dev/zero` would spin a single-threaded test runtime.)
        let id = testkit::add_command_source(&w, 2, "Trickle", "exec sh -c 'while true; do dd if=/dev/zero bs=4800 count=1 2>/dev/null; sleep 0.05; done'", 1, true);
        let rt = w.app.source_runtime(id).unwrap();
        let task = tokio::spawn(source_task(w.app.clone(), rt.clone(), WATCHDOG));

        let wait_for = async |yes: bool| {
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let ready = rt.status.lock().unwrap().ok == yes;
                    if ready {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("capture did not follow the source switch");
        };
        rt.enabled.send_replace(true);

        wait_for(true).await;
        assert!(rt.ring.lock().unwrap().total > 0, "audio lands in the source's own ring");

        rt.enabled.send_replace(false);
        wait_for(false).await;
        let total = rt.ring.lock().unwrap().total;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(rt.ring.lock().unwrap().total, total, "off must stop the writer");

        rt.enabled.send_replace(true);
        wait_for(true).await;
        assert!(rt.ring.lock().unwrap().total > total, "on starts a fresh child writing again");
        rt.enabled.send_replace(false);
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                if rt.ring.lock().unwrap().total == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("off must free the ring");
        task.abort();
        let _ = task.await;
    }

    /// Writes for a moment, then goes quiet without ending: the watchdog must
    /// kill it and start it again (SB-11). No grandchild is left behind.
    #[tokio::test]
    async fn a_stalled_command_source_is_restarted_by_the_watchdog() {
        let w = testkit::empty("capture-watchdog");
        w.app.cfg.write().unwrap().capture.enabled = true;
        // Half a second of audio, then sleep in the foreground forever.
        let id = testkit::add_command_source(&w, 2, "Stall", "dd if=/dev/zero bs=24000 count=1 2>/dev/null; exec sleep 60", 1, true);
        let rt = w.app.source_runtime(id).unwrap();
        let task = tokio::spawn(source_task(w.app.clone(), rt.clone(), Duration::from_secs(2)));
        // The ring fills in bursts: write, stall, watchdog, write again.
        // Every return of audio after a stall is one restart.
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut resumes = 0;
        let mut stalled = false;
        let mut last = 0u64;
        while Instant::now() < deadline && resumes < 2 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let total = rt.ring.lock().unwrap().total;
            if total > last {
                if stalled {
                    resumes += 1;
                }
                stalled = false;
            } else if total > 0 && total == last {
                stalled = true; // the writer has gone quiet
            }
            last = total;
        }
        assert!(resumes >= 2, "the watchdog never restarted the stalled source (ring at {last})");
        assert!(rt.ring.lock().unwrap().total > 12_000, "audio kept arriving after the restarts");
        rt.enabled.send_replace(false);
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn rapid_watch_changes_apply_only_the_latest_state() {
        let w = testkit::empty("capture-watch-latest");
        w.app.cfg.write().unwrap().capture.enabled = true;
        let id = testkit::add_command_source(&w, 2, "Pulse", "while true; do dd if=/dev/zero bs=4096 count=1 2>/dev/null; sleep 0.02; done", 1, true);
        let rt = w.app.source_runtime(id).unwrap();
        let task = tokio::spawn(source_task(w.app.clone(), rt.clone(), WATCHDOG));
        let wait_for = async |yes: bool| {
            tokio::time::timeout(Duration::from_secs(3), async {
                loop {
                    let ready = {
                        let st = rt.status.lock().unwrap();
                        if yes { st.ok } else { !st.ok && st.last_audio.is_none() }
                    };
                    if ready {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("capture did not follow the source switch");
        };

        rt.enabled.send_replace(true);
        wait_for(true).await;
        assert!(rt.ring.lock().unwrap().total > 0);

        // No awaits between sends: the capture task can only observe the
        // latest value. Off must still stop quietly, never as a child failure.
        rt.enabled.send_replace(false);
        rt.enabled.send_replace(true);
        rt.enabled.send_replace(false);
        wait_for(false).await;
        let st = rt.status.lock().unwrap().clone();
        assert_eq!(st.error, "");
        assert!(st.last_audio.is_none());
        let total = rt.ring.lock().unwrap().total;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(rt.ring.lock().unwrap().total, total, "off must stop the writer");

        // On wakes the waiting task immediately and starts a fresh epoch.
        rt.enabled.send_replace(true);
        wait_for(true).await;
        assert!(rt.ring.lock().unwrap().total > total);
        rt.enabled.send_replace(false);
        task.abort();
        let _ = task.await;
    }

    #[test]
    fn default_command_uses_arecord() {
        let c = crate::config::Capture { device: "whisplaysound".into(), ..Default::default() };
        assert_eq!(command_line(&c), "exec arecord -q -D 'whisplaysound' -f S16_LE -c 2 -r 48000 -t raw");
    }

    #[test]
    fn command_for_follows_kind() {
        let cfg = crate::config::Config::default();
        let builtin = SourceRuntime::new(SourceRecord {
            id: 1,
            kind: "builtin".into(),
            name: "Built-in".into(),
            enabled: true,
            device: String::new(),
            channels: 2,
            command: String::new(),
            removed: false,
        });
        let (line, channels) = command_for(&builtin, &cfg);
        assert_eq!(line, command_line(&cfg.capture));
        assert_eq!(channels, 2);

        let custom = SourceRuntime::new(SourceRecord {
            id: 2,
            kind: "command".into(),
            name: "Test tone".into(),
            enabled: true,
            device: String::new(),
            channels: 1,
            command: "play-a-tone".into(),
            removed: false,
        });
        let (line, channels) = command_for(&custom, &cfg);
        assert_eq!(line, "play-a-tone");
        assert_eq!(channels, 1);
    }
}
