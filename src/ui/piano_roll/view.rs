//! Where things are in the editor this frame: the pointer, the panes, and the beats and
//! pitches of the note area.

use super::lanes::{stack_lanes, Border};
use super::{BORDER_REACH, EVENTS_W, KEYS_W, LANE_GAP, LIST_W, RULER_H};
use crate::model::pen::Grab;
use crate::model::session::MidiNote;
use crate::ui::control_lane::{self, LaneView};
use crate::ui::Tool;
use egui::{Modifiers, Pos2, Rect, Response, Ui};

/// The pointer and the keys held, read once a frame.
#[derive(Clone, Copy)]
pub(super) struct Pointer {
    pub pos: Option<Pos2>,
    /// Where the button that is down went down
    pub press_origin: Option<Pos2>,
    /// A button went down this frame
    pub pressed: bool,
    pub any_down: bool,
    pub primary_pressed: bool,
    pub primary_down: bool,
    pub secondary_pressed: bool,
    pub secondary_down: bool,
    pub modifiers: Modifiers,
    /// egui's clock, seconds
    pub time: f64,
}

impl Pointer {
    pub fn read(ui: &Ui) -> Self {
        ui.input(|i| Self {
            pos: i.pointer.interact_pos(),
            press_origin: i.pointer.press_origin(),
            pressed: i.pointer.any_pressed(),
            any_down: i.pointer.any_down(),
            primary_pressed: i.pointer.primary_pressed(),
            primary_down: i.pointer.primary_down(),
            secondary_pressed: i.pointer.secondary_pressed(),
            secondary_down: i.pointer.secondary_down(),
            modifiers: i.modifiers,
            time: i.time,
        })
    }

    /// A number for the random shapes: another one every frame
    pub fn seed(&self) -> u64 {
        (self.time * 1000.0) as u64
    }
}

/// The rectangles of the editor.
pub(super) struct Panes {
    pub full: Rect,
    pub toolbar: Rect,
    /// The track list
    pub list: Rect,
    /// The event list (shown or not)
    pub events: Rect,
    pub ruler: Rect,
    pub keys: Rect,
    /// The note area
    pub grid: Rect,
    /// Left of the ruler, above the keys
    pub corner: Rect,
    /// The lanes under the notes, the top one first
    pub lanes: Vec<(LaneView, Rect)>,
    /// Top of the first lane (the editor's bottom without lanes)
    pub lanes_top: f32,
    /// The heights the lanes are drawn with
    pub lane_heights: Vec<f32>,
    /// The borders that drag: which one, where it takes presses, and the top of the pixel
    /// between the two areas it separates
    pub borders: Vec<(Border, Rect, f32)>,
    /// Height under the ruler: the note area and the lanes share it
    pub avail: f32,
}

impl Panes {
    /// The height under the ruler in an editor that fills `full` below `toolbar`.
    pub fn under_ruler(full: Rect, toolbar: Rect) -> f32 {
        (full.bottom() - (toolbar.bottom() + RULER_H)).max(0.0)
    }

    /// Lays the editor out. `lane_heights` are the heights the lanes are drawn with.
    pub fn new(
        full: Rect,
        toolbar: Rect,
        events_shown: bool,
        lane_views: &[LaneView],
        lane_heights: Vec<f32>,
    ) -> Self {
        let body_top = toolbar.bottom();
        let events_w = if events_shown { EVENTS_W } else { 0.0 };
        let side = full.left() + LIST_W + events_w;
        let list = Rect::from_min_max(
            Pos2::new(full.left(), body_top),
            Pos2::new(full.left() + LIST_W - 1.0, full.bottom()),
        );
        let events = Rect::from_min_max(Pos2::new(list.right() + 1.0, body_top), Pos2::new(side - 1.0, full.bottom()));
        let ruler = Rect::from_min_max(
            Pos2::new(side + KEYS_W, body_top),
            Pos2::new(full.right(), body_top + RULER_H),
        );
        let bands = stack_lanes(full.bottom(), &lane_heights);
        let lanes_top = bands.first().map_or(full.bottom(), |b| b.0);
        let lanes = lane_views
            .iter()
            .zip(&bands)
            .enumerate()
            .map(|(k, (v, &(top, bottom)))| {
                // Every lane below the first starts one pixel lower: the gap between them
                let top = if k > 0 { (top + LANE_GAP).min(bottom) } else { top };
                let r = Rect::from_min_max(Pos2::new(side + KEYS_W, top), Pos2::new(full.right(), bottom));
                (*v, r)
            })
            .collect();
        // The borders that drag: above the first lane and between the first two
        let zone_at = |y: f32| {
            Rect::from_min_max(
                Pos2::new(side, y - BORDER_REACH),
                Pos2::new(full.right(), y + BORDER_REACH),
            )
        };
        let mut borders = Vec::new();
        if !bands.is_empty() {
            borders.push((Border::Top, zone_at(lanes_top), lanes_top - LANE_GAP));
        }
        if let Some(&(y, _)) = bands.get(1) {
            borders.push((Border::Between, zone_at(y), y));
        }
        let grid = Rect::from_min_max(
            Pos2::new(side + KEYS_W, ruler.bottom()),
            Pos2::new(full.right(), (lanes_top - LANE_GAP).max(ruler.bottom())),
        );
        let keys = Rect::from_min_max(
            Pos2::new(side, grid.top()),
            Pos2::new(grid.left() - 1.0, grid.bottom()),
        );
        let corner = Rect::from_min_max(
            Pos2::new(side, body_top),
            Pos2::new(keys.right(), ruler.bottom()),
        );
        Self {
            full,
            toolbar,
            list,
            events,
            ruler,
            keys,
            grid,
            corner,
            lanes,
            lanes_top,
            lane_heights,
            borders,
            avail: Self::under_ruler(full, toolbar),
        }
    }

