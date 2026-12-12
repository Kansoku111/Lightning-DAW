//! Dragging events with the mouse: moving, trimming, and moving what a range holds.

use super::ArrangeState;
use crate::audio::media::AudioPool;
use crate::model::controls::Control;
use crate::model::range::TimeRange;
use crate::model::ripple::Origin;
use crate::model::session::{Clip, ClipContent, ClipId, MidiNote, Session, TrackId};
use crate::ui::UiAction;

/// Dragging the selected events with the mouse.
pub(super) struct ClipDrag {
    /// The event under the mouse
    pub(super) anchor: ClipId,
    pub(super) mode: DragMode,
    pub(super) grab_beat: f64,
    pub(super) items: Vec<DragItem>,
    /// Row the mouse went down on
    pub(super) row: Option<usize>,
    /// Tracks as they were before a dragged range was cut out (for Esc)
    pub(super) uncut: Vec<(TrackId, Vec<Clip>)>,
}

/// A dragged event as it was when the drag started.
pub(super) struct DragItem {
    pub(super) clip: ClipId,
    pub(super) track: TrackId,
    pub(super) start: f64,
    pub(super) len: f64,
    /// Audio: longest length the file allows from the current offset
    pub(super) max_len: f64,
    /// Audio: seconds already trimmed from the file start
    pub(super) offset: f64,
    pub(super) notes: Vec<MidiNote>,
    pub(super) controls: Vec<Control>,
}

impl DragItem {
    pub(super) fn collect(session: &Session, ids: &[ClipId], pool: &AudioPool) -> Vec<DragItem> {
        ids.iter()
            .filter_map(|id| session.find_clip(*id))
            .map(|(t, c)| {
                let (offset, notes, max_len) = match &c.content {
                    ClipContent::Audio { path, offset_sec } => {
                        let max = pool.get(path).map_or(c.length, |d| {
                            (d.duration_sec() - offset_sec).max(0.0) * session.bpm as f64 / 60.0
                        });
                        (*offset_sec, Vec::new(), max)
                    }
                    ClipContent::Midi { notes } => {
                        let offset = c.pattern.map_or(0.0, |p| p.offset);
                        (offset, notes.clone(), f64::MAX)
                    }
                };
                DragItem {
                    clip: c.id,
                    track: t.id,
                    start: c.start,
                    len: c.length,
                    max_len,
                    offset,
                    notes,
                    controls: c.controls.clone(),
                }
            })
            .collect()
    }
}

/// Puts an event on another track.
pub(super) fn move_to_track(session: &mut Session, clip: ClipId, to: TrackId) {
    if session.find_clip(clip).is_none_or(|(t, _)| t.id == to) || session.find_track(to).is_none() {
        return;
    }
    if let Some((_, c)) = session.take_clip(clip) {
        if let Some(t) = session.find_track_mut(to) {
            t.clips.push(c);
        }
    }
}

impl ClipDrag {
    pub(super) fn resize_end(&self, session: &mut Session, delta: f64, min_len: f64) {
        for i in &self.items {
            if let Some(c) = session.find_clip_mut(i.clip) {
                c.length = (i.len + delta).clamp(min_len.min(i.max_len), i.max_len);
            }
        }
    }

