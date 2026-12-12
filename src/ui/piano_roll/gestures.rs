//! What the mouse does in the editor: the tools on the note area, the wheel, the keys,
//! the ruler, the velocity lane and the lane borders.

use super::lanes::{drag_lanes, reset_lanes, LaneDrag};
use super::ops::edit_menu;
use super::view::{NoteArea, Panes, Pointer, RollView};
use super::{EditorState, NoteDrag, OnionNote, VelStroke, PPB_RANGE, ROW_H_RANGE, SONG_START};
use crate::audio::AudioEngine;
use crate::model::controls::Shape;
use crate::model::note_edit::{duplicate, take_over, Area};
use crate::model::pen::{self, Grab};
use crate::model::range::split_notes;
use crate::model::session::{MidiNote, TrackId};
use crate::model::track_view::step_track;
use crate::ui::zoom::{height_wheel, Zoomable};
use crate::ui::{EditCmd, Tool, UiAction};
use egui::{CursorIcon, Id, Pos2, Rect, Response, Sense, Ui, Vec2};
use std::time::Instant;

impl NoteDrag {
    /// A press at `p` that holds nothing yet.
    fn at(p: Pos2, view: &RollView, ctrl: bool) -> Self {
        Self {
            grab: Grab::Body,
            grab_beat: view.beat_at(p.x),
            grab_pitch: view.pitch_at(p.y),
            orig: Vec::new(),
            placed: false,
            lead: 0,
            origin: p,
            moved: false,
            toggle_off: false,
            ctrl_at_press: ctrl,
            whole: false,
            copy_of: None,
            area: None,
        }
    }
}

/// What the right-click menu asks of the notes; done after the edit commands.
#[derive(Default)]
pub(super) struct Asked {
    /// Delete the selection
    pub delete: bool,
    /// Quantize by this strength (1.0 = fully onto the grid)
    pub quantize: Option<f64>,
}

/// `p` is inside the selection area (select tool).
fn in_area(st: &EditorState, view: &RollView, p: Pos2) -> bool {
    st.area.is_some_and(|a| a.contains(view.beat_at(p.x), view.pitch_at(p.y)))
}

/// A lane border held moves the lanes before they are laid out, so they follow the
/// pointer without a lag.
pub(super) fn follow_lane_drag(st: &mut EditorState, ptr: &Pointer, avail: f32) {
    if ptr.primary_pressed || !ptr.primary_down {
        st.lane_drag = None;
    }
    if let (Some(drag), Some(p)) = (st.lane_drag.as_mut(), ptr.pos) {
        drag.moved |= p.y != drag.press_y;
        if drag.moved {
            st.lane_heights = drag_lanes(drag.border, &drag.start, p.y - drag.press_y, avail);
        }
    }
}

/// Wheel: vertical scroll, Shift = horizontal, Ctrl = zoom, Ctrl+Shift = key height.
/// Alt + wheel shows the track before / after; while a note is held the wheel changes it.
pub(super) fn wheel(ui: &Ui, st: &mut EditorState, panes: &Panes, alt: bool, order: &[TrackId], track_id: TrackId) {
    let Panes { full, toolbar, events, grid, .. } = *panes;
    if let Some(hover) = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| full.contains(*p) && p.y > toolbar.bottom() && !events.contains(*p))
    {
        let (delta, zoom, height, raw) = ui.input(|i| {
            (i.smooth_scroll_delta, i.zoom_delta(), height_wheel(i), i.raw_scroll_delta)
        });
        if alt && st.drag.is_none() {
            // Alt + wheel: the track before / after
            st.alt_wheel += raw.y + raw.x;
            const NOTCH: f32 = 40.0;
            if st.alt_wheel.abs() >= NOTCH {
                let step = if st.alt_wheel > 0.0 { -1 } else { 1 };
                st.alt_wheel = 0.0;
                if let Some(to) = step_track(order, track_id, step) {
                    st.switch_to = Some(to);
                }
            }
        } else if st.drag.is_some() {
            // Holding a note: notches change its velocity, Shift its length
            st.wheel += raw;
            const NOTCH: f32 = 40.0;
            while st.wheel.y.abs() >= NOTCH {
                let up = st.wheel.y > 0.0;
                st.wheel.y -= NOTCH.copysign(st.wheel.y);
                st.drag_keys.push((0, if up { 5 } else { -5 }));
            }
            while st.wheel.x.abs() >= NOTCH {
                let longer = st.wheel.x > 0.0;
                st.wheel.x -= NOTCH.copysign(st.wheel.x);
                st.drag_keys.push((if longer { 1 } else { -1 }, 0));
            }
        } else if height != 1.0 {
            st.zooms.record_gesture(st.zoom(), Instant::now());
            let old = st.row_h;
            st.row_h = (old * height).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
            let at = (hover.y - grid.top()).max(0.0);
            st.scroll_y = (st.scroll_y + at) * st.row_h / old - at;
        } else if zoom != 1.0 {
            st.zooms.record_gesture(st.zoom(), Instant::now());
            let anchor = st.scroll_beats + ((hover.x - grid.left()) / st.px_per_beat) as f64;
            st.px_per_beat = (st.px_per_beat * zoom).clamp(PPB_RANGE.0, PPB_RANGE.1);
            st.scroll_beats = anchor - ((hover.x - grid.left()) / st.px_per_beat) as f64;
        } else {
            st.scroll_y -= delta.y;
            st.scroll_beats -= (delta.x / st.px_per_beat) as f64;
        }
    }
}

