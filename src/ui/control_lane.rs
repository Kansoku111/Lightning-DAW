//! Domino's event graph under the piano roll: controller and pitch bend values
//! of the track, drawn with the pen, picked and moved with the select tool,
//! wiped with the eraser.

use crate::model::controls::{self, bend_from_semitones, bend_semitones, Control, Lane, Shape};
use crate::model::event_list::eval;
use crate::theme::mix_color;
use crate::ui::{EditCmd, Tool};
use egui::{Align2, Color32, CornerRadius, FontId, Id, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui};

/// Semitones a full pitch bend goes either way (the usual synth setting).
pub const BEND_RANGE: f64 = 2.0;

/// What a lane under the notes shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LaneView {
    Velocity,
    Control(Lane),
}

impl LaneView {
    pub fn short(self) -> String {
        match self {
            LaneView::Velocity => "Vel".into(),
            LaneView::Control(lane) => lane.short(),
        }
    }
}

#[derive(Default)]
pub struct CtlState {
    /// Indices into the track's control list
    pub selected: Vec<usize>,
    /// A control lane was clicked last: the edit keys work on its points
    pub focused: bool,
    gesture: Option<Gesture>,
    typing: Option<Typing>,
    clipboard: Vec<Control>,
    /// The selected points while the list is rebuilt from the parts
    parked: Vec<Control>,
}

impl CtlState {
    /// Another track or song: nothing picked (the clipboard stays).
    pub fn reset(&mut self) {
        self.selected.clear();
        self.parked.clear();
        self.gesture = None;
        self.typing = None;
        self.focused = false;
    }

    /// Before the list goes back into the parts: remember the picked points.
    pub fn park(&mut self, ctls: &[Control]) {
        self.parked = self.selected.iter().filter_map(|&i| ctls.get(i).copied()).collect();
    }

    /// The list was rebuilt: pick the same points again.
    pub fn unpark(&mut self, ctls: &[Control]) {
        let mut used = vec![false; ctls.len()];
        self.selected = std::mem::take(&mut self.parked)
            .iter()
            .filter_map(|p| {
                let i = (0..ctls.len()).find(|&i| !used[i] && ctls[i] == *p)?;
                used[i] = true;
                Some(i)
            })
            .collect();
    }
}

struct Gesture {
    lane: Lane,
    kind: Kind,
    origin: Pos2,
    /// (beat, value) at the press and last frame
    from: (f64, f64),
    last: (f64, f64),
    orig: Vec<Control>,
    seed: u64,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Draw,
    Move,
    Rubber,
    Erase,
}

struct Typing {
    lane: Lane,
    text: String,
    at: Pos2,
    fresh: bool,
}

/// Where song positions are on screen.
#[derive(Clone, Copy)]
pub struct View {
    pub left: f32,
    pub scroll: f64,
    pub ppb: f32,
}

impl View {
    fn x(&self, beat: f64) -> f32 {
        self.left + ((beat - self.scroll) as f32) * self.ppb
    }

    fn beat(&self, x: f32) -> f64 {
        self.scroll + ((x - self.left) / self.ppb) as f64
    }
}

pub struct LaneInput {
    pub tool: Tool,
    pub shape: Shape,
    /// Distance of drawn points, beats
    pub step: f64,
    pub color: Color32,
    pub view: View,
    pub modifiers: Modifiers,
    pub seed: u64,
    /// The roll's colors, so these lanes match the velocity lane
    pub pal: super::piano_roll::RollPalette,
}

fn value_y(lane: Lane, rect: Rect, value: f64) -> f32 {
    let (lo, hi) = lane.range();
    rect.bottom() - 3.0 - (rect.height() - 6.0) * ((value - lo as f64) / (hi - lo) as f64) as f32
}

fn y_value(lane: Lane, rect: Rect, y: f32) -> f64 {
    let (lo, hi) = lane.range();
    let t = ((rect.bottom() - 3.0 - y) / (rect.height() - 6.0)).clamp(0.0, 1.0) as f64;
    (lo as f64 + t * (hi - lo) as f64).round()
}

/// The value as typed and shown: pitch bend in semitones.
fn shown(lane: Lane, value: i32) -> String {
    match lane {
        Lane::Bend => format!("{:+.2}", bend_semitones(value, BEND_RANGE)),
        Lane::Cc(_) => value.to_string(),
    }
}

fn typed(lane: Lane, text: &str, value: i32) -> Option<i32> {
    let (lo, hi) = lane.range();
    match lane {
        Lane::Bend => {
            let semis = eval(text, bend_semitones(value, BEND_RANGE))?;
            Some(bend_from_semitones(semis, BEND_RANGE))
        }
        Lane::Cc(_) => Some((eval(text, value as f64)?.round() as i32).clamp(lo, hi)),
    }
}

