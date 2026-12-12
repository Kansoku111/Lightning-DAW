//! Where things are in the arrangement this frame: the pointer, the panes, and the beats
//! and track rows of the timeline.

use super::{layer_height, CARD_GAP, LYRIC_H, MARKER_H, RULER_H, SCROLLBAR_H, TRACK_HEAD_W};
use crate::model::session::{Clip, Session};
use crate::ui::Tool;
use egui::{Modifiers, Pos2, Rect, Ui};

/// The pointer and the keys held, read once a frame.
#[derive(Clone, Copy)]
pub(super) struct Pointer {
    pub pos: Option<Pos2>,
    pub hover: Option<Pos2>,
    /// Where the button that is down went down
    pub press_origin: Option<Pos2>,
    /// A button went down this frame
    pub pressed: bool,
    pub released: bool,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub modifiers: Modifiers,
}

impl Pointer {
    pub fn read(ui: &Ui) -> Self {
        ui.input(|i| Self {
            pos: i.pointer.interact_pos(),
            hover: i.pointer.hover_pos(),
            press_origin: i.pointer.press_origin(),
            pressed: i.pointer.any_pressed(),
            released: i.pointer.any_released(),
            primary_pressed: i.pointer.primary_pressed(),
            primary_down: i.pointer.primary_down(),
            modifiers: i.modifiers,
        })
    }
}

/// The rectangles of the arrangement.
#[derive(Clone, Copy)]
pub(super) struct Panes {
    /// The track headers
    pub heads: Rect,
    pub ruler: Rect,
    /// The tracks' lanes
    pub lanes: Rect,
    /// Above the track headers
    pub corner: Rect,
    /// The horizontal scrollbar
    pub sbar: Rect,
    /// Height of the marker lane under the ruler (0: not shown)
    pub marker_h: f32,
    /// Height of the lyric lane (0: not shown)
    pub lyric_h: f32,
}

impl Panes {
    /// Lays the arrangement out in `full`. The marker lane shows while the song has markers.
    pub fn new(full: Rect, session: &Session) -> Self {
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
        Self { heads, ruler, lanes, corner, sbar, marker_h, lyric_h }
    }
}

/// The track rows of the timeline: which tracks, how many layers each shows, and where
/// each row starts.
pub(super) struct Rows {
    /// Index into the song's tracks of each row
    pub tracks: Vec<usize>,
    /// Layers shown under each row
    pub layers: Vec<usize>,
    /// Where each row starts below the first one's top; the last entry is the end
    pub offs: Vec<f32>,
}

impl Rows {
    /// The rows of the tracks `tracks`, `row_h` high, each with the layers `layers_of` gives it.
    pub fn new(tracks: Vec<usize>, row_h: f32, layers_of: impl Fn(usize) -> usize) -> Self {
        let layers: Vec<usize> = tracks.iter().map(|&ti| layers_of(ti)).collect();
        let layer_h = layer_height(row_h);
        let mut offs = vec![0.0_f32];
        for &n in &layers {
            offs.push(offs[offs.len() - 1] + row_h + n as f32 * layer_h);
        }
        Self { tracks, layers, offs }
    }

    /// Height of all rows together
    pub fn height(&self) -> f32 {
        self.offs[self.tracks.len()]
    }
}

/// Where beats and track rows are in the lanes. The scroll and zoom of one frame: what
/// the frame changes shows in the next one.
#[derive(Clone, Copy)]
pub(super) struct View<'a> {
    pub lanes: Rect,
    /// Pixels per beat
    pub ppb: f32,
    /// The beat at the left edge
    pub scroll: f64,
    pub scroll_y: f32,
    /// Height of a track, and of a layer under it
    pub row_h: f32,
    pub layer_h: f32,
    /// Index into the song's tracks of each row
    pub rows: &'a [usize],
    /// Layers shown under each row
    pub layers: &'a [usize],
    offs: &'a [f32],
}

impl<'a> View<'a> {
    pub fn new(lanes: Rect, rows: &'a Rows, ppb: f32, scroll: f64, scroll_y: f32, row_h: f32) -> Self {
        Self {
            lanes,
            ppb,
            scroll,
            scroll_y,
            row_h,
            layer_h: layer_height(row_h),
            rows: &rows.tracks,
            layers: &rows.layers,
            offs: &rows.offs,
        }
    }

    pub fn x_of(&self, beat: f64) -> f32 {
        self.lanes.left() + ((beat - self.scroll) as f32) * self.ppb
    }

    pub fn beat_at(&self, x: f32) -> f64 {
        self.scroll + ((x - self.lanes.left()) / self.ppb) as f64
    }

    /// Beats the lanes show from left to right
    pub fn beats(&self) -> f64 {
        (self.lanes.width() / self.ppb) as f64
    }

    /// Top of row `ri`; one past the last row gives the end of the rows
    pub fn row_top(&self, ri: usize) -> f32 {
        self.lanes.top() - self.scroll_y + self.offs[ri]
    }

    /// The row a height belongs to, its layers included
    pub fn row_at(&self, y: f32) -> Option<usize> {
        if y < self.lanes.top() {
            return None;
        }
        let at = y - self.lanes.top() + self.scroll_y;
        self.offs.windows(2).position(|w| at >= w[0] && at < w[1])
    }

    /// An event in a row (or layer) that starts at `top` and is `height` high
    pub fn clip_rect(&self, c: &Clip, top: f32, height: f32) -> Rect {
        Rect::from_min_max(
            Pos2::new(self.x_of(c.start), top + 2.0),
            Pos2::new(self.x_of(c.end()).max(self.x_of(c.start) + 4.0), top + height - 2.0),
        )
    }
}

/// How positions snap this frame.
#[derive(Clone, Copy)]
pub(super) struct Snap {
    /// The grid step: a beat, or a bar when zoomed far out
    pub unit: f64,
    /// Snap is on (N)
    pub on: bool,
    /// Events move freely: snap is off, or Shift is held
    pub free: bool,
}

impl Snap {
    /// Where a dragged event or the cursor goes: onto the grid unless it moves freely
    pub fn event(&self, beat: f64) -> f64 {
        if self.free {
            beat
        } else {
            (beat / self.unit).round() * self.unit
        }
    }

    /// Ranges and splits: these snap with Shift too (it adds ranges)
    pub fn on_grid(&self, beat: f64) -> f64 {
        if self.on {
            (beat / self.unit).round() * self.unit
        } else {
            beat
        }
    }

    /// The shortest an event is drawn or trimmed to
    pub fn min_len(&self) -> f64 {
        self.unit.min(1.0)
    }
}

/// The timeline this frame: where its beats and rows are, how positions snap, what the
/// pointer does and the tool in effect.
#[derive(Clone, Copy)]
pub(super) struct Timeline<'a> {
    pub view: View<'a>,
    pub snap: Snap,
    pub ptr: Pointer,
    /// The tool in effect (Alt gives the arrow for a moment)
    pub tool: Tool,
    /// Ctrl or Shift: the selection is added to
    pub adding: bool,
}
