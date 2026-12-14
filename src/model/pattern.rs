//! Pattern events (Studio One "Insert Pattern"): a grid of steps that repeats
//! for as long as the event lasts. The grid is the event's own notes, each on a
//! step of the first pass; `Pattern` says how long that pass is and how it is
//! played.

use crate::model::session::{Clip, ClipContent, ClipId, MidiNote, Session, Track};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;

/// Velocity a step is entered with, and with an accent on it.
pub const NORMAL: u8 = 95;
pub const ACCENTED: u8 = 127;

pub const STEP_RANGE: std::ops::RangeInclusive<u32> = 2..=64;

/// Step lengths in beats.
pub const RESOLUTIONS: [(&str, f64); 7] = [
    ("1/4", 1.0),
    ("1/8", 0.5),
    ("1/8T", 1.0 / 3.0),
    ("1/16", 0.25),
    ("1/16T", 1.0 / 6.0),
    ("1/32", 0.125),
    ("1/64", 0.0625),
];

const EPS: f64 = 1e-9;

fn one() -> f32 {
    1.0
}

fn default_accent() -> f32 {
    0.3
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub steps: u32,
    /// Length of one step in beats
    pub step: f64,
    /// 0 to 1: how late every second step comes (1 = half a step)
    #[serde(default)]
    pub swing: f32,
    /// Note length as a part of the step (1 = all of it)
    #[serde(default = "one")]
    pub gate: f32,
    /// 0 to 1: how much louder an accented step plays
    #[serde(default = "default_accent")]
    pub accent: f32,
    /// Rows are pitches of a keyboard rather than drums
    #[serde(default)]
    pub melodic: bool,
    /// Beats into the pattern at which the event starts (after a split or a trim)
    #[serde(default)]
    pub offset: f64,
}

impl Default for Pattern {
    fn default() -> Self {
        Self {
            steps: 16,
            step: 0.25,
            swing: 0.0,
            gate: 1.0,
            accent: default_accent(),
            melodic: false,
            offset: 0.0,
        }
    }
}

impl Pattern {
    /// Length of one pass in beats.
    pub fn cycle(&self) -> f64 {
        self.steps as f64 * self.step
    }

    /// The step a note of the grid sits on.
    pub fn step_of(&self, start: f64) -> u32 {
        (start / self.step).round().max(0.0) as u32
    }

    /// The offset an event has when it starts `beats` later than it does now.
    pub fn offset_after(&self, beats: f64) -> f64 {
        let cycle = self.cycle();
        let at = (self.offset + beats).rem_euclid(cycle);
        if cycle - at < EPS {
            0.0
        } else {
            at
        }
    }

    fn note_steps(&self, n: &MidiNote) -> std::ops::Range<u32> {
        let first = self.step_of(n.start);
        let count = (n.length / self.step).round().max(1.0) as u32;
        first..first + count
    }

    /// The note of `pitch` that covers `step`.
    pub fn note_at(&self, notes: &[MidiNote], pitch: u8, step: u32) -> Option<usize> {
        notes.iter().position(|n| n.pitch == pitch && self.note_steps(n).contains(&step))
    }

    /// One note from step `from` to step `to` (both included), replacing what is
    /// there.
    pub fn put(&self, notes: &mut Vec<MidiNote>, pitch: u8, from: u32, to: u32, velocity: u8) {
        let to = to.max(from).min(self.steps.saturating_sub(1));
        for step in from..=to {
            while let Some(i) = self.note_at(notes, pitch, step) {
                notes.remove(i);
            }
        }
        let length = (to - from + 1) as f64 * self.step;
        notes.push(MidiNote::new(pitch, from as f64 * self.step, length, velocity));
    }

