//! Edits that push or pull what follows on a track: Ripple Edit, Duplicate and
//! Insert, and splitting at given positions.

use crate::model::session::{ClipId, Session, TrackId};

const EPS: f64 = 1e-9;

/// An event as it was before a move: (event, track, start).
pub type Origin = (ClipId, TrackId, f64);

impl Session {
    /// Cuts the events that go across `at`; returns the new right halves.
    pub fn split_events_at(&mut self, ids: &[ClipId], at: f64) -> Vec<ClipId> {
        let mut made = Vec::new();
        for &id in ids {
            let Some((track, clip)) = self.find_clip(id).map(|(t, c)| (t.id, c.clone())) else {
                continue;
            };
            if at <= clip.start + EPS || at >= clip.end() - EPS {
                continue;
            }
            let new_id = self.alloc_clip_id();
            let Some((left, right)) = clip.split(at, self.bpm, new_id) else {
                continue;
            };
            if let Some(t) = self.find_track_mut(track) {
                if let Some(slot) = t.clips.iter_mut().find(|c| c.id == id) {
                    *slot = left;
                }
                t.clips.push(right);
            }
            made.push(new_id);
        }
        made
    }

    /// The tracks the events are on, in song order.
    fn tracks_of(&self, ids: &[ClipId]) -> Vec<TrackId> {
        self.tracks
            .iter()
            .filter(|t| t.clips.iter().any(|c| ids.contains(&c.id)))
            .map(|t| t.id)
            .collect()
    }

    /// Opens `length` beats of room at `at`: events across it are cut and what
    /// comes after moves right. `keep` stay where they are.
    fn make_room(&mut self, track: TrackId, at: f64, length: f64, keep: &[ClipId]) {
        let others = |s: &Session| -> Vec<ClipId> {
            s.find_track(track)
                .map(|t| {
                    t.clips
                        .iter()
                        .map(|c| c.id)
                        .filter(|id| !keep.contains(id))
                        .collect()
                })
                .unwrap_or_default()
        };
        let ids = others(self);
        self.split_events_at(&ids, at);
        let ids = others(self);
        if let Some(t) = self.find_track_mut(track) {
            for c in &mut t.clips {
                if ids.contains(&c.id) && c.start >= at - EPS {
                    c.start += length;
                }
            }
        }
    }

    /// Makes room for events just put on their tracks (ripple paste).
    pub fn insert_events(&mut self, ids: &[ClipId]) {
        let Some((first, last)) = self.events_span(ids) else {
            return;
        };
        for track in self.tracks_of(ids) {
            self.make_room(track, first, last - first, ids);
        }
    }

    /// Duplicate and Insert: the copies go right after the selection, and what was
    /// there moves right to make room.
    pub fn duplicate_insert(&mut self, ids: &[ClipId], shared: bool) -> Vec<ClipId> {
        let Some((first, last)) = self.events_span(ids) else {
            return Vec::new();
        };
        for track in self.tracks_of(ids) {
            self.make_room(track, last, last - first, &[]);
        }
        self.duplicate_events(ids, shared)
    }

