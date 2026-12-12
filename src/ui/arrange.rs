use crate::model::controls::Control;
use crate::model::mixer::GroupBadge;
use crate::audio::media::AudioPool;
use crate::model::plugin::PluginDescriptor;
use crate::model::session::{
    Clip, ClipContent, ClipId, InsertId, MidiNote, Session, TrackId, TrackKind, BEATS_PER_BAR,
};
use std::path::PathBuf;
use std::collections::HashSet;
use std::time::Instant;
use crate::model::range::TimeRange;
use crate::model::ripple::Origin;
use crate::model::takes::{pieces, same_material};
use crate::theme::{
    s1_frame,
    flat_widgets, mix_color, s1_icon_button, s1_toggle_button, text_on, S1Colors, S1Icon,
    CARD_GAP, CARD_R,
};
use crate::ui::automation_lane::{draw_choosers, draw_lanes, LaneState, LaneView};
use crate::ui::command::{self, Cmd};
use crate::ui::selection::Selection;
use crate::ui::zoom::{height_wheel, Zoom, ZoomHistory, Zoomable};
use crate::ui::{add_track_menu, group_menu, track_color_swatches, EditArea, EditCmd, Tool, UiAction};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Layout, Painter, Pos2, Rect,
    RichText, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};

pub const TRACK_HEAD_W: f32 = 200.0;
const RULER_H: f32 = 26.0;
const LOOP_BAND_H: f32 = 9.0;
/// Track height: the default and the limits of the vertical zoom
const DEFAULT_ROW_H: f32 = 48.0;
const ROW_H_RANGE: (f32, f32) = (24.0, 240.0);
/// Lower tracks show Mute / Solo beside the name instead of a second line
const TWO_LINE_H: f32 = 44.0;
const PPB_RANGE: (f32, f32) = (1.5, 400.0);
/// Marker lane under the ruler, shown while the song has markers
const MARKER_H: f32 = 15.0;
const LYRIC_H: f32 = 18.0;
const SCROLLBAR_H: f32 = 10.0;
const CLIP_HEAD_H: f32 = 13.0;
const EDGE_GRAB: f32 = 6.0;

pub struct ArrangeState {
    pub px_per_beat: f32,
    pub scroll_beats: f64,
    pub scroll_y: f32,
    /// Height of a track
    pub row_h: f32,
    zooms: ZoomHistory,
    /// Scroll this track into view on the next frame
    pub reveal_track: Option<TrackId>,
    pub events: Selection<ClipId>,
    /// Range selection; empty while events are selected
    pub ranges: Vec<TimeRange>,
    range_drag: Option<RangeDrag>,
    /// Events the eraser has touched, removed when the button is let go
    erasing: Vec<ClipId>,
    /// The pen is drawing a MIDI clip: track, where it began, where the pointer is
    pen_clip: Option<(TrackId, f64, f64)>,
    rubber: Option<Rubber>,
    /// Last pointer press landed in the arrangement (keyboard shortcuts go here)
    pub focused: bool,
    /// Snap to the grid (N); Shift while dragging still moves freely
    pub snap: bool,
    /// Keep the playhead in view while playing (Autoscroll, F)
    pub follow: bool,
    /// Marker picked with the mouse (Del removes it)
    pub selected_marker: Option<u32>,
    marker_drag: Option<MarkerRef>,
    /// Align Lyrics and Delete act on this one
    pub selected_lyric: Option<u32>,
    renaming: Option<TrackId>,
    drag: Option<ClipDrag>,
    loop_drag: Option<LoopDrag>,
    scrubbing: bool,
    geom: Option<Geometry>,
    /// Tracks that show their layers
    open_layers: HashSet<TrackId>,
    /// The stretch selected on a layer (Copy Ranges to Track takes it)
    pub layer_range: Option<LayerRange>,
    /// Being dragged out: (track, layer, where it started)
    layer_drag: Option<(TrackId, u32, f64)>,
    /// Automation over the lanes
    pub lane: LaneState,
    bend_drag: Option<BendDrag>,
    /// File and marker the bend menu was opened on
    bend_menu: Option<(PathBuf, Option<usize>)>,
}

#[derive(Debug, Clone, Copy)]
pub struct LayerRange {
    pub track: TrackId,
    pub layer: u32,
    pub start: f64,
    pub end: f64,
}

/// Height of one layer under a track.
fn layer_height(row_h: f32) -> f32 {
    (row_h * 0.6).clamp(22.0, 90.0)
}

/// Dragging the selected events with the mouse.
struct ClipDrag {
    /// The event under the mouse
    anchor: ClipId,
    mode: DragMode,
    grab_beat: f64,
    items: Vec<DragItem>,
    /// Row the mouse went down on
    row: Option<usize>,
    /// Tracks as they were before a dragged range was cut out (for Esc)
    uncut: Vec<(TrackId, Vec<Clip>)>,
}

/// A bend marker being dragged, and where it goes when let go.
struct BendDrag {
    clip: ClipId,
    path: PathBuf,
    index: usize,
    time: f64,
    /// Alt: only the marker moves, the audio stays
    relocate: bool,
}

/// Song position of a bend marker as `c` plays it, if that is inside the event.
fn bend_beat(c: &Clip, offset_sec: f64, time: f64, bpm: f32) -> Option<f64> {
    let beat = c.start + (time - offset_sec) * bpm as f64 / 60.0;
    (beat >= c.start && beat <= c.end()).then_some(beat)
}

/// A dragged event as it was when the drag started.
struct DragItem {
    clip: ClipId,
    track: TrackId,
    start: f64,
    len: f64,
    /// Audio: longest length the file allows from the current offset
    max_len: f64,
    /// Audio: seconds already trimmed from the file start
    offset: f64,
    notes: Vec<MidiNote>,
    controls: Vec<Control>,
}

