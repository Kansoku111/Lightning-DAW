use crate::model::plugin::PluginDescriptor;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type TrackId = u64;
pub type InsertId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Audio,
    Instrument,
    FxBus,
    SyncroomBus,
    Master,
}

impl TrackKind {
    pub fn short_label(self) -> &'static str {
        match self {
            TrackKind::Audio => "AUDIO",
            TrackKind::Instrument => "INST",
            TrackKind::FxBus => "FX",
            TrackKind::SyncroomBus => "SYNC",
            TrackKind::Master => "MAIN",
        }
    }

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
            AudioInputRoute::None => "No Input".to_string(),
            AudioInputRoute::StereoPair(p) => format!("In {}/{}", p * 2 + 1, p * 2 + 2),
            AudioInputRoute::Mono(ch) => format!("In {} (L)", ch + 1),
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
}

impl Track {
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

        // JSON roundtrip check
        let json = serde_json::to_string(&session).expect("serialize");
        let restored: Session = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(restored.tracks.len(), session.tracks.len());
    }
}
