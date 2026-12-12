//! The edits that keys and menus ask for: the edit commands, the step input and the
//! batch edits.

use super::gestures::Asked;
use super::ops::{delete_notes, run_op, transpose};
use super::view::{Pointer, RollView};
use super::{EditorState, OpWindow, Work, SONG_START};
use crate::model::controls::{Control, Lane};
use crate::model::events::merge_notes;
use crate::model::session::{MidiNote, BEATS_PER_BAR};
use crate::ui::command::{Dir, NavMode};
use crate::ui::control_lane::{self, LaneView};
use crate::ui::selection::step_target;
use crate::ui::{EditCmd, NoteOp};
use egui::{Align2, Id, Pos2, Ui};

/// Runs the edit commands that keys and menus sent (the app routes them here). A
/// controller lane that was clicked last takes them for its points.
pub(super) fn run_commands(
    st: &mut EditorState,
    work: &mut Work,
    view: &RollView,
    grid_len: f64,
    playhead: f64,
    asked: &mut Asked,
) {
    let notes = &mut work.notes;
    let ctl_lanes: Vec<Lane> = st
        .lanes
        .iter()
        .filter_map(|v| match v {
            LaneView::Control(l) => Some(*l),
            LaneView::Velocity => None,
        })
        .collect();
    for cmd in std::mem::take(&mut st.pending) {
        // A controller lane was clicked last: the keys work on its points
        if st.ctl.focused
            && !ctl_lanes.is_empty()
            && control_lane::edit(&mut st.ctl, &mut work.controls, cmd, &ctl_lanes, playhead, grid_len)
        {
            continue;
        }
        // The selection area stays only while the same notes are held
        if !matches!(cmd, EditCmd::Copy | EditCmd::CancelDrag) {
            st.area = None;
        }
        let mut sel: Vec<usize> = st.selected.iter().copied().collect();
        sel.sort_unstable();
        match cmd {
            EditCmd::Copy | EditCmd::Cut => {
                if let Some(base) = st.clipboard.copy(notes, &sel) {
                    st.clipboard_at = base;
                    if cmd == EditCmd::Cut {
                        delete_notes(notes, &mut st.selected);
                    }
                }
            }
            EditCmd::Paste | EditCmd::PasteOriginal => {
                if !st.clipboard.is_empty() {
                    // At the song cursor (like Studio One), or where they were
                    let at = if cmd == EditCmd::Paste {
                        (playhead / grid_len).round() * grid_len
                    } else {
                        st.clipboard_at
                    };
                    let new = st.clipboard.paste(notes, at.max(0.0));
                    st.selected.set_all(new);
                }
            }
            EditCmd::Duplicate | EditCmd::DuplicateShared | EditCmd::DuplicateInsert => {
                duplicate_selected(st, notes, sel, grid_len, cmd == EditCmd::DuplicateInsert);
            }
            EditCmd::Delete => delete_notes(notes, &mut st.selected),
            EditCmd::SelectAll => st.selected.set_all((0..notes.len()).collect()),
            EditCmd::DeselectAll => st.selected.clear(),
            EditCmd::InvertSelection => {
                let rest = (0..notes.len()).filter(|i| !sel.contains(i)).collect();
                st.selected.set_all(rest);
            }
            EditCmd::Navigate(dir, mode) => navigate(st, notes, view, dir, mode, playhead),
            EditCmd::CancelDrag => cancel_drag(st, notes, &mut work.controls),
            EditCmd::Nudge { forward, bar } => {
                let step = if bar { BEATS_PER_BAR } else { grid_len };
                let step = if forward { step } else { -step };
                for &j in &sel {
                    notes[j].start = (notes[j].start + step).max(0.0);
                }
            }
            EditCmd::MoveToCursor => {
                if let Some(first) = sel.iter().map(|&j| notes[j].start).reduce(f64::min) {
                    let shift = playhead - first;
                    for &j in &sel {
                        notes[j].start = (notes[j].start + shift).max(0.0);
                    }
                }
            }
            EditCmd::NudgeVertical { up } => transpose(notes, &sel, if up { 1 } else { -1 }),
            EditCmd::Transpose(step) => transpose(notes, &sel, step as i32),
            EditCmd::QuantizeHalf => asked.quantize = Some(0.5),
            EditCmd::RestoreTiming => {
                let all = sel.is_empty();
                for (j, n) in notes.iter_mut().enumerate() {
                    if all || sel.contains(&j) {
                        n.restore_timing();
                    }
                }
            }
            // Finer than a semitone: the velocity
            EditCmd::NudgeFine { up } => {
                for &j in &sel {
                    let v = i32::from(notes[j].velocity) + if up { 1 } else { -1 };
                    notes[j].velocity = v.clamp(1, 127) as u8;
                }
            }
            EditCmd::Merge => {
                if sel.len() > 1 {
                    let merged = merge_notes(notes, &sel);
                    st.selected.set_all(merged);
                }
            }
            // Event commands (the app runs them)
            EditCmd::Split | EditCmd::SplitLoop | EditCmd::SeparateShared => {}
        }
    }
}

