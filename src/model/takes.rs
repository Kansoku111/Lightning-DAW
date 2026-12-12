//! Takes (Studio One layers): material kept under a track that does not play,
//! bringing parts of it back onto the track, and how a record pass is set up.

use crate::model::session::{Clip, ClipContent, ClipId, InsertSlot, Session, TrackId, BEATS_PER_BAR};
use serde::{Deserialize, Serialize};

const EPS: f64 = 1e-6;

/// One take (or earlier material) kept under a track.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Layer {
    /// Unique on its track
    pub id: u32,
    pub name: String,
    pub clips: Vec<Clip>,
}

/// Record settings (settings, not part of undo).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RecordSettings {
    /// Metronome count-in before the song starts
    pub precount: bool,
    pub precount_bars: u8,
    /// Playback starts this much before the record position
    pub preroll: bool,
    pub preroll_bars: u8,
    /// Record only inside the loop range
    pub autopunch: bool,
    /// Material recorded over is kept as a layer
    pub takes_to_layers: bool,
}

impl Default for RecordSettings {
    fn default() -> Self {
        Self {
            precount: false,
            precount_bars: 1,
            preroll: false,
            preroll_bars: 1,
            autopunch: false,
            takes_to_layers: true,
        }
    }
}

/// Where a record pass plays from and what it keeps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RecordPlan {
    /// Where playback starts
    pub start_at: f64,
    /// What is played before this is not kept
    pub from: f64,
    /// Punch out
    pub to: Option<f64>,
    /// Count-in before the song starts, in beats
    pub count_in: f64,
    /// Loop range recorded as one take per round
    pub loops: Option<(f64, f64)>,
}

impl Session {
    /// The record pass for a press of Record at `cursor`.
    pub fn record_plan(&self, cursor: f64, playing: bool) -> RecordPlan {
        let r = &self.record;
        let (ls, le) = (self.loop_start.max(0.0), self.loop_end);
        let has_range = le - ls >= 0.25;
        let preroll = r.preroll && !playing;
        let mut start_at = cursor;
        let mut from = cursor;
        let mut to = None;
        if r.autopunch && has_range {
            if cursor >= le && !playing {
                start_at = ls;
            }
            from = start_at.max(ls);
            to = Some(le);
            if preroll {
                from = ls;
            }
        }
        if preroll {
            start_at = (from - r.preroll_bars as f64 * BEATS_PER_BAR).max(0.0);
        }
        let count_in = if r.precount && !playing {
            r.precount_bars as f64 * BEATS_PER_BAR
        } else {
            0.0
        };
        let loops = (!r.autopunch && self.loop_enabled && has_range && start_at < le)
            .then_some((ls, le));
        RecordPlan {
            start_at,
            from,
            to,
            count_in,
            loops,
        }
    }
}

/// The parts of `clips` inside `start..end`, in song order.
pub fn pieces(clips: &[Clip], bpm: f32, start: f64, end: f64) -> Vec<Clip> {
    let mut out: Vec<Clip> = clips
        .iter()
        .filter(|c| c.start < end - EPS && c.end() > start + EPS)
        .map(|c| {
            let mut piece = c.clone();
            // The ids are given when the piece is put somewhere
            if let Some((_, right)) = piece.split(start, bpm, c.id) {
                piece = right;
            }
            if let Some((left, _)) = piece.split(end, bpm, c.id) {
                piece = left;
            }
            piece
        })
        .collect();
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// Whether `clips` have exactly the event `piece` at its place.
pub fn holds(clips: &[Clip], bpm: f32, piece: &Clip) -> bool {
    same_material(
        &pieces(clips, bpm, piece.start, piece.end()),
        std::slice::from_ref(piece),
    )
}

/// Copies can have fresh slot ids. Compare the plugins in order and their saved settings.
fn same_event_fx(a: &[InsertSlot], b: &[InsertSlot]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.plugin.format == b.plugin.format
                && a.plugin.cid_hex == b.plugin.cid_hex
                && a.plugin.binary_path == b.plugin.binary_path
                && a.enabled == b.enabled
                && a.deactivated == b.deactivated
                && a.state_hex == b.state_hex
        })
}

