use crate::model::plugin::PluginDescriptor;
use crate::model::session::{
    AudioInputRoute, InsertId, Session, TrackId, TrackKind, TrackOutputRoute,
};
use crate::theme::{
    pan_label, s1_db_drag, s1_icon_button, s1_insert_slot, s1_pan_bar, s1_send_bar,
    s1_toggle_button, S1Colors, S1Icon,
};
use crate::ui::{
    insert_context_menu, instrument_slot, plugin_pick_menu, rack_header, track_color_swatches,
    PickKind, UiAction,
};
use egui::{
    Align2, Color32, CornerRadius, FontId, Frame, Margin, RichText, Sense, Ui, Vec2,
};
use std::collections::HashSet;

const LABEL_W: f32 = 48.0;

/// One "label | control" line of the Studio One inspector.
fn row(ui: &mut Ui, label: &str, add_contents: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(LABEL_W, 18.0), Sense::hover());
        ui.painter().text(
            r.left_center(),
            Align2::LEFT_CENTER,
            label,
            FontId::proportional(10.0),
            S1Colors::TEXT_MUTED,
        );
        add_contents(ui);
    });
}

fn rack(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(S1Colors::BG_DEEP)
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::same(2))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
            ui.spacing_mut().interact_size.y = 16.0;
            add_contents(ui);
        });
}

