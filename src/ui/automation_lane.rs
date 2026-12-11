//! Automation on the arrangement (A): each track's envelope over its events, the
//! points edited with the mouse, the Transform box and the choosers in the track
//! column.

use crate::model::automation::{
    insert_point, value_at, AutoMode, ParamTarget, Point, Transform,
};
use crate::model::session::{InsertId, Session, Track, TrackId};
use crate::theme::S1Colors;
use crate::ui::UiAction;
use egui::{
    Color32, CursorIcon, FontId, Id, Pos2, Rect, RichText, Sense, Shape, Stroke, StrokeKind, Ui,
    Vec2,
};
use std::collections::HashMap;

/// How close the pointer has to be to take hold of the line or a point
const REACH: f32 = 7.0;

#[derive(Default)]
pub struct LaneState {
    /// Envelopes are on show (and edited) instead of only the events
    pub show: bool,
    /// Which envelope each track shows (the volume until another is picked)
    pub shown: HashMap<TrackId, ParamTarget>,
    /// The point that was clicked (Delete removes it)
    pub selected: Option<(TrackId, ParamTarget, usize)>,
    drag: Option<PointDrag>,
    /// The point whose context menu is open
    menu: Option<(TrackId, ParamTarget, usize)>,
    transform: Option<TransformBox>,
}

struct PointDrag {
    track: TrackId,
    target: ParamTarget,
    /// The envelope without the point being dragged
    others: Vec<Point>,
    /// The envelope as it was (Esc)
    before: Vec<Point>,
}

struct TransformBox {
    track: TrackId,
    target: ParamTarget,
    /// What the box reshapes
    base: Vec<Point>,
    /// The envelope's points when the box was opened (Esc)
    before: Vec<Point>,
    shape: Transform,
    handle: Option<Handle>,
}

#[derive(Clone, Copy, PartialEq)]
enum Handle {
    /// An edge of the lane map: top or bottom, left end / right end / both
    Edge { top: bool, end: Option<usize> },
    /// The left or right side, in time
    Side(usize),
}

impl LaneState {
    pub fn target(&self, track: &Track) -> ParamTarget {
        self.shown
            .get(&track.id)
            .copied()
            .filter(|t| !matches!(t, ParamTarget::Plugin { .. }) || track.envelope(*t).is_some())
            .unwrap_or(ParamTarget::Volume)
    }

    /// Esc: gives up a drag or the Transform box. False when there was neither.
    pub fn cancel(&mut self, session: &mut Session) -> bool {
        if let Some(d) = self.drag.take() {
            restore(session, d.track, d.target, d.before);
            return true;
        }
        if let Some(b) = self.transform.take() {
            restore(session, b.track, b.target, b.before);
            return true;
        }
        false
    }

    /// Delete with a point selected.
    pub fn delete_selected(&mut self, session: &mut Session) -> bool {
        let Some((track, target, index)) = self.selected.take() else {
            return false;
        };
        let Some(t) = session.find_track_mut(track) else {
            return false;
        };
        let Some(e) = t.envelope_mut(target).filter(|e| index < e.points.len()) else {
            return false;
        };
        e.points.remove(index);
        if e.points.is_empty() {
            t.automation.retain(|e| e.target != target);
        }
        true
    }

    /// Transform Range: a box over `start..end` of the envelope on show.
    pub fn begin_transform(
        &mut self,
        session: &Session,
        track: TrackId,
        start: f64,
        end: f64,
    ) -> bool {
        let Some(t) = session.find_track(track) else {
            return false;
        };
        let target = self.target(t);
        // Without points the fader's value is the line
        let before = t.envelope(target).map(|e| e.points.clone());
        let before = before.unwrap_or_default();
        let base = match t.lane_value(target) {
            _ if !before.is_empty() => before.clone(),
            Some(value) => vec![Point { beat: 0.0, value }],
            None => return false,
        };
        self.transform = Some(TransformBox {
            track,
            target,
            base,
            before,
            shape: Transform::new(start, end),
            handle: None,
        });
        true
    }
}

fn restore(session: &mut Session, track: TrackId, target: ParamTarget, points: Vec<Point>) {
    let Some(t) = session.find_track_mut(track) else {
        return;
    };
    if points.is_empty() {
        t.automation.retain(|e| e.target != target);
    } else if let Some(e) = t.envelope_mut(target) {
        e.points = points;
    }
}