/// The keys left of the notes: a press sounds the key under the pointer.
pub(super) fn key_preview(
    ui: &Ui,
    st: &mut EditorState,
    engine: &AudioEngine,
    keys: Rect,
    view: &RollView,
    ptr: &Pointer,
    track_id: TrackId,
) {
    let kresp = ui.interact(keys, Id::new("pr_keys"), Sense::click_and_drag());
    if kresp.is_pointer_button_down_on() {
        if let Some(p) = ptr.pos {
            let pitch = view.key_at(p.y);
            if st.key_preview != Some((track_id, pitch)) {
                if let Some((t, old)) = st.key_preview.take() {
                    engine.preview_note(t, old, false);
                }
                engine.preview_note(track_id, pitch, true);
                st.key_preview = Some((track_id, pitch));
            }
        }
    } else if let Some((t, old)) = st.key_preview.take() {
        engine.preview_note(t, old, false);
    }
}

/// Right button on the notes: it cancels a held note, and a double click switches
/// pen <-> select (Domino). The press may land on a menu that the first click opened.
/// True on the double click.
pub(super) fn right_press(st: &mut EditorState, gresp: &Response, grid: Rect, ptr: &Pointer) -> bool {
    let mut right_double = false;
    if ptr.secondary_pressed && st.drag.is_some() {
        st.pending.push(EditCmd::CancelDrag);
        st.right_press = None;
    } else if ptr.secondary_pressed {
        // The first press of the two must land on the notes themselves
        let on_grid = gresp.is_pointer_button_down_on() || st.right_press.is_some();
        if let Some(p) = ptr.pos.filter(|p| on_grid && grid.contains(*p)) {
            if st
                .right_press
                .is_some_and(|(t, o)| ptr.time - t < 0.35 && o.distance(p) < 8.0)
            {
                right_double = true;
                st.right_press = None;
                st.no_menu = true;
                st.tool = match st.tool {
                    Tool::Arrow => Tool::Pen,
                    Tool::Pen => Tool::Arrow,
                    t => t,
                };
            } else if gresp.is_pointer_button_down_on() {
                st.right_press = Some((ptr.time, p));
                st.no_menu = false;
            } else {
                st.right_press = None;
            }
        }
    }
    right_double
}

/// The tool in effect: Alt swaps the select and pen tools for a moment. Bend markers
/// are for audio: here that tool is the select tool.
pub(super) fn tool_in_effect(tool: Tool, alt: bool) -> Tool {
    match (tool, alt) {
        (Tool::Bend, _) => Tool::Arrow,
        (Tool::Arrow, true) => Tool::Pen,
        (Tool::Pen, true) => Tool::Arrow,
        (_, true) => Tool::Arrow,
        (t, false) => t,
    }
}

/// The cursor over the notes. Returns where the pen would put a note (Domino's
/// placement frame).
pub(super) fn hover(
    ui: &Ui,
    st: &EditorState,
    na: NoteArea,
    gresp: &Response,
    notes: &[MidiNote],
) -> Option<MidiNote> {
    let NoteArea { view, tool, snap: grid_snap, .. } = na;
    let pen = tool == Tool::Pen;
    let mut placing = None;
    if let Some(h) = gresp
        .hover_pos()
        .filter(|_| matches!(tool, Tool::Pen | Tool::Arrow) && st.drag.is_none())
    {
        match view.hit(notes, h) {
            Some((_, Grab::Body)) => ui.ctx().set_cursor_icon(CursorIcon::Move),
            Some(_) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            None if pen => placing = st.pen.place(view.beat_at(h.x), view.pitch_at(h.y), SONG_START, grid_snap),
            None => {
                if in_area(st, &view, h) {
                    ui.ctx().set_cursor_icon(CursorIcon::Move);
                }
            }
        }
    }
    placing
}