/// One lane of controller values. `ctls` are the track's, in song positions.
pub fn control_lane(
    ui: &mut Ui,
    st: &mut CtlState,
    ctls: &mut Vec<Control>,
    lane: Lane,
    rect: Rect,
    inp: &LaneInput,
) {
    let view = inp.view;
    let resp = ui.interact(rect, Id::new(("pr_lane", lane)), Sense::click_and_drag());
    let (ptr, primary_pressed, primary_down) = ui.input(|i| {
        (i.pointer.interact_pos(), i.pointer.primary_pressed(), i.pointer.primary_down())
    });
    st.selected.retain(|&i| i < ctls.len());
    let snap = |b: f64| if inp.step > 0.0 { (b / inp.step).round() * inp.step } else { b };
    let here = ptr.map(|p| (snap(view.beat(p.x)).max(0.0), y_value(lane, rect, p.y)));
    // The point under the pointer
    let hit = ptr.and_then(|p| {
        ctls.iter()
            .enumerate()
            .filter(|(_, c)| c.lane == lane)
            .map(|(i, c)| {
                let d = (view.x(c.beat) - p.x).abs() + 0.5 * (value_y(lane, rect, c.value as f64) - p.y).abs();
                (i, d)
            })
            .filter(|(_, d)| *d < 8.0)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    });

    if primary_pressed && resp.is_pointer_button_down_on() && st.gesture.is_none() {
        if let (Some(p), Some(h)) = (ptr, here) {
            let kind = match inp.tool {
                Tool::Pen => Some(Kind::Draw),
                Tool::Arrow => Some(match hit {
                    Some(i) => {
                        if inp.modifiers.command {
                            match st.selected.iter().position(|&s| s == i) {
                                Some(k) => {
                                    st.selected.remove(k);
                                }
                                None => st.selected.push(i),
                            }
                        } else if !st.selected.contains(&i) {
                            st.selected = vec![i];
                        }
                        Kind::Move
                    }
                    None => {
                        if !inp.modifiers.command {
                            st.selected.clear();
                        }
                        Kind::Rubber
                    }
                }),
                Tool::Eraser => Some(Kind::Erase),
                _ => None,
            };
            if let Some(kind) = kind {
                if matches!(kind, Kind::Draw | Kind::Erase) {
                    st.selected.clear();
                }
                // Moving starts from the point's own place
                let from = match (kind, hit) {
                    (Kind::Move, Some(i)) => (ctls[i].beat, ctls[i].value as f64),
                    _ => h,
                };
                let orig = ctls.clone();
                st.gesture = Some(Gesture { lane, kind, origin: p, from, last: from, orig, seed: inp.seed });
            }
        }
    }
    if resp.double_clicked() && inp.tool == Tool::Arrow {
        if let Some(i) = hit {
            if !st.selected.contains(&i) {
                st.selected = vec![i];
            }
            let at = Pos2::new(view.x(ctls[i].beat), value_y(lane, rect, ctls[i].value as f64));
            st.typing = Some(Typing { lane, text: shown(lane, ctls[i].value), at, fresh: true });
        }
    }

    // The running gesture
    let mut rubber = None;
    if let Some(g) = st.gesture.as_mut().filter(|g| g.lane == lane) {
        if let (Some(p), Some(h)) = (ptr, here) {
            match g.kind {
                Kind::Draw => {
                    let shape = if inp.modifiers.shift {
                        Shape::Line
                    } else if inp.modifiers.command {
                        Shape::Slow
                    } else {
                        inp.shape
                    };
                    let a = if shape == Shape::Free {
                        g.last
                    } else {
                        ctls.clone_from(&g.orig);
                        g.from
                    };
                    let new = controls::stroke(lane, shape, a, h, inp.step, g.seed);
                    controls::replace(ctls, lane, a.0.min(h.0), a.0.max(h.0), new);
                }
                Kind::Move => {
                    let (lo, hi) = lane.range();
                    let db = if inp.modifiers.shift {
                        view.beat(p.x) - view.beat(g.origin.x)
                    } else {
                        snap(view.beat(p.x) - view.beat(g.origin.x))
                    };
                    let dv = y_value(lane, rect, p.y) - y_value(lane, rect, g.origin.y);
                    for &i in &st.selected {
                        if let (Some(c), Some(o)) = (ctls.get_mut(i), g.orig.get(i)) {
                            c.beat = (o.beat + db).max(0.0);
                            c.value = (o.value + dv as i32).clamp(lo, hi);
                        }
                    }
                }
                Kind::Rubber => {
                    rubber = Some(Rect::from_two_pos(g.origin, p));
                }
                Kind::Erase => {
                    let reach = 4.0 / view.ppb as f64;
                    let (a, b) = (view.beat(g.origin.x).min(view.beat(p.x)), view.beat(g.origin.x).max(view.beat(p.x)));
                    ctls.retain(|c| c.lane != lane || c.beat < a - reach || c.beat > b + reach);
                }
            }
            g.last = h;
        }
        if !primary_down {
            if let (Kind::Rubber, Some(p)) = (g.kind, ptr) {
                let r = Rect::from_two_pos(g.origin, p);
                for (i, c) in ctls.iter().enumerate() {
                    let at = Pos2::new(view.x(c.beat), value_y(lane, rect, c.value as f64));
                    if c.lane == lane && r.expand(2.0).contains(at) && !st.selected.contains(&i) {
                        st.selected.push(i);
                    }
                }
            }
            st.gesture = None;
        }
    }

    // ---- Painting ----
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::ZERO, inp.pal.lane_bg);
    if lane == Lane::Bend {
        let y = value_y(lane, rect, 0.0);
        p.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(1.0_f32, inp.pal.lane_mid));
    }
    let mut order: Vec<usize> = (0..ctls.len()).filter(|&i| ctls[i].lane == lane).collect();
    order.sort_by(|&a, &b| ctls[a].beat.total_cmp(&ctls[b].beat));
    let line = Stroke::new(1.0_f32, inp.color.gamma_multiply(0.7));
    for (k, &i) in order.iter().enumerate() {
        let c = ctls[i];
        let x = view.x(c.beat);
        let next_x = order.get(k + 1).map_or(rect.right(), |&j| view.x(ctls[j].beat));
        if next_x < rect.left() || x > rect.right() {
            continue;
        }
        let y = value_y(lane, rect, c.value as f64);
        p.line_segment([Pos2::new(x, y), Pos2::new(next_x, y)], line);
        if let Some(&j) = order.get(k + 1) {
            let ny = value_y(lane, rect, ctls[j].value as f64);
            p.line_segment([Pos2::new(next_x, y), Pos2::new(next_x, ny)], line);
        }
        let selected = st.selected.contains(&i);
        let col = if selected { mix_color(inp.color, Color32::WHITE, 0.5) } else { inp.color };
        p.circle_filled(Pos2::new(x, y), if selected { 3.0 } else { 2.2 }, col);
    }
    if let Some(r) = rubber {
        p.rect_stroke(r, CornerRadius::ZERO, Stroke::new(1.0_f32, inp.pal.text_dim), StrokeKind::Inside);
    }
    // The value under the pointer while drawing or moving
    let busy = st.gesture.as_ref().is_some_and(|g| g.lane == lane && matches!(g.kind, Kind::Draw | Kind::Move));
    if let (true, Some(h)) = (busy || resp.hovered(), here) {
        let value = match (&st.gesture, st.selected.first()) {
            (Some(g), Some(&i)) if g.kind == Kind::Move => ctls.get(i).map_or(h.1 as i32, |c| c.value),
            _ => h.1 as i32,
        };
        p.text(
            rect.left_top() + egui::vec2(4.0, 2.0),
            Align2::LEFT_TOP,
            shown(lane, value),
            FontId::monospace(9.5),
            inp.pal.text_dim,
        );
    }

    // Typing a value for the selected points
    let mut close = false;
    if let Some(t) = st.typing.as_mut().filter(|t| t.lane == lane) {
        let area = egui::Area::new(Id::new(("pr_lane_typing", lane)))
            .order(egui::Order::Foreground)
            .fixed_pos(t.at + egui::vec2(6.0, -10.0))
            .show(ui.ctx(), |ui| {
                egui::Frame::popup(ui.style()).inner_margin(2.0).show(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut t.text).desired_width(56.0).font(FontId::monospace(10.5)))
                })
            });
        let edit = area.inner.inner;
        if std::mem::take(&mut t.fresh) {
            edit.request_focus();
        } else if edit.lost_focus() {
            close = true;
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                for &i in &st.selected {
                    if let Some(c) = ctls.get_mut(i).filter(|c| c.lane == lane) {
                        if let Some(v) = typed(lane, &t.text, c.value) {
                            c.value = v;
                        }
                    }
                }
            }
        }
    }
    if close {
        st.typing = None;
    }
}

