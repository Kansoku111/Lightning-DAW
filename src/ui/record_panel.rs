//! Record panel (Shift+Alt+R): input levels, how recording behaves, and how
//! much longer the disk lasts.

use crate::model::takes::RecordSettings;
use crate::theme::S1Colors;
use egui::{Align2, CornerRadius, Rect, Sense, Vec2};
use std::path::Path;

/// A record-armed track.
pub struct ArmedTrack {
    pub name: String,
    /// Peak of its input; None for instrument tracks
    pub level: Option<f32>,
}

pub fn draw_record_panel(
    ctx: &egui::Context,
    open: &mut bool,
    settings: &mut RecordSettings,
    armed: &[ArmedTrack],
    remaining_sec: Option<u64>,
) {
    egui::Window::new("録音")
        .open(open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, [0.0, 80.0])
        .show(ctx, |ui| {
            egui::Grid::new("rec_inputs").num_columns(2).show(ui, |ui| {
                for track in armed {
                    ui.label(&track.name);
                    match track.level {
                        Some(level) => meter(ui, level),
                        None => {
                            ui.label("MIDI");
                        }
                    }
                    ui.end_row();
                }
            });
            if !armed.is_empty() {
                ui.separator();
            }
            egui::Grid::new("rec_settings").num_columns(2).show(ui, |ui| {
                ui.checkbox(&mut settings.precount, "プリカウント");
                bars(ui, &mut settings.precount_bars);
                ui.end_row();
                ui.checkbox(&mut settings.preroll, "プリロール");
                bars(ui, &mut settings.preroll_bars);
                ui.end_row();
                ui.checkbox(&mut settings.autopunch, "オートパンチ");
                ui.end_row();
                ui.checkbox(&mut settings.takes_to_layers, "テイクをレイヤーに残す");
                ui.end_row();
            });
            if let Some(sec) = remaining_sec {
                ui.separator();
                ui.label(format!(
                    "残り {}:{:02}:{:02}",
                    sec / 3600,
                    sec / 60 % 60,
                    sec % 60
                ));
            }
        });
}

fn bars(ui: &mut egui::Ui, value: &mut u8) {
    ui.add(egui::DragValue::new(value).range(1..=8).suffix(" 小節"));
}

/// Input level, -60 to 0 dB.
fn meter(ui: &mut egui::Ui, level: f32) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(150.0, 8.0), Sense::hover());
    let db = 20.0 * level.max(1e-6).log10();
    let part = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
    ui.painter()
        .rect_filled(r, CornerRadius::same(1), S1Colors::BG_LCD);
    ui.painter().rect_filled(
        Rect::from_min_size(r.min, Vec2::new(r.width() * part, r.height())),
        CornerRadius::same(1),
        if level >= 0.99 {
            S1Colors::MUTE_RED
        } else {
            S1Colors::PLAY_GREEN
        },
    );
}

/// Free bytes on the disk that holds `dir` (which need not exist yet).
#[cfg(windows)]
pub fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let existing = dir.ancestors().find(|p| p.is_dir())?;
    let wide: Vec<u16> = existing.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: the path is null-terminated and the out pointer is a live u64.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

#[cfg(not(windows))]
pub fn free_space(_dir: &Path) -> Option<u64> {
    None
}