/// A press with the pen or the select tool holds notes until the release.
pub(super) fn press(st: &mut EditorState, na: NoteArea, gresp: &Response, notes: &mut Vec<MidiNote>) {
    let NoteArea { ptr, tool, .. } = na;
    if !(ptr.primary_pressed && st.drag.is_none() && gresp.is_pointer_button_down_on()) {
        return;
    }
    let Some(p) = ptr.pos else {
        return;
    };
    match tool {
        Tool::Pen => press_pen(st, na, notes, p),
        Tool::Arrow => press_select(st, na, notes, p),
        _ => {}
    }
}

/// Pen: a press holds a note (a new one on an empty place) until the release.
fn press_pen(st: &mut EditorState, na: NoteArea, notes: &mut Vec<MidiNote>, p: Pos2) {
    let NoteArea { view, ptr, snap: grid_snap, .. } = na;
    let mut drag = NoteDrag::at(p, &view, ptr.modifiers.command);
    st.area = None;
    match view.hit(notes, p) {
        Some((i, grab)) => {
            drag.toggle_off = ptr.modifiers.command && st.selected.contains(&i);
            if !st.selected.contains(&i) {
                if !ptr.modifiers.command {
                    st.selected.clear();
                }
                st.selected.insert(i);
            }
            drag.grab = grab;
            drag.lead = i;
            drag.orig = st.selected.iter().map(|&j| (j, notes[j])).collect();
            st.drag = Some(drag);
        }
        None => {
            let placed = st.pen.place(view.beat_at(p.x), view.pitch_at(p.y), SONG_START, grid_snap);
            if let Some(n) = placed {
                notes.push(n);
                let i = notes.len() - 1;
                if !ptr.modifiers.command {
                    st.selected.clear();
                }
                st.selected.insert(i);
                drag.placed = true;
                drag.lead = i;
                drag.orig = vec![(i, n)];
                st.drag = Some(drag);
            }
        }
    }
}

/// Select tool: a press on a note selects it and holds the selection (Ctrl: copies of it);
/// inside the selection area it holds all of that. Never puts a note down.
fn press_select(st: &mut EditorState, na: NoteArea, notes: &[MidiNote], p: Pos2) {
    let NoteArea { view, ptr, .. } = na;
    let additive = ptr.modifiers.command || ptr.modifiers.shift;
    let mut drag = NoteDrag::at(p, &view, ptr.modifiers.command);
    match view.hit(notes, p) {
        Some((i, grab)) => {
            let was_selected = st.selected.contains(&i);
            if !was_selected {
                if !additive {
                    st.selected.clear();
                }
                st.selected.insert(i);
                st.area = None;
            }
            drag.grab = grab;
            drag.lead = i;
            drag.toggle_off = ptr.modifiers.command && was_selected;
            drag.copy_of = (ptr.modifiers.command && was_selected && grab == Grab::Body)
                .then(Vec::new);
            drag.orig = st.selected.iter().map(|&j| (j, notes[j])).collect();
            drag.area = st.area;
            st.drag = Some(drag);
        }
        None if !st.selected.is_empty() && in_area(st, &view, p) => {
            drag.lead = st.selected.items()[0];
            drag.orig = st.selected.iter().map(|&j| (j, notes[j])).collect();
            drag.whole = true;
            drag.copy_of = ptr.modifiers.command.then(Vec::new);
            drag.area = st.area;
            st.drag = Some(drag);
        }
        None => {}
    }
}

