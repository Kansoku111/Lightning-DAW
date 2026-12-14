//! File menu exports. Keep ranges and track selection common to the two audio
//! paths and MIDI; a DAWproject always describes the whole arrangement.
use crate::audio::media::WavFormat;
use crate::export::audio::{self, Format, Options};
use crate::model::session::{ClipId, TrackId};
use egui::{Align2, ComboBox, Context, Ui};
use std::collections::HashSet;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ExportKind {
    Mix,
    Stems,
    Midi,
    Project,
}

impl ExportKind {
    fn title(self) -> &'static str {
        match self {
            Self::Mix => "ミックスダウンを書き出し",
            Self::Stems => "ステムを書き出し",
            Self::Midi => "MIDI を書き出し",
            Self::Project => "DAWproject を書き出し",
        }
    }
}

#[derive(Clone, Default)]
pub struct ExportSettings {
    pub folder: PathBuf,
    pub name: String,
    pub loop_range: bool,
    pub audio: Options,
    pub tail: Option<bool>,
    pub single_track: bool,
}

pub struct TrackChoice {
    pub track: TrackId,
    pub name: String,
    pub on: bool,
}

pub struct ExportDialog {
    pub kind: ExportKind,
    pub settings: ExportSettings,
    pub tracks: Vec<TrackChoice>,
    pub selected: HashSet<ClipId>,
    pub selection_only: bool,
    pub source_rate: u32,
    pub encoder: bool,
    pub automatic_end: bool,
}

impl ExportDialog {
    pub fn tail(&self) -> bool {
        self.settings.tail.unwrap_or(!self.settings.loop_range && self.automatic_end)
    }
}

fn quality(f: Format) -> String {
    match f {
        Format::Wav(WavFormat::Int16) | Format::Flac16 => "16 bit".into(),
        Format::Wav(WavFormat::Int24) | Format::Flac24 => "24 bit".into(),
        Format::Wav(WavFormat::Float32) => "32 bit float".into(),
        Format::Mp3Vbr => "VBR V0".into(),
        Format::Mp3(k) | Format::Aac(k) | Format::Opus(k) => format!("{k} kbps"),
        Format::Vorbis(q) => format!("VBR Q{q}"),
    }
}

