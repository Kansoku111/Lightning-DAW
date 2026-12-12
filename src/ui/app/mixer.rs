//! Groups, mixer scenes, the console's pages and plugin presets.

use super::LightningDawApp;
use crate::model::mixer::LinkState;
use crate::model::session::{InsertId, TrackId};
use crate::ui::command::Cmd;
use crate::ui::mixer_windows::{draw_channel_editor, draw_scenes, ScenesWindow};
use crate::ui::prompt::{Prompt, PromptKind};
use crate::ui::{SceneAction, UiAction};
use crate::vst3_host::presets;
use std::collections::{HashMap, HashSet};

impl LightningDawApp {
    pub(super) fn draw_mixer_windows(
        &mut self,
        ctx: &egui::Context,
        open_editor_ids: &HashSet<InsertId>,
        actions: &mut Vec<UiAction>,
    ) {
        if self.channel_editor {
            if let Some(track) = self.session.find_track(self.selected_track_id) {
                self.channel_editor = draw_channel_editor(
                    ctx,
                    track,
                    &self.plugin_cache.plugins,
                    open_editor_ids,
                    actions,
                );
            }
        }
        if let Some(window) = &mut self.scenes {
            let shown = draw_scenes(
                ctx,
                window,
                &self.session.scenes,
                &mut self.session.scene_recall,
                actions,
            );
            if !shown {
                self.scenes = None;
            }
        }
    }

