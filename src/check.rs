//! `shoebill check`: walk through everything the server needs and say plainly
//! what works. Meant to be run on the device before switching over.

use crate::config::Config;
use crate::{capture, clips, names, worker};
use anyhow::Result;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

struct Report {
    failed: u32,
    warned: u32,
}

impl Report {
    fn pass(&mut self, what: &str, detail: impl AsRef<str>) {
        println!("PASS  {what}: {}", detail.as_ref());
    }
    fn warn(&mut self, what: &str, detail: impl AsRef<str>) {
        self.warned += 1;
        println!("WARN  {what}: {}", detail.as_ref());
    }
    fn fail(&mut self, what: &str, detail: impl AsRef<str>) {
        self.failed += 1;
        println!("FAIL  {what}: {}", detail.as_ref());
    }
}

fn writable(dir: &Path) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let probe = dir.join(".shoebill-write-test");
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

pub async fn run(config_path: &Path) -> Result<()> {
    let mut r = Report { failed: 0, warned: 0 };
    let cfg = match Config::load(config_path) {
        Ok(c) => {
            r.pass("config", config_path.display().to_string());
            c
        }
        Err(e) => {
            r.fail("config", format!("{e:#}"));
            anyhow::bail!("1 check failed");
        }
    };
    let full = cfg.capture.enabled;
    println!("      mode: {}", if full { "full (shoebill owns the microphone and the model)" } else { "web-only (shoebill only shows an existing database)" });

    if writable(&cfg.paths.data_dir) {
        r.pass("data folder", cfg.paths.data_dir.display().to_string());
    } else {
        r.fail("data folder", format!("cannot write to {}", cfg.paths.data_dir.display()));
    }

    // detections database
    if cfg.paths.birds_db.exists() {
        match rusqlite::Connection::open(&cfg.paths.birds_db).and_then(|c| c.query_row("SELECT COUNT(*) FROM detections", [], |row| row.get::<_, i64>(0))) {
            Ok(n) => r.pass("detections database", format!("{} ({n} detections)", cfg.paths.birds_db.display())),
            Err(e) => r.fail("detections database", format!("{}: {e}", cfg.paths.birds_db.display())),
        }
        let dir = cfg.paths.birds_db.parent().unwrap_or(Path::new("."));
        if full && !writable(dir) {
            r.fail("detections database", format!("cannot write in {}", dir.display()));
        }
    } else if full {
        r.warn("detections database", format!("{} does not exist yet; it will be created", cfg.paths.birds_db.display()));
    } else {
        r.fail("detections database", format!("{} does not exist", cfg.paths.birds_db.display()));
    }

    // clips
    if full {
        if writable(&cfg.paths.clips_dir) {
            r.pass("clips folder", cfg.paths.clips_dir.display().to_string());
        } else {
            r.fail("clips folder", format!("cannot write to {}", cfg.paths.clips_dir.display()));
        }
        let ffmpeg = clips::ffmpeg_available();
        if cfg.clips.format == "wav" {
            r.pass("clip format", "wav (written directly)");
        } else if ffmpeg {
            r.pass("clip format", format!("{} through ffmpeg", cfg.clips.format));
        } else {
            r.warn("clip format", format!("{} needs ffmpeg, which is missing; clips will be wav", cfg.clips.format));
        }
    } else if cfg.paths.clips_dir.join("By_Date").is_dir() {
        r.pass("clips folder", cfg.paths.clips_dir.display().to_string());
    } else {
        r.warn("clips folder", format!("{}/By_Date not found; clips will not play", cfg.paths.clips_dir.display()));
    }

    // names and model files
    let n = names::Names::load(&cfg.paths.model_dir, &cfg.site.language);
    if n.len() > 0 {
        r.pass("bird names", format!("{} names ({})", n.len(), cfg.site.language));
    } else {
        r.warn("bird names", format!("none found in {}; the UI will show scientific names and Add a bird will not search", cfg.paths.model_dir.display()));
    }
    if cfg.worker.enabled {
        let meta = if cfg.location.meta_model_version == 2 { "BirdNET_GLOBAL_6K_V2.4_MData_Model_V2_FP16.tflite" } else { "BirdNET_GLOBAL_6K_V2.4_MData_Model_FP16.tflite" };
        for file in ["BirdNET_GLOBAL_6K_V2.4_Model_FP16.tflite", "BirdNET_GLOBAL_6K_V2.4_Model_FP16_Labels.txt", meta] {
            let p = cfg.paths.model_dir.join(file);
            if p.is_file() {
                r.pass("model file", file);
            } else {
                r.fail("model file", format!("{} is missing", p.display()));
            }
        }
        worker_check(&cfg, &mut r).await;
    } else if full {
        r.fail("worker", "capture is on but worker.enabled is false: nothing would be detected");
    } else {
        r.pass("worker", "off (web-only)");
    }

    if full {
        capture_check(&cfg, &mut r).await;
        command_source_checks(&cfg, &mut r).await;
    } else {
        r.pass("microphone", "not used (web-only)");
    }

    https_check(&cfg, &mut r).await;

    // port
    match tokio::net::TcpListener::bind(&cfg.server.listen).await {
        Ok(_) => r.pass("listen address", &cfg.server.listen),
        Err(e) => r.warn("listen address", format!("{} is not free right now ({e}); fine if shoebill is already running", cfg.server.listen)),
    }
    if cfg.auth.password.is_empty() {
        r.warn("login", "no password set; anyone on the network can open the UI");
    } else {
        r.pass("login", format!("user {}", cfg.auth.user));
    }
    if cfg.notifications.enabled {
        let curl = std::process::Command::new("curl").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
        if curl { r.pass("notifications", "curl found") } else { r.fail("notifications", "curl is missing") }
    }

    println!();
    if r.failed > 0 {
        anyhow::bail!("{} check(s) failed, {} warning(s)", r.failed, r.warned);
    }
    println!("All checks passed ({} warning(s)).", r.warned);
    Ok(())
}

