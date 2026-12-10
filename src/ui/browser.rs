use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::audio::media::is_audio_file;
use crate::model::prefs::Prefs;
use crate::model::session::{Session, TrackId};
use crate::theme::{s1_tab_button, S1Colors};
use crate::ui::{BrowserSort, BrowserState, BrowserTab, UiAction};
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Loops listed per folder at most, and how deep subfolders are searched
const MAX_LOOPS: usize = 3000;
const LOOP_DEPTH: usize = 6;

const ROW_H: f32 = 20.0;

pub struct BrowserCtx<'a> {
    pub plugins: &'a [PluginDescriptor],
    pub session: &'a Session,
    pub prefs: &'a mut Prefs,
    pub selected_track_id: TrackId,
    pub dragging_plugin: &'a mut Option<PluginDescriptor>,
    /// An audio file being dragged out of the list
    pub dragging_file: &'a mut Option<PathBuf>,
    pub scanning: bool,
    /// Where double-clicked files go
    pub cursor: f64,
}

pub fn draw_browser(
    ui: &mut Ui,
    mut cx: BrowserCtx<'_>,
    state: &mut BrowserState,
    actions: &mut Vec<UiAction>,
) {
    ui.spacing_mut().item_spacing.y = 5.0;

    // Tabs
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        for (tab, label, w) in [
            (BrowserTab::Instruments, "Instruments", 64.0),
            (BrowserTab::Effects, "Effects", 40.0),
            (BrowserTab::Loops, "Loops", 32.0),
            (BrowserTab::Files, "Files", 28.0),
            (BrowserTab::Pool, "Pool", 24.0),
        ] {
            if s1_tab_button(ui, label, state.tab == tab, Vec2::new(w, 22.0)).clicked() {
                state.show(tab);
            }
        }
    });

    // Sort mode (plugins only)
    if matches!(state.tab, BrowserTab::Instruments | BrowserTab::Effects) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            for (sort, label) in [
                (BrowserSort::Flat, "Flat"),
                (BrowserSort::Vendor, "Vendor"),
                (BrowserSort::Type, "Type"),
            ] {
                let text = RichText::new(label).size(10.5).color(if state.sort == sort {
                    S1Colors::ACCENT_BLUE
                } else {
                    S1Colors::TEXT_MUTED
                });
                if ui
                    .add(egui::Label::new(text).sense(Sense::click()))
                    .clicked()
                {
                    state.sort = sort;
                }
            }
        });
    }

    let search = ui.add(
        egui::TextEdit::singleline(&mut state.search)
            .id_salt("browser_search")
            .hint_text("🔍")
            .desired_width(f32::INFINITY),
    );
    if std::mem::take(&mut state.focus_search) {
        search.request_focus();
    }
    let needle = state.search.trim().to_lowercase();
    match state.tab {
        BrowserTab::Loops => return draw_loops(ui, &mut cx, state, &needle, actions),
        BrowserTab::Files => return draw_files(ui, &mut cx, state, &needle, actions),
        BrowserTab::Pool => return draw_pool(ui, &mut cx, &needle, actions),
        BrowserTab::Instruments | BrowserTab::Effects => {}
    }
    let BrowserCtx {
        plugins,
        selected_track_id,
        dragging_plugin,
        scanning,
        ..
    } = cx;

    if plugins.is_empty() {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            if ui
                .add_enabled(
                    !scanning,
                    egui::Button::new(if scanning {
                        "スキャン中…"
                    } else {
                        "プラグインをスキャン"
                    }),
                )
                .clicked()
            {
                actions.push(UiAction::RescanPlugins);
            }
        });
        return;
    }

    let mut list: Vec<&PluginDescriptor> = plugins
        .iter()
        .filter(|p| {
            (p.category == PluginCategory::Instrument) == (state.tab == BrowserTab::Instruments)
        })
        .filter(|p| {
            needle.is_empty()
                || p.name.to_lowercase().contains(&needle)
                || p.vendor.to_lowercase().contains(&needle)
        })
        .collect();
    list.sort_by_cached_key(|p| p.name.to_lowercase());

    let mut row = |ui: &mut Ui, plugin: &PluginDescriptor, show_vendor: bool| {
        plugin_row(
            ui,
            plugin,
            show_vendor,
            selected_track_id,
            dragging_plugin,
            actions,
        );
    };

    egui::ScrollArea::vertical()
        .id_salt("browser_plugin_list")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;

            if state.sort == BrowserSort::Flat || !needle.is_empty() {
                for plugin in &list {
                    row(ui, plugin, true);
                }
                return;
            }

            // Keyed by lowercase name first so "f0lock" sorts next to "FrameNote".
            let mut groups: BTreeMap<(String, String), Vec<&PluginDescriptor>> = BTreeMap::new();
            for plugin in &list {
                let key = match state.sort {
                    BrowserSort::Vendor => {
                        if plugin.vendor.trim().is_empty() {
                            "Other".to_string()
                        } else {
                            plugin.vendor.trim().to_string()
                        }
                    }
                    _ => type_key(plugin),
                };
                groups
                    .entry((key.to_lowercase(), key))
                    .or_default()
                    .push(plugin);
            }
            for ((_, name), members) in &groups {
                egui::CollapsingHeader::new(
                    RichText::new(name)
                        .size(11.0)
                        .color(S1Colors::TEXT_PRIMARY),
                )
                .id_salt(("browser_group", state.tab, state.sort, name))
                .show(ui, |ui| {
                    for plugin in members {
                        row(ui, plugin, false);
                    }
                });
            }
        });
}

