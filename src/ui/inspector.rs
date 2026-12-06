use crate::model::session::{
    AudioInputRoute, InsertId, Session, TrackId, TrackKind, TrackOutputRoute,
};
use crate::theme::{s1_send_bar, s1_toggle_button, S1Colors, S1_TRACK_PALETTE};
use crate::ui::UiAction;
use egui::{Color32, CornerRadius, RichText, Sense, Ui, Vec2};
use std::collections::HashSet;

pub fn draw_inspector(
    ui: &mut Ui,
    session: &mut Session,
    selected_track_id: TrackId,
    open_editor_ids: &HashSet<InsertId>,
    actions: &mut Vec<UiAction>,
) {
    let buses = session.buses();
    let Some(track) = session.find_track_mut(selected_track_id) else {
        ui.label(RichText::new("トラック未選択").color(S1Colors::TEXT_MUTED));
        return;
    };

    let track_id = track.id;
    let is_master = track.kind == TrackKind::Master;
    let is_bus = matches!(track.kind, TrackKind::FxBus | TrackKind::SyncroomBus);

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            // Header color strip & track name
            ui.horizontal(|ui| {
                let c = Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
                let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 22.0), Sense::hover());
                ui.painter().rect_filled(r, CornerRadius::same(2), c);
                ui.add(
                    egui::TextEdit::singleline(&mut track.name)
                        .desired_width((ui.available_width() - 6.0).max(80.0)),
                );
            });

            ui.label(
                RichText::new(format!("{} Channel", track.kind.short_label()))
                    .size(10.0)
                    .color(S1Colors::TEXT_MUTED),
            );

            // Color swatches (compact)
            if !is_master {
                ui.add_space(3.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(3.0, 3.0);
                    for swatch in S1_TRACK_PALETTE {
                        let c = Color32::from_rgb(swatch[0], swatch[1], swatch[2]);
                        let (r, resp) =
                            ui.allocate_exact_size(Vec2::new(13.0, 13.0), Sense::click());
                        ui.painter().rect_filled(r, CornerRadius::same(2), c);
                        if resp.clicked() {
                            track.color = swatch;
                        }
                    }
                });
            }

            ui.add_space(6.0);

            // Quick M / S / Mon / R
            ui.horizontal(|ui| {
                if s1_toggle_button(ui, "M", track.mute, S1Colors::MUTE_RED, Vec2::new(28.0, 22.0))
                    .clicked()
                {
                    track.mute = !track.mute;
                }
                if !is_master {
                    if s1_toggle_button(
                        ui,
                        "S",
                        track.solo,
                        S1Colors::SOLO_YELLOW,
                        Vec2::new(28.0, 22.0),
                    )
                    .clicked()
                    {
                        track.solo = !track.solo;
                    }
                    if !is_bus {
                        if s1_toggle_button(
                            ui,
                            "Mon",
                            track.monitor,
                            S1Colors::MONITOR_BLUE,
                            Vec2::new(36.0, 22.0),
                        )
                        .clicked()
                        {
                            track.monitor = !track.monitor;
                        }
                        if s1_toggle_button(
                            ui,
                            "R",
                            track.arm,
                            S1Colors::ARM_RED,
                            Vec2::new(28.0, 22.0),
                        )
                        .clicked()
                        {
                            track.arm = !track.arm;
                        }
                    }
                }
            });

            ui.add_space(6.0);
            ui.separator();

            // Collapsible I/O Section
            egui::CollapsingHeader::new(RichText::new("I/O ルーティング").strong().size(11.0))
                .default_open(true)
                .show(ui, |ui| {
                    let combo_w = (ui.available_width() - 4.0).max(110.0);
                    if track.kind == TrackKind::Audio {
                        egui::ComboBox::from_id_salt("insp_audio_in")
                            .selected_text(track.input.label())
                            .width(combo_w)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut track.input,
                                    AudioInputRoute::None,
                                    "No Input",
                                );
                                ui.selectable_value(
                                    &mut track.input,
                                    AudioInputRoute::Mono(0),
                                    "In 1 (Mono L)",
                                );
                                ui.selectable_value(
                                    &mut track.input,
                                    AudioInputRoute::Mono(1),
                                    "In 2 (Mono R)",
                                );
                                ui.selectable_value(
                                    &mut track.input,
                                    AudioInputRoute::StereoPair(0),
                                    "In 1/2 (Stereo)",
                                );
                            });

                        ui.horizontal(|ui| {
                            ui.label(RichText::new("Input Gain").size(10.5));
                            ui.add(
                                egui::DragValue::new(&mut track.input_gain_db)
                                    .speed(0.2)
                                    .range(-24.0..=24.0)
                                    .suffix(" dB"),
                            );
                        });
                    }

                    if track.kind == TrackKind::Instrument {
                        ui.checkbox(&mut track.midi_input_enabled, "MIDI Input (All Devices)");
                    }

                    if !is_master {
                        let current_out_label = match &track.output {
                            TrackOutputRoute::Master => "Main (Master)".to_string(),
                            TrackOutputRoute::Bus(bid) => buses
                                .iter()
                                .find(|(id, _, _)| id == bid)
                                .map(|(_, name, _)| format!("Bus: {}", name))
                                .unwrap_or_else(|| "Missing Bus".to_string()),
                            TrackOutputRoute::None => "No Output".to_string(),
                        };
                        ui.label(RichText::new("Output").size(10.0).color(S1Colors::TEXT_MUTED));
                        egui::ComboBox::from_id_salt("insp_out")
                            .selected_text(current_out_label)
                            .width(combo_w)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut track.output,
                                    TrackOutputRoute::Master,
                                    "Main (Master)",
                                );
                                for (bid, bname, _) in &buses {
                                    if *bid != track_id {
                                        ui.selectable_value(
                                            &mut track.output,
                                            TrackOutputRoute::Bus(*bid),
                                            format!("Bus: {}", bname),
                                        );
                                    }
                                }
                                ui.selectable_value(
                                    &mut track.output,
                                    TrackOutputRoute::None,
                                    "No Output",
                                );
                            });
                    }
                });

            ui.add_space(4.0);

            // Collapsible Inserts
            egui::CollapsingHeader::new(RichText::new("Inserts").strong().size(11.0))
                .default_open(true)
                .show(ui, |ui| {
                    if track.inserts.is_empty() {
                        ui.label(
                            RichText::new("右ブラウザからドラッグ / ダブルクリック")
                                .size(10.0)
                                .color(S1Colors::TEXT_MUTED),
                        );
                    } else {
                        for ins in &track.inserts {
                            let ins_id = ins.id;
                            let ins_name = ins.plugin.name.clone();
                            let enabled = ins.enabled;
                            let is_open = open_editor_ids.contains(&ins_id);
                            ui.horizontal(|ui| {
                                if s1_toggle_button(
                                    ui,
                                    "●",
                                    enabled,
                                    S1Colors::ACCENT_BLUE,
                                    Vec2::new(18.0, 20.0),
                                )
                                .clicked()
                                {
                                    actions.push(UiAction::ToggleInsertBypass {
                                        track_id,
                                        insert_id: ins_id,
                                    });
                                }
                                let btn_w = (ui.available_width() - 26.0).max(70.0);
                                let mut btn = egui::Button::new(
                                    RichText::new(&ins_name).size(10.5),
                                );
                                if is_open {
                                    btn = btn.stroke(egui::Stroke::new(
                                        1.0_f32,
                                        S1Colors::ACCENT_CYAN,
                                    ));
                                }
                                if ui
                                    .add_sized(Vec2::new(btn_w, 20.0), btn)
                                    .on_hover_text("クリックでプラグインUIを開く")
                                    .clicked()
                                {
                                    actions.push(UiAction::OpenPluginEditor {
                                        track_id,
                                        insert_id: ins_id,
                                    });
                                }
                                if ui.small_button("×").clicked() {
                                    actions.push(UiAction::RemoveInsert {
                                        track_id,
                                        insert_id: ins_id,
                                    });
                                }
                            });
                        }
                    }
                });

            // Collapsible Sends (Studio One progress-bar sends!)
            if !is_master && !is_bus {
                ui.add_space(4.0);
                egui::CollapsingHeader::new(RichText::new("Sends").strong().size(11.0))
                    .default_open(true)
                    .show(ui, |ui| {
                        let mut remove_idx = None;
                        for (s_idx, send) in track.sends.iter_mut().enumerate() {
                            let bname = buses
                                .iter()
                                .find(|(id, _, _)| *id == send.target_bus_id)
                                .map(|(_, n, _)| n.clone())
                                .unwrap_or_else(|| "Bus".to_string());
                            let (_, t_en, t_pre, rem) = s1_send_bar(
                                ui,
                                &bname,
                                &mut send.level_db,
                                send.enabled,
                                send.pre_fader,
                            );
                            if t_en {
                                send.enabled = !send.enabled;
                            }
                            if t_pre {
                                send.pre_fader = !send.pre_fader;
                            }
                            if rem {
                                remove_idx = Some(s_idx);
                            }
                        }
                        if let Some(idx) = remove_idx {
                            actions.push(UiAction::RemoveSend {
                                track_id,
                                send_index: idx,
                            });
                        }
                        ui.menu_button("+ Send を追加", |ui| {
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
                    });
            }

            ui.add_space(8.0);
            ui.separator();

            // Volume & Pan numeric controls
            ui.horizontal(|ui| {
                ui.label(RichText::new("Volume").size(10.5));
                let resp = ui.add(
                    egui::DragValue::new(&mut track.volume_db)
                        .speed(0.2)
                        .range(-60.0..=10.0)
                        .fixed_decimals(1)
                        .suffix(" dB"),
                );
                if resp.double_clicked() {
                    track.volume_db = 0.0;
                }
            });
            ui.horizontal(|ui| {
                ui.label(RichText::new("Pan").size(10.5));
                let resp = ui.add(egui::Slider::new(&mut track.pan, -1.0..=1.0).show_value(false));
                if resp.double_clicked() {
                    track.pan = 0.0;
                }
            });

            if !is_master {
                ui.add_space(12.0);
                ui.separator();
                if ui
                    .button(RichText::new("このトラックを削除").color(S1Colors::MUTE_RED))
                    .clicked()
                {
                    actions.push(UiAction::DeleteTrack(track_id));
                }
            }
        });
}