/// Whether both sound the same: names, clip ids and mutes aside.
pub fn same_material(a: &[Clip], b: &[Clip]) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < EPS;
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            near(a.start, b.start)
                && near(a.length, b.length)
                && a.gain_db == b.gain_db
                && near(a.fade_in, b.fade_in)
                && near(a.fade_out, b.fade_out)
                && match (&a.content, &b.content) {
                    (
                        ClipContent::Audio { path, offset_sec },
                        ClipContent::Audio {
                            path: p,
                            offset_sec: o,
                        },
                    ) => {
                        path == p
                            && near(*offset_sec, *o)
                            && a.melodyne == b.melodyne
                            && same_event_fx(&a.fx, &b.fx)
                    }
                    (ClipContent::Midi { notes }, ClipContent::Midi { notes: other }) => {
                        a.pattern == b.pattern
                            && notes.len() == other.len()
                            && a.controls.len() == b.controls.len()
                            && a.controls.iter().zip(&b.controls).all(|(x, y)| {
                                x.lane == y.lane && x.value == y.value && near(x.beat, y.beat)
                            })
                            && notes.iter().zip(other).all(|(n, m)| {
                                n.pitch == m.pitch
                                    && n.velocity == m.velocity
                                    && near(n.start, m.start)
                                    && near(n.length, m.length)
                            })
                    }
                    _ => false,
                }
        })
}

impl Session {
    /// Adds a layer holding copies of `clips`; returns its id.
    pub fn add_layer(&mut self, track: TrackId, mut clips: Vec<Clip>) -> Option<u32> {
        for c in &mut clips {
            c.id = self.alloc_clip_id();
            c.shared = None;
        }
        let t = self.find_track_mut(track)?;
        let id = t.layers.iter().map(|l| l.id).max().unwrap_or(0) + 1;
        t.layers.push(Layer {
            id,
            name: format!("テイク {id}"),
            clips,
        });
        Some(id)
    }

    /// Makes sure writing over `start..end` loses nothing: when part of what
    /// the track has there is in no layer, all of it becomes a new one.
    pub fn keep_in_layers(&mut self, track: TrackId, start: f64, end: f64) {
        let bpm = self.bpm;
        let Some(t) = self.find_track(track) else {
            return;
        };
        let here = pieces(&t.clips, bpm, start, end);
        let in_layers = here
            .iter()
            .all(|p| t.layers.iter().any(|l| holds(&l.clips, bpm, p)));
        if !in_layers {
            self.add_layer(track, here);
        }
    }

    /// Puts `clips` on the track in place of what it has in `start..end`.
    fn replace_on_track(
        &mut self,
        track: TrackId,
        start: f64,
        end: f64,
        mut clips: Vec<Clip>,
    ) -> Vec<ClipId> {
        let inside = self.split_ranges(&[crate::model::range::TimeRange { track, start, end }]);
        for id in inside {
            self.take_clip(id);
        }
        let mut made = Vec::new();
        for c in &mut clips {
            c.id = self.alloc_clip_id();
            made.push(c.id);
        }
        if let Some(t) = self.find_track_mut(track) {
            t.clips.extend(clips);
        }
        made
    }

    /// Copy Ranges to Track: the layer's `start..end` goes onto the track.
    pub fn take_from_layer(
        &mut self,
        track: TrackId,
        layer: u32,
        start: f64,
        end: f64,
    ) -> Vec<ClipId> {
        let bpm = self.bpm;
        let Some(wanted) = self
            .find_track(track)
            .and_then(|t| t.layers.iter().find(|l| l.id == layer))
            .map(|l| pieces(&l.clips, bpm, start, end))
            .filter(|p| !p.is_empty())
        else {
            return Vec::new();
        };
        self.keep_in_layers(track, start, end);
        self.replace_on_track(track, start, end, wanted)
    }

    /// Replace Event With Next / Previous Layer: the event's stretch takes the
    /// material of the next layer that sounds different. None: there is none.
    pub fn step_layer(&mut self, event: ClipId, forward: bool) -> Option<Vec<ClipId>> {
        let bpm = self.bpm;
        let (t, c) = self.find_clip(event)?;
        let (track, start, end) = (t.id, c.start, c.end());
        let here = pieces(&t.clips, bpm, start, end);
        let differs = |clips: &[Clip]| {
            let there = pieces(clips, bpm, start, end);
            !there.is_empty() && !same_material(&there, &here)
        };
        if !t.layers.iter().any(|l| differs(&l.clips)) {
            return None;
        }
        self.keep_in_layers(track, start, end);
        let layers = &self.find_track(track)?.layers;
        let n = layers.len();
        // The layer the track follows now: one with all of it, or (put together
        // from several) the one its beginning comes from
        let at = layers
            .iter()
            .position(|l| same_material(&pieces(&l.clips, bpm, start, end), &here))
            .or_else(|| {
                let first = here.first()?;
                layers.iter().position(|l| holds(&l.clips, bpm, first))
            })?;
        let next = (1..n)
            .map(|k| if forward { (at + k) % n } else { (at + n - k) % n })
            .find(|&i| differs(&layers[i].clips))
            .map(|i| layers[i].id)?;
        Some(self.take_from_layer(track, next, start, end))
    }

