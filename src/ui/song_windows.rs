//! The windows of the song as a whole: Add Tracks (T), Song Setup (Ctrl+.),
//! Import Song Data (Ctrl+Shift+I) and "save before closing?".

use crate::model::session::{AudioInputRoute, Session, TrackId, TrackKind, TrackOutputRoute};
use crate::model::song::{ImportOptions, NewTracks};
use crate::ui::track_color_swatches;
use egui::{Align2, Context, Key, TextEdit, Ui};

pub enum SongWindow {
    /// `fresh`: not shown yet, so the name field takes the keyboard
    AddTracks { new: NewTracks, fresh: bool },
    Setup(SongSetup),
    Import(Box<SongImport>),
    /// Leaving a song with unsaved changes
    Close(Leave),
    /// Lines of text for the lyrics track, from `beat` on
    Lyrics {
        text: String,
        beat: f64,
        fresh: bool,
    },
}

#[derive(Clone)]
pub struct SongSetup {
    pub title: String,
    pub bpm: f32,
    /// Bar.beat.sixteenth, or empty for none
    pub start: String,
    pub end: String,
}

pub struct SongImport {
    pub song: Session,
    /// (track, picked)
    pub tracks: Vec<(TrackId, bool)>,
    pub options: ImportOptions,
}

impl SongImport {
    pub fn new(song: Session) -> Self {
        Self {
            tracks: song.tracks.iter().map(|t| (t.id, true)).collect(),
            song,
            options: ImportOptions::default(),
        }
    }
}

/// What leaving the song is for.
pub enum Leave {
    /// Ctrl+W: an empty song
    Close,
    New,
    Open(std::path::PathBuf),
    Quit,
    Update,
}

pub enum SongRequest {
    AddTracks(NewTracks),
    Setup(SongSetup),
    Import(Box<SongImport>),
    /// Leave the song, saving first or not
    Close { save: bool, next: Leave },
    Lyrics { text: String, beat: f64 },
}

pub fn new_tracks_defaults() -> NewTracks {
    NewTracks {
        name: String::new(),
        count: 1,
        kind: TrackKind::Audio,
        color: None,
        input: AudioInputRoute::Mono(0),
        output: TrackOutputRoute::Master,
    }
}

enum Answer {
    Open,
    Ok,
    Cancel,
}

/// OK / Cancel at the bottom of a window; Enter and Esc do the same.
fn ok_cancel(ui: &mut Ui) -> Answer {
    ui.add_space(4.0);
    let mut answer = Answer::Open;
    ui.horizontal(|ui| {
        if ui.button("OK").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
            answer = Answer::Ok;
        }
        if ui.button("キャンセル").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
            answer = Answer::Cancel;
        }
    });
    answer
}

fn window(ctx: &Context, title: &str, open: &mut bool, contents: impl FnOnce(&mut Ui)) {
    egui::Window::new(title)
        .id(egui::Id::new("song_window"))
        .open(open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, -40.0])
        .show(ctx, contents);
}

/// Draws the open window. `buses`: the FX channels of this song. Returns what was
/// asked for with OK; the window is then closed.
pub fn draw_song_window(
    ctx: &Context,
    state: &mut Option<SongWindow>,
    name: &str,
    buses: &[(TrackId, String)],
) -> Option<SongRequest> {
    let current = state.as_mut()?;
    let mut open = true;
    let mut answer = Answer::Open;
    let mut save = true;
    match current {
        SongWindow::Lyrics { text, fresh, .. } => {
            window(ctx, "歌詞を貼り付け", &mut open, |ui| {
                let edit = ui.add(
                    TextEdit::multiline(text)
                        .desired_rows(10)
                        .desired_width(300.0),
                );
                if std::mem::take(fresh) {
                    edit.request_focus();
                }
                // Enter starts a new line here, so only the buttons answer
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() {
                        answer = Answer::Ok;
                    }
                    let esc = ui.input(|i| i.key_pressed(Key::Escape));
                    if ui.button("キャンセル").clicked() || esc {
                        answer = Answer::Cancel;
                    }
                });
            });
        }
        SongWindow::AddTracks { new, fresh } => window(ctx, "トラックを追加", &mut open, |ui| {
            add_tracks_fields(ui, new, std::mem::take(fresh), buses);
            answer = ok_cancel(ui);
        }),
        SongWindow::Setup(setup) => window(ctx, "ソング設定", &mut open, |ui| {
            egui::Grid::new("song_setup").num_columns(2).show(ui, |ui| {
                ui.label("タイトル");
                ui.add(TextEdit::singleline(&mut setup.title).desired_width(220.0));
                ui.end_row();
                ui.label("テンポ");
                ui.add(
                    egui::DragValue::new(&mut setup.bpm)
                        .speed(0.1)
                        .range(30.0..=300.0)
                        .fixed_decimals(2),
                );
                ui.end_row();
                ui.label("開始");
                ui.add(TextEdit::singleline(&mut setup.start).desired_width(90.0));
                ui.end_row();
                ui.label("終了");
                ui.add(TextEdit::singleline(&mut setup.end).desired_width(90.0));
                ui.end_row();
            });
            answer = ok_cancel(ui);
        }),
        SongWindow::Import(import) => {
            let title = format!("読み込み — {}", import.song.display_name());
            window(ctx, &title, &mut open, |ui| {
                import_fields(ui, import);
                answer = ok_cancel(ui);
            });
        }
        SongWindow::Close(_) => window(ctx, name, &mut open, |ui| {
            ui.label("変更を保存しますか？");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if ui.button("保存").clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                    answer = Answer::Ok;
                }
                if ui.button("保存しない").clicked() {
                    answer = Answer::Ok;
                    save = false;
                }
                if ui.button("キャンセル").clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
                    answer = Answer::Cancel;
                }
            });
        }),
    }
    match answer {
        Answer::Open if open => None,
        Answer::Ok => state.take().map(|w| match w {
            SongWindow::AddTracks { new, .. } => SongRequest::AddTracks(new),
            SongWindow::Setup(setup) => SongRequest::Setup(setup),
            SongWindow::Import(import) => SongRequest::Import(import),
            SongWindow::Close(next) => SongRequest::Close { save, next },
            SongWindow::Lyrics { text, beat, .. } => SongRequest::Lyrics { text, beat },
        }),
        _ => {
            *state = None;
            None
        }
    }
}

