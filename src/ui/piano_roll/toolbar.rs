//! The toolbar: the tools and the track's name left, what the pen puts down and the grid right.

use super::{roll_palette, EditorState};
use crate::model::controls::Shape;
use crate::model::pen;
use crate::model::quantize::{grid_name, Quantize};
use crate::model::step_input::{Step, StepInput};
use crate::theme::{s1_icon_button, s1_toggle_button, NoteColors, S1Colors, S1Icon};
use crate::ui::command::{self, Cmd};
use crate::ui::control_lane::paint_shape;
use crate::ui::Tool;
use egui::{Align, Color32, Id, Layout, Pos2, Rect, RichText, Sense, Stroke, Ui, UiBuilder, Vec2};

/// `title` is the track's name (and its part's); `color` the track's color.
pub(super) fn toolbar(
    ui: &mut Ui,
    st: &mut EditorState,
    quantize: &mut Quantize,
    rect: Rect,
    playhead: f64,
    color: Color32,
    title: String,
) {
    tools(ui, st, quantize, rect, playhead, color, title);
    pen_and_grid(ui, st, quantize, rect);
}

/// Left: the tools, the event list, the shape drawn in the lanes, step input, the track.
fn tools(
    ui: &mut Ui,
    st: &mut EditorState,
    quantize: &Quantize,
    rect: Rect,
    playhead: f64,
    color: Color32,
    title: String,
) {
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
    let (swatch, _) = lt.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::hover());
    lt.painter().rect_filled(swatch, crate::theme::rad(2), color);
    lt.add_space(4.0);
    lt.label(
        RichText::new(title).size(11.5).color(S1Colors::TEXT_PRIMARY()),
    );
}

/// Right: the pen's length and velocity, the quantize program, note colors, snap, the grid.
fn pen_and_grid(ui: &mut Ui, st: &mut EditorState, quantize: &mut Quantize, rect: Rect) {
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
    let mut velocity = st.pen.velocity;
    if tb
        .add(egui::DragValue::new(&mut velocity).range(1..=127).prefix("V "))
        .on_hover_text("ベロシティ")
        .changed()
    {
        st.pen.velocity = velocity;
    }
    let mut ticks = pen::to_ticks(st.pen.length);
    if tb
        .add(egui::DragValue::new(&mut ticks).range(1..=7680).prefix("♪ "))
        .on_hover_text("長さ (Tick)")
        .changed()
    {
        st.pen.length = pen::from_ticks(ticks);
    }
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
