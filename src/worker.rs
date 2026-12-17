//! The link to the Python scoring worker.
//!
//! The worker is a child process that owns the TFLite models. Requests go
//! down its stdin (a JSON line, then raw audio for a score), answers come
//! back as one JSON line. One request at a time. If it dies or hangs it is
//! started again on the next request.

use crate::app::App;
use anyhow::{anyhow, bail, Context, Result};
use serde::Deserialize;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

pub const SCRIPT: &str = include_str!("../worker/shoebill_worker.py");

#[derive(Debug, Clone, Deserialize)]
pub struct Slice {
    pub start: f32,
    pub end: f32,
    pub human: bool,
    pub top: Vec<(String, f32)>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ScoreOut {
    pub ms: u64,
    /// The most memory the worker has held, in MB, if it could tell.
    #[serde(default)]
    pub peak_mb: Option<f64>,
    pub slices: Vec<Slice>,
}

enum Job {
    Score { pcm: Vec<i16>, overlap: f32, sensitivity: f32, privacy: f32, reply: oneshot::Sender<Result<ScoreOut>> },
    Species { lat: f64, lon: f64, week: u32, reply: oneshot::Sender<Result<Vec<(String, f32)>>> },
    Warm { reply: oneshot::Sender<Result<()>> },
}

#[derive(Clone)]
pub struct Handle {
    tx: mpsc::Sender<Job>,
}

impl Handle {
    pub async fn score(&self, pcm: Vec<i16>, overlap: f32, sensitivity: f32, privacy: f32) -> Result<ScoreOut> {
        let (reply, rx) = oneshot::channel();
        self.tx.send(Job::Score { pcm, overlap, sensitivity, privacy, reply }).await.map_err(|_| anyhow!("worker task is gone"))?;
        rx.await.map_err(|_| anyhow!("worker task dropped the request"))?
    }

    pub async fn species(&self, lat: f64, lon: f64, week: u32) -> Result<Vec<(String, f32)>> {
        let (reply, rx) = oneshot::channel();
        self.tx.send(Job::Species { lat, lon, week, reply }).await.map_err(|_| anyhow!("worker task is gone"))?;
        rx.await.map_err(|_| anyhow!("worker task dropped the request"))?
    }

