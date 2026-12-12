use crate::audio::media::AudioPool;
use crate::model::plugin::PluginDescriptor;
use crate::model::session::{Clip, ClipId, InsertId, Session, TrackId, TrackKind, BEATS_PER_BAR};
use std::path::PathBuf;
use std::collections::HashSet;
use std::time::Instant;
use crate::model::range::TimeRange;
use crate::theme::{s1_frame, S1Colors, CARD_GAP, CARD_R};
use crate::ui::automation_lane::{draw_choosers, draw_lanes, LaneState, LaneView};
use crate::ui::selection::Selection;
use crate::ui::zoom::{height_wheel, Zoom, ZoomHistory, Zoomable};
use crate::ui::{Tool, UiAction};
use egui::{Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, Ui, Vec2};

mod chrome;
mod drag;
mod gestures;
mod header;
mod paint;
#[cfg(test)]
mod tests;
mod top_lanes;
mod view;

use drag::{ClipDrag, DragMode, RangeDrag};
pub(crate) use paint::{dashed_outline, paint_ruler_numbers};
use top_lanes::{lyric_lane, marker_lane, play_start_flag, MarkerRef};
use view::{Panes, Pointer, Rows, Snap, Timeline, View};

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
    /// Drop the old song's selections and unfinished gestures. Unlike Esc, this
    /// must not restore the objects held at the start of a drag into the new song.
    pub(super) fn forget_song(&mut self) {
        self.events.clear();
        self.ranges.clear();
        self.layer_range = None;
        self.selected_marker = None;
        self.selected_lyric = None;
        self.open_layers.clear();
        self.lane = LaneState::default();
        self.reveal_track = None;
        self.renaming = None;
        self.erasing.clear();
        self.pen_clip = None;
        self.rubber = None;
        self.drag = None;
        self.range_drag = None;
        self.layer_drag = None;
        self.marker_drag = None;
        self.loop_drag = None;
        self.scrubbing = false;
        self.bend_drag = None;
        self.bend_menu = None;
    }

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

    let ptr = Pointer::read(ui);
    if ptr.pressed {
        st.focused = ptr.pos.map(|p| full.contains(p)).unwrap_or(false);
        if st.focused {
            st.selected_marker = None;
            st.lane.selected = None;
        }
    }
    let panes = Panes::new(full, session);
    let Panes { heads, ruler, lanes, .. } = panes;
    // A lyric stays selected while the cursor is moved on the ruler
    if ptr.pressed && ptr.pos.is_some_and(|p| full.contains(p) && p.y >= heads.top()) {
        st.selected_lyric = None;
    }

    let tracks: Vec<usize> = session
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.has_timeline() && !session.is_hidden(t.id))
        .map(|(i, _)| i)
        .collect();
    st.wheel(ui, full, lanes, ptr.hover);
    let rows = Rows::new(tracks, st.row_h, |ti| {
        let t = &session.tracks[ti];
        if st.open_layers.contains(&t.id) {
            t.layers.len()
        } else {
            0
        }
    });
    let total_beats = st.settle_scroll(session, &rows, lanes, cx.playhead, cx.playing);
    let view = View::new(lanes, &rows, st.px_per_beat, st.scroll_beats, st.scroll_y, st.row_h);
    let snap = Snap {
        unit: st.snap_unit(),
        on: st.snap,
        free: ptr.modifiers.shift || !st.snap,
    };
    st.tidy_selection(session, view.rows);
    // Alt gives the arrow for a moment (the bend tool uses it itself)
    let tool = if ptr.modifiers.alt && cx.tool != Tool::Bend {
        Tool::Arrow
    } else {
        cx.tool
    };
    let tl = Timeline {
        view,
        snap,
        ptr,
        tool,
        adding: ptr.modifiers.command || ptr.modifiers.shift,
    };

    // ---------- Interaction ----------
    // The space under the last track
    let below = Rect::from_min_max(
        Pos2::new(full.left(), view.row_top(view.rows.len()).max(lanes.top())),
        lanes.right_bottom(),
    );
    gestures::lanes(ui, session, st, tl, cx.pool, below, actions);
    let mut cursor = gestures::events(ui, session, st, tl, cx.pool, cx.playhead, actions);
    let split_mark = gestures::tools(ui, session, st, tl, cx.pool, actions, &mut cursor);
    gestures::layers(ui, session, st, tl, actions);

    if st.drag.as_ref().is_some_and(|d| d.mode != DragMode::Move) {
        cursor = Some(CursorIcon::ResizeHorizontal);
    }
    if let Some(c) = cursor {
        ui.ctx().set_cursor_icon(c);
    }

    gestures::drag_events(session, st, tl, actions);
    gestures::drag_out_range(session, st, tl);
    gestures::rubber_band(session, st, tl);
    gestures::drop_plugin(session, tl, full, cx.allow_drop, cx.dragging_plugin, actions);
    gestures::ruler(ui, session, st, tl, ruler, cx.playhead, actions);

    // ---------- Paint ----------
    // Two cards: the track list and the timeline
    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, S1Colors::BG_APP());
    let timeline = Rect::from_min_max(Pos2::new(ruler.left(), full.top()), full.max);
    painter.rect_filled(timeline, crate::theme::rad(CARD_R), S1Colors::BG_DEEP());

    let lp = ui.painter_at(lanes);
    paint::lanes_background(&lp, session, view, cx.tracks);
    paint::events(&lp, session, st, view, cx.pool);
    paint::layers(&lp, session, st, view, cx.pool);
    paint::selection_marks(&lp, session, st, view, ptr.pos);
    paint::tool_marks(&lp, session, st, view, snap, split_mark);
    if let Some(from) = cx.recording_from.filter(|from| cx.playhead >= *from) {
        paint::recording(&lp, session, view, from, cx.playhead);
    }

    // Automation over the events
    let (x_of, beat_at, snapped) = (|b: f64| view.x_of(b), |x: f32| view.beat_at(x), |b: f64| snap.event(b));
    let lane_view = LaneView {
        rows: view
            .rows
            .iter()
            .enumerate()
            .map(|(ri, &ti)| {
                let size = |width| Vec2::new(width, view.row_h);
                (
                    ti,
                    Rect::from_min_size(Pos2::new(lanes.left(), view.row_top(ri)), size(lanes.width())),
                    Rect::from_min_size(Pos2::new(heads.left(), view.row_top(ri)), size(TRACK_HEAD_W)),
                )
            })
            .collect(),
        lanes,
        x_of: &x_of,
        beat_at: &beat_at,
        snap: &snapped,
        editing: tool == Tool::Arrow || tool == Tool::Pen,
        parameters: cx.parameters,
    };
    draw_lanes(ui, session, &mut st.lane, &lane_view);

    let plugin_at = ptr.hover.filter(|_| cx.allow_drop && cx.dragging_plugin.is_some());
    paint::drop_targets(&painter, view, full, below, plugin_at, cx.file_hover);

    let rp = ui.painter_at(ruler);
    paint::ruler(&rp, session, view, ruler);
    if panes.marker_h > 0.0 {
        let lane = Rect::from_min_max(
            Pos2::new(ruler.left(), ruler.bottom()),
            Pos2::new(ruler.right(), ruler.bottom() + panes.marker_h),
        );
        marker_lane(ui, session, st, lane, &view, snap, actions);
    }
    if panes.lyric_h > 0.0 {
        let lane = Rect::from_min_max(
            Pos2::new(ruler.left(), lanes.top() - panes.lyric_h),
            Pos2::new(ruler.right(), lanes.top()),
        );
        let singing = session.lyric_at(cx.playhead).filter(|_| cx.playing);
        lyric_lane(ui, session, st, lane, singing, &view, snap, actions);
    }
    if session.play_start_enabled {
        play_start_flag(ui, session, st, ruler, &view, snap);
    }
    paint::playhead(&lp, &rp, view, ruler, cx.playhead);
    s1_frame(&painter, timeline, crate::theme::rad(CARD_R), false);

    header::headers(ui, session, st, view, heads, &cx, actions);
    draw_choosers(ui, session, &mut st.lane, &lane_view, actions);
    chrome::corner(ui, &painter, session, st, panes, actions);
    chrome::scrollbar(ui, &painter, st, panes.sbar, view, total_beats);

    st.geom = Some(Geometry {
        top: full.top(),
        lanes,
        heads_left: heads.left(),
        rows: view
            .rows
            .iter()
            .enumerate()
            .map(|(ri, &ti)| {
                let t = &session.tracks[ti];
                (t.id, t.kind, view.row_top(ri), view.row_top(ri + 1))
            })
            .collect(),
        layers: rows.layers.clone(),
        scroll_beats: view.scroll,
        px_per_beat: view.ppb,
    });
}

