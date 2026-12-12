//! Step input (Domino): each key played puts a note of the chosen length at the
//! input position, which moves on when every key is up. "Next" with no key
//! held leaves a rest, with keys held it ties them over; "Back" steps back.

use crate::model::session::MidiNote;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Step {
    Down { pitch: u8, velocity: u8 },
    Up(u8),
    Next,
    Back,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StepInput {
    /// Song position the next note goes to
    pub at: f64,
    /// Keys down now
    held: Vec<u8>,
    /// Pitches of the chord being played; its notes start at `at`. (The notes
    /// list may be rebuilt between keys, so they are found again by place.)
    chord: Vec<u8>,
    /// Where the position goes when every key is up
    next: f64,
}

impl StepInput {
    pub fn new(at: f64) -> Self {
        Self { at: at.max(0.0), held: Vec::new(), chord: Vec::new(), next: at.max(0.0) }
    }

    /// Finish a chord already written, including its ties, as if every key came up.
    pub fn release_all(&mut self) {
        if !self.held.is_empty() {
            self.held.clear();
            self.chord.clear();
            self.at = self.next;
        }
    }

    /// Applies one step to `notes`, `length` beats a step. Returns the note
    /// put down, if any.
    pub fn feed(&mut self, notes: &mut Vec<MidiNote>, step: Step, length: f64) -> Option<usize> {
        match step {
            Step::Down { pitch, velocity } => {
                if self.held.is_empty() {
                    self.chord.clear();
                    self.next = self.at + length;
                }
                if !self.held.contains(&pitch) {
                    self.held.push(pitch);
                }
                // A key joining the chord gets its length, ties included
                notes.push(MidiNote::new(pitch, self.at, self.next - self.at, velocity.max(1)));
                self.chord.push(pitch);
                return Some(notes.len() - 1);
            }
            Step::Up(pitch) => {
                let was = !self.held.is_empty();
                self.held.retain(|p| *p != pitch);
                if was && self.held.is_empty() {
                    self.at = self.next;
                }
            }
            Step::Next => {
                if self.held.is_empty() {
                    self.at += length;
                } else {
                    let (at, now) = (self.at, self.next - self.at);
                    for n in notes.iter_mut().filter(|n| {
                        self.chord.contains(&n.pitch)
                            && (n.start - at).abs() < 1e-9
                            && (n.length - now).abs() < 1e-9
                    }) {
                        n.length += length;
                    }
                    self.next += length;
                }
            }
            Step::Back => {
                if self.held.is_empty() {
                    self.at = (self.at - length).max(0.0);
                }
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_rests_ties_and_back() {
        let mut notes = Vec::new();
        let mut s = StepInput::new(4.0);
        let down = |pitch| Step::Down { pitch, velocity: 90 };
        let steps = [
            down(60),
            Step::Up(60),
            // A rest
            Step::Next,
            // Tied over two more steps
            down(64),
            Step::Next,
            Step::Next,
            Step::Up(64),
            // A chord, keys let go one by one
            down(67),
            down(71),
            Step::Up(67),
            Step::Up(71),
            Step::Back,
            Step::Back,
            down(72),
            Step::Up(72),
        ];
        for step in steps {
            s.feed(&mut notes, step, 0.5);
        }
        let got: Vec<(u8, f64, f64)> = notes.iter().map(|n| (n.pitch, n.start, n.length)).collect();
        assert_eq!(
            got,
            vec![(60, 4.0, 0.5), (64, 5.0, 1.5), (67, 6.5, 0.5), (71, 6.5, 0.5), (72, 6.0, 0.5)]
        );
        assert_eq!(s.at, 6.5);
        assert_eq!(notes[0].velocity, 90);
    }

    #[test]
    fn ties_find_their_notes_in_a_rebuilt_list() {
        // An older note at the same place, and the list reordered between keys
        let mut notes = vec![MidiNote::new(60, 0.0, 4.0, 80)];
        let mut s = StepInput::new(0.0);
        s.feed(&mut notes, Step::Down { pitch: 60, velocity: 100 }, 1.0);
        notes.reverse();
        s.feed(&mut notes, Step::Next, 1.0);
        s.feed(&mut notes, Step::Up(60), 1.0);
        let got: Vec<(f64, u8)> = notes.iter().map(|n| (n.length, n.velocity)).collect();
        assert_eq!(got, vec![(2.0, 100), (4.0, 80)]);
    }

    #[test]
    fn a_key_added_to_a_tied_chord_gets_the_same_length() {
        let mut notes = Vec::new();
        let mut s = StepInput::new(0.0);
        s.feed(&mut notes, Step::Down { pitch: 60, velocity: 100 }, 1.0);
        s.feed(&mut notes, Step::Next, 1.0);
        assert_eq!((notes[0].length, s.at), (2.0, 0.0));
        s.feed(&mut notes, Step::Down { pitch: 64, velocity: 100 }, 1.0);
        s.feed(&mut notes, Step::Up(60), 1.0);
        s.feed(&mut notes, Step::Up(64), 1.0);
        assert_eq!((notes[1].start, notes[1].length), (0.0, 2.0));
        assert_eq!(s.at, 2.0);
        // Back never goes before the song start
        let mut s = StepInput::new(0.25);
        s.feed(&mut notes, Step::Back, 1.0);
        assert_eq!(s.at, 0.0);
    }
}
