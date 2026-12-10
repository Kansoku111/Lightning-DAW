//! Batch edits of the selected notes, as in Domino: typed changes (`+20`,
//! `*2`, `80%`), the velocity compressor, strum, humanize, overlap fixing,
//! reversing, swing quantize, narrowing the selection, and the shape of a
//! velocity stroke.
//!
//! Positions are song beats; `which` lists the notes to change.

use crate::model::pen::{from_ticks, to_ticks, MIN_LEN};
use crate::model::session::MidiNote;

/// A change typed for a value: `120` sets it, `+20` / `-20` adds, `*2` / `/2`
/// multiplies, `80%` scales.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Change {
    Set(f64),
    Add(f64),
    Mul(f64),
}

impl Change {
    /// None for an empty or unreadable text.
    pub fn parse(text: &str) -> Option<Change> {
        let t = text.trim();
        let num = |s: &str| s.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        if let Some(rest) = t.strip_suffix('%') {
            return num(rest).map(|v| Change::Mul(v / 100.0));
        }
        if let Some(rest) = t.strip_prefix('*') {
            return num(rest).map(Change::Mul);
        }
        if let Some(rest) = t.strip_prefix('/') {
            return num(rest).filter(|v| *v != 0.0).map(|v| Change::Mul(1.0 / v));
        }
        if let Some(rest) = t.strip_prefix('+') {
            return num(rest).map(Change::Add);
        }
        if let Some(rest) = t.strip_prefix('-') {
            return num(rest).map(|v| Change::Add(-v));
        }
        num(t).map(Change::Set)
    }

    pub fn apply(self, v: f64) -> f64 {
        match self {
            Change::Set(x) => x,
            Change::Add(x) => v + x,
            Change::Mul(x) => v * x,
        }
    }
}