/// Folder name for "Type" sorting, taken from the sub-categories ("Fx|Reverb" -> "Reverb").
fn type_key(plugin: &PluginDescriptor) -> String {
    plugin
        .subcategories
        .split('|')
        .map(str::trim)
        .find(|s| !s.is_empty() && !matches!(*s, "Fx" | "Instrument" | "Stereo" | "Mono"))
        .unwrap_or("Other")
        .to_string()
}

fn plugin_row(
    ui: &mut Ui,
    plugin: &PluginDescriptor,
    show_vendor: bool,
    selected_track_id: TrackId,
    dragging_plugin: &mut Option<PluginDescriptor>,
    actions: &mut Vec<UiAction>,
) {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_H),
        Sense::click_and_drag(),
    );

    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if resp.hovered() || resp.dragged() {
            p.rect_filled(rect, CornerRadius::same(2), S1Colors::BG_SLOT_HOVER);
        }
        let accent = if plugin.category == PluginCategory::Instrument {
            S1Colors::INSTRUMENT_VIOLET
        } else {
            S1Colors::ACCENT_BLUE
        };
        p.rect_filled(
            Rect::from_center_size(Pos2::new(rect.left() + 9.0, rect.center().y), Vec2::splat(9.0)),
            CornerRadius::same(2),
            accent,
        );

        let name_right = if show_vendor && !plugin.vendor.is_empty() {
            let vendor = p.text(
                Pos2::new(rect.right() - 4.0, rect.center().y),
                Align2::RIGHT_CENTER,
                &plugin.vendor,
                FontId::proportional(9.5),
                S1Colors::TEXT_MUTED,
            );
            vendor.left().max(rect.left() + rect.width() * 0.55) - 6.0
        } else {
            rect.right()
        };
        let name_clip = Rect::from_min_max(rect.min, Pos2::new(name_right, rect.bottom()));
        // Repaint the row background under the name so a long name never runs into the vendor.
        let np = ui
            .painter()
            .with_clip_rect(name_clip.intersect(ui.clip_rect()));
        np.text(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            &plugin.name,
            FontId::proportional(11.0),
            S1Colors::TEXT_PRIMARY,
        );
    }

    if resp.drag_started() {
        *dragging_plugin = Some(plugin.clone());
    }
    if resp.double_clicked() {
        actions.push(UiAction::InsertPlugin {
            track_id: selected_track_id,
            plugin: plugin.clone(),
        });
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// Subfolders and audio files of a folder, folders first.
fn list_folder(folder: &Path) -> Vec<(PathBuf, bool)> {
    let mut out: Vec<(PathBuf, bool)> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| {
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir());
            (e.path(), is_dir)
        })
        .filter(|(p, is_dir)| !file_name(p).starts_with('.') && (*is_dir || is_audio_file(p)))
        .collect();
    out.sort_by_cached_key(|(p, is_dir)| (!is_dir, file_name(p).to_lowercase()));
    out
}

