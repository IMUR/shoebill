//! Bird pictures are optional. A cold request queues one lookup and returns
//! immediately; the `photo` event tells open pages when the local copy is ready.
//! No network operation runs in capture, inference, or a blocking task.

use crate::app::App;
use anyhow::{ensure, Context, Result};
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::{fs, process::Command, sync::Semaphore, time::timeout};

const USER_AGENT: &str = concat!("Shoebill/", env!("CARGO_PKG_VERSION"), " (https://github.com/IMUR/shoebill)");
const MAX_IMAGE: usize = 1_048_576;
const BACKOFF: Duration = Duration::from_secs(15 * 60);

pub struct Cache {
    root: PathBuf,
    // One network transfer at a time on the Zero. Reserve a slot before
    // spawning so even a large collection cannot create an unbounded queue.
    slots: Arc<Semaphore>,
    download: tokio::sync::Mutex<()>,
    requested: Mutex<HashMap<String, Instant>>,
}

impl Cache {
    pub fn new(root: PathBuf) -> Self {
        Self { root, slots: Arc::new(Semaphore::new(32)), download: tokio::sync::Mutex::new(()), requested: Mutex::new(HashMap::new()) }
    }

    fn path(&self, sci: &str) -> PathBuf {
        self.root.join(URL_SAFE_NO_PAD.encode(sci))
    }

    async fn save(&self, sci: &str, credit: Value, bytes: &[u8]) -> Result<()> {
        fs::create_dir_all(&self.root).await?;
        let path = self.path(sci);
        // Publish the complete image only after its credit is on disk. A
        // power loss during either write leaves a miss, not a partial image.
        fs::write(path.with_extension("json"), serde_json::to_vec(&credit)?).await?;
        fs::write(path.with_extension("part"), bytes).await?;
        fs::rename(path.with_extension("part"), path).await?;
        Ok(())
    }
}

/// `credit=1` and `credit=true` both mean yes; anything else is a bad request.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
    match String::deserialize(d)?.as_str() {
        "1" | "true" => Ok(true),
        "0" | "false" => Ok(false),
        _ => Err(serde::de::Error::custom("credit must be 1 or 0")),
    }
}

#[derive(Deserialize)]
pub struct PhotoQuery {
    sci: String,
    #[serde(default, deserialize_with = "flag")]
    credit: bool,
}

pub async fn photo(State(app): State<Arc<App>>, Query(q): Query<PhotoQuery>) -> Response {
    let sci = q.sci;
    // Only known species can trigger a lookup. Never accept a user-provided URL.
    if sci.len() > 100 || !app.names.knows(&sci) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = app.photos.path(&sci);
    let cached = if q.credit { path.with_extension("json") } else { path };
    if let Ok(bytes) = fs::read(&cached).await {
        let mime = if q.credit { Some("application/json") } else { image_type(&bytes) };
        if let Some(mime) = mime {
            return ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=86400"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], bytes).into_response();
        }
    }
    let status = if q.credit { StatusCode::NO_CONTENT } else { enqueue(app, sci) };
    (status, [(header::CACHE_CONTROL, "no-store")]).into_response()
}

fn enqueue(app: Arc<App>, sci: String) -> StatusCode {
    let Ok(slot) = app.photos.slots.clone().try_acquire_owned() else { return StatusCode::NO_CONTENT };
    {
        let mut requested = app.photos.requested.lock().unwrap();
        requested.retain(|_, at| at.elapsed() < BACKOFF);
        if requested.contains_key(&sci) {
            return StatusCode::NO_CONTENT;
        }
        requested.insert(sci.clone(), Instant::now());
    }
    tokio::spawn(async move {
        let _slot = slot;
        let cache = &app.photos;
        let _guard = cache.download.lock().await;
        let result = timeout(Duration::from_secs(6), async {
            let (credit, bytes) = fetch(&sci).await?;
            cache.save(&sci, credit, &bytes).await
        }).await;
        match result {
            Ok(Ok(())) => {
                cache.requested.lock().unwrap().remove(&sci);
                app.publish("photo", &json!({"sci": sci}));
            }
            Ok(Err(e)) => tracing::warn!("no photo for {sci}: {e}"),
            Err(_) => tracing::warn!("photo lookup timed out for {sci}"),
        }
    });
    StatusCode::ACCEPTED
}

