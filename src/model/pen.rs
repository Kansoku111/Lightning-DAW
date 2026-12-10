//! Entering notes with the pen, as in Domino: the length and velocity the next
//! note gets, picking them up from a note (the dropper), and how a held note
//! follows the mouse.

use crate::model::session::MidiNote;

/// Ticks shown for a quarter note (Domino's default resolution).
pub const TICKS_PER_BEAT: f64 = 480.0;
/// Shortest note the mouse makes without the grid.
pub const MIN_LEN: f64 = 1.0 / 64.0;

pub fn to_ticks(beats: f64) -> i64 {
    (beats * TICKS_PER_BEAT).round() as i64
}

pub fn from_ticks(ticks: i64) -> f64 {
    ticks as f64 / TICKS_PER_BEAT
}

/// What the pen puts down next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PenDefaults {
    /// Beats
    pub length: f64,
    pub velocity: u8,
}

impl Default for PenDefaults {
    fn default() -> Self {
        Self {
            length: 0.25,
            velocity: 100,
        }
    }
}

impl PenDefaults {
    /// Right click on a note: its length and velocity are used from now on.
    pub fn pick(&mut self, note: &MidiNote) {
        self.length = note.length.max(MIN_LEN);
        self.velocity = note.velocity.clamp(1, 127);
    }

    /// The note the pen puts at song position `at` on `pitch`, in a part starting at
    /// `base`. With a grid it starts on the grid line left of `at`. None off the
    /// keyboard or before the part.
    pub fn place(&self, at: f64, pitch: i32, base: f64, grid: Option<f64>) -> Option<MidiNote> {
        let start = match grid {
            Some(g) => (at / g + 1e-9).floor() * g,
            None => at,
        } - base;
        ((0..=127).contains(&pitch) && start >= -1e-9).then(|| {
            MidiNote::new(pitch as u8, start.max(0.0), self.length.max(MIN_LEN), self.velocity)
        })
    }
}

/// The part of a note the mouse holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grab {
    /// Moves in time and pitch
    Body,
    /// Left edge: the start moves, the end stays
    Start,
    /// Right edge: the length
    End,
}

/// Where a held note goes when the mouse has moved `beats` and `semitones` from
/// where it was grabbed. `base` is the song position of the part; with `grid`
/// moves and ends land on the grid.
pub fn dragged(
    orig: &MidiNote,
    grab: Grab,
    beats: f64,
    semitones: i32,
    base: f64,
    grid: Option<f64>,
) -> MidiNote {
    let snap = |b: f64| grid.map_or(b, |g| (b / g).round() * g);
    let min = grid.unwrap_or(MIN_LEN);
    let mut n = *orig;
    match grab {
        Grab::Body => {
            n.start = (orig.start + snap(beats)).max(0.0);
            n.pitch = (orig.pitch as i32 + semitones).clamp(0, 127) as u8;
        }
        Grab::End => {
            let end = snap(base + orig.start + orig.length + beats);
            n.length = (end - base - orig.start).max(min.min(orig.length.max(MIN_LEN)));
        }
        Grab::Start => {
            let end = base + orig.start + orig.length;
            let start = snap(base + orig.start + beats)
                .min(end - min.min(orig.length.max(MIN_LEN)))
                .max(base);
            n.start = start - base;
            n.length = end - start;
        }
    }
    n
}

/// Keys or the wheel while a note is held: `steps` grid steps of length and
/// `velocity` more or less velocity.
pub fn adjust(n: &mut MidiNote, steps: i32, velocity: i32, step: f64) {
    let short = n.length < step - 1e-9;
    if steps > 0 {
        // A note shorter than a step grows to whole steps
        n.length = if short { step } else { n.length + step } + (steps - 1) as f64 * step;
    } else if steps < 0 {
        let len = n.length + steps as f64 * step;
        // Below one step, halve instead of stopping
        n.length = if len < step - 1e-9 {
            (n.length / 2.0).max(MIN_LEN)
        } else {
            len
        };
    }
    n.velocity = (n.velocity as i32 + velocity).clamp(1, 127) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dropper_sets_what_comes_next() {
        let mut pen = PenDefaults::default();
        pen.pick(&MidiNote::new(64, 3.0, 1.5, 72));
        let n = pen.place(9.3, 60, 8.0, Some(0.25)).unwrap();
        assert_eq!((n.pitch, n.length, n.velocity), (60, 1.5, 72));
        // On the grid line left of the pointer, inside the part
        assert!((n.start - 1.25).abs() < 1e-9);
        // Off the keyboard or before the part: nothing
        assert!(pen.place(9.3, 128, 8.0, None).is_none());
        assert!(pen.place(7.9, 60, 8.0, Some(0.25)).is_none());
        // Without the grid exactly where the pointer is
        assert!((pen.place(9.3, 60, 8.0, None).unwrap().start - 1.3).abs() < 1e-9);
    }

    #[test]
    fn keys_change_length_and_velocity() {
        let mut n = MidiNote::new(60, 0.0, 0.25, 100);
        adjust(&mut n, 2, 10, 0.25);
        assert_eq!((n.length, n.velocity), (0.75, 110));
        adjust(&mut n, 0, 50, 0.25);
        assert_eq!(n.velocity, 127);
        let mut n = MidiNote::new(60, 0.0, 0.25, 5);
        adjust(&mut n, -1, -10, 0.25);
        assert_eq!((n.length, n.velocity), (0.125, 1));
        adjust(&mut n, 1, 0, 0.25);
        assert_eq!(n.length, 0.25);
    }

    #[test]
    fn a_held_note_follows_the_mouse() {
        let o = MidiNote::new(60, 1.0, 1.0, 100);
        let g = Some(0.25);
        let n = dragged(&o, Grab::Body, 0.6, 2, 4.0, g);
        assert_eq!((n.start, n.pitch, n.length), (1.5, 62, 1.0));
        let n = dragged(&o, Grab::Body, -9.0, -100, 4.0, g);
        assert_eq!((n.start, n.pitch), (0.0, 0));
        // The right edge: the end lands on the grid
        let n = dragged(&o, Grab::End, 0.4, 0, 4.0, g);
        assert_eq!((n.start, n.length), (1.0, 1.5));
        let n = dragged(&o, Grab::End, -5.0, 0, 4.0, g);
        assert_eq!(n.length, 0.25);
        // The left edge: the end stays
        let n = dragged(&o, Grab::Start, 0.5, 0, 4.0, g);
        assert_eq!((n.start, n.length), (1.5, 0.5));
        let n = dragged(&o, Grab::Start, -0.5, 0, 4.0, g);
        assert_eq!((n.start, n.length), (0.5, 1.5));
        let n = dragged(&o, Grab::Start, 3.0, 0, 4.0, g);
        assert_eq!((n.start, n.length), (1.75, 0.25));
        // Not before the part
        let n = dragged(&o, Grab::Start, -3.0, 0, 4.0, g);
        assert_eq!((n.start, n.length), (0.0, 2.0));
    }

    #[test]
    fn ticks() {
        assert_eq!(to_ticks(0.25), 120);
        assert_eq!(from_ticks(1920), 4.0);
    }
}
