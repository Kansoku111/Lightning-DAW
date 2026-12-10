//! Note edits of the select tool (Domino): copying, pasting at a place, and
//! dragging out copies.

use crate::model::session::MidiNote;

/// What Copy keeps: the notes with their starts counted from the first one.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Clipboard {
    pub notes: Vec<MidiNote>,
}

impl Clipboard {
    /// Copies the notes `which` of `notes`. Returns the start of the first one.
    pub fn copy(&mut self, notes: &[MidiNote], which: &[usize]) -> Option<f64> {
        let base = which
            .iter()
            .filter_map(|&i| notes.get(i))
            .map(|n| n.start)
            .reduce(f64::min)?;
        self.notes = which
            .iter()
            .filter_map(|&i| notes.get(i))
            .map(|n| MidiNote {
                start: n.start - base,
                ..*n
            })
            .collect();
        Some(base)
    }

    pub fn is_empty(&self) -> bool {
        self.notes.is_empty()
    }

    /// Puts the notes in with the first one at `at` (same pitches).
    /// Returns where the new ones are.
    pub fn paste(&self, notes: &mut Vec<MidiNote>, at: f64) -> Vec<usize> {
        let first = notes.len();
        notes.extend(self.notes.iter().map(|n| MidiNote {
            start: (n.start + at).max(0.0),
            ..*n
        }));
        (first..notes.len()).collect()
    }
}

/// Ctrl + drag: copies of `which` go on the end of `notes` (the originals stay).
/// Returns where the copies are, in the order of `which`.
pub fn duplicate(notes: &mut Vec<MidiNote>, which: &[usize]) -> Vec<usize> {
    let copies: Vec<MidiNote> = which.iter().filter_map(|&i| notes.get(i).copied()).collect();
    let first = notes.len();
    notes.extend(copies);
    (first..notes.len()).collect()
}

/// A time and key range: Domino's selection area. Times in beats, end excluded.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub start: f64,
    pub end: f64,
    pub low: u8,
    pub high: u8,
}

impl Area {
    pub fn contains(&self, beat: f64, pitch: i32) -> bool {
        beat >= self.start && beat < self.end && (self.low as i32..=self.high as i32).contains(&pitch)
    }

    /// The notes that sound inside the area (`base`: song position of the notes' part).
    pub fn notes(&self, notes: &[MidiNote], base: f64) -> Vec<usize> {
        notes
            .iter()
            .enumerate()
            .filter(|(_, n)| {
                let s = base + n.start;
                s < self.end && s + n.length > self.start && (self.low..=self.high).contains(&n.pitch)
            })
            .map(|(i, _)| i)
            .collect()
    }

    pub fn moved(&self, beats: f64, semitones: i32) -> Area {
        let shift = |p: u8| (p as i32 + semitones).clamp(0, 127) as u8;
        Area {
            start: self.start + beats,
            end: self.end + beats,
            low: shift(self.low),
            high: shift(self.high),
        }
    }
}

/// The notes of another track (the onion skin) that sound inside `area`, as new
/// notes of this one.
pub fn take_over(others: &[MidiNote], area: &Area) -> Vec<MidiNote> {
    area.notes(others, 0.0)
        .into_iter()
        .map(|i| MidiNote::new(others[i].pitch, others[i].start, others[i].length, others[i].velocity))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(pitch: u8, start: f64) -> MidiNote {
        MidiNote::new(pitch, start, 0.5, 100)
    }

    #[test]
    fn paste_where_clicked() {
        let mut notes = vec![n(60, 1.0), n(62, 1.5), n(64, 3.0)];
        let mut clip = Clipboard::default();
        assert!(clip.copy(&notes, &[]).is_none());
        assert_eq!(clip.copy(&notes, &[2, 1]), Some(1.5));
        let new = clip.paste(&mut notes, 8.0);
        assert_eq!(new, vec![3, 4]);
        assert_eq!((notes[3].pitch, notes[3].start), (64, 9.5));
        assert_eq!((notes[4].pitch, notes[4].start), (62, 8.0));
    }

    #[test]
    fn ctrl_drag_leaves_the_originals() {
        let mut notes = vec![n(60, 1.0), n(62, 1.5)];
        let copies = duplicate(&mut notes, &[1, 0]);
        assert_eq!(copies, vec![2, 3]);
        assert_eq!((notes[2].pitch, notes[3].pitch), (62, 60));
        assert_eq!(notes.len(), 4);
    }

    #[test]
    fn onion_notes_come_over() {
        let mut other = vec![n(60, 4.0), n(72, 5.0), n(61, 9.0)];
        other[0].home = Some((3, 4.0));
        let area = Area { start: 4.0, end: 8.0, low: 55, high: 65 };
        let got = take_over(&other, &area);
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].pitch, got[0].start, got[0].home), (60, 4.0, None));
    }

    #[test]
    fn the_area_holds_what_sounds_in_it() {
        let notes = vec![n(60, 0.0), n(62, 1.0), n(70, 1.0), n(60, 4.0)];
        let area = Area { start: 4.4, end: 6.0, low: 58, high: 65 };
        // Part at beat 4: a note reaching into the area counts
        assert_eq!(area.notes(&notes, 4.0), vec![0, 1]);
        assert!(area.contains(5.0, 60) && !area.contains(6.0, 60) && !area.contains(5.0, 66));
        let m = area.moved(1.0, 70);
        assert_eq!((m.start, m.low, m.high), (5.4, 127, 127));
    }
}
