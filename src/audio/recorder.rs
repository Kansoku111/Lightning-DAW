use crate::audio::{RecMsg, RetroEvent};
use crate::model::controls::{Control, Lane};
use crate::model::session::{MidiNote, TrackId, BEATS_PER_BAR};
use crate::model::takes::RecordPlan;
use crate::vst3_host::MidiEvent;
use std::collections::{BTreeMap, HashMap};

/// A note struck this much before punch-in still counts, as played on it
const EARLY_NOTE: f64 = 0.125;
/// A last loop round shorter than this (beats) is only the player stopping
const SHORTEST_TAKE: f64 = 1.0;

/// Collects what the engine captured during one record pass. With loop
/// recording each round of the loop is a take of its own (`pass`).
pub struct Recorder {
    plan: RecordPlan,
    samples_per_beat: f64,
    /// (track, pass) -> (song position, first frame index, interleaved samples)
    audio: BTreeMap<(TrackId, u32), (f64, u64, Vec<f32>)>,
    /// Frames filled with silence because blocks never arrived
    pub lost_frames: u64,
    midi: BTreeMap<(TrackId, u32), Vec<MidiNote>>,
    /// Controllers and pitch bend played, in song positions
    controls: BTreeMap<(TrackId, u32), Vec<Control>>,
    /// (track, pitch) -> (pass, start beat, velocity)
    open: HashMap<(TrackId, u8), (u32, f64, u8)>,
    first_pass: Option<u32>,
    last_pass: u32,
}

pub struct AudioTake {
    pub track: TrackId,
    pub start: f64,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

pub struct MidiPart {
    pub track: TrackId,
    pub start: f64,
    pub length: f64,
    /// Relative to `start`
    pub notes: Vec<MidiNote>,
    /// Relative to `start`
    pub controls: Vec<Control>,
}

impl Recorder {
    pub fn new(plan: RecordPlan, samples_per_beat: f64) -> Self {
        Self {
            plan,
            samples_per_beat,
            audio: BTreeMap::new(),
            midi: BTreeMap::new(),
            controls: BTreeMap::new(),
            open: HashMap::new(),
            lost_frames: 0,
            first_pass: None,
            last_pass: 0,
        }
    }

    /// Where the take now being recorded started (for the arrangement).
    pub fn shown_from(&self) -> f64 {
        match self.plan.loops {
            Some((start, _)) if self.first_pass.is_some_and(|p| self.last_pass > p) => start,
            _ => self.plan.from,
        }
    }

    pub fn feed(&mut self, msg: RecMsg) {
        let pass = match msg {
            RecMsg::Audio { pass, .. } | RecMsg::Midi { pass, .. } | RecMsg::Round { pass } => pass,
        };
        // A round counts even when nothing was played in it
        if !matches!(msg, RecMsg::Round { .. }) {
            self.first_pass = Some(self.first_pass.map_or(pass, |p| p.min(pass)));
        }
        self.last_pass = self.last_pass.max(pass);
        match msg {
            RecMsg::Round { .. } => {}
            RecMsg::Audio {
                track,
                pass,
                beat,
                frame,
                samples,
            } => {
                let (_, base, buf) = self
                    .audio
                    .entry((track, pass))
                    .or_insert_with(|| (beat, frame, Vec::new()));
                // Keep every block at its own position: a lost block becomes silence
                let at = (frame.saturating_sub(*base) * 2) as usize;
                if buf.len() < at {
                    self.lost_frames += ((at - buf.len()) / 2) as u64;
                    buf.resize(at, 0.0);
                }
                buf.truncate(at);
                buf.extend_from_slice(&samples);
            }
            RecMsg::Midi {
                track,
                pass,
                beat,
                event,
            } => match event {
                MidiEvent::NoteOn { note, velocity, .. } => {
                    self.close_note(track, note, pass, beat);
                    let vel = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
                    self.open.insert((track, note), (pass, beat, vel));
                }
                MidiEvent::NoteOff { note, .. } => self.close_note(track, note, pass, beat),
                MidiEvent::ControlChange { cc, value, .. } => {
                    let lane = Lane::Cc(cc);
                    let value = lane.denormalized(value);
                    self.controls.entry((track, pass)).or_default().push(Control { lane, beat, value });
                }
                MidiEvent::PitchBend { value, .. } => {
                    let value = Lane::Bend.denormalized(value);
                    let point = Control { lane: Lane::Bend, beat, value };
                    self.controls.entry((track, pass)).or_default().push(point);
                }
            },
        }
    }

