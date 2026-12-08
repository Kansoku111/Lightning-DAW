//! Editing several events at once.

use crate::model::session::{Clip, ClipContent, ClipId, Session, TrackId, TrackKind};
use std::path::PathBuf;

impl Session {
    /// Audio files the song's events use (Studio One's Pool), with how many events
    /// use each.
    pub fn pool(&self) -> Vec<(PathBuf, usize)> {
        let mut files: Vec<(PathBuf, usize)> = Vec::new();
        for c in self.tracks.iter().flat_map(|t| &t.clips) {
            if let ClipContent::Audio { path, .. } = &c.content {
                match files.iter_mut().find(|f| f.0 == *path) {
                    Some(f) => f.1 += 1,
                    None => files.push((path.clone(), 1)),
                }
            }
        }
        files.sort_by_key(|f| f.0.file_name().map(|n| n.to_ascii_lowercase()));
        files
    }

    /// First start and last end of the events.
    pub fn events_span(&self, ids: &[ClipId]) -> Option<(f64, f64)> {
        ids.iter()
            .filter_map(|id| self.find_clip(*id))
            .map(|(_, c)| (c.start, c.end()))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    }

    /// Moves the events together; none goes before the start of the song.
    pub fn shift_events(&mut self, ids: &[ClipId], delta: f64) {
        let Some((first, _)) = self.events_span(ids) else {
            return;
        };
        let delta = delta.max(-first);
        for id in ids {
            if let Some(c) = self.find_clip_mut(*id) {
                c.start = (c.start + delta).max(0.0);
            }
        }
    }

    /// Copies of the events right after the whole selection. `shared`: instrument
    /// parts keep the same notes as their originals.
    pub fn duplicate_events(&mut self, ids: &[ClipId], shared: bool) -> Vec<ClipId> {
        let Some((first, last)) = self.events_span(ids) else {
            return Vec::new();
        };
        let mut made = Vec::new();
        for &id in ids {
            let Some((tid, mut copy)) = self.find_clip(id).map(|(t, c)| (t.id, c.clone())) else {
                continue;
            };
            copy.id = self.alloc_clip_id();
            copy.start += last - first;
            copy.shared = None;
            if shared && copy.is_midi() {
                let group = self.find_clip(id).and_then(|(_, c)| c.shared).unwrap_or(id);
                copy.shared = Some(group);
                if let Some(c) = self.find_clip_mut(id) {
                    c.shared = Some(group);
                }
            }
            made.push(copy.id);
            if let Some(t) = self.find_track_mut(tid) {
                t.clips.push(copy);
            }
        }
        made
    }

