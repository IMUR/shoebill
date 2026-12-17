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

#[cfg(test)]
mod tests {
    #[test]
    fn safe_name() {
        assert_eq!(super::safe("Anna's Hummingbird"), "Annas_Hummingbird");
    }
}