/// The notes held follow the pointer, the keys and the wheel; the release lets them go.
pub(super) fn drag_held(st: &mut EditorState, na: NoteArea, notes: &mut Vec<MidiNote>) {
    let NoteArea { view, ptr, tool, grid_len, snap: grid_snap, .. } = na;
    // Keys and wheel notches while holding: length and velocity
    let adjustments = std::mem::take(&mut st.drag_keys);
    if let Some(d) = &mut st.drag {
        for (steps, velocity) in adjustments {
            for (_, o) in &mut d.orig {
                pen::adjust(o, steps, velocity, grid_len);
            }
            if d.placed {
                st.pen.pick(&d.orig[0].1);
            }
        }
    }
    if let (Some(d), Some(p), true) = (&mut st.drag, ptr.pos, ptr.primary_down) {
        d.moved |= p.distance(d.origin) > 3.0;
        // Ctrl + drag: the copies go, the originals stay
        if d.moved && d.copy_of.as_ref().is_some_and(|c| c.is_empty()) {
            let sources: Vec<usize> = d.orig.iter().map(|(j, _)| *j).collect();
            let copies = duplicate(notes, &sources);
            d.lead = sources
                .iter()
                .position(|j| *j == d.lead)
                .map_or(copies[0], |k| copies[k]);
            for ((j, _), c) in d.orig.iter_mut().zip(&copies) {
                *j = *c;
            }
            st.selected.set_all(copies);
            d.copy_of = Some(sources);
        }
        let db = view.beat_at(p.x) - d.grab_beat;
        let dp = view.pitch_at(p.y) - d.grab_pitch;
        if let Some(a) = d.area.filter(|_| d.grab == Grab::Body) {
            st.area = Some(a.moved(grid_snap.map_or(db, |g| (db / g).round() * g), dp));
        }
        for (j, o) in &d.orig {
            let new = if d.placed {
                // A new note sits on the row and grid cell under the pointer
                st.pen
                    .place(view.beat_at(p.x), view.pitch_at(p.y), SONG_START, grid_snap)
                    .map(|n| MidiNote {
                        length: o.length,
                        velocity: o.velocity,
                        ..n
                    })
            } else {
                Some(pen::dragged(o, d.grab, db, dp, SONG_START, grid_snap))
            };
            if let (Some(new), Some(n)) = (new, notes.get_mut(*j)) {
                *n = new;
            }
        }
    }
    if !ptr.primary_down {
        if let Some(d) = st.drag.take() {
            if !d.moved && !d.placed && !d.whole {
                if d.toggle_off {
                    st.selected.remove(&d.lead);
                } else if !ptr.modifiers.command && !(ptr.modifiers.shift && tool == Tool::Arrow) {
                    st.selected.clear();
                    st.selected.insert(d.lead);
                }
            }
            // The length last given by hand is the next note's
            if !d.placed && d.grab != Grab::Body && d.orig.len() == 1 {
                if let Some(n) = notes.get(d.lead) {
                    st.pen.length = n.length;
                }
            }
            st.wheel = Vec2::ZERO;
        }
    }
}

/// Clicks that hold nothing. Pen: a double click deletes the note, the right button
/// picks a note up (the dropper) or sounds the row of an empty place. Select tool: a
/// right click selects the note under it, for the menu.
pub(super) fn clicks(
    st: &mut EditorState,
    na: NoteArea,
    gresp: &Response,
    notes: &mut Vec<MidiNote>,
    right_double: bool,
) {
    let NoteArea { view, ptr, tool, .. } = na;
    let pen = tool == Tool::Pen;
    if pen && gresp.double_clicked() {
        if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| view.hit(notes, p)) {
            notes.remove(i);
            st.selected.clear();
        }
    }
    // Pen, right button: the dropper on a note, the row's sound on an empty place
    if pen && ptr.secondary_pressed && !right_double && st.drag.is_none() && gresp.is_pointer_button_down_on() {
        if let Some(p) = ptr.pos {
            match view.hit(notes, p) {
                Some((i, _)) => st.pen.pick(&notes[i]),
                None => st.right_preview = true,
            }
        }
    }
    if !ptr.secondary_down || st.drag.is_some() {
        st.right_preview = false;
    }
    if tool == Tool::Arrow && gresp.secondary_clicked() {
        if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| view.hit(notes, p)) {
            if !st.selected.contains(&i) {
                st.selected.clear();
                st.selected.insert(i);
            }
        }
    }
}

/// Sounds the note held, or the row under the right button.
pub(super) fn sound_held(
    st: &mut EditorState,
    engine: &AudioEngine,
    view: &RollView,
    ptr: &Pointer,
    notes: &[MidiNote],
    track_id: TrackId,
) {
    let lead = st.drag.as_ref().and_then(|d| notes.get(d.lead));
    let right = ptr.pos.filter(|_| st.right_preview).map(|p| view.key_at(p.y));
    let sounding = lead.map(|n| n.pitch).or(right).map(|p| (track_id, p));
    st.hold(engine, sounding);
}