/// The steps of a frame that settle where the view is before anything is drawn.
impl ArrangeState {
    /// Wheel: scroll vertically, Shift = horizontal, Ctrl = zoom around the pointer,
    /// Ctrl+Shift = track height
    fn wheel(&mut self, ui: &Ui, full: Rect, lanes: Rect, hover: Option<Pos2>) {
        let Some(hover) = hover.filter(|p| full.contains(*p)) else {
            return;
        };
        let (delta, zoom, height) =
            ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), height_wheel(i)));
        if height != 1.0 {
            self.zooms.record_gesture(self.zoom(), Instant::now());
            let old = self.row_h;
            self.row_h = (old * height).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
            let at = (hover.y - lanes.top()).max(0.0);
            self.scroll_y = (self.scroll_y + at) * self.row_h / old - at;
        } else if zoom != 1.0 {
            self.zooms.record_gesture(self.zoom(), Instant::now());
            let anchor = self.scroll_beats + ((hover.x - lanes.left()) / self.px_per_beat) as f64;
            self.px_per_beat = (self.px_per_beat * zoom).clamp(PPB_RANGE.0, PPB_RANGE.1);
            self.scroll_beats = anchor - ((hover.x - lanes.left()) / self.px_per_beat) as f64;
        } else {
            self.scroll_y -= delta.y;
            self.scroll_beats -= (delta.x / self.px_per_beat) as f64;
        }
    }

    /// Brings the track asked for into view, follows the song cursor while playing and
    /// keeps the scroll inside the song. Returns the beats the scrollbar stands for.
    fn settle_scroll(
        &mut self,
        session: &Session,
        rows: &Rows,
        lanes: Rect,
        playhead: f64,
        playing: bool,
    ) -> f64 {
        let row_h = self.row_h;
        if let Some(id) = self.reveal_track.take() {
            if let Some(ri) = rows.tracks.iter().position(|&ti| session.tracks[ti].id == id) {
                let top = rows.offs[ri];
                let lowest = top + row_h - lanes.height();
                self.scroll_y = self.scroll_y.max(lowest).min(top);
            }
        }
        let max_scroll_y = (rows.height() + row_h - lanes.height()).max(0.0);
        self.scroll_y = self.scroll_y.clamp(0.0, max_scroll_y);

        let view_beats = (lanes.width() / self.px_per_beat) as f64;
        let total_beats =
            (session.content_end().max(playhead) + 8.0 * BEATS_PER_BAR).max(64.0 * BEATS_PER_BAR);

        // Keep the playhead in view while playing (page-wise like Studio One)
        let out_of_view = playhead > self.scroll_beats + view_beats * 0.95 || playhead < self.scroll_beats;
        if playing && self.follow && self.drag.is_none() && !self.scrubbing && out_of_view {
            self.scroll_beats = (playhead - view_beats * 0.05).max(0.0);
        }
        self.scroll_beats = self
            .scroll_beats
            .clamp(0.0, (total_beats - view_beats * 0.5).max(0.0));
        total_beats
    }

    /// What is gone leaves the selection, and there is one selection at a time.
    fn tidy_selection(&mut self, session: &Session, rows: &[usize]) {
        // Deleted events leave the selection
        let alive: HashSet<ClipId> = session
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.id))
            .collect();
        self.events.retain(|id| alive.contains(id));
        self.erasing.retain(|id| alive.contains(id));
        // Selecting events drops the range; so does hiding or removing its track
        if !self.events.is_empty() && self.range_drag.is_none() {
            self.ranges.clear();
        }
        // One selection at a time; a closed or removed layer loses its range
        if !self.events.is_empty() || !self.ranges.is_empty() {
            self.layer_range = None;
        }
        self.layer_range = self.layer_range.filter(|r| {
            self.open_layers.contains(&r.track)
                && session
                    .find_track(r.track)
                    .is_some_and(|t| t.layers.iter().any(|l| l.id == r.layer))
        });
        self.ranges
            .retain(|r| rows.iter().any(|&ti| session.tracks[ti].id == r.track));
    }
}

#[cfg(test)]
impl ArrangeState {
    /// For the UI snapshots: shows the layers under a track, as the button on its header does.
    pub(crate) fn show_layers(&mut self, track: TrackId) {
        self.open_layers.insert(track);
    }
}