/// Where the lanes are and how time maps onto them.
pub struct LaneView<'a> {
    /// (track index, the lane of that track, its box in the track column)
    pub rows: Vec<(usize, Rect, Rect)>,
    pub lanes: Rect,
    pub x_of: &'a dyn Fn(f64) -> f32,
    pub beat_at: &'a dyn Fn(f32) -> f64,
    pub snap: &'a dyn Fn(f64) -> f64,
    /// The pointer edits envelopes (the arrow tool)
    pub editing: bool,
    /// Automatable parameters of a loaded plugin
    pub parameters: &'a dyn Fn(InsertId) -> Vec<(u32, String)>,
}

fn y_of(lane: Rect, value: f32) -> f32 {
    lane.bottom() - 3.0 - value.clamp(0.0, 1.0) * (lane.height() - 6.0)
}

fn value_of(lane: Rect, y: f32) -> f32 {
    ((lane.bottom() - 3.0 - y) / (lane.height() - 6.0).max(1.0)).clamp(0.0, 1.0)
}

/// The envelopes over the lanes, and editing them.
pub fn draw_lanes(ui: &mut Ui, session: &mut Session, st: &mut LaneState, view: &LaneView<'_>) {
    if !st.show {
        st.selected = None;
        st.menu = None;
        st.drag = None;
        st.transform = None;
        return;
    }
    for &(ti, lane, _) in &view.rows {
        let target = st.target(&session.tracks[ti]);
        if lane.intersect(view.lanes).height() <= 0.0 {
            continue;
        }
        draw_envelope(ui, &session.tracks[ti], st, target, lane, view);
        if view.editing && st.transform.is_none() {
            edit_points(ui, &mut session.tracks[ti], st, target, lane, view);
        }
    }
    transform_box(ui, session, st, view);
    if !ui.input(|i| i.pointer.primary_down()) {
        st.drag = None;
    }
}

/// The choosers in the track column (after the track boxes are painted).
pub fn draw_choosers(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut LaneState,
    view: &LaneView<'_>,
    actions: &mut Vec<UiAction>,
) {
    if !st.show {
        return;
    }
    for &(ti, _, head) in &view.rows {
        let target = st.target(&session.tracks[ti]);
        draw_chooser(ui, &mut session.tracks[ti], st, target, head, view, actions);
    }
}

fn draw_envelope(
    ui: &Ui,
    track: &Track,
    st: &LaneState,
    target: ParamTarget,
    lane: Rect,
    view: &LaneView<'_>,
) {
    let p = ui.painter().with_clip_rect(lane.intersect(view.lanes));
    p.rect_filled(lane, 0.0, Color32::from_black_alpha(60));
    let color = if track.auto_mode == AutoMode::Off {
        Color32::from_gray(130)
    } else {
        crate::theme::skin(Color32::from_rgb(110, 222, 248), Color32::from_rgb(255, 214, 0))
    };
    let points = track.envelope(target).map(|e| e.points.as_slice());
    let points = points.unwrap_or_default();
    let at = |q: &Point| Pos2::new((view.x_of)(q.beat), y_of(lane, q.value));
    let mut line = Vec::with_capacity(points.len() + 2);
    match (points.first(), points.last()) {
        (Some(first), Some(last)) => {
            line.push(Pos2::new(lane.left(), y_of(lane, first.value)));
            line.extend(points.iter().map(at));
            line.push(Pos2::new(lane.right(), y_of(lane, last.value)));
        }
        _ => {
            let Some(value) = track.lane_value(target) else {
                return;
            };
            let y = y_of(lane, value);
            line.push(Pos2::new(lane.left(), y));
            line.push(Pos2::new(lane.right(), y));
        }
    }
    p.add(Shape::line(line, Stroke::new(1.5_f32, color)));
    for (i, q) in points.iter().enumerate() {
        let selected = st.selected == Some((track.id, target, i));
        let c = at(q);
        if c.x < lane.left() - 4.0 || c.x > lane.right() + 4.0 {
            continue;
        }
        p.circle(
            c,
            if selected { 4.0 } else { 3.0 },
            if selected { Color32::WHITE } else { color },
            Stroke::new(1.0_f32, Color32::BLACK),
        );
    }
}