/// What the tools do besides holding notes: the select tool's rectangle and clicks, the
/// split tool, the eraser, listening. Returns where the split tool would cut.
pub(super) fn tools(
    st: &mut EditorState,
    na: NoteArea,
    gresp: &Response,
    notes: &mut Vec<MidiNote>,
    onion: &[OnionNote],
    track_id: TrackId,
    actions: &mut Vec<UiAction>,
) -> Option<f64> {
    let NoteArea { view, ptr, tool, .. } = na;
    let mut split_mark = None;
    match tool {
        Tool::Arrow => select_tool(st, na, gresp, notes, onion, actions),
        Tool::Split => split_mark = split_tool(st, na, gresp, notes),
        Tool::Eraser => eraser_tool(st, na, gresp, notes),
        Tool::Listen => {
            if gresp.hovered() && ptr.primary_pressed {
                if let Some(p) = gresp.hover_pos() {
                    actions.push(UiAction::Listen(track_id, view.beat_at(p.x).max(0.0)));
                }
            }
        }
        Tool::Pen | Tool::Bend => {}
    }
    if !st.erasing.is_empty() && !ptr.primary_down {
        let mut gone = std::mem::take(&mut st.erasing);
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for i in gone {
            notes.remove(i);
        }
        st.selected.clear();
    }
    split_mark
}

/// Select tool: a drag over an empty place selects a rectangle of time and keys, a click
/// there moves the song cursor (on an onion skin note: to its track), a double click
/// copies the selection or pastes.
fn select_tool(
    st: &mut EditorState,
    na: NoteArea,
    gresp: &Response,
    notes: &mut Vec<MidiNote>,
    onion: &[OnionNote],
    actions: &mut Vec<UiAction>,
) {
    let NoteArea { view, ptr, snap: grid_snap, .. } = na;
    if gresp.drag_started() && st.drag.is_none() {
        if !ptr.modifiers.shift {
            st.selected.clear();
        }
        st.rubber = ptr.press_origin;
    }
    if gresp.drag_stopped() {
        if let (Some(o), Some(p)) = (st.rubber.take(), ptr.pos) {
            // A rectangle of time and keys
            let band = Rect::from_two_pos(o, p);
            let area = Area {
                start: na.on_grid(view.beat_at(band.left())).max(0.0),
                end: na.on_grid(view.beat_at(band.right())),
                low: view.key_at(band.bottom()),
                high: view.key_at(band.top()),
            };
            st.selected.add_all(area.notes(notes, SONG_START));
            st.area = (area.end > area.start).then_some(area);
        }
    }
    let at = gresp.interact_pointer_pos();
    let inside = at.is_some_and(|p| {
        view.hit(notes, p).is_some_and(|(i, _)| st.selected.contains(&i)) || in_area(st, &view, p)
    });
    if gresp.clicked() && !inside {
        if let Some(p) = at.filter(|p| view.hit(notes, *p).is_none()) {
            // On an onion skin note: to its track (Domino)
            let other = (view.hit(notes, p).is_none())
                .then(|| onion.iter().rev().find(|o| view.note_rect(&o.note).contains(p)))
                .flatten();
            match other {
                Some(o) => st.switch_to = Some(o.track),
                None => {
                    st.selected.clear();
                    st.area = None;
                    actions.push(UiAction::Locate(na.on_grid(view.beat_at(p.x)).max(0.0)));
                }
            }
        }
    }
    // Double click: copy on the selection, paste anywhere else (Domino)
    if gresp.double_clicked() {
        if inside {
            st.pending.push(EditCmd::Copy);
        } else if let Some(p) = at.filter(|_| !st.clipboard.is_empty()) {
            let place = grid_snap.map_or(view.beat_at(p.x), |g| (view.beat_at(p.x) / g).floor() * g);
            let new = st.clipboard.paste(notes, place.max(0.0));
            st.selected.set_all(new);
        }
    }
}

/// Split tool: a click cuts the note under it (all the selected ones, if it is one of
/// them). Returns where it would cut.
fn split_tool(st: &EditorState, na: NoteArea, gresp: &Response, notes: &mut Vec<MidiNote>) -> Option<f64> {
    let view = na.view;
    let split_mark = gresp.hover_pos().map(|p| na.on_grid(view.beat_at(p.x)));
    if gresp.clicked() {
        let at = gresp.interact_pointer_pos();
        if let Some((p, (i, _))) = at.and_then(|p| Some((p, view.hit(notes, p)?))) {
            let which = if st.selected.contains(&i) {
                st.selected.items().to_vec()
            } else {
                vec![i]
            };
            split_notes(notes, &which, na.on_grid(view.beat_at(p.x)));
        }
    }
    split_mark
}

