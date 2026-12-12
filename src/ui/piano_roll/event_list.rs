use super::{note_name, roll_palette, EditorState, EVENT_ROW_H, RULER_H};
use crate::model::event_list::{bbt_text, eval, parse_pitch, parse_position};
use crate::model::pen;
use crate::model::session::MidiNote;
use crate::ui::command::NavMode;
use egui::{Align2, Color32, CornerRadius, FontId, Id, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

#[derive(Default)]
pub(super) struct EventList {
    scroll: f32,
    /// The cell being typed in
    cell: Option<Cell>,
    /// A note name typed to add a note at the song cursor
    add: String,
    /// The selection focus the list last scrolled to
    followed: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Column {
    Position,
    Pitch,
    Length,
    Velocity,
}

pub(super) struct Cell {
    note: usize,
    column: Column,
    text: String,
    fresh: bool,
}

/// The event list: one row per note in time order. Click selects, double
/// click types a value, the last row adds a note by name at the song cursor.
/// Returns a note picked here, to bring into view.
pub(super) fn event_list(
    ui: &mut Ui,
    st: &mut EditorState,
    notes: &mut Vec<MidiNote>,
    rect: Rect,
    playhead: f64,
    color: Color32,
) -> Option<usize> {
    let pal = roll_palette();
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::ZERO, pal.events);
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|&a, &b| {
        notes[a].start.total_cmp(&notes[b].start).then(notes[a].pitch.cmp(&notes[b].pitch))
    });
    let add_row = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - EVENT_ROW_H - 4.0), rect.max);
    let rows = Rect::from_min_max(rect.min + Vec2::new(0.0, RULER_H), Pos2::new(rect.right(), add_row.top()));
    // Columns: position, note, length (ticks), velocity
    let edges = [6.0, 72.0, 112.0, 156.0, rect.width() - 6.0];
    let cell_rect = |top: f32, k: usize| {
        Rect::from_min_max(
            Pos2::new(rect.left() + edges[k], top),
            Pos2::new(rect.left() + edges[k + 1] - 4.0, top + EVENT_ROW_H),
        )
    };
    let total = order.len() as f32 * EVENT_ROW_H;
    let ev = &mut st.events;
    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| rows.contains(h)) {
        ev.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    // Follow the selection made elsewhere
    let focus = st.selected.focus();
    if focus != ev.followed {
        ev.followed = focus;
        if let Some(k) = focus.and_then(|f| order.iter().position(|&i| i == f)) {
            let top = k as f32 * EVENT_ROW_H;
            if top < ev.scroll || top + EVENT_ROW_H > ev.scroll + rows.height() {
                ev.scroll = top - rows.height() / 2.0;
            }
        }
    }
    ev.scroll = ev.scroll.clamp(0.0, (total - rows.height()).max(0.0));
    let first = (ev.scroll / EVENT_ROW_H) as usize;
    let modifiers = ui.input(|i| i.modifiers);
    let mut picked = None;
    let rp = ui.painter_at(rows);
    for (k, &i) in order.iter().enumerate().skip(first) {
        let top = rows.top() + k as f32 * EVENT_ROW_H - ev.scroll;
        if top > rows.bottom() {
            break;
        }
        let row = Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(rect.width(), EVENT_ROW_H));
        let selected = st.selected.contains(&i);
        if selected {
            rp.rect_filled(row, CornerRadius::ZERO, color.gamma_multiply(0.35));
        }
        if focus == Some(i) {
            rp.rect_stroke(row.shrink(0.5), CornerRadius::ZERO, Stroke::new(1.0_f32, color), StrokeKind::Inside);
        }
        let n = notes[i];
        let texts = [
            bbt_text(n.start),
            note_name(n.pitch),
            pen::to_ticks(n.length).to_string(),
            n.velocity.to_string(),
        ];
        let columns = [Column::Position, Column::Pitch, Column::Length, Column::Velocity];
        for (c, text) in texts.iter().enumerate() {
            let r = cell_rect(top, c);
            let typing = ev.cell.as_ref().is_some_and(|e| e.note == i && e.column == columns[c]);
            if !typing {
                rp.text(
                    Pos2::new(if c == 0 { r.left() } else { r.right() }, r.center().y),
                    if c == 0 { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER },
                    text,
                    FontId::monospace(10.5),
                    if selected { pal.text } else { pal.text_dim },
                );
            }
            let resp = ui.interact(r.intersect(rows), Id::new(("pr_event", i, c)), Sense::click());
            if resp.double_clicked() {
                ev.cell = Some(Cell { note: i, column: columns[c], text: text.clone(), fresh: true });
            } else if resp.clicked() {
                let ids: Vec<usize> = order.clone();
                let mode = if modifiers.shift {
                    NavMode::Extend
                } else if modifiers.command {
                    NavMode::Focus
                } else {
                    NavMode::Move
                };
                if mode == NavMode::Focus {
                    st.selected.toggle(i);
                } else {
                    st.selected.go(&ids, i, mode);
                }
                ev.followed = st.selected.focus();
                picked = Some(i);
            }
        }
    }

    // Typing in a cell: Enter puts the value in, leaving the cell drops it
    if let Some(cell) = &mut ev.cell {
        let k = order.iter().position(|&i| i == cell.note);
        let c = cell.column as usize;
        let mut done = k.is_none();
        if let Some(k) = k {
            let top = rows.top() + k as f32 * EVENT_ROW_H - ev.scroll;
            let r = cell_rect(top, c).expand2(Vec2::new(3.0, 0.0));
            let edit = ui.put(
                r,
                egui::TextEdit::singleline(&mut cell.text)
                    .font(FontId::monospace(10.5))
                    .margin(Vec2::new(2.0, 1.0)),
            );
            if std::mem::take(&mut cell.fresh) {
                edit.request_focus();
            } else if edit.lost_focus() {
                done = true;
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let n = &mut notes[cell.note];
                    let t = &cell.text;
                    match cell.column {
                        Column::Position => {
                            if let Some(b) = parse_position(t, n.start) {
                                n.start = b;
                            }
                        }
                        Column::Pitch => {
                            if let Some(v) = parse_pitch(t, n.pitch) {
                                n.pitch = v;
                            }
                        }
                        Column::Length => {
                            if let Some(v) = eval(t, pen::to_ticks(n.length) as f64) {
                                n.length = pen::from_ticks(v.round() as i64).max(pen::MIN_LEN);
                            }
                        }
                        Column::Velocity => {
                            if let Some(v) = eval(t, f64::from(n.velocity)) {
                                n.velocity = v.round().clamp(1.0, 127.0) as u8;
                            }
                        }
                    }
                }
            }
        }
        if done {
            ev.cell = None;
        }
    }

    // The last row: a note name adds a note at the song cursor
    p.line_segment(
        [Pos2::new(rect.left(), add_row.top()), Pos2::new(rect.right(), add_row.top())],
        Stroke::new(1.0_f32, pal.divider),
    );
    let at = playhead.max(0.0);
    p.text(
        Pos2::new(rect.left() + edges[0], add_row.center().y),
        Align2::LEFT_CENTER,
        bbt_text(at),
        FontId::monospace(10.5),
        pal.text_muted,
    );
    let r = Rect::from_min_max(
        Pos2::new(rect.left() + edges[1] - 3.0, add_row.top() + 2.0),
        Pos2::new(rect.left() + edges[2] - 1.0, add_row.bottom() - 2.0),
    );
    let add = ui.put(
        r,
        egui::TextEdit::singleline(&mut ev.add)
            .hint_text("+")
            .font(FontId::monospace(10.5))
            .margin(Vec2::new(2.0, 1.0)),
    );
    if add.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if let Some(pitch) = parse_pitch(&ev.add, 60) {
            notes.push(MidiNote::new(pitch, at, st.pen.length, st.pen.velocity));
            st.selected.only(notes.len() - 1);
            ev.add.clear();
            // Ready for the next note of the chord
            add.request_focus();
        }
    }
    picked
}