fn add_tracks_fields(ui: &mut Ui, new: &mut NewTracks, fresh: bool, buses: &[(TrackId, String)]) {
    egui::Grid::new("add_tracks").num_columns(2).show(ui, |ui| {
        ui.label("名前");
        let name = ui.add(TextEdit::singleline(&mut new.name).desired_width(220.0));
        if fresh {
            name.request_focus();
        }
        ui.end_row();
        ui.label("数");
        ui.add(egui::DragValue::new(&mut new.count).range(1..=64));
        ui.end_row();
        ui.label("種類");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut new.kind, TrackKind::Audio, "Audio");
            ui.selectable_value(&mut new.kind, TrackKind::Instrument, "Instrument");
            ui.selectable_value(&mut new.kind, TrackKind::FxBus, "FX");
        });
        ui.end_row();
        ui.label("色");
        ui.horizontal_top(|ui| {
            if ui.selectable_label(new.color.is_none(), "自動").clicked() {
                new.color = None;
            }
            let mut color = new.color.unwrap_or_default();
            // The swatches wrap onto two rows: a block of their own gives the row its height
            if ui.vertical(|ui| track_color_swatches(ui, &mut color)).inner {
                new.color = Some(color);
            }
        });
        ui.end_row();
        if new.kind == TrackKind::Audio {
            ui.label("入力");
            egui::ComboBox::from_id_salt("add_tracks_in")
                .selected_text(new.input.label())
                .show_ui(ui, |ui| {
                    for route in [
                        AudioInputRoute::None,
                        AudioInputRoute::Mono(0),
                        AudioInputRoute::Mono(1),
                        AudioInputRoute::StereoPair(0),
                    ] {
                        ui.selectable_value(&mut new.input, route, route.label());
                    }
                });
            ui.end_row();
        }
        ui.label("出力");
        let current = match new.output {
            TrackOutputRoute::Master => "Main",
            TrackOutputRoute::Bus(bus) => buses
                .iter()
                .find(|(id, _)| *id == bus)
                .map_or("Main", |(_, name)| name.as_str()),
            TrackOutputRoute::None => "None",
        };
        egui::ComboBox::from_id_salt("add_tracks_out")
            .selected_text(current)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut new.output, TrackOutputRoute::Master, "Main");
                for (id, name) in buses {
                    ui.selectable_value(&mut new.output, TrackOutputRoute::Bus(*id), name);
                }
                ui.selectable_value(&mut new.output, TrackOutputRoute::None, "None");
            });
        ui.end_row();
    });
}

fn import_fields(ui: &mut Ui, import: &mut SongImport) {
    ui.set_width(300.0);
    egui::ScrollArea::vertical()
        .max_height(220.0)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            for (id, picked) in &mut import.tracks {
                if let Some(t) = import.song.find_track(*id) {
                    ui.checkbox(picked, &t.name);
                }
            }
        });
    let o = &mut import.options;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut o.events, "イベント");
        ui.checkbox(&mut o.layers, "レイヤー");
        ui.checkbox(&mut o.automation, "オートメーション");
    });
    ui.horizontal_wrapped(|ui| {
        ui.checkbox(&mut o.volume_pan, "音量・パン");
        ui.checkbox(&mut o.instruments, "楽器");
        ui.checkbox(&mut o.inserts, "インサート");
        ui.checkbox(&mut o.sends, "センド");
    });
    ui.separator();
    ui.horizontal(|ui| {
        ui.checkbox(&mut o.tempo, "テンポ");
        ui.checkbox(&mut o.markers, "マーカー");
    });
}