/// Eraser: the notes it touches go when the button is let go.
fn eraser_tool(st: &mut EditorState, na: NoteArea, gresp: &Response, notes: &[MidiNote]) {
    let NoteArea { view, ptr, .. } = na;
    // From an empty place a rectangle: what it holds goes (Domino)
    let origin = ptr.press_origin;
    if gresp.drag_started() && origin.is_some_and(|o| view.hit(notes, o).is_none()) {
        st.rubber = origin;
    }
    if gresp.drag_stopped() {
        if let (Some(o), Some(p)) = (st.rubber.take(), ptr.pos) {
            let band = Rect::from_two_pos(o, p);
            st.erasing = notes
                .iter()
                .enumerate()
                .filter(|(_, n)| view.note_rect(n).intersects(band))
                .map(|(i, _)| i)
                .collect();
        }
    }
    if st.rubber.is_none() && (gresp.is_pointer_button_down_on() || gresp.clicked()) {
        if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| view.hit(notes, p)) {
            if st.erasing.is_empty() && st.selected.contains(&i) {
                st.erasing = st.selected.items().to_vec();
            } else if !st.erasing.contains(&i) {
                st.erasing.push(i);
            }
        }
    }
}

/// The right-click menu of the select tool. Returns what it asks of the notes.
pub(super) fn menu(
    st: &mut EditorState,
    tool: Tool,
    gresp: &Response,
    notes: &mut Vec<MidiNote>,
    onion: &[OnionNote],
) -> Asked {
    let mut asked = Asked::default();
    let mut take_onion = false;
    // The menu belongs to the select tool (Domino); one left open by it is closed
    let with_menu = tool == Tool::Arrow && !st.no_menu;
    if with_menu || gresp.context_menu_opened() {
        gresp.context_menu(|ui| {
            if !with_menu {
                ui.close_menu();
                return;
            }
            let take = (!onion.is_empty()).then_some(&mut take_onion);
            edit_menu(ui, st, notes.len(), &mut asked.delete, &mut asked.quantize, take);
        });
    }

    if take_onion {
        let area = st.area.or_else(|| {
            let sel = st.selected.iter().filter_map(|&i| notes.get(i));
            sel.map(|n| Area { start: n.start, end: n.start + n.length, low: n.pitch, high: n.pitch })
                .reduce(|a, b| Area {
                    start: a.start.min(b.start),
                    end: a.end.max(b.end),
                    low: a.low.min(b.low),
                    high: a.high.max(b.high),
                })
        });
        if let Some(area) = area {
            let others: Vec<MidiNote> = onion.iter().map(|o| o.note).collect();
            let first = notes.len();
            notes.extend(take_over(&others, &area));
            st.selected.set_all((first..notes.len()).collect());
            st.area = Some(area);
        }
    }
    asked
}

/// Finds all open notes at the beat of the open note closest to `beat` within `reach`.
fn velocity_column(notes: &[MidiNote], only: Option<&[usize]>, beat: f64, reach: f64) -> Vec<usize> {
    let closest = notes
        .iter()
        .enumerate()
        .filter(|(i, _)| only.is_none_or(|o| o.contains(i)))
        .map(|(_, n)| (n.start, (n.start - beat).abs()))
        .filter(|(_, d)| *d <= reach)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(b, _)| b);
    let Some(target) = closest else {
        return Vec::new();
    };
    notes
        .iter()
        .enumerate()
        .filter(|(i, n)| only.is_none_or(|o| o.contains(i)) && (n.start - target).abs() <= 1e-6)
        .map(|(i, _)| i)
        .collect()
}

