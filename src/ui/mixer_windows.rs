//! The Channel Editor (F11) and the mixer scenes (Ctrl+Alt+S).

use crate::model::mixer::{Scene, SceneRecall};
use crate::model::plugin::PluginDescriptor;
use crate::model::session::{InsertId, Track, TrackKind};
use crate::ui::{
    insert_rack, instrument_slot, plugin_pick_menu, rack_header, PickKind, SceneAction, UiAction,
};
use egui::{Align2, Context, Key, TextEdit};
use std::collections::HashSet;

/// The effects of the selected channel, in its own window. Returns false when
/// it was closed.
pub fn draw_channel_editor(
    ctx: &Context,
    track: &Track,
    plugins: &[PluginDescriptor],
    open_editor_ids: &HashSet<InsertId>,
    actions: &mut Vec<UiAction>,
) -> bool {
    let mut shown = true;
    let track_id = track.id;
    egui::Window::new(&track.name)
        .id(egui::Id::new("channel_editor"))
        .open(&mut shown)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, [0.0, 120.0])
        .show(ctx, |ui| {
            ui.set_width(220.0);
            if track.kind == TrackKind::Instrument {
                let open = track
                    .instrument
                    .as_ref()
                    .is_some_and(|i| open_editor_ids.contains(&i.id));
                instrument_slot(
                    ui,
                    track_id,
                    track.instrument.as_ref(),
                    open,
                    plugins,
                    actions,
                );
            }
            rack_header(ui, "Inserts", |ui| {
                if let Some(plugin) = plugin_pick_menu(ui, plugins, PickKind::Effects) {
                    actions.push(UiAction::InsertPlugin { track_id, plugin });
                    ui.close_menu();
                }
            });
            insert_rack(ui, &track.inserts, open_editor_ids, None, actions);
        });
    shown
}

#[derive(Default)]
pub struct ScenesWindow {
    /// A number or the start of a name, to pick with Enter
    query: String,
    /// Not shown yet: take the keyboard
    fresh: bool,
}

impl ScenesWindow {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            fresh: true,
        }
    }
}

/// The scene a typed number or name means.
pub fn find_scene(scenes: &[Scene], query: &str) -> Option<usize> {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return None;
    }
    match query.parse::<usize>() {
        Ok(number) => (1..=scenes.len()).contains(&number).then(|| number - 1),
        Err(_) => scenes
            .iter()
            .position(|s| s.name.to_lowercase().starts_with(&query)),
    }
}

/// The list of scenes. Returns false when it was closed.
pub fn draw_scenes(
    ctx: &Context,
    window: &mut ScenesWindow,
    scenes: &[Scene],
    recall: &mut SceneRecall,
    actions: &mut Vec<UiAction>,
) -> bool {
    let mut shown = true;
    let mut picked = false;
    egui::Window::new("シーン")
        .id(egui::Id::new("scenes"))
        .open(&mut shown)
        .collapsible(false)
        .resizable(false)
        .anchor(Align2::CENTER_TOP, [0.0, 120.0])
        .show(ctx, |ui| {
            ui.set_width(220.0);
            ui.horizontal(|ui| {
                let te = ui.add(
                    TextEdit::singleline(&mut window.query)
                        .hint_text("番号 / 名前")
                        .desired_width(180.0),
                );
                if std::mem::take(&mut window.fresh) {
                    te.request_focus();
                }
                if te.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    if let Some(i) = find_scene(scenes, &window.query) {
                        actions.push(UiAction::Scene(SceneAction::Recall(i)));
                        picked = true;
                    }
                }
                if ui.button("+").on_hover_text("今の状態を保存").clicked() {
                    actions.push(UiAction::Scene(SceneAction::Add));
                }
            });
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                for (i, scene) in scenes.iter().enumerate() {
                    let row = ui.add_sized(
                        [ui.available_width(), 20.0],
                        egui::Button::new(format!("{}  {}", i + 1, scene.name))
                            .fill(egui::Color32::TRANSPARENT),
                    );
                    if row.clicked() {
                        actions.push(UiAction::Scene(SceneAction::Recall(i)));
                    }
                    row.context_menu(|ui| {
                        for (text, action) in [
                            ("上書き保存", SceneAction::Update(i)),
                            ("名前を変更", SceneAction::Rename(i)),
                            ("削除", SceneAction::Delete(i)),
                        ] {
                            if ui.button(text).clicked() {
                                actions.push(UiAction::Scene(action));
                                ui.close_menu();
                            }
                        }
                    });
                }
            });
            ui.collapsing("呼び出す項目", |ui| {
                for (value, text) in [
                    (&mut recall.visibility, "表示"),
                    (&mut recall.volume, "音量"),
                    (&mut recall.pan, "パン"),
                    (&mut recall.mute, "ミュート"),
                    (&mut recall.inserts, "インサート"),
                    (&mut recall.sends, "センド"),
                    (&mut recall.output, "出力"),
                ] {
                    ui.checkbox(value, text);
                }
            });
        });
    shown && !picked && !ctx.input(|i| i.key_pressed(Key::Escape))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenes_are_found_by_number_or_name() {
        let scenes: Vec<Scene> = ["Verse", "Chorus"]
            .into_iter()
            .map(|name| Scene {
                name: name.into(),
                channels: Vec::new(),
            })
            .collect();
        assert_eq!(find_scene(&scenes, "2"), Some(1));
        assert_eq!(find_scene(&scenes, "ch"), Some(1));
        assert_eq!(find_scene(&scenes, "3"), None);
        assert_eq!(find_scene(&scenes, " "), None);
    }
}