/// Edit keys on the selected points. `lanes` are those shown, `at` the song
/// cursor. False for commands that are not about points.
pub fn edit(st: &mut CtlState, ctls: &mut Vec<Control>, cmd: EditCmd, lanes: &[Lane], at: f64, grid: f64) -> bool {
    st.selected.retain(|&i| i < ctls.len());
    let picked: Vec<Control> = st.selected.iter().map(|&i| ctls[i]).collect();
    let first = picked.iter().map(|c| c.beat).fold(f64::INFINITY, f64::min);
    let remove = |ctls: &mut Vec<Control>, sel: &[usize]| {
        let mut k = 0;
        ctls.retain(|_| {
            k += 1;
            !sel.contains(&(k - 1))
        });
    };
    match cmd {
        EditCmd::Copy | EditCmd::Cut => {
            if picked.is_empty() {
                return true;
            }
            st.clipboard = picked.iter().map(|c| Control { beat: c.beat - first, ..*c }).collect();
            if cmd == EditCmd::Cut {
                remove(ctls, &st.selected);
                st.selected.clear();
            }
        }
        EditCmd::Paste | EditCmd::PasteOriginal => {
            let base = ctls.len();
            let at = (at / grid).round() * grid;
            ctls.extend(st.clipboard.iter().map(|c| Control { beat: c.beat + at, ..*c }));
            st.selected = (base..ctls.len()).collect();
        }
        EditCmd::Duplicate | EditCmd::DuplicateShared | EditCmd::DuplicateInsert => {
            if picked.is_empty() {
                return true;
            }
            let last = picked.iter().map(|c| c.beat).fold(f64::NEG_INFINITY, f64::max);
            let span = ((last - first) / grid).floor().max(0.0) * grid + grid;
            let base = ctls.len();
            ctls.extend(picked.iter().map(|c| Control { beat: c.beat + span, ..*c }));
            st.selected = (base..ctls.len()).collect();
        }
        EditCmd::Delete => {
            remove(ctls, &st.selected);
            st.selected.clear();
        }
        EditCmd::SelectAll => {
            st.selected = (0..ctls.len()).filter(|&i| lanes.contains(&ctls[i].lane)).collect();
        }
        EditCmd::DeselectAll => st.selected.clear(),
        _ => return false,
    }
    true
}

