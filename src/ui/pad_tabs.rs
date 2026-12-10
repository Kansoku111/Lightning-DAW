//! The tabs above the arrangement once there are scratch pads: the song and each
//! pad.

use crate::model::session::Session;
use crate::theme::{S1Colors, CARD_R};
use crate::ui::UiAction;
use egui::{CornerRadius, Frame, Margin, Stroke, Ui};

pub fn draw_pad_tabs(ui: &mut Ui, session: &Session, actions: &mut Vec<UiAction>) {
    Frame::new()
        .fill(S1Colors::BG_HEADER)
        .stroke(Stroke::new(1.0_f32, S1Colors::FRAME))
        .corner_radius(CornerRadius::same(CARD_R))
        .outer_margin(Margin { left: 0, right: 0, top: 0, bottom: 6 })
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let song = ui.selectable_label(session.shown_pad.is_none(), "ソング");
                if song.clicked() {
                    actions.push(UiAction::ShowPad(None));
                }
                for pad in &session.scratch_pads {
                    let shown = session.shown_pad == Some(pad.id);
                    let tab = ui.selectable_label(shown, &pad.name);
                    if tab.clicked() {
                        actions.push(UiAction::ShowPad(Some(pad.id)));
                    }
                    tab.context_menu(|ui| {
                        if ui.button("名前を変更").clicked() {
                            actions.push(UiAction::RenamePad(pad.id));
                            ui.close_menu();
                        }
                        if ui.button("削除").clicked() {
                            actions.push(UiAction::DeletePad(pad.id));
                            ui.close_menu();
                        }
                    });
                }
            });
        });
}
