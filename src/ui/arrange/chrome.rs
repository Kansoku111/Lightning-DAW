//! Around the lanes: the corner above the track headers and the horizontal scrollbar.

use super::paint::{bottom_corners, top_corners};
use super::view::{Panes, View};
use super::{ArrangeState, RULER_H};
use crate::model::session::{Session, TrackId};
use crate::theme::{flat_widgets, s1_frame, s1_icon_button, S1Colors, S1Icon, CARD_R};
use crate::ui::command::{self, Cmd};
use crate::ui::{add_track_menu, UiAction};
use egui::{
    Align, Align2, FontId, Id, Layout, Painter, Pos2, Rect, RichText, Sense, Stroke, Ui, UiBuilder, Vec2,
};

/// The corner above the track list: add a track, show and hide tracks, and the
/// switches for snap, autoscroll and ripple editing.
pub(super) fn corner(
    ui: &mut Ui,
    painter: &Painter,
    session: &mut Session,
    st: &mut ArrangeState,
    panes: Panes,
    actions: &mut Vec<UiAction>,
) {
    let Panes { corner, heads, lyric_h, .. } = panes;
    painter.rect_filled(corner, top_corners(), S1Colors::BG_HEADER());
    s1_frame(painter, corner.union(heads), crate::theme::rad(CARD_R), false);
    if lyric_h > 0.0 {
        painter.text(
            Pos2::new(corner.right() - 8.0, corner.bottom() - lyric_h / 2.0),
            Align2::RIGHT_CENTER,
            "歌詞",
            FontId::proportional(10.0),
            S1Colors::TEXT_MUTED(),
        );
    }
    // The buttons stay level with the ruler; the lanes under it label themselves
    let buttons = Rect::from_min_size(corner.min, Vec2::new(corner.width(), RULER_H));
    let mut cui = ui.new_child(
        UiBuilder::new()
            .max_rect(buttons.shrink2(Vec2::new(6.0, 2.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    flat_widgets(&mut cui);
    cui.menu_button(RichText::new("+").size(15.0), |ui| {
        add_track_menu(ui, actions)
    })
    .response
    .on_hover_text("トラックを追加");
    let all: Vec<(TrackId, String)> = session
        .tracks
        .iter()
        .filter(|t| t.has_timeline())
        .map(|t| (t.id, t.name.clone()))
        .collect();
    let list = egui::menu::menu_custom_button(
        &mut cui,
        egui::Button::new("").min_size(Vec2::new(20.0, 18.0)),
        |ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (id, name) in &all {
                    let mut shown = !session.is_hidden(*id);
                    if ui.checkbox(&mut shown, name).changed() {
                        actions.push(UiAction::ToggleTrackHidden(*id));
                    }
                }
            });
        },
    )
    .response
    .on_hover_text("トラックの表示");
    for dy in [-4.0, 0.0, 4.0] {
        let c = list.rect.center() + Vec2::new(0.0, dy);
        cui.painter().line_segment(
            [c - Vec2::new(5.0, 0.0), c + Vec2::new(5.0, 0.0)],
            Stroke::new(1.5_f32, S1Colors::TEXT_SECONDARY()),
        );
    }
    cui.with_layout(Layout::right_to_left(Align::Center), |ui| {
        if s1_icon_button(ui, S1Icon::Magnet, st.snap, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label("スナップ", Cmd::Snap))
            .clicked()
        {
            st.snap = !st.snap;
        }
        if s1_icon_button(ui, S1Icon::Follow, st.follow, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label("オートスクロール", Cmd::Autoscroll))
            .clicked()
        {
            st.follow = !st.follow;
        }
        let ripple = session.ripple_edit;
        if s1_icon_button(ui, S1Icon::Ripple, ripple, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label("リップル編集", Cmd::ToggleRipple))
            .clicked()
        {
            session.ripple_edit = !ripple;
        }
    });
}

/// The horizontal scrollbar: drag the thumb, or click to bring a place into view.
/// `total_beats` is the length the bar stands for.
pub(super) fn scrollbar(
    ui: &Ui,
    painter: &Painter,
    st: &mut ArrangeState,
    sbar: Rect,
    view: View,
    total_beats: f64,
) {
    let (scroll, view_beats) = (view.scroll, view.beats());
    let sresp = ui.interact(sbar, Id::new("arr_hscroll"), Sense::click_and_drag());
    let tw = sbar.width();
    let thumb_w = ((view_beats / total_beats) as f32 * tw).clamp(24.0, tw);
    let thumb_x = sbar.left() + (scroll / total_beats) as f32 * tw;
    if sresp.dragged() {
        st.scroll_beats =
            (st.scroll_beats + (sresp.drag_delta().x / tw) as f64 * total_beats).max(0.0);
    } else if sresp.clicked() {
        if let Some(p) = sresp.interact_pointer_pos() {
            st.scroll_beats =
                (((p.x - sbar.left()) / tw) as f64 * total_beats - view_beats / 2.0).max(0.0);
        }
    }
    painter.rect_filled(sbar, bottom_corners(), S1Colors::BG_HEADER());
    painter.rect_filled(
        Rect::from_min_size(
            Pos2::new(thumb_x, sbar.top() + 2.0),
            Vec2::new(thumb_w, sbar.height() - 4.0),
        ),
        crate::theme::rad(3),
        if sresp.hovered() || sresp.dragged() {
            S1Colors::BG_BUTTON_HOVER()
        } else {
            S1Colors::BG_BUTTON()
        },
    );
}
