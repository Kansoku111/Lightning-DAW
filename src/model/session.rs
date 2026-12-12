use crate::model::automation::{AutoMode, CcLink, Envelope, ParamTarget};
use crate::model::bend::Bend;
use crate::model::controls::Control;
use crate::model::lyrics::Lyric;
use crate::model::markers::Marker;
use crate::model::melodyne::MelodyneSource;
use crate::model::mixer::{Group, Scene, SceneRecall};
use crate::model::pattern::Pattern;
use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::model::quantize::Quantize;
use crate::model::scratch::ScratchPad;
use crate::model::takes::{Layer, RecordSettings};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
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
    /// How far quantizing moved the start (Restore Timing takes it back)
    #[serde(default, skip_serializing_if = "is_zero")]
    pub quantized_by: f64,
    /// While the piano roll edits a whole track: the part the note came from and
    /// its song position then. Never saved.
    #[serde(skip)]
    pub home: Option<(ClipId, f64)>,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_unity(db: &f32) -> bool {
    *db == 0.0
}

impl MidiNote {
    pub fn new(pitch: u8, start: f64, length: f64, velocity: u8) -> Self {
        Self {
            pitch,
            start,
            length,
            velocity,
            quantized_by: 0.0,
            home: None,
        }
    }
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
    /// Copies made with Duplicate Shared carry the same id and keep the same notes
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shared: Option<ClipId>,
    /// Audio events moved by quantizing remember how far
    #[serde(default, skip_serializing_if = "is_zero")]
    pub quantized_by: f64,
    /// Event volume of audio events
    #[serde(default, skip_serializing_if = "is_unity")]
    pub gain_db: f32,
    /// Fades of audio events, in beats
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_in: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub fade_out: f64,
    /// Event FX: effects only this audio event goes through
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fx: Vec<InsertSlot>,
    /// Audio events edited with Melodyne: the `Session::melodyne` they use
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub melodyne: Option<u32>,
    /// Set for pattern events: the notes are a step grid that repeats
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pattern: Option<Pattern>,
    pub content: ClipContent,
    /// Parts: controller and pitch bend values, from the part start, sorted
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub controls: Vec<Control>,
}

impl Clip {
    /// An event at the start of the song with no length yet.
    pub fn new(id: ClipId, name: impl Into<String>, content: ClipContent) -> Self {
        Self {
            id,
            name: name.into(),
            start: 0.0,
            length: 0.0,
            muted: false,
            shared: None,
            quantized_by: 0.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fx: Vec::new(),
            melodyne: None,
            pattern: None,
            controls: Vec::new(),
            content,
        }
    }

    pub fn end(&self) -> f64 {
        self.start + self.length
    }

    pub fn is_midi(&self) -> bool {
        matches!(self.content, ClipContent::Midi { .. })
    }