    /// Adds what a record pass made on one track. `takes` are in the order they
    /// were played (more than one with loop recording); the last one ends up on
    /// the track and, when there is a choice, all of them become layers.
    pub fn add_takes(&mut self, track: TrackId, mut takes: Vec<Clip>, keep_old: bool) {
        let Some(last) = takes.last().cloned() else {
            return;
        };
        let first = takes.iter().map(|c| c.start).fold(f64::MAX, f64::min);
        let end = takes.iter().map(|c| c.end()).fold(0.0, f64::max);
        let covers_old = keep_old
            && self
                .find_track(track)
                .is_some_and(|t| !pieces(&t.clips, self.bpm, first, end).is_empty());
        if covers_old {
            self.keep_in_layers(track, first, end);
        }
        if takes.len() > 1 || covers_old {
            for take in takes.drain(..) {
                self.add_layer(track, vec![take]);
            }
        }
        if keep_old {
            self.replace_on_track(track, last.start, last.end(), vec![last]);
        } else {
            let mut clip = last;
            clip.id = self.alloc_clip_id();
            if let Some(t) = self.find_track_mut(track) {
                t.clips.push(clip);
            }
        }
    }

    pub fn delete_layer(&mut self, track: TrackId, layer: u32) {
        if let Some(t) = self.find_track_mut(track) {
            t.layers.retain(|l| l.id != layer);
        }
    }

