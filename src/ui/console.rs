use crate::audio::MeterLevels;
use crate::model::plugin::PluginDescriptor;
use crate::model::session::{
    AudioInputRoute, InsertId, Session, Track, TrackId, TrackKind, TrackOutputRoute,
};
use crate::theme::{
    s1_send_bar, s1_stereo_meter_with_hold, s1_toggle_button, s1_vertical_fader, S1Colors,
    S1_TRACK_PALETTE,
};
use crate::ui::UiAction;
use egui::{
    Color32, CornerRadius, FontId, Frame, Margin, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Ui, Vec2,
};
use std::collections::{HashMap, HashSet};

pub struct ConsoleState<'a> {
    pub selected_track_id: TrackId,
    pub meters: &'a HashMap<TrackId, MeterLevels>,
    pub peak_holds: &'a HashMap<TrackId, (f32, f32)>,
    pub open_editor_ids: &'a HashSet<InsertId>,
    pub available_plugins: &'a [PluginDescriptor],
    pub dragging_plugin: &'a mut Option<PluginDescriptor>,
    pub renaming_track: &'a mut Option<TrackId>,
    pub narrow_mode: &'a mut bool,
    pub allow_drop: bool,
}

pub fn draw_console(
    ui: &mut Ui,
    session: &mut Session,
    state: &mut ConsoleState<'_>,
    actions: &mut Vec<UiAction>,
) {
    let buses = session.buses();
    let total_h = ui.available_height().max(460.0);
    let any_muted = session.tracks.iter().any(|t| t.mute);
    let any_soloed = session.tracks.iter().any(|t| t.solo);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;

        // 0. Studio One Console Left Vertical Toolbar (28px)
        Frame::new()
            .fill(S1Colors::BG_HEADER)
            .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
            .corner_radius(CornerRadius::same(2))
            .inner_margin(Margin::symmetric(3, 6))
            .show(ui, |ui| {
                ui.set_width(24.0);
                ui.set_min_height(total_h - 14.0);
                ui.vertical_centered(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;

                    if s1_toggle_button(
                        ui,
                        if *state.narrow_mode { "N" } else { "W" },
                        *state.narrow_mode,
                        S1Colors::ACCENT_BLUE,
                        Vec2::new(22.0, 22.0),
                    )
                    .on_hover_text("チャンネル幅切替 (Wide / Narrow)")
                    .clicked()
                    {
                        *state.narrow_mode = !*state.narrow_mode;
                    }

                    ui.separator();

                    // Global Mute / Solo clear (Studio One signature)
                    if s1_toggle_button(
                        ui,
                        "M",
                        any_muted,
                        S1Colors::MUTE_RED,
                        Vec2::new(22.0, 20.0),
                    )
                    .on_hover_text("全トラックの Mute を解除")
                    .clicked()
                    {
                        actions.push(UiAction::ClearAllMutes);
                    }
                    if s1_toggle_button(
                        ui,
                        "S",
                        any_soloed,
                        S1Colors::SOLO_YELLOW,
                        Vec2::new(22.0, 20.0),
                    )
                    .on_hover_text("全トラックの Solo を解除")
                    .clicked()
                    {
                        actions.push(UiAction::ClearAllSolos);
                    }

                    ui.separator();

                    // Quick add channel buttons
                    if s1_toggle_button(
                        ui,
                        "+A",
                        false,
                        S1Colors::ACCENT_BLUE,
                        Vec2::new(22.0, 20.0),
                    )
                    .on_hover_text("Audio トラック追加")
                    .clicked()
                    {
                        actions.push(UiAction::AddTrack(TrackKind::Audio));
                    }
                    if s1_toggle_button(
                        ui,
                        "+I",
                        false,
                        Color32::from_rgb(156, 108, 224),
                        Vec2::new(22.0, 20.0),
                    )
                    .on_hover_text("Instrument トラック追加")
                    .clicked()
                    {
                        actions.push(UiAction::AddTrack(TrackKind::Instrument));
                    }
                    if s1_toggle_button(
                        ui,
                        "+FX",
                        false,
                        S1Colors::ACCENT_CYAN,
                        Vec2::new(22.0, 20.0),
                    )
                    .on_hover_text("FX チャンネル追加")
                    .clicked()
                    {
                        actions.push(UiAction::AddTrack(TrackKind::FxBus));
                    }
                    if s1_toggle_button(
                        ui,
                        "+SR",
                        false,
                        S1Colors::SYNCROOM_GREEN,
                        Vec2::new(22.0, 20.0),
                    )
                    .on_hover_text("SYNCROOM バス追加")
                    .clicked()
                    {
                        actions.push(UiAction::AddTrack(TrackKind::SyncroomBus));
                    }
                });
            });

        // 1. Scrollable Channel Strips
        let master_strip_w = 148.0;
        let scroll_w = (ui.available_width() - master_strip_w - 10.0).max(200.0);

        ui.allocate_ui_with_layout(
            Vec2::new(scroll_w, total_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("console_tracks_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (idx, track) in session.tracks.iter_mut().enumerate() {
                                let lv = state.meters.get(&track.id).copied().unwrap_or_default();
                                let hold =
                                    state.peak_holds.get(&track.id).copied().unwrap_or((0.0, 0.0));
                                let ch_num = match track.kind {
                                    TrackKind::FxBus => format!("FX {}", idx + 1),
                                    TrackKind::SyncroomBus => "SYNC".to_string(),
                                    _ => format!("{}", idx + 1),
                                };
                                draw_channel_strip(
                                    ui,
                                    track,
                                    &ch_num,
                                    track.id == state.selected_track_id,
                                    lv,
                                    hold,
                                    total_h - 14.0,
                                    *state.narrow_mode,
                                    &buses,
                                    state.open_editor_ids,
                                    state.available_plugins,
                                    state.dragging_plugin,
                                    state.renaming_track,
                                    state.allow_drop,
                                    actions,
                                );
                            }
                        });
                    });
            },
        );

        ui.separator();

        // 2. Pinned Main (Master) Strip on the Right
        let master_lv = state.meters.get(&0).copied().unwrap_or_default();
        let master_hold = state.peak_holds.get(&0).copied().unwrap_or((0.0, 0.0));
        draw_channel_strip(
            ui,
            &mut session.master,
            "MAIN",
            state.selected_track_id == 0,
            master_lv,
            master_hold,
            total_h - 14.0,
            false,
            &buses,
            state.open_editor_ids,
            state.available_plugins,
            state.dragging_plugin,
            state.renaming_track,
            state.allow_drop,
            actions,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_channel_strip(
    ui: &mut Ui,
    track: &mut Track,
    channel_tag: &str,
    selected: bool,
    meter: MeterLevels,
    peak_hold: (f32, f32),
    strip_height: f32,
    narrow: bool,
    buses: &[(TrackId, String, TrackKind)],
    open_editor_ids: &HashSet<InsertId>,
    available_plugins: &[PluginDescriptor],
    dragging_plugin: &mut Option<PluginDescriptor>,
    renaming_track: &mut Option<TrackId>,
    allow_drop: bool,
    actions: &mut Vec<UiAction>,
) {
    let is_master = track.kind == TrackKind::Master;
    let is_bus = matches!(track.kind, TrackKind::FxBus | TrackKind::SyncroomBus);
    let track_id = track.id;

    let strip_w = if is_master {
        142.0
    } else if narrow {
        104.0
    } else {
        134.0
    };
    let inner_w = strip_w - 10.0;

    let bg = if selected {
        S1Colors::BG_STRIP_SELECTED
    } else {
        S1Colors::BG_STRIP
    };
    let border_color = if selected {
        S1Colors::ACCENT_BLUE
    } else {
        S1Colors::BORDER_DARK
    };

    let frame_resp = Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border_color))
        .corner_radius(CornerRadius::same(2))
        .inner_margin(Margin::symmetric(5, 5))
        .show(ui, |ui| {
            ui.set_width(inner_w);
            ui.set_min_height(strip_height - 10.0);

            // 1. Inserts Section (Top of Studio One Channel Strip)
            let inserts_h = 112.0;
            let inserts_resp = Frame::new()
                .fill(S1Colors::BG_DEEP)
                .stroke(Stroke::new(
                    1.0_f32,
                    if dragging_plugin.is_some() && allow_drop {
                        S1Colors::ACCENT_BLUE
                    } else {
                        S1Colors::BORDER_DARK
                    },
                ))
                .corner_radius(CornerRadius::same(2))
                .inner_margin(Margin::same(3))
                .show(ui, |ui| {
                    ui.set_height(inserts_h);
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Inserts")
                                .size(9.5)
                                .strong()
                                .color(S1Colors::TEXT_SECONDARY),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.menu_button(RichText::new("+").size(10.5), |ui| {
                                ui.set_min_width(190.0);
                                if available_plugins.is_empty() {
                                    ui.label("VST3なし (スキャン実行)");
                                } else {
                                    egui::ScrollArea::vertical()
                                        .max_height(260.0)
                                        .show(ui, |ui| {
                                            for p in available_plugins {
                                                let tag = if p.is_syncroom() {
                                                    "[SYNC] "
                                                } else {
                                                    ""
                                                };
                                                if ui
                                                    .button(format!("{}{}", tag, p.name))
                                                    .clicked()
                                                {
                                                    actions.push(UiAction::InsertPlugin {
                                                        track_id,
                                                        plugin: p.clone(),
                                                    });
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                }
                            });
                        });
                    });

                    ui.add_space(2.0);

                    egui::ScrollArea::vertical()
                        .id_salt(("inserts_scroll", track_id))
                        .max_height(inserts_h - 22.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let ins_len = track.inserts.len();
                            for (idx, ins) in track.inserts.iter().enumerate() {
                                let ins_id = ins.id;
                                let enabled = ins.enabled;
                                let is_sr = ins.plugin.is_syncroom();
                                let is_open = open_editor_ids.contains(&ins_id);
                                let full_name = ins.plugin.name.clone();

                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 1.0;

                                    let pwr_color = if is_sr {
                                        S1Colors::SYNCROOM_GREEN
                                    } else {
                                        S1Colors::ACCENT_BLUE
                                    };
                                    if s1_toggle_button(
                                        ui,
                                        "●",
                                        enabled,
                                        pwr_color,
                                        Vec2::new(14.0, 18.0),
                                    )
                                    .on_hover_text("バイパス切替")
                                    .clicked()
                                    {
                                        actions.push(UiAction::ToggleInsertBypass {
                                            track_id,
                                            insert_id: ins_id,
                                        });
                                    }

                                    let slot_w = (inner_w - 38.0).max(40.0);
                                    let slot_bg = if enabled {
                                        if is_sr {
                                            Color32::from_rgb(30, 66, 52)
                                        } else {
                                            S1Colors::BG_SLOT_ACTIVE
                                        }
                                    } else {
                                        S1Colors::BG_SLOT
                                    };
                                    let (s_rect, s_resp) = ui.allocate_exact_size(
                                        Vec2::new(slot_w, 18.0),
                                        Sense::click(),
                                    );
                                    if ui.is_rect_visible(s_rect) {
                                        let p = ui.painter().with_clip_rect(s_rect);
                                        let stroke = if is_open {
                                            Stroke::new(1.0_f32, S1Colors::ACCENT_CYAN)
                                        } else {
                                            Stroke::new(1.0_f32, S1Colors::BORDER_DARK)
                                        };
                                        p.rect(
                                            s_rect,
                                            CornerRadius::same(2),
                                            if s_resp.hovered() {
                                                Color32::from_rgb(56, 76, 98)
                                            } else {
                                                slot_bg
                                            },
                                            stroke,
                                            StrokeKind::Inside,
                                        );
                                        p.text(
                                            Pos2::new(s_rect.left() + 4.0, s_rect.center().y),
                                            egui::Align2::LEFT_CENTER,
                                            &full_name,
                                            FontId::proportional(9.5),
                                            if enabled {
                                                Color32::WHITE
                                            } else {
                                                S1Colors::TEXT_MUTED
                                            },
                                        );
                                    }
                                    let s_resp = s_resp.on_hover_text(format!(
                                        "{}\nクリックでVST3エディタを開く / 右クリックで順序変更",
                                        full_name
                                    ));
                                    if s_resp.clicked() {
                                        actions.push(UiAction::OpenPluginEditor {
                                            track_id,
                                            insert_id: ins_id,
                                        });
                                    }
                                    s_resp.context_menu(|ui| {
                                        if ui.button("エディタを開く").clicked() {
                                            actions.push(UiAction::OpenPluginEditor {
                                                track_id,
                                                insert_id: ins_id,
                                            });
                                            ui.close_menu();
                                        }
                                        if idx > 0 && ui.button("上へ移動").clicked() {
                                            actions.push(UiAction::MoveInsert {
                                                track_id,
                                                index: idx,
                                                delta: -1,
                                            });
                                            ui.close_menu();
                                        }
                                        if idx + 1 < ins_len && ui.button("下へ移動").clicked() {
                                            actions.push(UiAction::MoveInsert {
                                                track_id,
                                                index: idx,
                                                delta: 1,
                                            });
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                        if ui.button("削除").clicked() {
                                            actions.push(UiAction::RemoveInsert {
                                                track_id,
                                                insert_id: ins_id,
                                            });
                                            ui.close_menu();
                                        }
                                    });

                                    if s1_toggle_button(
                                        ui,
                                        "×",
                                        false,
                                        S1Colors::MUTE_RED,
                                        Vec2::new(14.0, 18.0),
                                    )
                                    .clicked()
                                    {
                                        actions.push(UiAction::RemoveInsert {
                                            track_id,
                                            insert_id: ins_id,
                                        });
                                    }
                                });
                            }
                        });
                });

            ui.add_space(3.0);

            // 2. Sends Section (Studio One horizontal progress-bar sends!)
            let sends_h = 68.0;
            if !is_master && !is_bus {
                Frame::new()
                    .fill(S1Colors::BG_DEEP)
                    .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                    .corner_radius(CornerRadius::same(2))
                    .inner_margin(Margin::same(3))
                    .show(ui, |ui| {
                        ui.set_height(sends_h);
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("Sends")
                                    .size(9.5)
                                    .strong()
                                    .color(S1Colors::TEXT_SECONDARY),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.menu_button(RichText::new("+").size(10.0), |ui| {
                                        if buses.is_empty() {
                                            ui.label("FX/SYNCバスがありません");
                                        } else {
                                            for (bid, bname, _) in buses {
                                                if ui.button(bname).clicked() {
                                                    actions.push(UiAction::AddSend {
                                                        track_id,
                                                        target_bus_id: *bid,
                                                    });
                                                    ui.close_menu();
                                                }
                                            }
                                        }
                                    });
                                },
                            );
                        });

                        egui::ScrollArea::vertical()
                            .id_salt(("sends_scroll", track_id))
                            .max_height(sends_h - 20.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut remove_send_idx = None;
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
                                        remove_send_idx = Some(s_idx);
                                    }
                                }
                                if let Some(idx) = remove_send_idx {
                                    actions.push(UiAction::RemoveSend {
                                        track_id,
                                        send_index: idx,
                                    });
                                }
                            });
                    });
            } else {
                ui.allocate_space(Vec2::new(inner_w, sends_h + 8.0));
            }

            ui.add_space(4.0);

            // 3. Studio One I/O Routing (directly above Pan & Fader, interactive popups!)
            draw_interactive_io_section(ui, track, buses, actions);

            ui.add_space(4.0);

            // 4. Pan bar
            draw_s1_pan_bar(ui, &mut track.pan);
            ui.add_space(4.0);

            // 5. M / S / Mon / R buttons
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                let btn_w = if narrow { 20.0 } else { 24.0 };
                if s1_toggle_button(ui, "M", track.mute, S1Colors::MUTE_RED, Vec2::new(btn_w, 20.0))
                    .clicked()
                {
                    track.mute = !track.mute;
                    actions.push(UiAction::SelectTrack(track_id));
                }
                if !is_master {
                    if s1_toggle_button(
                        ui,
                        "S",
                        track.solo,
                        S1Colors::SOLO_YELLOW,
                        Vec2::new(btn_w, 20.0),
                    )
                    .clicked()
                    {
                        track.solo = !track.solo;
                        actions.push(UiAction::SelectTrack(track_id));
                    }
                    if !is_bus {
                        if s1_toggle_button(
                            ui,
                            "🔊",
                            track.monitor,
                            S1Colors::MONITOR_BLUE,
                            Vec2::new(btn_w + 2.0, 20.0),
                        )
                        .on_hover_text("Input Monitor")
                        .clicked()
                        {
                            track.monitor = !track.monitor;
                            actions.push(UiAction::SelectTrack(track_id));
                        }
                        if s1_toggle_button(
                            ui,
                            "R",
                            track.arm,
                            S1Colors::ARM_RED,
                            Vec2::new(btn_w, 20.0),
                        )
                        .on_hover_text("MIDI / Track Arm")
                        .clicked()
                        {
                            track.arm = !track.arm;
                            actions.push(UiAction::SelectTrack(track_id));
                        }
                    }
                }
            });

            ui.add_space(6.0);

            // 6. Vertical Fader (with dB scale) + Stereo Peak-Hold Meter
            let fader_h = (strip_height - 360.0).clamp(115.0, 240.0);
            ui.horizontal_centered(|ui| {
                if !narrow {
                    ui.add_space(4.0);
                }
                if s1_vertical_fader(ui, &mut track.volume_db, fader_h, !narrow).drag_started() {
                    actions.push(UiAction::SelectTrack(track_id));
                }
                ui.add_space(if narrow { 6.0 } else { 10.0 });
                s1_stereo_meter_with_hold(
                    ui,
                    meter.peak_l,
                    meter.peak_r,
                    peak_hold.0,
                    peak_hold.1,
                    fader_h,
                    is_master,
                );
            });

            // 7. Numeric dB readout + Channel Tag
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(channel_tag)
                        .size(9.0)
                        .color(S1Colors::TEXT_MUTED),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let db_text = if track.volume_db <= -59.5 {
                        "-∞".to_string()
                    } else {
                        format!("{:+.1}", track.volume_db)
                    };
                    ui.label(
                        RichText::new(db_text)
                            .monospace()
                            .size(10.0)
                            .color(S1Colors::TEXT_PRIMARY),
                    );
                });
            });

            ui.add_space(3.0);

            // 8. Studio One Signature Bottom Color-Tinted Nameplate (double-click rename, right-click color/delete)
            draw_nameplate(ui, track, is_master, renaming_track, actions);

            // Visible-clipped drop target on Inserts
            let visible_insert_rect = inserts_resp.response.rect.intersect(ui.clip_rect());
            if allow_drop && dragging_plugin.is_some() {
                if let Some(pointer_pos) = ui.ctx().pointer_interact_pos() {
                    if visible_insert_rect.contains(pointer_pos)
                        && ui.input(|i| i.pointer.any_released())
                    {
                        if let Some(plugin) = dragging_plugin.take() {
                            actions.push(UiAction::InsertPlugin { track_id, plugin });
                        }
                    }
                }
            }
        });

    if allow_drop && dragging_plugin.is_some() {
        let visible_strip = frame_resp.response.rect.intersect(ui.clip_rect());
        if let Some(pointer_pos) = ui.ctx().pointer_interact_pos() {
            if visible_strip.contains(pointer_pos) && ui.input(|i| i.pointer.any_released()) {
                if let Some(plugin) = dragging_plugin.take() {
                    actions.push(UiAction::InsertPlugin { track_id, plugin });
                }
            }
        }
    }
}

