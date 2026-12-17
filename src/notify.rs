//! Notifications: one plain-text POST per detection worth telling you about.
//! Works with an ntfy topic URL or any webhook. Sent through curl so the
//! binary carries no TLS stack of its own.

use crate::app::App;
use std::collections::HashMap;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Notifier {
    last: Mutex<HashMap<String, Instant>>,
}

impl Notifier {
    pub fn new() -> Notifier {
        Notifier { last: Mutex::new(HashMap::new()) }
    }

    pub fn detection(&self, app: &Arc<App>, sci: &str, com: &str, confidence: f32, time: &str, starred: bool) {
        let cfg = app.cfg();
        let n = &cfg.notifications;
        if !n.enabled || n.url.is_empty() || (n.favorites_only && !starred) {
            return;
        }
        {
            let mut last = self.last.lock().unwrap();
            if let Some(t) = last.get(sci) {
                if t.elapsed() < Duration::from_secs(n.min_seconds_between as u64) {
                    return;
                }
            }
            last.insert(sci.to_string(), Instant::now());
        }
        let title = format!("{}: {}", cfg.site.name, com);
        let body = format!("{} heard at {} ({}% sure)", com, time, (confidence * 100.0).round() as i32);
        let url = n.url.clone();
        tokio::spawn(async move {
            let result = tokio::process::Command::new("curl")
                .args(["-fsS", "-m", "15", "-H"])
                .arg(format!("Title: {title}"))
                .args(["-H", "Tags: bird", "--data-binary"])
                .arg(body)
                .arg(url)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
                .await;
            match result {
                Ok(out) if out.status.success() => {}
                Ok(out) => tracing::warn!("notification failed: {}", String::from_utf8_lossy(&out.stderr).trim()),
                Err(e) => tracing::warn!("notification failed: cannot run curl: {e}"),
            }
        });
    }
}
