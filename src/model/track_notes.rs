//! Domino has no parts: its piano roll is the whole track. The editor shows the
//! notes of all of a track's parts as one list in song positions, and here they
//! go back into parts, growing a part or making one where a note has none.

use crate::model::controls::{self, Control};
use crate::model::session::{Clip, ClipContent, ClipId, MidiNote, Session, TrackId, BEATS_PER_BAR};
use std::collections::HashSet;

/// Where a note is kept: which part, and its place in that part's list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct NoteRef {
    pub part: ClipId,
    pub index: usize,
}

/// A part's time span, song positions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PartSpan {
    pub id: ClipId,
    pub start: f64,
    pub end: f64,
    /// A copy made with Duplicate Shared: its start never moves
    pub shared: bool,
}

impl PartSpan {
    pub fn contains(&self, beat: f64) -> bool {
        beat >= self.start - 1e-9 && beat < self.end - 1e-9
    }
}

/// The parts the piano roll edits: instrument parts that are not patterns.
pub fn editable(c: &Clip) -> bool {
    c.is_midi() && c.pattern.is_none()
}

/// A track's notes as one list.
#[derive(Debug, Clone, Default)]
pub struct TrackNotes {
    /// Song positions, each tagged with the part it came from (`MidiNote::home`)
    pub notes: Vec<MidiNote>,
    pub refs: Vec<NoteRef>,
    pub parts: Vec<PartSpan>,
    /// Controller and bend values that play, song positions, sorted
    pub controls: Vec<Control>,
}

pub fn gather(clips: &[Clip]) -> TrackNotes {
    let mut out = TrackNotes::default();
    for c in clips.iter().filter(|c| editable(c)) {
        out.parts.push(PartSpan {
            id: c.id,
            start: c.start,
            end: c.end(),
            shared: c.shared.is_some(),
        });
        if let ClipContent::Midi { notes } = &c.content {
            out.notes.reserve(notes.len());
            out.refs.reserve(notes.len());
            for (index, n) in notes.iter().enumerate() {
                let at = c.start + n.start;
                out.notes.push(MidiNote {
                    start: at,
                    home: Some((c.id, at)),
                    ..*n
                });
                out.refs.push(NoteRef { part: c.id, index });
            }
        }
        out.controls
            .extend(c.played_controls().map(|k| Control { beat: c.start + k.beat, ..*k }));
    }
    controls::sort(&mut out.controls);
    out
}

fn bar_down(b: f64) -> f64 {
    (b / BEATS_PER_BAR + 1e-9).floor() * BEATS_PER_BAR
}

fn bar_up(b: f64) -> f64 {
    (b / BEATS_PER_BAR - 1e-9).ceil() * BEATS_PER_BAR
}

/// Where a note at `beat` lasting `len` belongs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Home {
    In(ClipId),
    /// The part grows to this span
    Grow { id: ClipId, start: f64, end: f64 },
    /// A new part
    New { start: f64, end: f64 },
}

/// A part that holds `beat`; else the part before it grows to the bar line after
/// the note when the note is in that part's last bar or the bar after, or the
/// part after it grows back to the note's bar the same way (not a shared copy);
/// else a new part of a bar (more for a longer note), between its neighbours.
pub fn home_for(parts: &[PartSpan], beat: f64, len: f64) -> Home {
    if let Some(p) = parts.iter().find(|p| p.contains(beat)) {
        return Home::In(p.id);
    }
    let prev = parts
        .iter()
        .filter(|p| p.end <= beat + 1e-9)
        .max_by(|a, b| a.end.total_cmp(&b.end));
    let next = parts
        .iter()
        .filter(|p| p.start > beat)
        .min_by(|a, b| a.start.total_cmp(&b.start));
    let bar = bar_down(beat);
    let note_end = bar_up(beat + len.max(1e-6)).max(bar + BEATS_PER_BAR);
    let limit = next.map_or(f64::INFINITY, |n| n.start);
    let floor = prev.map_or(0.0, |p| p.end);
    if let Some(p) = prev.filter(|p| bar <= bar_up(p.end)) {
        return Home::Grow {
            id: p.id,
            start: p.start,
            end: note_end.max(bar_up(p.end)).min(limit),
        };
    }
    if let Some(n) = next.filter(|n| !n.shared && bar_up(beat + 1e-6) >= bar_down(n.start)) {
        return Home::Grow {
            id: n.id,
            start: bar.max(floor),
            end: n.end,
        };
    }
    Home::New {
        start: bar.max(floor),
        end: note_end.min(limit),
    }
}