impl DragItem {
    fn collect(session: &Session, ids: &[ClipId], pool: &AudioPool) -> Vec<DragItem> {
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
fn move_to_track(session: &mut Session, clip: ClipId, to: TrackId) {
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
    fn resize_end(&self, session: &mut Session, delta: f64, min_len: f64) {
        for i in &self.items {
            if let Some(c) = session.find_clip_mut(i.clip) {
                c.length = (i.len + delta).clamp(min_len.min(i.max_len), i.max_len);
            }
        }
    }

    /// Trims the starts; the content stays where it is.
    fn resize_start(&self, session: &mut Session, delta: f64, min_len: f64) {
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
    fn move_by(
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
    fn finish(&self, session: &mut Session) {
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
    fn ripple(&self, session: &mut Session) {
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
    fn cancel(self, session: &mut Session) {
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
struct RangeDrag {
    beat: f64,
    row: usize,
    /// Ranges to keep (Shift adds to them)
    base: Vec<TimeRange>,
}

/// Starts moving what is inside the ranges: it is cut out and dragged as events.
fn drag_range(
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

/// Studio One: events of grouped tracks over the same time are selected along
/// (Alt picks one alone).
fn select_group(session: &Session, events: &mut Selection<ClipId>, alone: bool) {
    if !alone && !events.is_empty() {
        events.set_all(session.with_group_events(events.items()));
    }
}

fn in_range(ranges: &[TimeRange], track: TrackId, beat: f64) -> bool {
    ranges
        .iter()
        .any(|r| r.track == track && r.start <= beat && beat < r.end)
}

/// Selecting by dragging over empty lane space.
struct Rubber {
    beat: f64,
    /// Screen y plus the vertical scroll
    y: f32,
    /// What was selected before (Ctrl / Shift add to it)
    base: Vec<ClipId>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DragMode {
    Move,
    /// Left edge: trims the start, the content stays where it is
    Start,
    /// Right edge: length
    End,
}

/// A flag in the marker lane or the ruler.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkerRef {
    Marker(u32),
    SongStart,
    SongEnd,
    PlayStart,
}

#[derive(Clone, Copy)]
enum LoopDrag {
    Start,
    End,
    New(f64),
}

struct Geometry {
    /// Top of the ruler
    top: f32,
    lanes: Rect,
    heads_left: f32,
    rows: Vec<(TrackId, TrackKind, f32, f32)>,
    /// Layers shown under each of those rows
    layers: Vec<usize>,
    scroll_beats: f64,
    px_per_beat: f32,
}

pub enum DropTarget {
    Track(TrackId, TrackKind, f64),
    NewTrack(f64),
    Outside,
}

impl Default for ArrangeState {
    fn default() -> Self {
        Self {
            px_per_beat: 22.0,
            scroll_beats: 0.0,
            scroll_y: 0.0,
            row_h: DEFAULT_ROW_H,
            zooms: ZoomHistory::default(),
            reveal_track: None,
            events: Selection::default(),
            ranges: Vec::new(),
            range_drag: None,
            erasing: Vec::new(),
            pen_clip: None,
            rubber: None,
            focused: false,
            snap: true,
            follow: true,
            selected_marker: None,
            marker_drag: None,
            selected_lyric: None,
            renaming: None,
            drag: None,
            loop_drag: None,
            scrubbing: false,
            geom: None,
            open_layers: HashSet::new(),
            layer_range: None,
            layer_drag: None,
            lane: LaneState::default(),
            bend_drag: None,
            bend_menu: None,
        }
    }
}

impl Zoomable for ArrangeState {
    fn zoom(&self) -> Zoom {
        Zoom {
            px_per_beat: self.px_per_beat,
            scroll_beats: self.scroll_beats,
            row_h: self.row_h,
            scroll_y: self.scroll_y,
        }
    }

    fn set_zoom(&mut self, z: Zoom) {
        self.px_per_beat = z.px_per_beat;
        self.scroll_beats = z.scroll_beats;
        self.row_h = z.row_h;
        self.scroll_y = z.scroll_y;
    }

    fn zooms(&mut self) -> &mut ZoomHistory {
        &mut self.zooms
    }
}

impl ArrangeState {
    /// Grid events snap to: a beat, or a bar when zoomed far out.
    pub fn snap_unit(&self) -> f64 {
        if self.px_per_beat >= 9.0 {
            1.0
        } else {
            BEATS_PER_BAR
        }
    }

    /// Beats shown from left to right.
    pub fn view_beats(&self) -> f64 {
        self.geom
            .as_ref()
            .map_or(0.0, |g| (g.lanes.width() / self.px_per_beat) as f64)
    }

    /// Scrolls so `beat` can be seen.
    pub fn reveal(&mut self, beat: f64) {
        let view = self.view_beats();
        if beat < self.scroll_beats || beat > self.scroll_beats + view * 0.95 {
            self.scroll_beats = (beat - view * 0.05).max(0.0);
        }
    }

    /// The song position under `pos` (snapped like events), if it is over the timeline.
    pub fn beat_at_pointer(&self, pos: Pos2) -> Option<f64> {
        let g = self.geom.as_ref()?;
        let timeline = Rect::from_min_max(Pos2::new(g.lanes.left(), g.top), g.lanes.max);
        if !timeline.contains(pos) {
            return None;
        }
        let beat = self.scroll_beats + ((pos.x - g.lanes.left()) / self.px_per_beat) as f64;
        let unit = self.snap_unit();
        let beat = if self.snap {
            (beat / unit).round() * unit
        } else {
            beat
        };
        Some(beat.max(0.0))
    }

    /// Esc: undoes a running drag. Returns false when there was none.
    pub fn cancel_drag(&mut self, session: &mut Session) -> bool {
        self.erasing.clear();
        if self.pen_clip.take().is_some() {
            return true;
        }
        if self.layer_drag.take().is_some() {
            self.layer_range = None;
            return true;
        }
        if let Some(range) = self.range_drag.take() {
            self.ranges = range.base;
            return true;
        }
        if let Some(rubber) = self.rubber.take() {
            self.events.set_all(rubber.base);
            return true;
        }
        match self.drag.take() {
            Some(drag) => {
                drag.cancel(session);
                true
            }
            None => false,
        }
    }

    /// Zooms in time and track height by the factors, as one step of the history.
    pub fn scale(&mut self, time: f32, height: f32) {
        self.zooms.record(self.zoom());
        self.px_per_beat = (self.px_per_beat * time).clamp(PPB_RANGE.0, PPB_RANGE.1);
        let old = self.row_h;
        self.row_h = (old * height).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
        self.scroll_y *= self.row_h / old;
    }

    /// Zoom so the song (`end` beats) fills the view (Studio One "Zoom Full").
    pub fn zoom_full(&mut self, end: f64) {
        if let Some(g) = &self.geom {
            let ppb = g.lanes.width() / end.max(BEATS_PER_BAR) as f32;
            self.zooms.record(self.zoom());
            self.px_per_beat = ppb.clamp(PPB_RANGE.0, PPB_RANGE.1);
            self.scroll_beats = 0.0;
        }
    }

    /// The zoom that shows `start..end` and, with `tracks`, makes exactly those
    /// tracks (first to last) fill the height.
    pub fn fit_target(&self, start: f64, end: f64, tracks: Option<&[TrackId]>) -> Option<Zoom> {
        let g = self.geom.as_ref()?;
        let span = (end - start).max(0.25);
        let margin = span * 0.02;
        let mut z = self.zoom();
        z.px_per_beat =
            (g.lanes.width() / (span + margin * 2.0) as f32).clamp(PPB_RANGE.0, PPB_RANGE.1);
        z.scroll_beats = (start - margin).max(0.0);
        let wanted: Vec<usize> = (0..g.rows.len())
            .filter(|&i| tracks.is_some_and(|t| t.contains(&g.rows[i].0)))
            .collect();
        if let (Some(&first), Some(&last)) = (wanted.first(), wanted.last()) {
            z.row_h = (g.lanes.height() / (last - first + 1) as f32)
                .clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
            let layers: usize = g.layers[..first].iter().sum();
            z.scroll_y = first as f32 * z.row_h + layers as f32 * layer_height(z.row_h);
        }
        Some(z)
    }

    /// Where a file dropped at \`pos\` should go (beats snapped to the beat).
    pub fn drop_target(&self, pos: Pos2) -> DropTarget {
        let Some(g) = &self.geom else {
            return DropTarget::Outside;
        };
        if pos.x < g.heads_left || pos.x > g.lanes.right() || pos.y > g.lanes.bottom() {
            return DropTarget::Outside;
        }
        let beat = if pos.x >= g.lanes.left() {
            (g.scroll_beats + ((pos.x - g.lanes.left()) / g.px_per_beat) as f64)
                .floor()
                .max(0.0)
        } else {
            0.0
        };
        if pos.y < g.lanes.top() {
            return DropTarget::Outside;
        }
        for &(id, kind, y0, y1) in &g.rows {
            if pos.y >= y0 && pos.y < y1 {
                return DropTarget::Track(id, kind, beat);
            }
        }
        DropTarget::NewTrack(beat)
    }
}

pub struct ArrangeCtx<'a> {
    pub tool: Tool,
    pub pool: &'a AudioPool,
    pub playhead: f64,
    pub playing: bool,
    pub tracks: &'a Selection<TrackId>,
    pub dragging_plugin: &'a mut Option<PluginDescriptor>,
    pub file_hover: bool,
    pub allow_drop: bool,
    /// Song position where the current recording started
    pub recording_from: Option<f64>,
    pub open_editor_ids: &'a HashSet<InsertId>,
    /// Automatable parameters of a loaded plugin
    pub parameters: &'a dyn Fn(InsertId) -> Vec<(u32, String)>,
}

fn track_color(rgb: [u8; 3]) -> Color32 {
    crate::theme::tame(Color32::from_rgb(rgb[0], rgb[1], rgb[2]))
}

pub fn draw_arrange(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    cx: ArrangeCtx<'_>,
    actions: &mut Vec<UiAction>,
) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());

    let (pressed, press_pos, modifiers) = ui.input(|i| {
        (
            i.pointer.any_pressed(),
            i.pointer.interact_pos(),
            i.modifiers,
        )
    });
    if pressed {
        st.focused = press_pos.map(|p| full.contains(p)).unwrap_or(false);
        if st.focused {
            st.selected_marker = None;
            st.lane.selected = None;
        }
    }

    let marker_h = if session.markers.is_empty()
        && session.song_start.is_none()
        && session.song_end.is_none()
    {
        0.0
    } else {
        MARKER_H
    };
    let lyric_h = if session.show_lyrics { LYRIC_H } else { 0.0 };
    let top_h = RULER_H + marker_h + lyric_h;
    let heads = Rect::from_min_max(
        Pos2::new(full.left(), full.top() + top_h),
        Pos2::new(full.left() + TRACK_HEAD_W, full.bottom()),
    );
    // A lyric stays selected while the cursor is moved on the ruler
    if pressed && press_pos.is_some_and(|p| full.contains(p) && p.y >= heads.top()) {
        st.selected_lyric = None;
    }
    let ruler = Rect::from_min_max(
        Pos2::new(heads.right() + CARD_GAP, full.top()),
        Pos2::new(full.right(), full.top() + RULER_H),
    );
    let lanes = Rect::from_min_max(
        Pos2::new(ruler.left(), full.top() + top_h),
        Pos2::new(full.right(), full.bottom() - SCROLLBAR_H),
    );
    let corner = Rect::from_min_max(full.min, Pos2::new(heads.right(), heads.top()));
    let sbar = Rect::from_min_max(Pos2::new(lanes.left(), lanes.bottom()), full.right_bottom());

    let rows: Vec<usize> = session
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.has_timeline() && !session.is_hidden(t.id))
        .map(|(i, _)| i)
        .collect();

    // Wheel: scroll vertically, Shift = horizontal, Ctrl = zoom around the pointer,
    // Ctrl+Shift = track height
    if let Some(hover) = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| full.contains(*p))
    {
        let (delta, zoom, height) =
            ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), height_wheel(i)));
        if height != 1.0 {
            st.zooms.record_gesture(st.zoom(), Instant::now());
            let old = st.row_h;
            st.row_h = (old * height).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
            let at = (hover.y - lanes.top()).max(0.0);
            st.scroll_y = (st.scroll_y + at) * st.row_h / old - at;
        } else if zoom != 1.0 {
            st.zooms.record_gesture(st.zoom(), Instant::now());
            let anchor = st.scroll_beats + ((hover.x - lanes.left()) / st.px_per_beat) as f64;
            st.px_per_beat = (st.px_per_beat * zoom).clamp(PPB_RANGE.0, PPB_RANGE.1);
            st.scroll_beats = anchor - ((hover.x - lanes.left()) / st.px_per_beat) as f64;
        } else {
            st.scroll_y -= delta.y;
            st.scroll_beats -= (delta.x / st.px_per_beat) as f64;
        }
    }
    let row_h = st.row_h;
    let layer_h = layer_height(row_h);
    // Layers shown under each row, and where each row starts (the last entry: the end)
    let shown: Vec<usize> = rows
        .iter()
        .map(|&ti| {
            let t = &session.tracks[ti];
            if st.open_layers.contains(&t.id) {
                t.layers.len()
            } else {
                0
            }
        })
        .collect();
    let mut offs = vec![0.0_f32];
    for &n in &shown {
        offs.push(offs[offs.len() - 1] + row_h + n as f32 * layer_h);
    }
    let content_h = offs[rows.len()];
    if let Some(id) = st.reveal_track.take() {
        if let Some(ri) = rows.iter().position(|&ti| session.tracks[ti].id == id) {
            let top = offs[ri];
            let lowest = top + row_h - lanes.height();
            st.scroll_y = st.scroll_y.max(lowest).min(top);
        }
    }
    let max_scroll_y = (content_h + row_h - lanes.height()).max(0.0);
    st.scroll_y = st.scroll_y.clamp(0.0, max_scroll_y);

    let ppb = st.px_per_beat;
    let view_beats = (lanes.width() / ppb) as f64;
    let total_beats =
        (session.content_end().max(cx.playhead) + 8.0 * BEATS_PER_BAR).max(64.0 * BEATS_PER_BAR);

    // Keep the playhead in view while playing (page-wise like Studio One)
    let out_of_view = cx.playhead > st.scroll_beats + view_beats * 0.95 || cx.playhead < st.scroll_beats;
    if cx.playing && st.follow && st.drag.is_none() && !st.scrubbing && out_of_view {
        st.scroll_beats = (cx.playhead - view_beats * 0.05).max(0.0);
    }
    st.scroll_beats = st
        .scroll_beats
        .clamp(0.0, (total_beats - view_beats * 0.5).max(0.0));

    let scroll = st.scroll_beats;
    let x_of = |b: f64| lanes.left() + ((b - scroll) as f32) * ppb;
    let beat_at = |x: f32| scroll + ((x - lanes.left()) / ppb) as f64;
    let snap_unit = st.snap_unit();
    let free = modifiers.shift || !st.snap;
    let snap = |b: f64| {
        if free {
            b
        } else {
            (b / snap_unit).round() * snap_unit
        }
    };
    let scroll_y = st.scroll_y;
    let row_top = |ri: usize| lanes.top() - scroll_y + offs[ri];
    // The track a height belongs to, its layers included
    let row_at = |y: f32| -> Option<usize> {
        if y < lanes.top() {
            return None;
        }
        let at = y - lanes.top() + scroll_y;
        offs.windows(2).position(|w| at >= w[0] && at < w[1])
    };

    // Deleted events leave the selection
    let alive: HashSet<ClipId> = session
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id))
        .collect();
    st.events.retain(|id| alive.contains(id));
    st.erasing.retain(|id| alive.contains(id));
    // Selecting events drops the range; so does hiding or removing its track
    if !st.events.is_empty() && st.range_drag.is_none() {
        st.ranges.clear();
    }
    // One selection at a time; a closed or removed layer loses its range
    if !st.events.is_empty() || !st.ranges.is_empty() {
        st.layer_range = None;
    }
    st.layer_range = st.layer_range.filter(|r| {
        st.open_layers.contains(&r.track)
            && session
                .find_track(r.track)
                .is_some_and(|t| t.layers.iter().any(|l| l.id == r.layer))
    });
    st.ranges
        .retain(|r| rows.iter().any(|&ti| session.tracks[ti].id == r.track));
    let adding = modifiers.command || modifiers.shift;
    // Alt gives the arrow for a moment (the bend tool uses it itself)
    let tool = if modifiers.alt && cx.tool != Tool::Bend {
        Tool::Arrow
    } else {
        cx.tool
    };
    let arrow = tool == Tool::Arrow;
    // Ranges and splits snap with Shift too (it adds ranges)
    let on_grid = {
        let snapping = st.snap;
        move |b: f64| {
            if snapping {
                (b / snap_unit).round() * snap_unit
            } else {
                b
            }
        }
    };
    let new_range = move |st: &mut ArrangeState, origin: Pos2, keep: bool| {
        let Some(row) = row_at(origin.y) else {
            return;
        };
        let base = if keep { st.ranges.clone() } else { Vec::new() };
        st.events.clear();
        st.ranges = base.clone();
        st.range_drag = Some(RangeDrag {
            beat: on_grid(beat_at(origin.x)).max(0.0),
            row,
            base,
        });
    };

    // ---------- Interaction: lanes (empty space) ----------
    let press_origin = ui.input(|i| i.pointer.press_origin());
    let start_rubber = |st: &mut ArrangeState| {
        let base = if adding {
            st.events.items().to_vec()
        } else {
            Vec::new()
        };
        st.events.set_all(base.clone());
        // Kept in song coordinates so scrolling does not move the corner
        let origin = press_origin.unwrap_or_default();
        st.rubber = Some(Rubber {
            beat: beat_at(origin.x),
            y: origin.y + scroll_y,
            base,
        });
    };
    for (ri, &ti) in rows.iter().enumerate().filter(|_| arrow) {
        let t = &session.tracks[ti];
        let r = Rect::from_min_size(
            Pos2::new(lanes.left(), row_top(ri)),
            Vec2::new(lanes.width(), row_h),
        )
        .intersect(lanes);
        if r.height() <= 0.0 {
            continue;
        }
        let resp = ui.interact(r, Id::new(("arr_lane", t.id)), Sense::click_and_drag());
        let at = resp
            .interact_pointer_pos()
            .map(|p| beat_at(p.x))
            .unwrap_or(0.0);
        if resp.clicked() {
            actions.push(UiAction::ClickTrack(t.id));
            if !adding {
                st.events.clear();
                st.ranges.clear();
            }
        }
        let tid = t.id;
        if resp.drag_started_by(egui::PointerButton::Primary) {
            let origin = press_origin.unwrap_or(r.center());
            actions.push(UiAction::SelectTrack(tid));
            if modifiers.command {
                new_range(st, origin, modifiers.shift);
            } else if in_range(&st.ranges, tid, beat_at(origin.x)) {
                drag_range(session, st, cx.pool, ri, tid, beat_at(origin.x));
                break;
            } else {
                start_rubber(st);
            }
        }
        let t = &session.tracks[ti];
        if resp.double_clicked() {
            if modifiers.shift {
                // Studio One: Shift + double-click selects the whole track
                st.events.set_all(t.clips.iter().map(|c| c.id).collect());
                select_group(session, &mut st.events, modifiers.alt);
            } else if t.kind == TrackKind::Instrument {
                actions.push(UiAction::CreateMidiClip {
                    track_id: t.id,
                    beat: (at / BEATS_PER_BAR).floor() * BEATS_PER_BAR,
                });
            }
        }
        let (tid, kind) = (t.id, t.kind);
        resp.context_menu(|ui| {
            if kind == TrackKind::Instrument {
                let beat = (at / BEATS_PER_BAR).floor() * BEATS_PER_BAR;
                if ui.button("インストゥルメントパートを作成").clicked() {
                    actions.push(UiAction::CreateMidiClip {
                        track_id: tid,
                        beat,
                    });
                    ui.close_menu();
                }
                let pattern = command::label("パターンを作成", Cmd::InsertPattern);
                if ui.button(pattern).clicked() {
                    actions.push(UiAction::CreatePattern {
                        track_id: tid,
                        beat,
                    });
                    ui.close_menu();
                }
            }
            if kind == TrackKind::Audio && ui.button("オーディオファイルを読み込み…").clicked()
            {
                actions.push(UiAction::SelectTrack(tid));
                actions.push(UiAction::ImportAudioDialog);
                ui.close_menu();
            }
        });
    }
    let below = Rect::from_min_max(
        Pos2::new(full.left(), (row_top(rows.len())).max(lanes.top())),
        lanes.right_bottom(),
    );
    if arrow && below.height() > 1.0 {
        let resp = ui.interact(below, Id::new("arr_below"), Sense::click_and_drag());
        if resp.clicked() {
            st.events.clear();
            st.ranges.clear();
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            start_rubber(st);
        }
        resp.context_menu(|ui| {
            add_track_menu(ui, actions);
            ui.separator();
            if ui.button("オーディオファイルを読み込み…").clicked() {
                actions.push(UiAction::ImportAudioDialog);
                ui.close_menu();
            }
        });
    }

    // ---------- Interaction: clips ----------
    let mut cursor = None;
    // A drag that starts on a range moves the range (set up after the loop)
    let mut grabbed_range = None;
    for (ri, &ti) in rows.iter().enumerate().filter(|_| arrow) {
        let t = &session.tracks[ti];
        let y0 = row_top(ri);
        for c in &t.clips {
            let r = clip_rect(c, y0, row_h, &x_of);
            let vis = r.intersect(lanes);
            let dragging_this = st.drag.as_ref().is_some_and(|d| d.anchor == c.id);
            if (vis.width() <= 0.0 || vis.height() <= 0.0) && !dragging_this {
                continue;
            }
            let resp = ui.interact(vis, Id::new(("clip", c.id)), Sense::click_and_drag());
            if let Some(h) = resp.hover_pos() {
                if h.x > r.right() - EDGE_GRAB || h.x < r.left() + EDGE_GRAB {
                    cursor = Some(CursorIcon::ResizeHorizontal);
                }
            }
            let started = resp.drag_started();
            let origin = press_origin.unwrap_or(r.center());
            if started && modifiers.command {
                new_range(st, origin, modifiers.shift);
            } else if started && in_range(&st.ranges, t.id, beat_at(origin.x)) {
                grabbed_range = Some((ri, t.id, beat_at(origin.x)));
            } else if started {
                if !st.events.contains(&c.id) {
                    if adding {
                        st.events.insert(c.id);
                    } else {
                        st.events.only(c.id);
                    }
                    select_group(session, &mut st.events, modifiers.alt);
                }
                let mode = if origin.x > r.right() - EDGE_GRAB {
                    DragMode::End
                } else if origin.x < r.left() + EDGE_GRAB {
                    DragMode::Start
                } else {
                    DragMode::Move
                };
                st.drag = Some(ClipDrag {
                    anchor: c.id,
                    mode,
                    grab_beat: beat_at(origin.x),
                    items: DragItem::collect(session, st.events.items(), cx.pool),
                    row: Some(ri),
                    uncut: Vec::new(),
                });
                actions.push(UiAction::SelectTrack(t.id));
            }
            if resp.clicked() {
                if modifiers.command && st.events.contains(&c.id) {
                    let gone = if modifiers.alt {
                        vec![c.id]
                    } else {
                        session.with_group_events(&[c.id])
                    };
                    st.events.retain(|id| !gone.contains(id));
                } else {
                    if adding {
                        st.events.insert(c.id);
                    } else {
                        st.events.only(c.id);
                    }
                    select_group(session, &mut st.events, modifiers.alt);
                }
                actions.push(if adding {
                    UiAction::SelectTrack(t.id)
                } else {
                    UiAction::ClickTrack(t.id)
                });
            }
            if resp.secondary_clicked() {
                if !st.events.contains(&c.id) {
                    st.events.only(c.id);
                    select_group(session, &mut st.events, modifiers.alt);
                }
                actions.push(UiAction::SelectTrack(t.id));
            }
            if resp.double_clicked() && c.is_midi() {
                actions.push(UiAction::OpenClipEditor(c.id));
            }
            let (cid, is_midi, muted) = (c.id, c.is_midi(), c.muted);
            let shared = c.shared.is_some();
            let pattern = c.pattern.is_some();
            let melodyne = c.melodyne.is_some();
            let several = st.events.items().len() > 1;
            let can_split = cx.playhead > c.start && cx.playhead < c.end();
            resp.context_menu(|ui| {
                if is_midi && ui.button("エディタで開く").clicked() {
                    actions.push(UiAction::OpenClipEditor(cid));
                    ui.close_menu();
                }
                if pattern && ui.button("パートに変換").clicked() {
                    actions.push(UiAction::PatternToPart(cid));
                    ui.close_menu();
                }
                for (text, cmd, enabled) in [
                    ("切り取り", EditCmd::Cut, true),
                    ("コピー", EditCmd::Copy, true),
                    ("複製", EditCmd::Duplicate, true),
                    ("共有複製", EditCmd::DuplicateShared, is_midi),
                    ("カーソル位置で分割", EditCmd::Split, can_split),
                ] {
                    let button = egui::Button::new(command::label(text, Cmd::Edit(cmd)));
                    if ui.add_enabled(enabled, button).clicked() {
                        actions.push(UiAction::Edit(cmd, Some(EditArea::Arrange)));
                        ui.close_menu();
                    }
                }
                for (text, cmd, shown) in [
                    ("結合", EditCmd::Merge, several),
                    ("共有を解除", EditCmd::SeparateShared, shared),
                ] {
                    if shown && ui.button(command::label(text, Cmd::Edit(cmd))).clicked() {
                        actions.push(UiAction::Edit(cmd, Some(EditArea::Arrange)));
                        ui.close_menu();
                    }
                }
                let mute = if muted { "ミュート解除" } else { "ミュート" };
                if ui
                    .button(command::label(mute, Cmd::ToggleEventMute))
                    .clicked()
                {
                    actions.push(UiAction::Cmd(Cmd::ToggleEventMute));
                    ui.close_menu();
                }
                ui.separator();
                let mut item = |ui: &mut Ui, text: &str, cmd: Cmd| {
                    if ui.button(command::label(text, cmd)).clicked() {
                        actions.push(UiAction::Cmd(cmd));
                        ui.close_menu();
                    }
                };
                item(ui, "バウンス", Cmd::Bounce);
                item(ui, "新しいトラックにバウンス", Cmd::BounceToNewTrack);
                if !is_midi {
                    item(ui, "Melodyne で編集", Cmd::EditMelodyne);
                    if melodyne {
                        item(ui, "Melodyne を削除", Cmd::RemoveMelodyne);
                    }
                    ui.menu_button("オーディオ", |ui| {
                        item(ui, "ノーマライズ", Cmd::Normalize);
                        item(ui, "リバース", Cmd::Reverse);
                        item(ui, "自動フェード", Cmd::Autofades);
                        item(ui, "Event FX", Cmd::EventFx);
                    });
                }
                ui.separator();
                let delete = command::label("削除", Cmd::Edit(EditCmd::Delete));
                if ui.button(delete).clicked() {
                    actions.push(UiAction::Edit(EditCmd::Delete, Some(EditArea::Arrange)));
                    ui.close_menu();
                }
            });
        }
    }
    if let Some((row, track, beat)) = grabbed_range {
        drag_range(session, st, cx.pool, row, track, beat);
        actions.push(UiAction::SelectTrack(track));
    }

    // ---------- Interaction: the other tools ----------
    // Where the split tool would cut: (row, beat)
    let mut split_mark = None;
    if !arrow {
        let resp = ui.interact(lanes, Id::new("arr_tool"), Sense::click_and_drag());
        let spot = |p: Pos2, session: &Session| {
            // Layers have their own handling
            let ri = row_at(p.y).filter(|&ri| p.y < row_top(ri) + row_h)?;
            let t = &session.tracks[rows[ri]];
            let beat = beat_at(p.x);
            let event = t
                .clips
                .iter()
                .rev()
                .find(|c| c.start <= beat && beat < c.end())
                .map(|c| c.id);
            Some((ri, t.id, beat, event))
        };
        let hovered = resp.hover_pos().and_then(|p| spot(p, session));
        let pressed_at = resp.interact_pointer_pos().and_then(|p| spot(p, session));
        match tool {
            Tool::Pen => {
                let instrument = |ri: usize| session.tracks[rows[ri]].kind == TrackKind::Instrument;
                if let Some((ri, _, _, None)) = hovered {
                    if instrument(ri) {
                        cursor = Some(CursorIcon::Crosshair);
                    }
                }
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    if let Some((ri, track, beat, event)) = press_origin.and_then(|p| spot(p, session)) {
                        actions.push(UiAction::SelectTrack(track));
                        match event {
                            Some(id) => st.events.only(id),
                            None if instrument(ri) => {
                                let at = on_grid(beat).max(0.0);
                                st.pen_clip = Some((track, at, at));
                            }
                            None => {}
                        }
                    }
                }
                if let (Some(draw), Some(pos)) = (&mut st.pen_clip, resp.interact_pointer_pos()) {
                    draw.2 = on_grid(beat_at(pos.x)).max(0.0);
                }
                if resp.drag_stopped_by(egui::PointerButton::Primary) {
                    if let Some((track, from, to)) = st.pen_clip.take() {
                        let (start, end) = (from.min(to), from.max(to));
                        let length = (end - start).max(snap_unit.min(1.0));
                        actions.push(UiAction::DrawMidiClip { track_id: track, start, length });
                    }
                } else if resp.clicked() {
                    if let Some((ri, track, beat, event)) = pressed_at {
                        actions.push(UiAction::SelectTrack(track));
                        match event {
                            Some(id) => st.events.only(id),
                            None if instrument(ri) => actions.push(UiAction::CreateMidiClip {
                                track_id: track,
                                beat: (beat / BEATS_PER_BAR).floor() * BEATS_PER_BAR,
                            }),
                            None => {}
                        }
                    }
                }
            }
            Tool::Split => {
                if let Some((ri, _, beat, _)) = hovered {
                    split_mark = Some((ri, on_grid(beat)));
                }
                if resp.clicked() {
                    if let Some((_, track, beat, Some(id))) = pressed_at {
                        let ids = if st.events.contains(&id) {
                            st.events.items().to_vec()
                        } else {
                            session.with_group_events(&[id])
                        };
                        session.split_events_at(&ids, on_grid(beat));
                        actions.push(UiAction::SelectTrack(track));
                    }
                }
            }
            Tool::Eraser => {
                if resp.is_pointer_button_down_on() || resp.clicked() {
                    if let Some((_, _, _, Some(id))) = pressed_at {
                        // The first one touched takes the rest of the selection along
                        if st.erasing.is_empty() && st.events.contains(&id) {
                            st.erasing = st.events.items().to_vec();
                        } else if !st.erasing.contains(&id) {
                            for id in session.with_group_events(&[id]) {
                                if !st.erasing.contains(&id) {
                                    st.erasing.push(id);
                                }
                            }
                        }
                    }
                }
            }
            Tool::Listen => {
                if resp.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
                    if let Some((_, track, beat, _)) = hovered {
                        actions.push(UiAction::Listen(track, beat.max(0.0)));
                    }
                }
            }
            Tool::Bend => {
                // The audio event under a point, and the marker near it
                let near = |pos: Pos2, session: &Session| {
                    let (_, track, _, event) = spot(pos, session)?;
                    let (_, c) = session.find_clip(event?)?;
                    let ClipContent::Audio { path, offset_sec } = &c.content else {
                        return None;
                    };
                    let marker = session.bend_markers(path).iter().position(|m| {
                        bend_beat(c, *offset_sec, m.time, session.bpm)
                            .is_some_and(|b| (x_of(b) - pos.x).abs() <= 4.0)
                    });
                    // Seconds into the file under the pointer
                    let time =
                        offset_sec + (beat_at(pos.x) - c.start) * 60.0 / session.bpm as f64;
                    Some((track, c.id, path.clone(), time, marker))
                };
                if let Some((.., marker)) = resp.hover_pos().and_then(|p| near(p, session)) {
                    cursor = Some(if marker.is_some() {
                        CursorIcon::ResizeHorizontal
                    } else {
                        CursorIcon::Crosshair
                    });
                }
                if resp.drag_started_by(egui::PointerButton::Primary) {
                    let from = press_origin.and_then(|p| near(p, session));
                    if let Some((_, clip, path, _, Some(index))) = from {
                        let time = session.bend_markers(&path)[index].time;
                        st.bend_drag = Some(BendDrag {
                            clip,
                            path,
                            index,
                            time,
                            relocate: modifiers.alt,
                        });
                    }
                }
                if let (Some(drag), Some(pos)) = (&mut st.bend_drag, resp.interact_pointer_pos()) {
                    if let Some((_, c)) = session.find_clip(drag.clip) {
                        if let ClipContent::Audio { offset_sec, .. } = &c.content {
                            drag.time = offset_sec
                                + (snap(beat_at(pos.x)) - c.start) * 60.0 / session.bpm as f64;
                        }
                    }
                }
                let at = resp.interact_pointer_pos().and_then(|p| near(p, session));
                if let Some((track, clip, path, time, marker)) = at {
                    let duration = cx.pool.get(&path).map_or(0.0, |d| d.duration_sec());
                    if resp.double_clicked() {
                        if let Some(i) = marker {
                            session.remove_bend(&path, i);
                        }
                    } else if resp.clicked() {
                        st.events.only(clip);
                        actions.push(UiAction::SelectTrack(track));
                        if marker.is_none() {
                            session.add_bend(&path, time, duration);
                        }
                    }
                    if resp.secondary_clicked() {
                        st.bend_menu = Some((path, marker));
                    }
                }
                let menu = st.bend_menu.clone();
                resp.context_menu(|ui| {
                    let Some((path, marker)) = menu else {
                        return;
                    };
                    let duration = cx.pool.get(&path).map_or(0.0, |d| d.duration_sec());
                    if let Some(i) = marker {
                        if ui.button("元の位置に戻す").clicked() {
                            session.reset_bend(&path, i, duration);
                            ui.close_menu();
                        }
                        if ui.button("削除").clicked() {
                            session.remove_bend(&path, i);
                            ui.close_menu();
                        }
                    }
                    if ui.button("すべてのマーカーを削除").clicked() {
                        session.bends.retain(|b| b.path != path);
                        ui.close_menu();
                    }
                });
            }
            Tool::Arrow => {}
        }
    }
    if let Some(drag) = st.bend_drag.take_if(|_| !ui.input(|i| i.pointer.primary_down())) {
        let duration = cx.pool.get(&drag.path).map_or(0.0, |d| d.duration_sec());
        if drag.relocate {
            session.relocate_bend(&drag.path, drag.index, drag.time, duration);
        } else {
            session.move_bend(&drag.path, drag.index, drag.time, duration);
        }
    }
    if !st.erasing.is_empty() && !ui.input(|i| i.pointer.primary_down()) {
        actions.push(UiAction::DeleteEvents(std::mem::take(&mut st.erasing)));
    }

    // ---------- Interaction: layers ----------
    let mut from_layer = None;
    let mut delete_layer = None;
    for (ri, &ti) in rows.iter().enumerate() {
        let t = &session.tracks[ti];
        let tid = t.id;
        for (k, layer) in t.layers.iter().enumerate().take(shown[ri]) {
            let top = row_top(ri) + row_h + k as f32 * layer_h;
            let r = Rect::from_min_size(
                Pos2::new(lanes.left(), top),
                Vec2::new(lanes.width(), layer_h),
            )
            .intersect(lanes);
            if r.height() <= 0.0 {
                continue;
            }
            let lid = layer.id;
            let resp = ui.interact(r, Id::new(("arr_layer", tid, lid)), Sense::click_and_drag());
            let at = resp.interact_pointer_pos().map_or(0.0, |p| beat_at(p.x));
            let under = layer
                .clips
                .iter()
                .find(|c| c.start <= at && at < c.end())
                .map(|c| (c.start, c.end()));
            if resp.drag_started_by(egui::PointerButton::Primary) {
                let origin = press_origin.unwrap_or(r.center());
                st.events.clear();
                st.ranges.clear();
                st.layer_range = None;
                st.layer_drag = Some((tid, lid, on_grid(beat_at(origin.x)).max(0.0)));
                actions.push(UiAction::SelectTrack(tid));
            }
            if resp.double_clicked() {
                // The take under the pointer goes onto the track
                from_layer = under.map(|(start, end)| (tid, lid, start, end));
            } else if resp.clicked() {
                st.layer_range = None;
                actions.push(UiAction::SelectTrack(tid));
            }
            if resp.secondary_clicked() {
                let inside = st.layer_range.is_some_and(|g| {
                    g.track == tid && g.layer == lid && g.start <= at && at < g.end
                });
                if !inside {
                    st.events.clear();
                    st.ranges.clear();
                    st.layer_range = under.map(|(start, end)| LayerRange {
                        track: tid,
                        layer: lid,
                        start,
                        end,
                    });
                }
            }
            let picked = st.layer_range.filter(|g| g.track == tid && g.layer == lid);
            resp.context_menu(|ui| {
                let copy = egui::Button::new(command::label("トラックにコピー", Cmd::CopyToTrack));
                if ui.add_enabled(picked.is_some(), copy).clicked() {
                    actions.push(UiAction::Cmd(Cmd::CopyToTrack));
                    ui.close_menu();
                }
                if ui.button("レイヤーを削除").clicked() {
                    delete_layer = Some((tid, lid));
                    ui.close_menu();
                }
            });
        }
    }
    if let Some((track, layer, start, end)) = from_layer {
        session.take_from_layer(track, layer, start, end);
    }
    if let Some((track, layer)) = delete_layer {
        session.delete_layer(track, layer);
    }
    if let Some((track, layer, anchor)) = st.layer_drag {
        if !ui.input(|i| i.pointer.primary_down()) {
            st.layer_drag = None;
        } else if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let beat = on_grid(beat_at(p.x)).max(0.0);
            st.layer_range = (beat != anchor).then_some(LayerRange {
                track,
                layer,
                start: anchor.min(beat),
                end: anchor.max(beat),
            });
        }
    }

    if st.drag.as_ref().is_some_and(|d| d.mode != DragMode::Move) {
        cursor = Some(CursorIcon::ResizeHorizontal);
    }
    if let Some(c) = cursor {
        ui.ctx().set_cursor_icon(c);
    }

    // Apply the running drag: move or trim every selected event
    let primary_down = ui.input(|i| i.pointer.primary_down());
    if !primary_down {
        if let Some(d) = st.drag.take() {
            d.finish(session);
        }
    }
    if let Some(d) = &st.drag {
        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let b = beat_at(p.x);
            let min_len = if free {
                1.0 / 16.0
            } else {
                snap_unit.min(1.0)
            };
            if let Some(a) = d.items.iter().find(|i| i.clip == d.anchor) {
                // The grabbed event decides how far; it is the one that snaps
                match d.mode {
                    DragMode::End => {
                        let len = snap(a.start + a.len + (b - d.grab_beat)) - a.start;
                        d.resize_end(session, len - a.len, min_len);
                    }
                    DragMode::Start => {
                        let start = snap(a.start + (b - d.grab_beat));
                        d.resize_start(session, start - a.start, min_len);
                    }
                    DragMode::Move => {
                        let start = snap(a.start + (b - d.grab_beat));
                        d.move_by(session, start - a.start, &rows, row_at(p.y), actions);
                    }
                }
            }
        }
    }

    // Range being dragged out: time by tracks
    if let Some(drag) = &st.range_drag {
        if !primary_down {
            st.range_drag = None;
            st.ranges.retain(|r| r.end > r.start + 1e-9);
        } else if let (Some(p), false) = (ui.input(|i| i.pointer.interact_pos()), rows.is_empty()) {
            let beat = on_grid(beat_at(p.x)).max(0.0);
            let row = row_at(p.y).unwrap_or(if p.y < lanes.top() {
                0
            } else {
                rows.len() - 1
            });
            let (start, end) = (drag.beat.min(beat), drag.beat.max(beat));
            let mut ranges = drag.base.clone();
            let mut tracks = Vec::new();
            for &ti in &rows[drag.row.min(row)..=drag.row.max(row).min(rows.len() - 1)] {
                tracks.push(session.tracks[ti].id);
            }
            if !modifiers.alt {
                for i in 0..tracks.len() {
                    for peer in session.linked_tracks(tracks[i]) {
                        let shown = rows.iter().any(|&ti| session.tracks[ti].id == peer);
                        if shown && !tracks.contains(&peer) {
                            tracks.push(peer);
                        }
                    }
                }
            }
            ranges.extend(tracks.into_iter().map(|track| TimeRange { track, start, end }));
            st.ranges = ranges;
        }
    }

    // Rubber band over the lanes
    if let Some(rubber) = &st.rubber {
        if !primary_down {
            st.rubber = None;
        } else if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            let origin = Pos2::new(x_of(rubber.beat), rubber.y - scroll_y);
            let band = Rect::from_two_pos(origin, p);
            let mut picked = rubber.base.clone();
            for (ri, &ti) in rows.iter().enumerate() {
                for c in &session.tracks[ti].clips {
                    if clip_rect(c, row_top(ri), row_h, &x_of).intersects(band) && !picked.contains(&c.id)
                    {
                        picked.push(c.id);
                    }
                }
            }
            st.events.set_all(picked);
            select_group(session, &mut st.events, modifiers.alt);
        }
    }

    // Plugin dropped from the browser onto the arrangement
    if cx.allow_drop && cx.dragging_plugin.is_some() && ui.input(|i| i.pointer.any_released()) {
        if let Some(p) = ui.input(|i| i.pointer.interact_pos()) {
            if p.y > lanes.top() && full.contains(p) {
                let plugin = cx.dragging_plugin.take().expect("checked");
                match row_at(p.y) {
                    Some(ri) => actions.push(UiAction::InsertPlugin {
                        track_id: session.tracks[rows[ri]].id,
                        plugin,
                    }),
                    None => actions.push(UiAction::InsertPluginOnNewTrack(plugin)),
                }
            }
        }
    }

    // ---------- Ruler: locate / loop range ----------
    let rresp = ui.interact(ruler, Id::new("arr_ruler"), Sense::click_and_drag());
    let pointer = ui.input(|i| i.pointer.interact_pos());
    if rresp.is_pointer_button_down_on() {
        if let Some(p) = pointer {
            let b = snap(beat_at(p.x)).max(0.0);
            if st.loop_drag.is_none() && !st.scrubbing {
                let origin = press_origin.unwrap_or(p);
                if origin.y < ruler.top() + LOOP_BAND_H {
                    let near = |beat: f64| (x_of(beat) - origin.x).abs() < 6.0;
                    st.loop_drag = Some(if near(session.loop_start) {
                        LoopDrag::Start
                    } else if near(session.loop_end) {
                        LoopDrag::End
                    } else {
                        LoopDrag::New(snap(beat_at(origin.x)).max(0.0))
                    });
                } else {
                    st.scrubbing = true;
                }
            }
            match st.loop_drag {
                Some(LoopDrag::Start) => {
                    session.loop_start = b.min(session.loop_end - 1.0).max(0.0);
                }
                Some(LoopDrag::End) => {
                    session.loop_end = b.max(session.loop_start + 1.0);
                }
                Some(LoopDrag::New(anchor)) => {
                    if (b - anchor).abs() >= 1.0 {
                        session.loop_start = anchor.min(b);
                        session.loop_end = anchor.max(b);
                        session.loop_enabled = true;
                    }
                }
                None => {
                    if (b - cx.playhead).abs() > 1e-6 {
                        actions.push(UiAction::Locate(b));
                    }
                }
            }
        }
    } else {
        st.loop_drag = None;
        st.scrubbing = false;
    }
    if rresp.double_clicked() {
        if let Some(p) = pointer {
            if p.y < ruler.top() + LOOP_BAND_H {
                session.loop_enabled = !session.loop_enabled;
            }
        }
    }

    // ---------- Paint ----------
    // Two cards: the track list and the timeline
    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, S1Colors::BG_APP());
    let timeline = Rect::from_min_max(Pos2::new(ruler.left(), full.top()), full.max);
    painter.rect_filled(timeline, crate::theme::rad(CARD_R), S1Colors::BG_DEEP());

    // Lanes background + grid
    let lp = ui.painter_at(lanes);
    for (ri, &ti) in rows.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(lanes.left(), row_top(ri)),
            Vec2::new(lanes.width(), row_h),
        );
        let selected = cx.tracks.contains(&session.tracks[ti].id);
        lp.rect_filled(
            r.shrink2(Vec2::new(0.0, 0.5)),
            CornerRadius::ZERO,
            if selected {
                S1Colors::BG_LANE_SELECTED()
            } else {
                crate::theme::skin(Color32::from_rgb(15, 21, 31), crate::theme::mix_color(S1Colors::BG_DEEP(), S1Colors::BG_PANEL(), 0.4))
            },
        );
    }
    paint_grid(&lp, lanes, scroll, ppb, view_beats);
    if session.loop_enabled {
        let lr = Rect::from_x_y_ranges(
            x_of(session.loop_start)..=x_of(session.loop_end),
            lanes.y_range(),
        );
        lp.rect_filled(
            lr,
            CornerRadius::ZERO,
            crate::theme::alpha(S1Colors::ACCENT(), 6),
        );
    }

    // Clips
    for (ri, &ti) in rows.iter().enumerate() {
        let t = &session.tracks[ti];
        let y0 = row_top(ri);
        if y0 > lanes.bottom() || y0 + row_h < lanes.top() {
            continue;
        }
        let col = track_color(t.color);
        for c in &t.clips {
            let r = clip_rect(c, y0, row_h, &x_of);
            if r.right() < lanes.left() || r.left() > lanes.right() {
                continue;
            }
            paint_clip(
                &lp,
                r,
                lanes,
                c,
                col,
                st.events.contains(&c.id),
                cx.pool,
                session.bpm,
                &x_of,
                &beat_at,
            );
        }
    }

    // Layers: the takes, those now on the track outlined
    for (ri, &ti) in rows.iter().enumerate() {
        let t = &session.tracks[ti];
        let col = mix_color(track_color(t.color), S1Colors::BG_DEEP(), 0.45);
        for (k, layer) in t.layers.iter().enumerate().take(shown[ri]) {
            let top = row_top(ri) + row_h + k as f32 * layer_h;
            if top > lanes.bottom() || top + layer_h < lanes.top() {
                continue;
            }
            let lane = Rect::from_min_size(
                Pos2::new(lanes.left(), top),
                Vec2::new(lanes.width(), layer_h),
            );
            lp.rect_filled(
                lane.shrink2(Vec2::new(0.0, 0.5)),
                CornerRadius::ZERO,
                crate::theme::skin(Color32::from_rgb(12, 17, 26), crate::theme::mix_color(S1Colors::BG_LCD(), S1Colors::BG_DEEP(), 0.5)),
            );
            for c in &layer.clips {
                let r = clip_rect(c, top, layer_h, &x_of);
                if r.right() < lanes.left() || r.left() > lanes.right() {
                    continue;
                }
                paint_clip(&lp, r, lanes, c, col, false, cx.pool, session.bpm, &x_of, &beat_at);
            }
            for c in &t.clips {
                let there = pieces(&layer.clips, session.bpm, c.start, c.end());
                let here = pieces(std::slice::from_ref(c), session.bpm, c.start, c.end());
                if same_material(&there, &here) {
                    lp.rect_stroke(
                        clip_rect(c, top, layer_h, &x_of),
                        crate::theme::rad(2),
                        Stroke::new(1.5_f32, S1Colors::ACCENT()),
                        StrokeKind::Inside,
                    );
                }
            }
            let range = st
                .layer_range
                .filter(|g| g.track == t.id && g.layer == layer.id);
            if let Some(g) = range {
                paint_range(
                    &lp,
                    Rect::from_x_y_ranges(x_of(g.start)..=x_of(g.end), lane.y_range()),
                );
            }
        }
    }

    // Keyboard focus moved off the selection (Ctrl + arrows): dashed outline
    if let Some(focus) = st.events.focus().filter(|f| !st.events.contains(f)) {
        for (ri, &ti) in rows.iter().enumerate() {
            if let Some(c) = session.tracks[ti].clips.iter().find(|c| c.id == focus) {
                dashed_outline(&lp, clip_rect(c, row_top(ri), row_h, &x_of));
            }
        }
    }
    if let (Some(rubber), Some(p)) = (&st.rubber, ui.input(|i| i.pointer.interact_pos())) {
        let band = Rect::from_two_pos(Pos2::new(x_of(rubber.beat), rubber.y - scroll_y), p);
        lp.rect_filled(
            band,
            CornerRadius::ZERO,
            crate::theme::alpha(S1Colors::ACCENT(), 30),
        );
        lp.rect_stroke(
            band,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, S1Colors::ACCENT()),
            StrokeKind::Inside,
        );
    }

    // Range selection
    for r in &st.ranges {
        if let Some(ri) = rows.iter().position(|&ti| session.tracks[ti].id == r.track) {
            let area = Rect::from_min_max(
                Pos2::new(x_of(r.start), row_top(ri)),
                Pos2::new(x_of(r.end), row_top(ri) + row_h),
            );
            paint_range(&lp, area);
        }
    }
    // What the eraser is about to remove
    for (ri, &ti) in rows.iter().enumerate() {
        for c in &session.tracks[ti].clips {
            if st.erasing.contains(&c.id) {
                lp.rect_filled(
                    clip_rect(c, row_top(ri), row_h, &x_of),
                    crate::theme::rad(2),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 170),
                );
            }
        }
    }
    // Bend markers, with a flag at the foot of the ones that were moved
    for (ri, &ti) in rows.iter().enumerate() {
        let (top, bottom) = (row_top(ri) + 1.0, row_top(ri) + row_h - 1.0);
        if top > lanes.bottom() || bottom < lanes.top() {
            continue;
        }
        for c in &session.tracks[ti].clips {
            let ClipContent::Audio { path, offset_sec } = &c.content else {
                continue;
            };
            for (i, m) in session.bend_markers(path).iter().enumerate() {
                let dragged = st.bend_drag.as_ref().filter(|d| d.index == i && d.path == *path);
                let time = dragged.map_or(m.time, |d| d.time);
                let Some(beat) = bend_beat(c, *offset_sec, time, session.bpm) else {
                    continue;
                };
                let x = x_of(beat);
                let ink = crate::theme::skin(Color32::from_rgb(150, 230, 250), crate::theme::mix_color(S1Colors::ACCENT(), Color32::WHITE, 0.4));
                lp.vline(x, top..=bottom, Stroke::new(1.0_f32, ink));
                if (time - m.source).abs() > 1e-4 {
                    let side = if time > m.source { 6.0 } else { -6.0 };
                    lp.add(Shape::convex_polygon(
                        vec![
                            Pos2::new(x, bottom - 8.0),
                            Pos2::new(x + side, bottom - 4.0),
                            Pos2::new(x, bottom),
                        ],
                        ink,
                        Stroke::NONE,
                    ));
                }
            }
        }
    }
    if let Some((track, a, b)) = st.pen_clip {
        if let Some(ri) = rows.iter().position(|&ti| session.tracks[ti].id == track) {
            let (a, b) = (a.min(b), a.max(b).max(a.min(b) + snap_unit.min(1.0)));
            let r = Rect::from_min_max(
                Pos2::new(x_of(a), row_top(ri) + 2.0),
                Pos2::new(x_of(b), row_top(ri) + row_h - 2.0),
            );
            lp.rect_filled(r, crate::theme::rad(2), S1Colors::ACCENT().gamma_multiply(0.25));
            lp.rect_stroke(r, crate::theme::rad(2), Stroke::new(1.5_f32, S1Colors::ACCENT()), StrokeKind::Inside);
        }
    }
    if let Some((ri, beat)) = split_mark {
        let y = row_top(ri)..=row_top(ri) + row_h;
        lp.vline(x_of(beat), y, Stroke::new(1.5_f32, Color32::WHITE));
        lp.vline(x_of(beat), lanes.y_range(), Stroke::new(1.0_f32, Color32::from_white_alpha(60)));
    }

    // Recording in progress on armed tracks
    if let Some(from) = cx.recording_from.filter(|from| cx.playhead >= *from) {
        for (ri, &ti) in rows.iter().enumerate() {
            if !session.tracks[ti].arm {
                continue;
            }
            let y0 = row_top(ri);
            let r = Rect::from_min_max(
                Pos2::new(x_of(from), y0 + 2.0),
                Pos2::new(x_of(cx.playhead).max(x_of(from) + 2.0), y0 + row_h - 2.0),
            );
            lp.rect_filled(
                r,
                crate::theme::rad(2),
                Color32::from_rgba_unmultiplied(226, 52, 52, 60),
            );
            lp.rect_stroke(
                r,
                crate::theme::rad(2),
                Stroke::new(1.0_f32, S1Colors::ARM_RED()),
                StrokeKind::Inside,
            );
        }
    }

    // Automation over the events
    let lane_view = LaneView {
        rows: rows
            .iter()
            .enumerate()
            .map(|(ri, &ti)| {
                let size = |width| Vec2::new(width, row_h);
                (
                    ti,
                    Rect::from_min_size(Pos2::new(lanes.left(), row_top(ri)), size(lanes.width())),
                    Rect::from_min_size(Pos2::new(heads.left(), row_top(ri)), size(TRACK_HEAD_W)),
                )
            })
            .collect(),
        lanes,
        x_of: &x_of,
        beat_at: &beat_at,
        snap: &snap,
        editing: arrow || tool == Tool::Pen,
        parameters: cx.parameters,
    };
    draw_lanes(ui, session, &mut st.lane, &lane_view);

    // Plugin drag target highlight
    if cx.allow_drop && cx.dragging_plugin.is_some() {
        if let Some(p) = ui
            .input(|i| i.pointer.hover_pos())
            .filter(|p| full.contains(*p) && p.y > lanes.top())
        {
            let r = match row_at(p.y) {
                Some(ri) => Rect::from_min_size(
                    Pos2::new(full.left(), row_top(ri)),
                    Vec2::new(full.width(), row_h),
                ),
                None => below,
            };
            painter.rect_stroke(
                r.shrink(1.0),
                crate::theme::rad(2),
                Stroke::new(1.5_f32, S1Colors::ACCENT()),
                StrokeKind::Inside,
            );
        }
    }
    if cx.file_hover {
        painter.rect_stroke(
            lanes.shrink(1.0),
            crate::theme::rad(2),
            Stroke::new(2.0_f32, S1Colors::ACCENT()),
            StrokeKind::Inside,
        );
    }

    // Ruler
    let rp = ui.painter_at(ruler);
    rp.rect_filled(ruler, top_corners(), S1Colors::BG_HEADER());
    let band = Rect::from_min_max(
        ruler.min,
        Pos2::new(ruler.right(), ruler.top() + LOOP_BAND_H),
    );
    rp.rect_filled(band, top_corners(), S1Colors::BG_LCD());
    let lr = Rect::from_x_y_ranges(
        x_of(session.loop_start)..=x_of(session.loop_end),
        band.y_range(),
    );
    // With autopunch the range is where recording happens: red
    let punch = session.record.autopunch;
    if session.loop_enabled {
        rp.rect_filled(
            lr.shrink2(Vec2::new(0.0, 1.0)),
            crate::theme::rad(1),
            if punch {
                S1Colors::ARM_RED()
            } else {
                S1Colors::ACCENT()
            },
        );
    } else {
        rp.rect_stroke(
            lr.shrink2(Vec2::new(0.0, 1.5)),
            crate::theme::rad(1),
            Stroke::new(
                1.0_f32,
                if punch {
                    S1Colors::ARM_RED()
                } else {
                    S1Colors::TEXT_MUTED()
                },
            ),
            StrokeKind::Inside,
        );
    }
    paint_ruler_numbers(&rp, ruler, LOOP_BAND_H, scroll, ppb, view_beats);
    rp.line_segment(
        [ruler.left_bottom(), ruler.right_bottom()],
        Stroke::new(1.0_f32, S1Colors::BORDER_DARK()),
    );

    if marker_h > 0.0 {
        let lane = Rect::from_min_max(
            Pos2::new(ruler.left(), ruler.bottom()),
            Pos2::new(ruler.right(), ruler.bottom() + marker_h),
        );
        marker_lane(ui, session, st, lane, &x_of, &beat_at, &snap, actions);
    }
    if lyric_h > 0.0 {
        let lane = Rect::from_min_max(
            Pos2::new(ruler.left(), lanes.top() - lyric_h),
            Pos2::new(ruler.right(), lanes.top()),
        );
        let singing = session.lyric_at(cx.playhead).filter(|_| cx.playing);
        lyric_lane(ui, session, st, lane, singing, &x_of, &beat_at, &snap, actions);
    }
    if session.play_start_enabled {
        play_start_flag(ui, session, st, ruler, &x_of, &beat_at, &snap);
    }

    // Playhead
    let px = x_of(cx.playhead);
    if px >= lanes.left() && px <= lanes.right() {
        let head_col = Color32::from_rgb(236, 238, 242);
        lp.line_segment(
            [Pos2::new(px, lanes.top()), Pos2::new(px, lanes.bottom())],
            Stroke::new(1.0_f32, head_col),
        );
        rp.add(Shape::convex_polygon(
            vec![
                Pos2::new(px - 5.0, ruler.bottom() - 8.0),
                Pos2::new(px + 5.0, ruler.bottom() - 8.0),
                Pos2::new(px, ruler.bottom()),
            ],
            head_col,
            Stroke::NONE,
        ));
    }
    s1_frame(&painter, timeline, crate::theme::rad(CARD_R), false);

    // Track headers
    let hp = ui.painter_at(heads);
    hp.rect_filled(heads, bottom_corners(), S1Colors::BG_PANEL());
    for (ri, &ti) in rows.iter().enumerate() {
        let y0 = row_top(ri);
        let r = Rect::from_min_size(Pos2::new(heads.left(), y0), Vec2::new(TRACK_HEAD_W, row_h));
        let all = r.with_max_y(row_top(ri + 1));
        if all.bottom() < heads.top() || all.top() > heads.bottom() {
            continue;
        }
        for (k, layer) in session.tracks[ti].layers.iter().enumerate().take(shown[ri]) {
            let top = y0 + row_h + k as f32 * layer_h;
            let lane = Rect::from_min_size(
                Pos2::new(heads.left(), top),
                Vec2::new(TRACK_HEAD_W, layer_h),
            );
            hp.rect_filled(
                lane.shrink2(Vec2::new(0.0, 0.5)),
                CornerRadius::ZERO,
                S1Colors::BG_DEEP(),
            );
            hp.text(
                Pos2::new(lane.left() + 28.0, lane.center().y),
                Align2::LEFT_CENTER,
                &layer.name,
                FontId::proportional(10.5),
                S1Colors::TEXT_SECONDARY(),
            );
        }
        let badge = session.group_badge(session.tracks[ti].id);
        let track = &mut session.tracks[ti];
        let track_selected = cx.tracks.contains(&track.id);
        let group = HeaderGroup {
            badge,
            can_group: track_selected && cx.tracks.items().len() > 1,
        };
        let focus_only = cx.tracks.focus() == Some(track.id) && !track_selected;
        draw_track_header(
            ui,
            r,
            heads,
            ri + 1,
            track,
            track_selected,
            &mut st.renaming,
            &mut st.open_layers,
            st.lane.show,
            cx.open_editor_ids,
            &group,
            actions,
        );
        if focus_only {
            dashed_outline(&ui.painter_at(heads), r.shrink(1.0));
        }
    }
    draw_choosers(ui, session, &mut st.lane, &lane_view, actions);

    // Corner above the track list: add track
    painter.rect_filled(corner, top_corners(), S1Colors::BG_HEADER());
    s1_frame(&painter, corner.union(heads), crate::theme::rad(CARD_R), false);
    if lyric_h > 0.0 {
        painter.text(
            Pos2::new(corner.right() - 8.0, corner.bottom() - lyric_h / 2.0),
            Align2::RIGHT_CENTER,
            "歌詞",
            FontId::proportional(10.0),
            S1Colors::TEXT_MUTED(),
        );
    }
    // The buttons stay level with the ruler; the lanes under it label themselves
    let buttons = Rect::from_min_size(corner.min, Vec2::new(corner.width(), RULER_H));
    let mut cui = ui.new_child(
        UiBuilder::new()
            .max_rect(buttons.shrink2(Vec2::new(6.0, 2.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    flat_widgets(&mut cui);
    cui.menu_button(RichText::new("+").size(15.0), |ui| {
        add_track_menu(ui, actions)
    })
    .response
    .on_hover_text("トラックを追加");
    let all: Vec<(TrackId, String)> = session
        .tracks
        .iter()
        .filter(|t| t.has_timeline())
        .map(|t| (t.id, t.name.clone()))
        .collect();
    let list = egui::menu::menu_custom_button(
        &mut cui,
        egui::Button::new("").min_size(Vec2::new(20.0, 18.0)),
        |ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (id, name) in &all {
                    let mut shown = !session.is_hidden(*id);
                    if ui.checkbox(&mut shown, name).changed() {
                        actions.push(UiAction::ToggleTrackHidden(*id));
                    }
                }
            });
        },
    )
    .response
    .on_hover_text("トラックの表示");
    for dy in [-4.0, 0.0, 4.0] {
        let c = list.rect.center() + Vec2::new(0.0, dy);
        cui.painter().line_segment(
            [c - Vec2::new(5.0, 0.0), c + Vec2::new(5.0, 0.0)],
            Stroke::new(1.5_f32, S1Colors::TEXT_SECONDARY()),
        );
    }
    cui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if s1_icon_button(ui, S1Icon::Magnet, st.snap, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label("スナップ", Cmd::Snap))
            .clicked()
        {
            st.snap = !st.snap;
        }
        if s1_icon_button(ui, S1Icon::Follow, st.follow, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label("オートスクロール", Cmd::Autoscroll))
            .clicked()
        {
            st.follow = !st.follow;
        }
        let ripple = session.ripple_edit;
        if s1_icon_button(ui, S1Icon::Ripple, ripple, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label("リップル編集", Cmd::ToggleRipple))
            .clicked()
        {
            session.ripple_edit = !ripple;
        }
    });

    // Horizontal scrollbar
    let sresp = ui.interact(sbar, Id::new("arr_hscroll"), Sense::click_and_drag());
    let tw = sbar.width();
    let thumb_w = ((view_beats / total_beats) as f32 * tw).clamp(24.0, tw);
    let thumb_x = sbar.left() + (scroll / total_beats) as f32 * tw;
    if sresp.dragged() {
        st.scroll_beats =
            (st.scroll_beats + (sresp.drag_delta().x / tw) as f64 * total_beats).max(0.0);
    } else if sresp.clicked() {
        if let Some(p) = sresp.interact_pointer_pos() {
            st.scroll_beats =
                (((p.x - sbar.left()) / tw) as f64 * total_beats - view_beats / 2.0).max(0.0);
        }
    }
    painter.rect_filled(sbar, bottom_corners(), S1Colors::BG_HEADER());
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(thumb_x, sbar.top() + 2.0),
            Vec2::new(thumb_w, sbar.height() - 4.0),
        ),
        crate::theme::rad(3),
        if sresp.hovered() || sresp.dragged() {
            S1Colors::BG_BUTTON_HOVER()
        } else {
            S1Colors::BG_BUTTON()
        },
    );

    st.geom = Some(Geometry {
        top: full.top(),
        lanes,
        heads_left: heads.left(),
        rows: rows
            .iter()
            .enumerate()
            .map(|(ri, &ti)| {
                let t = &session.tracks[ti];
                (t.id, t.kind, row_top(ri), row_top(ri + 1))
            })
            .collect(),
        layers: shown.clone(),
        scroll_beats: scroll,
        px_per_beat: ppb,
    });
}

