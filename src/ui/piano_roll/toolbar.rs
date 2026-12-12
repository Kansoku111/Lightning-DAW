//! The toolbar: the tools, the track's volume and name left, what the pen puts down and the
//! grid right.

use super::{roll_palette, EditorState};
use crate::model::automation::{fader_db_to_norm, fader_norm_to_db};
use crate::model::controls::Shape;
use crate::model::pen::{self, PenDefaults};
use crate::model::quantize::{grid_name, Quantize};
use crate::model::step_input::{Step, StepInput};
use crate::theme::{
    flat_widgets, s1_db_drag, s1_glyph, s1_icon_button, s1_mini_fader, s1_toggle_button,
    velocity_color, MiniFaderMove, NoteColors, S1Colors, S1Icon,
};
use crate::ui::command::{self, Cmd};
use crate::ui::control_lane::paint_shape;
use crate::ui::Tool;
use egui::{
    Align, Color32, FontId, Id, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, UiBuilder, Vec2,
};

/// Width of the two mini faders.
const FADER_W: f32 = 64.0;
/// A toolbar narrower than this has no room for them: their numbers are left to drag.
const FADERS_FROM: f32 = 900.0;

/// The track the toolbar is about.
pub(super) struct Head<'a> {
    /// The track's color
    pub color: Color32,
    /// The track's name (and its part's)
    pub title: String,
    /// The level of the track's mixer channel (the one the console's fader moves); None
    /// when there is no instrument track
    pub volume_db: Option<&'a mut f32>,
}

/// True when the volume was taken hold of: the track is then selected, as by the console.
pub(super) fn toolbar(
    ui: &mut Ui,
    st: &mut EditorState,
    quantize: &mut Quantize,
    rect: Rect,
    playhead: f64,
    head: Head<'_>,
) -> bool {
    let fader_w = if rect.width() < FADERS_FROM { 0.0 } else { FADER_W };
    // The right side first: the left side has what it leaves
    let right_from = pen_and_grid(ui, st, quantize, rect, fader_w);
    let left = Rect::from_min_max(rect.min, Pos2::new(right_from, rect.bottom()));
    tools(ui, st, quantize, left, playhead, head, fader_w)
}