/// The velocity lane: click-hold-drag smoothly adjusts a bar vertically or sweeps across
/// bars freehand; Shift draws a line, Ctrl a curve. If notes are selected, only those change.
pub(super) fn velocity_stroke(
    ui: &Ui,
    st: &mut EditorState,
    view: &RollView,
    ptr: &Pointer,
    vel: Rect,
    notes: &mut [MidiNote],
) {
    let vresp = ui.interact(vel, Id::new("pr_vel"), Sense::click_and_drag());
    if ptr.secondary_pressed {
        if let Some(stroke) = st.vel_drag.take() {
            for (n, &v) in notes.iter_mut().zip(&stroke.orig) {
                n.velocity = v;
            }
            return;
        }
    }
    let velocity_at = |y: f32| {
        (((vel.bottom() - 2.0 - y) / (vel.height() - 6.0).max(1.0)).clamp(0.0, 1.0) * 127.0)
            .round()
            .max(1.0) as f64
    };
    if ptr.primary_pressed && vresp.is_pointer_button_down_on() && st.vel_drag.is_none() {
        if let Some(p) = ptr.pos {
            let here = (view.beat_at(p.x), velocity_at(p.y));
            let only = (!st.selected.is_empty()).then(|| st.selected.iter().copied().collect::<Vec<_>>());
            let reach = 5.0 / st.px_per_beat as f64;
            let grabbed = velocity_column(notes, only.as_deref(), here.0, reach);
            let swept = grabbed.is_empty();
            st.vel_drag = Some(VelStroke {
                from: here,
                last: here,
                press_x: p.x,
                last_pos: p,
                orig: notes.iter().map(|n| n.velocity).collect(),
                only,
                grabbed,
                swept,
                line: None,
                seed: ptr.seed(),
            });
        }
    }
    if !ptr.primary_down {
        st.vel_drag = None;
        return;
    }
    let Some(stroke) = st.vel_drag.as_mut() else {
        return;
    };
    let Some(p) = ptr.pos else {
        return;
    };
    let here = (view.beat_at(p.x), velocity_at(p.y));
    let mods = ptr.modifiers;
    let line = if mods.shift {
        Some(Shape::Line)
    } else if mods.ctrl {
        Some(Shape::Slow)
    } else {
        (st.shape != Shape::Free).then_some(st.shape)
    };
    let is_open = |i: usize, only: Option<&[usize]>| only.is_none_or(|o| o.contains(&i));
    let dx_from_press = (p.x - stroke.press_x).abs();
    match line {
        Some(shape) => {
            for (n, &v) in notes.iter_mut().zip(&stroke.orig) {
                n.velocity = v;
            }
            if !stroke.swept && dx_from_press <= 5.0 {
                let v = here.1.round().clamp(1.0, 127.0) as u8;
                for &i in &stroke.grabbed {
                    if let Some(n) = notes.get_mut(i) {
                        n.velocity = v;
                    }
                }
            } else {
                stroke.swept = true;
                let from_v = stroke.from.1.round().clamp(1.0, 127.0) as u8;
                for &i in &stroke.grabbed {
                    if let Some(n) = notes.get_mut(i) {
                        n.velocity = from_v;
                    }
                }
                let (lo, hi) = (stroke.from.0.min(here.0), stroke.from.0.max(here.0));
                for (i, n) in notes.iter_mut().enumerate() {
                    if is_open(i, stroke.only.as_deref()) && (lo..=hi).contains(&n.start) {
                        let v = shape.value(stroke.from, here, n.start, i as u64 + stroke.seed);
                        n.velocity = v.round().clamp(1.0, 127.0) as u8;
                    }
                }
            }
        }
        None => {
            let (seg_lo, seg_hi) = (stroke.last.0.min(here.0), stroke.last.0.max(here.0));
            let crossed_other = !stroke.swept
                && notes.iter().enumerate().any(|(i, n)| {
                    is_open(i, stroke.only.as_deref())
                        && !stroke.grabbed.contains(&i)
                        && (seg_lo..=seg_hi).contains(&n.start)
                });
            if !stroke.swept && (dx_from_press > 5.0 || crossed_other) {
                // Transition from vertical bar adjustment into horizontal freehand sweep:
                // restore the pressed column to its press height before interpolating `from -> here`.
                stroke.swept = true;
                let from_v = stroke.from.1.round().clamp(1.0, 127.0) as u8;
                for &i in &stroke.grabbed {
                    if let Some(n) = notes.get_mut(i) {
                        n.velocity = from_v;
                    }
                }
                let (lo, hi) = (stroke.from.0.min(here.0), stroke.from.0.max(here.0));
                for (i, n) in notes.iter_mut().enumerate() {
                    if is_open(i, stroke.only.as_deref()) && (lo..=hi).contains(&n.start) {
                        let v = Shape::Line.value(stroke.from, here, n.start, i as u64 + stroke.seed);
                        n.velocity = v.round().clamp(1.0, 127.0) as u8;
                    }
                }
            } else if !stroke.swept {
                let v = here.1.round().clamp(1.0, 127.0) as u8;
                for &i in &stroke.grabbed {
                    if let Some(n) = notes.get_mut(i) {
                        n.velocity = v;
                    }
                }
            } else {
                if (here.0 - stroke.last.0).abs() > 1e-9 {
                    for (i, n) in notes.iter_mut().enumerate() {
                        if is_open(i, stroke.only.as_deref()) && (seg_lo..=seg_hi).contains(&n.start) {
                            let v = Shape::Line.value(stroke.last, here, n.start, i as u64 + stroke.seed);
                            n.velocity = v.round().clamp(1.0, 127.0) as u8;
                        }
                    }
                }
                // Vertical tweak directly over a bar mid-stroke (stationary horizontally)
                let dx = (p.x - stroke.last_pos.x).abs();
                let dy = (p.y - stroke.last_pos.y).abs();
                if dx < 0.5 && dy > dx * 3.0 {
                    let reach = 3.0 / st.px_per_beat as f64;
                    let col = velocity_column(notes, stroke.only.as_deref(), here.0, reach);
                    let v = here.1.round().clamp(1.0, 127.0) as u8;
                    for i in col {
                        if let Some(n) = notes.get_mut(i) {
                            n.velocity = v;
                        }
                    }
                }
            }
        }
    }
    stroke.last = here;
    stroke.last_pos = p;
    stroke.line = line;
}

