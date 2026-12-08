//! The Event FX of one audio event (Alt+F): effects that work on that event alone.

use crate::model::plugin::PluginDescriptor;
use crate::model::session::{ClipId, InsertId, Session};
use crate::theme::{s1_insert_slot, S1Colors};
use crate::ui::{insert_context_menu, plugin_pick_menu, rack_header, PickKind, UiAction};
use egui::{Align2, Context};
use std::collections::HashSet;

/// Draws the window for the event in `open`, and closes it when the event is gone.
pub fn draw_event_fx(
    ctx: &Context,
    open: &mut Option<ClipId>,
    session: &Session,
    plugins: &[PluginDescriptor],
    open_editor_ids: &HashSet<InsertId>,
    actions: &mut Vec<UiAction>,
) {
    let Some(clip) = *open else {
        return;
    };
    let Some((_, event)) = session.find_clip(clip) else {
        *open = None;
        return;
    };
    let mut shown = true;
    egui::Window::new(format!("Event FX — {}", event.name))
        .id(egui::Id::new("event_fx"))
        .open(&mut shown)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, [0.0, 120.0])
        .show(ctx, |ui| {
            ui.set_width(220.0);
            rack_header(ui, "Inserts", |ui| {
                if let Some(plugin) = plugin_pick_menu(ui, plugins, PickKind::Effects) {
                    actions.push(UiAction::InsertEventFx { clip, plugin });
                    ui.close_menu();
                }
            });
            let len = event.fx.len();
            for (index, ins) in event.fx.iter().enumerate() {
                let slot = s1_insert_slot(
                    ui,
                    &ins.plugin.name,
                    ins.enabled,
                    !ins.deactivated,
                    open_editor_ids.contains(&ins.id),
                    S1Colors::ACCENT_BLUE,
                );
                let insert_id = ins.id;
                if slot.power_clicked {
                    actions.push(if ins.deactivated {
                        UiAction::ToggleInsertActive { insert_id }
                    } else {
                        UiAction::ToggleInsertBypass { insert_id }
                    });
                }
                if slot.body.clicked() {
                    actions.push(UiAction::OpenPluginEditor { insert_id });
                }
                insert_context_menu(&slot.body, ins, index, len, actions);
            }
        });
    if !shown {
        *open = None;
    }
}