fn draw_interactive_io_section(
    ui: &mut Ui,
    track: &mut Track,
    buses: &[(TrackId, String, TrackKind)],
    actions: &mut Vec<UiAction>,
) {
    let track_id = track.id;
    let is_master = track.kind == TrackKind::Master;

    // Input selector
    match track.kind {
        TrackKind::Audio => {
            ui.menu_button(
                RichText::new(format!("▾ {}", track.input.label()))
                    .size(9.5)
                    .color(S1Colors::TEXT_SECONDARY),
                |ui| {
                    if ui.button("No Input").clicked() {
                        track.input = AudioInputRoute::None;
                        ui.close_menu();
                    }
                    if ui.button("In 1 (Mono L)").clicked() {
                        track.input = AudioInputRoute::Mono(0);
                        ui.close_menu();
                    }
                    if ui.button("In 2 (Mono R)").clicked() {
                        track.input = AudioInputRoute::Mono(1);
                        ui.close_menu();
                    }
                    if ui.button("In 1/2 (Stereo)").clicked() {
                        track.input = AudioInputRoute::StereoPair(0);
                        ui.close_menu();
                    }
                },
            );
        }
        TrackKind::Instrument => {
            let lbl = if track.midi_input_enabled {
                "▾ MIDI: All"
            } else {
                "▾ MIDI: Off"
            };
            ui.menu_button(
                RichText::new(lbl).size(9.5).color(S1Colors::TEXT_SECONDARY),
                |ui| {
                    if ui.button("MIDI Input: All").clicked() {
                        track.midi_input_enabled = true;
                        ui.close_menu();
                    }
                    if ui.button("MIDI Input: Off").clicked() {
                        track.midi_input_enabled = false;
                        ui.close_menu();
                    }
                },
            );
        }
        TrackKind::FxBus => {
            draw_static_io_pill(ui, "FX Bus In", S1Colors::TEXT_MUTED, track_id, actions);
        }
        TrackKind::SyncroomBus => {
            draw_static_io_pill(ui, "SYNC Bus In", S1Colors::SYNCROOM_GREEN, track_id, actions);
        }
        TrackKind::Master => {
            draw_static_io_pill(ui, "Main Mix", S1Colors::TEXT_MUTED, track_id, actions);
        }
    }

    // Output selector
    if is_master {
        draw_static_io_pill(ui, "Stereo Out", S1Colors::ACCENT_CYAN, track_id, actions);
    } else {
        let out_label = match &track.output {
            TrackOutputRoute::Master => "Main".to_string(),
            TrackOutputRoute::Bus(bid) => buses
                .iter()
                .find(|(id, _, _)| id == bid)
                .map(|(_, n, _)| n.clone())
                .unwrap_or_else(|| "Missing Bus".to_string()),
            TrackOutputRoute::None => "No Out".to_string(),
        };
        ui.menu_button(
            RichText::new(format!("▾ {}", out_label))
                .size(9.5)
                .color(S1Colors::ACCENT_CYAN),
            |ui| {
                if ui.button("Main (Master)").clicked() {
                    track.output = TrackOutputRoute::Master;
                    ui.close_menu();
                }
                for (bid, bname, _) in buses {
                    if *bid != track_id && ui.button(format!("Bus: {}", bname)).clicked() {
                        track.output = TrackOutputRoute::Bus(*bid);
                        ui.close_menu();
                    }
                }
                if ui.button("No Output").clicked() {
                    track.output = TrackOutputRoute::None;
                    ui.close_menu();
                }
            },
        );
    }
}