/// Markers and the song start / end under the ruler: click to go there, drag to
/// move, double-click to rename.
#[allow(clippy::too_many_arguments)]
fn marker_lane(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    lane: Rect,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
    snap: &impl Fn(f64) -> f64,
    actions: &mut Vec<UiAction>,
) {
    let p = ui.painter_at(lane);
    p.rect_filled(lane, CornerRadius::ZERO, S1Colors::BG_LCD());
    let mut flags: Vec<(MarkerRef, f64, String)> = session
        .markers
        .iter()
        .enumerate()
        .map(|(i, m)| (MarkerRef::Marker(m.id), m.beat, session.marker_label(i)))
        .collect();
    flags.extend(session.song_start.map(|b| (MarkerRef::SongStart, b, "Start".into())));
    flags.extend(session.song_end.map(|b| (MarkerRef::SongEnd, b, "End".into())));
    flags.sort_by(|a, b| a.1.total_cmp(&b.1));

    let pointer = ui.input(|i| i.pointer.interact_pos());
    for (what, beat, label) in flags {
        let x = x_of(beat);
        let text = p.layout_no_wrap(label, FontId::proportional(10.0), Color32::BLACK);
        let r = Rect::from_min_size(
            Pos2::new(x, lane.top() + 1.0),
            Vec2::new(text.size().x + 8.0, lane.height() - 2.0),
        );
        let visible = r.intersect(lane);
        let dragging = st.marker_drag == Some(what);
        if visible.width() <= 0.0 && !dragging {
            continue;
        }
        let id = match what {
            MarkerRef::Marker(m) => Id::new(("marker", m)),
            MarkerRef::SongStart => Id::new("song_start"),
            _ => Id::new("song_end"),
        };
        let resp = ui.interact(visible, id, Sense::click_and_drag());
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            if let MarkerRef::Marker(m) = what {
                st.selected_marker = Some(m);
                st.events.clear();
            }
        }
        if resp.clicked() {
            actions.push(UiAction::Locate(beat));
        }
        if resp.drag_started() {
            st.marker_drag = Some(what);
        }
        if let (true, Some(pos)) = (resp.dragged(), pointer) {
            move_marker(session, what, snap(beat_at(pos.x)).max(0.0));
        }
        if resp.drag_stopped() {
            st.marker_drag = None;
            session.sort_markers();
        }
        if let MarkerRef::Marker(m) = what {
            if resp.double_clicked() {
                actions.push(UiAction::RenameMarker(m));
            }
        }
        resp.context_menu(|ui| {
            if let MarkerRef::Marker(m) = what {
                if ui.button("名前を変更").clicked() {
                    actions.push(UiAction::RenameMarker(m));
                    ui.close_menu();
                }
            }
            if ui.button("削除").clicked() {
                match what {
                    MarkerRef::Marker(m) => session.markers.retain(|x| x.id != m),
                    MarkerRef::SongStart => session.song_start = None,
                    _ => session.song_end = None,
                }
                ui.close_menu();
            }
        });

        let selected = matches!(what, MarkerRef::Marker(m) if st.selected_marker == Some(m));
        let fill = match what {
            MarkerRef::Marker(_) if selected => Color32::WHITE,
            MarkerRef::Marker(_) => S1Colors::TEXT_SECONDARY(),
            _ => S1Colors::SOLO_YELLOW(),
        };
        p.rect_filled(r, crate::theme::rad(2), fill);
        p.galley(
            Pos2::new(r.left() + 4.0, r.center().y - text.size().y / 2.0),
            text,
            Color32::BLACK,
        );
    }
}

