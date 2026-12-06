use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PluginCategory {
    Instrument,
    Effect,
    Syncroom,
    Unknown,
}

impl PluginCategory {
    pub fn label(self) -> &'static str {
        match self {
            PluginCategory::Instrument => "Instrument",
            PluginCategory::Effect => "Effect",
            PluginCategory::Syncroom => "SYNCROOM",
            PluginCategory::Unknown => "Other",
        }
    }
}

/// Scanned VST3 plugin descriptor (cached on disk for instant startup)
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub name: String,
    pub vendor: String,
    pub category: PluginCategory,
    pub subcategories: String,
    /// 16-byte VST3 TUID (class ID) encoded as 32-char hex string
    pub cid_hex: String,
    /// Path to the `.vst3` bundle or DLL
    pub path: PathBuf,
    /// Resolved executable `.vst3` DLL path inside bundle (Windows x86_64)
    pub binary_path: PathBuf,
}

impl PluginDescriptor {
    pub fn is_syncroom(&self) -> bool {
        self.category == PluginCategory::Syncroom
            || self.name.to_ascii_lowercase().contains("syncroom")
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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PluginCache {
    pub scan_paths: Vec<PathBuf>,
    pub plugins: Vec<PluginDescriptor>,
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
                    }
                    return cache;
                }
            }
        }
        Self {
            scan_paths: Self::default_scan_paths(),
            plugins: Vec::new(),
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
        };
        let bytes = desc.cid_bytes().expect("valid cid hex");
        for (a, b) in raw.iter().zip(bytes.iter()) {
            assert_eq!(*a as u8, *b);
        }
    }
}