pub fn draw_inspector(
    ui: &mut Ui,
    session: &mut Session,
    selected_track_id: TrackId,
    open_editor_ids: &HashSet<InsertId>,
    plugins: &[PluginDescriptor],
    actions: &mut Vec<UiAction>,
) {
    let buses = session.buses();
    let Some(track) = session.find_track_mut(selected_track_id) else {
        return;
    };

    let track_id = track.id;
    let is_master = track.kind == TrackKind::Master;
    let has_sends = matches!(track.kind, TrackKind::Audio | TrackKind::Instrument);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;

            // Header: color chip (click for palette) + name
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let color = Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
                egui::menu::menu_custom_button(
                    ui,
                    egui::Button::new("")
                        .fill(color)
                        .min_size(Vec2::new(14.0, 20.0)),
                    |ui| {
                        if track_color_swatches(ui, &mut track.color) {
                            ui.close_menu();
                        }
                    },
                );
                ui.add_enabled(
                    !is_master,
                    egui::TextEdit::singleline(&mut track.name)
                        .font(FontId::proportional(12.5))
                        .desired_width(f32::INFINITY),
                );
            });

            ui.add_space(2.0);

            // Routing
            match track.kind {
                TrackKind::Audio => {
                    row(ui, "Input", |ui| {
                        egui::ComboBox::from_id_salt("insp_audio_in")
                            .selected_text(track.input.label())
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                for route in [
                                    AudioInputRoute::None,
                                    AudioInputRoute::Mono(0),
                                    AudioInputRoute::Mono(1),
                                    AudioInputRoute::StereoPair(0),
                                ] {
                                    ui.selectable_value(&mut track.input, route, route.label());
                                }
                            });
                    });
                    row(ui, "Gain", |ui| {
                        s1_db_drag(ui, &mut track.input_gain_db, -24.0, 24.0, 11.0);
                    });
                }
                TrackKind::Instrument => {
                    row(ui, "Input", |ui| {
                        egui::ComboBox::from_id_salt("insp_midi_in")
                            .selected_text(if track.midi_input_enabled {
                                "All Inputs"
                            } else {
                                "None"
                            })
                            .width(ui.available_width())
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut track.midi_input_enabled,
                                    true,
                                    "All Inputs",
                                );
                                ui.selectable_value(&mut track.midi_input_enabled, false, "None");
                            });
                    });
                }
                _ => {}
            }

            if !is_master {
                row(ui, "Output", |ui| {
                    let current = match &track.output {
                        TrackOutputRoute::Master => "Main".to_string(),
                        TrackOutputRoute::Bus(bid) => buses
                            .iter()
                            .find(|(id, _, _)| id == bid)
                            .map(|(_, name, _)| name.clone())
                            .unwrap_or_else(|| "?".to_string()),
                        TrackOutputRoute::None => "None".to_string(),
                    };
                    egui::ComboBox::from_id_salt("insp_out")
                        .selected_text(current)
                        .width(ui.available_width())
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut track.output,
                                TrackOutputRoute::Master,
                                "Main",
                            );
                            for (bid, bname, _) in &buses {
                                if *bid != track_id {
                                    ui.selectable_value(
                                        &mut track.output,
                                        TrackOutputRoute::Bus(*bid),
                                        bname,
                                    );
                                }
                            }
                            ui.selectable_value(&mut track.output, TrackOutputRoute::None, "None");
                        });
                });
            }

            row(ui, "Volume", |ui| {
                s1_db_drag(ui, &mut track.volume_db, -60.0, 10.0, 11.0);
            });
            row(ui, "Pan", |ui| {
                let w = (ui.available_width() - 30.0).max(40.0);
                s1_pan_bar(ui, &mut track.pan, Vec2::new(w, 10.0));
                ui.label(
                    RichText::new(pan_label(track.pan))
                        .size(9.5)
                        .color(S1Colors::TEXT_SECONDARY),
                );
            });

            ui.add_space(2.0);

            // M / S / Record / Monitor
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let b = Vec2::new(26.0, 20.0);
                if s1_toggle_button(ui, "M", track.mute, S1Colors::MUTE_RED, b).clicked() {
                    track.mute = !track.mute;
                }
                if !is_master
                    && s1_toggle_button(ui, "S", track.solo, S1Colors::SOLO_YELLOW, b).clicked()
                {
                    track.solo = !track.solo;
                }
                if has_sends {
                    if s1_icon_button(ui, S1Icon::Record, track.arm, S1Colors::ARM_RED, b).clicked()
                    {
                        track.arm = !track.arm;
                    }
                    if s1_icon_button(ui, S1Icon::Monitor, track.monitor, S1Colors::MONITOR_BLUE, b)
                        .clicked()
                    {
                        track.monitor = !track.monitor;
                    }
                }
            });

            ui.add_space(4.0);

            // Instrument
            if track.kind == TrackKind::Instrument {
                rack(ui, |ui| {
                    instrument_slot(
                        ui,
                        track_id,
                        track.instrument.as_ref(),
                        track
                            .instrument
                            .as_ref()
                            .is_some_and(|i| open_editor_ids.contains(&i.id)),
                        plugins,
                        actions,
                    );
                });
            }

            // Inserts
            rack(ui, |ui| {
                rack_header(ui, "Inserts", |ui| {
                    if let Some(plugin) = plugin_pick_menu(ui, plugins, PickKind::Effects) {
                        actions.push(UiAction::InsertPlugin { track_id, plugin });
                        ui.close_menu();
                    }
                });
                let len = track.inserts.len();
                for (idx, ins) in track.inserts.iter().enumerate() {
                    let accent = S1Colors::ACCENT_BLUE;
                    let slot = s1_insert_slot(
                        ui,
                        &ins.plugin.name,
                        ins.enabled,
                        !ins.deactivated,
                        open_editor_ids.contains(&ins.id),
                        accent,
                    );
                    if slot.power_clicked {
                        // A deactivated plugin comes back with the power button
                        actions.push(if ins.deactivated {
                            UiAction::ToggleInsertActive {
                                track_id,
                                insert_id: ins.id,
                            }
                        } else {
                            UiAction::ToggleInsertBypass {
                                track_id,
                                insert_id: ins.id,
                            }
                        });
                    }
                    if slot.body.clicked() {
                        actions.push(UiAction::OpenPluginEditor {
                            track_id,
                            insert_id: ins.id,
                        });
                    }
                    insert_context_menu(&slot.body, track_id, ins, idx, len, actions);
                }
            });

            // Sends
            if has_sends {
                rack(ui, |ui| {
                    rack_header(ui, "Sends", |ui| {
                        if buses.is_empty() {
                            ui.label(RichText::new("バスなし").color(S1Colors::TEXT_MUTED));
                        }
                        for (bid, bname, _) in &buses {
                            if ui.button(bname).clicked() {
                                actions.push(UiAction::AddSend {
                                    track_id,
                                    target_bus_id: *bid,
                                });
                                ui.close_menu();
                            }
                        }
                    });
                    for (s_idx, send) in track.sends.iter_mut().enumerate() {
                        let bname = buses
                            .iter()
                            .find(|(id, _, _)| *id == send.target_bus_id)
                            .map(|(_, n, _)| n.as_str())
                            .unwrap_or("Bus");
                        let r = s1_send_bar(
                            ui,
                            bname,
                            &mut send.level_db,
                            send.enabled,
                            send.pre_fader,
                        );
                        if r.toggle_enabled {
                            send.enabled = !send.enabled;
                        }
                        if r.toggle_pre {
                            send.pre_fader = !send.pre_fader;
                        }
                        if r.remove {
                            actions.push(UiAction::RemoveSend {
                                track_id,
                                send_index: s_idx,
                            });
                        }
                    }
                });
            }
        });
}
