use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::model::session::TrackId;
use crate::theme::{s1_tab_button, S1Colors};
use crate::ui::{BrowserSort, BrowserState, BrowserTab, UiAction};
use egui::{Align2, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Ui, Vec2};
use std::collections::BTreeMap;

const ROW_H: f32 = 20.0;

pub fn draw_browser(
    ui: &mut Ui,
    plugins: &[PluginDescriptor],
    state: &mut BrowserState,
    selected_track_id: TrackId,
    dragging_plugin: &mut Option<PluginDescriptor>,
    scanning: bool,
    actions: &mut Vec<UiAction>,
) {
    ui.spacing_mut().item_spacing.y = 5.0;

    // Tabs
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        for (tab, label, w) in [
            (BrowserTab::Instruments, "Instruments", 70.0),
            (BrowserTab::Effects, "Effects", 44.0),
        ] {
            if s1_tab_button(ui, label, state.tab == tab, Vec2::new(w, 22.0)).clicked() {
                state.tab = tab;
            }
        }
    });

    // Sort mode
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

    ui.add(
        egui::TextEdit::singleline(&mut state.search)
            .hint_text("🔍")
            .desired_width(f32::INFINITY),
    );

    if plugins.is_empty() {
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            if ui
                .add_enabled(
                    !scanning,
                    egui::Button::new(if scanning {
                        "スキャン中…"
                    } else {
                        "VST3 スキャン"
                    }),
                )
                .clicked()
            {
                actions.push(UiAction::RescanPlugins);
            }
        });
        return;
    }

    let needle = state.search.trim().to_lowercase();
    let mut list: Vec<&PluginDescriptor> = plugins
        .iter()
        .filter(|p| match state.tab {
            BrowserTab::Instruments => p.category == PluginCategory::Instrument,
            BrowserTab::Effects => p.category != PluginCategory::Instrument,
        })
        .filter(|p| {
            needle.is_empty()
                || p.name.to_lowercase().contains(&needle)
                || p.vendor.to_lowercase().contains(&needle)
        })
        .collect();
    // SYNCROOM first, then alphabetical
    list.sort_by_cached_key(|p| (!p.is_syncroom(), p.name.to_lowercase()));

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

/// Folder name for "Type" sorting, taken from the VST3 sub-categories ("Fx|Reverb" -> "Reverb").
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
        let accent = if plugin.is_syncroom() {
            S1Colors::SYNCROOM_GREEN
        } else if plugin.category == PluginCategory::Instrument {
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
