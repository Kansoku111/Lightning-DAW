use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::model::session::TrackId;
use crate::theme::{s1_tab_button, S1Colors};
use crate::ui::{BrowserTab, UiAction};
use egui::{Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, Vec2};

pub fn draw_browser(
    ui: &mut Ui,
    plugins: &[PluginDescriptor],
    tab: &mut BrowserTab,
    search_query: &mut String,
    selected_track_id: TrackId,
    dragging_plugin: &mut Option<PluginDescriptor>,
    actions: &mut Vec<UiAction>,
) {
    ui.vertical(|ui| {
        // Studio One style Browser Header Tabs (underline active indicator)
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            let tab_w = ((ui.available_width() - 6.0) / 4.0).max(42.0);
            for (t, label) in [
                (BrowserTab::All, "All"),
                (BrowserTab::Syncroom, "SYNC"),
                (BrowserTab::Instruments, "Inst"),
                (BrowserTab::Effects, "FX"),
            ] {
                if s1_tab_button(ui, label, *tab == t, Vec2::new(tab_w, 24.0)).clicked() {
                    *tab = t;
                }
            }
        });

        ui.add_space(5.0);

        // Search box with count
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(search_query)
                    .hint_text("🔍 VST3 プラグインを検索...")
                    .desired_width(ui.available_width() - 24.0),
            );
            if !search_query.is_empty() && ui.small_button("×").clicked() {
                search_query.clear();
            }
        });

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("ドラッグ＆ドロップ / ダブルクリックで挿入")
                    .size(9.5)
                    .color(S1Colors::TEXT_MUTED),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{} 件", plugins.len()))
                        .size(9.5)
                        .color(S1Colors::TEXT_MUTED),
                );
            });
        });
        ui.separator();

        let q = search_query.trim().to_ascii_lowercase();

        egui::ScrollArea::vertical()
            .id_salt("browser_plugin_list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut shown = 0usize;
                for plugin in plugins {
                    let tab_ok = match *tab {
                        BrowserTab::All => true,
                        BrowserTab::Syncroom => plugin.is_syncroom(),
                        BrowserTab::Instruments => plugin.category == PluginCategory::Instrument,
                        BrowserTab::Effects => plugin.category == PluginCategory::Effect,
                    };
                    if !tab_ok {
                        continue;
                    }
                    if !q.is_empty()
                        && !plugin.name.to_ascii_lowercase().contains(&q)
                        && !plugin.vendor.to_ascii_lowercase().contains(&q)
                    {
                        continue;
                    }
                    shown += 1;

                    let row_h = 36.0;
                    let (rect, resp) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), row_h),
                        Sense::click_and_drag(),
                    );

                    if ui.is_rect_visible(rect) {
                        let painter = ui.painter().with_clip_rect(rect);
                        let bg = if resp.hovered() {
                            S1Colors::BG_SLOT_ACTIVE
                        } else {
                            S1Colors::BG_SLOT
                        };
                        let (accent, badge) = match plugin.category {
                            PluginCategory::Syncroom => (S1Colors::SYNCROOM_GREEN, "SR"),
                            PluginCategory::Instrument => {
                                (Color32::from_rgb(156, 108, 224), "VI")
                            }
                            PluginCategory::Effect => (S1Colors::ACCENT_BLUE, "FX"),
                            PluginCategory::Unknown => (S1Colors::TEXT_MUTED, "??"),
                        };
                        painter.rect(
                            rect,
                            CornerRadius::same(3),
                            bg,
                            Stroke::new(
                                1.0_f32,
                                if resp.hovered() {
                                    S1Colors::ACCENT_BLUE
                                } else {
                                    S1Colors::BORDER_DARK
                                },
                            ),
                            StrokeKind::Inside,
                        );

                        // Studio One style square category icon badge
                        let icon_rect = Rect::from_min_size(
                            Pos2::new(rect.left() + 5.0, rect.top() + 7.0),
                            Vec2::new(22.0, 22.0),
                        );
                        painter.rect_filled(icon_rect, CornerRadius::same(3), accent);
                        painter.text(
                            icon_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            badge,
                            FontId::proportional(9.5),
                            Color32::WHITE,
                        );

                        painter.text(
                            Pos2::new(rect.left() + 33.0, rect.top() + 12.0),
                            egui::Align2::LEFT_CENTER,
                            &plugin.name,
                            FontId::proportional(11.0),
                            S1Colors::TEXT_PRIMARY,
                        );
                        let sub = if plugin.vendor.is_empty() {
                            plugin.category.label().to_string()
                        } else {
                            format!("{} · {}", plugin.category.label(), plugin.vendor)
                        };
                        painter.text(
                            Pos2::new(rect.left() + 33.0, rect.top() + 25.5),
                            egui::Align2::LEFT_CENTER,
                            sub,
                            FontId::proportional(9.0),
                            S1Colors::TEXT_MUTED,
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
                    ui.add_space(2.0);
                }

                if shown == 0 {
                    ui.add_space(12.0);
                    ui.label(
                        RichText::new("該当する VST3 プラグインがありません。\n右上の「VST3 スキャン」を実行してください。")
                            .size(11.0)
                            .color(S1Colors::TEXT_MUTED),
                    );
                }
            });
    });
}
