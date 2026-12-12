use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::model::prefs::Prefs;
use crate::model::session::{Session, TrackId};
use crate::theme::{s1_tab_button, S1Colors};
use crate::ui::{BrowserSort, BrowserState, BrowserTab, UiAction};
use egui::{Align2, FontId, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2};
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
                    S1Colors::ACCENT()
                } else {
                    S1Colors::TEXT_MUTED()
                });
                if ui
                    .add(egui::Label::new(text).sense(Sense::click()))
                    .clicked()
                {
                    state.sort = sort;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if scan_button(ui, cx.scanning) {
                    actions.push(UiAction::RescanPlugins);
                }
            });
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
                        .color(S1Colors::TEXT_PRIMARY()),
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

const SCAN_BUTTON_ID: &str = "browser_scan_button";

/// The compact "Scan" button at the right end of the sort row; true when it was clicked.
/// While scanning it is inert and its icon turns. When the row is too narrow it shrinks
/// to the icon alone, and it is left out when even that does not fit.
fn scan_button(ui: &mut Ui, scanning: bool) -> bool {
    const PAD: f32 = 5.0;
    const ICON: f32 = 11.0;
    const GAP: f32 = 4.0;
    const H: f32 = 16.0;

    let font = FontId::proportional(10.5);
    let label = if scanning { "Scanning..." } else { "Scan" };
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, egui::Color32::WHITE);
    let icon_only_w = PAD * 2.0 + ICON;
    let full_w = icon_only_w + GAP + galley.size().x;
    let avail = ui.available_width();
    if avail < icon_only_w {
        return false;
    }
    let show_text = avail >= full_w;
    let w = if show_text { full_w } else { icon_only_w };

    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, H), Sense::hover());
    let sense = if scanning { Sense::hover() } else { Sense::click() };
    let resp = ui.interact(rect, egui::Id::new(SCAN_BUTTON_ID), sense);
    let hot = !scanning && resp.hovered();
    if hot {
        ui.output_mut(|o| o.cursor_icon = egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, 3.0, S1Colors::BG_SLOT_HOVER());
    }
    let color = if scanning {
        S1Colors::ACCENT()
    } else if hot {
        S1Colors::TEXT_PRIMARY()
    } else {
        S1Colors::TEXT_MUTED()
    };

    let angle = if scanning {
        ui.ctx().request_repaint();
        (ui.input(|i| i.time) * std::f64::consts::TAU * 0.9) as f32
    } else {
        0.0
    };
    let icon_center = Pos2::new(rect.left() + PAD + ICON / 2.0, rect.center().y);
    paint_rescan_icon(ui.painter(), icon_center, ICON / 2.0, angle, color);
    if show_text {
        let galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), FontId::proportional(10.5), color);
        let pos = Pos2::new(
            rect.left() + PAD + ICON + GAP,
            rect.center().y - galley.size().y / 2.0,
        );
        ui.painter().galley(pos, galley, color);
    }
    resp.clicked()
}