    fn close_note(&mut self, track: TrackId, pitch: u8, pass: u32, beat: f64) {
        let Some((on_pass, start, velocity)) = self.open.remove(&(track, pitch)) else {
            return;
        };
        // Held over the loop end: it ends there
        let end = match self.plan.loops {
            Some((_, end)) if pass > on_pass => end,
            _ => beat,
        };
        self.midi
            .entry((track, on_pass))
            .or_default()
            .push(note_of(pitch, start, end, velocity));
    }

    /// Fills blocks lost at the end of the take, so each take spans the whole pass.
    pub fn pad_to(&mut self, total_frames: u64) {
        let mut last: HashMap<TrackId, u32> = HashMap::new();
        for &(track, pass) in self.audio.keys() {
            last.insert(track, pass);
        }
        for (key, (_, base, buf)) in &mut self.audio {
            if last.get(&key.0) != Some(&key.1) {
                continue;
            }
            let want = (total_frames.saturating_sub(*base) * 2) as usize;
            if buf.len() < want {
                self.lost_frames += ((want - buf.len()) / 2) as u64;
                buf.resize(want, 0.0);
            }
        }
    }

    /// Closes held notes at `stop` and returns audio takes and parts, each in
    /// the order they were played.
    pub fn finish(mut self, stop: f64) -> (Vec<AudioTake>, Vec<MidiPart>) {
        let held: Vec<(TrackId, u8)> = self.open.keys().copied().collect();
        let last_pass = self.last_pass;
        for (track, pitch) in held {
            let at = self.open[&(track, pitch)].1;
            self.close_note(track, pitch, last_pass, stop.max(at));
        }
        let first_pass = self.first_pass.unwrap_or(0);
        let RecordPlan {
            from, to, loops, ..
        } = self.plan;
        let spb = self.samples_per_beat.max(1.0);

        // Count a controller-only part too, without counting notes and controls twice.
        for key in self.controls.keys() {
            self.midi.entry(*key).or_default();
        }
        // The rounds each track has, to tell a cut-off last one
        let mut rounds: HashMap<TrackId, usize> = HashMap::new();
        for &(track, _) in self.audio.keys().chain(self.midi.keys()) {
            *rounds.entry(track).or_default() += 1;
        }
        let cut_off = |track: TrackId, pass: u32| {
            loops.is_some_and(|(start, _)| {
                pass == last_pass && rounds[&track] > 1 && stop - start < SHORTEST_TAKE
            })
        };

        let mut audio = Vec::new();
        for (&(track, pass), (start, _, samples)) in &self.audio {
            if cut_off(track, pass) {
                continue;
            }
            let mut start = *start;
            let mut samples = &samples[..];
            // Before punch-in (only the first round has a lead-in)
            if pass == first_pass && from > start {
                let skip = ((from - start) * spb).round() as usize * 2;
                samples = &samples[skip.min(samples.len())..];
                start = from;
            }
            if let Some(to) = to {
                let keep = ((to - start).max(0.0) * spb).round() as usize * 2;
                samples = &samples[..keep.min(samples.len())];
            }
            if samples.len() < 2 {
                continue;
            }
            audio.push(AudioTake {
                track,
                start,
                left: samples.iter().step_by(2).copied().collect(),
                right: samples.iter().skip(1).step_by(2).copied().collect(),
            });
        }

        let mut parts = Vec::new();
        for (&(track, pass), notes) in &self.midi {
            if cut_off(track, pass) {
                continue;
            }
            let lead_in = pass == first_pass;
            let mut kept: Vec<MidiNote> = notes
                .iter()
                .filter(|n| !lead_in || n.start >= from - EARLY_NOTE)
                .filter(|n| to.is_none_or(|to| n.start < to))
                .map(|n| {
                    let mut n = *n;
                    let end = (n.start + n.length).min(to.unwrap_or(f64::MAX));
                    if lead_in {
                        n.start = n.start.max(from);
                    }
                    n.length = (end - n.start).max(1.0 / 64.0);
                    n
                })
                .collect();
            let moves: Vec<Control> = self
                .controls
                .get(&(track, pass))
                .map(|all| {
                    all.iter()
                        .filter(|c| !lead_in || c.beat >= from)
                        .filter(|c| to.is_none_or(|to| c.beat < to))
                        .copied()
                        .collect()
                })
                .unwrap_or_default();
            if kept.is_empty() && moves.is_empty() {
                continue;
            }
            kept.sort_by(|a, b| a.start.total_cmp(&b.start));
            let bar_before = |b: f64| (b / BEATS_PER_BAR).floor() * BEATS_PER_BAR;
            let bar_after = |b: f64| (b / BEATS_PER_BAR).ceil() * BEATS_PER_BAR;
            let first = kept.iter().map(|n| n.start).chain(moves.iter().map(|c| c.beat)).fold(f64::MAX, f64::min);
            let last = kept
                .iter()
                .map(|n| n.start + n.length)
                .chain(moves.iter().map(|c| c.beat))
                .fold(0.0, f64::max);
            let (start, end) = match loops {
                // Takes of a loop cover the loop
                Some((ls, le)) => (
                    if lead_in {
                        bar_before(first.min(from))
                    } else {
                        ls
                    },
                    le.max(bar_after(last)),
                ),
                None => {
                    let start = bar_before(first.min(from));
                    let stop = to.map_or(stop, |to| stop.min(to));
                    (start, bar_after(last.max(stop)).max(start + BEATS_PER_BAR))
                }
            };
            for n in &mut kept {
                n.start -= start;
            }
            let controls = moves
                .iter()
                .filter(|c| c.beat >= start && c.beat < end)
                .map(|c| Control { beat: c.beat - start, ..*c })
                .collect();
            parts.push(MidiPart {
                track,
                start,
                length: end - start,
                notes: kept,
                controls,
            });
        }
        (audio, parts)
    }
}

fn note_of(pitch: u8, start: f64, end: f64, velocity: u8) -> MidiNote {
    MidiNote::new(pitch, start, (end - start).max(1.0 / 64.0), velocity)
}

/// Recall Retrospective Recording: parts from what was played last without
/// recording. Played along the song, the notes keep their places; played while
/// stopped, the first one goes to `cursor`.
pub fn retro_parts(events: &[RetroEvent], cursor: f64, bpm: f32) -> Vec<MidiPart> {
    let struck = |e: &RetroEvent| matches!(e.event, MidiEvent::NoteOn { .. });
    let Some(last) = events.iter().rev().find(|e| struck(e)) else {
        return Vec::new();
    };
    let run: Vec<&RetroEvent> = events.iter().filter(|e| e.run == last.run).collect();
    let first = run.iter().find(|e| struck(e)).map_or(0.0, |e| e.seconds);
    let at = |e: &RetroEvent| {
        if last.playing {
            e.beat
        } else {
            cursor + (e.seconds - first).max(0.0) * bpm as f64 / 60.0
        }
    };
    let stop = run.last().map_or(cursor, |e| at(e));
    let plan = RecordPlan {
        start_at: 0.0,
        from: run.iter().find(|e| struck(e)).map_or(cursor, |e| at(e)),
        to: None,
        count_in: 0.0,
        loops: None,
    };
    let mut take = Recorder::new(plan, 1.0);
    for e in &run {
        take.feed(RecMsg::Midi {
            track: e.track,
            pass: 0,
            beat: at(e),
            event: e.event,
        });
    }
    take.finish(stop).1
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(from: f64) -> RecordPlan {
        RecordPlan {
            start_at: from,
            from,
            to: None,
            count_in: 0.0,
            loops: None,
        }
    }

    fn note(pass: u32, beat: f64, on: bool, note: u8) -> RecMsg {
        let event = if on {
            MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 1.0,
            }
        } else {
            MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            }
        };
        RecMsg::Midi {
            track: 7,
            pass,
            beat,
            event,
        }
    }

    fn audio(pass: u32, beat: f64, frame: u64, samples: Vec<f32>) -> RecMsg {
        RecMsg::Audio {
            track: 3,
            pass,
            beat,
            frame,
            samples,
        }
    }

    fn spans(parts: &[MidiPart]) -> Vec<(f64, f64, usize)> {
        parts
            .iter()
            .map(|p| (p.start, p.length, p.notes.len()))
            .collect()
    }

    #[test]
    fn controller_moves_stay_in_the_part() {
        let ev = |beat: f64, event: MidiEvent| RecMsg::Midi { track: 7, pass: 0, beat, event };
        let mut r = Recorder::new(plan(5.0), 1.0);
        // Before punch-in: not kept
        r.feed(ev(4.5, MidiEvent::ControlChange { channel: 0, cc: 1, value: 1.0 }));
        r.feed(note(0, 5.5, true, 60));
        r.feed(ev(5.75, MidiEvent::ControlChange { channel: 0, cc: 1, value: 64.0 / 127.0 }));
        r.feed(ev(6.5, MidiEvent::PitchBend { channel: 0, value: 1.0 }));
        r.feed(note(0, 7.0, false, 60));
        let (_, parts) = r.finish(9.0);
        let got: Vec<(Lane, f64, i32)> = parts[0].controls.iter().map(|c| (c.lane, c.beat, c.value)).collect();
        assert_eq!(got, vec![(Lane::Cc(1), 1.75, 64), (Lane::Bend, 2.5, 8191)]);

        // Only the wheel moved: still a part
        let mut r = Recorder::new(plan(0.0), 1.0);
        r.feed(ev(1.0, MidiEvent::PitchBend { channel: 0, value: 0.0 }));
        let (_, parts) = r.finish(2.0);
        assert_eq!((parts.len(), parts[0].controls[0].value), (1, -8192));
    }

    #[test]
    fn loop_recording_keeps_a_bend_only_take() {
        let mut p = plan(4.0);
        p.loops = Some((4.0, 8.0));
        let bend = |pass, beat| RecMsg::Midi {
            track: 7,
            pass,
            beat,
            event: MidiEvent::PitchBend { channel: 0, value: 1.0 },
        };
        let mut r = Recorder::new(p, 1.0);
        r.feed(bend(0, 5.0));
        let (_, parts) = r.finish(6.0);
        assert_eq!(spans(&parts), [(4.0, 4.0, 0)]);
        assert_eq!(parts[0].controls, [Control { lane: Lane::Bend, beat: 1.0, value: 8191 }]);

        // That round counts when deciding whether to drop a short final round.
        let mut r = Recorder::new(p, 1.0);
        r.feed(bend(0, 5.0));
        r.feed(note(1, 4.25, true, 60));
        assert_eq!(spans(&r.finish(4.5).1), [(4.0, 4.0, 0)]);
    }

    #[test]
    fn midi_take_becomes_bar_aligned_part() {
        let mut r = Recorder::new(plan(5.0), 1.0);
        r.feed(note(0, 5.5, true, 60));
        r.feed(note(0, 6.0, false, 60));
        r.feed(note(0, 7.0, true, 64)); // still held at stop
        let (audio, parts) = r.finish(9.0);
        assert!(audio.is_empty());
        assert_eq!(parts.len(), 1);
        let p = &parts[0];
        assert_eq!((p.track, p.start, p.length), (7, 4.0, 8.0));
        assert_eq!(p.notes.len(), 2);
        assert_eq!(
            (p.notes[0].pitch, p.notes[0].start, p.notes[0].length),
            (60, 1.5, 0.5)
        );
        assert_eq!(
            (p.notes[1].pitch, p.notes[1].start, p.notes[1].length),
            (64, 3.0, 2.0)
        );
        assert_eq!(p.notes[1].velocity, 127);
    }

    #[test]
    fn audio_take_keeps_first_block_position() {
        let mut r = Recorder::new(plan(2.0), 10.0);
        r.feed(audio(0, 2.0, 0, vec![0.1, 0.2, 0.3, 0.4]));
        r.feed(audio(0, 2.1, 2, vec![0.5, 0.6]));
        let (audio, parts) = r.finish(3.0);
        assert!(parts.is_empty());
        assert_eq!(audio[0].start, 2.0);
        assert_eq!(audio[0].left, vec![0.1, 0.3, 0.5]);
        assert_eq!(audio[0].right, vec![0.2, 0.4, 0.6]);
    }

    #[test]
    fn lost_block_becomes_silence_not_a_shift() {
        let mut r = Recorder::new(plan(0.0), 10.0);
        r.feed(audio(0, 0.0, 0, vec![1.0, 1.0]));
        // frames 1..3 never arrived
        r.feed(audio(0, 0.1, 3, vec![0.5, 0.5]));
        assert_eq!(r.lost_frames, 2);
        // and the last block never arrived either
        r.pad_to(5);
        assert_eq!(r.lost_frames, 3);
        let (audio, _) = r.finish(1.0);
        assert_eq!(audio[0].left, vec![1.0, 0.0, 0.0, 0.5, 0.0]);
    }

    #[test]
    fn punch_range_trims_audio_and_notes() {
        let mut p = plan(2.0);
        p.to = Some(4.0);
        // One frame per beat, playing from beat 0 to 6
        let mut r = Recorder::new(p, 1.0);
        let frames: Vec<f32> = (0..6).flat_map(|i| [i as f32, i as f32]).collect();
        r.feed(audio(0, 0.0, 0, frames));
        r.feed(note(0, 1.0, true, 50)); // before punch-in
        r.feed(note(0, 1.5, false, 50));
        r.feed(note(0, 1.9, true, 60)); // a hair early
        r.feed(note(0, 5.0, false, 60)); // held past punch-out
        r.feed(note(0, 4.5, true, 70)); // after punch-out
        let (audio, parts) = r.finish(6.0);
        assert_eq!((audio[0].start, audio[0].left.as_slice()), (2.0, &[2.0, 3.0][..]));
        let n = &parts[0].notes;
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].pitch, n[0].start, n[0].length), (60, 2.0, 2.0));
    }

    #[test]
    fn loop_recording_makes_one_take_per_round() {
        let mut p = plan(4.0);
        p.loops = Some((4.0, 8.0));
        let mut r = Recorder::new(p, 1.0);
        r.feed(audio(0, 4.0, 0, vec![0.1; 8]));
        r.feed(note(0, 7.0, true, 60)); // held over the loop end
        r.feed(audio(1, 4.0, 4, vec![0.2; 8]));
        r.feed(note(1, 5.0, false, 60));
        r.feed(note(1, 6.0, true, 62));
        assert_eq!(r.shown_from(), 4.0);
        // The third round is barely started when the player stops
        r.feed(RecMsg::Round { pass: 2 });
        r.feed(audio(2, 4.0, 8, vec![0.3; 1]));
        let (audio, parts) = r.finish(4.5);
        assert_eq!(audio.len(), 2);
        assert_eq!(audio[1].left, vec![0.2; 4]);
        assert_eq!(spans(&parts), [(4.0, 4.0, 1), (4.0, 4.0, 1)]);
        assert_eq!(parts[0].notes[0].length, 1.0);

        // Stopping early in a silent round does not drop the take before it
        let mut r = Recorder::new(p, 1.0);
        r.feed(note(0, 5.0, true, 60));
        r.feed(note(0, 6.0, false, 60));
        r.feed(RecMsg::Round { pass: 1 });
        r.feed(note(1, 5.0, true, 62));
        r.feed(note(1, 6.0, false, 62));
        r.feed(RecMsg::Round { pass: 2 });
        assert_eq!(r.finish(4.5).1.len(), 2);
    }

    #[test]
    fn retrospective_take() {
        let event = |run, playing, beat, seconds, on, pitch: u8| RetroEvent {
            track: 7,
            run,
            playing,
            beat,
            seconds,
            event: match note(0, 0.0, on, pitch) {
                RecMsg::Midi { event, .. } => event,
                _ => unreachable!(),
            },
        };
        // Played while the song ran: the notes keep their places
        let played = [
            event(1, true, 9.0, 1.0, true, 60),
            event(1, true, 9.5, 1.2, false, 60),
        ];
        let parts = retro_parts(&played, 0.0, 120.0);
        assert_eq!(spans(&parts), [(8.0, 4.0, 1)]);
        assert_eq!(parts[0].notes[0].start, 1.0);
        // Played later while stopped: only that, starting at the cursor
        let mut both = played.to_vec();
        both.push(event(2, false, 0.0, 5.0, true, 64));
        both.push(event(2, false, 0.0, 5.5, false, 64));
        let parts = retro_parts(&both, 16.0, 120.0);
        assert_eq!(spans(&parts), [(16.0, 4.0, 1)]);
        assert_eq!(parts[0].notes[0].length, 1.0);
        assert!(retro_parts(&[], 0.0, 120.0).is_empty());
    }
}
