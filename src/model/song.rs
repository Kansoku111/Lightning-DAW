//! Adding several tracks at once, and bringing in what another song has.

use crate::model::automation::{AutoMode, ParamTarget};
use crate::model::session::{
    AudioInputRoute, ClipContent, ClipId, InsertId, Session, Track, TrackId, TrackKind,
    TrackOutputRoute,
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// The choices of the Add Tracks window.
#[derive(Debug, Clone)]
pub struct NewTracks {
    /// Empty: named after the kind
    pub name: String,
    pub count: usize,
    pub kind: TrackKind,
    /// None: the colour of the kind
    pub color: Option<[u8; 3]>,
    /// Of audio tracks
    pub input: AudioInputRoute,
    pub output: TrackOutputRoute,
}

/// What Import Song Data brings over with the picked tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImportOptions {
    pub events: bool,
    pub layers: bool,
    pub automation: bool,
    pub volume_pan: bool,
    pub inserts: bool,
    pub sends: bool,
    pub instruments: bool,
    pub tempo: bool,
    pub markers: bool,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            events: true,
            layers: true,
            automation: true,
            volume_pan: true,
            inserts: true,
            sends: true,
            instruments: true,
            tempo: false,
            markers: false,
        }
    }
}

/// "<name>.<ext>" in `dir`, or "<name> (2).<ext>"… when that is taken.
/// Characters a file name cannot have become "_".
pub fn free_path(dir: &Path, name: &str, ext: &str, fallback: &str) -> PathBuf {
    let safe: String = name
        .chars()
        .map(|c| if "\\/:*?\"<>|".contains(c) || c.is_control() { '_' } else { c })
        .collect();
    let safe = match safe.trim().trim_end_matches('.') {
        "" => fallback,
        s => s,
    };
    let mut path = dir.join(format!("{safe}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{safe} ({n}).{ext}"));
        n += 1;
    }
    path
}

/// Save New Version: "History/<song> <version>.ldaw" next to the song.
pub fn version_path(song: &Path, version: &str) -> PathBuf {
    let dir = song.parent().unwrap_or(Path::new(".")).join("History");
    let stem = song
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    free_path(&dir, &format!("{} {}", stem, version.trim()), "ldaw", "Song")
}

/// The version name to suggest: the first "vN" the song has no version of.
pub fn next_version(song: &Path) -> String {
    (1..)
        .map(|n| format!("v{n}"))
        .find(|v| {
            let path = version_path(song, v);
            path.file_stem()
                .is_some_and(|s| s.to_string_lossy().ends_with(v.as_str()))
        })
        .unwrap_or_default()
}

pub fn kind_name(kind: TrackKind) -> &'static str {
    match kind {
        TrackKind::Audio => "Audio",
        TrackKind::Instrument => "Inst",
        TrackKind::FxBus => "FX Bus",
        TrackKind::Master => "Main",
    }
}

impl Session {
    /// "Audio 1", "Audio 2"…: the first number no track has.
    pub fn free_track_name(&self, base: &str) -> String {
        let mut n = 1usize;
        loop {
            let name = format!("{} {}", base, n);
            if !self.tracks.iter().any(|t| t.name == name) {
                return name;
            }
            n += 1;
        }
    }

    /// Where tracks added "below `after`" go.
    fn place_after(&self, after: Option<TrackId>) -> usize {
        after
            .and_then(|id| self.tracks.iter().position(|t| t.id == id))
            .map_or(self.tracks.len(), |at| at + 1)
    }

    /// Adds the tracks below `after` (at the end without it). Returns their ids.
    pub fn add_tracks(&mut self, new: &NewTracks, after: Option<TrackId>) -> Vec<TrackId> {
        let mut at = self.place_after(after);
        let given = new.name.trim();
        let mut made = Vec::new();
        for _ in 0..new.count {
            let name = match (given, new.count) {
                ("", _) => self.free_track_name(kind_name(new.kind)),
                (name, 1) => name.to_string(),
                (name, _) => self.free_track_name(name),
            };
            let mut track = self.create_track(name, new.kind);
            if let Some(color) = new.color {
                track.color = color;
            }
            if new.kind == TrackKind::Audio {
                track.input = new.input;
            }
            track.output = new.output.clone();
            // The keyboard follows the selected track, not every new one
            track.arm = false;
            track.monitor = false;
            made.push(track.id);
            self.tracks.insert(at, track);
            at += 1;
        }
        made
    }

