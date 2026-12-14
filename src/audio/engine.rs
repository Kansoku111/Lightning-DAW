use crate::audio::media::{AudioData, AudioPool};
use crate::model::automation::{fader_norm_to_db, value_at, AutoMode, ParamTarget, Point};
use crate::model::controls::{self, Control, Lane};
use crate::model::render::event_level;
use crate::model::session::{
    db_to_linear, AudioConfig, AudioDriver, AudioInputRoute, ClipContent, ClipId, InsertId, Session, TrackId,
    TrackKind, TrackOutputRoute,
};
use crate::vst3_host::{MidiEvent, PluginInstance};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, SampleFormat, Stream, StreamConfig};
use crossbeam_channel::{bounded, Receiver, Sender};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn asio_drivers() -> Vec<String> {
    #[cfg(windows)]
    return super::asio::driver_names();
    #[cfg(not(windows))]
    Vec::new()
}

#[derive(Debug, Clone, Default)]
pub struct AudioDeviceLists {
    pub asio_drivers: Vec<String>,
    pub output_devices: Vec<String>,
    pub input_devices: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MeterLevels {
    pub peak_l: f32,
    pub peak_r: f32,
}

#[derive(Clone)]
struct TrackRuntime {
    id: TrackId,
    kind: TrackKind,
    input: AudioInputRoute,
    midi_input_enabled: bool,
    midi_channel: Option<u8>,
    output: TrackOutputRoute,
    input_gain: f32,
    volume: f32,
    pan: f32,
    mute: bool,
    solo: bool,
    /// FX channel reached by a soloed track: stays audible during solo
    solo_fed: bool,
    monitor: bool,
    arm: bool,
    inserts: Vec<(InsertId, bool)>,
    sends: Vec<(TrackId, f32, bool, bool)>,
    audio_clips: Vec<RtAudioClip>,
    /// Audio events that have Event FX or Melodyne
    fx_clips: Vec<RtAudioClip>,
    /// Sorted by start
    notes: Vec<RtNote>,
    /// Controller and bend values of the parts, in song positions, sorted
    controls: Vec<Control>,
    auto: RtAutomation,
}

/// The envelopes of a track that are being read.
#[derive(Clone, Default)]
struct RtAutomation {
    volume: Vec<Point>,
    pan: Vec<Point>,
    params: Vec<(InsertId, u32, Vec<Point>)>,
}

impl RtAutomation {
    /// Envelopes of `t`, without the ones whose control is being held.
    fn of(t: &crate::model::session::Track, held: &HeldParams) -> Self {
        let mut out = Self::default();
        if t.auto_mode == AutoMode::Off {
            return out;
        }
        for e in &t.automation {
            if e.points.is_empty() || held.contains(&(t.id, e.target)) {
                continue;
            }
            match e.target {
                ParamTarget::Volume => out.volume = e.points.clone(),
                ParamTarget::Pan => out.pan = e.points.clone(),
                ParamTarget::Plugin { insert, param } => {
                    out.params.push((insert, param, e.points.clone()))
                }
            }
        }
        out
    }

    /// Fader gain and pan at `beat`.
    fn mix(&self, volume: f32, pan: f32, beat: f64) -> (f32, f32) {
        (
            value_at(&self.volume, beat).map_or(volume, |v| db_to_linear(fader_norm_to_db(v))),
            value_at(&self.pan, beat).map_or(pan, |v| v * 2.0 - 1.0),
        )
    }
}

/// Parameters the user is holding: their envelopes wait.
pub type HeldParams = HashSet<(TrackId, ParamTarget)>;

#[derive(Clone)]
pub(crate) struct RtAudioClip {
    pub start: f64,
    pub end: f64,
    pub offset_sec: f64,
    pub data: Arc<AudioData>,
    /// Event volume
    pub gain: f32,
    /// Fades in beats
    pub fade_in: f64,
    pub fade_out: f64,
    /// Event FX and whether each runs
    pub fx: Vec<(InsertId, bool)>,
    /// Melodyne instance that plays the event instead of its file
    pub ara: Option<Arc<Mutex<PluginInstance>>>,
}

impl RtAudioClip {
    const RAMP: f64 = 64.0;

    fn level_at(&self, beat: f64) -> f32 {
        event_level(self.gain, self.fade_in, self.fade_out, self.start, self.end, beat)
    }

