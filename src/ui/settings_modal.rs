use crate::audio::AudioDeviceLists;
use crate::model::plugin::PluginCache;
use crate::model::session::{AudioConfig, AudioDriver};
use crate::model::prefs::Prefs;
use crate::theme::{S1Colors, Skin, UiFont};
use crate::ui::UiAction;
use egui::{Context, RichText};
use std::path::PathBuf;

#[allow(clippy::too_many_arguments)]
pub fn draw_settings_modal(
    ctx: &Context,
    open: &mut bool,
    audio_cfg: &mut AudioConfig,
    on_asio: bool,
    devices: &AudioDeviceLists,
    midi_ports: &[String],
    plugin_cache: &mut PluginCache,
    new_scan_path_input: &mut String,
    prefs: &mut Prefs,
    actions: &mut Vec<UiAction>,
) {
    if !*open {
        return;
    }

    let mut still_open = *open;
    egui::Window::new("オプション")
        .open(&mut still_open)
        .collapsible(false)
        .resizable(true)
        .default_width(480.0)
        .show(ctx, |ui| {
            draw_look(ui, prefs);

            ui.add_space(12.0);
            ui.label(RichText::new("オーディオデバイス").strong().size(13.0));
            ui.separator();

            // Audio device: an ASIO driver, or Windows audio with its own devices
            let asio = audio_cfg.driver.asio(&devices.asio_drivers).map(str::to_string);
            ui.horizontal(|ui| {
                ui.label("オーディオデバイス:");
                egui::ComboBox::from_id_salt("cfg_driver")
                    .selected_text(asio.as_deref().unwrap_or("Windows Audio"))
                    .width(320.0)
                    .show_ui(ui, |ui| {
                        for name in &devices.asio_drivers {
                            if ui.selectable_label(asio.as_ref() == Some(name), name).clicked() {
                                audio_cfg.driver = AudioDriver::Asio(name.clone());
                            }
                        }
                        if ui.selectable_label(asio.is_none(), "Windows Audio").clicked() {
                            audio_cfg.driver = AudioDriver::Windows;
                        }
                    });
                if asio.is_some() && ui.add_enabled(on_asio, egui::Button::new("コントロールパネル")).clicked() {
                    actions.push(UiAction::AsioControlPanel);
                }
            });

            if asio.is_none() {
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
            }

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
            ui.label(RichText::new("プラグインフォルダ").strong().size(13.0));
            ui.separator();

            let mut remove_idx = None;
            for (i, path) in plugin_cache.scan_paths.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(path.to_string_lossy().as_ref())
                            .monospace()
                            .size(11.0)
                            .color(S1Colors::TEXT_SECONDARY()),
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
            if ui.button("今すぐ再スキャン").clicked() {
                actions.push(UiAction::RescanPlugins);
            }
        });

    *open = still_open;
}

/// Skin, font and the colors of the custom skin
fn draw_look(ui: &mut egui::Ui, prefs: &mut Prefs) {
    ui.label(RichText::new("外観").strong().size(13.0));
    ui.separator();
    egui::Grid::new("cfg_look").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
        ui.label("スキン:");
        egui::ComboBox::from_id_salt("cfg_skin")
            .selected_text(prefs.skin.label())
            .width(200.0)
            .show_ui(ui, |ui| {
                for skin in Skin::ALL {
                    ui.selectable_value(&mut prefs.skin, skin, skin.label());
                }
            });
        ui.end_row();

        ui.label("フォント:");
        egui::ComboBox::from_id_salt("cfg_font")
            .selected_text(prefs.font.label())
            .width(200.0)
            .show_ui(ui, |ui| {
                for font in UiFont::ALL {
                    ui.selectable_value(&mut prefs.font, font, font.label());
                }
            });
        ui.end_row();

        // What is on screen; editing a color turns it into the custom skin
        ui.label("色:");
        let mut colors = match prefs.skin {
            Skin::Custom => prefs.custom_colors,
            skin => skin.base_colors().unwrap_or_default(),
        };
        let before = colors;
        ui.horizontal(|ui| {
            for (name, rgb) in [
                ("背景", &mut colors.background),
                ("枠", &mut colors.frame),
                ("ボタン", &mut colors.button),
                ("文字", &mut colors.text),
                ("選択", &mut colors.accent),
            ] {
                ui.label(name);
                egui::color_picker::color_edit_button_srgb(ui, rgb);
                ui.add_space(4.0);
            }
        });
        if colors != before {
            prefs.custom_colors = colors;
            prefs.skin = Skin::Custom;
        }
        ui.end_row();
    });
}
