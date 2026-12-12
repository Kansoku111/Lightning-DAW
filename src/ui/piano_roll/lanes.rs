//! The lanes under the notes: how tall they are drawn, what dragging a border does, and
//! the heads that pick what each lane shows.

use super::view::Panes;
use super::{EditorState, RollPalette, LANE_GAP, MIN_GRID_H, MIN_LANE_H, VEL_H};
use crate::model::controls::Lane;
use crate::ui::control_lane::LaneView;
use egui::{Align, CornerRadius, Layout, Painter, Pos2, Rect, RichText, Ui, UiBuilder, Vec2};

/// A line between the note area and the lanes, or between the first two lanes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(super) enum Border {
    /// The note area and the first lane
    Top,
    /// The first lane and the second
    Between,
}

/// A lane border being dragged: where the pointer pressed and the heights drawn then.
pub(super) struct LaneDrag {
    pub(super) border: Border,
    pub(super) press_y: f32,
    pub(super) start: Vec<f32>,
    /// The heights follow the pointer once it has moved (a click changes nothing)
    pub(super) moved: bool,
}

/// Picks what lane `k` shows; a second lane can be opened or closed. `heights` are the
/// lanes' heights, in the same order.
fn lane_menu(ui: &mut Ui, lanes: &mut Vec<LaneView>, heights: &mut Vec<f32>, k: usize) {
    let pick = |ui: &mut Ui, lanes: &mut Vec<LaneView>, view: LaneView, text: String| {
        if ui.selectable_label(lanes[k] == view, text).clicked() {
            // Shown in the other lane already: they change places
            if let Some(other) = lanes.iter().position(|v| *v == view) {
                lanes.swap(k, other);
            } else {
                lanes[k] = view;
            }
            ui.close_menu();
        }
    };
    pick(ui, lanes, LaneView::Velocity, "ベロシティ".into());
    pick(ui, lanes, LaneView::Control(Lane::Bend), Lane::Bend.name());
    for n in [1, 11, 7, 10, 64] {
        pick(ui, lanes, LaneView::Control(Lane::Cc(n)), Lane::Cc(n).name());
    }
    ui.menu_button("CC", |ui| {
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for n in 0..128u8 {
                pick(ui, lanes, LaneView::Control(Lane::Cc(n)), Lane::Cc(n).name());
            }
        });
    });
    ui.separator();
    if lanes.len() < 2 {
        if ui.button("段を足す").clicked() {
            let next = if lanes[0] == LaneView::Velocity {
                LaneView::Control(Lane::Bend)
            } else {
                LaneView::Velocity
            };
            lanes.push(next);
            heights.resize(lanes.len(), VEL_H);
            ui.close_menu();
        }
    } else if ui.button("この段を閉じる").clicked() {
        lanes.remove(k);
        if k < heights.len() {
            heights.remove(k);
        }
        ui.close_menu();
    }
}

/// Left of the lanes: what each lane shows, picked from a menu.
pub(super) fn lane_heads(ui: &mut Ui, painter: &Painter, st: &mut EditorState, panes: &Panes, pal: &RollPalette) {
    let Panes { full, keys, lanes_top, .. } = *panes;
    let side = keys.left();
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(side, lanes_top),
            Pos2::new(keys.right(), full.bottom()),
        ),
        CornerRadius::ZERO,
        pal.chrome,
    );
    for (k, (shown, r)) in panes.lanes.iter().enumerate() {
        let head = Rect::from_min_max(Pos2::new(side, r.top()), Pos2::new(keys.right(), r.bottom()))
            .shrink(3.0);
        // A lane too short for its button has nothing to pick
        if !head.is_positive() {
            continue;
        }
        let mut hu = ui.new_child(
            UiBuilder::new()
                .max_rect(head)
                .layout(Layout::top_down(Align::Center)),
        );
        egui::menu::menu_custom_button(
            &mut hu,
            egui::Button::new(RichText::new(shown.short()).size(10.0)).min_size(Vec2::new(38.0, 16.0)),
            |ui| lane_menu(ui, &mut st.lanes, &mut st.lane_heights, k),
        );
    }
}