    /// Layers follow when time is removed from (or silence put into) a track:
    /// `start..end` is cut out (`insert`: opened up at `start`).
    pub fn shift_layers(&mut self, track: TrackId, start: f64, end: f64, insert: bool) {
        let bpm = self.bpm;
        let Some(mut layers) = self.find_track_mut(track).map(|t| std::mem::take(&mut t.layers))
        else {
            return;
        };
        for layer in &mut layers {
            let mut kept = pieces(&layer.clips, bpm, 0.0, start);
            let after = if insert { start } else { end };
            let moved = if insert { end - start } else { start - end };
            kept.extend(
                pieces(&layer.clips, bpm, after, f64::MAX)
                    .into_iter()
                    .map(|mut c| {
                        c.start += moved;
                        c
                    }),
            );
            for c in &mut kept {
                c.id = self.alloc_clip_id();
            }
            layer.clips = kept;
        }
        layers.retain(|l| !l.clips.is_empty());
        if let Some(t) = self.find_track_mut(track) {
            t.layers = layers;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{MidiNote, TrackKind};

    fn part(start: f64, length: f64, pitch: u8) -> Clip {
        let notes = (0..length as usize)
            .map(|k| MidiNote::new(pitch, k as f64, 0.5, 90))
            .collect();
        let mut c = Clip::new(0, "p", ClipContent::Midi { notes });
        (c.start, c.length) = (start, length);
        c
    }

    fn song() -> (Session, TrackId) {
        let mut s = Session::new_song();
        let t = s.create_track("t", TrackKind::Instrument);
        let id = t.id;
        s.tracks.push(t);
        (s, id)
    }

    /// (start, length, pitch) of the events on the track
    fn on_track(s: &Session, track: TrackId) -> Vec<(f64, f64, u8)> {
        let mut all: Vec<_> = s
            .find_track(track)
            .unwrap()
            .clips
            .iter()
            .map(|c| match &c.content {
                ClipContent::Midi { notes } => (c.start, c.length, notes[0].pitch),
                _ => unreachable!(),
            })
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all
    }

    #[test]
    fn loop_takes_become_layers_and_can_be_stepped_through() {
        let (mut s, t) = song();
        let takes = vec![part(4.0, 4.0, 60), part(4.0, 4.0, 62), part(4.0, 4.0, 64)];
        s.add_takes(t, takes, true);
        assert_eq!(on_track(&s, t), [(4.0, 4.0, 64)]);
        assert_eq!(s.find_track(t).unwrap().layers.len(), 3);

        let event = s.find_track(t).unwrap().clips[0].id;
        let next = s.step_layer(event, true).unwrap();
        assert_eq!(on_track(&s, t), [(4.0, 4.0, 60)]);
        s.step_layer(next[0], false).unwrap();
        assert_eq!(on_track(&s, t), [(4.0, 4.0, 64)]);
        // Nothing was added by switching
        assert_eq!(s.find_track(t).unwrap().layers.len(), 3);
    }

    #[test]
    fn stepping_layers_preserves_controller_edits() {
        use crate::model::controls::{Control, Lane};
        let (mut s, t) = song();
        let mut take = part(0.0, 4.0, 62);
        take.controls.push(Control { lane: Lane::Cc(11), beat: 1.0, value: 32 });
        s.add_takes(t, vec![part(0.0, 4.0, 60), take], true);

        // Edit only expression, then switch away and back.
        let clip = &mut s.find_track_mut(t).unwrap().clips[0];
        clip.controls[0].value = 96;
        let event = clip.id;
        let next = s.step_layer(event, true).unwrap();
        s.step_layer(next[0], false).unwrap();
        assert_eq!(s.find_track(t).unwrap().clips[0].controls[0].value, 96);
    }

    #[test]
    fn switching_layers_keeps_the_edited_pattern() {
        let (mut s, t) = song();
        let mut original = part(0.0, 4.0, 60);
        original.pattern = Some(Default::default());
        s.add_takes(t, vec![original], true);
        s.add_takes(t, vec![part(0.0, 4.0, 62)], true);
        let event = s.tracks[0].clips[0].id;
        let pattern = s.step_layer(event, false).unwrap()[0];
        s.find_clip_mut(pattern).unwrap().pattern.as_mut().unwrap().gate = 0.5;
        let next = s.step_layer(pattern, true).unwrap();
        s.step_layer(next[0], false).unwrap();
        assert_eq!(s.tracks[0].clips[0].pattern.unwrap().gate, 0.5);
    }

    fn audio_take(name: &str) -> Clip {
        let content = ClipContent::Audio { path: name.into(), offset_sec: 0.0 };
        let mut c = Clip::new(0, name, content);
        c.length = 4.0;
        c
    }

    #[test]
    fn different_melodyne_sources_can_use_the_same_file() {
        let mut a = audio_take("take.wav");
        let mut b = a.clone();
        a.melodyne = Some(1);
        b.melodyne = Some(2);
        assert!(!same_material(&[a], &[b]));
    }

    #[test]
    fn switching_layers_keeps_event_fx() {
        use crate::model::plugin::{PluginCategory, PluginDescriptor};
        let mut s = Session::new_song();
        let track = s.create_track("Vocal", TrackKind::Audio);
        let t = track.id;
        s.tracks.push(track);
        s.add_takes(t, vec![audio_take("1.wav"), audio_take("2.wav")], true);
        let slot = InsertSlot {
            id: s.alloc_insert_id(),
            plugin: PluginDescriptor {
                name: "EQ".into(),
                vendor: String::new(),
                category: PluginCategory::Effect,
                subcategories: String::new(),
                cid_hex: "1".into(),
                path: Default::default(),
                binary_path: Default::default(),
                format: Default::default(),
            },
            enabled: true,
            state_hex: None,
            deactivated: false,
        };
        let c = &mut s.tracks[0].clips[0];
        let event = c.id;
        c.fx.push(slot);
        let next = s.step_layer(event, true).unwrap();
        s.step_layer(next[0], false).unwrap();
        assert_eq!(s.tracks[0].clips[0].fx.len(), 1);

        // A copied slot alone is not a new take, but a changed setting is.
        let new_id = s.alloc_insert_id();
        s.tracks[0].clips[0].fx[0].id = new_id;
        s.keep_in_layers(t, 0.0, 4.0);
        assert_eq!(s.tracks[0].layers.len(), 3);
        s.tracks[0].clips[0].fx[0].state_hex = Some("01".into());
        s.keep_in_layers(t, 0.0, 4.0);
        assert_eq!(s.tracks[0].layers.len(), 4);
    }

    #[test]
    fn comping_a_range_keeps_the_edited_event() {
        let (mut s, t) = song();
        s.add_takes(t, vec![part(0.0, 4.0, 60), part(0.0, 4.0, 62)], true);
        // Edit what is on the track, then take that half from take 1
        if let ClipContent::Midi { notes } = &mut s.find_track_mut(t).unwrap().clips[0].content {
            notes[2].pitch = 70;
        }
        let first = s.find_track(t).unwrap().layers[0].id;
        s.take_from_layer(t, first, 2.0, 4.0);
        assert_eq!(on_track(&s, t), [(0.0, 2.0, 62), (2.0, 2.0, 60)]);
        // The edit went into a third layer
        let layers = &s.find_track(t).unwrap().layers;
        assert_eq!(layers.len(), 3);
        assert!(matches!(&layers[2].clips[0].content,
            ClipContent::Midi { notes } if notes[0].pitch == 70));
        // A track put together from takes needs no further layer
        let second = s.find_track(t).unwrap().layers[1].id;
        s.take_from_layer(t, second, 0.0, 2.0);
        s.take_from_layer(t, first, 0.0, 4.0);
        assert_eq!(s.find_track(t).unwrap().layers.len(), 3);
        let half = s.find_track(t).unwrap().clips[0].id;
        assert!(s.step_layer(half, true).is_some());
        assert_eq!(s.find_track(t).unwrap().layers.len(), 3);
    }

    #[test]
    fn recording_over_events_keeps_them_in_a_layer() {
        let (mut s, t) = song();
        s.add_takes(t, vec![part(0.0, 8.0, 60)], true);
        assert!(s.find_track(t).unwrap().layers.is_empty());
        s.add_takes(t, vec![part(4.0, 4.0, 62)], true);
        assert_eq!(on_track(&s, t), [(0.0, 4.0, 60), (4.0, 4.0, 62)]);
        assert_eq!(s.find_track(t).unwrap().layers.len(), 2);
        // Without "takes to layers" both stay on the track
        s.add_takes(t, vec![part(4.0, 4.0, 64)], false);
        assert_eq!(on_track(&s, t).len(), 3);
    }

    #[test]
    fn layers_follow_removed_and_inserted_time() {
        let (mut s, t) = song();
        s.add_takes(t, vec![part(0.0, 8.0, 60), part(0.0, 8.0, 62)], true);
        let spans = |s: &Session| -> Vec<(f64, f64)> {
            s.find_track(t).unwrap().layers[0]
                .clips
                .iter()
                .map(|c| (c.start, c.length))
                .collect()
        };
        s.shift_layers(t, 2.0, 4.0, false);
        assert_eq!(spans(&s), [(0.0, 2.0), (2.0, 4.0)]);
        s.shift_layers(t, 1.0, 3.0, true);
        assert_eq!(spans(&s), [(0.0, 1.0), (3.0, 1.0), (4.0, 4.0)]);
    }

    #[test]
    fn record_plans() {
        let (mut s, _) = song();
        (s.loop_start, s.loop_end) = (8.0, 16.0);
        let plain = s.record_plan(4.0, false);
        assert_eq!((plain.start_at, plain.from, plain.to), (4.0, 4.0, None));
        assert_eq!((plain.count_in, plain.loops), (0.0, None));

        s.loop_enabled = true;
        s.record.precount = true;
        let looped = s.record_plan(8.0, false);
        assert_eq!((looped.count_in, looped.loops), (4.0, Some((8.0, 16.0))));
        // Pressed while playing: no count-in
        assert_eq!(s.record_plan(9.0, true).count_in, 0.0);

        s.record.precount = false;
        s.record.autopunch = true;
        let punch = s.record_plan(4.0, false);
        assert_eq!((punch.start_at, punch.from, punch.to), (4.0, 8.0, Some(16.0)));
        assert_eq!(punch.loops, None);
        assert_eq!(s.record_plan(20.0, false).start_at, 8.0);

        s.record.preroll = true;
        let rolled = s.record_plan(20.0, false);
        assert_eq!((rolled.start_at, rolled.from), (4.0, 8.0));
        s.record.autopunch = false;
        s.loop_enabled = false;
        let rolled = s.record_plan(2.0, false);
        assert_eq!((rolled.start_at, rolled.from), (0.0, 2.0));
    }
}