/// Load the certificate and key the way the server will, and say when it runs out.
async fn https_check(cfg: &Config, r: &mut Report) {
    let s = &cfg.server;
    if s.https_listen.is_empty() {
        r.pass("https", "off (plain HTTP only; browsers will not share a location with the page)");
        return;
    }
    crate::tls::install_crypto();
    match crate::tls::load(Path::new(&s.tls_cert), Path::new(&s.tls_key)).await {
        Ok(_) => r.pass("https certificate", format!("{} and its key load", s.tls_cert)),
        Err(e) => return r.fail("https certificate", format!("{e:#}")),
    }
    // Expiry and names, if openssl is around to read them.
    let out = std::process::Command::new("openssl").args(["x509", "-noout", "-enddate", "-ext", "subjectAltName", "-in", &s.tls_cert]).output();
    if let Ok(out) = out {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let line: Vec<&str> = text.lines().map(|l| l.trim()).filter(|l| !l.is_empty() && !l.starts_with("X509v3")).collect();
            r.pass("https certificate", line.join("; "));
            if !s.public_url.is_empty() {
                let name = s.public_url.trim_start_matches("https://").trim_start_matches("http://").split(['/', ':']).next().unwrap_or("");
                let covered = text.split([',', '\n']).any(|part| {
                    let san = part.trim().trim_start_matches("DNS:");
                    san == name || (san.starts_with("*.") && name.split_once('.').map(|(_, rest)| rest == &san[2..]).unwrap_or(false))
                });
                if covered {
                    r.pass("https name", format!("the certificate covers {name}"));
                } else {
                    r.fail("https name", format!("the certificate does not cover {name}; browsers will warn"));
                }
            }
        }
    }
    match std::net::TcpListener::bind(&s.https_listen) {
        Ok(_) => r.pass("https address", &s.https_listen),
        Err(e) => r.warn("https address", format!("{} is not free right now ({e}); fine if shoebill is already running", s.https_listen)),
    }
    if s.public_url.is_empty() {
        r.warn("https", "server.public_url is not set; plain-HTTP visitors are redirected to whatever address they typed, which the certificate may not cover");
    }
}

