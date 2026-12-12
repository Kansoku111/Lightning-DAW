//! What the mouse does on the timeline: the arrow on lanes and events, the other tools,
//! the layers, the drags that follow the pointer, and the ruler.

use super::drag::{drag_range, ClipDrag, DragItem, DragMode, RangeDrag};
use super::view::{Timeline, View};
use super::{
    bend_beat, in_range, select_group, ArrangeState, BendDrag, LayerRange, LoopDrag, Rubber,
    EDGE_GRAB, LOOP_BAND_H,
};
use crate::audio::media::AudioPool;
use crate::model::plugin::PluginDescriptor;
use crate::model::range::TimeRange;
use crate::model::session::{ClipContent, ClipId, Session, TrackId, TrackKind, BEATS_PER_BAR};
use crate::ui::command::{self, Cmd};
use crate::ui::{add_track_menu, EditArea, EditCmd, Tool, UiAction};
use egui::{CursorIcon, Id, Pos2, Rect, Response, Sense, Ui, Vec2};

/// Starts dragging a time range out from `origin`; `keep` adds it to the ranges there are.
fn new_range(st: &mut ArrangeState, tl: Timeline, origin: Pos2, keep: bool) {
    let Some(row) = tl.view.row_at(origin.y) else {
        return;
    };
    let base = if keep { st.ranges.clone() } else { Vec::new() };
    st.events.clear();
    st.ranges = base.clone();
    st.range_drag = Some(RangeDrag {
        beat: tl.snap.on_grid(tl.view.beat_at(origin.x)).max(0.0),
        row,
        base,
    });
}

/// Starts the rubber band at the press: it selects the events it touches.
fn start_rubber(st: &mut ArrangeState, tl: Timeline) {
    let base = if tl.adding {
        st.events.items().to_vec()
    } else {
        Vec::new()
    };
    st.events.set_all(base.clone());
    // Kept in song coordinates so scrolling does not move the corner
    let origin = tl.ptr.press_origin.unwrap_or_default();
    st.rubber = Some(Rubber {
        beat: tl.view.beat_at(origin.x),
        y: origin.y + tl.view.scroll_y,
        base,
    });
}

