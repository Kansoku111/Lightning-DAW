use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginCategory {
    Instrument,
    /// Older plugin caches had a SYNCROOM category; it is an effect.
    #[serde(alias = "Syncroom")]
    Effect,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PluginFormat {
    #[default]
    Vst3,
    Vst2,
}

/// Scanned plugin descriptor (cached on disk for instant startup)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub name: String,
    pub vendor: String,
    pub category: PluginCategory,
    pub subcategories: String,
    /// VST3: the 16-byte class ID as 32 hex digits. VST2: the 4-byte unique ID.
    pub cid_hex: String,
    /// Path to the `.vst3` bundle, or the VST2 `.dll`
    pub path: PathBuf,
    /// The file that is loaded: the DLL inside a VST3 bundle, or the VST2 `.dll`
    pub binary_path: PathBuf,
    #[serde(default)]
    pub format: PluginFormat,
}

impl PluginDescriptor {
    /// SYNCROOM can only run once per process, so it is loaded with care.
    pub fn is_syncroom(&self) -> bool {
        self.name.to_ascii_lowercase().contains("syncroom")
            || self
                .path
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("syncroom")
    }

    pub fn cid_bytes(&self) -> Option<[u8; 16]> {
        if self.cid_hex.len() != 32 {
            return None;
        }
        let mut out = [0u8; 16];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = u8::from_str_radix(&self.cid_hex[i * 2..i * 2 + 2], 16).ok()?;
        }
        Some(out)
    }
}

pub fn encode_cid_hex(cid: &[i8; 16]) -> String {
    let mut s = String::with_capacity(32);
    for &b in cid {
        use std::fmt::Write;
        let _ = write!(&mut s, "{:02x}", b as u8);
    }
    s
}

/// Bumped when the default folders change, so older caches pick up the new ones.
const CACHE_VERSION: u32 = 1;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginCache {
    pub scan_paths: Vec<PathBuf>,
    pub plugins: Vec<PluginDescriptor>,
    /// Plugins that crashed, hung or refused to load while scanned; only a
    /// full rescan tries them again.
    #[serde(default)]
    pub failed: Vec<PathBuf>,
    #[serde(default)]
    pub version: u32,
}

impl PluginCache {
    pub fn default_scan_paths() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        #[cfg(windows)]
        {
            paths.push(PathBuf::from(r"C:\Program Files\Common Files\VST3"));
            if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
                paths.push(PathBuf::from(local_app).join("Programs").join("Common").join("VST3"));
            }
            for p in studio_one_paths() {
                let key = p.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
                let known = paths
                    .iter()
                    .any(|q| q.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase() == key);
                if !known && p.is_dir() {
                    paths.push(p);
                }
            }
        }
        #[cfg(not(windows))]
        {
            paths.push(PathBuf::from("/usr/lib/vst3"));
            paths.push(PathBuf::from("/usr/local/lib/vst3"));
        }
        paths
    }

    pub fn cache_file_path() -> Option<PathBuf> {
        directories::ProjectDirs::from("com", "LightningDAW", "LightningDAW")
            .map(|d| d.config_dir().join("plugin_cache.json"))
    }

    pub fn load_from_disk() -> Self {
        if let Some(path) = Self::cache_file_path() {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if let Ok(mut cache) = serde_json::from_str::<PluginCache>(&text) {
                    if cache.scan_paths.is_empty() {
                        cache.scan_paths = Self::default_scan_paths();
                    } else if cache.version < CACHE_VERSION {
                        for p in Self::default_scan_paths() {
                            if !cache.scan_paths.contains(&p) {
                                cache.scan_paths.push(p);
                            }
                        }
                    }
                    cache.version = CACHE_VERSION;
                    return cache;
                }
            }
        }
        Self {
            scan_paths: Self::default_scan_paths(),
            plugins: Vec::new(),
            failed: Vec::new(),
            version: CACHE_VERSION,
        }
    }

    pub fn save_to_disk(&self) {
        if let Some(path) = Self::cache_file_path() {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                let _ = std::fs::write(path, json);
            }
        }
    }
}

/// The plugin folders set in Studio One (Options > Locations > VST Plug-Ins).
#[cfg(windows)]
fn studio_one_paths() -> Vec<PathBuf> {
    let Ok(appdata) = std::env::var("APPDATA") else {
        return Vec::new();
    };
    let presonus = PathBuf::from(appdata).join("PreSonus");
    let Ok(entries) = std::fs::read_dir(&presonus) else {
        return Vec::new();
    };
    let mut versions: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_dir()
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("Studio One"))
        })
        .collect();
    // The newest Studio One's settings
    versions.sort();
    versions
        .iter()
        .rev()
        .find_map(|v| std::fs::read_to_string(v.join("x64").join("Vstplugins.settings")).ok())
        .map(|text| parse_studio_one_paths(&text))
        .unwrap_or_default()
}

fn parse_studio_one_paths(settings: &str) -> Vec<PathBuf> {
    let Some(list) = settings.split("x:id=\"userPaths\"").nth(1) else {
        return Vec::new();
    };
    let list = list.split("</List>").next().unwrap_or("");
    list.split("url=\"file:///")
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .map(|url| PathBuf::from(url.replace("%20", " ").trim_end_matches('/').replace('/', "\\")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cid_hex_roundtrip() {
        let raw: [i8; 16] = [
            0x01, 0x23, 0x45, 0x67, -128, -1, 0x00, 0x7f, 0x10, 0x20, 0x30, 0x40, -16, -2, 0x55,
            -86,
        ];
        let hex = encode_cid_hex(&raw);
        assert_eq!(hex.len(), 32);
        let desc = PluginDescriptor {
            name: "Test".into(),
            vendor: "Vendor".into(),
            category: PluginCategory::Effect,
            subcategories: String::new(),
            cid_hex: hex,
            path: PathBuf::from("test.vst3"),
            binary_path: PathBuf::from("test.vst3"),
            format: PluginFormat::Vst3,
        };
        let bytes = desc.cid_bytes().expect("valid cid hex");
        for (a, b) in raw.iter().zip(bytes.iter()) {
            assert_eq!(*a as u8, *b);
        }
    }

    #[test]
    fn studio_one_user_paths() {
        let text = r#"<Settings><Section path="UserSettings">
            <Attributes scanAtStartup="1"><List x:id="userPaths">
                <Url type="2" url="file:///C:/Program Files/Vstplugins/"/>
                <Url type="2" url="file:///C:/Program%20Files/Common Files/VST3/"/>
            </List></Attributes></Section>
            <List x:id="other"><Url url="file:///D:/x/"/></List></Settings>"#;
        assert_eq!(
            parse_studio_one_paths(text),
            vec![
                PathBuf::from(r"C:\Program Files\Vstplugins"),
                PathBuf::from(r"C:\Program Files\Common Files\VST3"),
            ]
        );
    }
}