fn edit_points(
    ui: &mut Ui,
    track: &mut Track,
    st: &mut LaneState,
    target: ParamTarget,
    lane: Rect,
    view: &LaneView<'_>,
) {
    let visible = lane.intersect(view.lanes);
    let id = track.id;
    let dragging = st
        .drag
        .as_ref()
        .is_some_and(|d| d.track == id && d.target == target);
    let menu = st.menu.filter(|m| m.0 == id && m.1 == target);
    let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.hover_pos()));
    let Some(pointer) = pointer.filter(|p| dragging || menu.is_some() || visible.contains(*p))
    else {
        return;
    };
    // Only near the line, so the events keep the rest of the lane
    let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
    let points = track.envelope(target).map(|e| e.points.clone());
    let points = points.unwrap_or_default();
    let nearest = |at: Pos2| {
        points
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let c = Pos2::new((view.x_of)(q.beat), y_of(lane, q.value));
                (i, c.distance(at))
            })
            .filter(|&(_, d)| d <= REACH)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(i, _)| i)
    };
    let on_line = |at: Pos2| {
        let value = value_at(&points, (view.beat_at)(at.x)).or_else(|| track.lane_value(target));
        value.is_some_and(|v| (y_of(lane, v) - at.y).abs() <= REACH)
    };
    let near = nearest(origin).is_some() || on_line(origin);
    if !dragging && menu.is_none() && !near {
        return;
    }
    // With the pointer away in the menu, the point it belongs to holds it open
    let anchor = menu
        .filter(|_| !near)
        .and_then(|m| points.get(m.2))
        .map_or(pointer, |q| {
            Pos2::new((view.x_of)(q.beat), y_of(lane, q.value))
        });
    let resp = ui.interact(
        Rect::from_center_size(anchor, Vec2::splat(REACH * 2.0)),
        Id::new(("automation", id)),
        Sense::click_and_drag(),
    );
    if resp.hovered() || dragging {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let beat_of = |x: f32| (view.snap)((view.beat_at)(x)).max(0.0);
    if resp.double_clicked() {
        if let Some(index) = nearest(pointer) {
            remove_point(track, target, index);
            st.selected = None;
            return;
        }
    }
    if resp.secondary_clicked() {
        st.menu = nearest(pointer).map(|index| (id, target, index));
        st.selected = st.menu;
    }
    let started = resp.drag_started_by(egui::PointerButton::Primary);
    if (started || resp.clicked()) && st.drag.is_none() {
        let at = if started { origin } else { pointer };
        let before = points.clone();
        let mut others = points.clone();
        match nearest(at) {
            Some(index) => {
                st.selected = Some((id, target, index));
                others.remove(index);
            }
            None => {
                let e = track.ensure_envelope(target, "");
                let index = insert_point(&mut e.points, beat_of(at.x), value_of(lane, at.y));
                st.selected = Some((id, target, index));
            }
        }
        // Drawing automation turns it on
        if track.auto_mode == AutoMode::Off {
            track.auto_mode = AutoMode::Read;
        }
        if started {
            st.drag = Some(PointDrag {
                track: id,
                target,
                others,
                before,
            });
        }
    }
    if let Some(d) = &st.drag {
        if resp.dragged() && d.track == id && d.target == target {
            let mut moved = d.others.clone();
            let index = insert_point(&mut moved, beat_of(pointer.x), value_of(lane, pointer.y));
            track.ensure_envelope(target, "").points = moved;
            st.selected = Some((id, target, index));
        }
    }
    if let Some((_, _, index)) = st.menu.filter(|m| m.0 == id && m.1 == target) {
        let mut remove = false;
        resp.context_menu(|ui| {
            if ui.button("ポイントを削除").clicked() {
                remove = true;
                ui.close_menu();
            }
        });
        if remove {
            remove_point(track, target, index);
            st.selected = None;
        }
        // (`context_menu` returns None while open, so ask)
        if remove || !resp.context_menu_opened() {
            st.menu = None;
        }
    }
}

fn remove_point(track: &mut Track, target: ParamTarget, index: usize) {
    let Some(e) = track.envelope_mut(target) else {
        return;
    };
    if index < e.points.len() {
        e.points.remove(index);
    }
    if e.points.is_empty() {
        track.automation.retain(|e| e.target != target);
    }
}

