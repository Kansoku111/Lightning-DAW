use crate::audio::AudioEngine;
use crate::model::session::{Session, TrackKind};
use crate::theme::{s1_tab_button, s1_toggle_button, S1Colors};
use crate::ui::UiAction;
use egui::{Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Stroke, StrokeKind, Ui, Vec2};

pub fn draw_top_bar(
    ui: &mut Ui,
    session: &Session,
    show_inspector: &mut bool,
    show_settings: &mut bool,
    scanning: bool,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;

        // Studio One style left Inspector toggle ("i")
        if s1_toggle_button(
            ui,
            "i",
            *show_inspector,
            S1Colors::ACCENT_BLUE,
            Vec2::new(22.0, 22.0),
        )
        .on_hover_text("Inspector 開閉 (F4)")
        .clicked()
        {
            *show_inspector = !*show_inspector;
        }

        // Compact File menu (Studio One menu bar style)
        ui.menu_button("File", |ui| {
            if ui.button("新規 SYNCROOM テンプレート").clicked() {
                actions.push(UiAction::NewSyncroomTemplate);
                ui.close_menu();
            }
            if ui.button("セッションを開く...").clicked() {
                actions.push(UiAction::OpenSession);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("上書き保存 (Ctrl+S)").clicked() {
                actions.push(UiAction::SaveSession);
                ui.close_menu();
            }
            if ui.button("名前を付けて保存...").clicked() {
                actions.push(UiAction::SaveSessionAs);
                ui.close_menu();
            }
        });

        ui.menu_button("Track", |ui| {
            if ui.button("+ Audio トラック").clicked() {
                actions.push(UiAction::AddTrack(TrackKind::Audio));
                ui.close_menu();
            }
            if ui.button("+ Instrument トラック").clicked() {
                actions.push(UiAction::AddTrack(TrackKind::Instrument));
                ui.close_menu();
            }
            if ui.button("+ FX チャンネル").clicked() {
                actions.push(UiAction::AddTrack(TrackKind::FxBus));
                ui.close_menu();
            }
            if ui.button("+ SYNCROOM バス").clicked() {
                actions.push(UiAction::AddTrack(TrackKind::SyncroomBus));
                ui.close_menu();
            }
        });

        ui.separator();

        // Quick SYNCROOM Bridge pill
        let sr_active = session.has_syncroom_loaded();
        if s1_toggle_button(
            ui,
            if sr_active {
                "● SYNCROOM"
            } else {
                "+ SYNCROOM"
            },
            sr_active,
            S1Colors::SYNCROOM_GREEN,
            Vec2::new(98.0, 22.0),
        )
        .on_hover_text("SYNCROOM VST3 Bridge を起動 / エディタを前面表示")
        .clicked()
        {
            actions.push(UiAction::QuickSyncroomBridge);
        }

        ui.separator();

        // Session title pill
        ui.label(
            RichText::new(format!("⚡ {}", session.name))
                .strong()
                .size(12.0)
                .color(S1Colors::TEXT_PRIMARY),
        );

        // Right-aligned Audio / Scan controls
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button("⚙ Audio / MIDI").clicked() {
                *show_settings = true;
            }
            if ui
                .add_enabled(
                    !scanning,
                    egui::Button::new(if scanning {
                        "スキャン中..."
                    } else {
                        "VST3 スキャン"
                    }),
                )
                .clicked()
            {
                actions.push(UiAction::RescanPlugins);
            }
        });
    });
}

