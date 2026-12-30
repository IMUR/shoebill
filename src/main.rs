//! shoebill: capture, decisions, storage, API and UI in one process.
//! The Python worker next to it only turns audio into scores.

mod app;
mod capture;
mod check;
mod clips;
mod config;
mod db;
mod import;
mod names;
mod notify;
mod photos;
mod setup;
mod signin;
mod pipeline;
mod rules;
mod seed;
#[cfg(test)]
mod testkit;
mod tls;
mod web;
mod worker;

use anyhow::{bail, Context, Result};
use app::App;
use config::Config;
use std::path::PathBuf;
use std::sync::Arc;

const USAGE: &str = "shoebill - bird-identification appliance server

USAGE:
  shoebill run   [--config PATH]      start the server (default command)
  shoebill check [--config PATH]      test the config, paths, model, worker and microphone
  shoebill init  [--config PATH] [--data-dir DIR] [--listen ADDR:PORT]
                                      write a default config file
  shoebill import-birdnet --conf /etc/birdnet/birdnet.conf
                 [--birdnet-dir DIR] [--config PATH] [--data-dir DIR]
                 [--listen ADDR:PORT] [--web-only] [--force]
                                      build a config from an existing BirdNET-Pi install
  shoebill selftest WAV [--expect NAME:P1,P2,...] [--config PATH]
                                      score a 48 kHz recording with the configured Python
                                      and model; prints scores, peak memory and timing
  shoebill set section.key=value ... [--config PATH]
                                      change settings in the config file, e.g.
                                      shoebill set capture.enabled=true server.listen=0.0.0.0:80
  shoebill sources [--config PATH]    list the configured microphones
  shoebill journal-mode wal|delete|show [--config PATH]
                                      change how birds.db is journaled
  shoebill seed-demo --data-dir DIR [--listen ADDR:PORT]
                                      for development: fill DIR (new, empty, or an earlier
                                      demo) with made-up birds, recordings and a config
  shoebill version

The config file defaults to /etc/shoebill/shoebill.toml (or $SHOEBILL_CONFIG).";

struct Args {
    command: String,
    positional: Vec<String>,
    config: PathBuf,
    conf: Option<PathBuf>,
    birdnet_dir: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    listen: Option<String>,
    expect: Option<String>,
    web_only: bool,
    force: bool,
}

fn parse_args() -> Result<Args> {
    let mut it = std::env::args().skip(1);
    let mut a = Args {
        command: String::new(),
        positional: Vec::new(),
        config: std::env::var_os("SHOEBILL_CONFIG").map(PathBuf::from).unwrap_or_else(|| config::DEFAULT_PATH.into()),
        conf: None,
        birdnet_dir: None,
        data_dir: None,
        listen: None,
        expect: None,
        web_only: false,
        force: false,
    };
    while let Some(arg) = it.next() {
        let mut value = |name: &str| it.next().with_context(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--config" | "-c" => a.config = value("--config")?.into(),
            "--conf" => a.conf = Some(value("--conf")?.into()),
            "--birdnet-dir" => a.birdnet_dir = Some(value("--birdnet-dir")?.into()),
            "--data-dir" => a.data_dir = Some(value("--data-dir")?.into()),
            "--listen" => a.listen = Some(value("--listen")?),
            "--expect" => a.expect = Some(value("--expect")?),
            "--web-only" => a.web_only = true,
            "--force" => a.force = true,
            "--help" | "-h" => a.command = "help".into(),
            s if s.starts_with('-') => bail!("unknown option {s}\n\n{USAGE}"),
            s if a.command.is_empty() => a.command = s.into(),
            s => a.positional.push(s.into()),
        }
    }
    if a.command.is_empty() {
        a.command = "run".into();
    }
    Ok(a)
}

