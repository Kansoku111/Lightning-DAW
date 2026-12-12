//! Edits on the notes: the right-click menu and the batch edits.

use super::EditorState;
use crate::model::note_ops::{self, Change};
use crate::model::pen;
use crate::model::session::MidiNote;
use crate::ui::command::{self, Cmd};
use crate::ui::selection::Selection;
use crate::ui::{EditCmd, NoteOp};
use egui::Ui;

pub(super) fn delete_notes(notes: &mut Vec<MidiNote>, selected: &mut Selection<usize>) {
    let mut idx = selected.items().to_vec();
    selected.clear();
    idx.sort_unstable_by(|a, b| b.cmp(a));
    for i in idx {
        if i < notes.len() {
            notes.remove(i);
        }
    }
}

pub(super) fn transpose(notes: &mut [MidiNote], selected: &[usize], semitones: i32) {
    for &j in selected {
        notes[j].pitch = (notes[j].pitch as i32 + semitones).clamp(0, 127) as u8;
    }
}

/// The select tool's right-click menu.
pub(super) fn edit_menu(
    ui: &mut Ui,
    st: &mut EditorState,
    count: usize,
    delete_selected: &mut bool,
    quantize: &mut Option<f64>,
    onion: Option<&mut bool>,
) {
    let has_sel = !st.selected.is_empty();
    for (text, cmd, enabled) in [
        ("切り取り", EditCmd::Cut, has_sel),
        ("コピー", EditCmd::Copy, has_sel),
        ("貼り付け", EditCmd::Paste, !st.clipboard.is_empty()),
        ("複製", EditCmd::Duplicate, has_sel),
    ] {
        let text = command::label(text, Cmd::Edit(cmd));
        if ui.add_enabled(enabled, egui::Button::new(text)).clicked() {
            st.pending.push(cmd);
            ui.close_menu();
        }
    }
    ui.separator();
    if ui
        .add_enabled(
            has_sel,
            egui::Button::new(command::label("削除", Cmd::Edit(EditCmd::Delete))),
        )
        .clicked()
    {
        *delete_selected = true;
        ui.close_menu();
    }
    if ui.button("クオンタイズ").clicked() {
        *quantize = Some(1.0);
        ui.close_menu();
    }
    if ui
        .button(command::label("クオンタイズ 50%", Cmd::Edit(EditCmd::QuantizeHalf)))
        .clicked()
    {
        *quantize = Some(0.5);
        ui.close_menu();
    }
    for (text, cmd, enabled) in [
        ("タイミングを戻す", EditCmd::RestoreTiming, true),
        ("結合", EditCmd::Merge, st.selected.items().len() > 1),
    ] {
        let button = egui::Button::new(command::label(text, Cmd::Edit(cmd)));
        if ui.add_enabled(enabled, button).clicked() {
            st.pending.push(cmd);
            ui.close_menu();
        }
    }
    if ui
        .button(command::label("すべて選択", Cmd::Edit(EditCmd::SelectAll)))
        .clicked()
    {
        st.selected.set_all((0..count).collect());
        ui.close_menu();
    }
    ui.separator();
    for (text, ops) in [("加工", &NoteOp::EDITS[..]), ("絞り込み", &NoteOp::FILTERS[..])] {
        ui.menu_button(text, |ui| {
            for &op in ops {
                let enabled = has_sel || NoteOp::FILTERS.contains(&op);
                if ui.add_enabled(enabled, egui::Button::new(op.name())).clicked() {
                    st.ops.push(op);
                    ui.close_menu();
                }
            }
        });
    }
    // The onion skin notes inside the selection, copied to this track
    if let Some(take) = onion {
        ui.separator();
        if ui
            .add_enabled(st.area.is_some() || has_sel, egui::Button::new("重ねた音符を写す"))
            .clicked()
        {
            *take = true;
            ui.close_menu();
        }
    }
}

/// Runs a batch edit on the selection. Narrowing starts from all notes when
/// none is selected.
pub(super) fn run_op(
    notes: &mut [MidiNote],
    selected: &mut Selection<usize>,
    op: NoteOp,
    values: &[String],
    grid: f64,
    seed: u64,
) {
    let sel: Vec<usize> = selected.iter().copied().collect();
    if sel.is_empty() && !NoteOp::FILTERS.contains(&op) {
        return;
    }
    let which = note_ops::targets(notes.len(), &sel);
    let num = |k: usize| {
        let default = op.fields().get(k).and_then(|(_, v)| v.parse().ok()).unwrap_or(0.0);
        values.get(k).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(default)
    };
    let beats = |k: usize| pen::from_ticks(num(k).round() as i64);
    let change = |k: usize| values.get(k).and_then(|v| Change::parse(v));
    let narrowed = match op {
        NoteOp::Batch => {
            note_ops::batch(notes, &which, change(0), change(1), change(2));
            None
        }
        NoteOp::Compress => {
            note_ops::compress(notes, &which, num(0) / 100.0);
            None
        }
        NoteOp::StrumUp | NoteOp::StrumDown => {
            note_ops::strum(notes, &which, beats(0), op == NoteOp::StrumUp);
            None
        }
        NoteOp::Humanize => {
            note_ops::humanize(notes, &which, beats(0), num(1), seed);
            None
        }
        NoteOp::FixOverlaps => {
            note_ops::fix_overlaps(notes, &which);
            None
        }
        NoteOp::Reverse => {
            note_ops::reverse(notes, &which);
            None
        }
        NoteOp::Swing => {
            note_ops::swing_quantize(notes, &which, grid, num(0));
            None
        }
        NoteOp::ChordTop | NoteOp::ChordBottom => {
            Some(note_ops::chord_edge(notes, &which, op == NoteOp::ChordTop))
        }
        NoteOp::OnBeat | NoteOp::OffBeat => {
            Some(note_ops::on_beat(notes, &which, op == NoteOp::OnBeat))
        }
        NoteOp::LengthRange => Some(note_ops::length_range(notes, &which, beats(0), beats(1))),
    };
    if let Some(keep) = narrowed {
        selected.set_all(keep);
    }
}
