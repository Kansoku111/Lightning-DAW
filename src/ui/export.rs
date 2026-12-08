//! Export Mixdown / Export Stems (Ctrl+E / Ctrl+Shift+E), and the progress of a
//! render.

use crate::audio::media::WavFormat;
use crate::model::session::TrackId;
use egui::{Align2, Context};
use std::path::PathBuf;

/// What to write, as chosen in the window. The app keeps it for the next time.
#[derive(Clone)]
pub struct ExportSettings {
    pub folder: PathBuf,
    pub name: String,
    /// Between the loop locators; otherwise between song start and end
    pub loop_range: bool,
    pub format: WavFormat,
}

/// A track that can be exported as a stem.
pub struct StemChoice {
    pub track: TrackId,
    pub name: String,
    pub on: bool,
}

pub struct ExportDialog {
    pub settings: ExportSettings,
    /// None: the mixdown; otherwise one file for each checked track
    pub stems: Option<Vec<StemChoice>>,
}

/// Draws the window. Returns true when "書き出し" was pressed. `ready` says
/// which of the two ranges (song, loop) have something in them.
pub fn draw_export(ctx: &Context, dialog: &mut Option<ExportDialog>, ready: [bool; 2]) -> bool {
    let Some(d) = dialog.as_mut() else {
        return false;
    };
    let title = if d.stems.is_some() {
        "ステムを書き出し"
    } else {
        "ミックスダウンを書き出し"
    };
    let mut open = true;
    let mut go = false;
    egui::Window::new(title)
        .id(egui::Id::new("export"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, -40.0])
        .show(ctx, |ui| {
            let s = &mut d.settings;
            ui.horizontal(|ui| {
                let folder = s.folder.display().to_string();
                if ui.button("…").clicked() {
                    if let Some(picked) = rfd::FileDialog::new()
                        .set_directory(&s.folder)
                        .pick_folder()
                    {
                        s.folder = picked;
                    }
                }
                ui.add(egui::Label::new(&folder).truncate())
                    .on_hover_text(folder.as_str());
            });
            ui.add(egui::TextEdit::singleline(&mut s.name).desired_width(280.0));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.selectable_value(&mut s.loop_range, false, "曲の開始〜終了");
                ui.selectable_value(&mut s.loop_range, true, "ループ範囲");
            });
            ui.horizontal(|ui| {
                ui.selectable_value(&mut s.format, WavFormat::Int16, "16 bit");
                ui.selectable_value(&mut s.format, WavFormat::Int24, "24 bit");
                ui.selectable_value(&mut s.format, WavFormat::Float32, "32 bit float");
            });
            if let Some(tracks) = &mut d.stems {
                ui.separator();
                egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
                    for t in tracks.iter_mut() {
                        ui.checkbox(&mut t.on, &t.name);
                    }
                });
            }
            ui.separator();
            let usable = ready[usize::from(d.settings.loop_range)]
                && !d.settings.name.trim().is_empty()
                && d.stems.as_ref().is_none_or(|t| t.iter().any(|t| t.on));
            go = ui
                .add_enabled(usable, egui::Button::new("書き出し"))
                .clicked();
        });
    if !open {
        *dialog = None;
    }
    go
}

/// The progress of a render, in front of everything. Returns true on "中止".
pub fn draw_progress(ctx: &Context, name: &str, done: f32) -> bool {
    let mut cancel = false;
    egui::Modal::new(egui::Id::new("render_progress")).show(ctx, |ui| {
        ui.label(name);
        ui.add(
            egui::ProgressBar::new(done)
                .desired_width(280.0)
                .show_percentage(),
        );
        cancel = ui.button("中止").clicked();
    });
    cancel
}
