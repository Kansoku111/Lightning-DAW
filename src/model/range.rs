//! Range selections (time on a track): cutting them out, copying them, and
//! removing or inserting time.

use crate::model::session::{Clip, ClipId, MidiNote, Session, TrackId};

const EPS: f64 = 1e-9;

/// A stretch of time selected on one track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TimeRange {
    pub track: TrackId,
    pub start: f64,
    pub end: f64,
}

/// First start and last end of the ranges.
pub fn extent(ranges: &[TimeRange]) -> Option<(f64, f64)> {
    ranges
        .iter()
        .map(|r| (r.start, r.end))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
}

/// The (start, end) pairs joined where they overlap, latest first.
fn joined(spans: impl Iterator<Item = (f64, f64)>) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = spans.filter(|s| s.1 > s.0 + EPS).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (start, end) in spans {
        match out.last_mut() {
            Some(last) if start <= last.1 + EPS => last.1 = last.1.max(end),
            _ => out.push((start, end)),
        }
    }
    out.reverse();
    out
}

impl Session {
    /// The events of a track that overlap `start..end`.
    fn events_across(&self, track: TrackId, start: f64, end: f64) -> Vec<ClipId> {
        self.find_track(track)
            .map(|t| {
                t.clips
                    .iter()
                    .filter(|c| c.start < end - EPS && c.end() > start + EPS)
                    .map(|c| c.id)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Split Range: cuts the events at the edges of the ranges and returns the
    /// pieces inside.
    pub fn split_ranges(&mut self, ranges: &[TimeRange]) -> Vec<ClipId> {
        for r in ranges {
            for at in [r.start, r.end] {
                let ids = self.events_across(r.track, r.start, r.end);
                self.split_events_at(&ids, at);
            }
        }
        let mut inside = Vec::new();
        for r in ranges {
            for id in self.events_across(r.track, r.start, r.end) {
                if !inside.contains(&id) {
                    inside.push(id);
                }
            }
        }
        inside
    }

    /// Copies of what is inside the ranges; the song stays as it is.
    pub fn copy_ranges(&self, ranges: &[TimeRange]) -> Vec<(TrackId, Clip)> {
        let mut out = Vec::new();
        for track in &self.tracks {
            let spans = joined(
                ranges
                    .iter()
                    .filter(|r| r.track == track.id)
                    .map(|r| (r.start, r.end)),
            );
            for (start, end) in spans.into_iter().rev() {
                for clip in &track.clips {
                    if clip.start >= end - EPS || clip.end() <= start + EPS {
                        continue;
                    }
                    let mut piece = clip.clone();
                    // The ids of the pieces are given when they are pasted
                    if let Some((_, right)) = piece.split(start, self.bpm, clip.id) {
                        piece = right;
                    }
                    if let Some((left, _)) = piece.split(end, self.bpm, clip.id) {
                        piece = left;
                    }
                    out.push((track.id, piece));
                }
            }
        }
        out
    }

    /// Duplicates the ranges right after themselves. `insert` pushes what is
    /// there further right. Returns the ranges of the copies.
    pub fn duplicate_ranges(&mut self, ranges: &[TimeRange], insert: bool) -> Vec<TimeRange> {
        let Some((first, last)) = extent(ranges) else {
            return Vec::new();
        };
        let length = last - first;
        let copies = self.copy_ranges(ranges);
        if insert {
            let room: Vec<TimeRange> = ranges
                .iter()
                .map(|r| TimeRange {
                    track: r.track,
                    start: last,
                    end: last + length,
                })
                .collect();
            self.insert_silence(&room, false);
        }
        for (track, mut clip) in copies {
            clip.id = self.alloc_clip_id();
            clip.start += length;
            clip.shared = None;
            if let Some(t) = self.find_track_mut(track) {
                t.clips.push(clip);
            }
        }
        ranges
            .iter()
            .map(|r| TimeRange {
                track: r.track,
                start: r.start + length,
                end: r.end + length,
            })
            .collect()
    }

    /// Markers and the other positions of the song follow `map`.
    fn move_positions(&mut self, map: impl Fn(f64) -> f64) {
        for m in &mut self.markers {
            m.beat = map(m.beat);
        }
        for l in &mut self.lyrics {
            l.beat = map(l.beat);
        }
        let marks = [&mut self.song_start, &mut self.song_end, &mut self.play_start];
        for beat in marks.into_iter().flatten() {
            *beat = map(*beat);
        }
        let (start, end) = (map(self.loop_start), map(self.loop_end));
        // A loop range removed as a whole keeps its length
        if end > start + EPS {
            (self.loop_start, self.loop_end) = (start, end);
        }
    }

    /// Delete Time: removes the stretches and moves what follows back.
    /// `song_wide`: markers, loop and song positions move too.
    pub fn delete_time(&mut self, ranges: &[TimeRange], song_wide: bool) {
        let tracks: Vec<TrackId> = self.tracks.iter().map(|t| t.id).collect();
        for track in tracks {
            let spans = joined(
                ranges
                    .iter()
                    .filter(|r| r.track == track)
                    .map(|r| (r.start, r.end)),
            );
            // Latest first, so the earlier positions stay right
            for (start, end) in spans {
                let inside = self.split_ranges(&[TimeRange { track, start, end }]);
                for id in inside {
                    self.take_clip(id);
                }
                if let Some(t) = self.find_track_mut(track) {
                    for c in &mut t.clips {
                        if c.start >= end - EPS {
                            c.start -= end - start;
                        }
                    }
                }
                self.shift_layers(track, start, end, false);
                self.automation_delete_time(track, start, end);
            }
        }
        if song_wide {
            for (start, end) in joined(ranges.iter().map(|r| (r.start, r.end))) {
                self.move_positions(|b| {
                    if b >= end {
                        b - (end - start)
                    } else {
                        b.min(start)
                    }
                });
            }
        }
    }

    /// Insert Silence: cuts at the start of each stretch and moves what follows
    /// right by its length.
    pub fn insert_silence(&mut self, ranges: &[TimeRange], song_wide: bool) {
        let tracks: Vec<TrackId> = self.tracks.iter().map(|t| t.id).collect();
        for track in tracks {
            let spans = joined(
                ranges
                    .iter()
                    .filter(|r| r.track == track)
                    .map(|r| (r.start, r.end)),
            );
            for (start, end) in spans {
                let ids = self.events_across(track, start, f64::MAX);
                self.split_events_at(&ids, start);
                if let Some(t) = self.find_track_mut(track) {
                    for c in &mut t.clips {
                        if c.start >= start - EPS {
                            c.start += end - start;
                        }
                    }
                }
                self.shift_layers(track, start, end, true);
                self.automation_insert_time(track, start, end - start);
            }
        }
        if song_wide {
            for (start, end) in joined(ranges.iter().map(|r| (r.start, r.end))) {
                self.move_positions(|b| if b >= start { b + (end - start) } else { b });
            }
        }
    }
}

/// Split tool in the editor: cuts the notes that go across `at` (part time).
/// Returns the new right halves.
pub fn split_notes(notes: &mut Vec<MidiNote>, which: &[usize], at: f64) -> Vec<usize> {
    let mut made = Vec::new();
    for &i in which {
        let n = notes[i];
        if at <= n.start + EPS || at >= n.start + n.length - EPS {
            continue;
        }
        notes[i].length = at - n.start;
        made.push(notes.len());
        notes.push(MidiNote::new(n.pitch, at, n.start + n.length - at, n.velocity));
    }
    made
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{ClipContent, TrackKind};

    /// Two instrument tracks, each with parts at 0..4 and 4..8 and a note per beat.
    fn song() -> (Session, [TrackId; 2]) {
        let mut s = Session::new_song();
        let mut tracks = [0; 2];
        for slot in &mut tracks {
            let mut t = s.create_track("t", TrackKind::Instrument);
            *slot = t.id;
            for start in [0.0, 4.0] {
                let notes = (0..4)
                    .map(|k| MidiNote::new(60 + k as u8, k as f64, 0.5, 90))
                    .collect();
                let mut c = Clip::new(s.alloc_clip_id(), "p", ClipContent::Midi { notes });
                (c.start, c.length) = (start, 4.0);
                t.clips.push(c);
            }
            s.tracks.push(t);
        }
        (s, tracks)
    }

    fn layout(s: &Session, track: TrackId) -> Vec<(f64, f64)> {
        let mut all: Vec<(f64, f64)> = s
            .find_track(track)
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.length))
            .collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all
    }

    fn range(track: TrackId, start: f64, end: f64) -> TimeRange {
        TimeRange { track, start, end }
    }

    #[test]
    fn splitting_and_copying_a_range() {
        let (mut s, [a, b]) = song();
        let r = [range(a, 2.0, 6.0)];
        let copied = s.copy_ranges(&r);
        let got: Vec<_> = copied.iter().map(|(_, c)| (c.start, c.length)).collect();
        assert_eq!(got, [(2.0, 2.0), (4.0, 2.0)]);
        assert_eq!(layout(&s, a).len(), 2);
        assert_eq!(s.split_ranges(&r).len(), 2);
        assert_eq!(layout(&s, a), [(0.0, 2.0), (2.0, 2.0), (4.0, 2.0), (6.0, 2.0)]);
        assert_eq!(layout(&s, b).len(), 2);
    }

    #[test]
    fn copying_overlapping_ranges_counts_each_note_once_per_track() {
        let (s, [a, b]) = song();
        let copied = s.copy_ranges(&[
            range(a, 0.0, 3.0),
            range(b, 2.0, 3.0),
            range(a, 2.0, 4.0),
            range(a, 6.0, 7.0),
        ]);
        let beats = |track| {
            let mut beats = Vec::new();
            for (t, clip) in &copied {
                if *t == track {
                    beats.extend(clip.played_notes().iter().map(|n| clip.start + n.start));
                }
            }
            beats.sort_by(f64::total_cmp);
            beats
        };
        assert_eq!(beats(a), [0.0, 1.0, 2.0, 3.0, 6.0]);
        assert_eq!(beats(b), [2.0]);
    }

    #[test]
    fn duplicating_overlapping_ranges_does_not_stack_events() {
        let (mut s, [a, _]) = song();
        s.duplicate_ranges(&[range(a, 0.0, 5.0), range(a, 3.0, 8.0)], false);
        assert_eq!(layout(&s, a), [(0.0, 4.0), (4.0, 4.0), (8.0, 4.0), (12.0, 4.0)]);
    }

    #[test]
    fn deleting_time_moves_what_follows_and_the_markers() {
        let (mut s, [a, b]) = song();
        s.add_marker(1.0, "in");
        s.add_marker(3.0, "gone");
        s.add_marker(7.0, "after");
        s.delete_time(&[range(a, 2.0, 6.0), range(b, 2.0, 6.0)], true);
        assert_eq!(layout(&s, a), [(0.0, 2.0), (2.0, 2.0)]);
        assert_eq!(layout(&s, b), layout(&s, a));
        let at: Vec<f64> = s.markers.iter().map(|m| m.beat).collect();
        assert_eq!(at, [1.0, 2.0, 3.0]);
        // One track only: the markers stay
        s.delete_time(&[range(a, 0.0, 2.0)], false);
        assert_eq!(layout(&s, a), [(0.0, 2.0)]);
        assert_eq!(s.markers[2].beat, 3.0);
    }

    #[test]
    fn inserting_silence_cuts_and_pushes() {
        let (mut s, [a, b]) = song();
        s.add_marker(6.0, "m");
        s.insert_silence(&[range(a, 2.0, 4.0), range(b, 2.0, 4.0)], true);
        assert_eq!(layout(&s, a), [(0.0, 2.0), (4.0, 2.0), (6.0, 4.0)]);
        assert_eq!(s.markers[0].beat, 8.0);
    }

    #[test]
    fn duplicating_a_range() {
        let (mut s, [a, _]) = song();
        let made = s.duplicate_ranges(&[range(a, 0.0, 2.0)], true);
        assert_eq!(made, [range(a, 2.0, 4.0)]);
        assert_eq!(layout(&s, a), [(0.0, 2.0), (2.0, 2.0), (4.0, 2.0), (6.0, 4.0)]);
    }

    #[test]
    fn split_tool_cuts_notes_across_the_point() {
        let mut notes = vec![MidiNote::new(60, 0.0, 2.0, 90), MidiNote::new(62, 2.0, 1.0, 90)];
        assert_eq!(split_notes(&mut notes, &[0, 1], 0.5), [2]);
        assert_eq!((notes[0].length, notes[2].start, notes[2].length), (0.5, 0.5, 1.5));
    }
}