fn audio_options(ui: &mut Ui, d: &mut ExportDialog) -> bool {
    use Format::*;
    const CODECS: &[(&str, &[Format])] = &[
        ("WAV", &[Wav(WavFormat::Int24), Wav(WavFormat::Int16), Wav(WavFormat::Float32)]),
        ("MP3", &[Mp3(320), Mp3(256), Mp3(192), Mp3(128), Mp3Vbr]),
        ("FLAC", &[Flac24, Flac16]),
        ("AAC", &[Aac(256), Aac(320), Aac(192), Aac(128)]),
        ("OGG", &[Vorbis(6), Vorbis(4), Vorbis(8), Vorbis(10)]),
        ("Opus", &[Opus(160), Opus(96), Opus(128), Opus(192), Opus(256)]),
    ];
    let mut tail = d.tail();
    let opts = &mut d.settings.audio;
    ui.separator();
    egui::Grid::new("codecs").spacing([12., 6.]).show(ui, |ui| {
        for (i, &(label, choices)) in CODECS.iter().enumerate() {
            let prev = opts.formats.iter().copied().find(|f| choices.contains(f));
            let mut format = prev.unwrap_or(choices[0]);
            let mut on = prev.is_some();
            let rate = format.rate(opts.rate.unwrap_or(d.source_rate));
            let codec = match format {
                Vorbis(_) => "Ogg Vorbis",
                Aac(_) => "AAC (.m4a)",
                _ => label,
            };
            ui.checkbox(&mut on, label).on_hover_text(format!("{codec} · {rate} Hz"));
            ui.add_enabled_ui(on, |ui| {
                ComboBox::from_id_salt(label).width(104.).selected_text(quality(format)).show_ui(
                    ui,
                    |ui| {
                        for &f in choices {
                            ui.selectable_value(&mut format, f, quality(f));
                        }
                    },
                );
            });
            if prev != on.then_some(format) {
                opts.formats.retain(|f| !choices.contains(f));
                if on {
                    opts.formats.push(format);
                }
            }
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.separator();
    ui.horizontal(|ui| {
        let label =
            opts.rate.map_or_else(|| format!("自動 ({} Hz)", d.source_rate), |r| format!("{r} Hz"));
        ComboBox::from_id_salt("sample-rate").width(152.).selected_text(label).show_ui(ui, |ui| {
            ui.selectable_value(&mut opts.rate, None, "自動");
            for rate in [44100, 48000, 88200, 96000, 176400, 192000] {
                ui.selectable_value(&mut opts.rate, Some(rate), format!("{rate} Hz"));
            }
        });
        ui.selectable_value(&mut opts.mono, false, "ステレオ");
        ui.selectable_value(&mut opts.mono, true, "モノラル");
    });
    ui.horizontal(|ui| {
        if ui.checkbox(&mut tail, "残響を含める").on_hover_text("最大 3 秒").changed() {
            d.settings.tail = Some(tail);
        }
        ui.checkbox(&mut opts.normalize, "ピーク正規化 (−1 dB)");
    });
    let rate = opts.rate.unwrap_or(d.source_rate);
    let converted: Vec<_> = opts
        .formats
        .iter()
        .filter(|f| f.rate(rate) != rate)
        .map(|f| format!("{}: {} Hz", f.extension().to_uppercase(), f.rate(rate)))
        .collect();
    if !converted.is_empty() {
        ui.weak(converted.join("    "));
    }
    if !d.encoder && opts.needs_encoder(d.source_rate) {
        ui.colored_label(ui.visuals().warn_fg_color, audio::NO_ENCODER);
        return false;
    }
    !opts.formats.is_empty()
}

fn track_list(ui: &mut Ui, d: &mut ExportDialog) -> bool {
    ui.separator();
    ui.horizontal(|ui| {
        if !d.selected.is_empty() {
            ui.checkbox(&mut d.selection_only, "選択イベントのみ");
        }
        if !d.selection_only {
            for (label, on) in [("すべて", true), ("なし", false)] {
                if ui.small_button(label).clicked() {
                    for t in &mut d.tracks {
                        t.on = on;
                    }
                }
            }
        }
    });
    if d.selection_only {
        return true;
    }
    if d.tracks.is_empty() {
        ui.weak("対象のトラックがありません");
        return false;
    }
    let height = (ui.ctx().screen_rect().height() - 420.).clamp(52., 174.);
    egui::ScrollArea::vertical().max_height(height).show(ui, |ui| {
        for t in &mut d.tracks {
            ui.checkbox(&mut t.on, &t.name);
        }
    });
    d.tracks.iter().any(|t| t.on)
}

pub fn draw_export(ctx: &Context, dialog: &mut Option<ExportDialog>, ready: [bool; 2]) -> bool {
    let Some(d) = dialog.as_mut() else {
        return false;
    };
    let mut open = true;
    let mut go = false;
    egui::Window::new(d.kind.title())
        .id(egui::Id::new("export"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
        .show(ctx, |ui| {
            ui.set_width(382.);
            ui.spacing_mut().item_spacing.y = 6.;
            let s = &mut d.settings;
            ui.horizontal(|ui| {
                if ui.button("保存先…").clicked() {
                    if let Some(picked) =
                        rfd::FileDialog::new().set_directory(&s.folder).pick_folder()
                    {
                        s.folder = picked;
                    }
                }
                let folder = s.folder.display().to_string();
                ui.add(egui::Label::new(&folder).truncate()).on_hover_text(folder);
            });
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut s.name)
                        .hint_text("ファイル名")
                        .desired_width(266.),
                );
                match d.kind {
                    ExportKind::Midi => {
                        ui.weak(".mid");
                    }
                    ExportKind::Project => {
                        ui.weak(".dawproject");
                    }
                    _ if s.audio.formats.len() == 1 => {
                        ui.weak(format!(".{}", s.audio.formats[0].extension()));
                    }
                    _ if !s.audio.formats.is_empty() => {
                        ui.weak(format!("{} 形式", s.audio.formats.len()));
                    }
                    _ => (),
                }
            });
            let mut usable = !s.name.trim().is_empty();
            if d.kind != ExportKind::Project {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut s.loop_range, false, "曲の開始〜終了");
                    ui.selectable_value(&mut s.loop_range, true, "ループ範囲");
                });
                usable &= ready[usize::from(s.loop_range)];
            }
            match d.kind {
                ExportKind::Midi => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut s.single_track, false, "Type 1 · 複数トラック");
                        ui.selectable_value(&mut s.single_track, true, "Type 0 · 単一トラック");
                    });
                }
                ExportKind::Project => {
                    ui.weak("曲全体と音声素材を保存します。プラグインは含みません。");
                }
                _ => usable &= audio_options(ui, d),
            }
            if matches!(d.kind, ExportKind::Midi | ExportKind::Stems) {
                usable &= track_list(ui, d);
            }
            ui.separator();
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 25.),
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    let button = egui::Button::new("書き出し")
                        .min_size(egui::vec2(96., 25.))
                        .fill(ui.visuals().selection.bg_fill);
                    go = ui.add_enabled(usable, button).clicked();
                },
            );
        });
    if !open {
        *dialog = None;
    }
    go
}

/// The progress of a render, in front of everything. Returns true on "中止".
pub fn draw_progress(ctx: &Context, name: &str, done: Option<f32>) -> bool {
    let mut cancel = false;
    egui::Modal::new(egui::Id::new("render_progress")).show(ctx, |ui| {
        ui.label(name);
        if let Some(done) = done {
            ui.add(egui::ProgressBar::new(done).desired_width(280.0).show_percentage());
        } else {
            ui.horizontal(|ui| {
                ui.set_min_width(280.0);
                ui.spinner();
                ui.label("ファイルを保存中…");
            });
        }
        cancel = ui.button("中止").clicked();
    });
    cancel
}