    /// Gain `rel` samples into the event: its volume and fades, short ramps at
    /// both ends and silence outside.
    fn shape_at(&self, rel: f64, samples_per_beat: f64) -> f32 {
        let length = (self.end - self.start) * samples_per_beat;
        if rel < 0.0 || rel >= length {
            return 0.0;
        }
        let ramp = (rel / Self::RAMP).min((length - rel) / Self::RAMP).clamp(0.0, 1.0) as f32;
        ramp * self.level_at(self.start + rel / samples_per_beat)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct RtNote {
    pub start: f64,
    pub end: f64,
    pub pitch: u8,
    pub velocity: f32,
}

struct MixerSnapshot {
    bpm: f32,
    /// Keep the output inside full scale (playback; a render must not clip)
    limit: bool,
    metronome_enabled: bool,
    metronome_gain: f32,
    any_solo: bool,
    loop_range: Option<(f64, f64)>,
    /// Offline only: stop feeding audio events here, before the effects tail.
    audio_frames: Option<usize>,
    tracks: Vec<TrackRuntime>,
    /// Indices into `tracks` of the FX channels, sources before targets
    bus_order: Vec<usize>,
    master: TrackRuntime,
}

/// Shortest note sent to a plugin, so a note-off never lands before its note-on.
const MIN_NOTE_BEATS: f64 = 1.0 / 64.0;

/// The Melodyne instances of the events that have one.
pub type AraPlayers = HashMap<ClipId, Arc<Mutex<PluginInstance>>>;

fn timeline_of(
    t: &crate::model::session::Track,
    pool: &mut AudioPool,
    ara: &AraPlayers,
) -> (Vec<RtAudioClip>, Vec<RtNote>, Vec<Control>) {
    let mut audio = Vec::new();
    let mut notes = Vec::new();
    let mut ctls = Vec::new();
    for clip in t.clips.iter().filter(|c| !c.muted && c.length > 0.0) {
        match &clip.content {
            ClipContent::Audio { path, offset_sec } => {
                if let Ok(data) = pool.load(path) {
                    audio.push(RtAudioClip {
                        start: clip.start,
                        end: clip.end(),
                        offset_sec: *offset_sec,
                        data,
                        gain: db_to_linear(clip.gain_db),
                        fade_in: clip.fade_in,
                        fade_out: clip.fade_out,
                        fx: clip.fx.iter().map(|i| (i.id, i.is_running())).collect(),
                        ara: clip.melodyne.and_then(|_| ara.get(&clip.id).cloned()),
                    });
                }
            }
            ClipContent::Midi { .. } => {
                ctls.extend(clip.played_controls().map(|c| Control { beat: clip.start + c.beat, ..*c }));
                let played = clip.played_notes();
                notes.reserve(played.len());
                for n in played.iter() {
                    let start = clip.start + n.start;
                    let end = (start + n.length).max(start + MIN_NOTE_BEATS);
                    notes.push(RtNote {
                        start,
                        end,
                        pitch: n.pitch.min(127),
                        velocity: (n.velocity.clamp(1, 127) as f32) / 127.0,
                    });
                }
            }
        }
    }
    notes.sort_by(|a, b| a.start.total_cmp(&b.start));
    controls::sort(&mut ctls);
    (audio, notes, ctls)
}

impl MixerSnapshot {
    fn from_session(
        s: &Session,
        pool: &mut AudioPool,
        held: &HeldParams,
        ara: &AraPlayers,
    ) -> Self {
        let any_solo = s.tracks.iter().any(|t| t.solo);
        let solo_fed = s.solo_fed_buses();
        let bus_order = s
            .bus_mix_order()
            .iter()
            .filter_map(|id| s.tracks.iter().position(|t| t.id == *id))
            .collect();
        let mut map_track = |t: &crate::model::session::Track| {
            let (audio_clips, notes, controls) = timeline_of(t, pool, ara);
            // Events that go through plugins of their own are rendered one by one
            let (fx_clips, audio_clips): (Vec<_>, Vec<_>) = audio_clips
                .into_iter()
                .partition(|c| !c.fx.is_empty() || c.ara.is_some());
            TrackRuntime {
                id: t.id,
                kind: t.kind,
                input: t.input,
                midi_input_enabled: t.midi_input_enabled,
                midi_channel: t.midi_channel,
                output: t.output.clone(),
                input_gain: db_to_linear(t.input_gain_db),
                volume: db_to_linear(t.volume_db),
                pan: t.pan,
                mute: t.mute,
                solo: t.solo,
                solo_fed: solo_fed.contains(&t.id),
                monitor: t.monitor,
                arm: t.arm,
                inserts: t.plugin_slots().map(|i| (i.id, i.is_running())).collect(),
                sends: t
                    .sends
                    .iter()
                    .map(|sd| {
                        (
                            sd.target_bus_id,
                            db_to_linear(sd.level_db),
                            sd.enabled,
                            sd.pre_fader,
                        )
                    })
                    .collect(),
                fx_clips,
                audio_clips,
                notes,
                controls,
                auto: RtAutomation::of(t, held),
            }
        };

        Self {
            limit: true,
            audio_frames: None,
            bpm: s.bpm.clamp(30.0, 300.0),
            metronome_enabled: s.metronome_enabled,
            metronome_gain: db_to_linear(s.metronome_volume_db),
            any_solo,
            loop_range: (s.loop_enabled && s.loop_end - s.loop_start >= 0.25)
                .then_some((s.loop_start.max(0.0), s.loop_end)),
            tracks: s.tracks.iter().map(&mut map_track).collect(),
            bus_order,
            master: map_track(&s.master),
        }
    }
}

/// Part of an audio block that maps to one continuous stretch of song time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Segment {
    /// Offset inside the block
    pub off: usize,
    pub len: usize,
    /// Song position (beats) of the first frame
    pub beat: f64,
    /// The playhead jumped back to the loop start right before this segment
    pub wrapped: bool,
    /// Exclusive MIDI boundary when the loop ends partway through the last sample.
    pub loop_end: Option<f64>,
}

impl Segment {
    fn midi_end(&self, samples_per_beat: f64) -> f64 {
        self.loop_end.unwrap_or(self.beat + self.len as f64 / samples_per_beat)
    }
}

pub(crate) const MAX_SEGMENTS: usize = 8;

/// Splits a block wherever the playhead wraps at the loop end.
/// Returns the number of segments and the song position after the block.
#[cfg(test)]
pub(crate) fn plan_segments(
    pos: f64,
    frames: usize,
    samples_per_beat: f64,
    loop_range: Option<(f64, f64)>,
    out: &mut [Segment; MAX_SEGMENTS],
) -> (usize, f64) {
    plan_segments_from(pos, false, frames, samples_per_beat, loop_range, out).0
}

/// Like `plan_segments`, but `wrapped_in` marks the first segment as just wrapped
/// (the previous block ended exactly on the loop end). Also returns whether this
/// block ends exactly on the loop end, so the next block starts wrapped.
pub(crate) fn plan_segments_from(
    pos: f64,
    wrapped_in: bool,
    frames: usize,
    samples_per_beat: f64,
    loop_range: Option<(f64, f64)>,
    out: &mut [Segment; MAX_SEGMENTS],
) -> ((usize, f64), bool) {
    let mut n = 0;
    let mut off = 0;
    let mut beat = pos;
    let mut wrapped = wrapped_in;
    let mut wrap_pending = false;
    while off < frames && n < MAX_SEGMENTS {
        let remain = frames - off;
        if let Some((ls, le)) = loop_range {
            if beat < le {
                let to_end = ((le - beat) * samples_per_beat).ceil().max(1.0) as usize;
                if to_end <= remain {
                    out[n] = Segment {
                        off,
                        len: to_end,
                        beat,
                        wrapped,
                        loop_end: Some(le),
                    };
                    n += 1;
                    off += to_end;
                    beat = ls;
                    wrapped = true;
                    wrap_pending = off == frames;
                    continue;
                }
            }
        }
        out[n] = Segment {
            off,
            len: remain,
            beat,
            wrapped,
            loop_end: None,
        };
        n += 1;
        beat += remain as f64 / samples_per_beat;
        off = frames;
    }
    ((n, beat), wrap_pending)
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct HeldNote {
    pub pitch: u8,
    pub start: f64,
    pub end: f64,
}

/// After the parts changed: held notes that still exist take their new end,
/// notes that were removed are released now (offset 0).
pub(crate) fn reconcile_held(notes: &[RtNote], held: &mut Vec<HeldNote>, out: &mut Vec<(u32, MidiEvent)>) {
    held.retain_mut(|h| {
        let first = notes.partition_point(|n| n.start < h.start - 1e-9);
        let found = notes[first..]
            .iter()
            .take_while(|n| n.start <= h.start + 1e-9)
            .find(|n| n.pitch == h.pitch);
        match found {
            Some(n) => {
                h.end = n.end;
                true
            }
            None => {
                out.push((0, note_off(h.pitch)));
                false
            }
        }
    });
}

/// Notes a plugin has actually received, so a note-off is never lost when the
/// plugin is skipped for a block (bypassed, or busy on the UI thread).
#[derive(Default)]
pub(crate) struct InsertMidiState {
    sounding: [u128; 16],
    pending_off: Vec<(u8, u8)>,
}

impl InsertMidiState {
    fn bit(note: u8) -> u128 {
        1u128 << (note & 0x7F)
    }

    /// Releases that were held back while the plugin was skipped.
    pub fn take_pending(&mut self, out: &mut Vec<(u32, MidiEvent)>) {
        for (channel, note) in self.pending_off.drain(..) {
            out.push((
                0,
                MidiEvent::NoteOff {
                    channel,
                    note,
                    velocity: 0.0,
                },
            ));
        }
    }

    /// The plugin processed these events.
    pub fn delivered(&mut self, events: &[(u32, MidiEvent)]) {
        for (_, ev) in events {
            match *ev {
                MidiEvent::NoteOn { channel, note, .. } => {
                    self.sounding[(channel & 15) as usize] |= Self::bit(note)
                }
                MidiEvent::NoteOff { channel, note, .. } => {
                    self.sounding[(channel & 15) as usize] &= !Self::bit(note)
                }
                _ => {}
            }
        }
    }

    /// All Notes Off: releases what the plugin holds, and the pedal.
    pub fn release_all(&mut self, out: &mut Vec<(u32, MidiEvent)>) {
        for (channel, held) in self.sounding.iter_mut().enumerate() {
            while *held != 0 {
                let note = held.trailing_zeros() as u8;
                *held &= *held - 1;
                out.push((
                    0,
                    MidiEvent::NoteOff {
                        channel: channel as u8,
                        note,
                        velocity: 0.0,
                    },
                ));
            }
        }
        // Sustain, All Sound Off, All Notes Off
        for cc in [64, 120, 123] {
            out.push((
                0,
                MidiEvent::ControlChange {
                    channel: 0,
                    cc,
                    value: 0.0,
                },
            ));
        }
    }

    /// The plugin was skipped: keep the note-offs it still needs.
    pub fn skipped(&mut self, events: &[(u32, MidiEvent)]) {
        for (_, ev) in events {
            if let MidiEvent::NoteOff { channel, note, .. } = *ev {
                let ch = (channel & 15) as usize;
                if self.sounding[ch] & Self::bit(note) != 0 {
                    self.sounding[ch] &= !Self::bit(note);
                    if self.pending_off.len() < 256 {
                        self.pending_off.push((channel, note));
                    }
                }
            }
        }
    }
}

fn note_off(pitch: u8) -> MidiEvent {
    MidiEvent::NoteOff {
        channel: 0,
        note: pitch,
        velocity: 0.0,
    }
}

/// Note-on / note-off events of a part for one segment, with block offsets.
pub(crate) fn note_events_for_segment(
    notes: &[RtNote],
    seg: &Segment,
    samples_per_beat: f64,
    held: &mut Vec<HeldNote>,
    out: &mut Vec<(u32, MidiEvent)>,
) {
    if seg.len == 0 {
        return;
    }
    if seg.wrapped {
        for h in held.drain(..) {
            out.push((seg.off as u32, note_off(h.pitch)));
        }
    }
    let b0 = seg.beat;
    let b1 = seg.midi_end(samples_per_beat);
    let to_offset = |beat: f64| -> u32 {
        let rel = (((beat - b0) * samples_per_beat).max(0.0) as usize).min(seg.len - 1);
        (seg.off + rel) as u32
    };
    let first = notes.partition_point(|n| n.start < b0);
    for n in &notes[first..] {
        if n.start >= b1 {
            break;
        }
        out.push((
            to_offset(n.start),
            MidiEvent::NoteOn {
                channel: 0,
                note: n.pitch,
                velocity: n.velocity,
            },
        ));
        held.push(HeldNote {
            pitch: n.pitch,
            start: n.start,
            end: n.end,
        });
    }
    held.retain(|h| {
        if h.end < b1 {
            out.push((to_offset(h.end), note_off(h.pitch)));
            false
        } else {
            true
        }
    });
}

fn control_event(lane: Lane, value: i32) -> MidiEvent {
    let value_n = lane.normalized(value);
    match lane {
        Lane::Cc(cc) => MidiEvent::ControlChange { channel: 0, cc, value: value_n },
        Lane::Bend => MidiEvent::PitchBend { channel: 0, value: value_n },
    }
}

/// Controller and bend events of a part for one segment. Where playback
/// started or went back (`chase`, or the loop start), the values in force
/// there are sent first.
pub(crate) fn control_events_for_segment(
    ctls: &[Control],
    seg: &Segment,
    samples_per_beat: f64,
    chase: bool,
    out: &mut Vec<(u32, MidiEvent)>,
) {
    if seg.len == 0 || ctls.is_empty() {
        return;
    }
    if chase || seg.wrapped {
        for (lane, value) in controls::chase(ctls, seg.beat) {
            out.push((seg.off as u32, control_event(lane, value)));
        }
    }
    let b0 = seg.beat;
    let b1 = seg.midi_end(samples_per_beat);
    let first = ctls.partition_point(|c| c.beat < b0 - 1e-9);
    for c in ctls[first..].iter().take_while(|c| c.beat < b1) {
        let rel = (((c.beat - b0) * samples_per_beat).max(0.0) as usize).min(seg.len - 1);
        out.push(((seg.off + rel) as u32, control_event(c.lane, c.value)));
    }
}

/// Mixes the audio events of a track into the block for one segment.
pub(crate) fn render_audio_clips(
    clips: &[RtAudioClip],
    seg: &Segment,
    samples_per_beat: f64,
    sample_rate: f64,
    out_l: &mut [f32],
    out_r: &mut [f32],
) {
    const FADE: f64 = RtAudioClip::RAMP;
    let b0 = seg.beat;
    let b1 = b0 + seg.len as f64 / samples_per_beat;
    let seg_start = b0 * samples_per_beat;
    for c in clips {
        if c.end <= b0 || c.start >= b1 {
            continue;
        }
        let clip_start = c.start * samples_per_beat;
        let clip_len = (c.end - c.start) * samples_per_beat;
        let i0 = ((clip_start - seg_start).ceil().max(0.0) as usize).min(seg.len);
        let i1 = ((clip_start + clip_len - seg_start).ceil().max(0.0) as usize).min(seg.len);
        let ratio = c.data.sample_rate as f64 / sample_rate;
        let src_offset = c.offset_sec * c.data.sample_rate as f64;
        if i0 >= i1 {
            continue;
        }
        // All four ramps are monotone. Test the outermost samples with the
        // same arithmetic as the per-sample path, including fractional starts.
        let first = seg_start + i0 as f64 - clip_start;
        let last = seg_start + (i1 - 1) as f64 - clip_start;
        let steady = first >= FADE
            && clip_len - last >= FADE
            && (c.fade_in <= 0.0 || (c.start + first / samples_per_beat) - c.start >= c.fade_in)
            && (c.fade_out <= 0.0 || c.end - (c.start + last / samples_per_beat) >= c.fade_out);
        for i in i0..i1 {
            let rel = seg_start + i as f64 - clip_start;
            let (l, r) = c.data.sample_at(src_offset + rel * ratio);
            let level = if steady {
                c.gain
            } else {
                let fade = ((rel / FADE).min((clip_len - rel) / FADE)).clamp(0.0, 1.0) as f32;
                fade * c.level_at(c.start + rel / samples_per_beat)
            };
            out_l[seg.off + i] += l * level;
            out_r[seg.off + i] += r * level;
        }
    }
}

/// A Melodyne event in a block: its plugin renders it from the song position,
/// the host adds the event's volume and fades. While the transport stands still
/// only what is auditioned in the editor comes out.
fn render_ara_clip(
    clip: &RtAudioClip,
    instance: &mut PluginInstance,
    segs: &[Segment],
    cursor: f64,
    samples_per_beat: f64,
    bpm: f64,
    out_l: &mut [f32],
    out_r: &mut [f32],
) {
    if segs.is_empty() {
        let at = (cursor * samples_per_beat).round() as i64;
        instance.process_ara(out_l, out_r, bpm, at, cursor, false);
        return;
    }
    for seg in segs {
        if seg.len == 0 {
            continue;
        }
        let range = seg.off..seg.off + seg.len;
        let at = (seg.beat * samples_per_beat).round() as i64;
        let (l, r) = (&mut out_l[range.clone()], &mut out_r[range]);
        instance.process_ara(l, r, bpm, at, seg.beat, true);
        let first = (seg.beat - clip.start) * samples_per_beat;
        for (i, (l, r)) in l.iter_mut().zip(r).enumerate() {
            let level = clip.shape_at(first + i as f64, samples_per_beat);
            *l *= level;
            *r *= level;
        }
    }
}

/// Metronome click generator.
struct Metro {
    phase: f32,
    since: f64,
    index: u32,
}

impl Metro {
    fn trigger(&mut self, index: u32) {
        self.phase = 0.0;
        self.since = 0.0;
        self.index = index;
    }

    #[inline]
    fn tick(&mut self, sample_rate: f32, click_len: f64, gain: f32) -> f32 {
        let mut v = 0.0;
        if self.since < click_len {
            let freq = if self.index.is_multiple_of(4) { 1200.0_f32 } else { 800.0_f32 };
            let env = (1.0 - (self.since / click_len) as f32).powi(2);
            v = (self.phase * std::f32::consts::TAU).sin() * env * gain;
            self.phase = (self.phase + freq / sample_rate) % 1.0;
        }
        self.since += 1.0;
        v
    }
}

/// Renders a block of this many frames into the left and right buffers.
type BlockRender = Box<dyn FnMut(usize, &mut [f32], &mut [f32])>;

/// An offline render in progress: `step` does a slice of it at a time, so the
/// app can show how far it is.
pub struct OfflineRender {
    render: BlockRender,
    left: Vec<f32>,
    right: Vec<f32>,
    done: usize,
    latency: usize,
    sample_rate: u32,
    block: usize,
    used: Vec<Arc<Mutex<PluginInstance>>>,
    _retired: Receiver<Arc<MixerSnapshot>>,
}

impl OfflineRender {
    /// Renders for about `budget`; true when everything is done.
    pub fn step(&mut self, budget: Duration) -> bool {
        const BLOCK: usize = 512;
        let started = Instant::now();
        while self.done < self.left.len() {
            let to = (self.done + BLOCK).min(self.left.len());
            let (l, r) = (&mut self.left[self.done..to], &mut self.right[self.done..to]);
            (self.render)(to - self.done, l, r);
            self.done = to;
            if started.elapsed() >= budget {
                break;
            }
        }
        self.done >= self.left.len()
    }

    /// 0 to 1.
    pub fn progress(&self) -> f32 {
        self.done as f32 / self.left.len().max(1) as f32
    }

    pub fn finish(mut self) -> AudioData {
        let mut left = std::mem::take(&mut self.left);
        let mut right = std::mem::take(&mut self.right);
        let latency = self.latency.min(left.len());
        left.drain(..latency);
        right.drain(..latency);
        AudioData::from_channels(self.sample_rate, left, right)
    }
}

impl Drop for OfflineRender {
    fn drop(&mut self) {
        // Nothing of the render may ring into what is played next
        for inst in &self.used {
            inst.lock().reconfigure(self.sample_rate, self.block);
        }
    }
}

/// Material captured while recording; `beat` is the song position of the block start.
pub enum RecMsg {
    /// The loop started over: from here on it is the next take
    Round { pass: u32 },
    Midi {
        track: TrackId,
        pass: u32,
        beat: f64,
        event: MidiEvent,
    },
    Audio {
        track: TrackId,
        pass: u32,
        beat: f64,
        /// Frames recorded before this block (a gap means blocks were lost)
        frame: u64,
        /// Interleaved stereo
        samples: Vec<f32>,
    },
}

/// A note played without recording (Retrospective Record keeps them).
#[derive(Clone, Copy, Debug)]
pub struct RetroEvent {
    pub track: TrackId,
    /// Changes whenever playback starts or stops
    pub run: u32,
    pub playing: bool,
    /// Song position, meaningful while playing
    pub beat: f64,
    /// Time of the audio clock
    pub seconds: f64,
    pub event: MidiEvent,
}

// Record pass, handed between the UI and the audio thread
const REC_IDLE: u8 = 0;
/// UI asked to record; the audio thread has not started yet
const REC_ARMED: u8 = 1;
const REC_RUNNING: u8 = 2;
/// UI asked to stop; the audio thread still has to close the take
const REC_STOPPING: u8 = 3;
/// Everything of the take has been sent; `rec_frames` holds its length
const REC_CLOSED: u8 = 4;

/// Play state shared between the UI and the audio thread. Positions are in beats.
struct TransportShared {
    playing: AtomicBool,
    rec_state: AtomicU8,
    rec_frames: AtomicU64,
    pos_bits: AtomicU64,
    locate_bits: AtomicU64,
    /// Count-in beats to play before the song starts (taken by the audio thread)
    count_in_bits: AtomicU64,
    /// The record pass goes round the loop, one take per round
    record_loops: AtomicBool,
    all_notes_off: AtomicBool,
    /// Peak of the input device, left and right
    input_peak_bits: [AtomicU32; 2],
}

const NO_LOCATE: u64 = u64::MAX;

impl TransportShared {
    fn new(playing: bool, position: f64) -> Self {
        Self {
            playing: AtomicBool::new(playing),
            rec_state: AtomicU8::new(REC_IDLE),
            rec_frames: AtomicU64::new(0),
            pos_bits: AtomicU64::new(position.to_bits()),
            locate_bits: AtomicU64::new(NO_LOCATE),
            count_in_bits: AtomicU64::new(0),
            record_loops: AtomicBool::new(false),
            all_notes_off: AtomicBool::new(false),
            input_peak_bits: [AtomicU32::new(0), AtomicU32::new(0)],
        }
    }
}

pub type PluginRegistry = Arc<Mutex<HashMap<InsertId, Arc<Mutex<PluginInstance>>>>>;

#[inline]
fn sanitize_sample(v: f32, limit: bool) -> f32 {
    if !v.is_finite() {
        0.0
    } else if limit {
        v.clamp(-1.0, 1.0)
    } else {
        v
    }
}

#[inline]
fn pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    let l = if p > 0.0 { 1.0 - p } else { 1.0 };
    let r = if p < 0.0 { 1.0 + p } else { 1.0 };
    (l, r)
}

/// Apply a constant fader and measure the peak. Independent accumulators
/// let the compiler process adjacent samples together, without changing how
/// f32::max ignores NaNs from plugins.
fn gain_and_peak(samples: &mut [f32], gain: f32) -> f32 {
    let mut peaks = [0.0_f32; 4];
    let (chunks, tail) = samples.as_chunks_mut::<4>();
    for chunk in chunks {
        for (s, peak) in chunk.iter_mut().zip(&mut peaks) {
            *s *= gain;
            *peak = peak.max(s.abs());
        }
    }
    let mut peak = peaks.into_iter().fold(0.0_f32, f32::max);
    for s in tail {
        *s *= gain;
        peak = peak.max(s.abs());
    }
    peak
}

/// What a renderer reads and writes: the live stream's, or those of an
/// offline render.
struct RenderIo {
    snapshot_ref: Arc<Mutex<Arc<MixerSnapshot>>>,
    snap_ver_ref: Arc<AtomicU64>,
    plugins_ref: PluginRegistry,
    plug_ver_ref: Arc<AtomicU64>,
    meters_ref: Arc<Mutex<HashMap<TrackId, MeterLevels>>>,
    cpu_ref: Arc<AtomicU32>,
    in_rx: Receiver<Vec<f32>>,
    midi_rx: Receiver<MidiEvent>,
    preview_rx: Receiver<(TrackId, MidiEvent)>,
    transport: Arc<TransportShared>,
    retired_tx: Sender<Arc<MixerSnapshot>>,
    rec_tx: Sender<RecMsg>,
    retro_tx: Sender<RetroEvent>,
}

/// The mixer: each call plays the next block of the song.
fn make_renderer(
    io: RenderIo,
    sample_rate: u32,
) -> impl FnMut(usize, &mut [f32], &mut [f32]) + Send + 'static {
    let RenderIo {
        snapshot_ref,
        snap_ver_ref,
        plugins_ref,
        plug_ver_ref,
        meters_ref,
        cpu_ref,
        in_rx,
        midi_rx,
        preview_rx,
        transport,
        retired_tx,
        rec_tx,
        retro_tx,
    } = io;