/// The toolbar while no track is open: only the volume, greyed out.
pub(super) fn idle_toolbar(ui: &mut Ui, rect: Rect) {
    let mut lt = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(6.0, 4.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    lt.spacing_mut().item_spacing.x = 2.0;
    volume(&mut lt, None, FADER_W);
}

/// The track's volume: its sign, the fader and the level in dB. Worked like the console's
/// fader, on the same value.
fn volume(ui: &mut Ui, volume_db: Option<&mut f32>, fader_w: f32) -> bool {
    let enabled = volume_db.is_some();
    let mut none = f32::NEG_INFINITY;
    let db = volume_db.unwrap_or(&mut none);
    let mut taken = false;
    ui.add_enabled_ui(enabled, |ui| {
        s1_glyph(ui, S1Icon::Monitor, S1Colors::TEXT_SECONDARY()).on_hover_text("音量");
        if fader_w > 0.0 {
            let unity = fader_db_to_norm(0.0);
            let fill = S1Colors::ACCENT();
            let fader = s1_mini_fader(ui, "pr_volume", fader_w, Some(unity), |asked| {
                match asked {
                    Some(MiniFaderMove::Reset) => *db = 0.0,
                    Some(MiniFaderMove::Drag(share)) => {
                        *db = fader_norm_to_db((fader_db_to_norm(*db) + share).clamp(0.0, 1.0));
                    }
                    Some(MiniFaderMove::Wheel(way)) => *db = (*db + 0.5 * way).clamp(-60.0, 10.0),
                    None => {}
                }
                let norm = if enabled { fader_db_to_norm(*db) } else { 0.0 };
                (norm, fill)
            });
            taken |= fader.drag_started() || fader.clicked();
            fader.on_hover_text("音量");
        }
        // The same number field as on the console's strips
        if enabled {
            taken |= s1_db_drag(ui, db, -60.0, 10.0, 10.0).changed();
        } else {
            ui.add_sized(Vec2::new(30.0, 14.0), egui::Label::new(RichText::new("–").size(10.0)));
        }
    });
    taken
}

/// The velocity of the notes the pen puts down next, on the MIDI scale of 0..127. A note of
/// velocity 0 would be a note off, so the lowest to choose is 1. Laid out right to left.
fn pen_velocity(ui: &mut Ui, pen: &mut PenDefaults, fader_w: f32) {
    ui.scope(|ui| {
        flat_widgets(ui);
        ui.style_mut().override_font_id = Some(FontId::proportional(10.5));
        ui.spacing_mut().button_padding = Vec2::new(2.0, 0.0);
        ui.spacing_mut().interact_size = Vec2::new(26.0, 14.0);
        ui.add(egui::DragValue::new(&mut pen.velocity).range(1..=127).speed(0.5))
            .on_hover_text("ベロシティ");
    });
    if fader_w > 0.0 {
        let ctx = ui.ctx().clone();
        let bar = s1_mini_fader(ui, "pr_velocity", fader_w, None, |asked| {
            match asked {
                Some(MiniFaderMove::Reset) => pen.velocity = PenDefaults::default().velocity,
                Some(MiniFaderMove::Wheel(way)) => {
                    pen.velocity = (f32::from(pen.velocity) + way).clamp(1.0, 127.0) as u8;
                }
                Some(MiniFaderMove::Drag(share)) => {
                    // A drag can be finer than one step of velocity: what is left over is
                    // kept for the next frame, while the velocity is still the one it made
                    let held = Id::new("pr_velocity_drag");
                    let now = ctx
                        .data(|d| d.get_temp::<f32>(held))
                        .filter(|v| v.round() == f32::from(pen.velocity))
                        .unwrap_or(f32::from(pen.velocity));
                    let next = (now + share * 127.0).clamp(1.0, 127.0);
                    ctx.data_mut(|d| d.insert_temp(held, next));
                    pen.velocity = next.round() as u8;
                }
                None => {}
            }
            (f32::from(pen.velocity) / 127.0, velocity_color(pen.velocity))
        });
        bar.on_hover_text("ベロシティ");
    }
    ui.label(RichText::new("Vel").size(10.5).color(S1Colors::TEXT_SECONDARY()))
        .on_hover_text("ベロシティ");
}

/// Left: the tools, the event list, the shape drawn in the lanes, step input, the track.
fn tools(
    ui: &mut Ui,
    st: &mut EditorState,
    quantize: &Quantize,
    rect: Rect,
    playhead: f64,
    head: Head<'_>,
    fader_w: f32,
) -> bool {
    let pal = roll_palette();
    let mut lt = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(6.0, 4.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    lt.spacing_mut().item_spacing.x = 2.0;
    for (icon, choice, name) in [
        (S1Icon::Pointer, Tool::Arrow, "選択"),
        (S1Icon::Pencil, Tool::Pen, "ペン"),
        (S1Icon::Knife, Tool::Split, "分割"),
        (S1Icon::Eraser, Tool::Eraser, "消しゴム"),
        (S1Icon::Monitor, Tool::Listen, "リッスン"),
    ] {
        if s1_icon_button(&mut lt, icon, st.tool == choice, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label(name, Cmd::Tool(choice)))
            .clicked()
        {
            st.tool = choice;
        }
    }
    lt.add_space(6.0);
    if s1_icon_button(&mut lt, S1Icon::List, st.events_shown, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
        .on_hover_text(command::label("イベントリスト", Cmd::EventList))
        .clicked()
    {
        st.events_shown = !st.events_shown;
    }
    // How the pen draws in the lanes below
    let (shape_rect, shape_resp) = lt.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    let shape_popup = Id::new("pr_shape");
    lt.painter().rect_filled(
        shape_rect,
        crate::theme::rad(4),
        if shape_resp.hovered() { pal.button_hover } else { pal.button },
    );
    paint_shape(lt.painter(), shape_rect, st.shape, pal.text);
    if shape_resp.clicked() {
        lt.memory_mut(|m| m.toggle_popup(shape_popup));
    }
    egui::popup::popup_below_widget(
        &lt,
        shape_popup,
        &shape_resp,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(120.0);
            for shape in Shape::ALL {
                if ui.selectable_label(st.shape == shape, shape.name()).clicked() {
                    st.shape = shape;
                }
            }
        },
    );
    shape_resp.on_hover_text("描く形");
    // Step input, and its Back / Next while it is on
    if s1_icon_button(&mut lt, S1Icon::Keyboard, st.step.is_some(), S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
        .on_hover_text("ステップ入力")
        .clicked()
    {
        st.step = match st.step {
            Some(_) => None,
            None => {
                let g = quantize.grid();
                Some(StepInput::new((playhead / g).floor() * g))
            }
        };
        st.step_events.clear();
    }
    if st.step.is_some() {
        for forward in [false, true] {
            if step_button(&mut lt, forward).clicked() {
                st.step_events.push(if forward { Step::Next } else { Step::Back });
            }
        }
    }
    lt.add_space(8.0);
    let taken = volume(&mut lt, head.volume_db, fader_w);
    lt.add_space(6.0);
    let (swatch, _) = lt.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::hover());
    lt.painter().rect_filled(swatch, crate::theme::rad(2), head.color);
    lt.add_space(4.0);
    let name = RichText::new(head.title).size(11.5).color(S1Colors::TEXT_PRIMARY());
    lt.add(egui::Label::new(name).truncate());
    taken
}

/// Right: the pen's length and velocity, the quantize program, note colors, snap, the grid.
/// Returns where it begins.
fn pen_and_grid(
    ui: &mut Ui,
    st: &mut EditorState,
    quantize: &mut Quantize,
    rect: Rect,
    fader_w: f32,
) -> f32 {
    let mut tb = ui.new_child(
        UiBuilder::new()
            .max_rect(rect.shrink2(Vec2::new(8.0, 4.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    tb.spacing_mut().item_spacing.x = 2.0;
    // Right to left; keys 1-6 pick 1/1 .. 1/32
    for (label, g) in [
        ("1/32", 0.125),
        ("1/16", 0.25),
        ("1/8", 0.5),
        ("1/4", 1.0),
        ("1/2", 2.0),
        ("1/1", 4.0),
    ] {
        if s1_toggle_button(
            &mut tb,
            label,
            (quantize.grid() - g).abs() < 1e-9,
            S1Colors::ACCENT(),
            Vec2::new(34.0, 18.0),
        )
        .clicked()
        {
            st.set_grid(quantize, g);
        }
    }
    tb.add_space(6.0);
    if s1_icon_button(&mut tb, S1Icon::Magnet, st.snap, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
        .on_hover_text(command::label("スナップ", Cmd::Snap))
        .clicked()
    {
        st.snap = !st.snap;
    }
    if s1_toggle_button(
        &mut tb,
        "色",
        st.note_colors == NoteColors::Velocity,
        S1Colors::ACCENT(),
        Vec2::new(22.0, 18.0),
    )
    .on_hover_text("ノートの色: ベロシティ / トラックの色")
    .clicked()
    {
        st.note_colors = match st.note_colors {
            NoteColors::Velocity => NoteColors::Track,
            NoteColors::Track => NoteColors::Velocity,
        };
    }
    // Quantize program A-G, left of the grid it holds
    let current = quantize.current;
    let programs = quantize.programs;
    let letter = Quantize::letter(current).to_string();
    egui::menu::menu_custom_button(
        &mut tb,
        egui::Button::new(egui::RichText::new(letter).size(10.0)).min_size(Vec2::new(20.0, 18.0)),
        |ui| {
            for (i, &g) in programs.iter().enumerate() {
                let cmd = Cmd::QuantizeProgram(i as u8 + 1);
                let text = format!("{}  {}", Quantize::letter(i), grid_name(g));
                if ui
                    .selectable_label(i == current, command::label(&text, cmd))
                    .clicked()
                {
                    st.select_quantize_program(quantize, i);
                    ui.close_menu();
                }
            }
        },
    )
    .response
    .on_hover_text("クオンタイズ設定");
    tb.add_space(10.0);
    pen_velocity(&mut tb, &mut st.pen, fader_w);
    tb.add_space(8.0);
    let mut ticks = pen::to_ticks(st.pen.length);
    if tb
        .add(egui::DragValue::new(&mut ticks).range(1..=7680).prefix("♪ "))
        .on_hover_text("長さ (Tick)")
        .changed()
    {
        st.pen.length = pen::from_ticks(ticks);
    }
    tb.min_rect().left()
}

/// Back / Next of the step input: a triangle pointing that way.
fn step_button(ui: &mut Ui, forward: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::click());
    let pal = roll_palette();
    let bg = if resp.hovered() { pal.button_hover } else { pal.button };
    ui.painter().rect_filled(rect, crate::theme::rad(4), bg);
    let c = rect.center();
    let d = if forward { 1.0 } else { -1.0 };
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(c.x + 4.0 * d, c.y),
            Pos2::new(c.x - 3.0 * d, c.y - 4.5),
            Pos2::new(c.x - 3.0 * d, c.y + 4.5),
        ],
        pal.text,
        Stroke::NONE,
    ));
    resp
}
