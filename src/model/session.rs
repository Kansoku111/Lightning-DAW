use crate::model::plugin::PluginDescriptor;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type TrackId = u64;
pub type InsertId = u64;
pub type ClipId = u64;

/// Fixed 4/4 meter.
pub const BEATS_PER_BAR: f64 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MidiNote {
    pub pitch: u8,
    /// Beats from the start of the part
    pub start: f64,
    pub length: f64,
    pub velocity: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ClipContent {
    Audio {
        path: PathBuf,
        /// Seconds skipped at the start of the file
        #[serde(default)]
        offset_sec: f64,
    },
    Midi {
        notes: Vec<MidiNote>,
    },
}

/// An event on the arrangement: an audio event or an instrument part.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    /// Song position in beats
    pub start: f64,
    pub length: f64,
    #[serde(default)]
    pub muted: bool,
    pub content: ClipContent,
}

impl Clip {
    pub fn end(&self) -> f64 {
        self.start + self.length
    }

    pub fn is_midi(&self) -> bool {
        matches!(self.content, ClipContent::Midi { .. })
    }

    /// Cuts the event at song position `beat`; the right half gets `right_id`.
    /// Audio keeps playing the same material (offset moves on), notes go to the
    /// half they start in.
    pub fn split(&self, beat: f64, bpm: f32, right_id: ClipId) -> Option<(Clip, Clip)> {
        if beat <= self.start || beat >= self.end() {
            return None;
        }
        let cut = beat - self.start;
        let mut left = self.clone();
        left.length = cut;
        let mut right = self.clone();
        right.id = right_id;
        right.start = beat;
        right.length = self.length - cut;
        match (&mut left.content, &mut right.content) {
            (ClipContent::Audio { .. }, ClipContent::Audio { offset_sec, .. }) => {
                *offset_sec += cut * 60.0 / bpm.max(1.0) as f64;
            }
            (ClipContent::Midi { notes: l }, ClipContent::Midi { notes: r }) => {
                l.retain(|n| n.start < cut);
                r.retain(|n| n.start >= cut);
                for n in r.iter_mut() {
                    n.start -= cut;
                }
            }
            _ => {}
        }
        Some((left, right))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Audio,
    Instrument,
    FxBus,
    SyncroomBus,
    Master,
}

impl TrackKind {
    pub fn default_color(self) -> [u8; 3] {
        match self {
            TrackKind::Audio => [61, 174, 233],      // Studio One blue
            TrackKind::Instrument => [155, 114, 224], // Purple
            TrackKind::FxBus => [56, 200, 214],      // Cyan
            TrackKind::SyncroomBus => [46, 204, 134], // SYNCROOM green
            TrackKind::Master => [235, 190, 52],     // Gold/Master
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioInputRoute {
    None,
    StereoPair(usize), // 0 => In 1/2, 1 => In 3/4, ...
    Mono(usize),       // 0 => In 1, 1 => In 2, ...
}

impl AudioInputRoute {
    pub fn label(self) -> String {
        match self {
            AudioInputRoute::None => "None".to_string(),
            AudioInputRoute::StereoPair(p) => format!("In {}/{}", p * 2 + 1, p * 2 + 2),
            AudioInputRoute::Mono(ch) => format!("In {}", ch + 1),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackOutputRoute {
    Master,
    Bus(TrackId),
    None,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InsertSlot {
    pub id: InsertId,
    pub plugin: PluginDescriptor,
    pub enabled: bool,
    /// Optional serialized VST3 component state (base64 or hex)
    #[serde(default)]
    pub state_hex: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendSlot {
    pub target_bus_id: TrackId,
    pub level_db: f32,
    pub enabled: bool,
    pub pre_fader: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
    pub color: [u8; 3],
    pub input: AudioInputRoute,
    pub midi_input_enabled: bool,
    pub midi_channel: Option<u8>, // None = All channels (Omni)
    pub output: TrackOutputRoute,
    pub input_gain_db: f32,
    pub volume_db: f32,
    pub pan: f32, // -1.0 (L) .. 0.0 (C) .. 1.0 (R)
    pub mute: bool,
    pub solo: bool,
    pub monitor: bool,
    pub arm: bool,
    pub inserts: Vec<InsertSlot>,
    pub sends: Vec<SendSlot>,
    #[serde(default)]
    pub clips: Vec<Clip>,
}

impl Track {
    /// Tracks that live on the arrangement (buses and Main are console-only).
    pub fn has_timeline(&self) -> bool {
        matches!(self.kind, TrackKind::Audio | TrackKind::Instrument)
    }

    pub fn new(id: TrackId, name: impl Into<String>, kind: TrackKind) -> Self {
        let is_inst = kind == TrackKind::Instrument;
        let is_audio = kind == TrackKind::Audio;
        Self {
            id,
            name: name.into(),
            kind,
            color: kind.default_color(),
            input: if is_audio {
                AudioInputRoute::Mono(0)
            } else {
                AudioInputRoute::None
            },
            midi_input_enabled: is_inst,
            midi_channel: None,
            output: if kind == TrackKind::Master {
                TrackOutputRoute::None
            } else {
                TrackOutputRoute::Master
            },
            input_gain_db: 0.0,
            volume_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            monitor: is_audio || is_inst,
            arm: is_inst,
            inserts: Vec::new(),
            sends: Vec::new(),
            clips: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioConfig {
    pub output_device: Option<String>,
    pub input_device: Option<String>,
    pub midi_input_port: Option<String>,
    pub sample_rate: u32,
    pub buffer_size: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            output_device: None,
            input_device: None,
            midi_input_port: None,
            sample_rate: 48_000,
            buffer_size: 256,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Session {
    pub name: String,
    pub bpm: f32,
    pub metronome_enabled: bool,
    pub metronome_volume_db: f32,
    pub audio_config: AudioConfig,
    pub tracks: Vec<Track>,
    pub master: Track,
    pub next_track_id: TrackId,
    pub next_insert_id: InsertId,
    #[serde(default)]
    pub next_clip_id: ClipId,
    #[serde(default)]
    pub loop_enabled: bool,
    #[serde(default)]
    pub loop_start: f64,
    #[serde(default = "default_loop_end")]
    pub loop_end: f64,
    #[serde(skip)]
    pub file_path: Option<PathBuf>,
}

impl Session {
    pub fn new_syncroom_template(syncroom_plugin: Option<PluginDescriptor>) -> Self {
        let mut session = Self {
            name: "SYNCROOM Session".to_string(),
            bpm: 120.0,
            metronome_enabled: false,
            metronome_volume_db: -12.0,
            audio_config: AudioConfig::default(),
            tracks: Vec::new(),
            master: Track::new(0, "Main", TrackKind::Master),
            next_track_id: 1,
            next_insert_id: 1,
            next_clip_id: 1,
            loop_enabled: false,
            loop_start: 0.0,
            loop_end: default_loop_end(),
            file_path: None,
        };

        // 4. SYNCROOM Bridge Bus (created first so Audio/Inst tracks can send to it by default)
        let mut sr_tr = session.create_track("SYNCROOM", TrackKind::SyncroomBus);
        let sr_id = sr_tr.id;
        if let Some(sr_plugin) = syncroom_plugin {
            let ins_id = session.alloc_insert_id();
            sr_tr.inserts.push(InsertSlot {
                id: ins_id,
                plugin: sr_plugin,
                enabled: true,
                state_hex: None,
            });
        }

        // 1. Guitar / Audio In track (pre-routed send to SYNCROOM)
        let mut audio_tr = session.create_track("Guitar / Mic", TrackKind::Audio);
        audio_tr.input = AudioInputRoute::Mono(0);
        audio_tr.monitor = true;
        audio_tr.sends.push(SendSlot {
            target_bus_id: sr_id,
            level_db: 0.0,
            enabled: true,
            pre_fader: false,
        });
        session.tracks.push(audio_tr);

        // 2. Instrument track (Keys / Synth, pre-routed send to SYNCROOM)
        let mut inst_tr = session.create_track("Keys / VSTi", TrackKind::Instrument);
        inst_tr.midi_input_enabled = true;
        inst_tr.arm = true;
        inst_tr.monitor = true;
        inst_tr.sends.push(SendSlot {
            target_bus_id: sr_id,
            level_db: 0.0,
            enabled: true,
            pre_fader: false,
        });
        session.tracks.push(inst_tr);

        // 3. Reverb FX Bus
        let fx_tr = session.create_track("FX Reverb", TrackKind::FxBus);
        session.tracks.push(fx_tr);

        session.tracks.push(sr_tr);

        session
    }

    pub fn create_track(&mut self, name: impl Into<String>, kind: TrackKind) -> Track {
        let id = self.next_track_id;
        self.next_track_id += 1;
        Track::new(id, name, kind)
    }

    pub fn alloc_insert_id(&mut self) -> InsertId {
        let id = self.next_insert_id;
        self.next_insert_id += 1;
        id
    }

    pub fn alloc_clip_id(&mut self) -> ClipId {
        let max_existing = self
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.id))
            .max()
            .unwrap_or(0);
        let id = self.next_clip_id.max(max_existing + 1);
        self.next_clip_id = id + 1;
        id
    }

    pub fn find_clip(&self, id: ClipId) -> Option<(&Track, &Clip)> {
        self.tracks
            .iter()
            .find_map(|t| t.clips.iter().find(|c| c.id == id).map(|c| (t, c)))
    }

    pub fn find_clip_mut(&mut self, id: ClipId) -> Option<&mut Clip> {
        self.tracks
            .iter_mut()
            .find_map(|t| t.clips.iter_mut().find(|c| c.id == id))
    }

    /// Removes a clip and returns it with the id of the track it was on.
    pub fn take_clip(&mut self, id: ClipId) -> Option<(TrackId, Clip)> {
        for t in &mut self.tracks {
            if let Some(pos) = t.clips.iter().position(|c| c.id == id) {
                return Some((t.id, t.clips.remove(pos)));
            }
        }
        None
    }

    /// Last beat that holds anything (clips or loop range).
    pub fn content_end(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.end()))
            .fold(self.loop_end, f64::max)
    }

    pub fn find_track(&self, id: TrackId) -> Option<&Track> {
        if id == 0 {
            Some(&self.master)
        } else {
            self.tracks.iter().find(|t| t.id == id)
        }
    }

    pub fn find_track_mut(&mut self, id: TrackId) -> Option<&mut Track> {
        if id == 0 {
            Some(&mut self.master)
        } else {
            self.tracks.iter_mut().find(|t| t.id == id)
        }
    }

    pub fn buses(&self) -> Vec<(TrackId, String, TrackKind)> {
        self.tracks
            .iter()
            .filter(|t| matches!(t.kind, TrackKind::FxBus | TrackKind::SyncroomBus))
            .map(|t| (t.id, t.name.clone(), t.kind))
            .collect()
    }

    pub fn has_syncroom_loaded(&self) -> bool {
        self.tracks
            .iter()
            .chain(std::iter::once(&self.master))
            .any(|t| t.inserts.iter().any(|ins| ins.plugin.is_syncroom()))
    }

    pub fn save_to_file(&mut self, path: PathBuf) -> Result<(), String> {
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        std::fs::write(&path, json).map_err(|e| e.to_string())?;
        self.file_path = Some(path);
        Ok(())
    }

    pub fn load_from_file(path: PathBuf) -> Result<Self, String> {
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut session: Session = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        session.file_path = Some(path);
        Ok(session)
    }
}

fn default_loop_end() -> f64 {
    4.0 * BEATS_PER_BAR
}

pub fn db_to_linear(db: f32) -> f32 {
    if db <= -59.5 {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_audio_and_parts() {
        let audio = Clip {
            id: 1,
            name: "a".into(),
            start: 4.0,
            length: 8.0,
            muted: false,
            content: ClipContent::Audio {
                path: PathBuf::from("x.wav"),
                offset_sec: 0.5,
            },
        };
        assert!(audio.split(4.0, 120.0, 2).is_none());
        assert!(audio.split(12.0, 120.0, 2).is_none());
        let (l, r) = audio.split(6.0, 120.0, 2).unwrap();
        assert_eq!((l.start, l.length, r.id, r.start, r.length), (4.0, 2.0, 2, 6.0, 6.0));
        match r.content {
            // 2 beats at 120 BPM = 1 s further into the file
            ClipContent::Audio { offset_sec, .. } => assert!((offset_sec - 1.5).abs() < 1e-9),
            _ => panic!(),
        }

        let note = |start: f64| MidiNote {
            pitch: 60,
            start,
            length: 0.5,
            velocity: 100,
        };
        let part = Clip {
            id: 3,
            name: "p".into(),
            start: 0.0,
            length: 8.0,
            muted: false,
            content: ClipContent::Midi {
                notes: vec![note(1.0), note(3.5), note(4.0), note(6.0)],
            },
        };
        let (l, r) = part.split(4.0, 120.0, 4).unwrap();
        let starts = |c: &Clip| match &c.content {
            ClipContent::Midi { notes } => notes.iter().map(|n| n.start).collect::<Vec<_>>(),
            _ => vec![],
        };
        assert_eq!(starts(&l), vec![1.0, 3.5]);
        assert_eq!(starts(&r), vec![0.0, 2.0]);
    }

    #[test]
    fn db_to_linear_bounds() {
        assert_eq!(db_to_linear(-60.0), 0.0);
        assert!((db_to_linear(0.0) - 1.0).abs() < 1e-6);
        assert!((db_to_linear(-6.0) - 0.5011872).abs() < 1e-4);
    }

    #[test]
    fn syncroom_template_routes_tracks_to_syncroom_bus() {
        let session = Session::new_syncroom_template(None);
        let sr_bus = session
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::SyncroomBus)
            .expect("SYNCROOM bus exists");
        let audio = session
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Audio)
            .expect("Audio track exists");
        let inst = session
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Instrument)
            .expect("Instrument track exists");

        assert!(audio.sends.iter().any(|s| s.target_bus_id == sr_bus.id));
        assert!(inst.sends.iter().any(|s| s.target_bus_id == sr_bus.id));

        // JSON roundtrip check (with a part on the instrument track)
        let inst_id = inst.id;
        let mut session = session;
        let clip_id = session.alloc_clip_id();
        session.find_track_mut(inst_id).unwrap().clips.push(Clip {
            id: clip_id,
            name: "Part".into(),
            start: 4.0,
            length: 4.0,
            muted: false,
            content: ClipContent::Midi {
                notes: vec![MidiNote {
                    pitch: 60,
                    start: 0.0,
                    length: 1.0,
                    velocity: 100,
                }],
            },
        });
        let json = serde_json::to_string(&session).expect("serialize");
        let restored: Session = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.tracks.len(), session.tracks.len());
        assert_eq!(restored.find_clip(clip_id).map(|(_, c)| c.start), Some(4.0));
        let mut restored = restored;
        assert!(restored.alloc_clip_id() > clip_id);

        // Sessions saved before clips existed still load
        let old = json.replace(",\"clips\":[]", "");
        assert!(serde_json::from_str::<Session>(&old).is_ok());
    }
}