    /// Closes the gaps that the (start, end) ranges leave on a track.
    fn close_gaps(&mut self, track: TrackId, gaps: &[(f64, f64)]) {
        let mut gaps = gaps.to_vec();
        gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Overlapping ranges count once
        let mut joined: Vec<(f64, f64)> = Vec::new();
        for (start, end) in gaps {
            match joined.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => joined.push((start, end)),
            }
        }
        if let Some(t) = self.find_track_mut(track) {
            for c in &mut t.clips {
                let before: f64 = joined
                    .iter()
                    .map(|&(s, e)| (e.min(c.start) - s).max(0.0))
                    .sum();
                c.start = (c.start - before).max(0.0);
            }
        }
    }

    /// Ripple delete: removes the events and moves what follows into the gaps.
    pub fn ripple_delete(&mut self, ids: &[ClipId]) {
        for track in self.tracks_of(ids) {
            let gaps: Vec<(f64, f64)> = ids
                .iter()
                .filter_map(|id| self.find_clip(*id))
                .filter(|(t, _)| t.id == track)
                .map(|(_, c)| (c.start, c.end()))
                .collect();
            for &id in ids {
                if self.find_clip(id).is_some_and(|(t, _)| t.id == track) {
                    self.take_clip(id);
                }
            }
            self.close_gaps(track, &gaps);
        }
    }

    /// Ripple nudge: the events and everything after them on their tracks move.
    pub fn ripple_shift(&mut self, ids: &[ClipId], delta: f64) {
        let Some((first, _)) = self.events_span(ids) else {
            return;
        };
        let delta = delta.max(-first);
        for track in self.tracks_of(ids) {
            let Some(t) = self.find_track_mut(track) else {
                continue;
            };
            let from = t
                .clips
                .iter()
                .filter(|c| ids.contains(&c.id))
                .map(|c| c.start)
                .fold(f64::MAX, f64::min);
            for c in &mut t.clips {
                if c.start >= from - EPS {
                    c.start = (c.start + delta).max(0.0);
                }
            }
        }
    }

    /// Ripple trim: after the ends of events moved, what followed keeps its
    /// distance. `old` holds (event, end before the trim).
    pub fn ripple_trim(&mut self, old: &[(ClipId, f64)]) {
        for track in &mut self.tracks {
            let changes: Vec<(ClipId, f64, f64)> = old
                .iter()
                .filter_map(|&(id, end)| {
                    let c = track.clips.iter().find(|c| c.id == id)?;
                    Some((id, end, c.end() - end))
                })
                .collect();
            if changes.is_empty() {
                continue;
            }
            for c in &mut track.clips {
                let shift: f64 = changes
                    .iter()
                    .filter(|&&(id, end, _)| id != c.id && c.start >= end - EPS)
                    .map(|&(_, _, delta)| delta)
                    .sum();
                c.start = (c.start + shift).max(0.0);
            }
        }
    }

    /// Ripple move: the events were put somewhere else (dragged). The gaps they
    /// left close and the others make room where they landed, so events swap
    /// places. A small move inside the old range pushes the followers along.
    pub fn ripple_drop(&mut self, from: &[Origin]) {
        let ids: Vec<ClipId> = from.iter().map(|o| o.0).collect();
        let Some((first, _)) = self.events_span(&ids) else {
            return;
        };
        let old_first = from.iter().map(|o| o.2).fold(f64::MAX, f64::min);
        let length = |s: &Session, id| s.find_clip(id).map_or(0.0, |(_, c)| c.length);
        let old_last = from
            .iter()
            .map(|o| o.2 + length(self, o.0))
            .fold(f64::MIN, f64::max);
        let same_tracks = from
            .iter()
            .all(|o| self.find_clip(o.0).is_some_and(|(t, _)| t.id == o.1));
        if same_tracks && first >= old_first - EPS && first < old_last - EPS {
            let delta = first - old_first;
            if delta > EPS {
                for &(id, _, start) in from {
                    if let Some(c) = self.find_clip_mut(id) {
                        c.start = start;
                    }
                }
                self.ripple_shift(&ids, delta);
            }
            return;
        }
        // Lift the moved events out, close up behind them, then put them back in
        let lifted: Vec<_> = ids
            .iter()
            .filter_map(|id| self.take_clip(*id))
            .collect();
        let mut sources: Vec<TrackId> = from.iter().map(|o| o.1).collect();
        sources.sort_unstable();
        sources.dedup();
        for track in sources {
            let gaps: Vec<(f64, f64)> = from
                .iter()
                .filter(|o| o.1 == track)
                .filter_map(|o| {
                    let (_, c) = lifted.iter().find(|(_, c)| c.id == o.0)?;
                    Some((o.2, o.2 + c.length))
                })
                .collect();
            self.close_gaps(track, &gaps);
        }
        for (track, clip) in lifted {
            if let Some(t) = self.find_track_mut(track) {
                t.clips.push(clip);
            }
        }
        self.insert_events(&ids);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{Clip, ClipContent, TrackKind};

    /// One instrument track with parts of the given (start, length).
    fn song(parts: &[(f64, f64)]) -> (Session, Vec<ClipId>) {
        let mut s = Session::new_song();
        let mut t = s.create_track("t", TrackKind::Instrument);
        let mut ids = Vec::new();
        for &(start, length) in parts {
            let id = s.alloc_clip_id();
            ids.push(id);
            let mut c = Clip::new(id, "p", ClipContent::Midi { notes: Vec::new() });
            (c.start, c.length) = (start, length);
            t.clips.push(c);
        }
        s.tracks.push(t);
        (s, ids)
    }

    /// (start, length) of every event, in time order.
    fn layout(s: &Session) -> Vec<(f64, f64)> {
        let mut all: Vec<(f64, f64)> =
            s.tracks[0].clips.iter().map(|c| (c.start, c.length)).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all
    }

    #[test]
    fn splitting_at_a_position_cuts_only_what_crosses_it() {
        let (mut s, ids) = song(&[(0.0, 4.0), (4.0, 4.0)]);
        assert_eq!(s.split_events_at(&ids, 4.0), Vec::<ClipId>::new());
        assert_eq!(s.split_events_at(&ids, 6.0).len(), 1);
        assert_eq!(layout(&s), [(0.0, 4.0), (4.0, 2.0), (6.0, 2.0)]);
    }

    #[test]
    fn ripple_delete_closes_the_gaps() {
        let (mut s, ids) = song(&[(0.0, 4.0), (4.0, 2.0), (8.0, 4.0), (12.0, 4.0)]);
        s.ripple_delete(&[ids[0], ids[2]]);
        assert_eq!(layout(&s), [(0.0, 2.0), (4.0, 4.0)]);
    }

    #[test]
    fn duplicate_and_insert_pushes_what_follows() {
        let (mut s, ids) = song(&[(0.0, 4.0), (2.0, 4.0)]);
        s.duplicate_insert(&ids[..1], false);
        // The event across the end of the selection is cut there
        assert_eq!(layout(&s), [(0.0, 4.0), (2.0, 2.0), (4.0, 4.0), (8.0, 2.0)]);
    }

    #[test]
    fn ripple_nudge_and_trim_keep_the_followers_distance() {
        let (mut s, ids) = song(&[(0.0, 4.0), (4.0, 4.0), (10.0, 2.0)]);
        s.ripple_shift(&ids[1..2], 1.0);
        assert_eq!(layout(&s), [(0.0, 4.0), (5.0, 4.0), (11.0, 2.0)]);
        // Two ends trimmed at once: each pushes what comes after it
        s.find_clip_mut(ids[0]).unwrap().length = 6.0;
        s.find_clip_mut(ids[1]).unwrap().length = 5.0;
        s.ripple_trim(&[(ids[0], 4.0), (ids[1], 9.0)]);
        assert_eq!(layout(&s), [(0.0, 6.0), (7.0, 5.0), (14.0, 2.0)]);
    }

    #[test]
    fn ripple_move_closes_each_source_track_once_in_any_selection_order() {
        let (mut s, ids) = song(&[(0.0, 4.0), (0.0, 4.0), (4.0, 4.0), (8.0, 4.0), (12.0, 4.0)]);
        let mut other = s.create_track("b", TrackKind::Instrument);
        let (a, b) = (s.tracks[0].id, other.id);
        other.clips.push(s.take_clip(ids[1]).unwrap().1);
        s.tracks.push(other);

        // Ctrl-click A, B, A and move the selection to beat 16.
        s.shift_events(&ids[..3], 16.0);
        s.ripple_drop(&[(ids[0], a, 0.0), (ids[1], b, 0.0), (ids[2], a, 4.0)]);
        assert_eq!(layout(&s), [(0.0, 4.0), (4.0, 4.0), (16.0, 4.0), (20.0, 4.0)]);
    }

    #[test]
    fn ripple_move_swaps_places() {
        let (mut s, ids) = song(&[(0.0, 4.0), (4.0, 4.0), (8.0, 4.0)]);
        let track = s.tracks[0].id;
        // The second dragged onto the start of the first
        s.find_clip_mut(ids[1]).unwrap().start = 0.0;
        s.ripple_drop(&[(ids[1], track, 4.0)]);
        assert_eq!(s.find_clip(ids[1]).unwrap().1.start, 0.0);
        assert_eq!(s.find_clip(ids[0]).unwrap().1.start, 4.0);
        // And the one now first dragged onto the start of the one after it
        s.find_clip_mut(ids[1]).unwrap().start = 4.0;
        s.ripple_drop(&[(ids[1], track, 0.0)]);
        assert_eq!(s.find_clip(ids[0]).unwrap().1.start, 0.0);
        assert_eq!(s.find_clip(ids[1]).unwrap().1.start, 4.0);
        assert_eq!(layout(&s), [(0.0, 4.0), (4.0, 4.0), (8.0, 4.0)]);
        // A small move pushes the followers along instead of cutting them
        s.find_clip_mut(ids[0]).unwrap().start = 1.0;
        s.ripple_drop(&[(ids[0], track, 0.0)]);
        assert_eq!(layout(&s), [(1.0, 4.0), (5.0, 4.0), (9.0, 4.0)]);
    }
}