/// An open circular arrow (reload); `angle` turns it clockwise.
fn paint_rescan_icon(p: &egui::Painter, center: Pos2, radius: f32, angle: f32, color: egui::Color32) {
    use std::f32::consts::PI;
    let at = |a: f32| center + Vec2::new(a.cos(), a.sin()) * radius;
    let start = angle - PI * 0.35;
    let sweep = PI * 1.6;
    let steps = 16;
    let arc: Vec<Pos2> = (0..=steps)
        .map(|i| at(start + sweep * i as f32 / steps as f32))
        .collect();
    p.add(Shape::line(arc, Stroke::new(1.3_f32, color)));
    // Arrow head at the end of the arc, pointing along the direction of travel
    let end = start + sweep;
    let tip = at(end);
    let dir = Vec2::new(-end.sin(), end.cos());
    let out = Vec2::new(end.cos(), end.sin());
    let head = radius * 0.7;
    let tri = vec![
        tip + dir * head * 0.9,
        tip + out * head * 0.6 - dir * head * 0.2,
        tip - out * head * 0.6 - dir * head * 0.2,
    ];
    p.add(Shape::convex_polygon(tri, color, Stroke::NONE));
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
        let r = if i.is_multiple_of(2) { radius } else { radius * 0.45 };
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
            p.rect_filled(rect, crate::theme::rad(2), S1Colors::BG_SLOT_HOVER());
        }
        let accent = if plugin.category == PluginCategory::Instrument {
            S1Colors::INSTRUMENT_VIOLET()
        } else {
            S1Colors::ACCENT()
        };
        p.rect_filled(
            Rect::from_center_size(Pos2::new(rect.left() + 9.0, rect.center().y), Vec2::splat(9.0)),
            crate::theme::rad(2),
            accent,
        );

        if favorite || row_hovered {
            let color = if favorite {
                S1Colors::SOLO_YELLOW()
            } else if star.hovered() {
                S1Colors::TEXT_PRIMARY()
            } else {
                S1Colors::TEXT_MUTED()
            };
            paint_star(&p, star_rect.center(), 5.0, favorite, color);
        }

        let text_right = star_rect.left() - 2.0;
        let name_right = if show_vendor && !plugin.vendor.is_empty() {
            // A long vendor stops short of the name's share of the row and is cut at its end
            let color = S1Colors::TEXT_MUTED();
            let galley = p.layout_no_wrap(plugin.vendor.clone(), FontId::proportional(9.5), color);
            let left = (text_right - galley.size().x).max(rect.left() + rect.width() * 0.55);
            let pos = Pos2::new(left, rect.center().y - galley.size().y / 2.0);
            p.with_clip_rect(Rect::from_min_max(
                Pos2::new(left, rect.top()),
                Pos2::new(text_right, rect.bottom()),
            ).intersect(p.clip_rect()))
            .galley(pos, galley, color);
            left - 6.0
        } else {
            text_right
        };
        let name_clip = Rect::from_min_max(rect.min, Pos2::new(name_right, rect.bottom()));
        // A long name is cut before the vendor
        let np = ui
            .painter()
            .with_clip_rect(name_clip.intersect(ui.clip_rect()));
        np.text(
            Pos2::new(rect.left() + 20.0, rect.center().y),
            Align2::LEFT_CENTER,
            &plugin.name,
            FontId::proportional(11.0),
            S1Colors::TEXT_PRIMARY(),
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
            p.rect_filled(rect, crate::theme::rad(2), S1Colors::BG_SLOT_HOVER());
        }
        p.rect_filled(
            Rect::from_center_size(Pos2::new(rect.left() + 9.0, rect.center().y), Vec2::splat(7.0)),
            crate::theme::rad(4),
            S1Colors::ACCENT(),
        );
        let mut right = rect.right();
        if !note.is_empty() {
            let drawn = p.text(
                Pos2::new(rect.right() - 4.0, rect.center().y),
                Align2::RIGHT_CENTER,
                note,
                FontId::proportional(9.5),
                S1Colors::TEXT_MUTED(),
            );
            right = drawn.left() - 6.0;
        }
        p.with_clip_rect(Rect::from_min_max(rect.min, Pos2::new(right, rect.bottom())))
            .text(
                Pos2::new(rect.left() + 20.0, rect.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(11.0),
                S1Colors::TEXT_PRIMARY(),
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

    // ---- The browser driven through egui frames: the scan button ----

    use crate::model::plugin::PluginFormat;
    use egui::{Event, PointerButton};

    fn plugin(name: &str, category: PluginCategory) -> PluginDescriptor {
        PluginDescriptor {
            name: name.to_string(),
            vendor: "Vendor".to_string(),
            category,
            subcategories: String::new(),
            cid_hex: format!("{:0>32}", name),
            path: PathBuf::from(name),
            binary_path: PathBuf::from(name),
            format: PluginFormat::Vst3,
        }
    }

    struct Harness {
        ctx: egui::Context,
        session: Session,
        prefs: Prefs,
        plugins: Vec<PluginDescriptor>,
        state: BrowserState,
        scanning: bool,
        time: f64,
        actions: Vec<UiAction>,
    }

    impl Harness {
        fn new(tab: BrowserTab, scanning: bool, plugins: Vec<PluginDescriptor>) -> Self {
            let mut h = Harness {
                ctx: egui::Context::default(),
                session: Session::new_song(),
                prefs: Prefs::default(),
                plugins,
                state: BrowserState::default(),
                scanning,
                time: 0.0,
                actions: Vec::new(),
            };
            h.state.show(tab);
            // The first frames only learn where the widgets are
            for _ in 0..3 {
                h.step(Vec::new());
            }
            h.actions.clear();
            h
        }

        fn step(&mut self, events: Vec<Event>) {
            self.time += 1.0 / 60.0;
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(300.0, 400.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (mut dragging_plugin, mut dragging_file) = (None, None);
            let mut actions = Vec::new();
            let _ = self.ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let cx = BrowserCtx {
                        plugins: &self.plugins,
                        session: &self.session,
                        prefs: &mut self.prefs,
                        selected_track_id: 0,
                        dragging_plugin: &mut dragging_plugin,
                        dragging_file: &mut dragging_file,
                        scanning: self.scanning,
                        cursor: 0.0,
                    };
                    draw_browser(ui, cx, &mut self.state, &mut actions);
                });
            });
            self.actions.extend(actions);
        }

        fn scan_button_rect(&self) -> Option<Rect> {
            self.ctx
                .read_response(egui::Id::new(SCAN_BUTTON_ID))
                .map(|r| r.rect)
        }

        fn click(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            self.step(vec![Event::PointerMoved(at)]);
            self.step(vec![press(true)]);
            self.step(vec![press(false)]);
        }

        fn rescans(&self) -> usize {
            self.actions
                .iter()
                .filter(|a| matches!(a, UiAction::RescanPlugins))
                .count()
        }
    }

    fn some_plugins() -> Vec<PluginDescriptor> {
        vec![
            plugin("Synth", PluginCategory::Instrument),
            plugin("Reverb", PluginCategory::Effect),
        ]
    }

    #[test]
    fn scan_button_rescans_even_when_plugins_exist() {
        for tab in [BrowserTab::Instruments, BrowserTab::Effects, BrowserTab::Favorites] {
            let mut h = Harness::new(tab, false, some_plugins());
            let rect = h.scan_button_rect().expect("scan button is shown");
            h.click(rect.center());
            assert_eq!(h.rescans(), 1, "{:?}", tab);
        }
    }

    #[test]
    fn scan_button_stays_inside_the_row_right_of_the_sort_labels() {
        let h = Harness::new(BrowserTab::Instruments, false, some_plugins());
        let rect = h.scan_button_rect().unwrap();
        assert!(rect.right() <= 300.0 && rect.left() > 80.0, "{:?}", rect);
    }

    #[test]
    fn scan_button_is_inert_while_scanning() {
        let mut h = Harness::new(BrowserTab::Instruments, true, some_plugins());
        let rect = h.scan_button_rect().expect("button is still drawn");
        h.click(rect.center());
        assert_eq!(h.rescans(), 0);
    }

    #[test]
    fn pool_tab_has_no_scan_button() {
        let mut h = Harness::new(BrowserTab::Pool, false, some_plugins());
        assert!(h.scan_button_rect().is_none());
        // Where the button sits on the plugin tabs
        let probe = Harness::new(BrowserTab::Instruments, false, some_plugins());
        let at = probe.scan_button_rect().unwrap().center();
        h.click(at);
        assert_eq!(h.rescans(), 0);
    }
}