/// The lyrics track: double-click to write, drag to move.
#[allow(clippy::too_many_arguments)]
fn lyric_lane(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    lane: Rect,
    singing: Option<u32>,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
    snap: &impl Fn(f64) -> f64,
    actions: &mut Vec<UiAction>,
) {
    let p = ui.painter_at(lane);
    p.rect_filled(lane, CornerRadius::ZERO, S1Colors::BG_DEEP());
    p.line_segment(
        [lane.left_bottom(), lane.right_bottom()],
        Stroke::new(1.0_f32, S1Colors::BORDER_DARK()),
    );
    let pointer = ui.input(|i| i.pointer.interact_pos());
    let back = ui.interact(lane, Id::new("lyric_lane"), Sense::click());
    if let Some(pos) = pointer {
        let beat = snap(beat_at(pos.x)).max(0.0);
        if back.double_clicked() {
            actions.push(UiAction::NewLyric(beat));
        }
        if back.secondary_clicked() {
            ui.data_mut(|d| d.insert_temp(back.id, beat));
        }
    }
    let at: f64 = ui.data(|d| d.get_temp(back.id)).unwrap_or(0.0);
    back.context_menu(|ui| {
        if ui.button("歌詞を追加…").clicked() {
            actions.push(UiAction::NewLyric(at));
            ui.close_menu();
        }
        if ui.button("テキストを貼り付け…").clicked() {
            actions.push(UiAction::PasteLyrics(at));
            ui.close_menu();
        }
    });

    let lyrics = session.lyrics.clone();
    let mut remove = None;
    for (i, lyric) in lyrics.iter().enumerate() {
        let x = x_of(lyric.beat);
        let text = p.layout_no_wrap(
            lyric.text.clone(),
            FontId::proportional(10.5),
            S1Colors::TEXT_PRIMARY(),
        );
        // Up to the next lyric
        let room = lyrics
            .get(i + 1)
            .map_or(f32::MAX, |n| (x_of(n.beat) - x - 1.0).max(6.0));
        let r = Rect::from_min_size(
            Pos2::new(x, lane.top() + 1.0),
            Vec2::new((text.size().x + 8.0).min(room), lane.height() - 3.0),
        );
        let visible = r.intersect(lane);
        if visible.width() <= 0.0 {
            continue;
        }
        let resp = ui.interact(visible, Id::new(("lyric", lyric.id)), Sense::click_and_drag());
        if resp.clicked() || resp.drag_started() || resp.secondary_clicked() {
            st.selected_lyric = Some(lyric.id);
            st.events.clear();
        }
        if let (true, Some(pos)) = (resp.dragged(), pointer) {
            if let Some(l) = session.lyrics.iter_mut().find(|l| l.id == lyric.id) {
                l.beat = snap(beat_at(pos.x)).max(0.0);
            }
        }
        if resp.drag_stopped() {
            session.sort_lyrics();
        }
        if resp.double_clicked() {
            actions.push(UiAction::EditLyric(lyric.id));
        }
        resp.context_menu(|ui| {
            if ui.button("編集").clicked() {
                actions.push(UiAction::EditLyric(lyric.id));
                ui.close_menu();
            }
            if ui.button("削除").clicked() {
                remove = Some(lyric.id);
                ui.close_menu();
            }
        });
        let fill = if st.selected_lyric == Some(lyric.id) {
            S1Colors::ACCENT()
        } else if singing == Some(lyric.id) {
            Color32::from_gray(110)
        } else {
            Color32::from_gray(62)
        };
        p.rect_filled(r, crate::theme::rad(2), fill);
        p.with_clip_rect(visible).galley(
            Pos2::new(r.left() + 4.0, r.center().y - text.size().y / 2.0),
            text,
            S1Colors::TEXT_PRIMARY(),
        );
    }
    if let Some(id) = remove {
        session.lyrics.retain(|l| l.id != id);
    }
}