    /// Trims the starts; the content stays where it is.
    pub(super) fn resize_start(&self, session: &mut Session, delta: f64, min_len: f64) {
        let beat_sec = 60.0 / session.bpm.max(1.0) as f64;
        for i in &self.items {
            let end = i.start + i.len;
            // Audio cannot start before the beginning of its file
            let earliest = if i.max_len != f64::MAX {
                i.start - i.offset / beat_sec
            } else {
                0.0
            };
            let start = (i.start + delta)
                .max(earliest)
                .max(0.0)
                .min((end - min_len).max(0.0));
            let shift = start - i.start;
            if let Some(c) = session.find_clip_mut(i.clip) {
                c.start = start;
                c.length = end - start;
                match &mut c.content {
                    ClipContent::Audio { offset_sec, .. } => {
                        *offset_sec = (i.offset + shift * beat_sec).max(0.0);
                    }
                    ClipContent::Midi { notes } => {
                        // Notes keep their song position (a pattern: its steps do)
                        match &mut c.pattern {
                            Some(p) => {
                                p.offset = i.offset;
                                p.offset = p.offset_after(shift);
                            }
                            None => {
                                for (n, o) in notes.iter_mut().zip(&i.notes) {
                                    n.start = o.start - shift;
                                }
                                for (k, o) in c.controls.iter_mut().zip(&i.controls) {
                                    k.beat = o.beat - shift;
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Moves in time and, when every event has a track of its kind there, up or down.
    pub(super) fn move_by(
        &self,
        session: &mut Session,
        delta: f64,
        rows: &[usize],
        over_row: Option<usize>,
        actions: &mut Vec<UiAction>,
    ) {
        let first = self.items.iter().map(|i| i.start).fold(f64::MAX, f64::min);
        let delta = delta.max(-first);
        for i in &self.items {
            if let Some(c) = session.find_clip_mut(i.clip) {
                c.start = (i.start + delta).max(0.0);
            }
        }
        let row_of = |id: TrackId| rows.iter().position(|&ti| session.tracks[ti].id == id);
        let (Some(from), Some(to)) = (self.row, over_row) else {
            return;
        };
        let rows_down = to as isize - from as isize;
        let targets: Option<Vec<(ClipId, TrackId)>> = self
            .items
            .iter()
            .map(|i| {
                let row = row_of(i.track)?;
                let &ti = rows.get(row.checked_add_signed(rows_down)?)?;
                let target = &session.tracks[ti];
                (session.find_track(i.track)?.kind == target.kind).then_some((i.clip, target.id))
            })
            .collect();
        let Some(targets) = targets else {
            return;
        };
        for (clip, track) in targets {
            if clip == self.anchor
                && session.find_clip(clip).is_some_and(|(t, _)| t.id != track)
            {
                actions.push(UiAction::SelectTrack(track));
            }
            move_to_track(session, clip, track);
        }
    }

    /// The mouse is let go: Ripple Edit moves the other events, and automation
    /// goes with the events that moved.
    pub(super) fn finish(&self, session: &mut Session) {
        let mut places = session.event_places();
        if self.mode == DragMode::Move {
            for p in &mut places {
                if let Some(i) = self.items.iter().find(|i| i.clip == p.0) {
                    *p = (i.clip, i.track, i.start, i.len);
                }
            }
        }
        if session.ripple_edit {
            self.ripple(session);
        }
        // Trimming a start does not move what the event plays
        if self.mode != DragMode::Start {
            session.follow_events(&places);
        }
    }

    /// Ripple Edit: when the mouse is let go, the other events follow.
    pub(super) fn ripple(&self, session: &mut Session) {
        match self.mode {
            DragMode::Move => {
                let from: Vec<Origin> = self
                    .items
                    .iter()
                    .map(|i| (i.clip, i.track, i.start))
                    .collect();
                session.ripple_drop(&from);
            }
            DragMode::End => {
                let old: Vec<(ClipId, f64)> = self
                    .items
                    .iter()
                    .map(|i| (i.clip, i.start + i.len))
                    .collect();
                session.ripple_trim(&old);
            }
            DragMode::Start => {}
        }
    }

    /// Esc: everything goes back where it was.
    pub(super) fn cancel(self, session: &mut Session) {
        if !self.uncut.is_empty() {
            let moved: Vec<ClipId> = self.items.iter().map(|i| i.clip).collect();
            for t in &mut session.tracks {
                t.clips.retain(|c| !moved.contains(&c.id));
                if let Some((_, clips)) = self.uncut.iter().find(|u| u.0 == t.id) {
                    t.clips = clips.clone();
                }
            }
            return;
        }
        for i in self.items {
            move_to_track(session, i.clip, i.track);
            if let Some(c) = session.find_clip_mut(i.clip) {
                c.start = i.start;
                c.length = i.len;
                if let Some(p) = &mut c.pattern {
                    p.offset = i.offset;
                }
                match &mut c.content {
                    ClipContent::Audio { offset_sec, .. } => *offset_sec = i.offset,
                    ClipContent::Midi { notes } => *notes = i.notes,
                }
                c.controls = i.controls;
            }
        }
    }
}

/// Dragging out a range selection.
pub(super) struct RangeDrag {
    pub(super) beat: f64,
    pub(super) row: usize,
    /// Ranges to keep (Shift adds to them)
    pub(super) base: Vec<TimeRange>,
}

/// Starts moving what is inside the ranges: it is cut out and dragged as events.
pub(super) fn drag_range(
    session: &mut Session,
    st: &mut ArrangeState,
    pool: &AudioPool,
    row: usize,
    track: TrackId,
    grab_beat: f64,
) {
    let uncut: Vec<(TrackId, Vec<Clip>)> = session
        .tracks
        .iter()
        .filter(|t| st.ranges.iter().any(|r| r.track == t.id))
        .map(|t| (t.id, t.clips.clone()))
        .collect();
    let pieces = session.split_ranges(&st.ranges);
    let under = pieces.iter().copied().find(|&id| {
        session
            .find_clip(id)
            .is_some_and(|(t, c)| t.id == track && c.start <= grab_beat && grab_beat < c.end())
    });
    let Some(anchor) = under.or_else(|| pieces.first().copied()) else {
        return;
    };
    st.ranges.clear();
    st.drag = Some(ClipDrag {
        anchor,
        mode: DragMode::Move,
        grab_beat,
        items: DragItem::collect(session, &pieces, pool),
        row: Some(row),
        uncut,
    });
    st.events.set_all(pieces);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DragMode {
    Move,
    /// Left edge: trims the start, the content stays where it is
    Start,
    /// Right edge: length
    End,
}