/// The lane borders: drag to resize, double click for the default height. Registered
/// after the note area and the lanes, so a press on a border is the border's. Returns
/// each border's line and whether it is hot (hovered or held).
pub(super) fn lane_borders(ui: &Ui, st: &mut EditorState, panes: &Panes, ptr: &Pointer) -> Vec<(f32, bool)> {
    let mut border_lines: Vec<(f32, bool)> = Vec::new();
    for &(border, zone, gap) in &panes.borders {
        let resp = ui.interact(zone, Id::new(("pr_lane_border", border)), Sense::click_and_drag());
        if resp.double_clicked() {
            st.lane_heights = reset_lanes(border, &panes.lane_heights, panes.avail);
            st.lane_drag = None;
        } else if ptr.primary_pressed && resp.is_pointer_button_down_on() && st.lane_drag.is_none() {
            if let Some(p) = ptr.pos {
                st.lane_drag = Some(LaneDrag {
                    border,
                    press_y: p.y,
                    start: panes.lane_heights.clone(),
                    moved: false,
                });
            }
        }
        let held = st.lane_drag.as_ref().is_some_and(|d| d.border == border);
        let hot = held || (resp.hovered() && !ptr.primary_down);
        if hot {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        border_lines.push((gap, hot));
    }
    border_lines
}

/// The ruler: a press locates; with the select tool a drag selects a time range. The
/// corner left of it selects everything (Domino).
pub(super) fn ruler(
    ui: &Ui,
    st: &mut EditorState,
    na: NoteArea,
    panes: &Panes,
    notes: &[MidiNote],
    playhead: f64,
    actions: &mut Vec<UiAction>,
) {
    let NoteArea { view, ptr, tool, grid_len, .. } = na;
    let rresp = ui.interact(panes.ruler, Id::new("pr_ruler"), Sense::click_and_drag());
    // Only the left button, pressed on the ruler itself
    if ptr.primary_pressed && rresp.hovered() {
        st.on_ruler = true;
    }
    st.on_ruler &= ptr.primary_down;
    let ruler_beat = |p: Pos2| ((view.beat_at(p.x) / grid_len).round() * grid_len).max(0.0);
    if st.on_ruler && tool == Tool::Arrow {
        // Select tool: a click moves the song cursor, a drag selects a time range
        if let Some(p) = ptr.pos {
            if ptr.primary_pressed {
                actions.push(UiAction::Locate(ruler_beat(p)));
            } else if st.ruler_from.is_none() {
                let origin = ptr.press_origin;
                if let Some(o) = origin.filter(|o| o.distance(p) > 3.0) {
                    st.ruler_from = Some(ruler_beat(o));
                }
            }
        }
    } else if st.on_ruler {
        if let Some(p) = ptr.pos {
            let b = ruler_beat(p);
            if (b - playhead).abs() > 1e-6 {
                actions.push(UiAction::Locate(b));
            }
        }
    }
    if let (Some(from), Some(p)) = (st.ruler_from, ptr.pos) {
        let to = ruler_beat(p);
        let area = Area {
            start: from.min(to),
            end: from.max(to),
            low: 0,
            high: 127,
        };
        st.area = (area.end > area.start).then_some(area);
        st.selected.set_all(area.notes(notes, SONG_START));
    }
    // Also when the button was let go outside the window
    if !st.on_ruler {
        st.ruler_from = None;
    }
    if ui.interact(panes.corner, Id::new("pr_corner"), Sense::click()).clicked() {
        st.area = None;
        st.selected.set_all((0..notes.len()).collect());
    }
}