    /// Brings the picked tracks of `from` in below `after`, with ids of their
    /// own. Routes lead to the imported FX channel, to one of the same name here,
    /// or to Main. Returns the new ids.
    pub fn import_tracks(
        &mut self,
        from: &Session,
        picked: &[TrackId],
        options: &ImportOptions,
        after: Option<TrackId>,
    ) -> Vec<TrackId> {
        if options.tempo {
            self.bpm = from.bpm;
        }
        // Bend markers go with the audio files the new events play
        for bend in &from.bends {
            let used = self.tracks.iter().flat_map(|t| &t.clips).any(|c| {
                matches!(&c.content, ClipContent::Audio { path, .. } if *path == bend.path)
            });
            if used && self.bend_markers(&bend.path).is_empty() {
                self.bends.push(bend.clone());
            }
        }
        if options.markers {
            for m in &from.markers {
                self.add_marker(m.beat, &m.name);
            }
        }
        let mut at = self.place_after(after);
        let sources: Vec<&Track> = from
            .tracks
            .iter()
            .filter(|t| picked.contains(&t.id))
            .collect();
        let new_ids: HashMap<TrackId, TrackId> = sources
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id, self.next_track_id + i as TrackId))
            .collect();
        self.next_track_id += sources.len() as TrackId;
        // Where each FX channel of the other song is here
        let buses: HashMap<TrackId, TrackId> = from
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::FxBus)
            .filter_map(|bus| {
                let here = new_ids.get(&bus.id).copied().or_else(|| {
                    let same = |t: &&Track| t.kind == TrackKind::FxBus && t.name == bus.name;
                    self.tracks.iter().find(same).map(|t| t.id)
                })?;
                Some((bus.id, here))
            })
            .collect();

        let mut shared: HashMap<ClipId, ClipId> = HashMap::new();
        let mut made = Vec::new();
        for source in sources {
            let mut t = source.clone();
            t.id = new_ids[&source.id];
            (t.solo, t.arm, t.monitor) = (false, false, false);
            if !options.volume_pan {
                (t.volume_db, t.pan, t.mute) = (0.0, 0.0, false);
            }
            if !options.instruments {
                t.instrument = None;
            }
            if !options.inserts {
                t.inserts.clear();
            }
            if !options.sends {
                t.sends.clear();
            }
            if !options.events {
                t.clips.clear();
            }
            if !options.layers {
                t.layers.clear();
            }
            if !options.automation {
                t.automation.clear();
                t.auto_mode = AutoMode::default();
            }
            t.sends.retain_mut(|s| match buses.get(&s.target_bus_id) {
                Some(&here) => {
                    s.target_bus_id = here;
                    true
                }
                None => false,
            });
            if let TrackOutputRoute::Bus(bus) = t.output {
                t.output = buses
                    .get(&bus)
                    .map_or(TrackOutputRoute::Master, |&here| TrackOutputRoute::Bus(here));
            }

            let mut inserts: HashMap<InsertId, InsertId> = HashMap::new();
            for slot in t.instrument.iter_mut().chain(t.inserts.iter_mut()) {
                let id = self.alloc_insert_id();
                inserts.insert(slot.id, id);
                slot.id = id;
            }
            t.automation.retain_mut(|e| match &mut e.target {
                ParamTarget::Plugin { insert, .. } => match inserts.get(insert) {
                    Some(&here) => {
                        *insert = here;
                        true
                    }
                    None => false,
                },
                _ => true,
            });
            let layered = t.layers.iter_mut().flat_map(|l| l.clips.iter_mut());
            for clip in t.clips.iter_mut().chain(layered) {
                clip.id = self.alloc_clip_id();
                if let Some(group) = clip.shared {
                    let here = match shared.get(&group) {
                        Some(&here) => here,
                        None => {
                            let here = self.alloc_clip_id();
                            shared.insert(group, here);
                            here
                        }
                    };
                    clip.shared = Some(here);
                }
                for slot in &mut clip.fx {
                    slot.id = self.alloc_insert_id();
                }
                // The other song's Melodyne data stays there
                clip.melodyne = None;
            }
            made.push(t.id);
            self.tracks.insert(at, t);
            at += 1;
        }
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::automation::Envelope;
    use crate::model::plugin::{PluginCategory, PluginDescriptor};
    use crate::model::session::{Clip, ClipContent, InsertSlot, SendSlot};

    fn new_tracks(name: &str, count: usize, kind: TrackKind) -> NewTracks {
        NewTracks {
            name: name.into(),
            count,
            kind,
            color: None,
            input: AudioInputRoute::Mono(1),
            output: TrackOutputRoute::Master,
        }
    }

    fn names(s: &Session) -> Vec<&str> {
        s.tracks.iter().map(|t| t.name.as_str()).collect()
    }

    #[test]
    fn versions_go_to_the_history_folder() {
        let dir = std::env::temp_dir().join(format!("ldaw-version-{}", std::process::id()));
        let song = dir.join("My Song.ldaw");
        assert_eq!(next_version(&song), "v1");
        let first = version_path(&song, "v1");
        assert_eq!(first, dir.join("History").join("My Song v1.ldaw"));
        std::fs::create_dir_all(first.parent().unwrap()).unwrap();
        std::fs::write(&first, "{}").unwrap();
        assert_eq!(next_version(&song), "v2");
        assert_eq!(
            version_path(&song, "v1").file_name().unwrap(),
            "My Song v1 (2).ldaw"
        );
        assert_eq!(
            version_path(&song, "mix: b").file_name().unwrap(),
            "My Song mix_ b.ldaw"
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn tracks_are_added_below_the_selected_one() {
        let mut s = Session::new_song();
        s.tracks.clear();
        let first = s.add_tracks(&new_tracks("", 2, TrackKind::Audio), None);
        assert_eq!(names(&s), ["Audio 1", "Audio 2"]);
        s.add_tracks(&new_tracks("Vox", 2, TrackKind::Audio), Some(first[0]));
        assert_eq!(names(&s), ["Audio 1", "Vox 1", "Vox 2", "Audio 2"]);
        assert_eq!(s.tracks[1].input, AudioInputRoute::Mono(1));
        let made = s.add_tracks(&new_tracks("Piano", 1, TrackKind::Instrument), None);
        let piano = s.find_track(made[0]).unwrap();
        assert_eq!(
            (piano.name.as_str(), piano.arm, piano.monitor),
            ("Piano", false, false)
        );
    }

    fn slot(s: &mut Session) -> InsertSlot {
        InsertSlot {
            id: s.alloc_insert_id(),
            plugin: PluginDescriptor {
                name: "Gain".into(),
                vendor: "v".into(),
                category: PluginCategory::Effect,
                subcategories: "Fx".into(),
                path: "gain.vst3".into(),
                binary_path: "gain.vst3".into(),
                format: Default::default(),
                cid_hex: "0".repeat(32),
            },
            enabled: true,
            state_hex: Some("ab".into()),
            deactivated: false,
        }
    }

    #[test]
    fn imported_tracks_get_ids_of_their_own() {
        // The other song: a track with two shared parts, an insert with
        // automation and a send to an FX channel
        let mut other = Session::new_song();
        other.tracks.clear();
        other.bpm = 90.0;
        other.add_marker(8.0, "Hook");
        let made = other.add_tracks(&new_tracks("Lead", 1, TrackKind::Instrument), None);
        let bus = other.add_tracks(&new_tracks("Reverb", 1, TrackKind::FxBus), None)[0];
        let insert = slot(&mut other);
        let group = other.alloc_clip_id();
        let parts: Vec<Clip> = (0..2)
            .map(|_| {
                let id = other.alloc_clip_id();
                let mut c = Clip::new(id, "p", ClipContent::Midi { notes: Vec::new() });
                c.shared = Some(group);
                c.length = 4.0;
                c
            })
            .collect();
        let t = other.find_track_mut(made[0]).unwrap();
        t.clips = parts;
        t.automation.push(Envelope {
            target: ParamTarget::Plugin {
                insert: insert.id,
                param: 3,
            },
            name: "Gain".into(),
            points: Vec::new(),
        });
        t.inserts.push(insert);
        t.sends.push(SendSlot {
            target_bus_id: bus,
            level_db: -6.0,
            enabled: true,
            pre_fader: false,
        });
        t.output = TrackOutputRoute::Bus(bus);
        t.volume_db = -3.0;

        // Into a song that already uses the same ids
        let mut here = Session::new_song();
        here.tracks.clear();
        here.add_tracks(&new_tracks("Reverb", 1, TrackKind::FxBus), None);
        here.add_tracks(&new_tracks("Own", 1, TrackKind::Instrument), None);
        let own = slot(&mut here);
        let own_id = own.id;
        here.tracks[1].inserts.push(own);

        let after = here.tracks[0].id;
        let mut copy = here.clone();
        let got = here.import_tracks(&other, &made, &ImportOptions::default(), Some(after));
        assert_eq!(names(&here), ["Reverb", "Lead", "Own"]);
        assert_eq!((here.bpm, here.markers.len()), (120.0, 0));
        let t = here.find_track(got[0]).unwrap();
        let new_insert = t.inserts[0].id;
        assert_ne!(new_insert, own_id);
        assert_eq!(
            t.automation[0].target,
            ParamTarget::Plugin {
                insert: new_insert,
                param: 3
            }
        );
        // The send and the output go to the FX channel of the same name
        assert_eq!(t.sends[0].target_bus_id, after);
        assert_eq!(t.output, TrackOutputRoute::Bus(after));
        assert_eq!(t.volume_db, -3.0);
        assert_ne!(t.clips[0].id, t.clips[1].id);
        assert_eq!(t.clips[0].shared, t.clips[1].shared);

        // Only the track structure, with the tempo and the markers
        let bare = ImportOptions {
            events: false,
            layers: false,
            automation: false,
            volume_pan: false,
            inserts: false,
            sends: false,
            instruments: false,
            tempo: true,
            markers: true,
        };
        let got = copy.import_tracks(&other, &made, &bare, None);
        assert_eq!((copy.bpm, copy.markers.len()), (90.0, 1));
        let t = copy.find_track(got[0]).unwrap();
        assert!(t.clips.is_empty() && t.inserts.is_empty() && t.sends.is_empty());
        assert_eq!(t.volume_db, 0.0);
    }
}