fn transform_box(ui: &mut Ui, session: &mut Session, st: &mut LaneState, view: &LaneView<'_>) {
    let Some(b) = &mut st.transform else {
        return;
    };
    let lane = view
        .rows
        .iter()
        .find(|(ti, _, _)| session.tracks[*ti].id == b.track)
        .map(|r| r.1);
    let Some(lane) = lane else {
        st.transform = None;
        return;
    };
    let s = b.shape;
    let (left, right) = ((view.x_of)(s.new_start), (view.x_of)(s.new_end));
    let mid = (left + right) / 2.0;
    let corner = |x: f32, v: f32| Pos2::new(x, y_of(lane, v));
    let handles = [
        (Handle::Edge { top: true, end: Some(0) }, corner(left, s.top[0])),
        (Handle::Edge { top: true, end: None }, corner(mid, (s.top[0] + s.top[1]) / 2.0)),
        (Handle::Edge { top: true, end: Some(1) }, corner(right, s.top[1])),
        (Handle::Edge { top: false, end: Some(0) }, corner(left, s.bottom[0])),
        (Handle::Edge { top: false, end: None }, corner(mid, (s.bottom[0] + s.bottom[1]) / 2.0)),
        (Handle::Edge { top: false, end: Some(1) }, corner(right, s.bottom[1])),
        (Handle::Side(0), Pos2::new(left, lane.center().y)),
        (Handle::Side(1), Pos2::new(right, lane.center().y)),
    ];
    let (pressed, down, pointer) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
        )
    });
    let area = Rect::from_x_y_ranges(left..=right, lane.y_range()).expand(REACH);
    // The box takes the pointer while it is there
    let resp = ui.interact(
        area.intersect(view.lanes),
        Id::new("automation_transform"),
        Sense::click_and_drag(),
    );
    if let Some(at) = pointer {
        if pressed {
            b.handle = handles
                .iter()
                .find(|(_, c)| c.distance(at) <= REACH + 1.0)
                .map(|(h, _)| *h);
            // A press anywhere else keeps what was done and closes the box
            if b.handle.is_none() && !area.contains(at) {
                st.transform = None;
                return;
            }
        }
        if let Some(handle) = b.handle.filter(|_| down && resp.dragged()) {
            let value = value_of(lane, at.y);
            let beat = (view.snap)((view.beat_at)(at.x)).max(0.0);
            match handle {
                Handle::Edge { top, end } => {
                    let edge = if top { &mut b.shape.top } else { &mut b.shape.bottom };
                    match end {
                        Some(i) => edge[i] = value,
                        None => {
                            let by = value - (edge[0] + edge[1]) / 2.0;
                            *edge = edge.map(|v| (v + by).clamp(0.0, 1.0));
                        }
                    }
                }
                Handle::Side(0) => b.shape.new_start = beat.min(b.shape.new_end - 0.25),
                Handle::Side(_) => b.shape.new_end = beat.max(b.shape.new_start + 0.25),
            }
            let points = b.shape.apply(&b.base);
            if let Some(t) = session.find_track_mut(b.track) {
                t.ensure_envelope(b.target, "").points = points;
                if t.auto_mode == AutoMode::Off {
                    t.auto_mode = AutoMode::Read;
                }
            }
        }
        if !down {
            b.handle = None;
        }
    }
    let p = ui.painter().with_clip_rect(view.lanes);
    p.rect_stroke(
        Rect::from_x_y_ranges(left..=right, lane.y_range()),
        0.0,
        Stroke::new(1.0_f32, Color32::WHITE),
        StrokeKind::Inside,
    );
    for (_, c) in handles {
        p.rect_filled(
            Rect::from_center_size(c, Vec2::splat(6.0)),
            1.0,
            Color32::WHITE,
        );
    }
}

