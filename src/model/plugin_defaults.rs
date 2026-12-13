//! The settings a plugin starts with when it is put into a song: one file per
//! plugin (by class id) in `plugin_defaults` beside prefs.json. Plugins a song
//! already holds keep the song's settings.

use crate::model::plugin::PluginDescriptor;
use crate::model::prefs::Prefs;
use crate::model::session::{InsertId, InsertSlot};
use crate::vst3_host::instance::{from_hex, to_hex};
use std::path::PathBuf;

pub struct PluginDefaults {
    dir: Option<PathBuf>,
}

impl PluginDefaults {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self { dir }
    }

    /// The app's own folder of defaults.
    pub fn of_app() -> Self {
        Self::new(Prefs::dir().map(|d| d.join("plugin_defaults")))
    }

    pub(crate) fn path(&self, plugin: &PluginDescriptor) -> Option<PathBuf> {
        let id = plugin.cid_hex.to_ascii_lowercase();
        // The id comes from the song or the scan: only hex may name a file
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        Some(self.dir.as_ref()?.join(format!("{id}.bin")))
    }

    #[cfg(test)]
    pub fn has(&self, plugin: &PluginDescriptor) -> bool {
        self.path(plugin).is_some_and(|p| p.is_file())
    }

    /// The saved default, in the form a song keeps plugin settings in.
    pub fn load(&self, plugin: &PluginDescriptor) -> Option<String> {
        let bytes = std::fs::read(self.path(plugin)?).ok()?;
        (!bytes.is_empty()).then(|| to_hex(&bytes))
    }

    pub fn save(&self, plugin: &PluginDescriptor, state_hex: &str) -> Result<(), String> {
        let path = self.path(plugin).ok_or("保存先がありません")?;
        let bytes = from_hex(state_hex).ok_or("設定を読み取れません")?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        // Never leave half a file over a good one
        let part = path.with_extension("part");
        std::fs::write(&part, bytes).map_err(|e| e.to_string())?;
        std::fs::rename(&part, &path).map_err(|e| e.to_string())
    }

    /// Forgets the saved default. False when there was none.
    pub fn reset(&self, plugin: &PluginDescriptor) -> Result<bool, String> {
        let Some(path) = self.path(plugin) else {
            return Ok(false);
        };
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e.to_string()),
        }
    }

    /// The slot of a plugin being put into the song: it carries the saved default.
    pub fn new_slot(&self, id: InsertId, plugin: PluginDescriptor) -> InsertSlot {
        InsertSlot {
            id,
            state_hex: self.load(&plugin),
            plugin,
            enabled: true,
            deactivated: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::plugin::{PluginCategory, PluginFormat};
    use crate::model::session::{Session, TrackKind};

    fn plugin(cid: &str) -> PluginDescriptor {
        PluginDescriptor {
            name: "P".into(),
            vendor: String::new(),
            category: PluginCategory::Effect,
            subcategories: String::new(),
            cid_hex: cid.into(),
            path: PathBuf::new(),
            binary_path: PathBuf::new(),
            format: PluginFormat::Vst3,
        }
    }

    /// A folder of its own, removed again at the end.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("ldaw-defaults-{}-{name}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_default_is_saved_read_and_forgotten_per_plugin() {
        let temp = Temp::new("io");
        let defaults = PluginDefaults::new(Some(temp.0.clone()));
        let (a, b) = (plugin(&"a1".repeat(16)), plugin(&"b2".repeat(16)));
        assert!(!defaults.has(&a));
        assert_eq!(defaults.load(&a), None);

        defaults.save(&a, "010203").unwrap();
        defaults.save(&b, "ff").unwrap();
        assert_eq!(
            std::fs::read(temp.0.join(format!("{}.bin", a.cid_hex))).unwrap(),
            [1, 2, 3]
        );
        assert!(defaults.has(&a));
        assert_eq!(defaults.load(&a).as_deref(), Some("010203"));
        assert_eq!(defaults.load(&b).as_deref(), Some("ff"));
        // Saving again replaces it
        defaults.save(&a, "04").unwrap();
        assert_eq!(defaults.load(&a).as_deref(), Some("04"));

        assert_eq!(defaults.reset(&a), Ok(true));
        assert_eq!(defaults.reset(&a), Ok(false));
        assert!(!defaults.has(&a));
        assert!(defaults.has(&b));

        // Ids that are no class id never become file names
        for bad in ["", "../x", "zz"] {
            assert!(defaults.save(&plugin(bad), "01").is_err());
            assert!(!defaults.has(&plugin(bad)));
        }
    }

    #[test]
    fn only_a_newly_added_plugin_takes_the_default() {
        let temp = Temp::new("slot");
        let defaults = PluginDefaults::new(Some(temp.0.clone()));
        let p = plugin(&"c3".repeat(16));
        assert_eq!(defaults.new_slot(1, p.clone()).state_hex, None);
        defaults.save(&p, "0a0b").unwrap();
        assert_eq!(defaults.new_slot(2, p.clone()).state_hex.as_deref(), Some("0a0b"));

        // A song holds its own settings, saved and read back without the default
        let mut song = Session::new_song();
        let mut track = song.create_track("t", TrackKind::Audio);
        let mut slot = defaults.new_slot(3, p);
        slot.state_hex = Some("7777".into());
        track.inserts.push(slot);
        song.tracks.push(track);
        let json = serde_json::to_string(&song).unwrap();
        let back: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tracks[0].inserts[0].state_hex.as_deref(), Some("7777"));
    }
}
