//! The step grid the editor shows for a pattern event.
//!
//! Click: note on / off. Drag: more notes (melodic: a longer one). Shift+drag:
//! tie. Ctrl+click: accent. Right-click: the pattern and row operations.

use crate::audio::engine::AudioEngine;
use crate::model::pattern::{Pattern, ACCENTED, NORMAL, RESOLUTIONS, STEP_RANGE};
use crate::model::session::{ClipContent, ClipId, MidiNote, Session};
use crate::theme::S1Colors;
use crate::ui::command::{self, Cmd};
use crate::ui::piano_roll::{note_name, EditorState};
use crate::ui::{EditCmd, Tool};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Pos2, Rect, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};

const TOOLBAR_H: f32 = 26.0;
const HEAD_H: f32 = 16.0;
const NAMES_W: f32 = 74.0;
const ROW_H: f32 = 18.0;
const STEP_W: std::ops::RangeInclusive<f32> = 16.0..=48.0;

/// General MIDI drums: the rows of a drum pattern, kick at the bottom.
const DRUMS: [(u8, &str); 12] = [
    (51, "Ride"),
    (49, "Crash"),
    (48, "Tom Hi"),
    (45, "Tom Mid"),
    (41, "Tom Low"),
    (46, "Hat Open"),
    (44, "Hat Pedal"),
    (42, "Hat"),
    (39, "Clap"),
    (38, "Snare"),
    (37, "Rim"),
    (36, "Kick"),
];

#[derive(Default)]
pub struct PatternGrid {
    drag: Option<Drag>,
    /// The row picked by its name or a right-click (Delete clears it)
    row: Option<u8>,
    scroll: Vec2,
    /// What the scroll position was set up for: event and melodic rows
    shown: Option<(ClipId, bool)>,
}

#[derive(Clone, Copy)]
enum Drag {
    Erase { pitch: u8 },
    Paint { pitch: u8 },
    Length { pitch: u8, from: u32, velocity: u8 },
}

/// The pitches of the rows, top to bottom.
fn rows(p: &Pattern, notes: &[MidiNote]) -> Vec<u8> {
    if p.melodic {
        return (0..=127).rev().collect();
    }
    let mut rows: Vec<u8> = DRUMS.iter().map(|d| d.0).chain(notes.iter().map(|n| n.pitch)).collect();
    rows.sort_unstable_by(|a, b| b.cmp(a));
    rows.dedup();
    rows
}

fn row_name(p: &Pattern, pitch: u8) -> String {
    DRUMS
        .iter()
        .find(|d| !p.melodic && d.0 == pitch)
        .map_or_else(|| note_name(pitch), |d| d.1.to_string())
}

enum RowOp {
    Every(u32),
    Shift,
    Clear,
}

fn row_op(p: &Pattern, notes: &mut Vec<MidiNote>, pitch: u8, op: RowOp) {
    match op {
        RowOp::Every(n) => {
            notes.retain(|x| x.pitch != pitch);
            for step in (0..p.steps).step_by(n as usize) {
                p.put(notes, pitch, step, step, NORMAL);
            }
        }
        // One step to the right, around the end
        RowOp::Shift => {
            for x in notes.iter_mut().filter(|x| x.pitch == pitch) {
                let step = p.step_of(x.start);
                if step < p.steps {
                    x.start = ((step + 1) % p.steps) as f64 * p.step;
                }
            }
        }
        RowOp::Clear => notes.retain(|x| x.pitch != pitch),
    }
}

