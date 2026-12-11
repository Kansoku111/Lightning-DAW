//! Settings of the app itself (not of a song).

use crate::model::session::AudioConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// Class IDs of the plugins starred in the browser
    pub favorite_plugins: Vec<String>,
    /// Audio device and MIDI port last applied
    pub audio: Option<AudioConfig>,
    /// The look of the whole app; a name this build does not know reads as the default
    #[serde(deserialize_with = "lenient")]
    pub skin: crate::theme::Skin,
    #[serde(deserialize_with = "lenient")]
    pub font: crate::theme::UiFont,
    /// The colors of the custom skin
    #[serde(deserialize_with = "lenient")]
    pub custom_colors: crate::theme::SkinColors,
    /// What the piano roll paints its notes with: the pitch name or the track
    #[serde(deserialize_with = "lenient")]
    pub note_colors: crate::theme::NoteColors,
}

fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned + Default,
{
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

impl Prefs {
    pub fn look(&self) -> crate::theme::Look {
        crate::theme::Look {
            skin: self.skin,
            font: self.font,
            custom: self.custom_colors,
        }
    }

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
        saved.unwrap_or_default()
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