fn move_marker(session: &mut Session, what: MarkerRef, beat: f64) {
    match what {
        MarkerRef::Marker(id) => {
            if let Some(m) = session.markers.iter_mut().find(|m| m.id == id) {
                m.beat = beat;
            }
        }
        MarkerRef::SongStart => session.song_start = Some(beat),
        MarkerRef::SongEnd => session.song_end = Some(beat),
        MarkerRef::PlayStart => session.play_start = Some(beat),
    }
}

/// The play start marker: a green triangle on the ruler that can be dragged.
fn play_start_flag(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    ruler: Rect,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
    snap: &impl Fn(f64) -> f64,
) {
    let Some(beat) = session.play_start else {
        return;
    };
    let x = x_of(beat);
    let r = Rect::from_min_max(
        Pos2::new(x, ruler.top() + LOOP_BAND_H),
        Pos2::new(x + 10.0, ruler.bottom()),
    );
    let visible = r.intersect(ruler);
    if visible.width() <= 0.0 && st.marker_drag != Some(MarkerRef::PlayStart) {
        return;
    }
    let resp = ui.interact(visible, Id::new("play_start"), Sense::drag());
    if resp.drag_started() {
        st.marker_drag = Some(MarkerRef::PlayStart);
    }
    if let (true, Some(pos)) = (resp.dragged(), ui.input(|i| i.pointer.interact_pos())) {
        move_marker(session, MarkerRef::PlayStart, snap(beat_at(pos.x)).max(0.0));
    }
    if resp.drag_stopped() {
        st.marker_drag = None;
    }
    ui.painter_at(ruler).add(Shape::convex_polygon(
        vec![
            Pos2::new(x, r.top() + 2.0),
            Pos2::new(x + 9.0, r.center().y + 1.0),
            Pos2::new(x, r.bottom()),
        ],
        S1Colors::PLAY_GREEN(),
        Stroke::NONE,
    ));
}

