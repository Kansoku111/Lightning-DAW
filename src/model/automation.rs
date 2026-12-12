//! Track automation: envelopes that move the volume, pan and plugin parameters of
//! a track over time, and the ways they are written and edited.

use crate::model::session::{ClipId, InsertId, Session, Track, TrackId};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// How long a Touch pass takes to ramp back to what was there before, in beats.
pub const RETURN_BEATS: f64 = 0.25;
/// How far off a straight line a written point may be and still be left out
const STRAIGHT: f32 = 0.003;

/// Fader position (0..1) of a level: 0 dB at 0.75, +10 dB at the top, -60 dB at
/// the bottom, like Studio One's fader.
pub fn fader_db_to_norm(db: f32) -> f32 {
    let clamped = db.clamp(-60.0, 10.0);
    if clamped >= 0.0 {
        0.75 + (clamped / 10.0) * 0.25
    } else {
        let t = ((clamped + 60.0) / 60.0).clamp(0.0, 1.0);
        0.75 * t.powf(1.85)
    }
}

pub fn fader_norm_to_db(norm: f32) -> f32 {
    let n = norm.clamp(0.0, 1.0);
    if n >= 0.75 {
        ((n - 0.75) / 0.25) * 10.0
    } else {
        let t = (n / 0.75).clamp(0.0, 1.0).powf(1.0 / 1.85);
        t * 60.0 - 60.0
    }
}

/// What an envelope moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ParamTarget {
    Volume,
    Pan,
    Plugin { insert: InsertId, param: u32 },
}

/// A point of an envelope. `value` is the height in the lane, 0 to 1: the fader
/// position for the volume, left to right for the pan, the plugin's own range.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub beat: f64,
    pub value: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Envelope {
    pub target: ParamTarget,
    /// Name of a plugin parameter (it can be shown without the plugin)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// In time order; two points at one time are a step
    pub points: Vec<Point>,
}

impl Envelope {
    pub fn label(&self) -> &str {
        match self.target {
            ParamTarget::Volume => "Volume",
            ParamTarget::Pan => "Pan",
            ParamTarget::Plugin { .. } => &self.name,
        }
    }
}

/// What a track does with its envelopes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutoMode {
    Off,
    #[default]
    Read,
    /// Writes while a control is held
    Touch,
    /// Writes from the first touch until playback stops
    Latch,
    /// Writes all the time while playing
    Write,
}

impl AutoMode {
    pub const ALL: [AutoMode; 5] = [
        AutoMode::Off,
        AutoMode::Read,
        AutoMode::Touch,
        AutoMode::Latch,
        AutoMode::Write,
    ];

    pub fn label(self) -> &'static str {
        match self {
            AutoMode::Off => "Off",
            AutoMode::Read => "Read",
            AutoMode::Touch => "Touch",
            AutoMode::Latch => "Latch",
            AutoMode::Write => "Write",
        }
    }

    pub fn writes(self) -> bool {
        matches!(self, AutoMode::Touch | AutoMode::Latch | AutoMode::Write)
    }

    pub fn is_read(&self) -> bool {
        *self == AutoMode::Read
    }
}

/// A MIDI controller assigned to a parameter (Assign Current Parameter).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CcLink {
    pub channel: u8,
    pub cc: u8,
    pub track: TrackId,
    pub target: ParamTarget,
}

/// The envelope at `beat` (the right side of a step); None without points.
pub fn value_at(points: &[Point], beat: f64) -> Option<f32> {
    let after = points.partition_point(|p| p.beat <= beat);
    match (after.checked_sub(1).map(|i| points[i]), points.get(after)) {
        (None, None) => None,
        (None, Some(b)) => Some(b.value),
        (Some(a), None) => Some(a.value),
        (Some(a), Some(b)) => {
            let t = ((beat - a.beat) / (b.beat - a.beat)) as f32;
            Some(a.value + (b.value - a.value) * t)
        }
    }
}