fn draw_static_io_pill(
    ui: &mut Ui,
    label: &str,
    color: Color32,
    track_id: TrackId,
    actions: &mut Vec<UiAction>,
) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 16.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect);
        p.rect_filled(rect, CornerRadius::same(2), S1Colors::BG_LCD);
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(9.5),
            color,
        );
    }
    if resp.clicked() {
        actions.push(UiAction::SelectTrack(track_id));
    }
}

fn draw_nameplate(
    ui: &mut Ui,
    track: &mut Track,
    is_master: bool,
    renaming_track: &mut Option<TrackId>,
    actions: &mut Vec<UiAction>,
) {
    let track_id = track.id;
    let color = Color32::from_rgb(track.color[0], track.color[1], track.color[2]);

    if *renaming_track == Some(track_id) {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut track.name)
                .desired_width(ui.available_width())
                .font(FontId::proportional(11.0)),
        );
        resp.request_focus();
        if resp.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            *renaming_track = None;
        }
        return;
    }

    let (bar_rect, bar_resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
    if ui.is_rect_visible(bar_rect) {
        let p = ui.painter().with_clip_rect(bar_rect);
        let tint = Color32::from_rgba_unmultiplied(track.color[0], track.color[1], track.color[2], 32);
        p.rect_filled(bar_rect, CornerRadius::same(2), S1Colors::BG_HEADER);
        p.rect_filled(bar_rect, CornerRadius::same(2), tint);
        p.rect_filled(
            Rect::from_min_max(
                bar_rect.left_top(),
                Pos2::new(bar_rect.right(), bar_rect.top() + 4.0),
            ),
            CornerRadius::ZERO,
            color,
        );
        p.text(
            Pos2::new(bar_rect.center().x, bar_rect.top() + 15.0),
            egui::Align2::CENTER_CENTER,
            &track.name,
            FontId::proportional(11.0),
            S1Colors::TEXT_PRIMARY,
        );
    }

    if bar_resp.double_clicked() && !is_master {
        *renaming_track = Some(track_id);
        actions.push(UiAction::SelectTrack(track_id));
    } else if bar_resp.clicked() {
        actions.push(UiAction::SelectTrack(track_id));
    }

    if !is_master {
        bar_resp.context_menu(|ui| {
            if ui.button("名前を変更 (ダブルクリック)").clicked() {
                *renaming_track = Some(track_id);
                ui.close_menu();
            }
            ui.separator();
            ui.label(RichText::new("トラックカラー").size(10.0).color(S1Colors::TEXT_MUTED));
            ui.horizontal_wrapped(|ui| {
                ui.set_max_width(136.0);
                for swatch in S1_TRACK_PALETTE {
                    let c = Color32::from_rgb(swatch[0], swatch[1], swatch[2]);
                    let (r, resp) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::click());
                    ui.painter().rect_filled(r, CornerRadius::same(2), c);
                    if resp.clicked() {
                        track.color = swatch;
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            if ui
                .button(RichText::new("このトラックを削除").color(S1Colors::MUTE_RED))
                .clicked()
            {
                actions.push(UiAction::DeleteTrack(track_id));
                ui.close_menu();
            }
        });
    }
}

fn draw_s1_pan_bar(ui: &mut Ui, pan: &mut f32) {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 15.0), Sense::click_and_drag());
    if resp.double_clicked() {
        *pan = 0.0;
    } else if resp.dragged() {
        let delta = resp.drag_delta().x / (rect.width() * 0.5).max(1.0);
        *pan = (*pan + delta).clamp(-1.0, 1.0);
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect(
            rect,
            CornerRadius::same(2),
            S1Colors::BG_LCD,
            Stroke::new(1.0_f32, S1Colors::BORDER_DARK),
            StrokeKind::Inside,
        );
        let cx = rect.center().x;
        let fill_x = cx + (*pan) * (rect.width() * 0.5 - 2.0);
        let min_x = cx.min(fill_x);
        let max_x = cx.max(fill_x);
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(min_x, rect.top() + 2.0),
                Pos2::new(max_x, rect.bottom() - 2.0),
            ),
            CornerRadius::ZERO,
            S1Colors::ACCENT_BLUE,
        );
        // White center/position thumb line
        painter.line_segment(
            [
                Pos2::new(fill_x, rect.top() + 1.0),
                Pos2::new(fill_x, rect.bottom() - 1.0),
            ],
            Stroke::new(1.5_f32, Color32::WHITE),
        );
        let label = if pan.abs() < 0.03 {
            "C".to_string()
        } else if *pan < 0.0 {
            format!("L{:.0}", -*pan * 100.0)
        } else {
            format!("R{:.0}", *pan * 100.0)
        };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(9.0),
            S1Colors::TEXT_PRIMARY,
        );
    }
}
