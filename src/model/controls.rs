//! Controller and pitch bend data of parts (Domino's event graph): the lanes,
//! the value a lane goes back to, what to send when playback starts in the
//! middle, and the shapes the pen draws.

use serde::{Deserialize, Serialize};

/// What a control point changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Lane {
    /// Control change number
    Cc(u8),
    Bend,
}

/// Names of the controllers most used.
const CC_NAMES: [(u8, &str); 7] = [
    (1, "Modulation"),
    (2, "Breath"),
    (7, "Volume"),
    (10, "Pan"),
    (11, "Expression"),
    (64, "Sustain"),
    (74, "Brightness"),
];

impl Lane {
    /// Lowest and highest value.
    pub fn range(self) -> (i32, i32) {
        match self {
            Lane::Cc(_) => (0, 127),
            Lane::Bend => (-8192, 8191),
        }
    }

    /// The value a synth starts with, sent when nothing came before.
    pub fn rest(self) -> Option<i32> {
        match self {
            Lane::Bend => Some(0),
            Lane::Cc(1 | 2 | 64) => Some(0),
            Lane::Cc(7) => Some(100),
            Lane::Cc(10) => Some(64),
            Lane::Cc(11) => Some(127),
            Lane::Cc(_) => None,
        }
    }

    /// 0.0 ..= 1.0 as plugins take it (the bend centre is 0.5).
    pub fn normalized(self, value: i32) -> f32 {
        let (lo, hi) = self.range();
        (value.clamp(lo, hi) - lo) as f32 / (hi - lo) as f32
    }

    /// The value for 0.0 ..= 1.0 from a plugin or a controller.
    pub fn denormalized(self, x: f32) -> i32 {
        let (lo, hi) = self.range();
        lo + (x.clamp(0.0, 1.0) * (hi - lo) as f32).round() as i32
    }

    pub fn short(self) -> String {
        match self {
            Lane::Cc(n) => format!("CC{n}"),
            Lane::Bend => "PB".into(),
        }
    }

    pub fn name(self) -> String {
        match self {
            Lane::Bend => "Pitch Bend".into(),
            Lane::Cc(n) => match CC_NAMES.iter().find(|(c, _)| *c == n) {
                Some((_, name)) => format!("CC{n} {name}"),
                None => format!("CC{n}"),
            },
        }
    }
}

/// One controller or bend value. In a part the position counts from its start.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Control {
    pub lane: Lane,
    pub beat: f64,
    pub value: i32,
}

pub fn sort(controls: &mut [Control]) {
    controls.sort_by(|a, b| a.beat.total_cmp(&b.beat));
}

/// What to send when playback starts at `beat`: for each lane, the last value
/// before it, or the lane's resting value. `controls` are sorted.
pub fn chase(controls: &[Control], beat: f64) -> Vec<(Lane, i32)> {
    let mut out: Vec<(Lane, i32)> = Vec::new();
    for c in controls {
        let before = c.beat < beat - 1e-9;
        match out.iter_mut().find(|(l, _)| *l == c.lane) {
            Some(slot) => {
                if before {
                    slot.1 = c.value;
                }
            }
            None => {
                if before {
                    out.push((c.lane, c.value));
                } else if let Some(rest) = c.lane.rest() {
                    out.push((c.lane, rest));
                }
            }
        }
    }
    out
}

/// How the pen draws from where it was pressed to where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Shape {
    /// Follows the pointer
    #[default]
    Free,
    Line,
    /// Changes slowly first
    Slow,
    /// Changes fast first
    Fast,
    S,
    Random,
}

impl Shape {
    pub const ALL: [Shape; 6] = [Shape::Free, Shape::Line, Shape::Slow, Shape::Fast, Shape::S, Shape::Random];

    pub fn name(self) -> &'static str {
        match self {
            Shape::Free => "フリーハンド",
            Shape::Line => "直線",
            Shape::Slow => "ゆるやかな曲線",
            Shape::Fast => "はやい曲線",
            Shape::S => "S 字",
            Shape::Random => "ランダム",
        }
    }

    /// How far along the way the value is, at `t` (0..1) of the time. `n` picks
    /// the random value.
    pub fn at(self, t: f64, n: u64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Shape::Free | Shape::Line => t,
            Shape::Slow => t * t,
            Shape::Fast => 1.0 - (1.0 - t) * (1.0 - t),
            Shape::S => t * t * (3.0 - 2.0 * t),
            Shape::Random => {
                let mut x = n.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0xD1B5_4A32_D192_ED03;
                x ^= x >> 31;
                x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
                x ^= x >> 29;
                (x >> 11) as f64 / (1u64 << 53) as f64
            }
        }
    }

    /// The value at `beat` on the way from `from` to `to` (beat, value).
    pub fn value(self, from: (f64, f64), to: (f64, f64), beat: f64, n: u64) -> f64 {
        let span = to.0 - from.0;
        let t = if span.abs() < 1e-9 { 1.0 } else { (beat - from.0) / span };
        from.1 + (to.1 - from.1) * self.at(t, n)
    }
}