/// The value approaching `beat` from the left, before any step there.
fn value_before(points: &[Point], beat: f64) -> Option<f32> {
    let first = points.partition_point(|p| p.beat < beat);
    match points.get(first) {
        Some(p) if p.beat == beat => Some(p.value),
        _ => value_at(points, beat),
    }
}

fn point(beat: f64, value: f32) -> Point {
    Point {
        beat,
        value: value.clamp(0.0, 1.0),
    }
}

/// Puts a point in its place; returns where it landed.
pub fn insert_point(points: &mut Vec<Point>, beat: f64, value: f32) -> usize {
    let at = points.partition_point(|p| p.beat <= beat);
    points.insert(at, point(beat.max(0.0), value));
    at
}

/// One pass of writing: what is played back is the envelope as it was, with the
/// written values over the stretch they cover.
#[derive(Debug, Clone)]
pub struct Writer {
    original: Vec<Point>,
    from: f64,
    trail: Vec<Point>,
}

impl Writer {
    pub fn new(original: &[Point], from: f64) -> Self {
        Self {
            original: original.to_vec(),
            from,
            trail: Vec::new(),
        }
    }

    /// Song position the pass has reached.
    pub fn reached(&self) -> f64 {
        self.trail.last().map_or(self.from, |p| p.beat)
    }

    pub fn push(&mut self, beat: f64, value: f32) {
        let n = self.trail.len();
        let next = point(beat.max(self.from), value);
        // A point on the straight line between its neighbours says nothing (a
        // value that stays, or a steady movement, needs only its two ends)
        let straight = n >= 2 && {
            let (a, b) = (self.trail[n - 2], self.trail[n - 1]);
            let span = next.beat - a.beat;
            span > 0.0 && {
                let t = ((b.beat - a.beat) / span) as f32;
                (a.value + (next.value - a.value) * t - b.value).abs() < STRAIGHT
            }
        };
        if straight {
            self.trail[n - 1] = next;
        } else {
            self.trail.push(next);
        }
    }

    /// The envelope with what has been written. `back`: the pass is over and
    /// returns to the old values over this many beats.
    pub fn points(&self, back: Option<f64>) -> Vec<Point> {
        let mut out: Vec<Point> = self
            .original
            .iter()
            .filter(|p| p.beat < self.from)
            .copied()
            .collect();
        if let Some(v) = value_before(&self.original, self.from) {
            out.push(point(self.from, v));
        }
        out.extend_from_slice(&self.trail);
        let mut end = self.reached();
        if let Some(ramp) = back {
            if let Some(v) = value_at(&self.original, end + ramp) {
                end += ramp;
                out.push(point(end, v));
            }
        }
        out.extend(self.original.iter().filter(|p| p.beat > end));
        out
    }
}

/// The Transform box (Transform Range): the stretch `start..end` is moved to
/// `new_start..new_end`, and the lane between 0 and 1 is mapped between the
/// bottom and top edges (left and right ends).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub start: f64,
    pub end: f64,
    pub new_start: f64,
    pub new_end: f64,
    pub top: [f32; 2],
    pub bottom: [f32; 2],
}

impl Transform {
    pub fn new(start: f64, end: f64) -> Self {
        Self {
            start,
            end,
            new_start: start,
            new_end: end,
            top: [1.0, 1.0],
            bottom: [0.0, 0.0],
        }
    }