fn main() {
    let args = match parse_args() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e:#}");
            std::process::exit(2);
        }
    };
    let result = match args.command.as_str() {
        "help" => {
            println!("{USAGE}");
            Ok(())
        }
        "version" => {
            println!("shoebill {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        "init" => init(&args),
        "import-birdnet" => import_birdnet(&args),
        "journal-mode" => journal_mode(&args),
        "set" => set(&args),
        "sources" => sources(&args),
        "seed-demo" => seed_demo(&args),
        "selftest" => selftest(&args),
        "check" => runtime().block_on(check::run(&args.config)),
        "run" => runtime().block_on(run(&args)),
        other => Err(anyhow::anyhow!("unknown command {other}\n\n{USAGE}")),
    };
    if let Err(e) = result {
        eprintln!("shoebill: {e:#}");
        std::process::exit(1);
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime")
}

fn init(args: &Args) -> Result<()> {
    if args.config.exists() && !args.force {
        bail!("{} already exists (use --force to replace it)", args.config.display());
    }
    let mut cfg = Config::default();
    if let Some(dir) = &args.data_dir {
        cfg.paths.data_dir = dir.clone();
        cfg.paths.birds_db = dir.join("birds.db");
        cfg.paths.clips_dir = dir.join("clips");
        cfg.paths.model_dir = dir.join("model");
    }
    if let Some(listen) = &args.listen {
        cfg.server.listen = listen.clone();
    }
    cfg.save(&args.config)?;
    println!("Wrote {}", args.config.display());
    Ok(())
}

fn import_birdnet(args: &Args) -> Result<()> {
    let conf = args.conf.clone().unwrap_or_else(|| "/etc/birdnet/birdnet.conf".into());
    if args.config.exists() && !args.force {
        bail!("{} already exists (use --force to replace it)", args.config.display());
    }
    let mut imp = import::from_birdnet(&conf, args.birdnet_dir.as_deref())?;
    if let Some(dir) = &args.data_dir {
        imp.config.paths.data_dir = dir.clone();
    }
    if let Some(listen) = &args.listen {
        imp.config.server.listen = listen.clone();
    }
    if args.web_only {
        imp.config.capture.enabled = false;
        imp.config.worker.enabled = false;
        imp.notes.push("Web-only: shoebill will not touch the microphone or run the model. BirdNET-Pi keeps detecting; shoebill shows its database".into());
    }
    imp.config.save(&args.config)?;
    let db = db::Db::open(&imp.config.paths.birds_db, &imp.config.shoebill_db(), false, false)
        .context("the config was written, but the bird choices could not be stored")?;
    let now = app::now_ts();
    for (sci, state) in &imp.birds {
        db.set_bird_state(sci, *state, &now)?;
    }
    println!("Wrote {}", args.config.display());
    println!("Stored choices for {} birds in {}", imp.birds.len(), imp.config.shoebill_db().display());
    for n in &imp.notes {
        println!("  - {n}");
    }
    println!("Next: shoebill check --config {}", args.config.display());
    Ok(())
}

/// Score a recording once with the worker exactly as the server would start
/// it (same Python, model folder, threads and XNNPACK setting). The reference
/// sensitivity and cutoff are fixed so results compare with BirdNET-Pi's own test.
fn selftest(args: &Args) -> Result<()> {
    let Some(wav) = args.positional.first() else {
        bail!("selftest needs a recording\n\n{USAGE}");
    };
    let cfg = Config::load(&args.config)?;
    let script = worker::install_script(&cfg.paths.data_dir)?;
    let mut cmd = worker::command(&cfg, &script);
    cmd.arg("--selftest").arg(wav);
    if let Some(expect) = &args.expect {
        cmd.arg("--expect").arg(expect);
    }
    let status = cmd.status().with_context(|| format!("cannot start {}", cfg.worker.python))?;
    if !status.success() {
        bail!("the self-test did not pass");
    }
    Ok(())
}

fn set(args: &Args) -> Result<()> {
    if args.positional.is_empty() {
        bail!("nothing to set\n\n{USAGE}");
    }
    let cfg = Config::load(&args.config)?.with_overrides(&args.positional)?;
    cfg.save(&args.config)?;
    for p in &args.positional {
        println!("set {p}");
    }
    println!("Wrote {}. Restart shoebill for it to take effect.", args.config.display());
    Ok(())
}

fn seed_demo(args: &Args) -> Result<()> {
    let Some(dir) = &args.data_dir else {
        bail!("seed-demo needs --data-dir\n\n{USAGE}");
    };
    let now = chrono::Local::now();
    let config = seed::write_demo(dir, now.date_naive(), chrono::Timelike::hour(&now), args.listen.as_deref())?;
    println!("Wrote made-up birds to {}", dir.display());
    println!("Next: shoebill run --config {}", config.display());
    Ok(())
}

/// SB-80: list the microphones shoebill knows about, removed ones included.
fn sources(args: &Args) -> Result<()> {
    let cfg = Config::load(&args.config)?;
    let db = db::Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), false, false)?;
    let all = db.sources()?;
    println!("{} microphone{} ({} may listen at once):", all.len(), if all.len() == 1 { "" } else { "s" }, cfg.detection.max_sources);
    for s in &all {
        let state = if s.removed {
            "removed".to_string()
        } else if s.enabled {
            "on".to_string()
        } else {
            "off".to_string()
        };
        let detail = if s.kind == "command" { format!(", runs a command, {} channel(s)", s.channels) } else { format!(", device '{}'", s.device) };
        println!("  {}  {}  [{}]{}", s.id, s.name, state, detail);
    }
    Ok(())
}

fn journal_mode(args: &Args) -> Result<()> {
    let cfg = Config::load(&args.config)?;
    let db = db::Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), false, false)?;
    let mode = args.positional.first().map(|s| s.as_str()).unwrap_or("show");
    let now = match mode {
        "wal" | "delete" => db.birds_journal_mode(Some(mode))?,
        "show" => db.birds_journal_mode(None)?,
        other => bail!("journal-mode takes wal, delete or show, not {other}"),
    };
    println!("{}: journal_mode={now}", cfg.paths.birds_db.display());
    Ok(())
}