/// Points of `lane` every `step` beats (on multiples of it) from `from` to
/// `to`, both ends included.
pub fn stroke(lane: Lane, shape: Shape, from: (f64, f64), to: (f64, f64), step: f64, seed: u64) -> Vec<Control> {
    stroke_clipped(lane, shape, from, to, 0.0, f64::INFINITY, step, seed)
}

/// Like `stroke`, but emits only points whose beat lies within `clip_start..=clip_end`,
/// while still evaluating `shape` across the full `from..to` gesture.
#[allow(clippy::too_many_arguments)]
pub fn stroke_clipped(
    lane: Lane,
    shape: Shape,
    from: (f64, f64),
    to: (f64, f64),
    clip_start: f64,
    clip_end: f64,
    step: f64,
    seed: u64,
) -> Vec<Control> {
    let lo = from.0.min(to.0).max(clip_start).max(0.0);
    let hi = from.0.max(to.0).min(clip_end);
    if lo > hi + 1e-9 {
        return Vec::new();
    }
    let (lo_i, hi_i) = lane.range();
    let point = |beat: f64, n: u64| Control {
        lane,
        beat,
        value: (shape.value(from, to, beat, seed.wrapping_add(n)).round() as i32).clamp(lo_i, hi_i),
    };
    let mut out = vec![point(lo, 0)];
    if step > 0.0 {
        let mut k = (lo / step).floor() as i64 + 1;
        while (k as f64) * step < hi - 1e-9 {
            out.push(point(k as f64 * step, k as u64));
            k += 1;
        }
    }
    if hi - lo > 1e-9 {
        out.push(point(hi, u64::MAX));
    }
    out
}

/// Replaces the points of `lane` from `start` to `end` with `new`.
pub fn replace(controls: &mut Vec<Control>, lane: Lane, start: f64, end: f64, new: Vec<Control>) {
    controls.retain(|c| c.lane != lane || c.beat < start - 1e-9 || c.beat > end + 1e-9);
    controls.extend(new);
    sort(controls);
}

/// Pitch bend in semitones, for a synth bending `range` semitones either way.
pub fn bend_semitones(value: i32, range: f64) -> f64 {
    value as f64 / if value < 0 { 8192.0 } else { 8191.0 } * range
}