/// Puts the edited notes of `track` back into its parts. A note that was moved or
/// is new and is outside its part finds a home with `home_for`; notes that were
/// not moved stay where they were. Shared copies elsewhere follow the parts that
/// changed. Returns where each note of `notes` went.
pub fn scatter(s: &mut Session, track: TrackId, notes: &[MidiNote], ctls: &[Control]) -> Vec<NoteRef> {
    let Some(t) = s.tracks.iter().position(|t| t.id == track) else {
        return Vec::new();
    };
    let mut parts = gather(&s.tracks[t].clips).parts;
    let mut made: Vec<ClipId> = Vec::new();
    let mut owner = Vec::with_capacity(notes.len());
    for n in notes {
        let kept = n.home.filter(|(id, was)| {
            parts
                .iter()
                .find(|p| p.id == *id)
                .is_some_and(|p| p.contains(n.start) || (n.start - was).abs() < 1e-9)
        });
        let id = match kept {
            Some((id, _)) => id,
            None => match home_for(&parts, n.start, n.length) {
                Home::In(id) => id,
                Home::Grow { id, start, end } => {
                    if let Some(p) = parts.iter_mut().find(|p| p.id == id) {
                        (p.start, p.end) = (start, end);
                    }
                    id
                }
                Home::New { start, end } => {
                    let id = s.alloc_clip_id();
                    parts.push(PartSpan { id, start, end, shared: false });
                    made.push(id);
                    id
                }
            },
        };
        owner.push(id);
    }
    // Controller values go to the part they lie in, or one grown or made for them
    let mut ctl_owner = Vec::with_capacity(ctls.len());
    for k in ctls {
        let id = match parts.iter().find(|p| p.contains(k.beat)) {
            Some(p) => p.id,
            None => match home_for(&parts, k.beat, 0.0) {
                Home::In(id) => id,
                Home::Grow { id, start, end } => {
                    if let Some(p) = parts.iter_mut().find(|p| p.id == id) {
                        (p.start, p.end) = (start, end);
                    }
                    id
                }
                Home::New { start, end } => {
                    let id = s.alloc_clip_id();
                    parts.push(PartSpan { id, start, end, shared: false });
                    made.push(id);
                    id
                }
            },
        };
        ctl_owner.push(id);
    }
    let name = s.tracks[t].name.clone();
    for &id in &made {
        let p = parts.iter().find(|p| p.id == id).copied();
        if let Some(p) = p {
            let mut c = Clip::new(id, name.clone(), ClipContent::Midi { notes: Vec::new() });
            (c.start, c.length) = (p.start, p.end - p.start);
            s.tracks[t].clips.push(c);
        }
    }
    let mut changed: Vec<ClipId> = Vec::new();
    let mut refs = vec![NoteRef { part: 0, index: 0 }; notes.len()];
    for c in s.tracks[t].clips.iter_mut().filter(|c| editable(c)) {
        let Some(p) = parts.iter().find(|p| p.id == c.id).copied() else {
            continue;
        };
        let mut mine = Vec::new();
        for (i, n) in notes.iter().enumerate().filter(|(i, _)| owner[*i] == c.id) {
            refs[i] = NoteRef { part: c.id, index: mine.len() };
            mine.push(MidiNote {
                start: n.start - p.start,
                home: None,
                ..*n
            });
        }
        // Values outside the part (they do not play) stay as they were
        let mut kept: Vec<Control> = c
            .controls
            .iter()
            .filter(|k| k.beat < 0.0 || k.beat >= c.length)
            .map(|k| Control { beat: k.beat + c.start - p.start, ..*k })
            .collect();
        kept.extend(
            ctls.iter()
                .zip(&ctl_owner)
                .filter(|(_, o)| **o == c.id)
                .map(|(k, _)| Control { beat: k.beat - p.start, ..*k }),
        );
        controls::sort(&mut kept);
        (c.start, c.length) = (p.start, p.end - p.start);
        let mut differs = c.controls != kept;
        c.controls = kept;
        if let ClipContent::Midi { notes: old } = &mut c.content {
            if *old != mine {
                *old = mine;
                differs = true;
            }
        }
        if differs {
            changed.push(c.id);
        }
    }
    // One member of a shared group passes its notes on to the others
    let mut groups = HashSet::new();
    for id in changed {
        let group = s.find_clip(id).and_then(|(_, c)| c.shared);
        if group.is_some_and(|g| groups.insert(g)) {
            s.sync_shared(id);
        }
    }
    refs
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::TrackKind;

    fn span(id: ClipId, start: f64, end: f64) -> PartSpan {
        PartSpan { id, start, end, shared: false }
    }

    #[test]
    fn where_a_note_goes() {
        let parts = [span(1, 0.0, 8.0), span(2, 16.0, 24.0)];
        assert_eq!(home_for(&parts, 3.0, 1.0), Home::In(1));
        // Just after the first part: it grows to the bar line after the note
        assert_eq!(home_for(&parts, 9.0, 1.0), Home::Grow { id: 1, start: 0.0, end: 12.0 });
        // Just before the second part: it grows back to the note's bar
        assert_eq!(home_for(&parts, 14.5, 0.5), Home::Grow { id: 2, start: 12.0, end: 24.0 });
        // Far from both: a bar of its own; a long note gets more bars
        assert_eq!(home_for(&parts, 30.0, 1.0), Home::New { start: 28.0, end: 32.0 });
        assert_eq!(home_for(&parts, 30.0, 5.0), Home::New { start: 28.0, end: 36.0 });
        assert_eq!(home_for(&[], 5.0, 0.25), Home::New { start: 4.0, end: 8.0 });
        // A shared copy does not move its start
        let shared = [PartSpan { shared: true, ..span(2, 16.0, 24.0) }];
        assert_eq!(home_for(&shared, 14.0, 1.0), Home::New { start: 12.0, end: 16.0 });
        // A new part stays between its neighbours
        let near = [span(1, 0.0, 6.0), span(2, 13.0, 20.0)];
        assert_eq!(home_for(&near, 6.5, 8.0), Home::Grow { id: 1, start: 0.0, end: 13.0 });
    }

    fn song() -> (Session, TrackId) {
        let mut s = Session::new_song();
        let t = s.create_track("Keys", TrackKind::Instrument);
        let tid = t.id;
        s.tracks.push(t);
        for (start, notes) in [(0.0, vec![MidiNote::new(60, 1.0, 1.0, 100)]), (16.0, vec![])] {
            let id = s.alloc_clip_id();
            let mut c = Clip::new(id, "p", ClipContent::Midi { notes });
            (c.start, c.length) = (start, 8.0);
            s.find_track_mut(tid).unwrap().clips.push(c);
        }
        (s, tid)
    }

    fn notes_of(s: &Session, tid: TrackId) -> Vec<(f64, f64, Vec<f64>)> {
        s.find_track(tid)
            .unwrap()
            .clips
            .iter()
            .map(|c| match &c.content {
                ClipContent::Midi { notes } => {
                    (c.start, c.length, notes.iter().map(|n| n.start).collect())
                }
                _ => unreachable!(),
            })
            .collect()
    }

    #[test]
    fn notes_move_between_parts_grow_them_and_make_them() {
        let (mut s, tid) = song();
        let mut all = gather(&s.find_track(tid).unwrap().clips);
        let ids: Vec<ClipId> = all.parts.iter().map(|p| p.id).collect();
        // Untouched: nothing changes
        let refs = scatter(&mut s, tid, &all.notes, &all.controls);
        assert_eq!(refs, vec![NoteRef { part: ids[0], index: 0 }]);
        assert_eq!(notes_of(&s, tid), vec![(0.0, 8.0, vec![1.0]), (16.0, 8.0, vec![])]);
        // Moved into the second part
        all.notes[0].start = 18.0;
        // A new note just after the first part, one far away
        all.notes.push(MidiNote::new(62, 9.0, 1.0, 100));
        all.notes.push(MidiNote::new(64, 41.0, 1.0, 100));
        let refs = scatter(&mut s, tid, &all.notes, &all.controls);
        assert_eq!(
            notes_of(&s, tid),
            vec![(0.0, 12.0, vec![9.0]), (16.0, 8.0, vec![2.0]), (40.0, 4.0, vec![1.0])]
        );
        assert_eq!(refs[0], NoteRef { part: ids[1], index: 0 });
        assert_eq!(refs[1], NoteRef { part: ids[0], index: 0 });
        assert!(!ids.contains(&refs[2].part));
    }

    #[test]
    fn notes_left_outside_stay() {
        // A note past the end of its part from an old song is not moved by edits elsewhere
        let (mut s, tid) = song();
        if let ClipContent::Midi { notes } = &mut s.find_track_mut(tid).unwrap().clips[0].content {
            notes.push(MidiNote::new(70, 10.0, 1.0, 100));
        }
        let mut all = gather(&s.find_track(tid).unwrap().clips);
        all.notes[0].pitch = 61;
        scatter(&mut s, tid, &all.notes, &all.controls);
        assert_eq!(notes_of(&s, tid)[0], (0.0, 8.0, vec![1.0, 10.0]));
    }

    #[test]
    fn growing_back_keeps_the_notes_in_place() {
        let (mut s, tid) = song();
        let mut all = gather(&s.find_track(tid).unwrap().clips);
        all.notes.push(MidiNote::new(62, 14.0, 1.0, 100));
        scatter(&mut s, tid, &all.notes, &all.controls);
        let after = notes_of(&s, tid);
        assert_eq!(after[1], (12.0, 12.0, vec![2.0]));
        // The tags are never saved
        assert!(serde_json::to_string(&s).unwrap().find("home").is_none());
    }

    #[test]
    fn controls_go_to_their_parts() {
        use crate::model::controls::Lane;
        let (mut s, tid) = song();
        let k = |beat: f64, value: i32| Control { lane: Lane::Cc(1), beat, value };
        // Second part (16..24) holds a value that plays and one past its end
        s.find_track_mut(tid).unwrap().clips[1].controls = vec![k(1.0, 10), k(30.0, 99)];
        let mut all = gather(&s.find_track(tid).unwrap().clips);
        assert_eq!(all.controls, vec![k(17.0, 10)]);
        // Drawn: one in the first part, one far away, the old one moved
        all.controls = vec![k(2.0, 20), k(17.5, 10), k(41.0, 30)];
        scatter(&mut s, tid, &all.notes, &all.controls);
        let t = s.find_track(tid).unwrap();
        assert_eq!(t.clips[0].controls, vec![k(2.0, 20)]);
        assert_eq!(t.clips[1].controls, vec![k(1.5, 10), k(30.0, 99)]);
        assert_eq!((t.clips[2].start, t.clips[2].controls.clone()), (40.0, vec![k(1.0, 30)]));
    }
}