/// Start the worker by hand, ask for the local list, and score three seconds of silence.
async fn worker_check(cfg: &Config, r: &mut Report) {
    let script = match worker::install_script(&cfg.paths.data_dir) {
        Ok(p) => p,
        Err(e) => return r.fail("worker", format!("{e:#}")),
    };
    let started = Instant::now();
    let child = Command::from(worker::command(cfg, &script))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return r.fail("worker", format!("cannot start {}: {e}", cfg.worker.python)),
    };
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut stderr = child.stderr.take().unwrap();

    async fn ask(stdin: &mut tokio::process::ChildStdin, stdout: &mut BufReader<tokio::process::ChildStdout>, header: String, audio: Option<Vec<u8>>) -> Result<serde_json::Value> {
        stdin.write_all(header.as_bytes()).await?;
        stdin.write_all(b"\n").await?;
        if let Some(a) = audio {
            stdin.write_all(&a).await?;
        }
        stdin.flush().await?;
        let mut line = String::new();
        loop {
            line.clear();
            if stdout.read_line(&mut line).await? == 0 {
                anyhow::bail!("the worker exited");
            }
            if line.trim_start().starts_with('{') {
                break;
            }
        }
        let v: serde_json::Value = serde_json::from_str(line.trim())?;
        if v["ok"].as_bool() != Some(true) {
            anyhow::bail!("{}", v["error"].as_str().unwrap_or("unknown error"));
        }
        Ok(v)
    }

    let steps = async {
        let hello = ask(&mut stdin, &mut stdout, r#"{"op":"hello"}"#.into(), None).await?;
        let week = crate::pipeline::model_week(&cfg.location.week_scale, chrono::Local::now());
        let sp = ask(&mut stdin, &mut stdout, serde_json::json!({"op":"species","lat":cfg.location.latitude,"lon":cfg.location.longitude,"week":week}).to_string(), None).await?;
        let local = sp["species"].as_array().map(|a| a.iter().filter(|s| s[1].as_f64().unwrap_or(0.0) >= cfg.location.threshold as f64).count()).unwrap_or(0);
        let t = Instant::now();
        let samples = 3 * 48_000;
        let score = ask(&mut stdin, &mut stdout, serde_json::json!({"op":"score","samples":samples,"sensitivity":cfg.detection.sensitivity}).to_string(), Some(vec![0u8; samples * 2])).await?;
        Ok::<_, anyhow::Error>((hello, local, week, score, t.elapsed()))
    };
    match tokio::time::timeout(Duration::from_secs(300), steps).await {
        Ok(Ok((hello, local, week, score, took))) => {
            r.pass("worker", format!("{} with {} labels, started in {:.1}s", hello["runtime"].as_str().unwrap_or("?"), hello["labels"], started.elapsed().as_secs_f32() - took.as_secs_f32()));
            if local > 0 {
                r.pass("local bird list", format!("{local} species expected at {}, {} in week {week}", cfg.location.latitude, cfg.location.longitude));
            } else {
                r.warn("local bird list", "empty: no bird would be filtered by place");
            }
            r.pass("scoring", format!("3 s of silence scored in {:.2}s including model load ({} slice)", took.as_secs_f32(), score["slices"].as_array().map(|a| a.len()).unwrap_or(0)));
            match score["peak_mb"].as_f64() {
                Some(mb) => r.pass("worker memory", format!("peak {mb:.0} MB after the first score")),
                None => r.warn("worker memory", "the worker could not report its memory use"),
            }
            let off = hello["xnnpack"].as_bool() == Some(false);
            if cfg.worker.xnnpack {
                r.pass("accelerator", "XNNPACK on (worker.xnnpack = true)");
            } else if off {
                r.pass("accelerator", "XNNPACK off (worker.xnnpack = false): less memory, slower scoring");
            } else {
                r.fail("accelerator", "worker.xnnpack is false, but this TFLite runtime cannot turn XNNPACK off. Memory use will be as with it on; do not count on this setting to save memory here");
            }
        }
        Ok(Err(e)) => {
            drop(stdin);
            let _ = child.kill().await;
            let mut text = String::new();
            let _ = tokio::time::timeout(Duration::from_secs(2), stderr.read_to_string(&mut text)).await;
            let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
            r.fail("worker", format!("{e:#} {last}"));
        }
        Err(_) => r.fail("worker", "no answer within 5 minutes"),
    }
}

/// Read one microphone for two seconds and report how much arrived and how loud it was.
async fn probe_mic(r: &mut Report, label: &str, line: &str, channels: usize) {
    let child = Command::new("sh").arg("-c").arg(line).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return r.fail(label, format!("cannot run `{line}`: {e}")),
    };
    let mut out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    let want = 2 * 48_000 * 2 * channels;
    let mut data = Vec::with_capacity(want);
    let mut buf = vec![0u8; 16 * 1024];
    let read = async {
        while data.len() < want {
            match out.read(&mut buf).await {
                Ok(0) | Err(_) => break,
                Ok(n) => data.extend_from_slice(&buf[..n]),
            }
        }
    };
    let timed_out = tokio::time::timeout(Duration::from_secs(8), read).await.is_err();
    let _ = child.kill().await;
    if data.len() < want {
        let mut text = String::new();
        let _ = tokio::time::timeout(Duration::from_secs(1), err.read_to_string(&mut text)).await;
        let last = text.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no error message");
        let why = if timed_out { "too little audio arrived in 8 s" } else { "the capture command ended early" };
        return r.fail(label, format!("{why} ({} of {want} bytes). `{line}` said: {last}", data.len()));
    }
    let peak = data.chunks_exact(2).map(|b| (i16::from_le_bytes([b[0], b[1]]) as i32).abs()).max().unwrap_or(0);
    let db = if peak > 0 { 20.0 * (peak as f32 / 32768.0).log10() } else { -96.0 };
    if peak == 0 {
        r.warn(label, "2 s captured but it is digital silence");
    } else {
        r.pass(label, format!("2 s captured, peak {db:.0} dBFS"));
    }
}

/// The built-in microphone, as before.
async fn capture_check(cfg: &Config, r: &mut Report) {
    let line = capture::command_line(&cfg.capture);
    probe_mic(r, "microphone", &line, cfg.capture.channels as usize).await;
}

/// The extra command microphones declared for testing (SB-80): one probe each.
async fn command_source_checks(cfg: &Config, r: &mut Report) {
    let db = match crate::db::Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), false, false) {
        Ok(db) => db,
        Err(e) => return r.warn("microphones", format!("cannot read {}: {e:#}", cfg.shoebill_db().display())),
    };
    let sources = db.sources().unwrap_or_default();
    let declared: Vec<_> = sources.iter().filter(|s| !s.removed && s.kind == "command").collect();
    if declared.is_empty() {
        return;
    }
    for s in declared {
        if !s.enabled {
            r.warn("microphone", format!("{} (microphone {}) is declared but switched off", s.name, s.id));
            continue;
        }
        let line = s.command.clone();
        probe_mic(r, &format!("microphone {}: {}", s.id, s.name), &line, s.channels.max(1) as usize).await;
    }
}