/// Studio One 6/7 signature bottom transport & view bar:
/// Left: Performance CPU meter + Audio Info | Center: Recessed LCD Transport (Power, 4/4, BPM, Click) | Right: Inspector / Mix / Browse tabs
#[allow(clippy::too_many_arguments)]
pub fn draw_bottom_transport(
    ui: &mut Ui,
    session: &mut Session,
    engine: &AudioEngine,
    status_message: &str,
    show_inspector: &mut bool,
    show_browser: &mut bool,
    actions: &mut Vec<UiAction>,
) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;

        // 1. Left: Studio One Performance mini bar + Audio SR
        let cpu = engine.cpu_load_percent();
        let (cpu_rect, _) = ui.allocate_exact_size(Vec2::new(66.0, 26.0), egui::Sense::hover());
        if ui.is_rect_visible(cpu_rect) {
            let p = ui.painter();
            p.rect(
                cpu_rect,
                CornerRadius::same(2),
                S1Colors::BG_LCD,
                Stroke::new(1.0_f32, S1Colors::BORDER_DARK),
                StrokeKind::Inside,
            );
            let bar_w = ((cpu / 100.0).clamp(0.0, 1.0)) * (cpu_rect.width() - 4.0);
            let bar_col = if cpu > 75.0 {
                S1Colors::METER_RED
            } else if cpu > 45.0 {
                S1Colors::METER_YELLOW
            } else {
                S1Colors::ACCENT_BLUE
            };
            if bar_w > 1.0 {
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(cpu_rect.left() + 2.0, cpu_rect.bottom() - 5.0),
                        Pos2::new(cpu_rect.left() + 2.0 + bar_w, cpu_rect.bottom() - 2.0),
                    ),
                    CornerRadius::ZERO,
                    bar_col,
                );
            }
            p.text(
                Pos2::new(cpu_rect.center().x, cpu_rect.top() + 10.0),
                egui::Align2::CENTER_CENTER,
                format!("CPU {:3.0}%", cpu),
                egui::FontId::monospace(10.0),
                S1Colors::TEXT_PRIMARY,
            );
        }

        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(
                RichText::new(format!(
                    "{:.1} kHz · {}",
                    engine.actual_sample_rate as f32 / 1000.0,
                    engine.active_output_name
                ))
                .size(10.0)
                .color(S1Colors::TEXT_SECONDARY),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(status_message)
                        .size(9.5)
                        .color(S1Colors::TEXT_MUTED),
                )
                .truncate(),
            );
        });

        ui.separator();

        // 2. Center: Studio One Recessed LCD Transport Panel
        Frame::new()
            .fill(S1Colors::BG_LCD)
            .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
            .corner_radius(CornerRadius::same(3))
            .inner_margin(Margin::symmetric(8, 3))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    let running = engine.is_running();
                    if s1_toggle_button(
                        ui,
                        if running { "● ON" } else { "OFF" },
                        running,
                        S1Colors::SYNCROOM_GREEN,
                        Vec2::new(48.0, 22.0),
                    )
                    .on_hover_text("Audio Engine 電源")
                    .clicked()
                    {
                        actions.push(UiAction::ToggleAudioEngine);
                    }

                    ui.label(
                        RichText::new("4/4")
                            .monospace()
                            .strong()
                            .size(12.0)
                            .color(S1Colors::ACCENT_CYAN),
                    );

                    ui.add(
                        egui::DragValue::new(&mut session.bpm)
                            .speed(0.5)
                            .range(30.0..=300.0)
                            .fixed_decimals(1)
                            .suffix(" BPM"),
                    );

                    if s1_toggle_button(
                        ui,
                        "Click",
                        session.metronome_enabled,
                        S1Colors::ACCENT_BLUE,
                        Vec2::new(42.0, 22.0),
                    )
                    .on_hover_text("メトロノーム ON/OFF")
                    .clicked()
                    {
                        session.metronome_enabled = !session.metronome_enabled;
                    }

                    ui.add(
                        egui::DragValue::new(&mut session.metronome_volume_db)
                            .speed(0.5)
                            .range(-48.0..=0.0)
                            .fixed_decimals(0)
                            .suffix("dB"),
                    )
                    .on_hover_text("メトロノーム音量");

                    if s1_toggle_button(
                        ui,
                        "🎹 C4",
                        false,
                        S1Colors::ACCENT_BLUE,
                        Vec2::new(44.0, 22.0),
                    )
                    .on_hover_text("Arm/Monitor中のInstrumentトラックへC4テストノート送信")
                    .clicked()
                    {
                        actions.push(UiAction::SendTestMidiNote);
                    }
                });
            });

        // 3. Right: Studio One Signature Bottom-Right Panel Tabs (Inspector | Mix | Browse)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if s1_tab_button(ui, "Browse", *show_browser, Vec2::new(62.0, 26.0))
                .on_hover_text("ブラウザ開閉 (F5)")
                .clicked()
            {
                *show_browser = !*show_browser;
            }
            let _ = s1_tab_button(ui, "Mix", true, Vec2::new(54.0, 26.0))
                .on_hover_text("Console (メイン画面)");
            if s1_tab_button(ui, "Inspector", *show_inspector, Vec2::new(68.0, 26.0))
                .on_hover_text("インスペクタ開閉 (F4)")
                .clicked()
            {
                *show_inspector = !*show_inspector;
            }
        });
    });

    let _ = Color32::WHITE;
}
