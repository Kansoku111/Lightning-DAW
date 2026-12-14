//! Editing several events at once.

use crate::model::controls::{self, Control};
use crate::model::session::{
    Clip, ClipContent, ClipId, MidiNote, Session, TrackId, TrackKind,
};
use std::path::PathBuf;

impl Session {
    /// Audio files the song's events use (Studio One's Pool), with how many events
    /// use each.
    pub fn pool(&self) -> Vec<(PathBuf, usize)> {
        let mut files: Vec<(PathBuf, usize)> = Vec::new();
        let all = self
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().chain(t.layers.iter().flat_map(|l| &l.clips)));
        for c in all {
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
            if shared && copy.is_midi() {
                let group = copy.shared.unwrap_or_else(|| {
                    // After separation or a split, the old copies may still use this id.
                    let taken = self.tracks.iter().flat_map(|t| &t.clips).any(|c| c.shared == Some(id));
                    if taken { copy.id } else { id }
                });
                copy.shared = Some(group);
                if let Some(c) = self.find_clip_mut(id) {
                    c.shared = Some(group);
                }
            } else {
                copy.shared = None;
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

    /// Separate Shared Copies: the events stop sharing their notes.
    pub fn separate_shared(&mut self, ids: &[ClipId]) {
        for &id in ids {
            if let Some(c) = self.find_clip_mut(id) {
                c.shared = None;
            }
        }
        // A copy left alone in its group is not shared any more
        let groups: Vec<ClipId> = self
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .filter_map(|c| c.shared)
            .collect();
        for c in self.tracks.iter_mut().flat_map(|t| &mut t.clips) {
            if c.shared
                .is_some_and(|g| groups.iter().filter(|&&o| o == g).count() < 2)
            {
                c.shared = None;
            }
        }
    }

    /// Moves the events to the next track of their kind above or below. `order`
    /// holds the tracks as shown. Nothing moves unless all of them can.
    pub fn move_events_vertically(&mut self, ids: &[ClipId], up: bool, order: &[TrackId]) -> bool {
        let targets: Option<Vec<(ClipId, TrackId)>> = ids
            .iter()
            .map(|&id| {
                let (track, _) = self.find_clip(id)?;
                let kind = track.kind;
                let at = order.iter().position(|&t| t == track.id)?;
                let fits = |t: &&TrackId| self.find_track(**t).is_some_and(|t| t.kind == kind);
                let to = if up {
                    order[..at].iter().rev().find(fits)
                } else {
                    order[at + 1..].iter().find(fits)
                };
                to.map(|&t| (id, t))
            })
            .collect();
        let Some(targets) = targets.filter(|t| !t.is_empty()) else {
            return false;
        };
        for (id, to) in targets {
            if let Some((_, clip)) = self.take_clip(id) {
                if let Some(t) = self.find_track_mut(to) {
                    t.clips.push(clip);
                }
            }
        }
        true
    }

    /// Merge Events: on every track with two or more of the events, they become one.
    /// Muted events add nothing unless all of them are muted. Audio events that are
    /// not neighbouring pieces of one file need new audio from `render`, which gets
    /// the events with the range to cover and returns the file. Returns the merged
    /// events; nothing changes when `render` fails.
    pub fn merge_events(
        &mut self,
        ids: &[ClipId],
        mut render: impl FnMut(&[Clip], f64, f64) -> Result<PathBuf, String>,
    ) -> Result<Vec<ClipId>, String> {
        let mut merges: Vec<(TrackId, Vec<ClipId>, Clip)> = Vec::new();
        for track in &self.tracks {
            let mut parts: Vec<Clip> = track
                .clips
                .iter()
                .filter(|c| ids.contains(&c.id))
                .cloned()
                .collect();
            if parts.len() < 2 {
                continue;
            }
            parts.sort_by(|a, b| a.start.total_cmp(&b.start));
            let start = parts[0].start;
            let end = parts.iter().map(Clip::end).fold(start, f64::max);
            let muted = parts.iter().all(|c| c.muted);
            let old: Vec<ClipId> = parts.iter().map(|c| c.id).collect();
            let name = parts[0].name.clone();
            if !muted {
                parts.retain(|c| !c.muted);
            }
            // Event volume, the outer fades and Melodyne carry over when the pieces rejoin
            let mut shape = (0.0, 0.0, 0.0);
            let mut melodyne = None;
            let content = if parts.iter().all(Clip::is_midi) {
                ClipContent::Midi {
                    notes: joined_notes(&parts, start),
                }
            } else {
                let (first, last) = (&parts[0], &parts[parts.len() - 1]);
                match rejoined_audio(&parts, self.bpm)
                    .filter(|_| first.start == start && last.end() == end)
                {
                    Some(content) => {
                        shape = (first.gain_db, first.fade_in, last.fade_out);
                        melodyne = first.melodyne;
                        content
                    }
                    None => ClipContent::Audio {
                        // The new file covers the whole range, muted ends included
                        path: render(&parts, start, end)?,
                        offset_sec: 0.0,
                    },
                }
            };
            let mut merged = Clip::new(0, name, content);
            (merged.gain_db, merged.fade_in, merged.fade_out) = shape;
            merged.melodyne = melodyne;
            (merged.start, merged.length, merged.muted) = (start, end - start, muted);
            if merged.is_midi() {
                merged.controls = parts
                    .iter()
                    .flat_map(|p| p.played_controls().map(|c| Control { beat: c.beat + p.start - start, ..*c }))
                    .collect();
                controls::sort(&mut merged.controls);
            }
            merges.push((track.id, old, merged));
        }
        let mut made = Vec::new();
        for (track, old, mut merged) in merges {
            merged.id = self.alloc_clip_id();
            made.push(merged.id);
            if let Some(t) = self.find_track_mut(track) {
                t.clips.retain(|c| !old.contains(&c.id));
                t.clips.push(merged);
            }
        }
        Ok(made)
    }
}

/// The notes the parts play, counted from `start`.
fn joined_notes(parts: &[Clip], start: f64) -> Vec<MidiNote> {
    let mut all = Vec::new();
    for part in parts {
        all.extend(part.played_notes().iter().map(|&n| MidiNote {
            start: n.start + part.start - start,
            ..n
        }));
    }
    all.sort_by(|a, b| a.start.total_cmp(&b.start).then(a.pitch.cmp(&b.pitch)));
    all
}

/// Neighbouring pieces of one file (after a split) join back without new audio.
fn rejoined_audio(parts: &[Clip], bpm: f32) -> Option<ClipContent> {
    let beat_sec = 60.0 / bpm.max(1.0) as f64;
    let piece = |c: &Clip| match &c.content {
        ClipContent::Audio { path, offset_sec } => Some((path.clone(), *offset_sec)),
        _ => None,
    };
    for pair in parts.windows(2) {
        let (a, b) = (piece(&pair[0])?, piece(&pair[1])?);
        // Anything that shapes one piece alone has to be rendered
        let plain = pair[0].gain_db == pair[1].gain_db
            && pair[0].fade_out == 0.0
            && pair[1].fade_in == 0.0
            && pair[0].fx.is_empty()
            && pair[1].fx.is_empty()
            && pair[0].melodyne == pair[1].melodyne;
        let follows = plain
            && (pair[0].end() - pair[1].start).abs() < 1e-6
            && (a.1 + pair[0].length * beat_sec - b.1).abs() < 1e-4;
        if a.0 != b.0 || !follows {
            return None;
        }
    }
    piece(&parts[0]).map(|(path, offset_sec)| ClipContent::Audio { path, offset_sec })
}

/// Merge Notes: selected notes of the same pitch become one. Returns the new
/// selection.
pub fn merge_notes(notes: &mut Vec<MidiNote>, selected: &[usize]) -> Vec<usize> {
    let mut picked: Vec<usize> = selected.to_vec();
    picked.sort_by(|&a, &b| {
        (notes[a].pitch, notes[a].start)
            .partial_cmp(&(notes[b].pitch, notes[b].start))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut merged: Vec<MidiNote> = Vec::new();
    for &i in &picked {
        let n = notes[i];
        match merged.last_mut() {
            Some(m) if m.pitch == n.pitch => {
                m.length = (n.start + n.length).max(m.start + m.length) - m.start;
            }
            _ => merged.push(n),
        }
    }
    picked.sort_unstable_by(|a, b| b.cmp(a));
    for i in picked {
        notes.remove(i);
    }
    let first = notes.len();
    notes.extend(merged);
    (first..notes.len()).collect()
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
                    quantized_by: 0.0,
                    gain_db: 0.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    fx: Vec::new(),
                    melodyne: None,
                    pattern: None,
                    controls: Vec::new(),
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
    fn merging_parts_keeps_the_notes_where_they_sound() {
        let (mut s, ids) = song();
        for (id, at) in [(ids[0], 0.5), (ids[1], 1.0)] {
            s.find_clip_mut(id).unwrap().content = ClipContent::Midi {
                notes: vec![MidiNote::new(60, at, 4.0, 90), MidiNote::new(61, 3.0, 1.0, 90)],
            };
        }
        // The two parts of the first track merge; the one on the other track stays
        let made = s.merge_events(&ids, |_, _, _| Err("no audio".into())).unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(s.tracks[0].clips.len(), 1);
        assert_eq!(s.tracks[1].clips.len(), 1);
        let (_, merged) = s.find_clip(made[0]).unwrap();
        assert_eq!((merged.start, merged.length), (0.0, 6.0));
        let ClipContent::Midi { notes } = &merged.content else {
            panic!("not a part");
        };
        // Notes outside their part were silent and are dropped; lengths stop at its end
        let got: Vec<_> = notes.iter().map(|n| (n.start, n.length)).collect();
        assert_eq!(got, [(0.5, 1.5), (5.0, 1.0)]);
    }

    #[test]
    fn merging_audio_rejoins_cuts_and_renders_the_rest() {
        let (mut s, _) = song();
        let audio = s.tracks[2].id;
        let add = |s: &mut Session, start: f64, offset_sec: f64| {
            let id = s.alloc_clip_id();
            let content = ClipContent::Audio {
                path: PathBuf::from("a.wav"),
                offset_sec,
            };
            let mut c = Clip::new(id, "a", content);
            (c.start, c.length) = (start, 2.0);
            s.find_track_mut(audio).unwrap().clips.push(c);
            id
        };
        // 120 BPM: two beats are one second
        let cut = [add(&mut s, 0.0, 0.0), add(&mut s, 2.0, 1.0)];
        let made = s.merge_events(&cut, |_, _, _| Err("not needed".into())).unwrap();
        let (_, c) = s.find_clip(made[0]).unwrap();
        assert_eq!(c.length, 4.0);
        assert!(matches!(&c.content, ClipContent::Audio { offset_sec, .. } if *offset_sec == 0.0));

        // Rejoined pieces keep their volume and outer fades; pieces that differ
        // are rendered, which bakes both in
        let cut = [add(&mut s, 20.0, 0.0), add(&mut s, 22.0, 1.0)];
        for &id in &cut {
            s.find_clip_mut(id).unwrap().gain_db = -3.0;
        }
        s.find_clip_mut(cut[0]).unwrap().fade_in = 0.5;
        let joined = s.merge_events(&cut, |_, _, _| Err("not needed".into())).unwrap();
        let c = s.find_clip(joined[0]).unwrap().1;
        assert_eq!((c.gain_db, c.fade_in, c.fade_out), (-3.0, 0.5, 0.0));
        let cut = [add(&mut s, 30.0, 0.0), add(&mut s, 32.0, 1.0)];
        s.find_clip_mut(cut[0]).unwrap().gain_db = -3.0;
        assert!(s.merge_events(&cut, |_, _, _| Err("render".into())).is_err());
        for id in [joined[0], cut[0], cut[1]] {
            s.take_clip(id);
        }

        let apart = [made[0], add(&mut s, 8.0, 0.0)];
        assert!(s.merge_events(&apart, |_, _, _| Err("fail".into())).is_err());
        assert_eq!(s.find_track(audio).unwrap().clips.len(), 2);
        let made = s
            .merge_events(&apart, |parts, start, end| {
                assert_eq!((parts.len(), start, end), (2, 0.0, 10.0));
                Ok(PathBuf::from("new.wav"))
            })
            .unwrap();
        assert_eq!(s.find_clip(made[0]).unwrap().1.length, 10.0);
    }

    #[test]
    fn notes_of_one_pitch_merge() {
        let mut notes = vec![
            MidiNote::new(60, 0.0, 1.0, 90),
            MidiNote::new(62, 0.5, 1.0, 90),
            MidiNote::new(60, 2.0, 1.0, 50),
        ];
        let selected = merge_notes(&mut notes, &[0, 1, 2]);
        let got: Vec<_> = selected
            .iter()
            .map(|&i| (notes[i].pitch, notes[i].start, notes[i].length))
            .collect();
        assert_eq!(got, [(60, 0.0, 3.0), (62, 0.5, 1.0)]);
    }

    #[test]
    fn separating_leaves_no_group_of_one() {
        let (mut s, ids) = song();
        let copies = s.duplicate_events(&ids[..1], true);
        s.separate_shared(&copies);
        assert!(s.find_clip(ids[0]).unwrap().1.shared.is_none());
        assert!(s.find_clip(copies[0]).unwrap().1.shared.is_none());
    }

    #[test]
    fn resharing_the_original_keeps_the_old_copies_independent() {
        let (mut s, ids) = song();
        let a = ids[1];
        let note = MidiNote::new(60, 0.0, 1.0, 90);
        let cc = Control { lane: controls::Lane::Cc(1), beat: 0.5, value: 80 };
        let part = s.find_clip_mut(a).unwrap();
        part.content = ClipContent::Midi { notes: vec![note] };
        part.controls.push(cc);
        let b = s.duplicate_events(&[a], true)[0];
        let c = s.duplicate_events(&[b], true)[0];
        s.separate_shared(&[a]);
        s.shift_events(&[a], 8.0);
        let d = s.duplicate_events(&[a], true)[0];

        let edited = s.find_clip_mut(d).unwrap();
        edited.content = ClipContent::Midi { notes: Vec::new() };
        edited.controls.clear();
        s.sync_shared(d);
        let original = s.find_clip(a).unwrap().1;
        assert!(original.played_notes().is_empty() && original.controls.is_empty());
        for id in [b, c] {
            let old = s.find_clip(id).unwrap().1;
            assert_eq!(old.played_notes().as_ref(), [note]);
            assert_eq!(old.controls, [cc]);
        }
    }

    #[test]
    fn events_move_to_the_next_track_of_their_kind() {
        let (mut s, ids) = song();
        let order: Vec<TrackId> = s.tracks.iter().map(|t| t.id).collect();
        // The audio track below cannot take parts, so nothing moves
        assert!(!s.move_events_vertically(&ids[1..], false, &order));
        assert!(s.move_events_vertically(&ids[2..], true, &order));
        assert_eq!(s.find_clip(ids[2]).unwrap().0.id, order[0]);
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