/// The notes a command works on: the selection, or all when none is selected.
pub fn targets(count: usize, selected: &[usize]) -> Vec<usize> {
    if selected.is_empty() {
        (0..count).collect()
    } else {
        let mut v: Vec<usize> = selected.iter().copied().filter(|&i| i < count).collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

fn clamp_velocity(v: f64) -> u8 {
    v.round().clamp(1.0, 127.0) as u8
}

/// Position and length in ticks, velocity as is.
pub fn batch(
    notes: &mut [MidiNote],
    which: &[usize],
    position: Option<Change>,
    length: Option<Change>,
    velocity: Option<Change>,
) {
    for &i in which {
        let n = &mut notes[i];
        if let Some(c) = position {
            let t = c.apply(to_ticks(n.start) as f64).round().max(0.0);
            n.start = from_ticks(t as i64);
        }
        if let Some(c) = length {
            let t = c.apply(to_ticks(n.length) as f64).round();
            n.length = from_ticks(t as i64).max(MIN_LEN);
        }
        if let Some(c) = velocity {
            n.velocity = clamp_velocity(c.apply(f64::from(n.velocity)));
        }
    }
}

/// Velocity compressor: each velocity moves toward the average, keeping
/// `ratio` (1.0 = unchanged, 0.0 = all the same) of its distance.
pub fn compress(notes: &mut [MidiNote], which: &[usize], ratio: f64) {
    if which.is_empty() {
        return;
    }
    let mean =
        which.iter().map(|&i| f64::from(notes[i].velocity)).sum::<f64>() / which.len() as f64;
    for &i in which {
        let v = f64::from(notes[i].velocity);
        notes[i].velocity = clamp_velocity(mean + (v - mean) * ratio);
    }
}

/// Notes starting together (within a tick) as chords, each sorted low to high.
fn chords(notes: &[MidiNote], which: &[usize]) -> Vec<Vec<usize>> {
    let mut sorted = which.to_vec();
    sorted.sort_by(|&a, &b| {
        to_ticks(notes[a].start)
            .cmp(&to_ticks(notes[b].start))
            .then(notes[a].pitch.cmp(&notes[b].pitch))
    });
    let mut out: Vec<Vec<usize>> = Vec::new();
    for i in sorted {
        match out.last_mut() {
            Some(c) if (to_ticks(notes[c[0]].start) - to_ticks(notes[i].start)).abs() <= 1 => {
                c.push(i)
            }
            _ => out.push(vec![i]),
        }
    }
    out
}

/// Strum: in each chord the notes come in one after another, `step` beats
/// apart, from the lowest (`up`) or the highest. Ends stay where they were.
pub fn strum(notes: &mut [MidiNote], which: &[usize], step: f64, up: bool) {
    for mut chord in chords(notes, which) {
        if !up {
            chord.reverse();
        }
        for (k, &i) in chord.iter().enumerate() {
            let shift = step * k as f64;
            let end = notes[i].start + notes[i].length;
            notes[i].start += shift;
            notes[i].length = (end - notes[i].start).max(MIN_LEN);
        }
    }
}

/// A small repeatable random source (the same seed gives the same result).
struct Lcg(u64);

impl Lcg {
    /// -1.0 ..= 1.0
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0
    }
}

/// Humanize: starts move up to `time` beats and velocities up to `velocity`
/// either way.
pub fn humanize(notes: &mut [MidiNote], which: &[usize], time: f64, velocity: f64, seed: u64) {
    let mut rng = Lcg(seed ^ 0x9E37_79B9_7F4A_7C15);
    for &i in which {
        let n = &mut notes[i];
        let dt = from_ticks(to_ticks(rng.next() * time));
        n.start = (n.start + dt).max(0.0);
        let dv = (rng.next() * velocity).round();
        n.velocity = clamp_velocity(f64::from(n.velocity) + dv);
    }
}

/// A note running into the next one of the same pitch ends where that one starts.
pub fn fix_overlaps(notes: &mut [MidiNote], which: &[usize]) {
    for &i in which {
        let (pitch, start) = (notes[i].pitch, notes[i].start);
        let next = notes
            .iter()
            .enumerate()
            .filter(|(j, n)| *j != i && n.pitch == pitch && n.start > start + 1e-9)
            .map(|(_, n)| n.start)
            .fold(f64::INFINITY, f64::min);
        if start + notes[i].length > next {
            notes[i].length = (next - start).max(MIN_LEN);
        }
    }
}

/// Mirror in time within the notes' own span.
pub fn reverse(notes: &mut [MidiNote], which: &[usize]) {
    let lo = which.iter().map(|&i| notes[i].start).fold(f64::INFINITY, f64::min);
    let hi = which
        .iter()
        .map(|&i| notes[i].start + notes[i].length)
        .fold(f64::NEG_INFINITY, f64::max);
    if !lo.is_finite() {
        return;
    }
    for &i in which {
        let end = notes[i].start + notes[i].length;
        notes[i].start = lo + hi - end;
    }
}

/// Quantize to `grid` with swing: every second grid step lands at `swing`
/// percent of the pair (50 = straight, 66.7 = triplet feel).
pub fn swing_quantize(notes: &mut [MidiNote], which: &[usize], grid: f64, swing: f64) {
    if grid <= 0.0 {
        return;
    }
    let pair = grid * 2.0;
    for &i in which {
        let q = (notes[i].start / grid).round() as i64;
        let base = (q.div_euclid(2)) as f64 * pair;
        notes[i].start = if q.rem_euclid(2) == 1 {
            base + pair * swing.clamp(0.0, 100.0) / 100.0
        } else {
            base
        };
    }
}

/// The top (or bottom) note of each chord.
pub fn chord_edge(notes: &[MidiNote], which: &[usize], top: bool) -> Vec<usize> {
    chords(notes, which)
        .into_iter()
        .filter_map(|c| if top { c.last().copied() } else { c.first().copied() })
        .collect()
}

/// Notes on the beat (or off it), within a tick.
pub fn on_beat(notes: &[MidiNote], which: &[usize], on: bool) -> Vec<usize> {
    let ticks = to_ticks(1.0);
    which
        .iter()
        .copied()
        .filter(|&i| {
            let r = to_ticks(notes[i].start).rem_euclid(ticks);
            (r <= 1 || r >= ticks - 1) == on
        })
        .collect()
}

/// Notes from `min` to `max` beats long.
pub fn length_range(notes: &[MidiNote], which: &[usize], min: f64, max: f64) -> Vec<usize> {
    let (lo, hi) = (to_ticks(min.min(max)), to_ticks(min.max(max)));
    which
        .iter()
        .copied()
        .filter(|&i| (lo..=hi).contains(&to_ticks(notes[i].length)))
        .collect()
}

/// A velocity stroke from `from` to `to` (beat, velocity): its value at `beat`.
/// `curve` bends it (slow start, fast end).
pub fn stroke_value(from: (f64, f64), to: (f64, f64), beat: f64, curve: bool) -> u8 {
    let span = to.0 - from.0;
    let t = if span.abs() < 1e-9 { 1.0 } else { ((beat - from.0) / span).clamp(0.0, 1.0) };
    let t = if curve { t * t } else { t };
    clamp_velocity(from.1 + (to.1 - from.1) * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(start: f64, pitch: u8, length: f64, velocity: u8) -> MidiNote {
        MidiNote::new(pitch, start, length, velocity)
    }

    #[test]
    fn typed_changes() {
        assert_eq!(Change::parse("120"), Some(Change::Set(120.0)));
        assert_eq!(Change::parse(" +20 "), Some(Change::Add(20.0)));
        assert_eq!(Change::parse("-20"), Some(Change::Add(-20.0)));
        assert_eq!(Change::parse("*2"), Some(Change::Mul(2.0)));
        assert_eq!(Change::parse("/2"), Some(Change::Mul(0.5)));
        assert_eq!(Change::parse("80%"), Some(Change::Mul(0.8)));
        assert_eq!(Change::parse(""), None);
        assert_eq!(Change::parse("abc"), None);
        assert_eq!(Change::parse("/0"), None);

        let mut notes = vec![n(1.0, 60, 0.5, 100), n(2.0, 62, 1.0, 50)];
        let all = targets(notes.len(), &[]);
        batch(&mut notes, &all, Change::parse("+480"), Change::parse("*2"), Change::parse("80%"));
        assert_eq!((notes[0].start, notes[0].length, notes[0].velocity), (2.0, 1.0, 80));
        assert_eq!((notes[1].start, notes[1].length, notes[1].velocity), (3.0, 2.0, 40));
        // Kept in range
        batch(&mut notes, &[1], Change::parse("-9999"), Change::parse("0"), Change::parse("+500"));
        assert_eq!((notes[1].start, notes[1].length, notes[1].velocity), (0.0, MIN_LEN, 127));
    }

    #[test]
    fn velocity_compressor() {
        let mut notes = vec![n(0.0, 60, 1.0, 40), n(1.0, 60, 1.0, 120), n(2.0, 60, 1.0, 10)];
        compress(&mut notes, &[0, 1], 0.5);
        assert_eq!((notes[0].velocity, notes[1].velocity, notes[2].velocity), (60, 100, 10));
        compress(&mut notes, &[0, 1], 0.0);
        assert_eq!((notes[0].velocity, notes[1].velocity), (80, 80));
    }

    #[test]
    fn strum_and_chord_edges() {
        let mut notes =
            vec![n(1.0, 64, 1.0, 100), n(1.0, 60, 1.0, 100), n(1.0, 67, 1.0, 100), n(3.0, 50, 1.0, 100)];
        let all = targets(notes.len(), &[]);
        assert_eq!(chord_edge(&notes, &all, true), vec![2, 3]);
        assert_eq!(chord_edge(&notes, &all, false), vec![1, 3]);
        strum(&mut notes, &all, 0.125, true);
        assert_eq!(
            [notes[1].start, notes[0].start, notes[2].start, notes[3].start],
            [1.0, 1.125, 1.25, 3.0]
        );
        assert_eq!(notes[2].start + notes[2].length, 2.0);
        let mut down = vec![n(0.0, 60, 1.0, 100), n(0.0, 72, 1.0, 100)];
        strum(&mut down, &[0, 1], 0.25, false);
        assert_eq!((down[0].start, down[1].start), (0.25, 0.0));
    }

    #[test]
    fn humanize_is_bounded_and_repeatable() {
        let base: Vec<MidiNote> = (0..20).map(|i| n(4.0 + i as f64, 60, 0.5, 64)).collect();
        let mut a = base.clone();
        let mut b = base.clone();
        let all = targets(a.len(), &[]);
        humanize(&mut a, &all, 0.05, 10.0, 7);
        humanize(&mut b, &all, 0.05, 10.0, 7);
        assert_eq!(a, b);
        assert!(a.iter().zip(&base).any(|(x, y)| x.start != y.start || x.velocity != y.velocity));
        for (x, y) in a.iter().zip(&base) {
            assert!((x.start - y.start).abs() <= 0.05 + 1e-9);
            assert!((i32::from(x.velocity) - i32::from(y.velocity)).abs() <= 10);
        }
    }

    #[test]
    fn overlaps_and_reverse() {
        let mut notes = vec![n(0.0, 60, 2.0, 100), n(1.0, 60, 1.0, 100), n(0.5, 62, 3.0, 100)];
        fix_overlaps(&mut notes, &[0, 1, 2]);
        assert_eq!((notes[0].length, notes[1].length, notes[2].length), (1.0, 1.0, 3.0));

        let mut notes = vec![n(0.0, 60, 1.0, 100), n(2.0, 62, 2.0, 100)];
        reverse(&mut notes, &[0, 1]);
        assert_eq!((notes[0].start, notes[1].start), (3.0, 0.0));
    }

    #[test]
    fn swing_and_filters() {
        let mut notes = vec![
            n(0.02, 60, 0.25, 100),
            n(0.49, 60, 0.25, 100),
            n(1.0, 60, 0.75, 100),
            n(1.52, 60, 0.25, 100),
        ];
        let all = targets(notes.len(), &[]);
        swing_quantize(&mut notes, &all, 0.5, 60.0);
        let starts: Vec<f64> = notes.iter().map(|n| n.start).collect();
        assert_eq!(starts, vec![0.0, 0.6, 1.0, 1.6]);
        assert_eq!(on_beat(&notes, &all, true), vec![0, 2]);
        assert_eq!(on_beat(&notes, &all, false), vec![1, 3]);
        assert_eq!(length_range(&notes, &all, 0.5, 1.0), vec![2]);
        assert_eq!(length_range(&notes, &all, 0.25, 0.25), vec![0, 1, 3]);
    }

    #[test]
    fn velocity_strokes() {
        assert_eq!(stroke_value((0.0, 20.0), (4.0, 100.0), 2.0, false), 60);
        assert_eq!(stroke_value((0.0, 20.0), (4.0, 100.0), 2.0, true), 40);
        assert_eq!(stroke_value((0.0, 20.0), (4.0, 100.0), 9.0, false), 100);
        assert_eq!(stroke_value((1.0, 0.0), (1.0, 90.0), 1.0, false), 90);
        assert_eq!(stroke_value((4.0, 100.0), (0.0, 20.0), 3.0, false), 80);
    }
}
