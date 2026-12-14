use crate::audio::AudioEngine;
use crate::model::session::{Session, TrackId};
use crate::theme::{
    flat_widgets, s1_icon_button, s1_tab_button, S1Colors, S1Icon,
};
use crate::ui::command::{self, Cmd, Dir, NavMode};
use crate::ui::{add_track_menu, format_bbt, EditArea, EditCmd, LowerView, Tool, UiAction};
use egui::{
    Align, Align2, FontId, Layout, Rect, RichText, Sense, Stroke, StrokeKind, Ui,
    UiBuilder, Vec2,
};

const BAR_H: f32 = 24.0;
const TO_START: Cmd = Cmd::Nav(Dir::Home, NavMode::Move);

fn check(on: bool, label: &str) -> String {
    format!("{} {}", if on { "✔" } else { "   " }, label)
}

#[allow(clippy::too_many_arguments)]
pub fn draw_top_bar(
    ui: &mut Ui,
    session: &Session,
    selected_track_id: TrackId,
    show_browser: &mut bool,
    console_narrow: &mut bool,
    console_channel_list: &mut bool,
    console_instruments: &mut bool,
    show_settings: &mut bool,
    prefs: &crate::model::prefs::Prefs,
    updates: &mut crate::ui::updates::Updates,
    editor_shown: bool,
    console_shown: bool,
    can_undo: bool,
    can_redo: bool,
    edit_area: EditArea,
    tool: &mut Tool,
    actions: &mut Vec<UiAction>,
) {
    let bar = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), BAR_H));

    // Song title, centered on the bar
    ui.painter().text(
        bar.center(),
        Align2::CENTER_CENTER,
        session.display_name(),
        FontId::proportional(12.0),
        S1Colors::TEXT_SECONDARY(),
    );

    ui.allocate_ui_with_layout(bar.size(), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        ui.scope(|ui| {
            flat_widgets(ui);

            ui.menu_button("File", |ui| {
                if ui.button(command::label("新規", Cmd::NewSong)).clicked() {
                    actions.push(UiAction::NewSong);
                    ui.close_menu();
                }
                if ui.button(command::label("開く…", Cmd::OpenSong)).clicked() {
                    actions.push(UiAction::OpenSession);
                    ui.close_menu();
                }
                // Songs in the songs folder, the latest saved first; then the
                // ones Studio One opened last
                ui.menu_button("保存したソング", |ui| {
                    let songs = crate::model::songs_folder::list_songs(
                        &prefs.songs_folder(),
                    );
                    let studio_one = crate::model::studio_one::recent_songs();
                    if songs.is_empty() && studio_one.is_empty() {
                        ui.label(RichText::new("なし").color(S1Colors::TEXT_MUTED()));
                    }
                    egui::ScrollArea::vertical().max_height(480.0).show(ui, |ui| {
                        let mut open = |ui: &mut egui::Ui, path: std::path::PathBuf| {
                            let name = path
                                .file_stem()
                                .map(|s| s.to_string_lossy().into_owned())
                                .unwrap_or_default();
                            let full = path.display().to_string();
                            if ui.button(name).on_hover_text(full).clicked() {
                                actions.push(UiAction::OpenSongFile(path));
                                ui.close_menu();
                            }
                        };
                        let own = !songs.is_empty();
                        for path in songs {
                            open(ui, path);
                        }
                        if !studio_one.is_empty() {
                            if own {
                                ui.separator();
                            }
                            ui.label(RichText::new("Studio One").small().color(S1Colors::TEXT_MUTED()));
                            for path in studio_one {
                                open(ui, path);
                            }
                        }
                    });
                });
                if ui.button(command::label("閉じる", Cmd::CloseSong)).clicked() {
                    actions.push(UiAction::CloseSong);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button(command::label("保存", Cmd::Save)).clicked() {
                    actions.push(UiAction::SaveSession);
                    ui.close_menu();
                }
                if ui.button("名前を付けて保存…").clicked() {
                    actions.push(UiAction::SaveSessionAs);
                    ui.close_menu();
                }
                let version = command::label("別バージョンとして保存…", Cmd::SaveNewVersion);
                if ui.button(version).clicked() {
                    actions.push(UiAction::Cmd(Cmd::SaveNewVersion));
                    ui.close_menu();
                }
                ui.separator();
                let import = command::label("オーディオファイルを読み込み…", Cmd::ImportFile);
                if ui.button(import).clicked() {
                    actions.push(UiAction::ImportAudioDialog);
                    ui.close_menu();
                }
                for (text, cmd) in [
                    ("別のソングから読み込み…", Cmd::ImportSongData),
                    ("ミックスダウンを書き出し…", Cmd::ExportMixdown),
                    ("ステムを書き出し…", Cmd::ExportStems),
                    ("MIDI を書き出し…", Cmd::ExportMidi),
                    ("DAWproject を書き出し…", Cmd::ExportProject),
                ] {
                    if ui.button(command::label(text, cmd)).clicked() {
                        actions.push(UiAction::Cmd(cmd));
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.button(command::label("ソング設定…", Cmd::SongSetup)).clicked() {
                    actions.push(UiAction::Cmd(Cmd::SongSetup));
                    ui.close_menu();
                }
                if ui.button(command::label("オプション…", Cmd::Options)).clicked() {
                    *show_settings = true;
                    ui.close_menu();
                }
                if ui.button("アップデートを確認…").clicked() {
                    updates.check_now();
                    ui.close_menu();
                }
            });

            ui.menu_button("Edit", |ui| {
                let undo = command::label("元に戻す", Cmd::Undo);
                if ui
                    .add_enabled(can_undo, egui::Button::new(undo))
                    .clicked()
                {
                    actions.push(UiAction::Undo);
                    ui.close_menu();
                }
                let redo = command::label("やり直す", Cmd::Redo);
                if ui
                    .add_enabled(can_redo, egui::Button::new(redo))
                    .clicked()
                {
                    actions.push(UiAction::Redo);
                    ui.close_menu();
                }
                ui.separator();
                for (text, cmd) in [
                    ("切り取り", EditCmd::Cut),
                    ("コピー", EditCmd::Copy),
                    ("貼り付け", EditCmd::Paste),
                    ("複製", EditCmd::Duplicate),
                    ("共有複製", EditCmd::DuplicateShared),
                    ("カーソル位置で分割", EditCmd::Split),
                    ("カーソル位置へ移動", EditCmd::MoveToCursor),
                    ("削除", EditCmd::Delete),
                    ("すべて選択", EditCmd::SelectAll),
                    ("選択を解除", EditCmd::DeselectAll),
                ] {
                    // Notes cannot be split
                    let works = !(edit_area == EditArea::Editor && cmd == EditCmd::Split);
                    let text = command::label(text, Cmd::Edit(cmd));
                    if ui.add_enabled(works, egui::Button::new(text)).clicked() {
                        actions.push(UiAction::Edit(cmd, None));
                        ui.close_menu();
                    }
                }
            });

            ui.menu_button("Track", |ui| {
                add_track_menu(ui, actions);
                ui.separator();
                if ui
                    .add_enabled(
                        selected_track_id != 0,
                        egui::Button::new(command::label("トラックを削除", Cmd::RemoveTrack)),
                    )
                    .clicked()
                {
                    actions.push(UiAction::Cmd(Cmd::RemoveTrack));
                    ui.close_menu();
                }
            });

            ui.menu_button("View", |ui| {
                let browser = command::label("Browser", Cmd::Browser);
                if ui.button(check(*show_browser, &browser)).clicked() {
                    *show_browser = !*show_browser;
                    ui.close_menu();
                }
                let editor = command::label("Editor", Cmd::Editor);
                if ui.button(check(editor_shown, &editor)).clicked() {
                    actions.push(UiAction::Cmd(Cmd::Editor));
                    ui.close_menu();
                }
                let console = command::label("Console", Cmd::Console);
                if ui.button(check(console_shown, &console)).clicked() {
                    actions.push(UiAction::Cmd(Cmd::Console));
                    ui.close_menu();
                }
                if ui.button(check(session.show_lyrics, "歌詞")).clicked() {
                    actions.push(UiAction::ToggleLyrics);
                    ui.close_menu();
                }
                ui.menu_button("スキン", |ui| {
                    let now = crate::theme::current_skin();
                    for skin in crate::theme::Skin::ALL {
                        if ui.button(check(now == skin, skin.label())).clicked() {
                            actions.push(UiAction::SetSkin(skin));
                            ui.close_menu();
                        }
                    }
                });
                ui.separator();
                let narrow = command::label("Narrow コンソール", Cmd::NarrowConsole);
                if ui.button(check(*console_narrow, &narrow)).clicked() {
                    *console_narrow = !*console_narrow;
                    ui.close_menu();
                }
                if ui.button(check(*console_channel_list, "チャンネル一覧")).clicked() {
                    *console_channel_list = !*console_channel_list;
                    ui.close_menu();
                }
                if ui.button(check(*console_instruments, "インストゥルメント")).clicked() {
                    *console_instruments = !*console_instruments;
                    ui.close_menu();
                }
                ui.separator();
                for (text, cmd) in [
                    ("エディタを別ウィンドウに", Cmd::DetachedEditor),
                    ("コンソールを別ウィンドウに", Cmd::DetachedConsole),
                    ("録音パネル", Cmd::RecordPanel),
                    ("QWERTY キーボード", Cmd::QwertyKeyboard),
                    ("全画面表示", Cmd::Fullscreen),
                    ("コマンドを探す…", Cmd::FindCommand),
                    ("ショートカット一覧", Cmd::Shortcuts),
                ] {
                    if ui.button(command::label(text, cmd)).clicked() {
                        actions.push(UiAction::Cmd(cmd));
                        ui.close_menu();
                    }
                }
            });
        });

        ui.add_space(14.0);
        for (icon, choice, name) in [
            (S1Icon::Pointer, Tool::Arrow, "選択ツール"),
            (S1Icon::Pencil, Tool::Pen, "ペンツール"),
            (S1Icon::Knife, Tool::Split, "分割ツール"),
            (S1Icon::Eraser, Tool::Eraser, "消しゴムツール"),
            (S1Icon::Bend, Tool::Bend, "ベンドツール"),
            (S1Icon::Monitor, Tool::Listen, "リッスンツール"),
        ] {
            let on = *tool == choice;
            if s1_icon_button(ui, icon, on, S1Colors::ACCENT(), Vec2::new(24.0, 20.0))
                .on_hover_text(command::label(name, Cmd::Tool(choice)))
                .clicked()
            {
                *tool = choice;
            }
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            flat_widgets(ui);
            if ui
                .button(RichText::new("⚙").size(14.0))
                .on_hover_text("オプション")
                .clicked()
            {
                *show_settings = true;
            }
        });
    });
}