    pub fn apply(&self, base: &[Point]) -> Vec<Point> {
        let (Some(first), Some(last)) = (value_at(base, self.start), value_before(base, self.end))
        else {
            return base.to_vec();
        };
        let length = self.end - self.start;
        if length <= 0.0 {
            return base.to_vec();
        }
        let map = |beat: f64, value: f32| {
            let x = ((beat - self.start) / length) as f32;
            let lerp = |e: [f32; 2]| e[0] + (e[1] - e[0]) * x;
            let (lo, hi) = (lerp(self.bottom), lerp(self.top));
            let to = self.new_start + x as f64 * (self.new_end - self.new_start);
            point(to, lo + value * (hi - lo))
        };
        let from = self.start.min(self.new_start);
        let until = self.end.max(self.new_end);
        let mut out: Vec<Point> = base.iter().filter(|p| p.beat < from).copied().collect();
        // Outside the box the envelope stays as it was, up to its edges
        if let Some(v) = value_before(base, from) {
            out.push(point(from, v));
            if self.new_start > from {
                out.push(point(self.new_start, v));
            }
        }
        out.push(map(self.start, first));
        out.extend(
            base.iter()
                .filter(|p| p.beat > self.start && p.beat < self.end)
                .map(|p| map(p.beat, p.value)),
        );
        out.push(map(self.end, last));
        if let Some(v) = value_at(base, until) {
            if self.new_end < until {
                out.push(point(self.new_end, v));
            }
            out.push(point(until, v));
        }
        out.extend(base.iter().filter(|p| p.beat > until));
        out
    }
}

/// Removes the time `start..end`; what follows moves left.
fn delete_time(points: &mut Vec<Point>, start: f64, end: f64) {
    let (Some(before), Some(after)) = (value_before(points, start), value_at(points, end)) else {
        return;
    };
    let mut out: Vec<Point> = points.iter().filter(|p| p.beat < start).copied().collect();
    out.push(point(start, before));
    if after != before {
        out.push(point(start, after));
    }
    out.extend(
        points
            .iter()
            .filter(|p| p.beat > end)
            .map(|p| point(p.beat - (end - start), p.value)),
    );
    *points = out;
}

/// Inserts empty time at `at`, holding the value over it.
fn insert_time(points: &mut Vec<Point>, at: f64, length: f64) {
    let (Some(before), Some(value)) = (value_before(points, at), value_at(points, at)) else {
        return;
    };
    let mut out: Vec<Point> = points.iter().filter(|p| p.beat < at).copied().collect();
    if before != value {
        out.push(point(at, before));
    }
    out.push(point(at, value));
    out.push(point(at + length, value));
    out.extend(
        points
            .iter()
            .filter(|p| p.beat > at)
            .map(|p| point(p.beat + length, p.value)),
    );
    *points = out;
}

/// Takes the points of `start..=end` out of the envelope.
fn cut_span(points: &mut Vec<Point>, start: f64, end: f64) -> Vec<Point> {
    let inside = |p: &Point| p.beat >= start - 1e-9 && p.beat <= end + 1e-9;
    let taken = points.iter().filter(|p| inside(p)).copied().collect();
    points.retain(|p| !inside(p));
    taken
}

/// Puts `taken` (the points of `start..=end`) there: it replaces what is inside;
/// points on the two edges belong to the neighbours and stay.
fn lay_span(points: &mut Vec<Point>, taken: Vec<Point>, start: f64, end: f64) {
    let mut out: Vec<Point> = points
        .iter()
        .filter(|p| p.beat <= start + 1e-9)
        .copied()
        .collect();
    out.extend(taken);
    out.extend(points.iter().filter(|p| p.beat >= end - 1e-9));
    out.dedup();
    *points = out;
}

/// Where an event was and where it went.
pub struct EventMove {
    pub from: TrackId,
    pub to: TrackId,
    pub old_start: f64,
    pub new_start: f64,
    pub length: f64,
}

/// Where an event is: (event, track, start, length).
pub type EventPlace = (ClipId, TrackId, f64, f64);

impl Track {
    pub fn envelope(&self, target: ParamTarget) -> Option<&Envelope> {
        self.automation.iter().find(|e| e.target == target)
    }

    pub fn envelope_mut(&mut self, target: ParamTarget) -> Option<&mut Envelope> {
        self.automation.iter_mut().find(|e| e.target == target)
    }

    /// The envelope for `target`; a new one starts empty.
    pub fn ensure_envelope(&mut self, target: ParamTarget, name: &str) -> &mut Envelope {
        let at = match self.automation.iter().position(|e| e.target == target) {
            Some(at) => at,
            None => {
                self.automation.push(Envelope {
                    target,
                    name: name.to_string(),
                    points: Vec::new(),
                });
                self.automation.len() - 1
            }
        };
        &mut self.automation[at]
    }