    /// Studio One "Duplicate": the used beginning (4, 8, 16… steps) is copied
    /// right after itself, onto steps that are still free.
    pub fn duplicate(&self, notes: &mut Vec<MidiNote>) {
        let used = notes
            .iter()
            .map(|n| self.note_steps(n))
            .filter(|steps| steps.start < self.steps)
            .map(|steps| steps.end.min(self.steps))
            .max();
        let Some(used) = used else {
            return;
        };
        let span = used.max(4).next_power_of_two();
        let copies: Vec<(u8, u32, u32, u8)> = notes
            .iter()
            .filter_map(|n| {
                let steps = self.note_steps(n);
                (steps.start < span && steps.start + span < self.steps)
                    .then_some((n.pitch, steps.start + span, steps.end + span - 1, n.velocity))
            })
            .collect();
        for (pitch, from, to, velocity) in copies {
            if self.note_at(notes, pitch, from).is_none() {
                self.put(notes, pitch, from, to, velocity);
            }
        }
    }
}

impl Clip {
    /// What the event plays, in beats from its start.
    pub fn played_notes(&self) -> Cow<'_, [MidiNote]> {
        let ClipContent::Midi { notes } = &self.content else {
            return Cow::Borrowed(&[]);
        };
        let Some(p) = self.pattern.filter(|p| p.cycle() > EPS) else {
            // Ordinary, untrimmed parts already contain exactly what plays.
            if notes.iter().all(|n| {
                n.start >= 0.0 && n.start < self.length && n.length <= self.length - n.start
            }) {
                return Cow::Borrowed(notes);
            }
            return notes
                .iter()
                .filter(|n| n.start >= 0.0 && n.start < self.length)
                .map(|n| MidiNote {
                    length: n.length.min(self.length - n.start),
                    ..*n
                })
                .collect();
        };
        let cycle = p.cycle();
        let mut out: Vec<MidiNote> = Vec::new();
        let mut at = -p.offset.rem_euclid(cycle);
        while at < self.length - EPS {
            for n in notes.iter().filter(|n| n.start >= 0.0 && n.start < cycle - EPS) {
                let late = if p.step_of(n.start) % 2 == 1 {
                    p.swing as f64 * p.step * 0.5
                } else {
                    0.0
                };
                let start = at + n.start + late;
                if start < -EPS || start >= self.length - EPS {
                    continue;
                }
                let start = start.max(0.0);
                // The gate shortens or lengthens the last step of a tie only
                let tied = (n.length - p.step).max(0.0);
                let velocity = if n.velocity > NORMAL {
                    NORMAL + ((127 - NORMAL) as f32 * p.accent).round() as u8
                } else {
                    n.velocity
                };
                let length = (tied + p.gate as f64 * p.step).min(self.length - start);
                out.push(MidiNote::new(n.pitch, start, length, velocity));
            }
            at += cycle;
        }
        out.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
        // A long gate must not run into the next note of the same pitch
        for i in 0..out.len() {
            let next = out[i + 1..].iter().find(|n| n.pitch == out[i].pitch);
            if let Some(next) = next.map(|n| n.start) {
                out[i].length = out[i].length.min(next - out[i].start);
            }
        }
        Cow::Owned(out)
    }

    /// New pattern settings. Steps keep their place on the grid; an event that was
    /// exactly one pass long stays exactly one pass long.
    pub fn set_pattern(&mut self, new: Pattern) {
        let Some(old) = self.pattern else {
            return;
        };
        let one_pass = (self.length - old.cycle()).abs() < EPS && old.offset < EPS;
        if old.step != new.step {
            if let ClipContent::Midi { notes } = &mut self.content {
                let ratio = new.step / old.step;
                for n in notes.iter_mut() {
                    n.start *= ratio;
                    n.length *= ratio;
                }
            }
        }
        let mut new = new;
        new.offset = new.offset.rem_euclid(new.cycle());
        self.pattern = Some(new);
        if one_pass {
            self.length = new.cycle();
        }
    }
}