pub(crate) fn dashed_outline(p: &Painter, r: Rect) {
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    p.extend(Shape::dashed_line(
        &corners,
        Stroke::new(1.0_f32, Color32::WHITE),
        4.0,
        3.0,
    ));
}

fn clip_rect(c: &Clip, row_y: f32, row_h: f32, x_of: &impl Fn(f64) -> f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(x_of(c.start), row_y + 2.0),
        Pos2::new(x_of(c.end()).max(x_of(c.start) + 4.0), row_y + row_h - 2.0),
    )
}

/// Bars stronger, beats lighter; zoomed out shows every n-th bar only.
fn paint_grid(p: &Painter, area: Rect, scroll: f64, ppb: f32, view_beats: f64) {
    let bar_px = ppb * BEATS_PER_BAR as f32;
    let first = scroll.floor() as i64;
    let last = (scroll + view_beats).ceil() as i64;
    let bar_every = bar_stride(bar_px, 14.0);
    for b in first..=last {
        let x = area.left() + ((b as f64 - scroll) as f32) * ppb;
        let is_bar = b % BEATS_PER_BAR as i64 == 0;
        let col = if is_bar {
            if (b / BEATS_PER_BAR as i64) % bar_every != 0 {
                continue;
            }
            crate::theme::skin(Color32::from_rgb(38, 52, 70), crate::theme::retro_line(0.8))
        } else if ppb >= 9.0 {
            crate::theme::skin(Color32::from_rgb(25, 35, 49), crate::theme::retro_line(0.4))
        } else {
            continue;
        };
        p.line_segment(
            [Pos2::new(x, area.top()), Pos2::new(x, area.bottom())],
            Stroke::new(1.0_f32, col),
        );
    }
}

