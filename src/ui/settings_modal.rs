use crate::audio::AudioDeviceLists;
use crate::model::plugin::PluginCache;
use crate::model::session::AudioConfig;
use crate::theme::S1Colors;
use crate::ui::UiAction;
use egui::{Context, RichText};
use std::path::PathBuf;

#[allow(clippy::too_many_arguments)]
pub fn draw_settings_modal(
    ctx: &Context,
    open: &mut bool,
    audio_cfg: &mut AudioConfig,
    devices: &AudioDeviceLists,
    midi_ports: &[String],
    plugin_cache: &mut PluginCache,
    new_scan_path_input: &mut String,
    actions: &mut Vec<UiAction>,
) {
    if !*open {
        return;
    }

    let mut still_open = *open;
    egui::Window::new("Audio / MIDI / VST3 設定")
        .open(&mut still_open)
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .show(ctx, |ui| {
            ui.label(RichText::new("オーディオデバイス").strong().size(13.0));
            ui.separator();

            // Output device
            let out_label = audio_cfg
                .output_device
                .clone()
                .unwrap_or_else(|| "System Default".to_string());
            ui.horizontal(|ui| {
                ui.label("出力デバイス:");
                egui::ComboBox::from_id_salt("cfg_out_dev")
                    .selected_text(out_label)
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut audio_cfg.output_device, None, "System Default");
                        for dev in &devices.output_devices {
                            ui.selectable_value(
                                &mut audio_cfg.output_device,
                                Some(dev.clone()),
                                dev,
                            );
                        }
                    });
            });

            // Input device
            let in_label = audio_cfg
                .input_device
                .clone()
                .unwrap_or_else(|| "System Default".to_string());
            ui.horizontal(|ui| {
                ui.label("入力デバイス:");
                egui::ComboBox::from_id_salt("cfg_in_dev")
                    .selected_text(in_label)
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut audio_cfg.input_device, None, "System Default");
                        for dev in &devices.input_devices {
                            ui.selectable_value(
                                &mut audio_cfg.input_device,
                                Some(dev.clone()),
                                dev,
                            );
                        }
                    });
            });

            // MIDI Input port
            ui.add_space(6.0);
            ui.label(RichText::new("MIDI 入力").strong().size(13.0));
            ui.separator();

            let midi_label = audio_cfg
                .midi_input_port
                .clone()
                .unwrap_or_else(|| "すべて".to_string());
            ui.horizontal(|ui| {
                ui.label("MIDI ポート:");
                egui::ComboBox::from_id_salt("cfg_midi_port")
                    .selected_text(midi_label)
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut audio_cfg.midi_input_port, None, "すべて");
                        for p in midi_ports {
                            ui.selectable_value(
                                &mut audio_cfg.midi_input_port,
                                Some(p.clone()),
                                p,
                            );
                        }
                    });
                if ui.button("テスト (C4)").clicked() {
                    actions.push(UiAction::SendTestMidiNote);
                }
            });

            ui.add_space(8.0);
            if ui.button("Audio / MIDI 設定を適用して再起動").clicked() {
                actions.push(UiAction::ApplyAudioMidiSettings);
            }

            ui.add_space(12.0);
            ui.label(RichText::new("VST3 スキャンフォルダ").strong().size(13.0));
            ui.separator();

            let mut remove_idx = None;
            for (i, path) in plugin_cache.scan_paths.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(path.to_string_lossy().as_ref())
                            .monospace()
                            .size(11.0)
                            .color(S1Colors::TEXT_SECONDARY),
                    );
                    if ui.small_button("削除").clicked() {
                        remove_idx = Some(i);
                    }
                });
            }
            if let Some(idx) = remove_idx {
                plugin_cache.scan_paths.remove(idx);
                plugin_cache.save_to_disk();
            }

            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(new_scan_path_input)
                        .hint_text(r"例: C:\Program Files\Common Files\VST3")
                        .desired_width(320.0),
                );
                if ui.button("追加").clicked() {
                    let trimmed = new_scan_path_input.trim();
                    if !trimmed.is_empty() {
                        plugin_cache.scan_paths.push(PathBuf::from(trimmed));
                        plugin_cache.save_to_disk();
                        new_scan_path_input.clear();
                    }
                }
            });

            ui.add_space(6.0);
            if ui.button("今すぐ VST3 を再スキャン").clicked() {
                actions.push(UiAction::RescanPlugins);
            }
        });

    *open = still_open;
}
