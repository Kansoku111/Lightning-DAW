use crate::audio::RecMsg;
use crate::model::session::{MidiNote, TrackId, BEATS_PER_BAR};
use crate::vst3_host::MidiEvent;
use std::collections::HashMap;

/// Collects what the engine captured during one record pass.
pub struct Recorder {
    pub start: f64,
    /// (song position, first frame index, interleaved samples)
    audio: HashMap<TrackId, (f64, u64, Vec<f32>)>,
    /// Frames filled with silence because blocks never arrived
    pub lost_frames: u64,
    midi: HashMap<TrackId, MidiTake>,
}

#[derive(Default)]
struct MidiTake {
    notes: Vec<MidiNote>,
    /// pitch -> (start beat, velocity)
    open: HashMap<u8, (f64, u8)>,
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
}

impl Recorder {
    pub fn new(start: f64) -> Self {
        Self {
            start,
            audio: HashMap::new(),
            midi: HashMap::new(),
            lost_frames: 0,
        }
    }

    pub fn feed(&mut self, msg: RecMsg) {
        match msg {
            RecMsg::Audio {
                track,
                beat,
                frame,
                samples,
            } => {
                let (_, base, buf) = self
                    .audio
                    .entry(track)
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
            RecMsg::Midi { track, beat, event } => {
                let take = self.midi.entry(track).or_default();
                match event {
                    MidiEvent::NoteOn { note, velocity, .. } => {
                        if let Some((s, v)) = take.open.remove(&note) {
                            take.notes.push(note_of(note, s, beat, v));
                        }
                        let vel = (velocity * 127.0).round().clamp(1.0, 127.0) as u8;
                        take.open.insert(note, (beat, vel));
                    }
                    MidiEvent::NoteOff { note, .. } => {
                        if let Some((s, v)) = take.open.remove(&note) {
                            take.notes.push(note_of(note, s, beat, v));
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    /// Fills blocks lost at the end of the take, so each take spans the whole pass.
    pub fn pad_to(&mut self, total_frames: u64) {
        for (_, base, buf) in self.audio.values_mut() {
            let want = (total_frames.saturating_sub(*base) * 2) as usize;
            if buf.len() < want {
                self.lost_frames += ((want - buf.len()) / 2) as u64;
                buf.resize(want, 0.0);
            }
        }
    }

    /// Closes held notes at `stop` and returns audio takes and parts (bar-aligned).
    pub fn finish(self, stop: f64) -> (Vec<AudioTake>, Vec<MidiPart>) {
        let audio = self
            .audio
            .into_iter()
            .filter(|(_, (_, _, s))| s.len() >= 2)
            .map(|(track, (start, _, samples))| {
                let left = samples.iter().step_by(2).copied().collect();
                let right = samples.iter().skip(1).step_by(2).copied().collect();
                AudioTake {
                    track,
                    start,
                    left,
                    right,
                }
            })
            .collect();

        let mut parts = Vec::new();
        for (track, mut take) in self.midi {
            for (pitch, (s, v)) in take.open.drain() {
                take.notes.push(note_of(pitch, s, stop.max(s), v));
            }
            if take.notes.is_empty() {
                continue;
            }
            let first = take
                .notes
                .iter()
                .map(|n| n.start)
                .fold(self.start, f64::min);
            let last = take
                .notes
                .iter()
                .map(|n| n.start + n.length)
                .fold(stop, f64::max);
            let start = (first / BEATS_PER_BAR).floor() * BEATS_PER_BAR;
            let end = ((last / BEATS_PER_BAR).ceil() * BEATS_PER_BAR).max(start + BEATS_PER_BAR);
            take.notes.sort_by(|a, b| a.start.total_cmp(&b.start));
            let notes = take
                .notes
                .into_iter()
                .map(|n| MidiNote {
                    start: n.start - start,
                    ..n
                })
                .collect();
            parts.push(MidiPart {
                track,
                start,
                length: end - start,
                notes,
            });
        }
        (audio, parts)
    }
}

fn note_of(pitch: u8, start: f64, end: f64, velocity: u8) -> MidiNote {
    MidiNote {
        pitch,
        start,
        length: (end - start).max(1.0 / 64.0),
        velocity,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(note: u8, beat: f64) -> RecMsg {
        RecMsg::Midi {
            track: 7,
            beat,
            event: MidiEvent::NoteOn {
                channel: 0,
                note,
                velocity: 1.0,
            },
        }
    }

    fn off(note: u8, beat: f64) -> RecMsg {
        RecMsg::Midi {
            track: 7,
            beat,
            event: MidiEvent::NoteOff {
                channel: 0,
                note,
                velocity: 0.0,
            },
        }
    }

    #[test]
    fn midi_take_becomes_bar_aligned_part() {
        let mut r = Recorder::new(5.0);
        r.feed(on(60, 5.5));
        r.feed(off(60, 6.0));
        r.feed(on(64, 7.0)); // still held at stop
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
        let mut r = Recorder::new(2.0);
        r.feed(RecMsg::Audio {
            track: 3,
            beat: 2.0,
            frame: 0,
            samples: vec![0.1, 0.2, 0.3, 0.4],
        });
        r.feed(RecMsg::Audio {
            track: 3,
            beat: 2.1,
            frame: 2,
            samples: vec![0.5, 0.6],
        });
        let (audio, parts) = r.finish(3.0);
        assert!(parts.is_empty());
        assert_eq!(audio[0].start, 2.0);
        assert_eq!(audio[0].left, vec![0.1, 0.3, 0.5]);
        assert_eq!(audio[0].right, vec![0.2, 0.4, 0.6]);
    }

    #[test]
    fn lost_block_becomes_silence_not_a_shift() {
        let mut r = Recorder::new(0.0);
        r.feed(RecMsg::Audio {
            track: 1,
            beat: 0.0,
            frame: 0,
            samples: vec![1.0, 1.0],
        });
        // frames 1..3 never arrived
        r.feed(RecMsg::Audio {
            track: 1,
            beat: 0.1,
            frame: 3,
            samples: vec![0.5, 0.5],
        });
        assert_eq!(r.lost_frames, 2);
        // and the last block never arrived either
        r.pad_to(5);
        assert_eq!(r.lost_frames, 3);
        let (audio, _) = r.finish(1.0);
        assert_eq!(audio[0].left, vec![1.0, 0.0, 0.0, 0.5, 0.0]);
    }
}