    /// The velocity lane, if it is one of the lanes shown.
    pub fn velocity(&self) -> Option<Rect> {
        self.lanes.iter().find(|(v, _)| *v == LaneView::Velocity).map(|(_, r)| *r)
    }

    /// A press at `p` is on a lane border (not in the lanes or the notes around it).
    pub fn on_border(&self, p: Pos2) -> bool {
        self.borders.iter().any(|(_, zone, _)| zone.contains(p))
    }

    /// `p` is in a controller or bend lane.
    pub fn in_control_lane(&self, p: Pos2) -> bool {
        self.lanes.iter().any(|(v, r)| matches!(v, LaneView::Control(_)) && r.contains(p))
    }
}

/// Where beats and pitches are in the note area. The scroll and zoom of one frame: what
/// the frame changes shows in the next one.
#[derive(Clone, Copy)]
pub(super) struct RollView {
    pub grid: Rect,
    /// Pixels per beat
    pub ppb: f32,
    /// The beat at the left edge
    pub scroll: f64,
    pub scroll_y: f32,
    pub row_h: f32,
}

impl RollView {
    pub fn x_of(&self, beat: f64) -> f32 {
        self.grid.left() + ((beat - self.scroll) as f32) * self.ppb
    }

    pub fn beat_at(&self, x: f32) -> f64 {
        self.scroll + ((x - self.grid.left()) / self.ppb) as f64
    }

    /// Top of the row of `pitch`
    pub fn y_of(&self, pitch: u8) -> f32 {
        self.grid.top() + (127 - pitch as i32) as f32 * self.row_h - self.scroll_y
    }

    /// The pitch of the row at `y`; outside 0..=127 above and below the keys
    pub fn pitch_at(&self, y: f32) -> i32 {
        127 - ((y - self.grid.top() + self.scroll_y) / self.row_h).floor() as i32
    }

    /// The key at `y`
    pub fn key_at(&self, y: f32) -> u8 {
        self.pitch_at(y).clamp(0, 127) as u8
    }

    /// The keys that have a row in view, the lowest first
    pub fn pitches(&self) -> std::ops::RangeInclusive<u8> {
        self.key_at(self.grid.bottom())..=self.key_at(self.grid.top())
    }

    /// Beats the note area shows from left to right
    pub fn beats(&self) -> f64 {
        (self.grid.width() / self.ppb) as f64
    }

    pub fn note_rect(&self, n: &MidiNote) -> Rect {
        let x0 = self.x_of(n.start);
        Rect::from_min_max(
            Pos2::new(x0, self.y_of(n.pitch) + 1.0),
            Pos2::new(
                (x0 + n.length as f32 * self.ppb).max(x0 + 3.0),
                self.y_of(n.pitch) + self.row_h - 1.0,
            ),
        )
    }

    /// The topmost note at `pos` and the part of it there: an end or the body.
    pub fn hit(&self, notes: &[MidiNote], pos: Pos2) -> Option<(usize, Grab)> {
        notes.iter().enumerate().rev().find_map(|(i, n)| {
            let r = self.note_rect(n);
            r.contains(pos).then(|| {
                let ends = r.width() > 10.0;
                let grab = if ends && pos.x > r.right() - 5.0 {
                    Grab::End
                } else if ends && pos.x < r.left() + 4.0 {
                    Grab::Start
                } else {
                    Grab::Body
                };
                (i, grab)
            })
        })
    }

    /// The same beats for the lanes under the notes
    pub fn lanes(&self) -> control_lane::View {
        control_lane::View { left: self.grid.left(), scroll: self.scroll, ppb: self.ppb }
    }
}

/// The note area this frame: where its beats and pitches are, what the pointer does on
/// it, the tool in effect and the grid.
#[derive(Clone, Copy)]
pub(super) struct NoteArea<'a> {
    pub view: RollView,
    pub ptr: Pointer,
    pub resp: &'a Response,
    /// The tool in effect (Alt swaps select and pen for a moment)
    pub tool: Tool,
    /// The grid step, beats
    pub grid_len: f64,
    /// The step notes snap to; None while they move freely
    pub snap: Option<f64>,
    /// Snap is on (N), whatever Shift and Ctrl say for the moment
    pub snap_on: bool,
}

impl NoteArea<'_> {
    /// `beat` on the grid line next to it while snap is on
    pub fn on_grid(&self, beat: f64) -> f64 {
        if self.snap_on {
            (beat / self.grid_len).round() * self.grid_len
        } else {
            beat
        }
    }
}