/// F2 / F3 behaviour: show the view, or hide the lower zone when it is already shown.
pub fn toggle_lower(lower: &mut Option<LowerView>, view: LowerView) {
    *lower = if *lower == Some(view) { None } else { Some(view) };
}

/// Studio One style transport bar: performance + sample rate on the left,
/// transport + time + tempo in the center, Edit / Mix / Browse on the right.
pub fn draw_bottom_transport(
    ui: &mut Ui,
    session: &mut Session,
    engine: &AudioEngine,
    plugin_latency_ms: f32,
    status_message: &str,
    show_browser: &mut bool,
    editor_shown: bool,
    console_shown: bool,
    actions: &mut Vec<UiAction>,
) {
    let bar = Rect::from_min_size(ui.cursor().min, Vec2::new(ui.available_width(), BAR_H));

    // Center group width is measured each frame and reused to keep it centered.
    let width_id = egui::Id::new("transport_center_w");
    let center_w = ui
        .data(|d| d.get_temp::<f32>(width_id))
        .unwrap_or(250.0);
    let center = Rect::from_center_size(bar.center(), Vec2::new(center_w, BAR_H));
    ui.painter().rect(
        center.expand2(Vec2::new(10.0, 3.0)),
        crate::theme::rad(5),
        S1Colors::BG_LCD(),
        Stroke::new(1.0_f32, S1Colors::BORDER_SUBTLE()),
        StrokeKind::Outside,
    );

    ui.allocate_ui_with_layout(bar.size(), Layout::left_to_right(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 8.0;

        // Performance meter
        let cpu = engine.cpu_load_percent();
        let (cpu_rect, cpu_resp) = ui.allocate_exact_size(Vec2::new(44.0, 8.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(cpu_rect, crate::theme::rad(1), S1Colors::BG_LCD());
        p.rect_stroke(
            cpu_rect,
            crate::theme::rad(1),
            Stroke::new(1.0_f32, S1Colors::BORDER_SUBTLE()),
            StrokeKind::Outside,
        );
        let fill_w = (cpu / 100.0).clamp(0.0, 1.0) * cpu_rect.width();
        if fill_w > 0.5 {
            p.rect_filled(
                Rect::from_min_size(cpu_rect.min, Vec2::new(fill_w, cpu_rect.height())),
                crate::theme::rad(1),
                if cpu > 75.0 {
                    S1Colors::METER_RED()
                } else if cpu > 45.0 {
                    S1Colors::METER_YELLOW()
                } else {
                    S1Colors::METER_GREEN()
                },
            );
        }
        cpu_resp.on_hover_text(format!("CPU {:.0}%", cpu));

        // Plugin latency only (Studio One style): 0 ms until a plugin adds delay
        let sr = engine.actual_sample_rate as f32;
        ui.label(
            RichText::new(format!("{:.1} kHz   {:.1} ms", sr / 1000.0, plugin_latency_ms))
                .size(10.5)
                .color(S1Colors::TEXT_SECONDARY()),
        );

        let status_w = (center.left() - 16.0 - ui.cursor().left()).max(0.0);
        if status_w > 40.0 {
            ui.allocate_ui_with_layout(
                Vec2::new(status_w, BAR_H),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(status_message)
                                .size(10.0)
                                .color(S1Colors::TEXT_MUTED()),
                        )
                        .truncate(),
                    );
                },
            );
        }

        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if s1_tab_button(ui, "Browse", *show_browser, Vec2::new(50.0, 22.0))
                .on_hover_text(command::key_of(Cmd::Browser))
                .clicked()
            {
                *show_browser = !*show_browser;
            }
            if s1_tab_button(ui, "Mix", console_shown, Vec2::new(32.0, 22.0))
                .on_hover_text(command::key_of(Cmd::Console))
                .clicked()
            {
                actions.push(UiAction::Cmd(Cmd::Console));
            }
            if s1_tab_button(ui, "Edit", editor_shown, Vec2::new(32.0, 22.0))
                .on_hover_text(command::key_of(Cmd::Editor))
                .clicked()
            {
                actions.push(UiAction::Cmd(Cmd::Editor));
            }
        });
    });

    // Center display
    let mut c = ui.new_child(
        UiBuilder::new()
            .id_salt("transport_center")
            .max_rect(center)
            .layout(Layout::left_to_right(Align::Center)),
    );
    {
        let ui = &mut c;
        ui.spacing_mut().item_spacing.x = 8.0;
        let b = Vec2::new(24.0, 20.0);

        let running = engine.is_running();
        if s1_icon_button(ui, S1Icon::Power, running, S1Colors::ACCENT(), b)
            .on_hover_text("Audio Engine")
            .clicked()
        {
            actions.push(UiAction::ToggleAudioEngine);
        }

        // Transport
        ui.spacing_mut().item_spacing.x = 2.0;
        let playing = engine.transport_playing();
        if s1_icon_button(ui, S1Icon::ToStart, false, S1Colors::ACCENT(), b)
            .on_hover_text(command::key_of(TO_START))
            .clicked()
        {
            actions.push(UiAction::Cmd(TO_START));
        }
        if s1_icon_button(ui, S1Icon::Stop, false, S1Colors::ACCENT(), b).clicked() {
            actions.push(UiAction::Cmd(Cmd::Stop));
        }
        if s1_icon_button(ui, S1Icon::Play, playing, S1Colors::PLAY_GREEN(), b)
            .on_hover_text(command::key_of(Cmd::TogglePlay))
            .clicked()
        {
            actions.push(UiAction::Cmd(Cmd::TogglePlay));
        }
        if s1_icon_button(ui, S1Icon::Record, engine.transport_recording(), S1Colors::ARM_RED(), b)
            .on_hover_text(command::key_of(Cmd::Record))
            .clicked()
        {
            actions.push(UiAction::ToggleRecord);
        }
        if s1_icon_button(ui, S1Icon::Loop, session.loop_enabled, S1Colors::ACCENT(), b)
            .on_hover_text(command::key_of(Cmd::Loop))
            .clicked()
        {
            session.loop_enabled = !session.loop_enabled;
        }
        ui.spacing_mut().item_spacing.x = 8.0;

        let pos = engine.transport_position();
        ui.add_space(4.0);
        ui.add(
            egui::Label::new(
                RichText::new(format!("{:>9}", format_bbt(pos)))
                    .font(FontId::monospace(14.0))
                    .color(S1Colors::TEXT_PRIMARY()),
            )
            .selectable(false),
        );
        let secs = pos * 60.0 / session.bpm.max(1.0) as f64;
        ui.label(
            RichText::new(format!("{}:{:06.3}", (secs / 60.0).floor() as i64, secs % 60.0))
                .font(FontId::monospace(10.5))
                .color(S1Colors::TEXT_MUTED()),
        );
        ui.add_space(4.0);

        ui.label(
            RichText::new("4/4")
                .size(13.0)
                .color(S1Colors::TEXT_PRIMARY()),
        );

        ui.scope(|ui| {
            flat_widgets(ui);
            ui.style_mut().override_font_id = Some(FontId::proportional(13.0));
            ui.add(
                egui::DragValue::new(&mut session.bpm)
                    .speed(0.1)
                    .range(30.0..=300.0)
                    .fixed_decimals(2),
            )
            .on_hover_text("Tempo");
        });

        if s1_icon_button(
            ui,
            S1Icon::Metronome,
            session.metronome_enabled,
            S1Colors::ACCENT(),
            b,
        )
        .on_hover_text(command::label("Metronome", Cmd::Click))
        .clicked()
        {
            session.metronome_enabled = !session.metronome_enabled;
        }

        ui.scope(|ui| {
            flat_widgets(ui);
            ui.add(
                egui::DragValue::new(&mut session.metronome_volume_db)
                    .speed(0.5)
                    .range(-48.0..=0.0)
                    .fixed_decimals(0)
                    .suffix(" dB"),
            );
        });
    }
    let measured = c.min_rect().width();
    ui.data_mut(|d| d.insert_temp(width_id, measured));
}