fn bar_stride(bar_px: f32, min_px: f32) -> i64 {
    let mut every = 1;
    while (bar_px * every as f32) < min_px && every < 256 {
        every *= 2;
    }
    every
}

pub(crate) fn paint_ruler_numbers(
    p: &Painter,
    ruler: Rect,
    top_inset: f32,
    scroll: f64,
    ppb: f32,
    view_beats: f64,
) {
    let bar_px = ppb * BEATS_PER_BAR as f32;
    let every = bar_stride(bar_px, 34.0);
    let first_bar = (scroll / BEATS_PER_BAR).floor() as i64;
    let last_bar = ((scroll + view_beats) / BEATS_PER_BAR).ceil() as i64;
    for bar in first_bar..=last_bar {
        let x = ruler.left() + ((bar as f64 * BEATS_PER_BAR - scroll) as f32) * ppb;
        if bar % every == 0 {
            p.line_segment(
                [
                    Pos2::new(x, ruler.top() + top_inset),
                    Pos2::new(x, ruler.bottom()),
                ],
                Stroke::new(1.0_f32, S1Colors::TEXT_MUTED()),
            );
            p.text(
                Pos2::new(x + 3.0, ruler.top() + top_inset + 1.0),
                Align2::LEFT_TOP,
                format!("{}", bar + 1),
                FontId::proportional(10.0),
                S1Colors::TEXT_SECONDARY(),
            );
        } else if bar_px >= 8.0 {
            p.line_segment(
                [
                    Pos2::new(x, ruler.bottom() - 4.0),
                    Pos2::new(x, ruler.bottom()),
                ],
                Stroke::new(1.0_f32, S1Colors::TEXT_MUTED()),
            );
        }
    }
}