    /// Lane height of the volume or pan as the fader stands.
    pub fn lane_value(&self, target: ParamTarget) -> Option<f32> {
        match target {
            ParamTarget::Volume => Some(fader_db_to_norm(self.volume_db)),
            ParamTarget::Pan => Some((self.pan.clamp(-1.0, 1.0) + 1.0) / 2.0),
            ParamTarget::Plugin { .. } => None,
        }
    }

    pub fn set_lane_value(&mut self, target: ParamTarget, value: f32) {
        match target {
            ParamTarget::Volume => self.volume_db = fader_norm_to_db(value),
            ParamTarget::Pan => self.pan = (value * 2.0 - 1.0).clamp(-1.0, 1.0),
            ParamTarget::Plugin { .. } => {}
        }
    }

    /// What H steps through: the volume, the pan, then the other envelopes.
    pub fn parameters(&self) -> Vec<ParamTarget> {
        let mut all = vec![ParamTarget::Volume, ParamTarget::Pan];
        all.extend(
            self.automation
                .iter()
                .map(|e| e.target)
                .filter(|t| matches!(t, ParamTarget::Plugin { .. })),
        );
        all
    }
}

impl Session {
    /// Delete Time on a track's envelopes.
    pub fn automation_delete_time(&mut self, track: TrackId, start: f64, end: f64) {
        if let Some(t) = self.find_track_mut(track) {
            for e in &mut t.automation {
                delete_time(&mut e.points, start, end);
            }
        }
    }

    /// Insert Silence on a track's envelopes.
    pub fn automation_insert_time(&mut self, track: TrackId, at: f64, length: f64) {
        if let Some(t) = self.find_track_mut(track) {
            for e in &mut t.automation {
                insert_time(&mut e.points, at, length);
            }
        }
    }