    /// Controller and bend values that play: those inside the part (not in patterns).
    pub fn played_controls(&self) -> impl Iterator<Item = &Control> {
        let open = self.is_midi() && self.pattern.is_none();
        self.controls
            .iter()
            .filter(move |c| open && c.beat >= 0.0 && c.beat < self.length)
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
        // A cut half is its own part, no longer a shared copy
        left.shared = None;
        let mut right = left.clone();
        right.id = right_id;
        right.start = beat;
        right.length = self.length - cut;
        // Each half keeps the fade at its own end
        left.fade_out = 0.0;
        left.fade_in = left.fade_in.min(left.length);
        right.fade_in = 0.0;
        right.fade_out = right.fade_out.min(right.length);
        match (&mut left.content, &mut right.content) {
            (ClipContent::Audio { .. }, ClipContent::Audio { offset_sec, .. }) => {
                *offset_sec += cut * 60.0 / bpm.max(1.0) as f64;
            }
            // Both halves of a pattern keep the grid; the right one starts later in it
            (ClipContent::Midi { .. }, ClipContent::Midi { .. }) if self.pattern.is_some() => {
                if let Some(p) = &mut right.pattern {
                    p.offset = p.offset_after(cut);
                }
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
        left.controls.retain(|c| c.beat < cut);
        right.controls.retain(|c| c.beat >= cut);
        for c in &mut right.controls {
            c.beat -= cut;
        }
        Some((left, right))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Audio,
    Instrument,
    /// Older sessions had a dedicated SYNCROOM bus; it loads as an FX channel.
    #[serde(alias = "SyncroomBus")]
    FxBus,
    Master,
}

impl TrackKind {
    pub fn default_color(self) -> [u8; 3] {
        match self {
            TrackKind::Audio => [61, 174, 233],      // Studio One blue
            TrackKind::Instrument => [155, 114, 224], // Purple
            TrackKind::FxBus => [56, 200, 214],      // Cyan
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
    /// Deactivated (Studio One "無効化"): the plugin is unloaded and uses no CPU;
    /// its settings stay in `state_hex` for when it is activated again.
    #[serde(default)]
    pub deactivated: bool,
}

impl InsertSlot {
    /// Whether the plugin processes audio (loaded and not bypassed).
    pub fn is_running(&self) -> bool {
        self.enabled && !self.deactivated
    }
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
    /// The instrument an instrument track plays (kept apart from the effect inserts).
    #[serde(default)]
    pub instrument: Option<InsertSlot>,
    pub inserts: Vec<InsertSlot>,
    pub sends: Vec<SendSlot>,
    #[serde(default)]
    pub clips: Vec<Clip>,
    /// Takes kept under the track; they do not play
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<Layer>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub automation: Vec<Envelope>,
    #[serde(default, skip_serializing_if = "AutoMode::is_read")]
    pub auto_mode: AutoMode,
}

impl Track {
    /// Tracks that live on the arrangement (buses and Main are console-only).
    pub fn has_timeline(&self) -> bool {
        matches!(self.kind, TrackKind::Audio | TrackKind::Instrument)
    }

    /// Every plugin of the channel in processing order: the instrument, then the inserts.
    pub fn plugin_slots(&self) -> impl Iterator<Item = &InsertSlot> {
        self.instrument.iter().chain(self.inserts.iter())
    }

    /// Songs saved before the instrument slot existed kept the instrument as an insert.
    fn adopt_instrument_insert(&mut self) {
        if self.kind != TrackKind::Instrument || self.instrument.is_some() {
            return;
        }
        if let Some(pos) = self
            .inserts
            .iter()
            .position(|i| i.plugin.category == PluginCategory::Instrument)
        {
            self.instrument = Some(self.inserts.remove(pos));
        }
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
            // Like Studio One: audio inputs are not monitored until asked,
            // instrument tracks play what you play.
            monitor: is_inst,
            arm: is_inst,
            instrument: None,
            inserts: Vec::new(),
            sends: Vec::new(),
            clips: Vec::new(),
            layers: Vec::new(),
            automation: Vec::new(),
            auto_mode: AutoMode::Read,
        }
    }
}

/// Studio One's audio device choice: an ASIO driver, or Windows audio.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum AudioDriver {
    /// The first installed ASIO driver, else Windows audio
    #[default]
    Auto,
    Asio(String),
    Windows,
}

impl AudioDriver {
    /// The ASIO driver to open, out of `installed`.
    pub fn asio<'a>(&'a self, installed: &'a [String]) -> Option<&'a str> {
        match self {
            Self::Auto => installed.first().map(String::as_str),
            Self::Asio(name) => Some(name),
            Self::Windows => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioConfig {
    #[serde(default)]
    pub driver: AudioDriver,
    pub output_device: Option<String>,
    pub input_device: Option<String>,
    pub midi_input_port: Option<String>,
    pub sample_rate: u32,
    pub buffer_size: u32,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            driver: AudioDriver::Auto,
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
    /// Kept in song order
    #[serde(default)]
    pub markers: Vec<Marker>,
    #[serde(default)]
    pub next_marker_id: u32,
    /// Song start / end markers
    #[serde(default)]
    pub song_start: Option<f64>,
    #[serde(default)]
    pub song_end: Option<f64>,
    /// Play start marker: playback starts there while it is enabled
    #[serde(default)]
    pub play_start: Option<f64>,
    #[serde(default)]
    pub play_start_enabled: bool,
    /// Stop returns the cursor to where playback started. On by default; saved
    /// under a new key because songs from before always stored `false`.
    #[serde(rename = "stop_returns", default = "default_true")]
    pub return_on_stop: bool,
    /// Selecting events moves the loop range onto them
    #[serde(default)]
    pub loop_follows_selection: bool,
    /// Tracks hidden from the arrangement and the console (not part of undo)
    #[serde(default)]
    pub hidden_tracks: Vec<TrackId>,
    /// Quantize programs A-G (a setting, not part of undo)
    #[serde(default)]
    pub quantize: Quantize,
    /// Ripple Edit mode (a setting, not part of undo)
    #[serde(default)]
    pub ripple_edit: bool,
    /// Precount, preroll, autopunch (settings, not part of undo)
    #[serde(default)]
    pub record: RecordSettings,
    /// MIDI controllers assigned to parameters (a setting, not part of undo)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc_links: Vec<CcLink>,
    /// Edit groups, numbered in this order
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    /// Suspended groups, and all of them at once (settings, not part of undo)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suspended_groups: Vec<u32>,
    #[serde(default)]
    pub groups_suspended: bool,
    /// Mixer scenes, numbered in this order
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scenes: Vec<Scene>,
    /// What recalling a scene brings back (a setting, not part of undo)
    #[serde(default)]
    pub scene_recall: SceneRecall,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scratch_pads: Vec<ScratchPad>,
    #[serde(default)]
    pub next_pad_id: u32,
    /// Bend markers of the audio files that have them
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bends: Vec<Bend>,
    /// The lyrics track, in song order
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lyrics: Vec<Lyric>,
    #[serde(default)]
    pub next_lyric_id: u32,
    /// Whether the lyrics track is shown (a setting, not part of undo)
    #[serde(default)]
    pub show_lyrics: bool,
    /// Tracks whose notes the piano roll shows faintly behind the track it edits
    /// (Domino's onion skin; a setting, not part of undo)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub onion: Vec<TrackId>,
    /// The scratch pad on the timeline instead of the song
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_pad: Option<u32>,
    /// Audio that has been edited with Melodyne
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub melodyne: Vec<MelodyneSource>,
    /// Never goes back, not even with undo: Melodyne remembers the old ones
    #[serde(default)]
    pub next_melodyne_id: u32,
    /// Melodyne's own data (analysis and edits) for those, in hex
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub melodyne_data: Option<String>,
    #[serde(skip)]
    pub file_path: Option<PathBuf>,
}

impl Session {
    /// Empty song, like Studio One's "Empty Song".
    pub fn new_song() -> Self {
        Self {
            name: "Untitled".to_string(),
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
            markers: Vec::new(),
            next_marker_id: 0,
            song_start: None,
            song_end: None,
            play_start: None,
            play_start_enabled: false,
            return_on_stop: true,
            loop_follows_selection: false,
            hidden_tracks: Vec::new(),
            quantize: Quantize::default(),
            ripple_edit: false,
            record: RecordSettings::default(),
            cc_links: Vec::new(),
            groups: Vec::new(),
            suspended_groups: Vec::new(),
            groups_suspended: false,
            scenes: Vec::new(),
            scene_recall: SceneRecall::default(),
            bends: Vec::new(),
            lyrics: Vec::new(),
            next_lyric_id: 0,
            show_lyrics: false,
            onion: Vec::new(),
            scratch_pads: Vec::new(),
            next_pad_id: 0,
            shown_pad: None,
            melodyne: Vec::new(),
            next_melodyne_id: 0,
            melodyne_data: None,
            file_path: None,
        }
    }

    /// Title shown for the song: the file name once saved.
    pub fn display_name(&self) -> String {
        self.file_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.name.clone())
    }

    pub fn create_track(&mut self, name: impl Into<String>, kind: TrackKind) -> Track {
        let id = self.next_track_id;
        self.next_track_id += 1;
        Track::new(id, name, kind)
    }

    /// Every plugin of the song: the channels' and the Event FX.
    pub fn all_slots(&self) -> impl Iterator<Item = &InsertSlot> {
        self.tracks
            .iter()
            .chain(std::iter::once(&self.master))
            .flat_map(|t| t.plugin_slots())
            .chain(self.tracks.iter().flat_map(|t| &t.clips).flat_map(|c| &c.fx))
    }

    pub fn all_slots_mut(&mut self) -> impl Iterator<Item = &mut InsertSlot> {
        let mut channels: Vec<&mut InsertSlot> = Vec::new();
        let mut events: Vec<&mut InsertSlot> = Vec::new();
        for t in self.tracks.iter_mut().chain(std::iter::once(&mut self.master)) {
            channels.extend(t.instrument.iter_mut().chain(t.inserts.iter_mut()));
            events.extend(t.clips.iter_mut().flat_map(|c| c.fx.iter_mut()));
        }
        channels.into_iter().chain(events)
    }

    /// Writes the settings of plugins about to be unloaded into this song (or
    /// undo step), wherever their slots are, also off the timeline. `states`
    /// holds (class id, settings) by slot: undo can hand a slot id out again, so
    /// only a slot that holds the same plugin takes them.
    pub fn keep_plugin_states(&mut self, states: &HashMap<InsertId, (String, String)>) {
        let keep = |slot: &mut InsertSlot| {
            if let Some((cid, state)) = states.get(&slot.id) {
                if *cid == slot.plugin.cid_hex {
                    slot.state_hex = Some(state.clone());
                }
            }
        };
        for t in self.tracks.iter_mut().chain(std::iter::once(&mut self.master)) {
            t.instrument.iter_mut().chain(t.inserts.iter_mut()).for_each(&keep);
            let layered = t.layers.iter_mut().flat_map(|l| &mut l.clips);
            t.clips.iter_mut().chain(layered).flat_map(|c| &mut c.fx).for_each(&keep);
        }
        self.scratch_pads
            .iter_mut()
            .flat_map(|p| &mut p.parked)
            .flat_map(|(_, clips)| clips)
            .flat_map(|c| &mut c.fx)
            .for_each(keep);
    }

    /// Copied events carry the plugins of their original; each needs its own.
    /// Gives the copies new ids and returns (original, copy) pairs.
    pub fn separate_event_fx(&mut self) -> Vec<(InsertId, InsertId)> {
        let mut seen: HashSet<InsertId> = self
            .tracks
            .iter()
            .chain(std::iter::once(&self.master))
            .flat_map(|t| t.plugin_slots().map(|i| i.id))
            .collect();
        let mut next = self.next_insert_id;
        let mut copies = Vec::new();
        for slot in self
            .tracks
            .iter_mut()
            .flat_map(|t| t.clips.iter_mut())
            .flat_map(|c| c.fx.iter_mut())
        {
            if !seen.insert(slot.id) {
                copies.push((slot.id, next));
                slot.id = next;
                seen.insert(next);
                next += 1;
            }
        }
        self.next_insert_id = next;
        copies
    }

    /// The track or event a plugin sits on, by name.
    pub fn slot_owner(&self, id: InsertId) -> Option<&str> {
        self.tracks
            .iter()
            .chain(std::iter::once(&self.master))
            .find_map(|t| {
                if t.plugin_slots().any(|i| i.id == id) {
                    return Some(t.name.as_str());
                }
                let event = t.clips.iter().find(|c| c.fx.iter().any(|i| i.id == id))?;
                Some(event.name.as_str())
            })
    }

    /// The rack a plugin sits in: a channel's inserts or an event's FX (not an instrument).
    pub fn slot_rack(&self, id: InsertId) -> Option<&[InsertSlot]> {
        self.tracks
            .iter()
            .chain(std::iter::once(&self.master))
            .flat_map(|t| std::iter::once(&t.inserts).chain(t.clips.iter().map(|c| &c.fx)))
            .find(|rack| rack.iter().any(|i| i.id == id))
            .map(|rack| rack.as_slice())
    }

    /// Takes a plugin out of wherever it sits.
    pub fn remove_slot(&mut self, id: InsertId) {
        for t in self.tracks.iter_mut().chain(std::iter::once(&mut self.master)) {
            t.inserts.retain(|i| i.id != id);
            if t.instrument.as_ref().is_some_and(|i| i.id == id) {
                t.instrument = None;
            }
            for c in &mut t.clips {
                c.fx.retain(|i| i.id != id);
            }
            t.automation.retain(|e| {
                !matches!(e.target, ParamTarget::Plugin { insert, .. } if insert == id)
            });
        }
    }

    /// Moves an effect up or down within its rack.
    /// Moves an insert `delta` places within its rack.
    pub fn move_insert(&mut self, id: InsertId, delta: isize) {
        for t in self.tracks.iter_mut().chain(std::iter::once(&mut self.master)) {
            let events = t.clips.iter_mut().map(|c| &mut c.fx);
            for rack in std::iter::once(&mut t.inserts).chain(events) {
                let Some(at) = rack.iter().position(|i| i.id == id) else {
                    continue;
                };
                if let Some(to) = at.checked_add_signed(delta).filter(|to| *to < rack.len()) {
                    let slot = rack.remove(at);
                    rack.insert(to, slot);
                }
                return;
            }
        }
    }

    pub fn alloc_insert_id(&mut self) -> InsertId {
        let id = self.next_insert_id;
        self.next_insert_id += 1;
        id
    }

    /// Gives every shared copy of `source` (Duplicate Shared) the notes of `source`.
    pub fn sync_shared(&mut self, source: ClipId) {
        let Some((group, notes, pattern, controls)) =
            self.find_clip(source).and_then(|(_, c)| match &c.content {
                ClipContent::Midi { notes } => {
                    c.shared.map(|g| (g, notes.clone(), c.pattern, c.controls.clone()))
                }
                _ => None,
            })
        else {
            return;
        };
        for c in self.tracks.iter_mut().flat_map(|t| t.clips.iter_mut()) {
            if c.id != source && c.shared == Some(group) {
                // Where each copy begins in the pattern is its own
                if let Some(p) = pattern {
                    let offset = c.pattern.map_or(0.0, |own| own.offset);
                    c.pattern = Some(Pattern { offset, ..p });
                }
                if let ClipContent::Midi { notes: n } = &mut c.content {
                    if *n != notes {
                        n.clone_from(&notes);
                    }
                }
                if c.controls != controls {
                    c.controls.clone_from(&controls);
                }
            }
        }
    }

    pub fn alloc_clip_id(&mut self) -> ClipId {
        let max_existing = self
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().chain(t.layers.iter().flat_map(|l| &l.clips)))
            .chain(
                self.scratch_pads
                    .iter()
                    .flat_map(|p| p.parked.iter().flat_map(|(_, clips)| clips)),
            )
            .map(|c| c.id)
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

    /// Takes over the settings of `from` that undo leaves alone. True when one
    /// of them was different.
    pub fn keep_settings(&mut self, from: &Session) -> bool {
        let differs = self.hidden_tracks != from.hidden_tracks
            || self.quantize != from.quantize
            || self.ripple_edit != from.ripple_edit
            || self.record != from.record
            || self.cc_links != from.cc_links
            || self.suspended_groups != from.suspended_groups
            || self.groups_suspended != from.groups_suspended
            || self.scene_recall != from.scene_recall
            || self.show_lyrics != from.show_lyrics
            || self.onion != from.onion
            || self.return_on_stop != from.return_on_stop
            || self.loop_follows_selection != from.loop_follows_selection
            || self.melodyne_data != from.melodyne_data
            || self.next_track_id < from.next_track_id
            || self.next_insert_id < from.next_insert_id
            || self.next_melodyne_id < from.next_melodyne_id;
        if differs {
            // Visibility and CC links survive undo. Never give their IDs to new objects.
            self.next_track_id = self.next_track_id.max(from.next_track_id);
            self.next_insert_id = self.next_insert_id.max(from.next_insert_id);
            self.melodyne_data = from.melodyne_data.clone();
            self.next_melodyne_id = self.next_melodyne_id.max(from.next_melodyne_id);
            self.hidden_tracks = from.hidden_tracks.clone();
            self.quantize = from.quantize.clone();
            self.ripple_edit = from.ripple_edit;
            self.record = from.record;
            self.cc_links = from.cc_links.clone();
            self.suspended_groups = from.suspended_groups.clone();
            self.groups_suspended = from.groups_suspended;
            self.scene_recall = from.scene_recall;
            self.show_lyrics = from.show_lyrics;
            self.onion = from.onion.clone();
            self.return_on_stop = from.return_on_stop;
            self.loop_follows_selection = from.loop_follows_selection;
        }
        differs
    }

    pub fn is_hidden(&self, id: TrackId) -> bool {
        self.hidden_tracks.contains(&id)
    }

    pub fn buses(&self) -> Vec<(TrackId, String, TrackKind)> {
        self.tracks
            .iter()
            .filter(|t| t.kind == TrackKind::FxBus)
            .map(|t| (t.id, t.name.clone(), t.kind))
            .collect()
    }

    /// FX channels in mixing order: each one after the FX channels that feed it.
    pub fn bus_mix_order(&self) -> Vec<TrackId> {
        let buses: Vec<&Track> = self
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::FxBus)
            .collect();
        let feeds = |from: &Track, to: TrackId| {
            from.id != to && from.output == TrackOutputRoute::Bus(to)
        };
        let mut order: Vec<TrackId> = Vec::with_capacity(buses.len());
        while order.len() < buses.len() {
            let ready = buses.iter().find(|b| {
                !order.contains(&b.id)
                    && !buses
                        .iter()
                        .any(|src| !order.contains(&src.id) && feeds(src, b.id))
            });
            match ready {
                Some(b) => order.push(b.id),
                // Routing loop: keep the remaining channels in console order
                None => order.extend(
                    buses
                        .iter()
                        .map(|b| b.id)
                        .filter(|id| !order.contains(id))
                        .collect::<Vec<_>>(),
                ),
            }
        }
        order
    }

    /// FX channels that stay audible while tracks are soloed, because a
    /// soloed track reaches them (send or output), like Studio One.
    pub fn solo_fed_buses(&self) -> HashSet<TrackId> {
        let mut fed = HashSet::new();
        let mut stack: Vec<TrackId> = Vec::new();
        for t in self.tracks.iter().filter(|t| t.solo) {
            stack.extend(t.sends.iter().filter(|s| s.enabled).map(|s| s.target_bus_id));
            if let TrackOutputRoute::Bus(b) = t.output {
                stack.push(b);
            }
        }
        while let Some(id) = stack.pop() {
            if !fed.insert(id) {
                continue;
            }
            if let Some(TrackOutputRoute::Bus(b)) = self.find_track(id).map(|t| t.output.clone()) {
                stack.push(b);
            }
        }
        fed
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
        session.adopt_instrument_inserts();
        Ok(session)
    }

    /// Delay the plugins add on the way to the main output, in samples: the longest
    /// path through a channel's active plugins, the FX channels it feeds (output or
    /// enabled send) and the main inserts. `latency` gives each plugin's own delay.
    pub fn plugin_latency_samples(&self, latency: impl Fn(InsertId) -> u32) -> u32 {
        let sum = |slots: &mut dyn Iterator<Item = &InsertSlot>| -> u32 {
            slots
                .filter(|i| i.is_running())
                .map(|i| latency(i.id))
                .sum()
        };
        // Event FX delay their event; the slowest one counts for its track
        let chain = |t: &Track| -> u32 {
            let event = t.clips.iter().map(|c| sum(&mut c.fx.iter())).max();
            sum(&mut t.plugin_slots()) + event.unwrap_or(0)
        };
        // From a channel's input to the main bus; None when it never gets there
        fn to_main(s: &Session, t: &Track, chain: &dyn Fn(&Track) -> u32, depth: u8) -> Option<u32> {
            if depth > 32 {
                return None; // routing loop
            }
            let via_bus = |id: TrackId| {
                s.tracks
                    .iter()
                    .find(|b| b.id == id && b.kind == TrackKind::FxBus)
                    .and_then(|b| to_main(s, b, chain, depth + 1))
            };
            let mut best = match t.output {
                TrackOutputRoute::Master => Some(0),
                TrackOutputRoute::Bus(id) => via_bus(id),
                TrackOutputRoute::None => None,
            };
            for send in t.sends.iter().filter(|sd| sd.enabled) {
                best = best.max(via_bus(send.target_bus_id));
            }
            best.map(|rest| chain(t) + rest)
        }
        let longest = self
            .tracks
            .iter()
            .filter_map(|t| to_main(self, t, &chain, 0))
            .max()
            .unwrap_or(0);
        longest + chain(&self.master)
    }

    /// The delay an offline render takes off its front, in samples: what every
    /// sounding track goes through on its way out. The engine does not delay the
    /// other tracks to match, so taking off more would make them early.
    pub fn common_latency_samples(&self, latency: impl Fn(InsertId) -> u32) -> u32 {
        let chain = |slots: &mut dyn Iterator<Item = &InsertSlot>| -> u32 {
            slots
                .filter(|i| i.is_running())
                .map(|i| latency(i.id))
                .sum()
        };
        let any_solo = self.tracks.iter().any(|t| t.solo);
        let path = |t: &Track| {
            let mut total = 0;
            let mut at = t;
            // Along the output routing (a loop ends the walk)
            for _ in 0..32 {
                total += chain(&mut at.plugin_slots());
                let TrackOutputRoute::Bus(id) = at.output else {
                    break;
                };
                let Some(bus) = self.find_track(id) else {
                    break;
                };
                at = bus;
            }
            total
        };
        let tracks = self
            .tracks
            .iter()
            .filter(|t| t.has_timeline() && !t.clips.is_empty())
            .filter(|t| if any_solo { t.solo } else { !t.mute })
            .map(path)
            .min();
        tracks.unwrap_or(0) + chain(&mut self.master.plugin_slots())
    }

    pub fn adopt_instrument_inserts(&mut self) {
        for t in &mut self.tracks {
            t.adopt_instrument_insert();
        }
    }
}

fn default_loop_end() -> f64 {
    4.0 * BEATS_PER_BAR
}

fn default_true() -> bool {
    true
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
            shared: None,
            content: ClipContent::Audio {
                path: PathBuf::from("x.wav"),
                offset_sec: 0.5,
            },
            quantized_by: 0.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fx: Vec::new(),
            melodyne: None,
            pattern: None,
            controls: Vec::new(),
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
            quantized_by: 0.0,
            home: None,
        };
        let part = Clip {
            id: 3,
            name: "p".into(),
            start: 0.0,
            length: 8.0,
            muted: false,
            shared: None,
            content: ClipContent::Midi {
                notes: vec![note(1.0), note(3.5), note(4.0), note(6.0)],
            },
            quantized_by: 0.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fx: Vec::new(),
            melodyne: None,
            pattern: None,
            controls: Vec::new(),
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
    fn new_song_is_empty_and_roundtrips() {
        let mut session = Session::new_song();
        assert!(session.tracks.is_empty());
        assert_eq!(session.display_name(), "Untitled");

        let inst = session.create_track("Inst 1", TrackKind::Instrument);
        let inst_id = inst.id;
        session.tracks.push(inst);
        let audio = session.create_track("Audio 1", TrackKind::Audio);
        assert!(!audio.monitor);
        session.tracks.push(audio);

        // JSON roundtrip check (with a part on the instrument track)
        let clip_id = session.alloc_clip_id();
        session.find_track_mut(inst_id).unwrap().clips.push(Clip {
            id: clip_id,
            name: "Part".into(),
            start: 4.0,
            length: 4.0,
            muted: false,
            shared: None,
            content: ClipContent::Midi {
                notes: vec![MidiNote {
                    pitch: 60,
                    start: 0.0,
                    length: 1.0,
                    velocity: 100,
                    quantized_by: 0.0,
                    home: None,
                }],
            },
            quantized_by: 0.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fx: Vec::new(),
            melodyne: None,
            pattern: None,
            controls: Vec::new(),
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

        session.file_path = Some(PathBuf::from(r"C:\songs\My Song.ldaw"));
        assert_eq!(session.display_name(), "My Song");
    }

    #[test]
    fn old_syncroom_bus_loads_as_fx_channel() {
        let mut session = Session::new_song();
        let bus = session.create_track("SYNCROOM", TrackKind::FxBus);
        session.tracks.push(bus);
        let json = serde_json::to_string(&session)
            .unwrap()
            .replace("\"FxBus\"", "\"SyncroomBus\"");
        assert!(json.contains("SyncroomBus"));
        let restored: Session = serde_json::from_str(&json).expect("old session loads");
        assert_eq!(restored.tracks[0].kind, TrackKind::FxBus);
        assert_eq!(restored.buses().len(), 1);
    }

    fn slot(id: InsertId, category: PluginCategory) -> InsertSlot {
        InsertSlot {
            id,
            plugin: PluginDescriptor {
                name: format!("P{}", id),
                vendor: String::new(),
                category,
                subcategories: String::new(),
                cid_hex: String::new(),
                path: PathBuf::new(),
                binary_path: PathBuf::new(),
                format: Default::default(),
            },
            enabled: true,
            state_hex: None,
            deactivated: false,
        }
    }

    #[test]
    fn undo_does_not_reuse_ids_referenced_by_settings() {
        let mut before = Session::new_song();
        let mut after = before.clone();
        let mut track = after.create_track("Original", TrackKind::Audio);
        let insert = after.alloc_insert_id();
        track.inserts.push(slot(insert, PluginCategory::Effect));
        let link = CcLink {
            channel: 0,
            cc: 7,
            track: track.id,
            target: ParamTarget::Plugin { insert, param: 1 },
        };
        after.tracks.push(track);
        after.hidden_tracks.push(link.track);
        after.cc_links.push(link);

        before.keep_settings(&after); // Undo
        after.keep_settings(&before); // Redo
        assert!(after.is_hidden(link.track));
        assert_eq!(after.cc_links, [link]);

        // Branch from the undone song instead of redoing.
        let new_track = before.create_track("Other", TrackKind::Audio);
        assert_ne!(new_track.id, link.track);
        assert!(!before.is_hidden(new_track.id));
        assert_ne!(before.alloc_insert_id(), insert);
    }

    #[test]
    fn inserts_move_past_several_slots() {
        let mut session = Session::new_song();
        let mut track = session.create_track("Audio", TrackKind::Audio);
        track.inserts = (1..=4).map(|id| slot(id, PluginCategory::Effect)).collect();
        session.tracks.push(track);
        let order = |s: &Session| s.tracks[0].inserts.iter().map(|i| i.id).collect::<Vec<_>>();
        session.move_insert(1, 3);
        assert_eq!(order(&session), [2, 3, 4, 1]);
        session.move_insert(4, -2);
        assert_eq!(order(&session), [4, 2, 3, 1]);
        session.move_insert(3, 5);
        assert_eq!(order(&session), [4, 2, 3, 1]);
    }

    #[test]
    fn unloaded_plugin_settings_reach_every_place_that_holds_the_plugin() {
        use std::collections::HashMap;
        let with = |id: InsertId, cid: &str| {
            let mut s = slot(id, PluginCategory::Effect);
            s.plugin.cid_hex = cid.to_string();
            s
        };
        let event = |id: ClipId, fx: InsertSlot| {
            let mut c = Clip::new(id, "e", ClipContent::Midi { notes: Vec::new() });
            c.fx = vec![fx];
            c
        };
        let mut session = Session::new_song();
        let mut track = session.create_track("t", TrackKind::Instrument);
        track.instrument = Some(with(1, "aa"));
        track.inserts = vec![with(2, "aa"), with(3, "aa")];
        track.clips = vec![event(10, with(4, "aa"))];
        track.layers = vec![Layer {
            id: 1,
            name: "take".into(),
            clips: vec![event(11, with(5, "aa"))],
        }];
        let id = track.id;
        session.tracks.push(track);
        session.master.inserts = vec![with(6, "aa")];
        session.scratch_pads.push(ScratchPad {
            id: 1,
            name: "pad".into(),
            parked: vec![(id, vec![event(12, with(7, "aa"))])],
        });
        let mut states: HashMap<InsertId, (String, String)> = [1, 2, 4, 5, 6, 7]
            .map(|i| (i, ("aa".to_string(), format!("0{i}"))))
            .into();
        // Undo handed id 3 out again: it was another plugin's
        states.insert(3, ("bb".to_string(), "03".to_string()));
        session.keep_plugin_states(&states);

        let t = &session.tracks[0];
        let state = |s: &InsertSlot| s.state_hex.clone();
        assert_eq!(state(t.instrument.as_ref().unwrap()).as_deref(), Some("01"));
        assert_eq!(state(&t.inserts[0]).as_deref(), Some("02"));
        assert_eq!(state(&t.inserts[1]), None);
        assert_eq!(state(&t.clips[0].fx[0]).as_deref(), Some("04"));
        assert_eq!(state(&t.layers[0].clips[0].fx[0]).as_deref(), Some("05"));
        assert_eq!(state(&session.master.inserts[0]).as_deref(), Some("06"));
        let parked = &session.scratch_pads[0].parked[0].1[0];
        assert_eq!(state(&parked.fx[0]).as_deref(), Some("07"));
    }

    #[test]
    fn old_instrument_inserts_move_to_the_instrument_slot() {
        let mut session = Session::new_song();
        let mut inst = session.create_track("Inst", TrackKind::Instrument);
        inst.inserts = vec![
            slot(1, PluginCategory::Instrument),
            slot(2, PluginCategory::Effect),
        ];
        session.tracks.push(inst);
        let mut audio = session.create_track("Audio", TrackKind::Audio);
        audio.inserts = vec![slot(3, PluginCategory::Instrument)];
        session.tracks.push(audio);

        // Saved before the slot and deactivation existed
        let json = serde_json::to_string(&session)
            .unwrap()
            .replace("\"instrument\":null,", "")
            .replace(",\"deactivated\":false", "");
        assert!(!json.contains("\"instrument\"") && !json.contains("deactivated"));
        let mut restored: Session = serde_json::from_str(&json).expect("old session loads");
        restored.adopt_instrument_inserts();

        let inst = &restored.tracks[0];
        assert_eq!(inst.instrument.as_ref().map(|i| i.id), Some(1));
        assert_eq!(inst.inserts.iter().map(|i| i.id).collect::<Vec<_>>(), vec![2]);
        assert_eq!(inst.plugin_slots().map(|i| i.id).collect::<Vec<_>>(), vec![1, 2]);
        assert!(inst.plugin_slots().all(|i| i.is_running()));
        // Only instrument tracks own an instrument slot
        assert!(restored.tracks[1].instrument.is_none());
        assert_eq!(restored.tracks[1].inserts.len(), 1);
    }

    #[test]
    fn plugin_latency_is_the_longest_path_to_main() {
        let mut session = Session::new_song();
        // Latency of insert N is N * 10 samples
        let lat = |id: InsertId| id as u32 * 10;
        assert_eq!(session.plugin_latency_samples(lat), 0, "empty song starts at 0");

        let mut verb = session.create_track("Verb", TrackKind::FxBus);
        verb.inserts = vec![slot(5, PluginCategory::Effect)]; // 50
        let verb_id = verb.id;
        session.tracks.push(verb);

        let mut inst = session.create_track("Inst", TrackKind::Instrument);
        inst.instrument = Some(slot(2, PluginCategory::Instrument)); // 20
        inst.inserts = vec![slot(1, PluginCategory::Effect)]; // 10
        session.tracks.push(inst);
        assert_eq!(session.plugin_latency_samples(lat), 50);

        let mut vox = session.create_track("Vox", TrackKind::Audio);
        vox.inserts = vec![slot(3, PluginCategory::Effect)]; // 30
        vox.sends.push(SendSlot {
            target_bus_id: verb_id,
            level_db: 0.0,
            enabled: true,
            pre_fader: false,
        });
        session.tracks.push(vox);
        // Vox -> Verb -> Main: 30 + 50
        assert_eq!(session.plugin_latency_samples(lat), 80);

        // Disabled plugins and sends add nothing
        session.tracks[2].sends[0].enabled = false;
        assert_eq!(session.plugin_latency_samples(lat), 50);
        session.tracks[0].inserts[0].enabled = false;
        assert_eq!(session.plugin_latency_samples(lat), 30);

        // A deactivated plugin is unloaded: no latency either
        session.tracks[1].inserts[0].deactivated = true;
        assert_eq!(session.plugin_latency_samples(lat), 30);
        session.tracks[2].inserts[0].deactivated = true;
        assert_eq!(session.plugin_latency_samples(lat), 20);
        session.tracks[1].inserts[0].deactivated = false;
        session.tracks[2].inserts[0].deactivated = false;

        // Main inserts come on top of the longest path
        session.master.inserts = vec![slot(4, PluginCategory::Effect)]; // 40
        assert_eq!(session.plugin_latency_samples(lat), 70);

        // A routing loop does not hang
        let verb = session.find_track_mut(verb_id).unwrap();
        verb.output = TrackOutputRoute::Bus(verb_id);
        session.tracks[2].sends[0].enabled = true;
        assert_eq!(session.plugin_latency_samples(lat), 70);
    }

    #[test]
    fn fx_channels_mix_after_their_sources_and_follow_solo() {
        let mut session = Session::new_song();
        // "Out" is listed first but is fed by "Verb": it must be mixed last
        let out = session.create_track("Out", TrackKind::FxBus);
        let out_id = out.id;
        session.tracks.push(out);
        let mut verb = session.create_track("Verb", TrackKind::FxBus);
        verb.output = TrackOutputRoute::Bus(out_id);
        let verb_id = verb.id;
        session.tracks.push(verb);
        let other = session.create_track("Other", TrackKind::FxBus);
        let other_id = other.id;
        session.tracks.push(other);
        let mut vox = session.create_track("Vox", TrackKind::Audio);
        vox.sends.push(SendSlot {
            target_bus_id: verb_id,
            level_db: 0.0,
            enabled: true,
            pre_fader: false,
        });
        vox.solo = true;
        session.tracks.push(vox);

        assert_eq!(session.bus_mix_order(), vec![verb_id, out_id, other_id]);
        let fed = session.solo_fed_buses();
        assert!(fed.contains(&verb_id) && fed.contains(&out_id));
        assert!(!fed.contains(&other_id));

        // A routing loop still mixes every channel once
        session.find_track_mut(out_id).unwrap().output = TrackOutputRoute::Bus(verb_id);
        let mut order = session.bus_mix_order();
        order.sort();
        assert_eq!(order, vec![out_id, verb_id, other_id]);
    }

    #[test]
    fn shared_copies_keep_the_same_notes() {
        let mut session = Session::new_song();
        let inst = session.create_track("Inst", TrackKind::Instrument);
        let tid = inst.id;
        session.tracks.push(inst);
        let id = session.alloc_clip_id();
        let note = MidiNote {
            pitch: 60,
            start: 0.0,
            length: 1.0,
            velocity: 100,
            quantized_by: 0.0,
            home: None,
        };
        session.find_track_mut(tid).unwrap().clips.push(Clip {
            id,
            name: "Part".into(),
            start: 0.0,
            length: 4.0,
            muted: false,
            shared: None,
            content: ClipContent::Midi { notes: vec![note] },
            quantized_by: 0.0,
            gain_db: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fx: Vec::new(),
            melodyne: None,
            pattern: None,
            controls: Vec::new(),
        });
        let copy = session.duplicate_events(&[id], true)[0];
        let copy2 = session.duplicate_events(&[copy], true)[0];
        assert_eq!(session.find_clip(copy2).unwrap().1.start, 8.0);

        // Edit the second copy: the original and the third follow
        if let ClipContent::Midi { notes } = &mut session.find_clip_mut(copy).unwrap().content {
            notes[0].pitch = 64;
        }
        session.sync_shared(copy);
        for c in [id, copy, copy2] {
            let ClipContent::Midi { notes } = &session.find_clip(c).unwrap().1.content else {
                panic!()
            };
            assert_eq!(notes[0].pitch, 64);
        }

        // A cut half is no longer shared; old songs load unshared
        let (l, r) = session.find_clip(id).unwrap().1.split(2.0, 120.0, 99).unwrap();
        assert!(l.shared.is_none() && r.shared.is_none());
        let json = serde_json::to_string(&session).unwrap();
        let restored: Session = serde_json::from_str(&json.replace("\"shared\":", "\"x\":")).unwrap();
        assert!(restored.find_clip(id).unwrap().1.shared.is_none());
    }

}