pub fn draw_pattern_editor(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut EditorState,
    engine: &AudioEngine,
    playhead: f64,
    tool: Tool,
) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let (pressed, any_pressed, down, pointer, modifiers) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.any_pressed(),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            i.modifiers,
        )
    });
    if any_pressed {
        st.focused = pointer.is_some_and(|p| full.contains(p));
    }
    st.forget_view();

    let Some(id) = st.clip else {
        return;
    };
    let Some((ti, ci)) = session.tracks.iter().enumerate().find_map(|(ti, t)| {
        let ci = t.clips.iter().position(|c| c.id == id && c.pattern.is_some())?;
        Some((ti, ci))
    }) else {
        return;
    };
    let track_id = session.tracks[ti].id;
    let rgb = session.tracks[ti].color;
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let title = format!("{}  ·  {}", session.tracks[ti].name, session.tracks[ti].clips[ci].name);
    let clip = &mut session.tracks[ti].clips[ci];
    let Some(mut p) = clip.pattern else {
        return;
    };

    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, S1Colors::BG_DEEP());
    let toolbar = Rect::from_min_size(full.min, Vec2::new(full.width(), TOOLBAR_H));
    painter.rect_filled(toolbar, CornerRadius::ZERO, S1Colors::BG_HEADER());
    painter.rect_filled(
        Rect::from_min_size(toolbar.min + Vec2::new(8.0, 7.0), Vec2::new(12.0, 12.0)),
        crate::theme::rad(2),
        color,
    );
    painter.text(
        toolbar.min + Vec2::new(26.0, TOOLBAR_H / 2.0),
        Align2::LEFT_CENTER,
        title,
        FontId::proportional(11.5),
        S1Colors::TEXT_PRIMARY(),
    );

    // ---------- Settings ----------
    let mut tb = ui.new_child(
        UiBuilder::new()
            .max_rect(toolbar.shrink2(Vec2::new(8.0, 3.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    tb.spacing_mut().item_spacing.x = 6.0;
    let percent = |value: &mut f32, name: &'static str, max: f32, ui: &mut Ui| {
        let mut shown = *value * 100.0;
        let drag = egui::DragValue::new(&mut shown)
            .range(0.0..=max)
            .max_decimals(0)
            .prefix(name)
            .suffix("%");
        if ui.add(drag).changed() {
            *value = shown / 100.0;
        }
    };
    percent(&mut p.accent, "Accent ", 100.0, &mut tb);
    percent(&mut p.gate, "Gate ", 200.0, &mut tb);
    percent(&mut p.swing, "Swing ", 100.0, &mut tb);
    let resolution = RESOLUTIONS
        .iter()
        .find(|r| (r.1 - p.step).abs() < 1e-9)
        .map_or("?", |r| r.0);
    egui::ComboBox::from_id_salt("pattern_resolution")
        .width(52.0)
        .selected_text(resolution)
        .show_ui(&mut tb, |ui| {
            for (name, step) in RESOLUTIONS {
                ui.selectable_value(&mut p.step, step, name);
            }
        });
    tb.add(
        egui::DragValue::new(&mut p.steps)
            .range(STEP_RANGE)
            .speed(0.1)
            .suffix(" ステップ"),
    );
    // Right to left: shows as "Drum | Melody"
    tb.selectable_value(&mut p.melodic, true, "Melody");
    tb.selectable_value(&mut p.melodic, false, "Drum");
    if Some(p) != clip.pattern {
        clip.set_pattern(p);
    }

    let clip_start = clip.start;
    let clip_end = clip.end();
    let ClipContent::Midi { notes } = &mut clip.content else {
        return;
    };

    // ---------- Layout ----------
    let head = Rect::from_min_max(
        Pos2::new(full.left() + NAMES_W, toolbar.bottom()),
        Pos2::new(full.right(), toolbar.bottom() + HEAD_H),
    );
    let grid = Rect::from_min_max(Pos2::new(head.left(), head.bottom()), full.right_bottom());
    let names = Rect::from_min_max(
        Pos2::new(full.left(), grid.top()),
        Pos2::new(grid.left() - 1.0, grid.bottom()),
    );
    let rows = rows(&p, notes);
    let step_w = (grid.width() / p.steps as f32).clamp(*STEP_W.start(), *STEP_W.end());

    if st.grid.shown != Some((id, p.melodic)) {
        st.grid.shown = Some((id, p.melodic));
        st.grid.row = None;
        st.grid.drag = None;
        st.grid.scroll = Vec2::ZERO;
        // Rows with notes (a new pattern: around middle C, or the kick) in view
        let middle = if notes.is_empty() {
            if p.melodic { 64 } else { 40 }
        } else {
            (notes.iter().map(|n| n.pitch as u32).sum::<u32>() / notes.len() as u32) as u8
        };
        let row = rows.iter().position(|&r| r <= middle).unwrap_or(rows.len());
        st.grid.scroll.y = row as f32 * ROW_H - grid.height() / 2.0;
    }
    let wheel = ui.input(|i| i.smooth_scroll_delta);
    if ui.rect_contains_pointer(full) {
        st.grid.scroll -= wheel;
    }
    let max_x = (p.steps as f32 * step_w - grid.width()).max(0.0);
    let max_y = (rows.len() as f32 * ROW_H - grid.height()).max(0.0);
    st.grid.scroll.x = st.grid.scroll.x.clamp(0.0, max_x);
    st.grid.scroll.y = st.grid.scroll.y.clamp(0.0, max_y);
    let scroll = st.grid.scroll;

    let cell_at = |pos: Pos2| -> (Option<u32>, Option<u8>) {
        let x = (pos.x - grid.left() + scroll.x) / step_w;
        let y = (pos.y - grid.top() + scroll.y) / ROW_H;
        let step = (x >= 0.0 && (x as u32) < p.steps).then_some(x as u32);
        let pitch = if y >= 0.0 { rows.get(y as usize).copied() } else { None };
        (step, pitch)
    };

    // ---------- Mouse ----------
    let grid_resp = ui.interact(grid, Id::new("pattern_grid"), Sense::click_and_drag());
    let names_resp = ui.interact(names, Id::new("pattern_rows"), Sense::click());
    let mut preview = None;
    if let Some(pos) = pointer {
        let (step, pitch) = cell_at(pos);
        if (names_resp.clicked() || names_resp.secondary_clicked()) && pitch.is_some() {
            st.grid.row = pitch;
            preview = pitch;
        }
        if grid_resp.secondary_clicked() {
            st.grid.row = pitch;
        }
        let on_grid = grid.contains(pos) && grid_resp.contains_pointer();
        if let (true, true, Some(step), Some(pitch)) = (pressed, on_grid, step, pitch) {
            st.grid.row = Some(pitch);
            let hit = p.note_at(notes, pitch, step);
            if tool == Tool::Eraser {
                st.grid.drag = Some(Drag::Erase { pitch });
            } else if modifiers.command {
                match hit {
                    Some(i) => {
                        let v = notes[i].velocity;
                        notes[i].velocity = if v > NORMAL { NORMAL } else { ACCENTED };
                    }
                    None => p.put(notes, pitch, step, step, ACCENTED),
                }
                preview = Some(pitch);
            } else if modifiers.shift {
                let (from, velocity) = hit.map_or((step, NORMAL), |i| {
                    (p.step_of(notes[i].start), notes[i].velocity)
                });
                p.put(notes, pitch, from, step, velocity);
                st.grid.drag = Some(Drag::Length {
                    pitch,
                    from,
                    velocity,
                });
            } else if hit.is_some() {
                st.grid.drag = Some(Drag::Erase { pitch });
            } else {
                p.put(notes, pitch, step, step, NORMAL);
                preview = Some(pitch);
                st.grid.drag = Some(if p.melodic {
                    Drag::Length {
                        pitch,
                        from: step,
                        velocity: NORMAL,
                    }
                } else {
                    Drag::Paint { pitch }
                });
            }
        }
        // The cell under the pointer, also on the frame of the press
        if let (Some(drag), Some(step)) = (st.grid.drag, step) {
            match drag {
                Drag::Erase { pitch: row } => {
                    // With Shift the eraser is free to change rows
                    let row = pitch.filter(|_| modifiers.shift).unwrap_or(row);
                    if let Some(i) = p.note_at(notes, row, step) {
                        notes.remove(i);
                    }
                }
                Drag::Paint { pitch } => {
                    if p.note_at(notes, pitch, step).is_none() {
                        p.put(notes, pitch, step, step, NORMAL);
                    }
                }
                Drag::Length {
                    pitch,
                    from,
                    velocity,
                } => {
                    let to = step.max(from);
                    let now = p.note_at(notes, pitch, from).map(|i| notes[i].length);
                    if now != Some((to - from + 1) as f64 * p.step) {
                        p.put(notes, pitch, from, to, velocity);
                    }
                }
            }
        }
    }
    if !down {
        st.grid.drag = None;
    }

    // ---------- Menu ----------
    let row = st.grid.row;
    let mut duplicate = false;
    let mut clear = false;
    let mut to_part = false;
    let mut op = None;
    grid_resp.union(names_resp).context_menu(|ui| {
        if ui
            .button(command::label("複製", Cmd::Edit(EditCmd::Duplicate)))
            .clicked()
        {
            duplicate = true;
            ui.close_menu();
        }
        if ui.button("すべて消去").clicked() {
            clear = true;
            ui.close_menu();
        }
        if let Some(row) = row {
            ui.separator();
            ui.weak(row_name(&p, row));
            for (text, what) in [
                ("全ステップ", RowOp::Every(1)),
                ("2ステップごと", RowOp::Every(2)),
                ("4ステップごと", RowOp::Every(4)),
                ("右へずらす", RowOp::Shift),
                ("消去", RowOp::Clear),
            ] {
                if ui.button(text).clicked() {
                    op = Some((row, what));
                    ui.close_menu();
                }
            }
        }
        ui.separator();
        if ui.button("パートに変換").clicked() {
            to_part = true;
            ui.close_menu();
        }
    });
    for cmd in std::mem::take(&mut st.pending) {
        match cmd {
            EditCmd::Duplicate => duplicate = true,
            EditCmd::Delete => {
                if let Some(row) = st.grid.row {
                    op = Some((row, RowOp::Clear));
                }
            }
            _ => {}
        }
    }
    if duplicate {
        p.duplicate(notes);
    }
    if clear {
        notes.clear();
    }
    if let Some((row, what)) = op {
        row_op(&p, notes, row, what);
    }

    // ---------- Drawing ----------
    let gp = ui.painter_at(grid);
    let hp = ui.painter_at(head);
    let np = ui.painter_at(names);
    let x_of = |step: f32| grid.left() + step * step_w - scroll.x;
    let playing = (playhead >= clip_start && playhead < clip_end).then(|| {
        let at = (playhead - clip_start + p.offset).rem_euclid(p.cycle());
        (at / p.step) as u32
    });
    let per_beat = (1.0 / p.step).round().max(1.0) as u32;
    for step in 0..p.steps {
        let x = x_of(step as f32);
        if x > grid.right() || x + step_w < grid.left() {
            continue;
        }
        let strong = (step / per_beat).is_multiple_of(2);
        if step % per_beat == 0 || p.steps <= 16 {
            hp.text(
                Pos2::new(x + step_w / 2.0, head.center().y),
                Align2::CENTER_CENTER,
                (step + 1).to_string(),
                FontId::proportional(9.5),
                S1Colors::TEXT_MUTED(),
            );
        }
        for (i, &pitch) in rows.iter().enumerate() {
            let y = grid.top() + i as f32 * ROW_H - scroll.y;
            if y > grid.bottom() || y + ROW_H < grid.top() {
                continue;
            }
            let cell = Rect::from_min_size(Pos2::new(x, y), Vec2::new(step_w, ROW_H)).shrink(1.0);
            let mut shade: u8 = if strong { 44 } else { 36 };
            if st.grid.row == Some(pitch) {
                shade += 8;
            }
            gp.rect_filled(cell, crate::theme::rad(2), Color32::from_gray(shade));
        }
        if playing == Some(step) {
            let height = (rows.len() as f32 * ROW_H - scroll.y).min(grid.height());
            gp.rect_filled(
                Rect::from_min_size(Pos2::new(x, grid.top()), Vec2::new(step_w, height)),
                CornerRadius::ZERO,
                Color32::from_white_alpha(18),
            );
        }
    }
    for n in notes.iter() {
        let first = p.step_of(n.start);
        let Some(row) = rows.iter().position(|&r| r == n.pitch).filter(|_| first < p.steps) else {
            continue;
        };
        let count = ((n.length / p.step).round().max(1.0) as u32).min(p.steps - first);
        let cell = Rect::from_min_size(
            Pos2::new(x_of(first as f32), grid.top() + row as f32 * ROW_H - scroll.y),
            Vec2::new(count as f32 * step_w, ROW_H),
        )
        .shrink(1.0);
        let accented = n.velocity > NORMAL;
        let fill = if accented {
            color.lerp_to_gamma(Color32::WHITE, 0.35)
        } else {
            color
        };
        gp.rect_filled(cell, crate::theme::rad(2), fill);
        if accented {
            gp.rect_stroke(
                cell,
                crate::theme::rad(2),
                Stroke::new(1.0_f32, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
    }
    for (i, &pitch) in rows.iter().enumerate() {
        let y = grid.top() + i as f32 * ROW_H - scroll.y;
        if y > names.bottom() || y + ROW_H < names.top() {
            continue;
        }
        let r = Rect::from_min_size(Pos2::new(names.left(), y), Vec2::new(names.width(), ROW_H));
        let picked = st.grid.row == Some(pitch);
        np.rect_filled(
            r.shrink2(Vec2::new(1.0, 1.0)),
            crate::theme::rad(2),
            if picked { S1Colors::BG_HEADER() } else { S1Colors::BG_DEEP() },
        );
        np.text(
            Pos2::new(r.left() + 6.0, r.center().y),
            Align2::LEFT_CENTER,
            row_name(&p, pitch),
            FontId::proportional(10.5),
            if picked { S1Colors::TEXT_PRIMARY() } else { S1Colors::TEXT_SECONDARY() },
        );
    }

    if let Some(pitch) = preview {
        st.preview(engine, track_id, pitch);
    }
    if to_part {
        if let Some((track, part)) = session.pattern_to_part(id) {
            st.open(track.id, part);
        }
    }
}
