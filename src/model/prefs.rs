//! Settings of the app itself (not of a song).

use crate::model::pen::PenDefaults;
use crate::model::session::AudioConfig;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Prefs {
    /// Keep the local song library when switching to a GitHub build.
    pub songs_folder: PathBuf,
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
    /// Velocity of the notes the piano roll's pen puts down (1..=127)
    #[serde(deserialize_with = "velocity")]
    pub pen_velocity: u8,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            songs_folder: crate::model::songs_folder::default_folder(),
            favorite_plugins: Vec::new(),
            audio: None,
            skin: Default::default(),
            font: Default::default(),
            custom_colors: Default::default(),
            note_colors: Default::default(),
            pen_velocity: PenDefaults::default().velocity,
        }
    }
}

/// A saved velocity, kept to what a note can have; anything else reads as the pen's own.
fn velocity<'de, D: serde::Deserializer<'de>>(d: D) -> Result<u8, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    let saved = value.as_u64().map(|v| v.clamp(1, 127) as u8);
    Ok(saved.unwrap_or(PenDefaults::default().velocity))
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
    /// Scripted checks always use their own folder without saving that override.
    pub fn songs_folder(&self) -> PathBuf {
        std::env::var_os("LIGHTNING_DAW_SONGS")
            .map(PathBuf::from)
            .unwrap_or_else(|| self.songs_folder.clone())
    }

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

    /// The folder the app keeps its settings in: where prefs.json is.
    pub fn dir() -> Option<PathBuf> {
        Self::path()?.parent().map(Into::into)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_keeps_the_saved_song_library_across_builds() {
        let local = Prefs { songs_folder: "F:/local/song-file".into(), ..Prefs::default() };
        let json = serde_json::to_string(&local).unwrap();
        let loaded: Prefs = serde_json::from_str(&json).unwrap();
        assert_eq!(loaded.songs_folder, local.songs_folder);
        let old: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old.songs_folder, crate::model::songs_folder::default_folder());
        if option_env!("LIGHTNING_DAW_RELEASE_VERSION").is_some() {
            assert!(old.songs_folder.starts_with(crate::model::songs_folder::unsaved_folder()));
        }
    }

    #[test]
    fn the_pen_velocity_is_kept() {
        assert_eq!(Prefs::default().pen_velocity, 100);
        let prefs = Prefs { pen_velocity: 37, ..Prefs::default() };
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(back, prefs);
        let read = |json: &str| serde_json::from_str::<Prefs>(json).unwrap().pen_velocity;
        // A file from before, or a value no note can have
        assert_eq!(read("{}"), 100);
        assert_eq!(read(r#"{"pen_velocity":"loud"}"#), 100);
        assert_eq!(read(r#"{"pen_velocity":0}"#), 1);
        assert_eq!(read(r#"{"pen_velocity":999}"#), 127);
    }
}