async fn run(args: &Args) -> Result<()> {
    {
        use std::io::IsTerminal;
        // journald adds its own timestamps; colour only when a person is watching
        tracing_subscriber::fmt().with_target(false).without_time().with_ansi(std::io::stdout().is_terminal()).init();
    }
    let cfg = Config::load(&args.config)
        .with_context(|| format!("no usable config (try `shoebill init --config {}`)", args.config.display()))?;
    std::fs::create_dir_all(&cfg.paths.data_dir).with_context(|| format!("cannot create {}", cfg.paths.data_dir.display()))?;
    let db = db::Db::open(&cfg.paths.birds_db, &cfg.shoebill_db(), cfg.capture.enabled, cfg.storage.wal)?;
    if !db.has_detections_table() {
        bail!("{} has no detections table. In web-only mode shoebill needs an existing BirdNET-Pi database", cfg.paths.birds_db.display());
    }
    db.ensure_builtin_source(&cfg.capture)?;
    db.sync_command_sources(&cfg.command_sources)?;
    db.enforce_source_limit(cfg.detection.max_sources)?;
    let names = names::Names::load(&cfg.paths.model_dir, &cfg.site.language);
    if names.len() == 0 {
        tracing::warn!("no bird names found in {}: names will be scientific only", cfg.paths.model_dir.display());
    }
    let ffmpeg = clips::ffmpeg_available();
    if cfg.capture.enabled && cfg.clips.format != "wav" && !ffmpeg {
        tracing::warn!("clips.format is {} but ffmpeg is missing: clips will be wav", cfg.clips.format);
    }

    let app = Arc::new(App::new(cfg.clone(), args.config.clone(), db, names, ffmpeg));
    if !cfg.worker.enabled {
        // Only a folder made by `shoebill seed-demo` has this file.
        seed::load_demo_species(&app);
    }

    {
        // Read the per-bird summary once now, off to the side, so the first
        // page a browser asks for does not have to wait for it.
        let app = app.clone();
        tokio::task::spawn_blocking(move || {
            if let Err(e) = app.db.species_summaries() {
                tracing::warn!("could not summarise the saved birds: {e:#}");
            }
        });
    }

    if cfg.worker.enabled {
        let _ = app.worker.set(worker::spawn(app.clone()));
        tokio::spawn(pipeline::species_task(app.clone()));
    }
    if cfg.capture.enabled {
        tokio::spawn(capture::run(app.clone()));
        tokio::spawn(pipeline::run(app.clone()));
    }

    let mode = if cfg.capture.enabled { "listening" } else { "web-only" };
    app.log("start", "shoebill started", &format!("{mode} mode, version {}", env!("CARGO_PKG_VERSION")));
    let listener = tokio::net::TcpListener::bind(&cfg.server.listen).await.with_context(|| format!("cannot listen on {}", cfg.server.listen))?;
    tracing::info!("shoebill {} ({mode}) on http://{}", env!("CARGO_PKG_VERSION"), cfg.server.listen);
    if cfg.auth.password.is_empty() {
        tracing::warn!("no password set: anyone on this network can open the UI");
    }

    // HTTPS is an addition, never a requirement: if the certificate is missing
    // or the port is taken, say so and keep serving plain HTTP as before.
    let mut https = false;
    if !cfg.server.https_listen.is_empty() {
        tls::install_crypto();
        let secure = web::router(app.clone()).layer(axum::Extension(tls::OverTls));
        match tls::start(&cfg.server, secure).await {
            Ok(()) => {
                https = true;
                let shown = if cfg.server.public_url.is_empty() { format!("https://{}", cfg.server.https_listen) } else { cfg.server.public_url.clone() };
                tracing::info!("HTTPS on {} ({shown})", cfg.server.https_listen);
            }
            Err(e) => {
                tracing::error!("HTTPS is off: {e:#}");
                app.log("warn", "HTTPS could not start", &format!("{e:#}"));
            }
        }
    }
    app.https.store(https, std::sync::atomic::Ordering::Relaxed);
    let plain = if https && cfg.server.redirect_http {
        tracing::info!("plain HTTP on {} now redirects to HTTPS", cfg.server.listen);
        tls::redirect_router(&cfg.server)
    } else {
        web::router(app.clone())
    };
    // `with_connect_info` hands each request its peer address, which the
    // sign-in rate limit keys on.
    axum::serve(listener, plain.into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(shutdown()).await?;
    Ok(())
}

async fn shutdown() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate()).expect("signal handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    tracing::info!("stopping");
    // Children (arecord, the worker) are killed when their handles drop with the runtime.
    tokio::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        std::process::exit(0); // open event streams would otherwise hold the server up
    });
}
