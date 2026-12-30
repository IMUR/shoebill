//! shoebill.toml: the one configuration file.

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_PATH: &str = "/etc/shoebill/shoebill.toml";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub site: Site,
    pub server: Server,
    pub auth: Auth,
    pub paths: Paths,
    pub storage: Storage,
    pub capture: Capture,
    pub worker: Worker,
    pub location: Location,
    pub detection: Detection,
    pub clips: Clips,
    pub live: Live,
    pub notifications: Notifications,
    pub legacy: Legacy,
    /// Extra test microphones that run a command instead of opening a device.
    /// Declared here, they are stored in shoebill.db like any other source.
    pub command_sources: Vec<CommandSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Site {
    pub name: String,
    /// Language of common names; a labels_<language>.json must exist in the model folder.
    pub language: String,
}
impl Default for Site {
    fn default() -> Self {
        Site { name: "shoebill".into(), language: "en".into() }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Server {
    /// Plain HTTP address.
    pub listen: String,
    /// HTTPS address, for example "0.0.0.0:443". Empty means no HTTPS.
    pub https_listen: String,
    /// Certificate chain and private key, as PEM files. Renewed files are
    /// picked up within about a minute, without a restart.
    pub tls_cert: String,
    pub tls_key: String,
    /// The address people should use, for example "https://birds.shoes".
    /// Plain-HTTP requests are sent there when HTTPS is on.
    pub public_url: String,
    /// With HTTPS on, answer plain HTTP with a redirect instead of the UI.
    pub redirect_http: bool,
    /// True when another program (Caddy) terminates HTTPS in front of shoebill
    /// and forwards plain HTTP. Then the session cookie is marked Secure even
    /// though this listener is plain, and it must be the only way in.
    pub trusted_proxy: bool,
}
impl Default for Server {
    fn default() -> Self {
        Server {
            listen: "0.0.0.0:8090".into(),
            https_listen: String::new(),
            tls_cert: String::new(),
            tls_key: String::new(),
            public_url: String::new(),
            redirect_http: true,
            trusted_proxy: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Auth {
    pub user: String,
    /// Empty means no login. Stored in plain text: keep the file mode at 0600.
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Paths {
    /// shoebill's own state (shoebill.db, the worker script).
    pub data_dir: PathBuf,
    /// The detections database, in BirdNET-Pi's format.
    pub birds_db: PathBuf,
    /// Clips live under <clips_dir>/By_Date/<date>/<Common_Name>/.
    pub clips_dir: PathBuf,
    /// Folder holding the BirdNET .tflite files and l18n/.
    pub model_dir: PathBuf,
}
impl Default for Paths {
    fn default() -> Self {
        Paths {
            data_dir: "/var/lib/shoebill".into(),
            birds_db: "/var/lib/shoebill/birds.db".into(),
            clips_dir: "/var/lib/shoebill/clips".into(),
            model_dir: "/var/lib/shoebill/model".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Storage {
    /// Keep birds.db in write-ahead mode while shoebill is the one writing it,
    /// so reading never blocks on a write. Set false if another program that
    /// cannot write next to the file (BirdNET-Pi's PHP pages) must keep reading it.
    pub wal: bool,
}
impl Default for Storage {
    fn default() -> Self {
        Storage { wal: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Capture {
    /// false = web-only mode: serve the UI over an existing database and
    /// leave the microphone to someone else (BirdNET-Pi, for instance).
    pub enabled: bool,
    pub device: String,
    /// Channels the device delivers. They are averaged down to one.
    pub channels: u16,
    /// Optional replacement for arecord. Run with `sh -c`; it must write
    /// signed 16-bit little-endian PCM at 48 kHz, `channels` channels, to stdout.
    pub command: String,
}
impl Default for Capture {
    fn default() -> Self {
        Capture { enabled: true, device: "default".into(), channels: 2, command: String::new() }
    }
}

/// One `[[command_sources]]` entry: a named microphone fed by a command.
/// For testing more than one microphone without extra hardware (SB-5).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct CommandSource {
    pub name: String,
    /// Run with `sh -c`; it must write signed 16-bit little-endian PCM at
    /// 48 kHz, `channels` channels, to stdout, and keep writing.
    pub command: String,
    pub channels: u16,
}
impl Default for CommandSource {
    fn default() -> Self {
        CommandSource { name: String::new(), command: String::new(), channels: 2 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Worker {
    pub enabled: bool,
    /// A Python that can import numpy and a TFLite runtime.
    pub python: String,
    /// 0 lets the runtime choose.
    pub threads: u32,
    /// The runtime's default accelerator. Turning it off scores more slowly
    /// but used roughly half the memory when measured on a desktop.
    pub xnnpack: bool,
}
impl Default for Worker {
    fn default() -> Self {
        Worker { enabled: true, python: "python3".into(), threads: 0, xnnpack: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Location {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    /// Minimum occurrence score for a bird to count as "expected here".
    pub threshold: f32,
    /// 1 or 2: which BirdNET location model to use.
    pub meta_model_version: u8,
    /// "iso" passes the calendar week like BirdNET-Pi does. "birdnet48" maps
    /// the date onto BirdNET's own 48-week year (four weeks per month).
    pub week_scale: String,
}
impl Default for Location {
    fn default() -> Self {
        Location {
            name: String::new(),
            latitude: 0.0,
            longitude: 0.0,
            threshold: 0.03,
            meta_model_version: 1,
            week_scale: "iso".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Detection {
    pub confidence: f32,
    pub sensitivity: f32,
    pub overlap: f32,
    /// Audio is scored in chunks of this many seconds (a multiple of 3).
    pub chunk_seconds: u32,
    pub privacy_threshold: f32,
    /// How many microphones may listen at once (SB-6).
    pub max_sources: u8,
}
impl Default for Detection {
    fn default() -> Self {
        Detection { confidence: 0.7, sensitivity: 1.25, overlap: 0.0, chunk_seconds: 15, privacy_threshold: 0.0, max_sources: 2 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Clips {
    /// "wav" is written directly. "mp3" and "ogg" go through ffmpeg.
    pub format: String,
    pub length_seconds: u32,
}
impl Default for Clips {
    fn default() -> Self {
        Clips { format: "wav".into(), length_seconds: 6 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Live {
    pub enabled: bool,
}
impl Default for Live {
    fn default() -> Self {
        Live { enabled: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Notifications {
    pub enabled: bool,
    /// An ntfy topic URL or any webhook that accepts a plain-text POST.
    pub url: String,
    pub favorites_only: bool,
    pub min_seconds_between: u32,
}
impl Default for Notifications {
    fn default() -> Self {
        Notifications { enabled: false, url: String::new(), favorites_only: true, min_seconds_between: 300 }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Legacy {
    /// When set, ignored and added birds are also written to BirdNET-Pi's
    /// exclude/whitelist files in this folder, so its own analysis follows
    /// the choices made in the new UI. Only useful in web-only mode.
    pub birdnet_dir: String,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("cannot read {}", path.display()))?;
        let cfg: Config = toml::from_str(&text)
            .with_context(|| format!("cannot parse {}", path.display()))?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn to_toml(&self) -> Result<String> {
        let body = toml::to_string_pretty(self)?;
        Ok(format!("# shoebill configuration. The web UI rewrites this file when you save settings.\n\n{body}"))
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let text = self.to_toml()?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).ok();
        }
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text).with_context(|| format!("cannot write {}", tmp.display()))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).ok();
        }
        std::fs::rename(&tmp, path).with_context(|| format!("cannot replace {}", path.display()))?;
        Ok(())
    }

    pub fn validate(&self) -> Result<()> {
        let d = &self.detection;
        if !(0.01..=0.99).contains(&d.confidence) {
            bail!("detection.confidence must be between 0.01 and 0.99");
        }
        if !(0.5..=1.5).contains(&d.sensitivity) {
            bail!("detection.sensitivity must be between 0.5 and 1.5");
        }
        if !(0.0..=2.9).contains(&d.overlap) {
            bail!("detection.overlap must be between 0 and 2.9 seconds");
        }
        if d.chunk_seconds < 3 || d.chunk_seconds > 30 || d.chunk_seconds % 3 != 0 {
            bail!("detection.chunk_seconds must be a multiple of 3 between 3 and 30");
        }
        if !(-90.0..=90.0).contains(&self.location.latitude) || !(-180.0..=180.0).contains(&self.location.longitude) {
            bail!("location latitude/longitude out of range");
        }
        if !(0.0..=1.0).contains(&self.location.threshold) {
            bail!("location.threshold must be between 0 and 1");
        }
        if !matches!(self.location.meta_model_version, 1 | 2) {
            bail!("location.meta_model_version must be 1 or 2");
        }
        if !matches!(self.location.week_scale.as_str(), "iso" | "birdnet48") {
            bail!("location.week_scale must be \"iso\" or \"birdnet48\"");
        }
        if !matches!(self.clips.format.as_str(), "wav" | "mp3" | "ogg") {
            bail!("clips.format must be wav, mp3 or ogg");
        }
        if self.clips.length_seconds < 3 || self.clips.length_seconds > 15 {
            bail!("clips.length_seconds must be between 3 and 15");
        }
        if self.capture.channels == 0 || self.capture.channels > 8 {
            bail!("capture.channels must be between 1 and 8");
        }
        if self.detection.max_sources == 0 || self.detection.max_sources > 8 {
            bail!("detection.max_sources must be between 1 and 8");
        }
        let mut names: Vec<&str> = Vec::new();
        for s in &self.command_sources {
            if s.name.trim().is_empty() {
                bail!("every [[command_sources]] entry needs a name");
            }
            if s.command.trim().is_empty() {
                bail!("command source '{}' needs a command", s.name.trim());
            }
            if s.channels == 0 || s.channels > 8 {
                bail!("command source '{}' needs channels between 1 and 8", s.name.trim());
            }
            let name = s.name.trim();
            if names.contains(&name) {
                bail!("two [[command_sources]] entries are named {name}");
            }
            names.push(name);
        }
        if !self.server.https_listen.is_empty() {
            if self.server.https_listen.parse::<std::net::SocketAddr>().is_err() {
                bail!("server.https_listen must look like 0.0.0.0:443");
            }
            if self.server.tls_cert.is_empty() || self.server.tls_key.is_empty() {
                bail!("server.https_listen needs server.tls_cert and server.tls_key");
            }
        }
        if !self.server.public_url.is_empty() && !self.server.public_url.starts_with("https://") && !self.server.public_url.starts_with("http://") {
            bail!("server.public_url must start with https:// or http://");
        }
        if self.notifications.enabled && !self.notifications.url.is_empty() {
            let u = &self.notifications.url;
            if !(u.starts_with("http://") || u.starts_with("https://")) {
                bail!("notifications.url must start with http:// or https://");
            }
        }
        Ok(())
    }

    /// Apply `section.key=value` pairs, as typed on the command line.
    /// Values are read as TOML (true, 15, 0.7, "text"); bare words are taken as text.
    pub fn with_overrides(&self, pairs: &[String]) -> Result<Config> {
        let mut root: toml::Table = toml::from_str(&toml::to_string(self)?)?;
        for pair in pairs {
            let (key, raw) = pair.split_once('=').with_context(|| format!("expected section.key=value, got {pair}"))?;
            let (section, field) = key.trim().split_once('.').with_context(|| format!("expected section.key, got {key}"))?;
            let table = root.get_mut(section).and_then(|v| v.as_table_mut()).with_context(|| format!("no section [{section}]"))?;
            if !table.contains_key(field) {
                bail!("no setting {section}.{field}");
            }
            let text = toml::Value::String(raw.to_string());
            let typed = toml::from_str::<toml::Table>(&format!("v = {raw}")).ok().and_then(|mut t| t.remove("v")).unwrap_or_else(|| text.clone());
            // Prefer the TOML reading (true, 15, 0.7); if the setting is text, keep it as typed.
            table.insert(field.to_string(), typed);
            if root.clone().try_into::<Config>().is_err() {
                root[section].as_table_mut().expect("section").insert(field.to_string(), text);
            }
        }
        let cfg: Config = root.try_into().context("that value has the wrong type for its setting")?;
        cfg.validate()?;
        Ok(cfg)
    }

    pub fn shoebill_db(&self) -> PathBuf {
        self.paths.data_dir.join("shoebill.db")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_round_trips() {
        let c = Config::default();
        let text = c.to_toml().unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(c, back);
        back.validate().unwrap();
    }

    #[test]
    fn partial_file_gets_defaults() {
        let c: Config = toml::from_str("[detection]\nconfidence = 0.8\n").unwrap();
        assert_eq!(c.detection.confidence, 0.8);
        assert_eq!(c.detection.chunk_seconds, 15);
        assert_eq!(c.server.listen, "0.0.0.0:8090");
    }

    #[test]
    fn overrides() {
        let c = Config::default();
        let n = c
            .with_overrides(&["capture.enabled=false".into(), "server.listen=0.0.0.0:80".into(), "detection.confidence=0.8".into(), "paths.data_dir=/tmp/x".into()])
            .unwrap();
        assert!(!n.capture.enabled);
        assert_eq!(n.server.listen, "0.0.0.0:80");
        assert_eq!(n.detection.confidence, 0.8);
        assert_eq!(n.paths.data_dir, PathBuf::from("/tmp/x"));
        assert_eq!(c.with_overrides(&["auth.password=12345".into()]).unwrap().auth.password, "12345");
        let t = c
            .with_overrides(&["server.https_listen=0.0.0.0:443".into(), "server.tls_cert=/etc/shoebill/tls/cert.pem".into(), "server.tls_key=/etc/shoebill/tls/key.pem".into(), "server.public_url=https://birds.shoes".into()])
            .unwrap();
        assert_eq!(t.server.public_url, "https://birds.shoes");
        assert!(c.with_overrides(&["server.https_listen=0.0.0.0:443".into()]).is_err());
        assert!(c.with_overrides(&["capture.nope=1".into()]).is_err());
        assert!(c.with_overrides(&["detection.chunk_seconds=10".into()]).is_err());
        assert!(c.with_overrides(&["capture.enabled=maybe".into()]).is_err());
    }

    #[test]
    fn rejects_bad_chunk() {
        let mut c = Config::default();
        c.detection.chunk_seconds = 10;
        assert!(c.validate().is_err());
    }

    #[test]
    fn command_sources_round_trip_and_validate() {
        let text = "\
[[command_sources]]\nname = 'Test tone'\ncommand = 'play tone'\nchannels = 1\n\
[[command_sources]]\nname = 'Second'\ncommand = 'play another'\nchannels = 2\n";
        let c: Config = toml::from_str(text).unwrap();
        assert_eq!(c.command_sources.len(), 2);
        assert_eq!((c.command_sources[0].name.as_str(), c.command_sources[0].channels), ("Test tone", 1));
        assert_eq!(c.detection.max_sources, 2, "max_sources defaults to two");
        c.validate().unwrap();
        let back: Config = toml::from_str(&c.to_toml().unwrap()).unwrap();
        assert_eq!(c, back);

        let mut c = Config::default();
        c.detection.max_sources = 0;
        assert!(c.validate().is_err());
        c.detection.max_sources = 2;
        c.command_sources.push(CommandSource { name: "  ".into(), ..Default::default() });
        assert!(c.validate().is_err(), "a command source needs a name");
        c.command_sources[0].name = "X".into();
        assert!(c.validate().is_err(), "a command source needs a command");
        c.command_sources[0].command = "yes".into();
        c.command_sources.push(CommandSource { name: "X".into(), command: "yes".into(), channels: 1 });
        assert!(c.validate().is_err(), "names must be unique");
    }
}