pub fn bend_from_semitones(semitones: f64, range: f64) -> i32 {
    let x = (semitones / range).clamp(-1.0, 1.0);
    (x * if x < 0.0 { 8192.0 } else { 8191.0 }).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(lane: Lane, beat: f64, value: i32) -> Control {
        Control { lane, beat, value }
    }

    #[test]
    fn saved_and_loaded() {
        let points = vec![c(Lane::Cc(1), 0.5, 64), c(Lane::Bend, 1.0, -8192)];
        let text = serde_json::to_string(&points).unwrap();
        let back: Vec<Control> = serde_json::from_str(&text).unwrap();
        assert_eq!(back, points);
    }

    #[test]
    fn parts_keep_their_controls() {
        use crate::model::session::{Clip, ClipContent};
        let mut part = Clip::new(1, "p", ClipContent::Midi { notes: Vec::new() });
        part.length = 8.0;
        // A part saved before there were controls opens without any
        let old = serde_json::to_string(&part).unwrap();
        assert!(!old.contains("controls"));
        let back: Clip = serde_json::from_str(&old).unwrap();
        assert!(back.controls.is_empty());

        part.controls = vec![c(Lane::Cc(11), 1.0, 90), c(Lane::Bend, 5.0, -100)];
        let back: Clip = serde_json::from_str(&serde_json::to_string(&part).unwrap()).unwrap();
        assert_eq!(back.controls, part.controls);

        // Cut in two: each half keeps the values inside it
        let (left, right) = part.split(4.0, 120.0, 2).unwrap();
        assert_eq!(left.controls, vec![c(Lane::Cc(11), 1.0, 90)]);
        assert_eq!(right.controls, vec![c(Lane::Bend, 1.0, -100)]);
    }

    #[test]
    fn values_for_plugins() {
        assert_eq!(Lane::Bend.normalized(-8192), 0.0);
        assert_eq!(Lane::Bend.normalized(8191), 1.0);
        assert!((Lane::Bend.normalized(0) - 0.5).abs() < 1e-4);
        assert_eq!(Lane::Cc(7).normalized(127), 1.0);
        assert_eq!(Lane::Bend.denormalized(0.5), 0);
        assert_eq!(Lane::Cc(1).denormalized(1.0), 127);
        assert_eq!(bend_from_semitones(2.0, 2.0), 8191);
        assert_eq!(bend_from_semitones(-1.0, 2.0), -4096);
        assert!((bend_semitones(4096, 2.0) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn chasing_from_the_middle() {
        let points = vec![
            c(Lane::Cc(1), 0.0, 10),
            c(Lane::Bend, 1.0, 500),
            c(Lane::Cc(1), 2.0, 90),
            c(Lane::Cc(20), 3.0, 5),
            c(Lane::Bend, 4.0, 0),
        ];
        // Before everything: the resting values (CC20 has none)
        assert_eq!(chase(&points, 0.0), vec![(Lane::Cc(1), 0), (Lane::Bend, 0)]);
        assert_eq!(chase(&points, 2.5), vec![(Lane::Cc(1), 90), (Lane::Bend, 500)]);
        // A point right on the start is played, not chased
        assert_eq!(chase(&points, 2.0), vec![(Lane::Cc(1), 10), (Lane::Bend, 500)]);
        assert_eq!(
            chase(&points, 9.0),
            vec![(Lane::Cc(1), 90), (Lane::Bend, 0), (Lane::Cc(20), 5)]
        );
    }

    #[test]
    fn curve_shapes() {
        let (a, b) = ((0.0, 0.0), (4.0, 100.0));
        assert_eq!(Shape::Line.value(a, b, 1.0, 0), 25.0);
        assert_eq!(Shape::Slow.value(a, b, 2.0, 0), 25.0);
        assert_eq!(Shape::Fast.value(a, b, 2.0, 0), 75.0);
        assert_eq!(Shape::S.value(a, b, 2.0, 0), 50.0);
        assert!(Shape::S.value(a, b, 1.0, 0) < 25.0 && Shape::S.value(a, b, 3.0, 0) > 75.0);
        for n in 0..50 {
            let v = Shape::Random.value(a, b, 1.0, n);
            assert!((0.0..=100.0).contains(&v));
        }
        assert_ne!(Shape::Random.value(a, b, 1.0, 1), Shape::Random.value(a, b, 1.0, 2));
        // Ends are the pointer's values
        assert_eq!(Shape::Slow.value(a, b, 4.0, 0), 100.0);
    }

    #[test]
    fn strokes_and_replacing() {
        let pts = stroke(Lane::Cc(1), Shape::Line, (0.1, 0.0), (1.0, 90.0), 0.25, 0);
        let beats: Vec<f64> = pts.iter().map(|p| p.beat).collect();
        assert_eq!(beats, vec![0.1, 0.25, 0.5, 0.75, 1.0]);
        assert_eq!((pts[0].value, pts[4].value), (0, 90));
        // Drawn right to left, the same points
        let back = stroke(Lane::Cc(1), Shape::Line, (1.0, 90.0), (0.1, 0.0), 0.25, 0);
        assert_eq!(back, pts);
        let one = stroke(Lane::Bend, Shape::Free, (2.0, 9000.0), (2.0, 9000.0), 0.25, 0);
        assert_eq!(one, vec![c(Lane::Bend, 2.0, 8191)]);

        let mut all = vec![c(Lane::Cc(1), 0.0, 1), c(Lane::Cc(1), 0.5, 2), c(Lane::Cc(7), 0.5, 3), c(Lane::Cc(1), 2.0, 4)];
        replace(&mut all, Lane::Cc(1), 0.25, 1.0, vec![c(Lane::Cc(1), 0.75, 9)]);
        let got: Vec<(f64, i32)> = all.iter().map(|p| (p.beat, p.value)).collect();
        assert_eq!(got, vec![(0.0, 1), (0.5, 3), (0.75, 9), (2.0, 4)]);
    }

    #[test]
    fn clipped_strokes_keep_the_full_slope_inside_the_span() {
        let pts = stroke_clipped(Lane::Cc(11), Shape::Line, (0.0, 0.0), (4.0, 100.0), 1.0, 2.0, 0.5, 0);
        let got: Vec<(f64, i32)> = pts.iter().map(|p| (p.beat, p.value)).collect();
        assert_eq!(got, vec![(1.0, 25), (1.5, 38), (2.0, 50)]);
        // Outside the gesture: empty
        assert!(stroke_clipped(Lane::Cc(11), Shape::Line, (0.0, 0.0), (0.5, 100.0), 1.0, 2.0, 0.25, 0).is_empty());
    }
}