    // Version-gated cached snapshot & plugin map: ZERO lock/clone overhead on steady-state blocks
    let mut cached_snap: Arc<MixerSnapshot> = snapshot_ref.lock().clone();
    let mut last_snap_ver = snap_ver_ref.load(Ordering::Acquire);
    let mut cached_plugins: HashMap<InsertId, Arc<Mutex<PluginInstance>>> =
        plugins_ref.lock().clone();
    let mut last_plug_ver = plug_ver_ref.load(Ordering::Acquire);
    let mut prev_gains: HashMap<TrackId, (f32, f32)> = HashMap::with_capacity(16);
    // Automated plugin parameters as last sent
    let mut sent_params: HashMap<(InsertId, u32), f32> = HashMap::with_capacity(64);

    let mut sample_pos: i64 = 0;
    let mut metro = Metro {
        phase: 0.0,
        since: 0.0,
        index: 0,
    };
    let mut free_beat_samples: f64 = 0.0;
    let mut was_playing = false;
    // Playback started or jumped: send the controller values in force there
    let mut chase_pending = false;
    let mut rec_frame: u64 = 0;
    let mut rec_pass: u32 = 0;
    // Frames of the running count-in: all of it, and the part already played
    let (mut count_total, mut count_done) = (0usize, 0usize);
    let mut run: u32 = 0;
    let mut wrap_carry = false;
    let mut held_reconcile = false;
    let mut ins_midi: HashMap<InsertId, InsertMidiState> = HashMap::with_capacity(32);
    let mut ins_events: Vec<(u32, MidiEvent)> = Vec::with_capacity(512);
    let mut segs = [Segment::default(); MAX_SEGMENTS];
    let mut held_notes: HashMap<TrackId, Vec<HeldNote>> = HashMap::with_capacity(16);
    let mut preview_batch: Vec<(TrackId, MidiEvent)> = Vec::with_capacity(32);
    let mut input_carry: Vec<f32> = Vec::with_capacity(4096);
    let mut smoothed_cpu: f32 = 0.0;

    let mut work_l: Vec<f32> = Vec::with_capacity(2048);
    let mut work_r: Vec<f32> = Vec::with_capacity(2048);
    let mut fx_l: Vec<f32> = Vec::with_capacity(2048);
    let mut fx_r: Vec<f32> = Vec::with_capacity(2048);
    let mut master_l: Vec<f32> = Vec::with_capacity(2048);
    let mut master_r: Vec<f32> = Vec::with_capacity(2048);
    let mut bus_bufs: HashMap<TrackId, (Vec<f32>, Vec<f32>)> = HashMap::new();
    let mut midi_batch: Vec<MidiEvent> = Vec::with_capacity(64);
    let mut filtered_midi: Vec<(u32, MidiEvent)> = Vec::with_capacity(256);
    let mut frame_meters: HashMap<TrackId, MeterLevels> = HashMap::with_capacity(16);