/// Puts copies of the selected notes right after them: the selection's span later,
/// rounded up to the grid. `insert` moves the notes behind them out of the way first.
fn duplicate_selected(
    st: &mut EditorState,
    notes: &mut Vec<MidiNote>,
    sel: Vec<usize>,
    grid_len: f64,
    insert: bool,
) {
    if sel.is_empty() {
        return;
    }
    let first = sel.iter().map(|&j| notes[j].start).fold(f64::MAX, f64::min);
    let last = sel
        .iter()
        .map(|&j| notes[j].start + notes[j].length)
        .fold(f64::MIN, f64::max);
    // Shift by the selection span rounded up to the grid
    let span = ((last - first) / grid_len).ceil().max(1.0) * grid_len;
    if insert {
        for (j, n) in notes.iter_mut().enumerate() {
            if !sel.contains(&j) && n.start >= first + span - 1e-9 {
                n.start += span;
            }
        }
    }
    st.selected.clear();
    for j in sel {
        let n = notes[j];
        notes.push(MidiNote {
            start: n.start + span,
            ..n
        });
        st.selected.insert(notes.len() - 1);
    }
}

/// The arrow keys: the selection goes to the note before / after, in time order.
fn navigate(
    st: &mut EditorState,
    notes: &[MidiNote],
    view: &RollView,
    dir: Dir,
    mode: NavMode,
    playhead: f64,
) {
    let mut order: Vec<(f64, usize)> =
        notes.iter().enumerate().map(|(i, n)| (n.start, i)).collect();
    order.sort_by(|a, b| {
        a.0.total_cmp(&b.0)
            .then(notes[a.1].pitch.cmp(&notes[b.1].pitch))
    });
    let focus = st.selected.focus();
    if let Some(to) = step_target(&order, focus, dir, view.beats(), playhead) {
        let ids: Vec<usize> = order.iter().map(|e| e.1).collect();
        let mode = match (focus, mode) {
            (None, NavMode::Extend | NavMode::Add) => NavMode::Move,
            _ => mode,
        };
        st.selected.go(&ids, to, mode);
        st.reveal(notes[to].start, notes[to].pitch, view.grid);
    }
}