/// A small picture of a drawing shape.
pub fn paint_shape(p: &egui::Painter, rect: Rect, shape: Shape, col: Color32) {
    let r = rect.shrink2(egui::vec2(5.0, 4.0));
    let points: Vec<Pos2> = (0..=12)
        .map(|k| {
            let t = k as f64 / 12.0;
            let v = match shape {
                Shape::Free => 0.5 + 0.4 * (t * std::f64::consts::TAU * 1.5).sin(),
                Shape::Random => shape.at(t, k as u64 * 7 + 3),
                _ => shape.at(t, 0),
            };
            Pos2::new(r.left() + r.width() * t as f32, r.bottom() - r.height() * v as f32)
        })
        .collect();
    p.add(egui::Shape::line(points, Stroke::new(1.4_f32, col)));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(lane: Lane, beat: f64, value: i32) -> Control {
        Control { lane, beat, value }
    }

    #[test]
    fn edit_keys_on_points() {
        let mut st = CtlState::default();
        let mut ctls = vec![c(Lane::Cc(1), 1.0, 10), c(Lane::Bend, 1.5, 0), c(Lane::Cc(1), 2.0, 20)];
        let lanes = [Lane::Cc(1)];
        assert!(edit(&mut st, &mut ctls, EditCmd::SelectAll, &lanes, 0.0, 0.25));
        assert_eq!(st.selected, vec![0, 2]);
        edit(&mut st, &mut ctls, EditCmd::Copy, &lanes, 0.0, 0.25);
        edit(&mut st, &mut ctls, EditCmd::Paste, &lanes, 8.1, 0.25);
        assert_eq!(&ctls[3..], &[c(Lane::Cc(1), 8.0, 10), c(Lane::Cc(1), 9.0, 20)]);
        assert_eq!(st.selected, vec![3, 4]);
        edit(&mut st, &mut ctls, EditCmd::Duplicate, &lanes, 0.0, 1.0);
        assert_eq!(&ctls[5..], &[c(Lane::Cc(1), 10.0, 10), c(Lane::Cc(1), 11.0, 20)]);
        edit(&mut st, &mut ctls, EditCmd::Delete, &lanes, 0.0, 1.0);
        assert_eq!(ctls.len(), 5);
        assert!(!edit(&mut st, &mut ctls, EditCmd::Merge, &lanes, 0.0, 1.0));
    }

    #[test]
    fn bend_is_typed_in_semitones() {
        assert_eq!(shown(Lane::Bend, 4096), "+1.00");
        assert_eq!(typed(Lane::Bend, "-2", 0), Some(-8192));
        assert_eq!(typed(Lane::Bend, "@+1", 0), Some(4096));
        assert_eq!(typed(Lane::Cc(1), "@*2", 100), Some(127));
        assert_eq!(typed(Lane::Cc(1), "x", 100), None);
    }
}