// Use the existing curl installation with certificate verification, no redirects
// or globbing, and hard limits on both time and bytes (including chunked data).
async fn download(url: &str, limit: usize) -> Result<Vec<u8>> {
    ensure!(
        ["https://en.wikipedia.org/", "https://commons.wikimedia.org/", "https://thumb.wikimedia.org/", "https://upload.wikimedia.org/"]
            .iter()
            .any(|p| url.starts_with(p)),
        "refusing to fetch {url}"
    );
    let out = Command::new("curl")
        .args(["-q", "-gfsS", "--proto", "=https", "--connect-timeout", "2", "--max-time", "3", "--user-agent", USER_AGENT, "--max-filesize"])
        .arg(limit.to_string()).arg("--").arg(url)
        .kill_on_drop(true).output().await?;
    ensure!(out.status.success() && out.stdout.len() <= limit, "download failed: {}", out.status);
    Ok(out.stdout)
}

async fn query(url: String) -> Result<Value> {
    let mut result: Value = serde_json::from_slice(&download(&url, 128 * 1024).await?)?;
    Ok(result.pointer_mut("/query/pages/0").context("no matching page")?.take())
}

fn image_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) && bytes.ends_with(&[0xff, 0xd9]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") && bytes.ends_with(b"IEND\xaeB`\x82") {
        Some("image/png")
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        Some("image/webp")
    } else {
        None
    }
}

// Commons supplies the credit as HTML. Store only text; never send HTML or
// external image markup to the view.
fn plain(value: &str) -> String {
    let mut tag = false;
    let mut text = String::new();
    for c in value.chars() {
        match c {
            '<' => tag = true,
            '>' => { tag = false; text.push(' '); }
            _ if !tag => text.push(c),
            _ => (),
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
        .replace("&quot;", "\"").replace("&#39;", "'").replace("&amp;", "&")
}

fn details(info: &Value) -> Result<(&str, Value)> {
    let url = info["thumburl"].as_str().context("no thumbnail")?.split('?').next().unwrap_or_default();
    ensure!(url.starts_with("https://thumb.wikimedia.org/wikipedia/commons/") || url.starts_with("https://upload.wikimedia.org/wikipedia/commons/"), "not a Commons image");
    let source = info["descriptionurl"].as_str().context("no source")?;
    ensure!(source.starts_with("https://commons.wikimedia.org/wiki/File:"), "not a Commons file page");
    let meta = &info["extmetadata"];
    let field = |name: &str| meta[name]["value"].as_str().unwrap_or_default();
    let license = plain(field("LicenseShortName"));
    ensure!(!license.is_empty(), "no license");
    // Some Commons files carry no author field at all. The licence is what makes
    // a photo usable, and the file page is the attribution; so a missing author
    // is shown as "Wikimedia Commons" rather than hiding the picture.
    let author = ["Attribution", "Artist", "Credit"].iter().map(|name| plain(field(name))).find(|s| !s.is_empty()).unwrap_or_else(|| "Wikimedia Commons".to_string());
    let link = field("LicenseUrl").replacen("http://", "https://", 1);
    let license_url = if link.starts_with("https://creativecommons.org/") { &link } else { source };
    Ok((url, json!({"author":author, "source":source, "license":license, "license_url":license_url})))
}

async fn fetch(sci: &str) -> Result<(Value, Vec<u8>)> {
    let title = crate::web::encode_segment(sci);
    let page = query(format!("https://en.wikipedia.org/w/api.php?action=query&format=json&formatversion=2&redirects=1&prop=pageimages&piprop=name&pilicense=free&titles={title}")).await?;
    let file = crate::web::encode_segment(page["pageimage"].as_str().context("no free page image")?);
    let commons = query(format!("https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2&prop=imageinfo&iiprop=url%7Cextmetadata&iiurlwidth=800&iiextmetadatafilter=Artist%7CLicenseShortName%7CLicenseUrl%7CCredit%7CAttribution&titles=File:{file}")).await?;
    let (url, credit) = details(&commons["imageinfo"][0])?;
    let bytes = download(url, MAX_IMAGE).await?;
    ensure!(image_type(&bytes).is_some(), "not a supported image");
    Ok((credit, bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credits_are_plain_text_with_a_safe_license_link() {
        let info = serde_json::json!({
            "thumburl": "https://thumb.wikimedia.org/wikipedia/commons/thumb/a/ab/X.jpg/960px-X.jpg?utm_source=commons.wikimedia.org",
            "descriptionurl": "https://commons.wikimedia.org/wiki/File:X.jpg",
            "extmetadata": {
                "Artist": {"value": "<a href=\"//commons.wikimedia.org/wiki/User:J\" title=\"J\">JJ Harrison</a> (<a rel=\"nofollow\" href=\"https://www.jjharrison.com.au/\">https://www.jjharrison.com.au/</a>)"},
                "LicenseShortName": {"value": "CC BY-SA 3.0"},
                "LicenseUrl": {"value": "https://creativecommons.org/licenses/by-sa/3.0"}
            }
        });
        let (url, credit) = details(&info).unwrap();
        assert_eq!(url, "https://thumb.wikimedia.org/wikipedia/commons/thumb/a/ab/X.jpg/960px-X.jpg");
        assert_eq!(credit["author"], "JJ Harrison ( https://www.jjharrison.com.au/ )");
        assert_eq!(credit["license"], "CC BY-SA 3.0");
        assert_eq!(credit["license_url"], "https://creativecommons.org/licenses/by-sa/3.0");
        assert_eq!(credit["source"], "https://commons.wikimedia.org/wiki/File:X.jpg");
    }

    #[test]
    fn a_picture_without_a_credit_or_off_commons_is_refused() {
        let base = serde_json::json!({
            "thumburl": "https://upload.wikimedia.org/wikipedia/commons/a/ab/X.jpg",
            "descriptionurl": "https://commons.wikimedia.org/wiki/File:X.jpg",
            "extmetadata": { "LicenseShortName": {"value": "CC BY-SA 3.0"}, "LicenseUrl": {"value": "http://creativecommons.org/licenses/by-sa/3.0/"} }
        });
        // No author field: still usable, credited to Commons itself.
        let (_, credit) = details(&base).unwrap();
        assert_eq!(credit["author"], "Wikimedia Commons");
        assert_eq!(credit["license_url"], "https://creativecommons.org/licenses/by-sa/3.0/");
        let mut off = base.clone();
        off["thumburl"] = serde_json::json!("https://example.com/x.jpg");
        assert!(details(&off).is_err());
        let mut not_commons = base.clone();
        not_commons["descriptionurl"] = serde_json::json!("https://en.wikipedia.org/wiki/File:X.jpg");
        assert!(details(&not_commons).is_err());
        // No licence at all is the one thing that must refuse a photo.
        let mut unlicensed = base;
        unlicensed["extmetadata"] = serde_json::json!({});
        assert!(details(&unlicensed).is_err());
    }

    #[test]
    fn only_whole_images_are_served() {
        assert_eq!(image_type(b"\xff\xd8\xff\xe0abc\xff\xd9"), Some("image/jpeg"));
        assert_eq!(image_type(b"\xff\xd8\xff\xe0abc"), None);
        assert_eq!(image_type(b"\x89PNG\r\n\x1a\nabcdIEND\xaeB`\x82"), Some("image/png"));
        assert_eq!(image_type(b"RIFF\0\0\0\0WEBPVP8 "), Some("image/webp"));
        assert_eq!(image_type(b"<html>"), None);
        assert_eq!(image_type(b"GIF89a"), None);
    }
}