/// Esc or the right button while notes or lanes are held: they go back to where they were.
fn cancel_drag(st: &mut EditorState, notes: &mut Vec<MidiNote>, controls: &mut Vec<Control>) {
    if let Some(drag) = st.drag.take_if(|d| d.placed) {
        // A note the pen was about to put down goes away
        if drag.lead < notes.len() {
            notes.remove(drag.lead);
        }
        st.selected.clear();
    } else if let Some(drag) = st.drag.take() {
        match drag.copy_of.filter(|c| !c.is_empty()) {
            // Dragged copies go away, the originals are selected again
            Some(sources) => {
                let mut copies: Vec<usize> = drag.orig.iter().map(|(j, _)| *j).collect();
                copies.sort_unstable_by(|a, b| b.cmp(a));
                for j in copies {
                    if j < notes.len() {
                        notes.remove(j);
                    }
                }
                st.selected.set_all(sources);
            }
            None => {
                for (j, original) in drag.orig {
                    if let Some(n) = notes.get_mut(j) {
                        *n = original;
                    }
                }
            }
        }
        st.area = drag.area;
    }
    if let Some(vel) = st.vel_drag.take() {
        for (n, &v) in notes.iter_mut().zip(&vel.orig) {
            n.velocity = v;
        }
    }
    st.ctl.cancel(controls);
    st.rubber = None;
    // The button is still down on the ruler: it must not start the range again
    st.ruler_from = None;
    st.on_ruler = false;
}

/// What the right-click menu and the keys asked of the notes this frame.
pub(super) fn run_asked(st: &mut EditorState, notes: &mut Vec<MidiNote>, asked: Asked, grid_len: f64) {
    if asked.delete {
        delete_notes(notes, &mut st.selected);
    }
    if let Some(strength) = asked.quantize {
        let targets: Vec<usize> = if st.selected.is_empty() {
            (0..notes.len()).collect()
        } else {
            st.selected.iter().copied().collect()
        };
        for j in targets {
            notes[j].quantize(SONG_START, grid_len, strength);
        }
    }
}

/// Step input: the keys played put notes down at its position, and the view follows it.
pub(super) fn step_input(st: &mut EditorState, notes: &mut Vec<MidiNote>, view: &RollView) {
    if let Some(step) = &mut st.step {
        let events = std::mem::take(&mut st.step_events);
        let moved = !events.is_empty();
        for ev in events {
            if let Some(i) = step.feed(notes, ev, st.pen.length) {
                st.selected.only(i);
            }
        }
        if moved {
            let shown = view.beats();
            if step.at < st.scroll_beats || step.at > st.scroll_beats + shown * 0.9 {
                st.scroll_beats = (step.at - shown * 0.25).max(0.0);
            }
        }
    }
}

/// Batch edits from menus and the command search: those with values ask for them in a
/// window first, opened at `at`.
pub(super) fn batch_edits(
    ui: &Ui,
    st: &mut EditorState,
    notes: &mut [MidiNote],
    grid_len: f64,
    at: Pos2,
    ptr: &Pointer,
) {
    for op in std::mem::take(&mut st.ops) {
        if st.selected.is_empty() && !NoteOp::FILTERS.contains(&op) {
            continue;
        }
        if op.fields().is_empty() {
            run_op(notes, &mut st.selected, op, &[], grid_len, 0);
        } else {
            let values = op.fields().iter().map(|(_, v)| v.to_string()).collect();
            st.op_window = Some(OpWindow { op, values, fresh: true });
        }
    }
    if let Some(win) = &mut st.op_window {
        let (mut open, mut apply) = (true, false);
        egui::Window::new(win.op.name())
            .id(Id::new("pr_op_window"))
            .pivot(Align2::CENTER_CENTER)
            .default_pos(at)
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ui.ctx(), |ui| {
                egui::Grid::new("pr_op_values").num_columns(2).show(ui, |ui| {
                    for (k, (label, _)) in win.op.fields().iter().enumerate() {
                        ui.label(*label);
                        let edit = ui.add(egui::TextEdit::singleline(&mut win.values[k]).desired_width(72.0));
                        if k == 0 && std::mem::take(&mut win.fresh) {
                            edit.request_focus();
                        }
                        apply |= edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.end_row();
                    }
                });
                apply |= ui.button("OK").clicked();
            });
        if apply {
            run_op(notes, &mut st.selected, win.op, &win.values, grid_len, ptr.seed());
        }
        if apply || !open {
            st.op_window = None;
        }
    }
}