    move |frames: usize, out_l: &mut [f32], out_r: &mut [f32]| {
        let t0 = Instant::now();

        while let Ok(pkt) = in_rx.try_recv() {
            if input_carry.len() < frames * 8 {
                input_carry.extend_from_slice(&pkt);
            }
        }

        midi_batch.clear();
        while let Ok(ev) = midi_rx.try_recv() {
            midi_batch.push(ev);
        }
        preview_batch.clear();
        while let Ok(ev) = preview_rx.try_recv() {
            if preview_batch.len() < preview_batch.capacity() {
                preview_batch.push(ev);
            }
        }

        let cur_snap_ver = snap_ver_ref.load(Ordering::Acquire);
        if cur_snap_ver != last_snap_ver {
            if let Some(guard) = snapshot_ref.try_lock() {
                let fresh = Arc::clone(&guard);
                drop(guard);
                let old = std::mem::replace(&mut cached_snap, fresh);
                let _ = retired_tx.try_send(old);
                last_snap_ver = cur_snap_ver;
                // A released control may have moved its parameter
                sent_params.clear();
                held_reconcile = true;
            }
        }
        let cur_plug_ver = plug_ver_ref.load(Ordering::Acquire);
        if cur_plug_ver != last_plug_ver {
            if let Some(guard) = plugins_ref.try_lock() {
                cached_plugins = guard.clone();
                last_plug_ver = cur_plug_ver;
            }
        }
        let snap: &MixerSnapshot = &cached_snap;

        // Transport
        let samples_per_beat = sample_rate as f64 * 60.0 / snap.bpm as f64;
        let mut flush_notes = false;
        // Read first: what the UI stored before starting is then visible too
        let playing = transport.playing.load(Ordering::Acquire);
        let panic = transport.all_notes_off.swap(false, Ordering::AcqRel);
        flush_notes |= panic;
        let locate = transport.locate_bits.swap(NO_LOCATE, Ordering::AcqRel);
        if locate != NO_LOCATE {
            transport.pos_bits.store(locate, Ordering::Release);
            flush_notes = true;
            wrap_carry = false;
            chase_pending = true;
        }
        if playing && !was_playing {
            chase_pending = true;
        }
        if was_playing && !playing {
            flush_notes = true;
        }
        if was_playing != playing {
            run = run.wrapping_add(1);
        }
        was_playing = playing;
        if playing {
            let beats = f64::from_bits(transport.count_in_bits.swap(0, Ordering::AcqRel));
            if beats > 0.0 {
                (count_total, count_done) = ((beats * samples_per_beat).round() as usize, 0);
            }
        } else {
            (count_total, count_done) = (0, 0);
        }
        // Frames at the start of this block that still belong to the count-in
        let cin = count_total.saturating_sub(count_done).min(frames);
        let mut rec_state = transport.rec_state.load(Ordering::Acquire);
        if rec_state == REC_ARMED
            && playing
            && cin < frames
            && transport
                .rec_state
                .compare_exchange(REC_ARMED, REC_RUNNING, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
        {
            rec_state = REC_RUNNING;
            rec_frame = 0;
            rec_pass = 0;
        }
        if rec_state == REC_STOPPING || (rec_state == REC_RUNNING && !playing) {
            // Every block of the take was sent before this point
            transport.rec_frames.store(rec_frame, Ordering::Release);
            transport.rec_state.store(REC_CLOSED, Ordering::Release);
            rec_state = REC_CLOSED;
        }
        let recording = playing && rec_state == REC_RUNNING;
        let block_pos = f64::from_bits(transport.pos_bits.load(Ordering::Acquire));
        let (seg_count, next_pos) = if playing && cin < frames {
            // A punch recording runs straight through, past the loop end
            let straight = recording && !transport.record_loops.load(Ordering::Relaxed);
            let loop_range = if straight { None } else { snap.loop_range };
            let (planned, carry) = plan_segments_from(
                block_pos,
                wrap_carry,
                frames - cin,
                samples_per_beat,
                loop_range,
                &mut segs,
            );
            wrap_carry = carry;
            for seg in &mut segs[..planned.0] {
                seg.off += cin;
            }
            planned
        } else {
            if !playing {
                wrap_carry = false;
            }
            (0, block_pos)
        };
        let segs = &segs[..seg_count];
        // Offline playback never loops. Shorten only its source segment, not
        // MIDI or plugin processing. Keep a zero-length segment during the tail
        // so ARA does not switch to stopped-transport auditioning.
        let source;
        let audio_segs = if let (Some(end), [seg]) = (snap.audio_frames, segs) {
            source = Segment { len: seg.len.min(end.saturating_sub(sample_pos as usize)), ..*seg };
            std::slice::from_ref(&source)
        } else {
            segs
        };
        let rounds = segs.iter().filter(|s| s.wrapped).count() as u32;
        if recording {
            for k in 1..=rounds {
                let _ = rec_tx.try_send(RecMsg::Round { pass: rec_pass + k });
            }
        }
        // Take that notes arriving with this block belong to
        let note_pass = rec_pass + segs.first().is_some_and(|s| s.wrapped) as u32;
        let (plugin_pos, plugin_ppq) = if playing && cin < frames {
            ((block_pos * samples_per_beat) as i64, Some(block_pos))
        } else {
            (sample_pos, None)
        };
        // Automation: where this block ends, or the cursor while stopped
        let auto_beat = if playing && cin < frames {
            block_pos + (frames - cin) as f64 / samples_per_beat
        } else {
            block_pos
        };
        for (insert, param, points) in snap.tracks.iter().flat_map(|t| &t.auto.params) {
            let Some(value) = value_at(points, auto_beat) else {
                continue;
            };
            if sent_params.get(&(*insert, *param)) == Some(&value) {
                continue;
            }
            if let Some(mut inst) = cached_plugins.get(insert).and_then(|i| i.try_lock()) {
                inst.queue_param(*param, value);
                sent_params.insert((*insert, *param), value);
            }
        }

        work_l.resize(frames, 0.0);
        work_r.resize(frames, 0.0);
        master_l.resize(frames, 0.0);
        master_r.resize(frames, 0.0);
        master_l.fill(0.0);
        master_r.fill(0.0);
        frame_meters.clear();

        for tr in &snap.tracks {
            if tr.kind == TrackKind::FxBus {
                let entry = bus_bufs
                    .entry(tr.id)
                    .or_insert_with(|| (vec![0.0; frames], vec![0.0; frames]));
                entry.0.resize(frames, 0.0);
                entry.1.resize(frames, 0.0);
                entry.0.fill(0.0);
                entry.1.fill(0.0);
            }
        }

        // Pass 1: Audio & Instrument tracks
        for tr in &snap.tracks {
            if matches!(tr.kind, TrackKind::FxBus | TrackKind::Master) {
                continue;
            }
            work_l.fill(0.0);
            work_r.fill(0.0);

            let record_input = recording && tr.arm && tr.kind == TrackKind::Audio;
            if tr.kind == TrackKind::Audio && (tr.monitor || record_input) {
                let avail_frames = input_carry.len() / 2;
                let n = frames.min(avail_frames);
                match tr.input {
                    AudioInputRoute::StereoPair(_) => {
                        for i in 0..n {
                            work_l[i] = input_carry[i * 2];
                            work_r[i] = input_carry[i * 2 + 1];
                        }
                    }
                    AudioInputRoute::Mono(ch) => {
                        let ch_off = ch % 2;
                        for i in 0..n {
                            let s = input_carry[i * 2 + ch_off];
                            work_l[i] = s;
                            work_r[i] = s;
                        }
                    }
                    AudioInputRoute::None => {}
                }
                if record_input {
                    // Raw input (before the channel gain), like a recorder
                    let mut pass = rec_pass;
                    for seg in segs {
                        pass += seg.wrapped as u32;
                        let mut take = Vec::with_capacity(seg.len * 2);
                        for i in seg.off..seg.off + seg.len {
                            take.push(work_l[i]);
                            take.push(work_r[i]);
                        }
                        let _ = rec_tx.try_send(RecMsg::Audio {
                            track: tr.id,
                            pass,
                            beat: seg.beat,
                            frame: rec_frame + (seg.off - cin) as u64,
                            samples: take,
                        });
                    }
                }
                let g = if tr.monitor { tr.input_gain } else { 0.0 };
                for i in 0..frames {
                    work_l[i] *= g;
                    work_r[i] *= g;
                }
            }

            if tr.kind == TrackKind::Audio {
                for seg in audio_segs {
                    render_audio_clips(
                        &tr.audio_clips,
                        seg,
                        samples_per_beat,
                        sample_rate as f64,
                        &mut work_l,
                        &mut work_r,
                    );
                }
            }
            // Event FX: each event alone through its own effects, which keep
            // running afterwards so their tails ring out
            for clip in &tr.fx_clips {
                fx_l.clear();
                fx_l.resize(frames, 0.0);
                fx_r.clear();
                fx_r.resize(frames, 0.0);
                if let Some(ara) = &clip.ara {
                    if let Some(mut instance) = ara.try_lock() {
                        render_ara_clip(
                            clip,
                            &mut instance,
                            audio_segs,
                            block_pos,
                            samples_per_beat,
                            snap.bpm as f64,
                            &mut fx_l,
                            &mut fx_r,
                        );
                    }
                } else {
                    for seg in audio_segs {
                        render_audio_clips(
                            std::slice::from_ref(clip),
                            seg,
                            samples_per_beat,
                            sample_rate as f64,
                            &mut fx_l,
                            &mut fx_r,
                        );
                    }
                }
                for &(ins_id, on) in &clip.fx {
                    if let Some(inst_arc) = cached_plugins.get(&ins_id).filter(|_| on) {
                        if let Some(mut inst) = inst_arc.try_lock() {
                            inst.process_stereo(
                                &mut fx_l,
                                &mut fx_r,
                                &[],
                                snap.bpm as f64,
                                plugin_pos,
                                plugin_ppq,
                            );
                        }
                    }
                }
                for i in 0..frames {
                    work_l[i] += fx_l[i];
                    work_r[i] += fx_r[i];
                }
            }

            let send_midi = tr.kind == TrackKind::Instrument
                && tr.midi_input_enabled
                && (tr.arm || tr.monitor);

            filtered_midi.clear();
            if let Some(held) = held_notes.get_mut(&tr.id) {
                if flush_notes {
                    for h in held.drain(..) {
                        filtered_midi.push((0, note_off(h.pitch)));
                    }
                } else if held_reconcile {
                    reconcile_held(&tr.notes, held, &mut filtered_midi);
                }
            }
            if send_midi {
                let record_midi = recording && tr.arm;
                for &ev in &midi_batch {
                    if tr.midi_channel.map(|ch| ch == ev.channel()).unwrap_or(true) {
                        filtered_midi.push((0, ev));
                        if record_midi {
                            let _ = rec_tx.try_send(RecMsg::Midi {
                                track: tr.id,
                                pass: note_pass,
                                beat: block_pos,
                                event: ev,
                            });
                        } else if !recording {
                            let _ = retro_tx.try_send(RetroEvent {
                                track: tr.id,
                                run,
                                playing,
                                beat: block_pos,
                                seconds: sample_pos as f64 / sample_rate as f64,
                                event: ev,
                            });
                        }
                    }
                }
            }
            for &(target, ev) in &preview_batch {
                if target == tr.id {
                    filtered_midi.push((0, ev));
                }
            }
            if tr.kind == TrackKind::Instrument && !segs.is_empty() {
                let held = held_notes.entry(tr.id).or_default();
                for (k, seg) in segs.iter().enumerate() {
                    let chase = chase_pending && k == 0;
                    control_events_for_segment(&tr.controls, seg, samples_per_beat, chase, &mut filtered_midi);
                    note_events_for_segment(
                        &tr.notes,
                        seg,
                        samples_per_beat,
                        held,
                        &mut filtered_midi,
                    );
                }
            }
            // Note-offs first when they share an offset with a note-on
            filtered_midi.sort_unstable_by_key(|(off, ev)| {
                (*off, matches!(ev, MidiEvent::NoteOn { .. }))
            });

            for &(ins_id, enabled) in &tr.inserts {
                let state = ins_midi.entry(ins_id).or_default();
                let mut processed = false;
                if enabled {
                    if let Some(inst_arc) = cached_plugins.get(&ins_id) {
                        if let Some(mut inst) = inst_arc.try_lock() {
                            ins_events.clear();
                            state.take_pending(&mut ins_events);
                            if panic {
                                state.release_all(&mut ins_events);
                            }
                            ins_events.extend_from_slice(&filtered_midi);
                            inst.process_stereo(
                                &mut work_l,
                                &mut work_r,
                                &ins_events,
                                snap.bpm as f64,
                                plugin_pos,
                                plugin_ppq,
                            );
                            state.delivered(&ins_events);
                            processed = true;
                        }
                    }
                }
                if !processed {
                    state.skipped(&filtered_midi);
                }
            }

            for &(bus_id, gain, enabled, pre_fader) in &tr.sends {
                if enabled && pre_fader && gain > 0.0 {
                    if let Some((bl, br)) = bus_bufs.get_mut(&bus_id) {
                        for i in 0..frames {
                            bl[i] += work_l[i] * gain;
                            br[i] += work_r[i] * gain;
                        }
                    }
                }
            }

            let audible = !tr.mute && (!snap.any_solo || tr.solo);
            let (volume, pan) = tr.auto.mix(tr.volume, tr.pan, auto_beat);
            let (pl, pr) = pan_gains(pan);
            let target_l = if audible { volume * pl } else { 0.0 };
            let target_r = if audible { volume * pr } else { 0.0 };
            let (start_l, start_r) = prev_gains
                .insert(tr.id, (target_l, target_r))
                .unwrap_or((target_l, target_r));
            let mut levels = MeterLevels::default();
            if start_l == target_l && start_r == target_r
                && target_l.is_finite() && target_r.is_finite()
            {
                levels.peak_l = gain_and_peak(&mut work_l, target_l);
                levels.peak_r = gain_and_peak(&mut work_r, target_r);
            } else {
                let inv_n = 1.0 / (frames.max(1) as f32);
                for i in 0..frames {
                    let t = (i + 1) as f32 * inv_n;
                    let gl = start_l + (target_l - start_l) * t;
                    let gr = start_r + (target_r - start_r) * t;
                    work_l[i] *= gl;
                    work_r[i] *= gr;
                    levels.peak_l = levels.peak_l.max(work_l[i].abs());
                    levels.peak_r = levels.peak_r.max(work_r[i].abs());
                }
            }
            frame_meters.insert(tr.id, levels);

            for &(bus_id, gain, enabled, pre_fader) in &tr.sends {
                if enabled && !pre_fader && gain > 0.0 {
                    if let Some((bl, br)) = bus_bufs.get_mut(&bus_id) {
                        for i in 0..frames {
                            bl[i] += work_l[i] * gain;
                            br[i] += work_r[i] * gain;
                        }
                    }
                }
            }

            match tr.output {
                TrackOutputRoute::Master => {
                    for i in 0..frames {
                        master_l[i] += work_l[i];
                        master_r[i] += work_r[i];
                    }
                }
                TrackOutputRoute::Bus(bus_id) => {
                    if let Some((bl, br)) = bus_bufs.get_mut(&bus_id) {
                        for i in 0..frames {
                            bl[i] += work_l[i];
                            br[i] += work_r[i];
                        }
                    }
                }
                TrackOutputRoute::None => {}
            }
        }

        let consumed = (frames * 2).min(input_carry.len());
        for (side, bits) in transport.input_peak_bits.iter().enumerate() {
            let peak = input_carry[..consumed]
                .iter()
                .skip(side)
                .step_by(2)
                .fold(0.0_f32, |a, s| a.max(s.abs()));
            let held = f32::from_bits(bits.load(Ordering::Relaxed)) * 0.9;
            bits.store(peak.max(held).to_bits(), Ordering::Relaxed);
        }
        if consumed > 0 {
            input_carry.drain(0..consumed);
        }

        if !segs.is_empty() {
            chase_pending = false;
        }
        // Pass 2: FX channels, each after the channels that feed it
        {
            for tr in snap.bus_order.iter().map(|&i| &snap.tracks[i]) {
                if let Some((bl, br)) = bus_bufs.get(&tr.id) {
                    work_l[..frames].copy_from_slice(&bl[..frames]);
                    work_r[..frames].copy_from_slice(&br[..frames]);
                } else {
                    work_l.fill(0.0);
                    work_r.fill(0.0);
                }

                for &(ins_id, enabled) in &tr.inserts {
                    if !enabled {
                        continue;
                    }
                    if let Some(inst_arc) = cached_plugins.get(&ins_id) {
                        if let Some(mut inst) = inst_arc.try_lock() {
                            inst.process_stereo(
                                &mut work_l,
                                &mut work_r,
                                &[],
                                snap.bpm as f64,
                                plugin_pos,
                                plugin_ppq,
                            );
                        }
                    }
                }

                let audible = !tr.mute && (!snap.any_solo || tr.solo || tr.solo_fed);
                let (pl, pr) = pan_gains(tr.pan);
                let gain_l = if audible { tr.volume * pl } else { 0.0 };
                let gain_r = if audible { tr.volume * pr } else { 0.0 };

                frame_meters.insert(
                    tr.id,
                    MeterLevels {
                        peak_l: gain_and_peak(&mut work_l, gain_l),
                        peak_r: gain_and_peak(&mut work_r, gain_r),
                    },
                );

                match tr.output {
                    TrackOutputRoute::Master => {
                        for i in 0..frames {
                            master_l[i] += work_l[i];
                            master_r[i] += work_r[i];
                        }
                    }
                    TrackOutputRoute::Bus(target_id) if target_id != tr.id => {
                        if let Some((bl, br)) = bus_bufs.get_mut(&target_id) {
                            for i in 0..frames {
                                bl[i] += work_l[i];
                                br[i] += work_r[i];
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        // Pass 3: Master Inserts
        for &(ins_id, enabled) in &snap.master.inserts {
            if !enabled {
                continue;
            }
            if let Some(inst_arc) = cached_plugins.get(&ins_id) {
                if let Some(mut inst) = inst_arc.try_lock() {
                    inst.process_stereo(
                        &mut master_l,
                        &mut master_r,
                        &[],
                        snap.bpm as f64,
                        plugin_pos,
                        plugin_ppq,
                    );
                }
            }
        }

        // Count-in: clicks before the song starts, with or without the metronome
        if cin > 0 {
            let click_len = sample_rate as f64 * 0.025;
            for i in 0..cin {
                let at = (count_done + i) as f64;
                if at % samples_per_beat < 1.0 {
                    metro.trigger((at / samples_per_beat) as u32);
                }
                let click = metro.tick(sample_rate as f32, click_len, snap.metronome_gain);
                master_l[i] += click;
                master_r[i] += click;
            }
            count_done += cin;
        }

        // Metronome: on the song grid while playing, free-running while stopped
        if snap.metronome_enabled {
            let click_len = sample_rate as f64 * 0.025;
            let sr = sample_rate as f32;
            let gain = snap.metronome_gain;
            if playing {
                let step = 1.0 / samples_per_beat;
                for seg in segs {
                    for i in 0..seg.len {
                        let beat = seg.beat + i as f64 * step;
                        let whole = beat.floor();
                        if beat - whole < step {
                            metro.trigger(whole.max(0.0) as u32);
                        }
                        let click = metro.tick(sr, click_len, gain);
                        master_l[seg.off + i] += click;
                        master_r[seg.off + i] += click;
                    }
                }
            } else {
                for i in 0..frames {
                    if free_beat_samples >= samples_per_beat {
                        free_beat_samples -= samples_per_beat;
                        metro.trigger(metro.index.wrapping_add(1));
                    }
                    free_beat_samples += 1.0;
                    let click = metro.tick(sr, click_len, gain);
                    master_l[i] += click;
                    master_r[i] += click;
                }
            }
        }

        // Master volume + pan + NaN-safe clamp
        let (mpl, mpr) = pan_gains(snap.master.pan);
        let m_gain_l = if snap.master.mute {
            0.0
        } else {
            snap.master.volume * mpl
        };
        let m_gain_r = if snap.master.mute {
            0.0
        } else {
            snap.master.volume * mpr
        };
        let mut m_pk_l: f32 = 0.0;
        let mut m_pk_r: f32 = 0.0;
        for i in 0..frames {
            let l = sanitize_sample(master_l[i] * m_gain_l, snap.limit);
            let r = sanitize_sample(master_r[i] * m_gain_r, snap.limit);
            out_l[i] = l;
            out_r[i] = r;
            m_pk_l = m_pk_l.max(l.abs());
            m_pk_r = m_pk_r.max(r.abs());
        }
        frame_meters.insert(
            0,
            MeterLevels {
                peak_l: m_pk_l,
                peak_r: m_pk_r,
            },
        );

        if let Some(mut m_guard) = meters_ref.try_lock() {
            for (&id, &lv) in &frame_meters {
                let prev = m_guard.entry(id).or_default();
                prev.peak_l = lv.peak_l.max(prev.peak_l * 0.85);
                prev.peak_r = lv.peak_r.max(prev.peak_r * 0.85);
            }
        }

        sample_pos += frames as i64;
        held_reconcile = false;
        if recording {
            rec_frame += (frames - cin) as u64;
            rec_pass += rounds;
        }
        if playing {
            transport.pos_bits.store(next_pos.to_bits(), Ordering::Release);
        }

        let elapsed_sec = t0.elapsed().as_secs_f32();
        let budget_sec = frames as f32 / sample_rate as f32;
        let load = ((elapsed_sec / budget_sec.max(1e-6)) * 100.0).clamp(0.0, 999.0);
        smoothed_cpu = smoothed_cpu * 0.9 + load * 0.1;
        cpu_ref.store(smoothed_cpu.to_bits(), Ordering::Relaxed);
    }
}

pub struct AudioEngine {
    /// Parameters whose envelopes wait because the user is holding them
    pub held_params: HeldParams,
    #[cfg(windows)]
    asio: Option<super::asio::AsioStream>,
    /// Why the ASIO driver could not be opened, when Windows audio took over
    pub asio_error: Option<String>,
    output_stream: Option<Stream>,
    input_stream: Option<Stream>,
    snapshot: Arc<Mutex<Arc<MixerSnapshot>>>,
    /// Snapshots replaced on the audio thread come back here to be freed off the RT thread.
    retired_tx: Sender<Arc<MixerSnapshot>>,
    retired_rx: Receiver<Arc<MixerSnapshot>>,
    pub audio_pool: AudioPool,
    /// Taken up by the next `sync_session`
    pub ara: AraPlayers,
    transport: Arc<TransportShared>,
    preview_tx: Sender<(TrackId, MidiEvent)>,
    preview_rx: Receiver<(TrackId, MidiEvent)>,
    rec_tx: Sender<RecMsg>,
    rec_rx: Receiver<RecMsg>,
    retro_tx: Sender<RetroEvent>,
    retro_rx: Receiver<RetroEvent>,
    snapshot_version: Arc<AtomicU64>,
    pub plugins: PluginRegistry,
    plugins_version: Arc<AtomicU64>,
    meters: Arc<Mutex<HashMap<TrackId, MeterLevels>>>,
    cpu_load_bits: Arc<AtomicU32>,
    running: Arc<AtomicBool>,
    /// Set when the device drops a stream (e.g. its buffer size was changed)
    stream_fault: Arc<AtomicBool>,
    /// Counts output callbacks; a stalled count means the device went quiet
    heartbeat: Arc<AtomicU64>,
    last_beat: (u64, Instant),
    pub actual_sample_rate: u32,
    pub actual_buffer_size: u32,
    pub active_output_name: String,
    pub active_input_name: String,
    /// Rate the input stream runs at (None: no input)
    pub input_sample_rate: Option<u32>,
    pub midi_tx: Sender<MidiEvent>,
    midi_rx: Receiver<MidiEvent>,
}

impl AudioEngine {
    pub fn new(initial_session: &Session) -> Self {
        let (midi_tx, midi_rx) = bounded(512);
        let (retired_tx, retired_rx) = bounded(16);
        let (preview_tx, preview_rx) = bounded(64);
        let (rec_tx, rec_rx) = bounded(8192);
        let (retro_tx, retro_rx) = bounded(1024);
        let mut audio_pool = AudioPool::default();
        let first = MixerSnapshot::from_session(
            initial_session,
            &mut audio_pool,
            &HeldParams::new(),
            &AraPlayers::new(),
        );
        Self {
            #[cfg(windows)]
            asio: None,
            asio_error: None,
            output_stream: None,
            input_stream: None,
            snapshot: Arc::new(Mutex::new(Arc::new(first))),
            retired_tx,
            retired_rx,
            audio_pool,
            ara: AraPlayers::new(),
            transport: Arc::new(TransportShared::new(false, 0.0)),
            preview_tx,
            preview_rx,
            rec_tx,
            rec_rx,
            retro_tx,
            retro_rx,
            snapshot_version: Arc::new(AtomicU64::new(1)),
            plugins: Arc::new(Mutex::new(HashMap::new())),
            plugins_version: Arc::new(AtomicU64::new(1)),
            meters: Arc::new(Mutex::new(HashMap::new())),
            cpu_load_bits: Arc::new(AtomicU32::new(0)),
            running: Arc::new(AtomicBool::new(false)),
            stream_fault: Arc::new(AtomicBool::new(false)),
            heartbeat: Arc::new(AtomicU64::new(0)),
            last_beat: (0, Instant::now()),
            actual_sample_rate: initial_session.audio_config.sample_rate,
            actual_buffer_size: initial_session.audio_config.buffer_size,
            active_output_name: "Not started".to_string(),
            input_sample_rate: None,
            active_input_name: "None".to_string(),
            midi_tx,
            midi_rx,
            held_params: HeldParams::new(),
        }
    }

    pub fn list_devices() -> AudioDeviceLists {
        let host = cpal::default_host();
        let output_devices = host
            .output_devices()
            .map(|iter| iter.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
        let input_devices = host
            .input_devices()
            .map(|iter| iter.filter_map(|d| d.name().ok()).collect())
            .unwrap_or_default();
        AudioDeviceLists {
            asio_drivers: asio_drivers(),
            output_devices,
            input_devices,
        }
    }

    /// Frees what the audio thread has handed back, and the plugins it held.
    pub fn drop_retired(&mut self) {
        while self.retired_rx.try_recv().is_ok() {}
    }

    pub fn sync_session(&mut self, session: &Session) {
        self.drop_retired();
        let bends = session.bends.iter().map(|b| {
            let markers = b.markers.iter().map(|m| (m.time, m.source)).collect();
            (b.path.clone(), markers)
        });
        self.audio_pool.set_bends(bends.collect());
        let fresh = Arc::new(MixerSnapshot::from_session(
            session,
            &mut self.audio_pool,
            &self.held_params,
            &self.ara,
        ));
        // Takes do not play, but the arrangement draws them
        for clip in session.tracks.iter().flat_map(|t| &t.layers).flat_map(|l| &l.clips) {
            if let ClipContent::Audio { path, .. } = &clip.content {
                let _ = self.audio_pool.load(path);
            }
        }
        *self.snapshot.lock() = fresh;
        self.snapshot_version.fetch_add(1, Ordering::Release);
    }

    pub fn transport_playing(&self) -> bool {
        self.transport.playing.load(Ordering::Relaxed)
    }

    pub fn transport_position(&self) -> f64 {
        f64::from_bits(self.transport.pos_bits.load(Ordering::Relaxed))
    }

    pub fn transport_play(&self) {
        self.transport.playing.store(true, Ordering::Release);
    }

    /// Stop; a second stop returns to the start of the song.
    pub fn transport_stop(&self) {
        self.end_recording();
        self.transport.count_in_bits.store(0, Ordering::Release);
        if !self.transport.playing.swap(false, Ordering::AcqRel) {
            self.transport_locate(0.0);
        }
    }

    pub fn transport_recording(&self) -> bool {
        matches!(
            self.transport.rec_state.load(Ordering::Acquire),
            REC_ARMED | REC_RUNNING
        )
    }

    /// Records from the next play block. `count_in` beats of clicks come first
    /// when the song is not running yet; `loops` records round the loop.
    pub fn arm_recording(&self, count_in: f64, loops: bool) {
        let t = &self.transport;
        t.rec_frames.store(0, Ordering::Relaxed);
        t.record_loops.store(loops, Ordering::Relaxed);
        let beats = if self.transport_playing() { 0.0 } else { count_in };
        t.count_in_bits.store(beats.to_bits(), Ordering::Release);
        t.rec_state.store(REC_ARMED, Ordering::Release);
    }

    pub fn end_recording(&self) {
        let st = &self.transport.rec_state;
        if st
            .compare_exchange(REC_ARMED, REC_CLOSED, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            let _ = st.compare_exchange(
                REC_RUNNING,
                REC_STOPPING,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
    }

    /// Length in frames of the finished take, once the audio thread has sent all of it.
    pub fn take_closed_recording(&self) -> Option<u64> {
        self.transport
            .rec_state
            .compare_exchange(REC_CLOSED, REC_IDLE, Ordering::AcqRel, Ordering::Acquire)
            .ok()
            .map(|_| self.transport.rec_frames.load(Ordering::Acquire))
    }

    /// Forgets a pass the audio thread can no longer close (engine stopped).
    pub fn abandon_recording(&self) {
        self.transport.rec_state.store(REC_IDLE, Ordering::Release);
    }

    /// Input captured since the last call (armed tracks while recording).
    pub fn drain_recorded(&self) -> Vec<RecMsg> {
        self.rec_rx.try_iter().collect()
    }

    /// Notes played without recording since the last call.
    pub fn drain_retro(&self) -> Vec<RetroEvent> {
        self.retro_rx.try_iter().collect()
    }

    /// Releases every note, also in the plugins.
    pub fn all_notes_off(&self) {
        self.transport.all_notes_off.store(true, Ordering::Release);
    }

    pub fn input_peaks(&self) -> [f32; 2] {
        let bits = &self.transport.input_peak_bits;
        [0, 1].map(|i| f32::from_bits(bits[i].load(Ordering::Relaxed)))
    }

    pub fn transport_locate(&self, beats: f64) {
        let bits = beats.max(0.0).to_bits();
        self.transport.locate_bits.store(bits, Ordering::Release);
        if !self.is_running() {
            self.transport.pos_bits.store(bits, Ordering::Release);
        }
    }

    /// Plays a note on one track only (piano-roll keyboard, note entry).
    pub fn preview_note(&self, track_id: TrackId, pitch: u8, on: bool) {
        let ev = if on {
            MidiEvent::NoteOn {
                channel: 0,
                note: pitch,
                velocity: 0.8,
            }
        } else {
            note_off(pitch)
        };
        let _ = self.preview_tx.try_send((track_id, ev));
    }

    pub fn notify_plugins_changed(&self) {
        self.plugins_version.fetch_add(1, Ordering::Release);
    }

    /// Process queued live input through the real mixer without a device.
    #[cfg(test)]
    pub(crate) fn render_test_block(&self) {
        let mut render = make_renderer(self.render_io(bounded(1).1), self.actual_sample_rate);
        render(256, &mut [0.0; 256], &mut [0.0; 256]);
    }

    /// Simulate a live input for recording tests, without opening a device.
    #[cfg(test)]
    pub(crate) fn simulate_input(&mut self) {
        self.input_sample_rate = Some(self.actual_sample_rate);
        self.running.store(true, Ordering::Relaxed);
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Relaxed)
    }

    pub fn cpu_load_percent(&self) -> f32 {
        f32::from_bits(self.cpu_load_bits.load(Ordering::Relaxed))
    }

    pub fn read_meters(&self) -> HashMap<TrackId, MeterLevels> {
        self.meters.lock().clone()
    }

    /// The running stream has died or stopped calling back: it must be started again.
    pub fn stream_lost(&mut self) -> bool {
        if !self.is_running() {
            return false;
        }
        if self.stream_fault.load(Ordering::Relaxed) {
            return true;
        }
        let beat = self.heartbeat.load(Ordering::Relaxed);
        if beat != self.last_beat.0 {
            self.last_beat = (beat, Instant::now());
            return false;
        }
        self.last_beat.1.elapsed() > Duration::from_secs(2)
    }

    pub fn stop(&mut self) {
        #[cfg(windows)]
        {
            self.asio = None;
        }
        self.output_stream = None;
        self.input_stream = None;
        self.input_sample_rate = None;
        self.running.store(false, Ordering::SeqCst);
    }

    /// Prepares playing `session` from `start` to `end` (beats), plus `tail_sec`
    /// for what rings on, through its plugins and as fast as the machine can.
    /// The device must be stopped.
    pub fn offline_render(
        &mut self,
        session: &Session,
        start: f64,
        end: f64,
        tail_sec: f64,
    ) -> OfflineRender {
        let sample_rate = self.actual_sample_rate.max(1);
        let mut song = session.clone();
        song.cut_at(end);
        let mut snap = MixerSnapshot::from_session(
            &song,
            &mut self.audio_pool,
            &HeldParams::new(),
            &self.ara,
        );
        snap.limit = false;
        snap.metronome_enabled = false;
        snap.loop_range = None;
        let spb = sample_rate as f64 * 60.0 / snap.bpm as f64;
        let registry = self.plugins.lock().clone();
        let ara = &self.ara;
        let melodyne = song
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| ara.get(&c.id).cloned());
        let used: Vec<_> = song
            .all_slots()
            .filter_map(|slot| registry.get(&slot.id).cloned())
            .chain(melodyne)
            .collect();
        let block = self.actual_buffer_size as usize;
        // What was last played must not ring into the render
        for inst in &used {
            inst.lock().reconfigure(sample_rate, block);
        }
        // The plugins' delay is cut off the front, so everything lands on time
        let latency = song.common_latency_samples(|id| {
            registry.get(&id).map_or(0, |i| i.lock().latency_samples())
        }) as usize;
        let audio_frames = ((end - start) * spb).round().max(0.0) as usize;
        snap.audio_frames = Some(audio_frames);
        let total = audio_frames
            + (tail_sec * sample_rate as f64).round() as usize
            + latency;

        // Channels of its own: nothing live goes into the render or out of it
        let (_, in_rx) = bounded(1);
        let (_, midi_rx) = bounded(1);
        let (_, preview_rx) = bounded(1);
        let (retired_tx, retired_rx) = bounded(1);
        let (rec_tx, _) = bounded(1);
        let (retro_tx, _) = bounded(1);
        let render = make_renderer(
            RenderIo {
                snapshot_ref: Arc::new(Mutex::new(Arc::new(snap))),
                snap_ver_ref: Arc::new(AtomicU64::new(1)),
                plugins_ref: Arc::clone(&self.plugins),
                plug_ver_ref: Arc::clone(&self.plugins_version),
                meters_ref: Arc::default(),
                cpu_ref: Arc::default(),
                in_rx,
                midi_rx,
                preview_rx,
                transport: Arc::new(TransportShared::new(true, start)),
                retired_tx,
                rec_tx,
                retro_tx,
            },
            sample_rate,
        );
        OfflineRender {
            render: Box::new(render),
            left: vec![0.0; total],
            right: vec![0.0; total],
            done: 0,
            latency,
            sample_rate,
            block,
            used,
            _retired: retired_rx,
        }
    }

    /// An offline render run to the end in one go.
    pub fn render_offline(
        &mut self,
        session: &Session,
        start: f64,
        end: f64,
        tail_sec: f64,
    ) -> AudioData {
        let mut render = self.offline_render(session, start, end, tail_sec);
        while !render.step(Duration::from_secs(1)) {}
        render.finish()
    }

    pub fn start(&mut self, cfg: &AudioConfig) -> Result<(), String> {
        self.open(cfg, false)
    }

    /// Starts on the named output (an ASIO driver or a Windows device) only,
    /// never on another one instead.
    pub fn start_on(&mut self, cfg: &AudioConfig, output: &str) -> Result<(), String> {
        let cfg = if asio_drivers().iter().any(|n| n == output) {
            AudioConfig {
                driver: AudioDriver::Asio(output.to_string()),
                ..cfg.clone()
            }
        } else {
            AudioConfig {
                driver: AudioDriver::Windows,
                output_device: Some(output.to_string()),
                ..cfg.clone()
            }
        };
        self.open(&cfg, true)
    }

    pub fn has_output(name: &str) -> bool {
        asio_drivers().iter().any(|n| n == name)
            || cpal::default_host()
                .output_devices()
                .map(|mut it| it.any(|d| d.name().ok().as_deref() == Some(name)))
                .unwrap_or(false)
    }

    /// Playing through an ASIO driver.
    pub fn on_asio(&self) -> bool {
        #[cfg(windows)]
        return self.asio.is_some();
        #[cfg(not(windows))]
        false
    }

    /// Opens the running ASIO driver's own settings.
    pub fn asio_control_panel(&self) {
        #[cfg(windows)]
        if let Some(asio) = &self.asio {
            asio.control_panel();
        }
    }

    fn render_io(&self, in_rx: Receiver<Vec<f32>>) -> RenderIo {
        RenderIo {
            snapshot_ref: Arc::clone(&self.snapshot),
            snap_ver_ref: Arc::clone(&self.snapshot_version),
            plugins_ref: Arc::clone(&self.plugins),
            plug_ver_ref: Arc::clone(&self.plugins_version),
            meters_ref: Arc::clone(&self.meters),
            cpu_ref: Arc::clone(&self.cpu_load_bits),
            in_rx,
            midi_rx: self.midi_rx.clone(),
            preview_rx: self.preview_rx.clone(),
            transport: Arc::clone(&self.transport),
            retired_tx: self.retired_tx.clone(),
            rec_tx: self.rec_tx.clone(),
            retro_tx: self.retro_tx.clone(),
        }
    }

    #[cfg(windows)]
    fn open_asio(&mut self, name: &str) -> Result<(), String> {
        let (in_tx, in_rx) = bounded::<Vec<f32>>(8);
        self.stream_fault = Arc::new(AtomicBool::new(false));
        let io = self.render_io(in_rx);
        let stream = super::asio::AsioStream::open(
            name,
            move |rate| Box::new(make_renderer(io, rate)),
            in_tx,
            Arc::clone(&self.heartbeat),
            Arc::clone(&self.stream_fault),
        )?;
        self.actual_sample_rate = stream.sample_rate;
        self.actual_buffer_size = stream.buffer_size;
        self.active_output_name = stream.name.clone();
        self.active_input_name = if stream.has_input {
            stream.name.clone()
        } else {
            "None".to_string()
        };
        self.input_sample_rate = stream.has_input.then_some(stream.sample_rate);
        self.asio = Some(stream);
        self.last_beat = (self.heartbeat.load(Ordering::Relaxed), Instant::now());
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn open(&mut self, cfg: &AudioConfig, exact: bool) -> Result<(), String> {
        self.stop();

        #[cfg(windows)]
        if let Some(name) = cfg.driver.asio(&asio_drivers()).map(str::to_string) {
            match self.open_asio(&name) {
                Ok(()) => return Ok(()),
                Err(e) if exact => return Err(e),
                Err(e) => self.asio_error = Some(format!("{}: {}", name, e)),
            }
        }

        let host = cpal::default_host();

        let out_device = if let Some(ref wanted) = cfg.output_device {
            host.output_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(wanted.as_str())))
                .or_else(|| if exact { None } else { host.default_output_device() })
        } else {
            host.default_output_device()
        }
        .ok_or_else(|| "No audio output device found".to_string())?;

        let out_name = out_device
            .name()
            .unwrap_or_else(|_| "Default Output".to_string());
        let default_out_cfg = out_device
            .default_output_config()
            .map_err(|e| format!("Output config error: {}", e))?;

        let sample_rate = default_out_cfg.sample_rate().0;
        let out_channels = default_out_cfg.channels() as usize;

        let out_stream_cfg = StreamConfig {
            channels: default_out_cfg.channels(),
            sample_rate: default_out_cfg.sample_rate(),
            buffer_size: BufferSize::Default,
        };

        let (in_tx, in_rx) = bounded::<Vec<f32>>(8);
        // A fresh flag per start, so a dying old stream cannot mark the new one
        self.stream_fault = Arc::new(AtomicBool::new(false));
        let fault = &Arc::clone(&self.stream_fault);
        let on_error = |f: &Arc<AtomicBool>| {
            let f = Arc::clone(f);
            move |_: cpal::StreamError| f.store(true, Ordering::Relaxed)
        };

        let mut active_in_name = "None".to_string();
        let mut active_in_rate = None;
        let in_device = if let Some(ref wanted) = cfg.input_device {
            host.input_devices()
                .ok()
                .and_then(|mut it| it.find(|d| d.name().ok().as_deref() == Some(wanted.as_str())))
        } else {
            host.default_input_device()
        };

        if let Some(in_dev) = in_device {
            // Run the input at the output rate when the device allows it, so
            // monitoring and recording keep their speed
            let in_cfg = in_dev
                .supported_input_configs()
                .ok()
                .and_then(|mut it| {
                    it.find(|c| {
                        matches!(c.sample_format(), SampleFormat::F32 | SampleFormat::I16)
                            && c.min_sample_rate().0 <= sample_rate
                            && c.max_sample_rate().0 >= sample_rate
                    })
                })
                .map(|c| c.with_sample_rate(cpal::SampleRate(sample_rate)))
                .map(Ok)
                .unwrap_or_else(|| in_dev.default_input_config());
            if let Ok(in_cfg) = in_cfg {
                let in_rate = in_cfg.sample_rate().0;
                let in_ch = in_cfg.channels() as usize;
                let dev_name = in_dev.name().unwrap_or_else(|_| "Default Input".to_string());
                let in_stream_cfg: StreamConfig = in_cfg.clone().into();
                let tx_clone = in_tx.clone();

                let in_stream_res = match in_cfg.sample_format() {
                    SampleFormat::F32 => in_dev.build_input_stream(
                        &in_stream_cfg,
                        move |data: &[f32], _| {
                            let frames = data.len() / in_ch.max(1);
                            let mut stereo = Vec::with_capacity(frames * 2);
                            for f in 0..frames {
                                let l = data[f * in_ch];
                                let r = if in_ch > 1 { data[f * in_ch + 1] } else { l };
                                stereo.push(l);
                                stereo.push(r);
                            }
                            let _ = tx_clone.try_send(stereo);
                        },
                        on_error(fault),
                        None,
                    ),
                    SampleFormat::I16 => in_dev.build_input_stream(
                        &in_stream_cfg,
                        move |data: &[i16], _| {
                            let frames = data.len() / in_ch.max(1);
                            let mut stereo = Vec::with_capacity(frames * 2);
                            for f in 0..frames {
                                let l = data[f * in_ch] as f32 / 32768.0;
                                let r = if in_ch > 1 {
                                    data[f * in_ch + 1] as f32 / 32768.0
                                } else {
                                    l
                                };
                                stereo.push(l);
                                stereo.push(r);
                            }
                            let _ = tx_clone.try_send(stereo);
                        },
                        on_error(fault),
                        None,
                    ),
                    _ => Err(cpal::BuildStreamError::StreamConfigNotSupported),
                };

                if let Ok(s) = in_stream_res {
                    if s.play().is_ok() {
                        self.input_stream = Some(s);
                        active_in_name = dev_name;
                        active_in_rate = Some(in_rate);
                    }
                }
            }
        }

        let mut render_block = make_renderer(self.render_io(in_rx), sample_rate);

        let mut tmp_l = vec![0.0_f32; 2048];
        let mut tmp_r = vec![0.0_f32; 2048];
        let beat = Arc::clone(&self.heartbeat);

        let stream = match default_out_cfg.sample_format() {
            SampleFormat::F32 => out_device
                .build_output_stream(
                    &out_stream_cfg,
                    move |data: &mut [f32], _| {
                        beat.fetch_add(1, Ordering::Relaxed);
                        let ch = out_channels.max(1);
                        let frames = data.len() / ch;
                        if tmp_l.len() < frames {
                            tmp_l.resize(frames, 0.0);
                            tmp_r.resize(frames, 0.0);
                        }
                        render_block(frames, &mut tmp_l[..frames], &mut tmp_r[..frames]);
                        for f in 0..frames {
                            data[f * ch] = tmp_l[f];
                            if ch > 1 {
                                data[f * ch + 1] = tmp_r[f];
                            }
                            for extra in 2..ch {
                                data[f * ch + extra] = 0.0;
                            }
                        }
                    },
                    on_error(fault),
                    None,
                )
                .map_err(|e| format!("Failed to build f32 output stream: {}", e))?,
            SampleFormat::I16 => out_device
                .build_output_stream(
                    &out_stream_cfg,
                    move |data: &mut [i16], _| {
                        beat.fetch_add(1, Ordering::Relaxed);
                        let ch = out_channels.max(1);
                        let frames = data.len() / ch;
                        if tmp_l.len() < frames {
                            tmp_l.resize(frames, 0.0);
                            tmp_r.resize(frames, 0.0);
                        }
                        render_block(frames, &mut tmp_l[..frames], &mut tmp_r[..frames]);
                        for f in 0..frames {
                            data[f * ch] = (tmp_l[f] * 32767.0) as i16;
                            if ch > 1 {
                                data[f * ch + 1] = (tmp_r[f] * 32767.0) as i16;
                            }
                            for extra in 2..ch {
                                data[f * ch + extra] = 0;
                            }
                        }
                    },
                    on_error(fault),
                    None,
                )
                .map_err(|e| format!("Failed to build i16 output stream: {}", e))?,
            fmt => return Err(format!("Unsupported output sample format: {:?}", fmt)),
        };

        stream
            .play()
            .map_err(|e| format!("Failed to start audio stream: {}", e))?;

        self.output_stream = Some(stream);
        self.actual_sample_rate = sample_rate;
        self.actual_buffer_size = cfg.buffer_size;
        self.active_output_name = out_name;
        self.active_input_name = active_in_name;
        self.input_sample_rate = active_in_rate;
        self.last_beat = (self.heartbeat.load(Ordering::Relaxed), Instant::now());
        self.running.store(true, Ordering::SeqCst);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{Clip, ClipId};

    fn note(start: f64, end: f64, pitch: u8) -> RtNote {
        RtNote {
            start,
            end,
            pitch,
            velocity: 0.8,
        }
    }

    #[test]
    fn loop_end_on_block_boundary_still_wraps() {
        let mut segs = [Segment::default(); MAX_SEGMENTS];
        // 50 frames left to the loop end and the block is exactly 50 frames long
        let (n, next) = plan_segments(3.5, 50, 100.0, Some((0.0, 4.0)), &mut segs);
        assert_eq!(n, 1);
        assert_eq!(segs[0].len, 50);
        assert_eq!(next, 0.0, "the next block must start at the loop start");
    }

    #[test]
    fn wrap_carried_into_next_block_releases_notes() {
        let mut segs = [Segment::default(); MAX_SEGMENTS];
        let ((_, next), carry) =
            plan_segments_from(3.5, false, 50, 100.0, Some((0.0, 4.0)), &mut segs);
        assert!(carry);
        let ((n, _), _) = plan_segments_from(next, carry, 10, 100.0, Some((0.0, 4.0)), &mut segs);
        assert_eq!(n, 1);
        assert!(segs[0].wrapped);
    }

    #[test]
    fn edited_parts_update_held_notes() {
        let mut held = vec![
            HeldNote { pitch: 60, start: 0.0, end: 4.0 },
            HeldNote { pitch: 64, start: 0.0, end: 4.0 },
        ];
        // 60 was shortened, 64 was deleted
        let notes = [note(0.0, 1.0, 60)];
        let mut out = Vec::new();
        reconcile_held(&notes, &mut held, &mut out);
        assert_eq!(held.len(), 1);
        assert_eq!(held[0].end, 1.0);
        assert!(matches!(out[..], [(0, MidiEvent::NoteOff { note: 64, .. })]));
    }

    #[test]
    fn skipped_plugin_gets_its_note_off_later() {
        let on = (0, MidiEvent::NoteOn { channel: 0, note: 60, velocity: 1.0 });
        let off = (5, note_off(60));
        let mut st = InsertMidiState::default();
        st.delivered(&[on]);
        st.skipped(&[off]); // bypassed / busy while the note ended
        let mut out = Vec::new();
        st.take_pending(&mut out);
        assert!(matches!(out[..], [(0, MidiEvent::NoteOff { note: 60, .. })]));
        // Not sounding any more: a second skip adds nothing
        st.skipped(&[off]);
        out.clear();
        st.take_pending(&mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn all_notes_off_releases_what_sounds() {
        let on = |channel, note| {
            (
                0,
                MidiEvent::NoteOn {
                    channel,
                    note,
                    velocity: 1.0,
                },
            )
        };
        let mut state = InsertMidiState::default();
        state.delivered(&[on(0, 60), on(2, 100)]);
        let mut out = Vec::new();
        state.release_all(&mut out);
        let offs = out
            .iter()
            .filter(|(_, e)| matches!(e, MidiEvent::NoteOff { .. }))
            .count();
        assert_eq!((offs, out.len()), (2, 5));
    }

    /// A song with one audio track holding a second of 0.5 at 120 BPM.
    fn tone_song(engine: &mut AudioEngine) -> (Session, TrackId, ClipId) {
        let mut s = Session::new_song();
        let path = std::path::PathBuf::from("tone.wav");
        engine.audio_pool.insert(
            path.clone(),
            AudioData::from_channels(48000, vec![0.5; 48000], vec![0.5; 48000]),
        );
        let mut t = s.create_track("a", TrackKind::Audio);
        let content = ClipContent::Audio {
            path,
            offset_sec: 0.0,
        };
        let mut c = Clip::new(s.alloc_clip_id(), "a", content);
        (c.start, c.length) = (1.0, 2.0);
        let (track, clip) = (t.id, c.id);
        t.clips.push(c);
        s.tracks.push(t);
        (s, track, clip)
    }

    #[test]
    fn offline_render_plays_the_range() {
        let mut engine = AudioEngine::new(&Session::new_song());
        let (mut s, track, clip) = tone_song(&mut engine);
        // 120 BPM at 48 kHz: 24000 frames a beat; the event is beats 1 to 3
        let out = engine.render_offline(&s, 0.0, 4.0, 0.0);
        assert_eq!(out.frames(), 96000);
        assert_eq!((out.left[12000], out.left[36000], out.left[84000]), (0.0, 0.5, 0.0));
        // Event volume and fades, track volume, and no clipping
        s.find_clip_mut(clip).unwrap().gain_db = 12.0;
        s.find_clip_mut(clip).unwrap().fade_out = 1.0;
        let out = engine.render_offline(&s, 1.0, 3.0, 0.5);
        assert_eq!(out.frames(), 48000 + 24000);
        assert!((out.left[12000] - 0.5 * 3.981).abs() < 0.01);
        assert!((out.left[36000] - 0.25 * 3.981).abs() < 0.01);
        assert_eq!(out.left[60000], 0.0);
        s.find_track_mut(track).unwrap().mute = true;
        assert_eq!(engine.render_offline(&s, 1.0, 3.0, 0.0).left[12000], 0.0);
        // A stem is the soloed track without the Main channel
        s.master.volume_db = -60.0;
        let stem = s.stem(track);
        assert!(engine.render_offline(&stem, 1.0, 2.0, 0.0).left[12000] > 1.0);
    }

    #[test]
    fn partial_render_keeps_event_fade_and_silences_source_in_tail() {
        let mut engine = AudioEngine::new(&Session::new_song());
        let (mut s, _, clip) = tone_song(&mut engine);
        s.find_clip_mut(clip).unwrap().fade_out = 1.0;
        let full = engine.render_offline(&s, 1.0, 3.0, 0.0);
        let part = engine.render_offline(&s, 1.0, 2.75, 0.5);
        // Beat 2.5 is halfway through the original fade. The tail starts at beat 2.75.
        assert_eq!(part.frames(), 42000 + 24000);
        assert!(part.left[42000..].iter().all(|x| x.abs() < 1e-6));
        assert!((full.left[36000] - 0.25).abs() < 1e-6);
        assert_eq!(part.left[36000], full.left[36000]);

        s.find_clip_mut(clip).unwrap().fade_in = 1.0;
        let intro = engine.render_offline(&s, 1.0, 1.75, 0.0);
        assert!((intro.left[12000] - 0.25).abs() < 1e-6);
    }

    #[test]
    fn fractional_loop_end_excludes_notes_and_controls_on_boundary() {
        let spb = 48000.0 * 60.0 / 123.0;
        let mut segs = [Segment::default(); MAX_SEGMENTS];
        let (n, _) = plan_segments(3.98, 512, spb, Some((0.0, 4.0)), &mut segs);
        assert_eq!(n, 2);
        // Both notes map to the last sample, but only the first is inside the loop.
        let notes = [note(3.99999, 4.5, 60), note(4.0, 4.5, 62)];
        let ctls = [Control { lane: Lane::Cc(1), beat: 4.0, value: 127 }];
        let mut out = Vec::new();
        control_events_for_segment(&ctls, &segs[0], spb, false, &mut out);
        let mut held = Vec::new();
        note_events_for_segment(&notes, &segs[0], spb, &mut held, &mut out);
        assert_eq!(out.len(), 1);
        assert!(matches!(out[0].1, MidiEvent::NoteOn { note: 60, .. }));
        out.clear();
        note_events_for_segment(&notes, &segs[1], spb, &mut held, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, segs[1].off as u32);
        assert!(matches!(out[0].1, MidiEvent::NoteOff { note: 60, .. }));
    }

    #[test]
    fn block_splits_at_loop_end() {
        let mut segs = [Segment::default(); MAX_SEGMENTS];
        // 100 samples per beat, loop 0..4, playhead 3.5 beats -> 50 frames to the loop end
        let (n, next) = plan_segments(3.5, 128, 100.0, Some((0.0, 4.0)), &mut segs);
        assert_eq!(n, 2);
        assert_eq!(segs[0], Segment { off: 0, len: 50, beat: 3.5, wrapped: false, loop_end: Some(4.0) });
        assert_eq!(segs[1].off, 50);
        assert_eq!(segs[1].len, 78);
        assert!(segs[1].wrapped);
        assert!((next - 0.78).abs() < 1e-9);

        // No loop: one segment, position advances
        let (n, next) = plan_segments(1.0, 100, 100.0, None, &mut segs);
        assert_eq!(n, 1);
        assert!((next - 2.0).abs() < 1e-9);
    }

    #[test]
    fn controls_play_in_order_and_chase_from_the_middle() {
        // A part at beat 2 with a bend and two CC1 values; one value lies past its end
        let mut part = Clip::new(1, "p", ClipContent::Midi { notes: Vec::new() });
        (part.start, part.length) = (2.0, 4.0);
        part.controls = vec![
            Control { lane: Lane::Cc(1), beat: 0.0, value: 127 },
            Control { lane: Lane::Bend, beat: 0.5, value: 8191 },
            Control { lane: Lane::Cc(1), beat: 1.0, value: 0 },
            Control { lane: Lane::Cc(1), beat: 5.0, value: 64 },
        ];
        let mut t = crate::model::session::Track::new(1, "t", TrackKind::Instrument);
        t.clips.push(part);
        let (_, _, ctls) = timeline_of(&t, &mut AudioPool::default(), &AraPlayers::new());
        let beats: Vec<f64> = ctls.iter().map(|c| c.beat).collect();
        assert_eq!(beats, vec![2.0, 2.5, 3.0]);

        let kinds = |out: &[(u32, MidiEvent)]| -> Vec<(u32, &'static str, i32)> {
            out.iter()
                .map(|(o, e)| match *e {
                    MidiEvent::ControlChange { value, .. } => (*o, "cc", (value * 127.0).round() as i32),
                    MidiEvent::PitchBend { value, .. } => (*o, "pb", Lane::Bend.denormalized(value)),
                    _ => (*o, "note", 0),
                })
                .collect()
        };
        // From the start: each event where it lies (100 samples a beat)
        let mut out = Vec::new();
        let seg = Segment { off: 0, len: 400, beat: 0.0, wrapped: false, loop_end: None };
        control_events_for_segment(&ctls, &seg, 100.0, false, &mut out);
        assert_eq!(kinds(&out), vec![(200, "cc", 127), (250, "pb", 8191), (300, "cc", 0)]);

        // Started at beat 2.75: what is in force there comes first, then the rest
        out.clear();
        let seg = Segment { off: 10, len: 100, beat: 2.75, wrapped: false, loop_end: None };
        control_events_for_segment(&ctls, &seg, 100.0, true, &mut out);
        assert_eq!(kinds(&out), vec![(10, "cc", 127), (10, "pb", 8191), (35, "cc", 0)]);

        // Back at the loop start: the resting values again
        out.clear();
        let seg = Segment { off: 0, len: 50, beat: 0.0, wrapped: true, loop_end: None };
        control_events_for_segment(&ctls, &seg, 100.0, false, &mut out);
        assert_eq!(kinds(&out), vec![(0, "cc", 0), (0, "pb", 0)]);
    }

    #[test]
    fn notes_get_sample_offsets_and_offs() {
        let notes = [note(0.5, 0.75, 60), note(1.25, 3.0, 64)];
        let mut held = Vec::new();
        let mut out = Vec::new();
        let seg = Segment { off: 0, len: 100, beat: 0.0, wrapped: false, loop_end: None };
        note_events_for_segment(&notes, &seg, 100.0, &mut held, &mut out);
        let on_off: Vec<(u32, bool)> = out
            .iter()
            .map(|(o, e)| (*o, matches!(e, MidiEvent::NoteOn { .. })))
            .collect();
        assert_eq!(on_off, vec![(50, true), (75, false)]);
        assert!(held.is_empty());

        out.clear();
        let seg = Segment { off: 0, len: 100, beat: 1.0, wrapped: false, loop_end: None };
        note_events_for_segment(&notes, &seg, 100.0, &mut held, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 25);
        assert_eq!(held.len(), 1);

        // Wrapping back to the loop start releases the held note at the segment start
        out.clear();
        let seg = Segment { off: 40, len: 60, beat: 0.0, wrapped: true, loop_end: None };
        note_events_for_segment(&notes, &seg, 100.0, &mut held, &mut out);
        assert!(matches!(out[0], (40, MidiEvent::NoteOff { note: 64, .. })));
    }

    #[test]
    fn block_gain_matches_sample_envelope_at_fades_and_fractional_offsets() {
        let signal: Vec<_> = (0..2048).map(|i| (i as f32 * 0.1).sin()).collect();
        let clip = RtAudioClip {
            start: 0.12525,
            end: 1.12525,
            offset_sec: 0.0123,
            data: Arc::new(AudioData::from_channels(882, signal.clone(), signal)),
            gain: 0.71,
            fade_in: 0.123,
            fade_out: 0.078,
            fx: Vec::new(),
            ara: None,
        };
        // The same segment length straddles either ramp or lies wholly between them.
        for beat in [0.1, 0.248, 0.249, 0.5, 0.921, 0.922, 1.08] {
            let seg = Segment { off: 3, len: 127, beat, ..Default::default() };
            let mut l = [0.25; 133];
            let mut r = [-0.25; 133];
            render_audio_clips(std::slice::from_ref(&clip), &seg, 1000.0, 1000.0, &mut l, &mut r);
            for i in 0..l.len() {
                let rel = beat * 1000.0 + (i as f64 - 3.0) - clip.start * 1000.0;
                let sample = clip.data.sample_at(clip.offset_sec * 882.0 + rel * 0.882).0;
                let add = if (3..130).contains(&i) { sample * clip.shape_at(rel, 1000.0) } else { 0.0 };
                assert_eq!((l[i], r[i]), (0.25 + add, -0.25 + add));
            }
        }
    }

    #[test]
    fn constant_gain_preserves_peak_with_nan_and_partial_chunks() {
        let input = [-0.3, f32::NAN, 0.1, 0.2, -0.5, 0.7, -0.9, 0.2, 0.99];
        for n in 0..=input.len() {
            let mut samples = input[..n].to_vec();
            let peak = gain_and_peak(&mut samples, 0.75);
            let mut expected = 0.0_f32;
            for (&s, before) in samples.iter().zip(input) {
                assert_eq!(s.to_bits(), (before * 0.75).to_bits());
                expected = expected.max(s.abs());
            }
            assert_eq!(peak, expected);
        }
    }

    #[test]
    fn audio_clip_lands_on_its_beat() {
        // File at half the engine rate: every engine frame advances half a file frame
        let data = Arc::new(AudioData::from_channels(500, vec![1.0; 5000], vec![0.5; 5000]));
        let clips = [RtAudioClip {
            start: 1.0,
            end: 2.0,
            offset_sec: 0.0,
            data,
            gain: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            fx: Vec::new(),
            ara: None,
        }];
        let mut l = vec![0.0; 3000];
        let mut r = vec![0.0; 3000];
        let seg = Segment { off: 0, len: 3000, beat: 0.0, wrapped: false, loop_end: None };
        render_audio_clips(&clips, &seg, 1000.0, 1000.0, &mut l, &mut r);
        assert_eq!(l[999], 0.0);
        assert_eq!(l[1000], 0.0); // fade-in starts at zero
        assert_eq!(l[1500], 1.0);
        assert_eq!(r[1500], 0.5);
        assert_eq!(l[2000], 0.0);
    }
}