/// A range selection.
fn paint_range(p: &Painter, area: Rect) {
    p.rect_filled(
        area,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(200, 230, 250, 50),
    );
    p.vline(area.left(), area.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
    p.vline(area.right(), area.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
}

/// Studio One's mark on shared parts.
fn paint_ghost(p: &Painter, c: Pos2, ink: Color32, back: Color32) {
    p.circle_filled(c - Vec2::new(0.0, 0.5), 3.5, ink);
    p.rect_filled(
        Rect::from_min_max(c + Vec2::new(-3.5, -0.5), c + Vec2::new(3.5, 4.5)),
        CornerRadius::ZERO,
        ink,
    );
    for dx in [-1.4, 1.4] {
        p.circle_filled(c + Vec2::new(dx, -1.0), 0.9, back);
    }
    for dx in [-1.75, 1.75] {
        p.circle_filled(c + Vec2::new(dx, 4.7), 1.1, back);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_clip(
    p: &Painter,
    r: Rect,
    clip_area: Rect,
    c: &Clip,
    color: Color32,
    selected: bool,
    pool: &AudioPool,
    bpm: f32,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
) {
    let base = if c.muted {
        Color32::from_rgb(96, 108, 124)
    } else {
        color
    };
    let body = mix_color(base, S1Colors::BG_DEEP(), 0.58);
    let rounding = crate::theme::rad(2);
    p.rect_filled(r, rounding, body);
    let head = Rect::from_min_max(
        r.min,
        Pos2::new(r.right(), (r.top() + CLIP_HEAD_H).min(r.bottom())),
    );
    p.rect_filled(
        head,
        CornerRadius {
            nw: 2,
            ne: 2,
            sw: 0,
            se: 0,
        },
        base,
    );
    let name_clip = head.shrink2(Vec2::new(3.0, 0.0)).intersect(clip_area);
    p.with_clip_rect(name_clip).text(
        Pos2::new(r.left().max(clip_area.left()) + 4.0, head.center().y),
        Align2::LEFT_CENTER,
        &c.name,
        FontId::proportional(10.0),
        text_on(base),
    );
    if c.shared.is_some() && r.width() > 16.0 {
        paint_ghost(p, Pos2::new(r.right() - 7.0, head.center().y), text_on(base), base);
    }
    // What the event plays through: Melodyne, its own effects
    let through = match (c.melodyne.is_some(), !c.fx.is_empty()) {
        (true, true) => "M FX",
        (true, false) => "M",
        (false, true) => "FX",
        (false, false) => "",
    };
    if !through.is_empty() && r.width() > 24.0 {
        p.with_clip_rect(head.intersect(clip_area)).text(
            Pos2::new(r.right() - 3.0, head.center().y),
            Align2::RIGHT_CENTER,
            through,
            FontId::proportional(9.0),
            text_on(base),
        );
    }

    let content = Rect::from_min_max(
        Pos2::new(r.left(), head.bottom() + 1.0),
        Pos2::new(r.right(), r.bottom() - 1.0),
    );
    let ink = mix_color(base, Color32::WHITE, 0.45);
    let x0 = content.left().max(clip_area.left()).floor() as i32;
    let x1 = content.right().min(clip_area.right()).ceil() as i32;
    match &c.content {
        ClipContent::Audio { path, offset_sec } => {
            if let Some(data) = pool.get(path) {
                let cy = content.center().y;
                let half = content.height() * 0.5 - 1.0;
                let sr = data.sample_rate as f64;
                let to_frame = |b: f64| ((b - c.start) * 60.0 / bpm as f64 + offset_sec) * sr;
                // The waveform shows the event volume
                let gain = 10.0_f32.powf(c.gain_db / 20.0);
                let mut shapes = Vec::with_capacity((x1 - x0).max(0) as usize);
                for x in x0..x1 {
                    let f0 = to_frame(beat_at(x as f32));
                    let f1 = to_frame(beat_at(x as f32 + 1.0));
                    let (lo, hi) = data.peak_range(f0, f1);
                    if hi - lo < 1e-4 {
                        continue;
                    }
                    let (lo, hi) = ((lo * gain).clamp(-1.0, 1.0), (hi * gain).clamp(-1.0, 1.0));
                    shapes.push(Shape::line_segment(
                        [
                            Pos2::new(x as f32 + 0.5, cy - hi * half),
                            Pos2::new(x as f32 + 0.5, cy - lo * half + 0.5),
                        ],
                        Stroke::new(1.0_f32, ink),
                    ));
                }
                p.extend(shapes);
            } else {
                p.text(
                    content.left_center() + Vec2::new(4.0, 0.0),
                    Align2::LEFT_CENTER,
                    "?",
                    FontId::proportional(11.0),
                    S1Colors::MUTE_RED(),
                );
            }
        }
        ClipContent::Midi { .. } => {
            let notes = c.played_notes();
            // A mark where the pattern starts over
            if let Some(pat) = c.pattern {
                let mut at = c.start + pat.cycle() - pat.offset;
                while at < c.end() - 1e-9 {
                    let x = x_of(at);
                    if x >= x0 as f32 && x <= x1 as f32 {
                        p.vline(x, content.y_range(), Stroke::new(1.0_f32, ink.gamma_multiply(0.4)));
                    }
                    at += pat.cycle();
                }
            }
            if !notes.is_empty() {
                let lo = notes.iter().map(|n| n.pitch).min().unwrap_or(60) as f32;
                let hi = notes.iter().map(|n| n.pitch).max().unwrap_or(60) as f32;
                let span = (hi - lo + 1.0).max(12.0);
                let mid = (hi + lo) * 0.5;
                let row = (content.height() - 2.0) / span;
                for n in notes.iter() {
                    let nx0 = x_of(c.start + n.start);
                    let nx1 = x_of(c.start + (n.start + n.length).min(c.length)).max(nx0 + 1.5);
                    if nx1 < x0 as f32 || nx0 > x1 as f32 {
                        continue;
                    }
                    let y = content.center().y - (n.pitch as f32 - mid) * row;
                    p.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(nx0, y - row.max(2.0) * 0.5),
                            Pos2::new(nx1, y + row.max(2.0) * 0.5),
                        ),
                        CornerRadius::ZERO,
                        ink,
                    );
                }
            }
        }
    }

    paint_fades(&p.with_clip_rect(content.intersect(clip_area)), content, c, x_of);
    if c.gain_db != 0.0 && r.width() > 52.0 {
        p.with_clip_rect(content.intersect(clip_area)).text(
            Pos2::new(content.left().max(clip_area.left()) + 4.0, content.bottom() - 1.0),
            Align2::LEFT_BOTTOM,
            format!("{:+.1} dB", c.gain_db),
            FontId::proportional(9.0),
            Color32::WHITE,
        );
    }

    p.rect_stroke(
        r,
        rounding,
        if selected {
            Stroke::new(1.5_f32, Color32::WHITE)
        } else {
            Stroke::new(1.0_f32, mix_color(base, Color32::BLACK, 0.35))
        },
        StrokeKind::Inside,
    );
}

/// Fade in and out: a ramp over the start and the end, shaded above it.
fn paint_fades(p: &Painter, content: Rect, c: &Clip, x_of: &impl Fn(f64) -> f32) {
    let shade = Color32::from_black_alpha(110);
    let line = Stroke::new(1.0_f32, Color32::from_white_alpha(170));
    let ends = [
        (c.fade_in, content.left(), x_of(c.start + c.fade_in)),
        (c.fade_out, content.right(), x_of(c.end() - c.fade_out)),
    ];
    for (length, edge, to) in ends {
        if length <= 0.0 {
            continue;
        }
        let silent = Pos2::new(edge, content.bottom());
        let full = Pos2::new(to, content.top());
        p.add(Shape::convex_polygon(
            vec![Pos2::new(edge, content.top()), full, silent],
            shade,
            Stroke::NONE,
        ));
        p.line_segment([silent, full], line);
    }
}

/// What a track header shows about its group.
struct HeaderGroup {
    badge: Option<GroupBadge>,
    /// The track is one of several selected ones
    can_group: bool,
}

fn draw_track_header(
    ui: &mut Ui,
    r: Rect,
    clip: Rect,
    number: usize,
    track: &mut crate::model::session::Track,
    selected: bool,
    renaming: &mut Option<TrackId>,
    open_layers: &mut HashSet<TrackId>,
    // The automation choosers sit at the right of the box
    choosers: bool,
    open_editor_ids: &HashSet<InsertId>,
    group: &HeaderGroup,
    actions: &mut Vec<UiAction>,
) {
    let resp = ui.interact(
        r.intersect(clip),
        Id::new(("arr_head", track.id)),
        Sense::click(),
    );
    let tid = track.id;
    let two_lines = r.height() >= TWO_LINE_H;
    let name_y = if two_lines { 13.0 } else { r.height() / 2.0 };
    // Same as the console name label: double-click renames, right-click for name / color / delete
    if resp.double_clicked() {
        *renaming = Some(tid);
        actions.push(UiAction::SelectTrack(tid));
    } else if resp.clicked() {
        actions.push(UiAction::ClickTrack(tid));
    } else if resp.secondary_clicked() {
        actions.push(UiAction::SelectTrack(tid));
    }
    resp.context_menu(|ui| {
        if ui.button("名前を変更").clicked() {
            *renaming = Some(tid);
            ui.close_menu();
        }
        ui.separator();
        if track_color_swatches(ui, &mut track.color) {
            ui.close_menu();
        }
        ui.separator();
        if !track.layers.is_empty() {
            let open = open_layers.contains(&tid);
            let text = if open { "レイヤーを隠す" } else { "レイヤーを表示" };
            if ui.button(text).clicked() {
                if open {
                    open_layers.remove(&tid);
                } else {
                    open_layers.insert(tid);
                }
                ui.close_menu();
            }
        }
        let envelopes = command::label("オートメーションを表示", Cmd::ShowEnvelopes);
        if ui.selectable_label(choosers, envelopes).clicked() {
            actions.push(UiAction::Cmd(Cmd::ShowEnvelopes));
            ui.close_menu();
        }
        group_menu(ui, group.badge.as_ref(), group.can_group, actions);
        if ui.button("非表示").clicked() {
            actions.push(UiAction::HideTracks(tid));
            ui.close_menu();
        }
        if ui.button("トラックを削除").clicked() {
            actions.push(UiAction::DeleteTrack(tid));
            ui.close_menu();
        }
    });

    let p = ui.painter_at(clip);
    let bg = if selected {
        S1Colors::BG_STRIP_SELECTED()
    } else {
        S1Colors::BG_STRIP()
    };
    let card = r.shrink2(Vec2::new(4.0, 1.5));
    let col = track_color(track.color);
    // The header carries a wash of its track color
    p.rect_filled(card, crate::theme::rad(5), mix_color(bg, col, if selected { 0.16 } else { 0.1 }));
    p.rect_filled(
        Rect::from_min_size(card.min, Vec2::new(6.0, card.height())),
        if crate::theme::retro() { CornerRadius::ZERO } else { CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 } },
        col,
    );
    s1_frame(&p, card, crate::theme::rad(5), selected);
    p.text(
        Pos2::new(r.left() + 16.0, r.top() + name_y),
        Align2::CENTER_CENTER,
        format!("{}", number),
        FontId::proportional(9.5),
        S1Colors::TEXT_MUTED(),
    );
    // Under the number: opens the layers of a track that has takes
    if two_lines && !track.layers.is_empty() {
        let at = Pos2::new(r.left() + 16.0, r.top() + 34.0);
        let hit = Rect::from_center_size(at, Vec2::splat(16.0));
        let toggle = ui
            .interact(hit.intersect(clip), Id::new(("arr_layers", tid)), Sense::click())
            .on_hover_text("レイヤー");
        let open = open_layers.contains(&tid);
        let tri = |a: f32, b: f32| at + Vec2::new(a, b);
        p.add(Shape::convex_polygon(
            if open {
                vec![tri(-4.0, -2.0), tri(4.0, -2.0), tri(0.0, 3.0)]
            } else {
                vec![tri(-2.0, -4.0), tri(3.0, 0.0), tri(-2.0, 4.0)]
            },
            if toggle.hovered() {
                S1Colors::TEXT_PRIMARY()
            } else {
                S1Colors::TEXT_SECONDARY()
            },
            Stroke::NONE,
        ));
        if toggle.clicked() {
            if open {
                open_layers.remove(&tid);
            } else {
                open_layers.insert(tid);
            }
        }
    }
    if *renaming == Some(tid) {
        let name_rect = Rect::from_min_size(
            Pos2::new(r.left() + 24.0, r.top() + name_y - 10.0),
            Vec2::new(r.width() - 32.0, 20.0),
        );
        let mut nui = ui.new_child(
            UiBuilder::new()
                .id_salt(("arr_rename", tid))
                .max_rect(name_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        nui.set_clip_rect(clip);
        let te = nui.add(
            egui::TextEdit::singleline(&mut track.name)
                .desired_width(name_rect.width())
                .font(FontId::proportional(11.5)),
        );
        if te.lost_focus() {
            *renaming = None;
        } else if !te.has_focus() {
            te.request_focus();
        }
    } else {
        // On one line the name ends where Mute / Solo begin
        let mut name_end = match two_lines {
            true if choosers => 60.0,
            true => 6.0,
            false => 52.0,
        };
        // The group mark sits at the end of the name's room
        if let Some(badge) = &group.badge {
            let at = Pos2::new(r.right() - name_end, r.top() + name_y);
            let color = if badge.active {
                S1Colors::ACCENT()
            } else {
                S1Colors::TEXT_MUTED()
            };
            let font = FontId::proportional(9.5);
            let mark = p.text(at, Align2::RIGHT_CENTER, &badge.text, font, color);
            ui.interact(mark.intersect(clip), Id::new(("arr_group", tid)), Sense::hover())
                .on_hover_text(&badge.name);
            name_end += mark.width() + 4.0;
        }
        p.with_clip_rect(
            Rect::from_min_max(r.min, Pos2::new(r.right() - name_end, r.bottom())).intersect(clip),
        )
        .text(
            Pos2::new(r.left() + 28.0, r.top() + name_y),
            Align2::LEFT_CENTER,
            &track.name,
            FontId::proportional(11.5),
            S1Colors::TEXT_PRIMARY(),
        );
    }

    let btn_row = if two_lines {
        Rect::from_min_size(
            Pos2::new(r.left() + 28.0, r.top() + 25.0),
            Vec2::new(r.width() - 34.0, 18.0),
        )
    } else {
        Rect::from_min_size(
            Pos2::new(r.right() - 49.0, r.center().y - 9.0),
            Vec2::new(45.0, 18.0),
        )
    };
    let mut bui = ui.new_child(
        UiBuilder::new()
            .id_salt(("arr_head_btns", track.id))
            .max_rect(btn_row)
            .layout(Layout::left_to_right(Align::Center)),
    );
    bui.set_clip_rect(clip);
    bui.spacing_mut().item_spacing.x = 3.0;
    let b = Vec2::new(20.0, 16.0);
    if s1_toggle_button(&mut bui, "M", track.mute, S1Colors::MUTE_RED(), b).clicked() {
        track.mute = !track.mute;
    }
    if s1_toggle_button(&mut bui, "S", track.solo, S1Colors::SOLO_YELLOW(), b).clicked() {
        track.solo = !track.solo;
    }
    if !two_lines {
        return;
    }
    if s1_icon_button(&mut bui, S1Icon::Record, track.arm, S1Colors::ARM_RED(), b).clicked() {
        track.arm = !track.arm;
    }
    if s1_icon_button(
        &mut bui,
        S1Icon::Monitor,
        track.monitor,
        S1Colors::MONITOR(),
        b,
    )
    .clicked()
    {
        track.monitor = !track.monitor;
    }
    // Instrument editor (Studio One's keyboard button); dim without an instrument
    if track.kind == TrackKind::Instrument {
        let inst = track.instrument.as_ref().filter(|i| !i.deactivated);
        let open = inst.is_some_and(|i| open_editor_ids.contains(&i.id));
        let resp = s1_icon_button(&mut bui, S1Icon::Keyboard, open, S1Colors::INSTRUMENT_VIOLET(), b)
            .on_hover_text(command::key_of(Cmd::InstrumentEditor));
        if resp.clicked() {
            actions.push(UiAction::SelectTrack(tid));
            if let Some(i) = inst {
                actions.push(UiAction::OpenPluginEditor { insert_id: i.id });
            }
        }
    }
}

/// Rounded top of a card (the bottom meets what is under it)
fn top_corners() -> CornerRadius {
    if crate::theme::retro() {
        return CornerRadius::ZERO;
    }
    CornerRadius { nw: CARD_R, ne: CARD_R, sw: 0, se: 0 }
}

fn bottom_corners() -> CornerRadius {
    if crate::theme::retro() {
        return CornerRadius::ZERO;
    }
    CornerRadius { nw: 0, ne: 0, sw: CARD_R, se: CARD_R }
}
