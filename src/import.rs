//! One-time import of an existing BirdNET-Pi setup: birdnet.conf and the
//! three species list files.

use crate::config::Config;
use crate::db::BirdState;
use anyhow::{Context, Result};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

pub struct Imported {
    pub config: Config,
    pub birds: BTreeMap<String, BirdState>,
    pub notes: Vec<String>,
}

pub fn parse_conf(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let v = v.trim();
            let v = v.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(v);
            let v = v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')).unwrap_or(v);
            out.insert(k.trim().to_string(), v.to_string());
        }
    }
    out
}

fn read_list(path: &Path) -> Vec<String> {
    std::fs::read_to_string(path)
        .map(|t| t.lines().map(|l| l.trim().split('_').next().unwrap_or("").to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

pub fn from_birdnet(conf_path: &Path, birdnet_dir: Option<&Path>) -> Result<Imported> {
    let text = std::fs::read_to_string(conf_path).with_context(|| format!("cannot read {}", conf_path.display()))?;
    let kv = parse_conf(&text);
    let mut cfg = Config::default();
    let mut notes = Vec::new();
    let get = |k: &str| kv.get(k).map(|s| s.as_str()).filter(|s| !s.is_empty());
    let num = |k: &str| get(k).and_then(|s| s.parse::<f64>().ok());

    if let Some(v) = get("SITE_NAME") {
        cfg.site.name = v.into();
    }
    if let Some(v) = get("DATABASE_LANG") {
        cfg.site.language = v.into();
    }
    if let Some(v) = num("LATITUDE") {
        cfg.location.latitude = v;
    }
    if let Some(v) = num("LONGITUDE") {
        cfg.location.longitude = v;
    }
    if let Some(v) = num("SF_THRESH") {
        cfg.location.threshold = v as f32;
    }
    if let Some(v) = num("DATA_MODEL_VERSION") {
        cfg.location.meta_model_version = v as u8;
    }
    if let Some(v) = num("CONFIDENCE") {
        cfg.detection.confidence = v as f32;
    }
    if let Some(v) = num("SENSITIVITY") {
        cfg.detection.sensitivity = v as f32;
    }
    if let Some(v) = num("OVERLAP") {
        cfg.detection.overlap = v as f32;
    }
    if let Some(v) = num("PRIVACY_THRESHOLD") {
        cfg.detection.privacy_threshold = v as f32;
    }
    if let Some(v) = num("RECORDING_LENGTH") {
        let secs = (v as u32).clamp(3, 30);
        cfg.detection.chunk_seconds = (secs / 3).max(1) * 3;
        if cfg.detection.chunk_seconds != v as u32 {
            notes.push(format!("RECORDING_LENGTH={v} is not a multiple of 3 between 3 and 30; using {}", cfg.detection.chunk_seconds));
        }
    }
    if let Some(v) = num("EXTRACTION_LENGTH") {
        cfg.clips.length_seconds = (v as u32).clamp(3, 15);
    }
    if let Some(v) = get("AUDIOFMT") {
        if matches!(v, "wav" | "mp3" | "ogg") {
            cfg.clips.format = v.into();
        } else {
            notes.push(format!("AUDIOFMT={v} is not supported; clips will be wav"));
        }
    }
    if let Some(v) = get("REC_CARD") {
        cfg.capture.device = v.into();
    }
    if let Some(v) = num("CHANNELS") {
        cfg.capture.channels = v as u16;
    }
    if let Some(v) = get("EXTRACTED") {
        cfg.paths.clips_dir = v.into();
    }
    let user = get("BIRDNET_USER").unwrap_or("birdnet").to_string();
    cfg.auth.user = user.clone();
    match get("CADDY_PWD") {
        Some("REDACTED") | None => notes.push("No web password imported: set auth.password in shoebill.toml if you want a login".into()),
        Some(p) => cfg.auth.password = p.into(),
    }
    if let Some(m) = get("MODEL") {
        if m != "BirdNET_GLOBAL_6K_V2.4_Model_FP16" {
            notes.push(format!("MODEL={m} is not supported; shoebill uses BirdNET_GLOBAL_6K_V2.4_Model_FP16"));
        }
    }

    let dir = birdnet_dir.map(|p| p.to_path_buf()).unwrap_or_else(|| format!("/home/{user}/BirdNET-Pi").into());
    cfg.paths.model_dir = dir.join("model");
    cfg.paths.birds_db = dir.join("scripts/birds.db");
    cfg.worker.python = dir.join("birdnet/bin/python3").display().to_string();

    let mut birds: BTreeMap<String, BirdState> = BTreeMap::new();
    let excluded = read_list(&dir.join("exclude_species_list.txt"));
    let whitelisted = read_list(&dir.join("whitelist_species_list.txt"));
    let included = read_list(&dir.join("include_species_list.txt"));
    for s in &whitelisted {
        birds.entry(s.clone()).or_default().added = true;
    }
    for s in &excluded {
        birds.entry(s.clone()).or_default().ignored = true;
    }
    for s in &included {
        let b = birds.entry(s.clone()).or_default();
        if !b.ignored {
            b.starred = true;
        }
    }
    notes.push(format!("Species lists: {} excluded -> ignored, {} whitelisted -> added, {} included -> favorites", excluded.len(), whitelisted.len(), included.len()));
    if !included.is_empty() {
        notes.push("The include list meant \"only these birds\". shoebill has no such mode: those birds are starred and everything local is still kept".into());
    }

    for (key, what) in [
        ("RTSP_STREAM", "network audio streams"),
        ("BIRDWEATHER_ID", "BirdWeather uploads"),
        ("HEARTBEAT_URL", "heartbeat pings"),
        ("FLICKR_API_KEY", "Flickr bird photos"),
    ] {
        if let Some(v) = get(key) {
            if v != "REDACTED" {
                notes.push(format!("{key} is set, but shoebill does not do {what} yet"));
            } else if key == "BIRDWEATHER_ID" {
                notes.push("BIRDWEATHER_ID is redacted here; shoebill does not do BirdWeather uploads yet".into());
            }
        }
    }
    let apprise = ["APPRISE_NOTIFY_EACH_DETECTION", "APPRISE_NOTIFY_NEW_SPECIES", "APPRISE_NOTIFY_NEW_SPECIES_EACH_DAY"]
        .iter()
        .any(|k| get(k) == Some("1"));
    if apprise {
        notes.push("Apprise notifications were on. shoebill notifies through one ntfy or webhook URL instead: set it in Settings".into());
    }

    cfg.validate().context("the imported settings do not pass shoebill's checks")?;
    Ok(Imported { config: cfg, birds, notes })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shell_style() {
        let kv = parse_conf("# c\nSITE_NAME=\"shoebill\"\nLATITUDE=34.0349\nEMPTY=\nX='y'\n");
        assert_eq!(kv["SITE_NAME"], "shoebill");
        assert_eq!(kv["LATITUDE"], "34.0349");
        assert_eq!(kv["EMPTY"], "");
        assert_eq!(kv["X"], "y");
    }

    #[test]
    fn imports_a_setup() {
        let d = std::env::temp_dir().join(format!("shoebill-import-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(
            d.join("birdnet.conf"),
            "SITE_NAME=\"shoebill\"\nLATITUDE=34.0349\nLONGITUDE=-118.503\nSF_THRESH=0.03\nCONFIDENCE=0.7\nSENSITIVITY=1.25\nREC_CARD=whisplaysound\nCHANNELS=2\nRECORDING_LENGTH=15\nEXTRACTION_LENGTH=\nAUDIOFMT=mp3\nCADDY_PWD=REDACTED\nBIRDNET_USER=birdnet\nEXTRACTED=/home/birdnet/BirdSongs/Extracted\n",
        )
        .unwrap();
        std::fs::write(d.join("exclude_species_list.txt"), "Zenaida macroura_Mourning Dove\n").unwrap();
        std::fs::write(d.join("whitelist_species_list.txt"), "Gymnorhina tibicen_Australian Magpie\n\n").unwrap();
        let imp = from_birdnet(&d.join("birdnet.conf"), Some(&d)).unwrap();
        assert_eq!(imp.config.capture.device, "whisplaysound");
        assert_eq!(imp.config.clips.format, "mp3");
        assert_eq!(imp.config.clips.length_seconds, 6);
        assert_eq!(imp.config.auth.password, "");
        assert!(imp.birds["Zenaida macroura"].ignored);
        assert!(imp.birds["Gymnorhina tibicen"].added);
        assert_eq!(imp.config.paths.model_dir, d.join("model"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