impl Session {
    /// Studio One "Convert Pattern to Part": the notes as they play.
    pub fn pattern_to_part(&mut self, id: ClipId) -> Option<(&Track, &Clip)> {
        let clip = self.find_clip_mut(id)?;
        clip.pattern?;
        clip.content = ClipContent::Midi { notes: clip.played_notes().into_owned() };
        clip.pattern = None;
        // The expanded notes belong to this event, not to the shared step grid.
        if clip.shared.is_some() {
            self.separate_shared(&[id]);
        }
        self.find_clip(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(length: f64, notes: Vec<MidiNote>) -> Clip {
        let mut c = Clip::new(1, "p", ClipContent::Midi { notes });
        c.length = length;
        c.pattern = Some(Pattern {
            steps: 4,
            ..Default::default()
        });
        c
    }

    fn song_with(clip: Clip) -> Session {
        use crate::model::session::TrackKind;

        let mut s = Session::new_song();
        let mut track = s.create_track("Inst", TrackKind::Instrument);
        track.clips.push(clip);
        s.tracks.push(track);
        s
    }

    fn starts(c: &Clip) -> Vec<f64> {
        c.played_notes().iter().map(|n| n.start).collect()
    }

    #[test]
    fn ordinary_parts_borrow_only_when_no_trimming_is_needed() {
        let note = MidiNote::new(60, 1.0, 1.0, 90);
        let mut c = event(2.0, vec![note]);
        c.pattern = None;
        assert!(matches!(c.played_notes(), Cow::Borrowed(_)));
        c.length = 1.5;
        assert_eq!(c.played_notes().as_ref(), [MidiNote { length: 0.5, ..note }]);
        c.length = 1.0;
        assert!(c.played_notes().is_empty());
        c.length = 2.0;
        assert_eq!(c.played_notes().as_ref(), [note]);
    }

    #[test]
    fn repeats_to_the_end_of_the_event() {
        let c = event(2.5, vec![MidiNote::new(36, 0.0, 0.25, NORMAL)]);
        assert_eq!(starts(&c), vec![0.0, 1.0, 2.0]);
    }

    #[test]
    fn splitting_keeps_the_rhythm_in_place() {
        let notes = vec![
            MidiNote::new(36, 0.0, 0.25, NORMAL),
            MidiNote::new(38, 0.5, 0.25, NORMAL),
        ];
        let c = event(2.0, notes);
        let (left, right) = c.split(0.75, 120.0, 2).unwrap();
        assert_eq!(starts(&left), vec![0.0, 0.5]);
        // Song positions 1.0 and 1.5, counted from the cut at 0.75
        assert_eq!(starts(&right), vec![0.25, 0.75]);
    }

    #[test]
    fn swing_gate_and_accent_change_how_it_plays() {
        let notes = vec![
            MidiNote::new(36, 0.0, 0.5, ACCENTED),
            MidiNote::new(42, 0.25, 0.25, NORMAL),
        ];
        let mut c = event(1.0, notes);
        let p = c.pattern.as_mut().unwrap();
        (p.swing, p.gate, p.accent) = (1.0, 0.5, 0.5);
        let played = c.played_notes();
        assert_eq!((played[0].start, played[0].length, played[0].velocity), (0.0, 0.375, 111));
        assert_eq!((played[1].start, played[1].length), (0.375, 0.125));
    }

    #[test]
    fn long_gate_stops_at_the_next_hit() {
        let notes = vec![
            MidiNote::new(36, 0.0, 0.25, NORMAL),
            MidiNote::new(36, 0.25, 0.25, NORMAL),
        ];
        let mut c = event(1.0, notes);
        c.pattern.as_mut().unwrap().gate = 2.0;
        assert_eq!(c.played_notes()[0].length, 0.25);
    }

    #[test]
    fn steps_can_be_put_tied_and_duplicated() {
        let p = Pattern::default();
        let mut notes = Vec::new();
        p.put(&mut notes, 36, 0, 0, NORMAL);
        p.duplicate(&mut notes);
        // Step 1 is copied to step 5
        assert!(p.note_at(&notes, 36, 4).is_some());
        p.put(&mut notes, 36, 6, 7, NORMAL);
        p.duplicate(&mut notes);
        let mut steps: Vec<u32> = notes.iter().map(|n| p.step_of(n.start)).collect();
        steps.sort_unstable();
        assert_eq!(steps, vec![0, 4, 6, 8, 12, 14]);
        assert_eq!(p.note_at(&notes, 36, 15), p.note_at(&notes, 36, 14));
    }

    #[test]
    fn duplicate_counts_all_steps_of_a_tie() {
        let p = Pattern::default();
        let mut notes = Vec::new();
        p.put(&mut notes, 36, 0, 7, NORMAL);
        p.duplicate(&mut notes);
        assert_eq!(
            notes,
            [MidiNote::new(36, 0.0, 2.0, NORMAL), MidiNote::new(36, 2.0, 2.0, NORMAL)]
        );
    }

    #[test]
    fn converting_a_trimmed_shared_pattern_keeps_the_original_notes() {
        let notes = vec![
            MidiNote::new(36, 0.0, 0.25, NORMAL),
            MidiNote::new(38, 2.0, 0.25, NORMAL),
        ];
        let mut original = event(4.0, notes);
        original.pattern = Some(Pattern::default());
        let id = original.id;
        let mut s = song_with(original);
        let copy = s.duplicate_events(&[id], true)[0];
        s.find_clip_mut(copy).unwrap().length = 2.0;
        s.pattern_to_part(copy).unwrap();
        // The pattern editor syncs the open clip even on the frame it was converted.
        s.sync_shared(copy);
        assert_eq!(starts(s.find_clip(copy).unwrap().1), [0.0]);
        assert_eq!(starts(s.find_clip(id).unwrap().1), [0.0, 2.0]);
        assert!(s.find_clip(copy).unwrap().1.shared.is_none());
        assert!(s.find_clip(id).unwrap().1.shared.is_none());
    }

    #[test]
    fn converting_the_original_keeps_the_other_patterns_linked() {
        let original = event(1.0, vec![MidiNote::new(36, 0.25, 0.25, NORMAL)]);
        let id = original.id;
        let mut s = song_with(original);
        let b = s.duplicate_events(&[id], true)[0];
        let c = s.duplicate_events(&[b], true)[0];
        s.pattern_to_part(id).unwrap();
        s.find_clip_mut(b).unwrap().pattern.as_mut().unwrap().swing = 1.0;
        s.sync_shared(b);
        assert_eq!(starts(s.find_clip(c).unwrap().1), [0.375]);
        assert_eq!(starts(s.find_clip(id).unwrap().1), [0.25]);
    }

    #[test]
    fn converting_a_regular_part_does_not_break_sharing() {
        let mut part = event(1.0, Vec::new());
        part.pattern = None;
        let id = part.id;
        let mut s = song_with(part);
        let copy = s.duplicate_events(&[id], true)[0];
        assert!(s.pattern_to_part(copy).is_none());
        assert_eq!(s.find_clip(copy).unwrap().1.shared, Some(id));
    }

    #[test]
    fn new_resolution_keeps_the_grid_and_one_pass_stays_one_pass() {
        let mut c = event(1.0, vec![MidiNote::new(36, 0.5, 0.25, NORMAL)]);
        let mut p = c.pattern.unwrap();
        p.step = 0.5;
        c.set_pattern(p);
        assert_eq!(c.length, 2.0);
        assert_eq!(starts(&c), vec![1.0]);
        let id = c.id;
        let mut s = song_with(c);
        let (_, part) = s.pattern_to_part(id).unwrap();
        assert!(part.pattern.is_none());
        assert_eq!(starts(part), vec![1.0]);
    }
}