/// The arrow on the empty space of the lanes: clicks select the track, drags select
/// events or ranges, double clicks and the menu make parts. `below` is the space under
/// the last track.
pub(super) fn lanes(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    pool: &AudioPool,
    below: Rect,
    actions: &mut Vec<UiAction>,
) {
    let Timeline { view, ptr, tool, adding, .. } = tl;
    let View { lanes, rows, row_h, .. } = view;
    let arrow = tool == Tool::Arrow;
    for (ri, &ti) in rows.iter().enumerate().filter(|_| arrow) {
        let t = &session.tracks[ti];
        let r = Rect::from_min_size(
            Pos2::new(lanes.left(), view.row_top(ri)),
            Vec2::new(lanes.width(), row_h),
        )
        .intersect(lanes);
        if r.height() <= 0.0 {
            continue;
        }
        let resp = ui.interact(r, Id::new(("arr_lane", t.id)), Sense::click_and_drag());
        let at = resp
            .interact_pointer_pos()
            .map(|p| view.beat_at(p.x))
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
            let origin = ptr.press_origin.unwrap_or(r.center());
            actions.push(UiAction::SelectTrack(tid));
            if ptr.modifiers.command {
                new_range(st, tl, origin, ptr.modifiers.shift);
            } else if in_range(&st.ranges, tid, view.beat_at(origin.x)) {
                drag_range(session, st, pool, ri, tid, view.beat_at(origin.x));
                break;
            } else {
                start_rubber(st, tl);
            }
        }
        let t = &session.tracks[ti];
        if resp.double_clicked() {
            if ptr.modifiers.shift {
                // Studio One: Shift + double-click selects the whole track
                st.events.set_all(t.clips.iter().map(|c| c.id).collect());
                select_group(session, &mut st.events, ptr.modifiers.alt);
            } else if t.kind == TrackKind::Instrument {
                actions.push(UiAction::CreateMidiClip {
                    track_id: t.id,
                    beat: (at / BEATS_PER_BAR).floor() * BEATS_PER_BAR,
                });
            }
        }
        let (tid, kind) = (t.id, t.kind);
        // The menu's entries are clicked somewhere else: keep where it was opened
        if resp.secondary_clicked() {
            ui.data_mut(|d| d.insert_temp(resp.id, at));
        }
        resp.context_menu(|ui| {
            if kind == TrackKind::Instrument {
                let at: f64 = ui.data(|d| d.get_temp(resp.id)).unwrap_or(0.0);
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
    if arrow && below.height() > 1.0 {
        let resp = ui.interact(below, Id::new("arr_below"), Sense::click_and_drag());
        if resp.clicked() {
            st.events.clear();
            st.ranges.clear();
        }
        if resp.drag_started_by(egui::PointerButton::Primary) {
            start_rubber(st, tl);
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
}

/// What the right-click menu of an event needs to know about it.
#[derive(Clone, Copy)]
struct MenuEvent {
    cid: ClipId,
    is_midi: bool,
    muted: bool,
    shared: bool,
    pattern: bool,
    melodyne: bool,
    /// More than one event is selected
    several: bool,
    /// The song cursor is inside the event
    can_split: bool,
}

fn event_menu(ui: &mut Ui, e: MenuEvent, actions: &mut Vec<UiAction>) {
    let MenuEvent { cid, is_midi, muted, shared, pattern, melodyne, several, can_split } = e;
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
}

/// The arrow on the events: clicks select, drags move and trim (or move a range the
/// press was in), double clicks open the editor. Returns the cursor an edge asks for.
pub(super) fn events(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    pool: &AudioPool,
    playhead: f64,
    actions: &mut Vec<UiAction>,
) -> Option<CursorIcon> {
    let Timeline { view, ptr, tool, adding, .. } = tl;
    let View { lanes, rows, row_h, .. } = view;
    let arrow = tool == Tool::Arrow;
    let mut cursor = None;
    // A drag that starts on a range moves the range (set up after the loop)
    let mut grabbed_range = None;
    for (ri, &ti) in rows.iter().enumerate().filter(|_| arrow) {
        let t = &session.tracks[ti];
        let y0 = view.row_top(ri);
        for c in &t.clips {
            let r = view.clip_rect(c, y0, row_h);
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
            let origin = ptr.press_origin.unwrap_or(r.center());
            if started && ptr.modifiers.command {
                new_range(st, tl, origin, ptr.modifiers.shift);
            } else if started && in_range(&st.ranges, t.id, view.beat_at(origin.x)) {
                grabbed_range = Some((ri, t.id, view.beat_at(origin.x)));
            } else if started {
                if !st.events.contains(&c.id) {
                    if adding {
                        st.events.insert(c.id);
                    } else {
                        st.events.only(c.id);
                    }
                    select_group(session, &mut st.events, ptr.modifiers.alt);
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
                    grab_beat: view.beat_at(origin.x),
                    items: DragItem::collect(session, st.events.items(), pool),
                    row: Some(ri),
                    uncut: Vec::new(),
                });
                actions.push(UiAction::SelectTrack(t.id));
            }
            if resp.clicked() {
                if ptr.modifiers.command && st.events.contains(&c.id) {
                    let gone = if ptr.modifiers.alt {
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
                    select_group(session, &mut st.events, ptr.modifiers.alt);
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
                    select_group(session, &mut st.events, ptr.modifiers.alt);
                }
                actions.push(UiAction::SelectTrack(t.id));
            }
            if resp.double_clicked() && c.is_midi() {
                actions.push(UiAction::OpenClipEditor(c.id));
            }
            let menu = MenuEvent {
                cid: c.id,
                is_midi: c.is_midi(),
                muted: c.muted,
                shared: c.shared.is_some(),
                pattern: c.pattern.is_some(),
                melodyne: c.melodyne.is_some(),
                several: st.events.items().len() > 1,
                can_split: playhead > c.start && playhead < c.end(),
            };
            resp.context_menu(|ui| event_menu(ui, menu, actions));
        }
    }
    if let Some((row, track, beat)) = grabbed_range {
        drag_range(session, st, pool, row, track, beat);
        actions.push(UiAction::SelectTrack(track));
    }
    cursor
}

/// What is under a point of the lanes: (row, track, beat, the event there).
type Spot = (usize, TrackId, f64, Option<ClipId>);

fn spot(view: &View, session: &Session, p: Pos2) -> Option<Spot> {
    // Layers have their own handling
    let ri = view.row_at(p.y).filter(|&ri| p.y < view.row_top(ri) + view.row_h)?;
    let t = &session.tracks[view.rows[ri]];
    let beat = view.beat_at(p.x);
    let event = t
        .clips
        .iter()
        .rev()
        .find(|c| c.start <= beat && beat < c.end())
        .map(|c| c.id);
    Some((ri, t.id, beat, event))
}

/// The lanes under a tool other than the arrow: the response of the whole area, and
/// what is under the pointer and under the press.
struct Under {
    resp: Response,
    hovered: Option<Spot>,
    pressed_at: Option<Spot>,
}

/// The tools other than the arrow: pen, split, eraser, listen and bend. Returns where
/// the split tool would cut: (row, beat).
pub(super) fn tools(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    pool: &AudioPool,
    actions: &mut Vec<UiAction>,
    cursor: &mut Option<CursorIcon>,
) -> Option<(usize, f64)> {
    let Timeline { view, ptr, tool, .. } = tl;
    let mut split_mark = None;
    if tool != Tool::Arrow {
        let resp = ui.interact(view.lanes, Id::new("arr_tool"), Sense::click_and_drag());
        let hovered = resp.hover_pos().and_then(|p| spot(&view, session, p));
        let pressed_at = resp.interact_pointer_pos().and_then(|p| spot(&view, session, p));
        let under = Under { resp, hovered, pressed_at };
        match tool {
            Tool::Pen => pen_tool(session, st, tl, &under, actions, cursor),
            Tool::Split => split_mark = split_tool(session, st, tl, &under, actions),
            Tool::Eraser => eraser_tool(session, st, &under),
            Tool::Listen => {
                if under.resp.hovered() && ptr.primary_pressed {
                    if let Some((_, track, beat, _)) = under.hovered {
                        actions.push(UiAction::Listen(track, beat.max(0.0)));
                    }
                }
            }
            Tool::Bend => bend_tool(session, st, tl, pool, &under, actions, cursor),
            Tool::Arrow => {}
        }
    }
    if let Some(drag) = st.bend_drag.take_if(|_| !ptr.primary_down) {
        let duration = pool.get(&drag.path).map_or(0.0, |d| d.duration_sec());
        if drag.relocate {
            session.relocate_bend(&drag.path, drag.index, drag.time, duration);
        } else {
            session.move_bend(&drag.path, drag.index, drag.time, duration);
        }
    }
    if !st.erasing.is_empty() && !ptr.primary_down {
        actions.push(UiAction::DeleteEvents(std::mem::take(&mut st.erasing)));
    }
    split_mark
}

/// Pen: a drag over an empty place of an instrument track draws a part, a click makes
/// one a bar long; on an event it selects it.
fn pen_tool(
    session: &Session,
    st: &mut ArrangeState,
    tl: Timeline,
    under: &Under,
    actions: &mut Vec<UiAction>,
    cursor: &mut Option<CursorIcon>,
) {
    let Timeline { view, snap, ptr, .. } = tl;
    let View { rows, .. } = view;
    let Under { resp, hovered, pressed_at } = under;
    let (hovered, pressed_at) = (*hovered, *pressed_at);
    let instrument = |ri: usize| session.tracks[rows[ri]].kind == TrackKind::Instrument;
    if let Some((ri, _, _, None)) = hovered {
        if instrument(ri) {
            *cursor = Some(CursorIcon::Crosshair);
        }
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        if let Some((ri, track, beat, event)) = ptr.press_origin.and_then(|p| spot(&view, session, p)) {
            actions.push(UiAction::SelectTrack(track));
            match event {
                Some(id) => st.events.only(id),
                None if instrument(ri) => {
                    let at = snap.on_grid(beat).max(0.0);
                    st.pen_clip = Some((track, at, at));
                }
                None => {}
            }
        }
    }
    if let (Some(draw), Some(pos)) = (&mut st.pen_clip, resp.interact_pointer_pos()) {
        draw.2 = snap.on_grid(view.beat_at(pos.x)).max(0.0);
    }
    if resp.drag_stopped_by(egui::PointerButton::Primary) {
        if let Some((track, from, to)) = st.pen_clip.take() {
            let (start, end) = (from.min(to), from.max(to));
            let length = (end - start).max(snap.min_len());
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

/// Split tool: a click cuts the event under it (and the rest of its selection or
/// group) on the grid. Returns where it would cut.
fn split_tool(
    session: &mut Session,
    st: &ArrangeState,
    tl: Timeline,
    under: &Under,
    actions: &mut Vec<UiAction>,
) -> Option<(usize, f64)> {
    let Timeline { snap, .. } = tl;
    let Under { resp, hovered, pressed_at } = under;
    let (hovered, pressed_at) = (*hovered, *pressed_at);
    let mut split_mark = None;
    if let Some((ri, _, beat, _)) = hovered {
        split_mark = Some((ri, snap.on_grid(beat)));
    }
    if resp.clicked() {
        if let Some((_, track, beat, Some(id))) = pressed_at {
            let ids = if st.events.contains(&id) {
                st.events.items().to_vec()
            } else {
                session.with_group_events(&[id])
            };
            session.split_events_at(&ids, snap.on_grid(beat));
            actions.push(UiAction::SelectTrack(track));
        }
    }
    split_mark
}

/// Eraser: the events it touches go when the button is let go.
fn eraser_tool(session: &Session, st: &mut ArrangeState, under: &Under) {
    let Under { resp, pressed_at, .. } = under;
    let pressed_at = *pressed_at;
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

/// Bend tool: a click on an audio event puts a marker there, a drag moves one (Alt:
/// only the marker, not the audio), a double click removes it.
fn bend_tool(
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    pool: &AudioPool,
    under: &Under,
    actions: &mut Vec<UiAction>,
    cursor: &mut Option<CursorIcon>,
) {
    let Timeline { view, snap, ptr, .. } = tl;
    let resp = &under.resp;
    // The audio event under a point, and the marker near it
    let near = |pos: Pos2, session: &Session| {
        let (_, track, _, event) = spot(&view, session, pos)?;
        let (_, c) = session.find_clip(event?)?;
        let ClipContent::Audio { path, offset_sec } = &c.content else {
            return None;
        };
        let marker = session.bend_markers(path).iter().position(|m| {
            bend_beat(c, *offset_sec, m.time, session.bpm)
                .is_some_and(|b| (view.x_of(b) - pos.x).abs() <= 4.0)
        });
        // Seconds into the file under the pointer
        let time =
            offset_sec + (view.beat_at(pos.x) - c.start) * 60.0 / session.bpm as f64;
        Some((track, c.id, path.clone(), time, marker))
    };
    if let Some((.., marker)) = resp.hover_pos().and_then(|p| near(p, session)) {
        *cursor = Some(if marker.is_some() {
            CursorIcon::ResizeHorizontal
        } else {
            CursorIcon::Crosshair
        });
    }
    if resp.drag_started_by(egui::PointerButton::Primary) {
        let from = ptr.press_origin.and_then(|p| near(p, session));
        if let Some((_, clip, path, _, Some(index))) = from {
            let time = session.bend_markers(&path)[index].time;
            st.bend_drag = Some(BendDrag {
                clip,
                path,
                index,
                time,
                relocate: ptr.modifiers.alt,
            });
        }
    }
    if let (Some(drag), Some(pos)) = (&mut st.bend_drag, resp.interact_pointer_pos()) {
        if let Some((_, c)) = session.find_clip(drag.clip) {
            if let ClipContent::Audio { offset_sec, .. } = &c.content {
                drag.time = offset_sec
                    + (snap.event(view.beat_at(pos.x)) - c.start) * 60.0 / session.bpm as f64;
            }
        }
    }
    let at = resp.interact_pointer_pos().and_then(|p| near(p, session));
    if let Some((track, clip, path, time, marker)) = at {
        let duration = pool.get(&path).map_or(0.0, |d| d.duration_sec());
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
    }
    // The menu is the one of the audio event that was right-clicked; anywhere else
    // there is none, and one left open is closed
    if resp.secondary_clicked() {
        let at = resp.interact_pointer_pos().and_then(|p| near(p, session));
        st.bend_menu = at.map(|(_, _, path, _, marker)| (path, marker));
    }
    let menu = st.bend_menu.clone();
    if menu.is_none() && !resp.context_menu_opened() {
        return;
    }
    resp.context_menu(|ui| {
        let Some((path, marker)) = menu else {
            ui.close_menu();
            return;
        };
        let duration = pool.get(&path).map_or(0.0, |d| d.duration_sec());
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

/// The layers under a track: a drag selects a stretch of a take, a double click puts
/// the take under the pointer onto the track.
pub(super) fn layers(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    actions: &mut Vec<UiAction>,
) {
    let Timeline { view, snap, ptr, .. } = tl;
    let View { lanes, rows, row_h, layer_h, layers: shown, .. } = view;
    let mut from_layer = None;
    let mut delete_layer = None;
    for (ri, &ti) in rows.iter().enumerate() {
        let t = &session.tracks[ti];
        let tid = t.id;
        for (k, layer) in t.layers.iter().enumerate().take(shown[ri]) {
            let top = view.row_top(ri) + row_h + k as f32 * layer_h;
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
            let at = resp.interact_pointer_pos().map_or(0.0, |p| view.beat_at(p.x));
            let under = layer
                .clips
                .iter()
                .find(|c| c.start <= at && at < c.end())
                .map(|c| (c.start, c.end()));
            if resp.drag_started_by(egui::PointerButton::Primary) {
                let origin = ptr.press_origin.unwrap_or(r.center());
                st.events.clear();
                st.ranges.clear();
                st.layer_range = None;
                st.layer_drag = Some((tid, lid, snap.on_grid(view.beat_at(origin.x)).max(0.0)));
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
        if !ptr.primary_down {
            st.layer_drag = None;
        } else if let Some(p) = ptr.pos {
            let beat = snap.on_grid(view.beat_at(p.x)).max(0.0);
            st.layer_range = (beat != anchor).then_some(LayerRange {
                track,
                layer,
                start: anchor.min(beat),
                end: anchor.max(beat),
            });
        }
    }
}

/// The events held follow the pointer: they move or are trimmed, and the release
/// ends the drag.
pub(super) fn drag_events(
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    actions: &mut Vec<UiAction>,
) {
    let Timeline { view, snap, ptr, .. } = tl;
    let View { rows, .. } = view;
    if !ptr.primary_down {
        if let Some(d) = st.drag.take() {
            d.finish(session);
        }
    }
    if let Some(d) = &st.drag {
        if let Some(p) = ptr.pos {
            let b = view.beat_at(p.x);
            let min_len = if snap.free {
                1.0 / 16.0
            } else {
                snap.min_len()
            };
            if let Some(a) = d.items.iter().find(|i| i.clip == d.anchor) {
                // The grabbed event decides how far; it is the one that snaps
                match d.mode {
                    DragMode::End => {
                        let len = snap.event(a.start + a.len + (b - d.grab_beat)) - a.start;
                        d.resize_end(session, len - a.len, min_len);
                    }
                    DragMode::Start => {
                        let start = snap.event(a.start + (b - d.grab_beat));
                        d.resize_start(session, start - a.start, min_len);
                    }
                    DragMode::Move => {
                        let start = snap.event(a.start + (b - d.grab_beat));
                        d.move_by(session, start - a.start, rows, view.row_at(p.y), actions);
                    }
                }
            }
        }
    }
}

/// A range being dragged out: time by tracks (and the tracks of their groups; Alt
/// leaves those out).
pub(super) fn drag_out_range(session: &Session, st: &mut ArrangeState, tl: Timeline) {
    let Timeline { view, snap, ptr, .. } = tl;
    let View { lanes, rows, .. } = view;
    if let Some(drag) = &st.range_drag {
        if !ptr.primary_down {
            st.range_drag = None;
            st.ranges.retain(|r| r.end > r.start + 1e-9);
        } else if let (Some(p), false) = (ptr.pos, rows.is_empty()) {
            let beat = snap.on_grid(view.beat_at(p.x)).max(0.0);
            let row = view.row_at(p.y).unwrap_or(if p.y < lanes.top() {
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
            if !ptr.modifiers.alt {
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
}

/// The rubber band over the lanes selects the events it touches.
pub(super) fn rubber_band(session: &Session, st: &mut ArrangeState, tl: Timeline) {
    let Timeline { view, ptr, .. } = tl;
    let View { rows, row_h, scroll_y, .. } = view;
    if let Some(rubber) = &st.rubber {
        if !ptr.primary_down {
            st.rubber = None;
        } else if let Some(p) = ptr.pos {
            let origin = Pos2::new(view.x_of(rubber.beat), rubber.y - scroll_y);
            let band = Rect::from_two_pos(origin, p);
            let mut picked = rubber.base.clone();
            for (ri, &ti) in rows.iter().enumerate() {
                for c in &session.tracks[ti].clips {
                    if view.clip_rect(c, view.row_top(ri), row_h).intersects(band) && !picked.contains(&c.id)
                    {
                        picked.push(c.id);
                    }
                }
            }
            st.events.set_all(picked);
            select_group(session, &mut st.events, ptr.modifiers.alt);
        }
    }
}

/// A plugin dropped from the browser onto the arrangement goes onto the track under
/// it, or onto a new one.
pub(super) fn drop_plugin(
    session: &Session,
    tl: Timeline,
    full: Rect,
    allow_drop: bool,
    dragging: &mut Option<PluginDescriptor>,
    actions: &mut Vec<UiAction>,
) {
    let Timeline { view, ptr, .. } = tl;
    let View { lanes, rows, .. } = view;
    if allow_drop && dragging.is_some() && ptr.released {
        if let Some(p) = ptr.pos {
            if p.y > lanes.top() && full.contains(p) {
                let plugin = dragging.take().expect("checked");
                match view.row_at(p.y) {
                    Some(ri) => actions.push(UiAction::InsertPlugin {
                        track_id: session.tracks[rows[ri]].id,
                        plugin,
                    }),
                    None => actions.push(UiAction::InsertPluginOnNewTrack(plugin)),
                }
            }
        }
    }
}

/// The ruler: its top band drags the loop range (a double click turns the loop on and
/// off), the rest moves the song cursor.
pub(super) fn ruler(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut ArrangeState,
    tl: Timeline,
    ruler: Rect,
    playhead: f64,
    actions: &mut Vec<UiAction>,
) {
    let Timeline { view, snap, ptr, .. } = tl;
    let rresp = ui.interact(ruler, Id::new("arr_ruler"), Sense::click_and_drag());
    if rresp.is_pointer_button_down_on() {
        if let Some(p) = ptr.pos {
            let b = snap.event(view.beat_at(p.x)).max(0.0);
            if st.loop_drag.is_none() && !st.scrubbing {
                let origin = ptr.press_origin.unwrap_or(p);
                if origin.y < ruler.top() + LOOP_BAND_H {
                    let near = |beat: f64| (view.x_of(beat) - origin.x).abs() < 6.0;
                    st.loop_drag = Some(if near(session.loop_start) {
                        LoopDrag::Start
                    } else if near(session.loop_end) {
                        LoopDrag::End
                    } else {
                        LoopDrag::New(snap.event(view.beat_at(origin.x)).max(0.0))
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
                    if (b - playhead).abs() > 1e-6 {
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
        if let Some(p) = ptr.pos {
            if p.y < ruler.top() + LOOP_BAND_H {
                session.loop_enabled = !session.loop_enabled;
            }
        }
    }
}