/// Every audio file under `folder`.
fn collect_loops(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for (path, is_dir) in list_folder(folder) {
        if out.len() >= MAX_LOOPS {
            return;
        }
        if !is_dir {
            out.push(path);
        } else if depth > 0 {
            collect_loops(&path, depth - 1, out);
        }
    }
}

fn drives() -> Vec<(PathBuf, bool)> {
    (b'A'..=b'Z')
        .map(|c| PathBuf::from(format!("{}:\\", c as char)))
        .filter(|p| p.exists())
        .map(|p| (p, true))
        .collect()
}

/// A name row with a small mark on the left and a note on the right.
fn name_row(ui: &mut Ui, name: &str, is_dir: bool, note: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_H),
        Sense::click_and_drag(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if resp.hovered() || resp.dragged() {
            p.rect_filled(rect, CornerRadius::same(2), S1Colors::BG_SLOT_HOVER);
        }
        let mark = Pos2::new(rect.left() + 9.0, rect.center().y);
        if is_dir {
            p.add(Shape::convex_polygon(
                vec![
                    mark + Vec2::new(-2.5, -4.0),
                    mark + Vec2::new(3.5, 0.0),
                    mark + Vec2::new(-2.5, 4.0),
                ],
                S1Colors::TEXT_SECONDARY,
                Stroke::NONE,
            ));
        } else {
            p.rect_filled(
                Rect::from_center_size(mark, Vec2::splat(7.0)),
                CornerRadius::same(4),
                S1Colors::ACCENT_BLUE,
            );
        }
        let mut right = rect.right();
        if !note.is_empty() {
            let drawn = p.text(
                Pos2::new(rect.right() - 4.0, rect.center().y),
                Align2::RIGHT_CENTER,
                note,
                FontId::proportional(9.5),
                S1Colors::TEXT_MUTED,
            );
            right = drawn.left() - 6.0;
        }
        p.with_clip_rect(Rect::from_min_max(rect.min, Pos2::new(right, rect.bottom())))
            .text(
                Pos2::new(rect.left() + 20.0, rect.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(11.0),
                S1Colors::TEXT_PRIMARY,
            );
    }
    resp
}

/// An audio file: drag it into the song, or double-click to put it at the cursor.
fn audio_row(
    ui: &mut Ui,
    cx: &mut BrowserCtx<'_>,
    path: &Path,
    note: &str,
    actions: &mut Vec<UiAction>,
) -> egui::Response {
    let resp = name_row(ui, &file_name(path), false, note);
    if resp.drag_started() {
        *cx.dragging_file = Some(path.to_path_buf());
    }
    if resp.double_clicked() {
        actions.push(UiAction::ImportAudioFiles {
            paths: vec![path.to_path_buf()],
            track_id: Some(cx.selected_track_id),
            beat: cx.cursor,
        });
    }
    resp
}

fn list_area(ui: &mut Ui, salt: &str, add: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui);
        });
}

fn draw_files(
    ui: &mut Ui,
    cx: &mut BrowserCtx<'_>,
    state: &mut BrowserState,
    needle: &str,
    actions: &mut Vec<UiAction>,
) {
    let folder = cx.prefs.files_folder.clone().filter(|f| f.is_dir());
    if state.listing.as_ref().is_none_or(|l| l.0 != folder) {
        let entries = folder.as_deref().map_or_else(drives, list_folder);
        state.listing = Some((folder.clone(), entries));
    }
    let mut go: Option<Option<PathBuf>> = None;
    if let Some(folder) = &folder {
        ui.horizontal(|ui| {
            if ui.button("▲").clicked() {
                go = Some(folder.parent().map(Path::to_path_buf));
            }
            ui.add(egui::Label::new(file_name(folder)).truncate())
                .on_hover_text(folder.to_string_lossy());
        });
    }
    let entries = state.listing.as_ref().map(|l| l.1.as_slice()).unwrap_or(&[]);
    list_area(ui, "browser_files", |ui| {
        for (path, is_dir) in entries {
            if !needle.is_empty() && !file_name(path).to_lowercase().contains(needle) {
                continue;
            }
            if !is_dir {
                audio_row(ui, cx, path, "", actions);
            } else if name_row(ui, &file_name(path), true, "").clicked() {
                go = Some(Some(path.clone()));
            }
        }
    });
    if let Some(to) = go {
        cx.prefs.files_folder = to;
    }
}