    pub async fn warm(&self) -> Result<()> {
        let (reply, rx) = oneshot::channel();
        self.tx.send(Job::Warm { reply }).await.map_err(|_| anyhow!("worker task is gone"))?;
        rx.await.map_err(|_| anyhow!("worker task dropped the request"))?
    }
}

/// Write the embedded worker script next to shoebill's data and return its path.
pub fn install_script(data_dir: &std::path::Path) -> Result<PathBuf> {
    std::fs::create_dir_all(data_dir).with_context(|| format!("cannot create {}", data_dir.display()))?;
    let path = data_dir.join("shoebill_worker.py");
    let current = std::fs::read_to_string(&path).unwrap_or_default();
    if current != SCRIPT {
        std::fs::write(&path, SCRIPT).with_context(|| format!("cannot write {}", path.display()))?;
    }
    Ok(path)
}

/// The worker's command line for this configuration, without stdio set up.
pub fn command(cfg: &crate::config::Config, script: &std::path::Path) -> std::process::Command {
    let mut cmd = std::process::Command::new(&cfg.worker.python);
    cmd.arg("-u").arg(script).arg("--model-dir").arg(&cfg.paths.model_dir).arg("--meta-version").arg(cfg.location.meta_model_version.to_string());
    if cfg.worker.threads > 0 {
        cmd.arg("--threads").arg(cfg.worker.threads.to_string());
    }
    if !cfg.worker.xnnpack {
        cmd.arg("--no-xnnpack");
    }
    cmd.env("TF_CPP_MIN_LOG_LEVEL", "3").env("CUDA_VISIBLE_DEVICES", "");
    cmd
}

struct Proc {
    _child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    runtime: String,
}

impl Proc {
    async fn start(app: &App) -> Result<Proc> {
        let cfg = app.cfg();
        let script = install_script(&cfg.paths.data_dir)?;
        let mut cmd = Command::from(command(&cfg, &script));
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
            .with_context(|| format!("cannot start {}", cfg.worker.python))?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        let mut p = Proc { _child: child, stdin, stdout, runtime: String::new() };
        // Loading numpy and the runtime from an SD card can take a while on a Pi Zero.
        let hello = tokio::time::timeout(Duration::from_secs(180), p.call(br#"{"op":"hello"}"#, None))
            .await
            .map_err(|_| anyhow!("the worker did not answer within 3 minutes"))??;
        p.runtime = hello["runtime"].as_str().unwrap_or("").to_string();
        if !cfg.worker.xnnpack && hello["xnnpack"].as_bool() != Some(false) {
            tracing::warn!("worker.xnnpack is false, but this TFLite runtime cannot turn XNNPACK off: memory use will be as with it on");
        }
        Ok(p)
    }

    async fn call(&mut self, header: &[u8], audio: Option<&[u8]>) -> Result<serde_json::Value> {
        self.stdin.write_all(header).await?;
        self.stdin.write_all(b"\n").await?;
        if let Some(bytes) = audio {
            self.stdin.write_all(bytes).await?;
        }
        self.stdin.flush().await?;
        let mut line = String::new();
        loop {
            line.clear();
            let n = self.stdout.read_line(&mut line).await?;
            if n == 0 {
                bail!("the worker exited");
            }
            // The answer is the first line that is a JSON object; anything else is stray library output.
            if line.trim_start().starts_with('{') {
                break;
            }
        }
        let v: serde_json::Value = serde_json::from_str(line.trim()).context("the worker sent something that is not JSON")?;
        if v["ok"].as_bool() != Some(true) {
            bail!("worker error: {}", v["error"].as_str().unwrap_or("unknown"));
        }
        Ok(v)
    }
}

pub fn spawn(app: Arc<App>) -> Handle {
    let (tx, mut rx) = mpsc::channel::<Job>(8);
    tokio::spawn(async move {
        let mut proc: Option<Proc> = None;
        while let Some(job) = rx.recv().await {
            if proc.is_none() {
                match Proc::start(&app).await {
                    Ok(p) => {
                        tracing::info!("worker ready ({})", p.runtime);
                        let mut st = app.status.lock().unwrap();
                        st.worker_ok = true;
                        st.worker_runtime = p.runtime.clone();
                        st.worker_error.clear();
                        drop(st);
                        proc = Some(p);
                    }
                    Err(e) => {
                        tracing::warn!("worker failed to start: {e:#}");
                        {
                            let mut st = app.status.lock().unwrap();
                            st.worker_ok = false;
                            st.worker_error = format!("{e:#}");
                        }
                        fail(job, anyhow!("{e:#}"));
                        tokio::time::sleep(Duration::from_secs(5)).await;
                        continue;
                    }
                }
            }
            let p = proc.as_mut().unwrap();
            let outcome = tokio::time::timeout(Duration::from_secs(180), handle(p, job)).await;
            let broken = match outcome {
                Ok(Ok(())) => false,
                Ok(Err(e)) => {
                    tracing::warn!("worker request failed: {e:#}");
                    app.status.lock().unwrap().worker_error = format!("{e:#}");
                    true
                }
                Err(_) => {
                    tracing::warn!("worker request timed out");
                    app.status.lock().unwrap().worker_error = "the worker stopped answering".into();
                    true
                }
            };
            if broken {
                app.status.lock().unwrap().worker_ok = false;
                proc = None; // dropping kills the child; the next request starts a fresh one
            }
        }
    });
    Handle { tx }
}

fn fail(job: Job, e: anyhow::Error) {
    match job {
        Job::Score { reply, .. } => drop(reply.send(Err(e))),
        Job::Species { reply, .. } => drop(reply.send(Err(e))),
        Job::Warm { reply } => drop(reply.send(Err(e))),
    }
}

/// Runs one job. An Err means the process can no longer be trusted (I/O broke
/// mid-request); errors the worker reported cleanly are passed to the caller only.
async fn handle(p: &mut Proc, job: Job) -> Result<()> {
    match job {
        Job::Warm { reply } => {
            let r = p.call(br#"{"op":"warm"}"#, None).await;
            finish(reply, r.map(|_| ()))
        }
        Job::Species { lat, lon, week, reply } => {
            let header = serde_json::json!({ "op": "species", "lat": lat, "lon": lon, "week": week }).to_string();
            let r = p.call(header.as_bytes(), None).await.and_then(|v| {
                serde_json::from_value::<Vec<(String, f32)>>(v["species"].clone()).context("bad species list from the worker")
            });
            finish(reply, r)
        }
        Job::Score { pcm, overlap, sensitivity, privacy, reply } => {
            let header = serde_json::json!({
                "op": "score", "samples": pcm.len(), "overlap": overlap,
                "sensitivity": sensitivity, "top": 10, "privacy_threshold": privacy
            })
            .to_string();
            let mut bytes = Vec::with_capacity(pcm.len() * 2);
            for s in &pcm {
                bytes.extend_from_slice(&s.to_le_bytes());
            }
            let r = p
                .call(header.as_bytes(), Some(&bytes))
                .await
                .and_then(|v| serde_json::from_value::<ScoreOut>(v).context("bad score answer from the worker"));
            finish(reply, r)
        }
    }
}

fn finish<T>(reply: oneshot::Sender<Result<T>>, r: Result<T>) -> Result<()> {
    match r {
        Ok(v) => {
            let _ = reply.send(Ok(v));
            Ok(())
        }
        Err(e) => {
            let text = format!("{e:#}");
            let clean = text.starts_with("worker error:");
            let _ = reply.send(Err(anyhow!("{text}")));
            if clean {
                Ok(())
            } else {
                Err(anyhow!("{text}"))
            }
        }
    }
}