/// The parameter on show and the automation mode, at the right of the track box.
fn draw_chooser(
    ui: &mut Ui,
    track: &mut Track,
    st: &mut LaneState,
    target: ParamTarget,
    head: Rect,
    view: &LaneView<'_>,
    actions: &mut Vec<UiAction>,
) {
    const W: f32 = 54.0;
    if head.height() < 40.0 || !ui.clip_rect().intersects(head) {
        return;
    }
    let clip = Rect::from_x_y_ranges(head.x_range(), view.lanes.y_range());
    let name = track
        .envelope(target)
        .map(|e| e.label().to_string())
        .unwrap_or_else(|| match target {
            ParamTarget::Pan => "Pan".to_string(),
            _ => "Volume".to_string(),
        });
    let chip = |ui: &mut Ui, at: f32, text: &str, menu: &mut dyn FnMut(&mut Ui)| {
        let r = Rect::from_min_size(
            Pos2::new(head.right() - W - 3.0, head.top() + at),
            Vec2::new(W, 16.0),
        );
        if r.top() < clip.top() || r.bottom() > clip.bottom() {
            return;
        }
        let color = if text == "Touch" || text == "Latch" || text == "Write" {
            S1Colors::MUTE_RED()
        } else {
            S1Colors::TEXT_SECONDARY()
        };
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r));
        child.spacing_mut().button_padding = Vec2::new(2.0, 0.0);
        let short: String = text.chars().take(9).collect();
        egui::menu::menu_custom_button(
            &mut child,
            egui::Button::new(
                RichText::new(short)
                    .font(FontId::proportional(9.5))
                    .color(color),
            )
            .fill(S1Colors::BG_SLOT())
            .min_size(r.size()),
            |ui| menu(ui),
        )
        .response
        .on_hover_text(text);
    };
    let id = track.id;
    let mut picked = None;
    let mut remove = false;
    chip(ui, 5.0, &name, &mut |ui| {
        let mut choose = |ui: &mut Ui, t: ParamTarget, label: &str| {
            if ui.selectable_label(t == target, label).clicked() {
                picked = Some(t);
                ui.close_menu();
            }
        };
        choose(ui, ParamTarget::Volume, "Volume");
        choose(ui, ParamTarget::Pan, "Pan");
        for e in &track.automation {
            if matches!(e.target, ParamTarget::Plugin { .. }) {
                choose(ui, e.target, &e.name);
            }
        }
        if track.plugin_slots().next().is_some() || track.envelope(target).is_some() {
            ui.separator();
        }
        for slot in track.plugin_slots() {
            ui.menu_button(&slot.plugin.name, |ui| {
                if let Some(param) = parameter_list(ui, slot.id, view) {
                    actions.push(UiAction::AddAutomation {
                        track: id,
                        insert: slot.id,
                        param,
                    });
                    ui.close_menu();
                }
            });
        }
        if track.envelope(target).is_some() && ui.button("オートメーションを削除").clicked() {
            remove = true;
            ui.close_menu();
        }
    });
    if let Some(t) = picked {
        st.shown.insert(id, t);
        st.selected = None;
    }
    if remove {
        track.automation.retain(|e| e.target != target);
        st.selected = None;
    }
    let mut mode = track.auto_mode;
    chip(ui, 24.0, mode.label(), &mut |ui| {
        for m in AutoMode::ALL {
            if ui.selectable_label(m == mode, m.label()).clicked() {
                mode = m;
                ui.close_menu();
            }
        }
    });
    track.auto_mode = mode;
}

/// A plugin's parameters with a search box.
fn parameter_list(ui: &mut Ui, insert: InsertId, view: &LaneView<'_>) -> Option<u32> {
    ui.set_min_width(220.0);
    let key = Id::new(("parameter_query", insert));
    let mut query: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    ui.add(
        egui::TextEdit::singleline(&mut query)
            .hint_text("🔍")
            .desired_width(f32::INFINITY),
    );
    let needle = query.trim().to_lowercase();
    let found: Vec<(u32, String)> = (view.parameters)(insert)
        .into_iter()
        .filter(|(_, title)| title.to_lowercase().contains(&needle))
        .collect();
    ui.data_mut(|d| d.insert_temp(key, query));
    let mut picked = None;
    let height = ui.spacing().interact_size.y;
    egui::ScrollArea::vertical()
        .max_height(280.0)
        .show_rows(ui, height, found.len(), |ui, rows| {
            for (param, title) in &found[rows] {
                if ui.button(title).clicked() {
                    picked = Some(*param);
                }
            }
        });
    picked
}