fn draw_loops(
    ui: &mut Ui,
    cx: &mut BrowserCtx<'_>,
    state: &mut BrowserState,
    needle: &str,
    actions: &mut Vec<UiAction>,
) {
    if ui.button("フォルダを追加").clicked() {
        if let Some(folder) = rfd::FileDialog::new().pick_folder() {
            if !cx.prefs.loop_folders.contains(&folder) {
                cx.prefs.loop_folders.push(folder);
            }
        }
    }
    let folders = &cx.prefs.loop_folders;
    let stale = state
        .loops
        .as_ref()
        .is_none_or(|l| !l.iter().map(|f| &f.0).eq(folders.iter()));
    if stale {
        let scanned = folders.iter().map(|folder| {
            let mut files = Vec::new();
            collect_loops(folder, LOOP_DEPTH, &mut files);
            (folder.clone(), files)
        });
        state.loops = Some(scanned.collect());
    }
    let mut remove = None;
    let loops = state.loops.as_deref().unwrap_or(&[]);
    list_area(ui, "browser_loops", |ui| {
        for (folder, files) in loops {
            let header = egui::CollapsingHeader::new(
                RichText::new(file_name(folder))
                    .size(11.0)
                    .color(S1Colors::TEXT_PRIMARY),
            )
            .id_salt(("browser_loop_folder", folder))
            .default_open(true)
            .show(ui, |ui| {
                for path in files {
                    if needle.is_empty() || file_name(path).to_lowercase().contains(needle) {
                        audio_row(ui, cx, path, "", actions);
                    }
                }
            });
            header.header_response.context_menu(|ui| {
                if ui.button("一覧から外す").clicked() {
                    remove = Some(folder.clone());
                    ui.close_menu();
                }
            });
        }
    });
    if let Some(folder) = remove {
        cx.prefs.loop_folders.retain(|f| *f != folder);
    }
}

fn draw_pool(ui: &mut Ui, cx: &mut BrowserCtx<'_>, needle: &str, actions: &mut Vec<UiAction>) {
    let pool = cx.session.pool();
    list_area(ui, "browser_pool", |ui| {
        for (path, uses) in &pool {
            if !needle.is_empty() && !file_name(path).to_lowercase().contains(needle) {
                continue;
            }
            let note = format!("×{}", uses);
            if audio_row(ui, cx, path, &note, actions)
                .on_hover_text(path.to_string_lossy())
                .clicked()
            {
                actions.push(UiAction::SelectFileEvents(path.clone()));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_show_subfolders_and_audio_only() {
        let root = std::env::temp_dir().join(format!("ldaw_browser_{}", std::process::id()));
        let sub = root.join("drums");
        std::fs::create_dir_all(&sub).unwrap();
        for file in ["b.wav", "A.MP3", "notes.txt", ".hidden.wav"] {
            std::fs::write(root.join(file), b"").unwrap();
        }
        std::fs::write(sub.join("kick.wav"), b"").unwrap();

        let names: Vec<String> = list_folder(&root).iter().map(|e| file_name(&e.0)).collect();
        assert_eq!(names, ["drums", "A.MP3", "b.wav"]);
        let mut loops = Vec::new();
        collect_loops(&root, LOOP_DEPTH, &mut loops);
        let names: Vec<String> = loops.iter().map(|p| file_name(p)).collect();
        assert_eq!(names, ["kick.wav", "A.MP3", "b.wav"]);
        let _ = std::fs::remove_dir_all(root);
    }
}
