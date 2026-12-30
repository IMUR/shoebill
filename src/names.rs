//! Scientific name -> common name, loaded from the model folder.

use std::collections::HashMap;
use std::path::Path;

pub struct Names {
    map: HashMap<String, String>,
    /// (scientific, common, lowercase scientific, lowercase common), sorted by common name.
    pub all: Vec<(String, String, String, String)>,
}

impl Names {
    pub fn load(model_dir: &Path, language: &str) -> Names {
        let mut map: HashMap<String, String> = HashMap::new();
        let json = model_dir.join("l18n").join(format!("labels_{language}.json"));
        if let Ok(text) = std::fs::read_to_string(&json) {
            if let Ok(m) = serde_json::from_str::<HashMap<String, String>>(&text) {
                map = m;
            }
        }
        if map.is_empty() {
            // Fall back to the English names inside the label file: "Scientific_Common".
            let labels = model_dir.join("BirdNET_GLOBAL_6K_V2.4_Model_FP16_Labels.txt");
            if let Ok(text) = std::fs::read_to_string(labels) {
                for line in text.lines() {
                    if let Some((sci, com)) = line.trim().split_once('_') {
                        map.insert(sci.to_string(), com.to_string());
                    }
                }
            }
        }
        let mut all: Vec<_> = map
            .iter()
            .map(|(s, c)| (s.clone(), c.clone(), s.to_lowercase(), c.to_lowercase()))
            .collect();
        all.sort_by(|a, b| a.3.cmp(&b.3));
        Names { map, all }
    }

    pub fn common(&self, sci: &str) -> String {
        self.map.get(sci).cloned().unwrap_or_else(|| sci.to_string())
    }

    pub fn knows(&self, sci: &str) -> bool {
        self.map.contains_key(sci)
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}

/// BirdNET-Pi's "safe" common name, used in clip folders and file names.
pub fn safe(common: &str) -> String {
    common.replace('\'', "").replace(' ', "_")
}

/// A clip file name in BirdNET-Pi's pattern, made unique by counting up, so
/// two rows in the same second never collide (SB-25). `taken` sees every name
/// already handed out this second and every file already on disk.
pub fn clip_name(base: String, ext: &str, taken: &dyn Fn(&str) -> bool) -> String {
    let mut name = format!("{base}.{ext}");
    let mut n = 1;
    while taken(&name) {
        n += 1;
        name = format!("{base}-{n}.{ext}");
    }
    name
}

#[cfg(test)]
mod tests {
    #[test]
    fn safe_name() {
        assert_eq!(super::safe("Anna's Hummingbird"), "Annas_Hummingbird");
    }

    #[test]
    fn clip_names_never_collide() {
        let base = "House_Finch-82-2026-12-17-birdnet-09:00:00".to_string();
        let mut taken: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut on_disk: std::collections::HashSet<String> = std::collections::HashSet::new();
        on_disk.insert(format!("{base}.wav"));
        let first = {
            let taken_check = |n: &str| taken.contains(n) || on_disk.contains(n);
            super::clip_name(base.clone(), "wav", &taken_check)
        };
        assert_eq!(first, format!("{base}-2.wav"), "the file already on disk is avoided");
        taken.insert(first.clone());
        let second = {
            let taken_check = |n: &str| taken.contains(n) || on_disk.contains(n);
            super::clip_name(base.clone(), "wav", &taken_check)
        };
        assert_eq!(second, format!("{base}-3.wav"), "a name claimed this second is avoided too");
        let other = {
            let taken_check = |n: &str| taken.contains(n) || on_disk.contains(n);
            super::clip_name("Other_Bird-90-2026-12-17-birdnet-09:00:00".into(), "mp3", &taken_check)
        };
        assert_eq!(other, "Other_Bird-90-2026-12-17-birdnet-09:00:00.mp3");
    }
}