    /// Where every event is, to see afterwards which ones moved.
    pub fn event_places(&self) -> Vec<EventPlace> {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| (c.id, t.id, c.start, c.length)))
            .collect()
    }

    /// Takes the automation along with the events that are not where `before`
    /// has them.
    pub fn follow_events(&mut self, before: &[EventPlace]) {
        if self.tracks.iter().all(|t| t.automation.is_empty()) {
            return;
        }
        let now: HashMap<ClipId, (TrackId, f64)> = self
            .event_places()
            .into_iter()
            .map(|(id, track, start, _)| (id, (track, start)))
            .collect();
        let moves: Vec<EventMove> = before
            .iter()
            .filter_map(|&(id, from, old_start, length)| {
                let &(to, new_start) = now.get(&id)?;
                Some(EventMove {
                    from,
                    to,
                    old_start,
                    new_start,
                    length,
                })
            })
            .collect();
        self.carry_automation(&moves);
    }

    /// Automation follows events: the points under each moved event go with it.
    /// Plugin envelopes stay on their track when the event changes tracks.
    pub fn carry_automation(&mut self, moves: &[EventMove]) {
        // Everything is picked up first, so events that swap places do not mix
        let mut carried = Vec::new();
        for m in moves {
            let delta = m.new_start - m.old_start;
            if m.from == m.to && delta == 0.0 {
                continue;
            }
            let Some(t) = self.find_track_mut(m.from) else {
                continue;
            };
            for e in &mut t.automation {
                let target = e.target;
                if m.from != m.to && matches!(target, ParamTarget::Plugin { .. }) {
                    continue;
                }
                let mut taken = cut_span(&mut e.points, m.old_start, m.old_start + m.length);
                if taken.is_empty() {
                    continue;
                }
                for p in &mut taken {
                    p.beat += delta;
                }
                carried.push((m.to, target, e.name.clone(), taken, m));
            }
        }
        for (track, target, name, taken, m) in carried {
            if let Some(t) = self.find_track_mut(track) {
                let points = &mut t.ensure_envelope(target, &name).points;
                lay_span(points, taken, m.new_start, m.new_start + m.length);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{Clip, ClipContent, TrackKind};

    fn line(points: &[(f64, f32)]) -> Vec<Point> {
        points.iter().map(|&(b, v)| point(b, v)).collect()
    }

    fn pairs(points: &[Point]) -> Vec<(f64, f32)> {
        points.iter().map(|p| (p.beat, p.value)).collect()
    }

    #[test]
    fn values_between_points_and_steps() {
        let e = line(&[(4.0, 0.0), (8.0, 1.0), (8.0, 0.5), (12.0, 0.5)]);
        assert_eq!(value_at(&[], 1.0), None);
        assert_eq!(value_at(&e, 0.0), Some(0.0));
        assert_eq!(value_at(&e, 6.0), Some(0.5));
        assert_eq!(value_at(&e, 8.0), Some(0.5));
        assert_eq!(value_at(&e, 7.0), Some(0.75));
        assert_eq!(value_at(&e, 99.0), Some(0.5));
    }

    #[test]
    fn a_touch_pass_writes_and_returns() {
        let old = line(&[(0.0, 0.5), (16.0, 0.5)]);
        let mut w = Writer::new(&old, 4.0);
        for beat in [4.0, 5.0, 6.0, 7.0] {
            w.push(beat, 1.0);
        }
        // The held value keeps only its ends
        let during = w.points(None);
        assert_eq!(
            pairs(&during),
            [(0.0, 0.5), (4.0, 0.5), (4.0, 1.0), (7.0, 1.0), (16.0, 0.5)]
        );
        let done = w.points(Some(0.25));
        assert_eq!(value_at(&done, 7.0), Some(1.0));
        assert_eq!(value_at(&done, 7.25), Some(0.5));
        assert_eq!(value_at(&done, 2.0), Some(0.5));
        // On an empty envelope the written value simply stays
        let mut w = Writer::new(&[], 2.0);
        w.push(2.0, 0.2);
        assert_eq!(value_at(&w.points(Some(0.25)), 10.0), Some(0.2));
    }

    #[test]
    fn a_steady_movement_is_two_points() {
        let mut w = Writer::new(&[], 0.0);
        for k in 0..=10 {
            w.push(k as f64 * 0.1, 0.5 - k as f32 * 0.02);
        }
        w.push(1.1, 0.3);
        w.push(1.2, 0.3);
        let out = w.points(None);
        assert_eq!(out.len(), 3, "{:?}", pairs(&out));
        assert_eq!(value_at(&out, 0.5), Some(0.4));
        assert_eq!(value_at(&out, 1.2), Some(0.3));
    }

    #[test]
    fn transform_scales_inside_the_box() {
        let base = line(&[(0.0, 0.5), (8.0, 0.5)]);
        let mut t = Transform::new(2.0, 6.0);
        t.top = [0.5, 1.0];
        let out = t.apply(&base);
        assert_eq!(value_at(&out, 1.0), Some(0.5));
        assert_eq!(value_at(&out, 2.0), Some(0.25));
        assert_eq!(value_at(&out, 4.0), Some(0.375));
        assert_eq!(value_at(&out, 6.0), Some(0.5));
        assert_eq!(value_at(&out, 7.0), Some(0.5));
        // Untouched box, untouched line
        let same = Transform::new(2.0, 6.0).apply(&base);
        assert!([1.0, 3.0, 5.0, 7.0].iter().all(|&b| value_at(&same, b) == Some(0.5)));
    }

    #[test]
    fn time_edits_move_the_envelope() {
        let mut e = line(&[(0.0, 0.0), (4.0, 1.0), (8.0, 0.0)]);
        insert_time(&mut e, 4.0, 4.0);
        assert_eq!(value_at(&e, 6.0), Some(1.0));
        assert_eq!(value_at(&e, 12.0), Some(0.0));
        delete_time(&mut e, 4.0, 8.0);
        assert_eq!(value_at(&e, 2.0), Some(0.5));
        assert_eq!(value_at(&e, 6.0), Some(0.5));
    }

    #[test]
    fn time_edits_at_a_step_preserve_the_envelope_before_it() {
        let mut e = line(&[(0.0, 0.0), (4.0, 0.0), (8.0, 1.0), (12.0, 1.0)]);
        delete_time(&mut e, 4.0, 8.0); // A step at beat 4
        assert_eq!(value_at(&e, 2.0), Some(0.0));
        let mut inserted = e.clone();
        insert_time(&mut inserted, 4.0, 4.0);
        delete_time(&mut e, 4.0, 8.0);
        assert_eq!((value_at(&inserted, 2.0), value_at(&e, 2.0)), (Some(0.0), Some(0.0)));
        assert_eq!(value_at(&inserted, 6.0), Some(1.0));
        assert_eq!(value_at(&e, 4.0), Some(1.0));
    }

    #[test]
    fn writing_or_transforming_at_a_step_preserves_its_left_side() {
        let e = line(&[(0.0, 0.0), (4.0, 0.0), (4.0, 1.0), (8.0, 1.0)]);
        let mut writer = Writer::new(&e, 4.0);
        writer.push(4.0, 0.25);
        // The line is flat before beat 4, including when either edge of the box is on the step.
        let edited = [
            writer.points(None),
            Transform::new(4.0, 8.0).apply(&e),
            Transform::new(0.0, 4.0).apply(&e),
        ];
        assert_eq!(edited.each_ref().map(|p| value_at(p, 2.0)), [Some(0.0); 3]);
        assert_eq!(edited.map(|p| value_at(&p, 4.0)), [Some(0.25), Some(1.0), Some(1.0)]);
    }

    #[test]
    fn automation_follows_a_moved_event() {
        let mut s = Session::new_song();
        let t = s.create_track("a", TrackKind::Audio);
        let id = t.id;
        s.tracks.push(t);
        s.find_track_mut(id)
            .unwrap()
            .ensure_envelope(ParamTarget::Volume, "")
            .points = line(&[(0.0, 0.1), (2.0, 0.9), (10.0, 0.3)]);
        s.carry_automation(&[EventMove {
            from: id,
            to: id,
            old_start: 1.0,
            new_start: 9.0,
            length: 2.0,
        }]);
        let e = s.find_track(id).unwrap().envelope(ParamTarget::Volume).unwrap();
        assert_eq!(pairs(&e.points), [(0.0, 0.1), (10.0, 0.9)]);
    }

    #[test]
    fn only_the_events_that_moved_take_automation_along() {
        let mut s = Session::new_song();
        let mut t = s.create_track("a", TrackKind::Audio);
        let id = t.id;
        let mut clips = Vec::new();
        for start in [0.0, 8.0] {
            let cid = s.alloc_clip_id();
            let content = ClipContent::Midi { notes: Vec::new() };
            let mut c = Clip::new(cid, "p", content);
            (c.start, c.length) = (start, 2.0);
            clips.push(cid);
            t.clips.push(c);
        }
        t.ensure_envelope(ParamTarget::Pan, "").points = line(&[(1.0, 0.2), (9.0, 0.8)]);
        s.tracks.push(t);
        let before = s.event_places();
        s.find_clip_mut(clips[0]).unwrap().start = 4.0;
        s.follow_events(&before);
        let e = s.find_track(id).unwrap().envelope(ParamTarget::Pan).unwrap();
        assert_eq!(pairs(&e.points), [(5.0, 0.2), (9.0, 0.8)]);
    }

    #[test]
    fn a_neighbours_point_survives_a_move_next_to_it() {
        let mut points = line(&[(8.0, 0.9)]);
        lay_span(&mut points, line(&[(5.0, 0.5), (8.0, 0.2)]), 4.0, 8.0);
        assert_eq!(pairs(&points), [(5.0, 0.5), (8.0, 0.2), (8.0, 0.9)]);
    }

    #[test]
    fn fader_positions_round_trip() {
        for db in [-60.0, -12.0, 0.0, 10.0] {
            assert!((fader_norm_to_db(fader_db_to_norm(db)) - db).abs() < 1e-3);
        }
    }
}