    pub(super) fn mixer_command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::ChannelEditor => self.channel_editor = !self.channel_editor,
            Cmd::GroupTracks => self.group_selected(),
            Cmd::DissolveGroup => {
                if self.session.dissolve_groups(self.track_sel.items()) == 0 {
                    self.status_message = "選んだトラックにグループはありません".to_string();
                }
            }
            Cmd::NextBank | Cmd::PreviousBank => {
                if self.console_shown() {
                    self.console_page += if cmd == Cmd::NextBank { 1 } else { -1 };
                }
            }
            Cmd::Scenes => {
                self.scenes = match self.scenes {
                    Some(_) => None,
                    None => Some(ScenesWindow::new()),
                };
            }
            Cmd::Scene(number) => self.recall_scene(number as usize - 1),
            Cmd::SuspendAllGroups => {
                self.session.groups_suspended = !self.session.groups_suspended;
                self.report_toggle("全グループの一時解除", self.session.groups_suspended);
            }
            Cmd::SuspendGroup => {
                if self.session.groups.is_empty() {
                    self.status_message = "グループがありません".to_string();
                } else {
                    let current = self.session.groups_of(self.selected_track_id).next();
                    let number = current.map_or(1, |g| g.0);
                    self.prompt = Some(Prompt::new(PromptKind::SuspendGroup, number.to_string()));
                }
            }
            Cmd::SuspendGroupNumber(number) => self.suspend_group(number as usize),
            Cmd::NextPreset => self.step_preset(true),
            Cmd::PreviousPreset => self.step_preset(false),
            _ => {}
        }
    }

    fn group_selected(&mut self) {
        let mut ids = self.track_sel.items().to_vec();
        ids.retain(|&id| id != 0);
        self.status_message = match self.session.group_tracks(&ids) {
            Some(number) => format!("グループ {}: {}", number, self.session.groups[number - 1].name),
            None if ids.len() > 1 => "すでに同じグループです".to_string(),
            None => "2つ以上のトラックを選んでください".to_string(),
        };
    }

    fn suspend_group(&mut self, number: usize) {
        self.status_message = match self.session.toggle_group(number) {
            Some((name, true)) => format!("一時解除: {}", name),
            Some((name, false)) => format!("グループに戻しました: {}", name),
            None => format!("グループ {} はありません", number),
        };
    }

    /// The Suspend Group window: a group number, or the start of its name.
    pub(super) fn suspend_group_named(&mut self, text: &str) {
        let text = text.trim().to_lowercase();
        let number = text.parse().ok().or_else(|| {
            let by_name = |g: &crate::model::mixer::Group| g.name.to_lowercase().starts_with(&text);
            let at = self.session.groups.iter().position(by_name)?;
            (!text.is_empty()).then_some(at + 1)
        });
        if let Some(number) = number {
            self.suspend_group(number);
        }
    }

    /// Carries what was just changed on grouped tracks to their groups. Holding
    /// Alt works on the one track alone.
    pub(super) fn follow_groups(&mut self, before: &[(TrackId, LinkState)]) {
        if !before.is_empty() && !self.modifiers.alt {
            self.session.follow_groups(before, &self.group_held);
        }
    }

    /// Remembers the fader levels for as long as the mouse button is down.
    pub(super) fn hold_group_faders(&mut self, down: bool) {
        if !down {
            self.group_held.clear();
        } else if self.group_held.is_empty() && !self.session.groups.is_empty() {
            self.group_held = self
                .session
                .tracks
                .iter()
                .map(|t| (t.id, t.volume_db))
                .collect::<HashMap<_, _>>();
        }
    }

    fn live_state(&self, id: InsertId) -> Option<String> {
        let inst = self.engine.plugins.lock().get(&id).cloned()?;
        let state = inst.lock().save_state_hex();
        state
    }

    pub(super) fn scene_action(&mut self, action: SceneAction) {
        match action {
            SceneAction::Recall(i) => self.recall_scene(i),
            SceneAction::Add => {
                let name = format!("Scene {}", self.session.scenes.len() + 1);
                let scene = self.session.take_scene(name, |id| self.live_state(id));
                self.session.scenes.push(scene);
            }
            SceneAction::Update(i) => {
                if let Some(name) = self.session.scenes.get(i).map(|s| s.name.clone()) {
                    let scene = self.session.take_scene(name, |id| self.live_state(id));
                    self.session.scenes[i] = scene;
                }
            }
            SceneAction::Rename(i) => {
                if let Some(s) = self.session.scenes.get(i) {
                    self.prompt = Some(Prompt::new(PromptKind::RenameScene(i), s.name.clone()));
                }
            }
            SceneAction::Delete(i) => {
                if i < self.session.scenes.len() {
                    self.session.scenes.remove(i);
                }
            }
        }
    }

    fn recall_scene(&mut self, index: usize) {
        let Some(scene) = self.session.scenes.get(index).cloned() else {
            self.status_message = format!("シーン {} はありません", index + 1);
            return;
        };
        // So that undo brings removed plugins back as they were
        self.capture_all_plugin_states();
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.session).unwrap_or_default();

        let hidden = self.session.hidden_tracks.clone();
        let states = self.session.recall_scene(&scene);
        let now_hidden = std::mem::replace(&mut self.session.hidden_tracks, hidden);
        self.change_visibility(now_hidden);

        self.engine.sync_session(&self.session);
        let wanted: Vec<InsertId> = self.session.all_slots().map(|i| i.id).collect();
        let stale: Vec<InsertId> = self
            .engine
            .plugins
            .lock()
            .keys()
            .copied()
            .filter(|id| !wanted.contains(id))
            .collect();
        // A deleted event's plugin can still be loaded, with no capture above
        self.keep_states(&stale);
        self.retire_plugins(&stale);
        for (id, state) in states {
            let inst = self.engine.plugins.lock().get(&id).cloned();
            if let Some(inst) = inst {
                let mut inst = inst.lock();
                inst.load_state_hex(&state);
                inst.refresh_latency();
            }
        }
        self.instantiate_all_session_plugins();
        self.history_dirty = true;
        self.status_message = format!("シーン: {}", scene.name);
    }

    /// The plugin whose presets Next / Previous steps through: the editor the key
    /// was pressed in, else the selected channel's first plugin.
    fn preset_plugin(&self) -> Option<InsertId> {
        if self.key_window != 0 {
            let reg = self.engine.plugins.lock();
            return self
                .open_editors
                .keys()
                .copied()
                .find(|id| {
                    reg.get(id)
                        .is_some_and(|i| i.lock().editor_window() == Some(self.key_window))
                });
        }
        let track = self.session.find_track(self.selected_track_id)?;
        track.plugin_slots().next().map(|i| i.id)
    }

    fn step_preset(&mut self, forward: bool) {
        let plugin = self.preset_plugin().and_then(|id| {
            let descriptor = self.session.all_slots().find(|i| i.id == id)?.plugin.clone();
            let inst = self.engine.plugins.lock().get(&id).cloned()?;
            Some((id, descriptor, inst))
        });
        let Some((id, descriptor, inst)) = plugin else {
            self.status_message = "プリセットを切り替えるプラグインがありません".to_string();
            return;
        };
        let step = |at: Option<usize>, len: usize| match at {
            Some(at) if forward => (at + 1) % len,
            Some(at) => (at + len - 1) % len,
            None if forward => 0,
            None => len - 1,
        };
        let files = presets::files(&descriptor.vendor, &descriptor.name);
        let mut inst = inst.lock();
        self.status_message = if !files.is_empty() {
            let at = self
                .preset_at
                .get(&id)
                .and_then(|p| files.iter().position(|f| f == p));
            let next = step(at, files.len());
            let path = files[next].clone();
            let loaded = std::fs::read(&path)
                .ok()
                .and_then(|bytes| presets::parse(&bytes))
                .is_some_and(|preset| inst.apply_preset(&preset));
            inst.refresh_latency();
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            self.preset_at.insert(id, path);
            if loaded {
                format!("プリセット: {} ({}/{})", name, next + 1, files.len())
            } else {
                format!("読み込めないプリセット: {}", name)
            }
        } else if let Some((param, names)) = inst.programs() {
            let last = (names.len() - 1).max(1) as f32;
            let now = (inst.param_value(param).unwrap_or(0.0) * last).round() as usize;
            let next = step(Some(now.min(names.len() - 1)), names.len());
            let value = next as f32 / last;
            inst.queue_param(param, value);
            inst.show_param(param, value);
            format!("プリセット: {} ({}/{})", names[next], next + 1, names.len())
        } else {
            format!("{} にはプリセットがありません", descriptor.name)
        };
    }
}
