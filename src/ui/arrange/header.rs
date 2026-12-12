//! A track's header left of its lane.

use super::{track_color, TWO_LINE_H};
use crate::model::mixer::GroupBadge;
use crate::model::session::{InsertId, TrackId, TrackKind};
use crate::theme::{mix_color, s1_frame, s1_icon_button, s1_toggle_button, S1Colors, S1Icon};
use crate::ui::command::{self, Cmd};
use crate::ui::{group_menu, track_color_swatches, UiAction};
use egui::{
    Align, Align2, CornerRadius, FontId, Id, Layout, Pos2, Rect, Sense, Shape, Stroke, Ui, UiBuilder, Vec2,
};
use std::collections::HashSet;

/// What a track header shows about its group.
pub(super) struct HeaderGroup {
    pub(super) badge: Option<GroupBadge>,
    /// The track is one of several selected ones
    pub(super) can_group: bool,
}

pub(super) fn draw_track_header(
    ui: &mut Ui,
    r: Rect,
    clip: Rect,
    number: usize,
    track: &mut crate::model::session::Track,
    selected: bool,
    renaming: &mut Option<TrackId>,
    open_layers: &mut HashSet<TrackId>,
    // The automation choosers sit at the right of the box
    choosers: bool,
    open_editor_ids: &HashSet<InsertId>,
    group: &HeaderGroup,
    actions: &mut Vec<UiAction>,
) {
    let resp = ui.interact(
        r.intersect(clip),
        Id::new(("arr_head", track.id)),
        Sense::click(),
    );
    let tid = track.id;
    let two_lines = r.height() >= TWO_LINE_H;
    let name_y = if two_lines { 13.0 } else { r.height() / 2.0 };
    // Same as the console name label: double-click renames, right-click for name / color / delete
    if resp.double_clicked() {
        *renaming = Some(tid);
        actions.push(UiAction::SelectTrack(tid));
    } else if resp.clicked() {
        actions.push(UiAction::ClickTrack(tid));
    } else if resp.secondary_clicked() {
        actions.push(UiAction::SelectTrack(tid));
    }
    resp.context_menu(|ui| {
        if ui.button("名前を変更").clicked() {
            *renaming = Some(tid);
            ui.close_menu();
        }
        ui.separator();
        if track_color_swatches(ui, &mut track.color) {
            ui.close_menu();
        }
        ui.separator();
        if !track.layers.is_empty() {
            let open = open_layers.contains(&tid);
            let text = if open { "レイヤーを隠す" } else { "レイヤーを表示" };
            if ui.button(text).clicked() {
                if open {
                    open_layers.remove(&tid);
                } else {
                    open_layers.insert(tid);
                }
                ui.close_menu();
            }
        }
        let envelopes = command::label("オートメーションを表示", Cmd::ShowEnvelopes);
        if ui.selectable_label(choosers, envelopes).clicked() {
            actions.push(UiAction::Cmd(Cmd::ShowEnvelopes));
            ui.close_menu();
        }
        group_menu(ui, group.badge.as_ref(), group.can_group, actions);
        if ui.button("非表示").clicked() {
            actions.push(UiAction::HideTracks(tid));
            ui.close_menu();
        }
        if ui.button("トラックを削除").clicked() {
            actions.push(UiAction::DeleteTrack(tid));
            ui.close_menu();
        }
    });

    let p = ui.painter_at(clip);
    let bg = if selected {
        S1Colors::BG_STRIP_SELECTED()
    } else {
        S1Colors::BG_STRIP()
    };
    let card = r.shrink2(Vec2::new(4.0, 1.5));
    let col = track_color(track.color);
    // The header carries a wash of its track color
    p.rect_filled(card, crate::theme::rad(5), mix_color(bg, col, if selected { 0.16 } else { 0.1 }));
    p.rect_filled(
        Rect::from_min_size(card.min, Vec2::new(6.0, card.height())),
        if crate::theme::retro() { CornerRadius::ZERO } else { CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 } },
        col,
    );
    s1_frame(&p, card, crate::theme::rad(5), selected);
    p.text(
        Pos2::new(r.left() + 16.0, r.top() + name_y),
        Align2::CENTER_CENTER,
        format!("{}", number),
        FontId::proportional(9.5),
        S1Colors::TEXT_MUTED(),
    );
    // Under the number: opens the layers of a track that has takes
    if two_lines && !track.layers.is_empty() {
        let at = Pos2::new(r.left() + 16.0, r.top() + 34.0);
        let hit = Rect::from_center_size(at, Vec2::splat(16.0));
        let toggle = ui
            .interact(hit.intersect(clip), Id::new(("arr_layers", tid)), Sense::click())
            .on_hover_text("レイヤー");
        let open = open_layers.contains(&tid);
        let tri = |a: f32, b: f32| at + Vec2::new(a, b);
        p.add(Shape::convex_polygon(
            if open {
                vec![tri(-4.0, -2.0), tri(4.0, -2.0), tri(0.0, 3.0)]
            } else {
                vec![tri(-2.0, -4.0), tri(3.0, 0.0), tri(-2.0, 4.0)]
            },
            if toggle.hovered() {
                S1Colors::TEXT_PRIMARY()
            } else {
                S1Colors::TEXT_SECONDARY()
            },
            Stroke::NONE,
        ));
        if toggle.clicked() {
            if open {
                open_layers.remove(&tid);
            } else {
                open_layers.insert(tid);
            }
        }
    }
    if *renaming == Some(tid) {
        let name_rect = Rect::from_min_size(
            Pos2::new(r.left() + 24.0, r.top() + name_y - 10.0),
            Vec2::new(r.width() - 32.0, 20.0),
        );
        let mut nui = ui.new_child(
            UiBuilder::new()
                .id_salt(("arr_rename", tid))
                .max_rect(name_rect)
                .layout(Layout::top_down(Align::Min)),
        );
        nui.set_clip_rect(clip);
        let te = nui.add(
            egui::TextEdit::singleline(&mut track.name)
                .desired_width(name_rect.width())
                .font(FontId::proportional(11.5)),
        );
        if te.lost_focus() {
            *renaming = None;
        } else if !te.has_focus() {
            te.request_focus();
        }
    } else {
        // On one line the name ends where Mute / Solo begin
        let mut name_end = match two_lines {
            true if choosers => 60.0,
            true => 6.0,
            false => 52.0,
        };
        // The group mark sits at the end of the name's room
        if let Some(badge) = &group.badge {
            let at = Pos2::new(r.right() - name_end, r.top() + name_y);
            let color = if badge.active {
                S1Colors::ACCENT()
            } else {
                S1Colors::TEXT_MUTED()
            };
            let font = FontId::proportional(9.5);
            let mark = p.text(at, Align2::RIGHT_CENTER, &badge.text, font, color);
            ui.interact(mark.intersect(clip), Id::new(("arr_group", tid)), Sense::hover())
                .on_hover_text(&badge.name);
            name_end += mark.width() + 4.0;
        }
        p.with_clip_rect(
            Rect::from_min_max(r.min, Pos2::new(r.right() - name_end, r.bottom())).intersect(clip),
        )
        .text(
            Pos2::new(r.left() + 28.0, r.top() + name_y),
            Align2::LEFT_CENTER,
            &track.name,
            FontId::proportional(11.5),
            S1Colors::TEXT_PRIMARY(),
        );
    }

    let btn_row = if two_lines {
        Rect::from_min_size(
            Pos2::new(r.left() + 28.0, r.top() + 25.0),
            Vec2::new(r.width() - 34.0, 18.0),
        )
    } else {
        Rect::from_min_size(
            Pos2::new(r.right() - 49.0, r.center().y - 9.0),
            Vec2::new(45.0, 18.0),
        )
    };
    let mut bui = ui.new_child(
        UiBuilder::new()
            .id_salt(("arr_head_btns", track.id))
            .max_rect(btn_row)
            .layout(Layout::left_to_right(Align::Center)),
    );
    bui.set_clip_rect(clip);
    bui.spacing_mut().item_spacing.x = 3.0;
    let b = Vec2::new(20.0, 16.0);
    if s1_toggle_button(&mut bui, "M", track.mute, S1Colors::MUTE_RED(), b).clicked() {
        track.mute = !track.mute;
    }
    if s1_toggle_button(&mut bui, "S", track.solo, S1Colors::SOLO_YELLOW(), b).clicked() {
        track.solo = !track.solo;
    }
    if !two_lines {
        return;
    }
    if s1_icon_button(&mut bui, S1Icon::Record, track.arm, S1Colors::ARM_RED(), b).clicked() {
        track.arm = !track.arm;
    }
    if s1_icon_button(
        &mut bui,
        S1Icon::Monitor,
        track.monitor,
        S1Colors::MONITOR(),
        b,
    )
    .clicked()
    {
        track.monitor = !track.monitor;
    }
    // Instrument editor (Studio One's keyboard button); dim without an instrument
    if track.kind == TrackKind::Instrument {
        let inst = track.instrument.as_ref().filter(|i| !i.deactivated);
        let open = inst.is_some_and(|i| open_editor_ids.contains(&i.id));
        let resp = s1_icon_button(&mut bui, S1Icon::Keyboard, open, S1Colors::INSTRUMENT_VIOLET(), b)
            .on_hover_text(command::key_of(Cmd::InstrumentEditor));
        if resp.clicked() {
            actions.push(UiAction::SelectTrack(tid));
            if let Some(i) = inst {
                actions.push(UiAction::OpenPluginEditor { insert_id: i.id });
            }
        }
    }
}