/// The height the lanes may take in a panel `avail` high: what is left once the note
/// area has `MIN_GRID_H` and the pixel above the lanes.
pub(super) fn lane_room(avail: f32) -> f32 {
    (avail - MIN_GRID_H - LANE_GAP).max(0.0)
}

/// `v` within `lo..=hi`. Never panics: a `hi` below `lo` gives `lo`.
pub(super) fn clamp_span(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi.max(lo))
}

/// The heights the lanes are drawn with in a panel `avail` high. The stored heights are
/// not changed here: while they fit they are drawn as they are; when they do not, each
/// lane gives up the same share of what it has above the minimum.
pub(super) fn fit_lanes(heights: &[f32], avail: f32) -> Vec<f32> {
    let heights: Vec<f32> = heights.iter().map(|h| h.max(MIN_LANE_H)).collect();
    let room = lane_room(avail);
    let want: f32 = heights.iter().sum();
    if heights.is_empty() || want <= room {
        return heights;
    }
    // The minimum gives way only where the panel cannot hold every lane at it
    let n = heights.len() as f32;
    let floor = MIN_LANE_H.min(room / n);
    let spare: f32 = heights.iter().map(|h| h - floor).sum();
    let share = if spare > 0.0 {
        ((room - floor * n) / spare).clamp(0.0, 1.0)
    } else {
        0.0
    };
    heights.iter().map(|h| floor + (h - floor) * share).collect()
}

/// The (top, bottom) edge of each lane when the lanes are stacked up from `bottom`; the
/// first lane is the top one.
pub(super) fn stack_lanes(bottom: f32, heights: &[f32]) -> Vec<(f32, f32)> {
    let mut edges = Vec::with_capacity(heights.len());
    let mut y = bottom;
    for h in heights.iter().rev() {
        edges.push((y - h, y));
        y -= h;
    }
    edges.reverse();
    edges
}

/// The range the first lane may take while the top border moves: from the minimum (or
/// its own height, if that is less) up to what the note area leaves beside the other lanes.
pub(super) fn top_range(start: &[f32], avail: f32) -> (f32, f32) {
    let first = start.first().copied().unwrap_or(MIN_LANE_H);
    let rest: f32 = start.iter().skip(1).sum();
    let lo = MIN_LANE_H.min(first);
    (lo, (lane_room(avail) - rest).max(lo))
}

/// The heights after dragging `border` by `dy` pixels (positive is down) from `start`.
/// Dragging the top border up makes the first lane taller; dragging the border between
/// the first two lanes trades height between them and keeps their total.
pub(super) fn drag_lanes(border: Border, start: &[f32], dy: f32, avail: f32) -> Vec<f32> {
    let mut out = start.to_vec();
    match border {
        Border::Top => {
            if let Some(first) = out.first_mut() {
                let (lo, hi) = top_range(start, avail);
                *first = clamp_span(start[0] - dy, lo, hi);
            }
        }
        Border::Between => {
            if start.len() >= 2 {
                let total = start[0] + start[1];
                // Both lanes keep the minimum, unless the two together cannot hold it
                let lo = MIN_LANE_H.min(total / 2.0);
                let first = clamp_span(start[0] + dy, lo, total - lo);
                out[0] = first;
                out[1] = total - first;
            }
        }
    }
    out
}

/// The heights after a double click on `border`: the lanes it separates go back to the
/// default height.
pub(super) fn reset_lanes(border: Border, start: &[f32], avail: f32) -> Vec<f32> {
    let mut out = start.to_vec();
    match border {
        Border::Top => {
            if let Some(first) = out.first_mut() {
                let (lo, hi) = top_range(start, avail);
                *first = clamp_span(VEL_H, lo, hi);
            }
        }
        Border::Between => {
            if out.len() >= 2 {
                out[0] = VEL_H;
                out[1] = VEL_H;
            }
        }
    }
    out
}