    /// Pastes copied events so that the first starts at `at`. Events from one track
    /// go to `target`; events from several keep their distance from the top one.
    /// An event that does not fit a track kind stays on a track that can hold it.
    pub fn paste_events(
        &mut self,
        copied: &[(TrackId, Clip)],
        at: f64,
        target: TrackId,
    ) -> Vec<(TrackId, ClipId)> {
        let Some(first) = copied.iter().map(|(_, c)| c.start).reduce(f64::min) else {
            return Vec::new();
        };
        let index = |s: &Session, id: TrackId| s.tracks.iter().position(|t| t.id == id);
        let top = copied.iter().filter_map(|(t, _)| index(self, *t)).min();
        let one_track = copied.iter().all(|(t, _)| *t == copied[0].0);
        let offset = match (index(self, target), top) {
            (Some(to), Some(top)) => to as isize - top as isize,
            _ => 0,
        };
        let mut made = Vec::new();
        for (source, clip) in copied {
            let kind = if clip.is_midi() {
                TrackKind::Instrument
            } else {
                TrackKind::Audio
            };
            let wanted = if one_track {
                Some(target)
            } else {
                index(self, *source)
                    .and_then(|i| i.checked_add_signed(offset))
                    .and_then(|i| self.tracks.get(i))
                    .map(|t| t.id)
            };
            let fits = |id: &TrackId| self.find_track(*id).is_some_and(|t| t.kind == kind);
            let Some(tid) = wanted
                .filter(fits)
                .or_else(|| Some(*source).filter(fits))
                .or_else(|| self.tracks.iter().find(|t| t.kind == kind).map(|t| t.id))
            else {
                continue;
            };
            let mut clip = clip.clone();
            clip.id = self.alloc_clip_id();
            clip.shared = None;
            clip.start = (at + clip.start - first).max(0.0);
            made.push((tid, clip.id));
            if let Some(t) = self.find_track_mut(tid) {
                t.clips.push(clip);
            }
        }
        made
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tracks: instrument (events at 0 and 4), instrument (event at 6), audio.
    fn song() -> (Session, Vec<ClipId>) {
        let mut s = Session::new_song();
        let mut ids = Vec::new();
        for (kind, starts) in [
            (TrackKind::Instrument, vec![0.0, 4.0]),
            (TrackKind::Instrument, vec![6.0]),
            (TrackKind::Audio, vec![]),
        ] {
            let mut t = s.create_track("t", kind);
            for start in starts {
                let id = s.alloc_clip_id();
                ids.push(id);
                t.clips.push(Clip {
                    id,
                    name: "p".into(),
                    start,
                    length: 2.0,
                    muted: false,
                    shared: None,
                    content: ClipContent::Midi { notes: Vec::new() },
                });
            }
            s.tracks.push(t);
        }
        (s, ids)
    }

    fn start(s: &Session, id: ClipId) -> f64 {
        s.find_clip(id).unwrap().1.start
    }

    #[test]
    fn events_move_together_and_stop_at_zero() {
        let (mut s, ids) = song();
        s.shift_events(&ids[1..], -10.0);
        assert_eq!((start(&s, ids[1]), start(&s, ids[2])), (0.0, 2.0));
        assert_eq!(s.events_span(&ids), Some((0.0, 4.0)));
    }

    #[test]
    fn duplicates_follow_the_whole_selection() {
        let (mut s, ids) = song();
        // Selection 4..8: the copies start 4 beats later
        let made = s.duplicate_events(&ids[1..], false);
        assert_eq!((start(&s, made[0]), start(&s, made[1])), (8.0, 10.0));
        let shared = s.duplicate_events(&ids[..1], true);
        assert_eq!(s.find_clip(shared[0]).unwrap().1.shared, Some(ids[0]));
        assert_eq!(s.find_clip(ids[0]).unwrap().1.shared, Some(ids[0]));
    }

    #[test]
    fn pool_lists_each_file_once() {
        let (mut s, ids) = song();
        for (id, name) in [(ids[0], "b.wav"), (ids[1], "A.wav"), (ids[2], "b.wav")] {
            s.find_clip_mut(id).unwrap().content = ClipContent::Audio {
                path: PathBuf::from(name),
                offset_sec: 0.0,
            };
        }
        let pool = s.pool();
        assert_eq!(pool, [(PathBuf::from("A.wav"), 1), (PathBuf::from("b.wav"), 2)]);
    }

    #[test]
    fn pasting_keeps_the_layout() {
        let (mut s, ids) = song();
        let copied: Vec<(TrackId, Clip)> = [ids[1], ids[2]]
            .iter()
            .map(|id| s.find_clip(*id).map(|(t, c)| (t.id, c.clone())).unwrap())
            .collect();
        let (t1, t2, audio) = (s.tracks[0].id, s.tracks[1].id, s.tracks[2].id);
        // Two tracks: the layout moves down with the target
        let made = s.paste_events(&copied, 20.0, t2);
        // The second cannot go to the audio track below, so it stays on its own track
        assert_eq!(made.iter().map(|m| m.0).collect::<Vec<_>>(), [t2, t2]);
        assert_eq!((start(&s, made[0].1), start(&s, made[1].1)), (20.0, 22.0));
        // One track: everything goes to the target
        let made = s.paste_events(&copied[..1], 0.0, t2);
        assert_eq!(made[0].0, t2);
        // A part never lands on an audio track
        let made = s.paste_events(&copied[..1], 0.0, audio);
        assert_eq!(made[0].0, t1);
    }
}
