use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::model::prefs::Prefs;
use crate::model::session::{Session, TrackId};
use crate::theme::{s1_tab_button, S1Colors};
use crate::ui::{BrowserSort, BrowserState, BrowserTab, UiAction};
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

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
            (BrowserTab::Favorites, "Favorites", 52.0),
            (BrowserTab::Pool, "Pool", 24.0),
        ] {
            if s1_tab_button(ui, label, state.tab == tab, Vec2::new(w, 22.0)).clicked() {
                state.show(tab);
            }
        }
    });

    // Sort mode (plugins only)
    if state.tab != BrowserTab::Pool {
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
        BrowserTab::Pool => return draw_pool(ui, &mut cx, &needle, actions),
        BrowserTab::Instruments | BrowserTab::Effects | BrowserTab::Favorites => {}
    }
    let BrowserCtx {
        plugins,
        prefs,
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

    let favorites: HashSet<&str> = prefs.favorite_plugins.iter().map(String::as_str).collect();
    let mut list: Vec<&PluginDescriptor> = plugins
        .iter()
        .filter(|p| match state.tab {
            BrowserTab::Favorites => favorites.contains(p.cid_hex.as_str()),
            tab => (p.category == PluginCategory::Instrument) == (tab == BrowserTab::Instruments),
        })
        .filter(|p| {
            needle.is_empty()
                || p.name.to_lowercase().contains(&needle)
                || p.vendor.to_lowercase().contains(&needle)
        })
        .collect();
    list.sort_by_cached_key(|p| p.name.to_lowercase());

    let mut toggled: Option<String> = None;
    let mut row = |ui: &mut Ui, plugin: &PluginDescriptor, show_vendor: bool| {
        let favorite = favorites.contains(plugin.cid_hex.as_str());
        if plugin_row(
            ui,
            plugin,
            show_vendor,
            favorite,
            selected_track_id,
            dragging_plugin,
            actions,
        ) {
            toggled = Some(plugin.cid_hex.clone());
        }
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
    if let Some(id) = toggled {
        toggle_favorite(&mut prefs.favorite_plugins, id);
    }
}

/// Adds a plugin to the favorites, or takes it out.
fn toggle_favorite(favorites: &mut Vec<String>, id: String) {
    if let Some(i) = favorites.iter().position(|f| *f == id) {
        favorites.remove(i);
    } else {
        favorites.push(id);
    }
}

/// A five-pointed star; filled, or as an outline.
fn paint_star(p: &egui::Painter, center: Pos2, radius: f32, filled: bool, color: egui::Color32) {
    let point = |i: usize| {
        let r = if i % 2 == 0 { radius } else { radius * 0.45 };
        let a = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
        center + Vec2::new(a.cos(), a.sin()) * r
    };
    let points: Vec<Pos2> = (0..10).map(point).collect();
    if !filled {
        p.add(Shape::closed_line(points, Stroke::new(1.0_f32, color)));
        return;
    }
    // The inner pentagon and the five tips are each convex.
    let inner: Vec<Pos2> = (0..5).map(|i| points[i * 2 + 1]).collect();
    p.add(Shape::convex_polygon(inner, color, Stroke::NONE));
    for i in 0..5 {
        let tip = vec![points[(i * 2 + 9) % 10], points[i * 2], points[i * 2 + 1]];
        p.add(Shape::convex_polygon(tip, color, Stroke::NONE));
    }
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

/// One plugin; returns true when its favorite star was toggled.
fn plugin_row(
    ui: &mut Ui,
    plugin: &PluginDescriptor,
    show_vendor: bool,
    favorite: bool,
    selected_track_id: TrackId,
    dragging_plugin: &mut Option<PluginDescriptor>,
    actions: &mut Vec<UiAction>,
) -> bool {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_H),
        Sense::click_and_drag(),
    );
    let star_rect = Rect::from_center_size(
        Pos2::new(rect.right() - 9.0, rect.center().y),
        Vec2::splat(ROW_H - 4.0),
    );
    let star = ui.interact(star_rect, resp.id.with("favorite"), Sense::click());
    let row_hovered = ui.rect_contains_pointer(rect);

    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if row_hovered || resp.dragged() {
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

        if favorite || row_hovered {
            let color = if favorite {
                S1Colors::SOLO_YELLOW
            } else if star.hovered() {
                S1Colors::TEXT_PRIMARY
            } else {
                S1Colors::TEXT_MUTED
            };
            paint_star(&p, star_rect.center(), 5.0, favorite, color);
        }

        let text_right = star_rect.left() - 2.0;
        let name_right = if show_vendor && !plugin.vendor.is_empty() {
            let vendor = p.text(
                Pos2::new(text_right, rect.center().y),
                Align2::RIGHT_CENTER,
                &plugin.vendor,
                FontId::proportional(9.5),
                S1Colors::TEXT_MUTED,
            );
            vendor.left().max(rect.left() + rect.width() * 0.55) - 6.0
        } else {
            text_right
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
    let mut toggle = star.clicked();
    resp.context_menu(|ui| {
        let label = if favorite { "お気に入りから外す" } else { "お気に入りに追加" };
        if ui.button(label).clicked() {
            toggle = true;
            ui.close_menu();
        }
    });
    toggle
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

/// A name row with a small mark on the left and a note on the right.
fn name_row(ui: &mut Ui, name: &str, note: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), ROW_H),
        Sense::click_and_drag(),
    );
    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        if resp.hovered() || resp.dragged() {
            p.rect_filled(rect, CornerRadius::same(2), S1Colors::BG_SLOT_HOVER);
        }
        p.rect_filled(
            Rect::from_center_size(Pos2::new(rect.left() + 9.0, rect.center().y), Vec2::splat(7.0)),
            CornerRadius::same(4),
            S1Colors::ACCENT_BLUE,
        );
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
    let resp = name_row(ui, &file_name(path), note);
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
    fn favorites_toggle_in_and_out() {
        let mut favorites = vec!["A".to_string()];
        toggle_favorite(&mut favorites, "B".to_string());
        assert_eq!(favorites, ["A", "B"]);
        toggle_favorite(&mut favorites, "A".to_string());
        assert_eq!(favorites, ["B"]);
    }
}
