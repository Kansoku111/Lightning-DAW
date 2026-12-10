//! Settings of the app itself (not of a song).

use crate::model::session::AudioConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// Folder the browser's Files tab shows (None: the drive list)
    pub files_folder: Option<PathBuf>,
    /// Folders listed in the browser's Loops tab
    pub loop_folders: Vec<PathBuf>,
    /// Audio device and MIDI port last applied
    pub audio: Option<AudioConfig>,
}

impl Prefs {
    /// `LIGHTNING_DAW_PREFS` points UI checks at their own file.
    fn path() -> Option<PathBuf> {
        if let Some(path) = std::env::var_os("LIGHTNING_DAW_PREFS") {
            return Some(path.into());
        }
        directories::ProjectDirs::from("com", "LightningDAW", "LightningDAW")
            .map(|d| d.config_dir().join("prefs.json"))
    }

    pub fn load() -> Self {
        let saved = Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|text| serde_json::from_str(&text).ok());
        saved.unwrap_or_else(|| Self {
            files_folder: directories::UserDirs::new()
                .and_then(|u| u.audio_dir().map(PathBuf::from)),
            loop_folders: Vec::new(),
            audio: None,
        })
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}
