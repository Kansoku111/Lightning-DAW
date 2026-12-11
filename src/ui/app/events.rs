//! The Event commands: volume, normalize, reverse, fades and Event FX.

use super::LightningDawApp;
use crate::audio::bounce::{peak_of, reversed, save_new_audio};
use crate::model::plugin::PluginDescriptor;
use crate::model::render::GAIN_RANGE_DB;
use crate::model::session::{Clip, ClipContent, ClipId, InsertId, InsertSlot, TrackId};
use crate::vst3_host::PluginInstance;

impl LightningDawApp {
    /// The audio events these commands work on: the selection, with a range
    /// selection cut out first.
    pub(super) fn audio_selection(&mut self) -> Vec<ClipId> {
        self.cut_out_ranges();
        let ids: Vec<ClipId> = self
            .arrange
            .events
            .items()
            .iter()
            .copied()
            .filter(|id| self.session.find_clip(*id).is_some_and(|(_, c)| !c.is_midi()))
            .collect();
        if ids.is_empty() {
            self.status_message = "オーディオイベントを選んでください".to_string();
        }
        ids
    }

    pub(super) fn change_event_volume(&mut self, delta_db: f32) {
        let ids = self.audio_selection();
        self.session.change_event_gain(&ids, delta_db);
        if let Some((_, c)) = ids.last().and_then(|id| self.session.find_clip(*id)) {
            self.status_message = format!("イベント音量 {:+.1} dB", c.gain_db);
        }
    }

    /// Alt+Ins: a bend marker at the cursor, in the selected audio events there
    /// (or the one of the selected track).
    pub(super) fn insert_bend_markers(&mut self) {
        let at = self.engine.transport_position();
        let under = |c: &Clip| !c.is_midi() && c.start < at && at < c.end();
        let mut ids: Vec<ClipId> = self
            .arrange
            .events
            .iter()
            .copied()
            .filter(|id| self.session.find_clip(*id).is_some_and(|(_, c)| under(c)))
            .collect();
        if ids.is_empty() {
            ids.extend(
                self.session
                    .find_track(self.selected_track_id)
                    .and_then(|t| t.clips.iter().find(|c| under(c)))
                    .map(|c| c.id),
            );
        }
        let mut added = 0;
        for id in ids {
            let Some((path, offset_sec, _)) = self.audio_material(id) else {
                continue;
            };
            let Some((_, clip)) = self.session.find_clip(id) else {
                continue;
            };
            let time = offset_sec + (at - clip.start) * 60.0 / self.session.bpm.max(1.0) as f64;
            let duration = self
                .engine
                .audio_pool
                .get(&path)
                .map_or(0.0, |d| d.duration_sec());
            added += self.session.add_bend(&path, time, duration).is_some() as usize;
        }
        if added == 0 {
            self.status_message = "カーソル位置にオーディオイベントがありません".to_string();
        } else {
            self.engine.sync_session(&self.session);
        }
    }

    pub(super) fn autofade_events(&mut self) {
        let ids = self.audio_selection();
        self.session.autofade(&ids);
    }

    /// File, start in it and length (seconds) of an audio event.
    fn audio_material(&self, id: ClipId) -> Option<(std::path::PathBuf, f64, f64)> {
        let (_, c) = self.session.find_clip(id)?;
        let ClipContent::Audio { path, offset_sec } = &c.content else {
            return None;
        };
        let length = c.length * 60.0 / self.session.bpm.max(1.0) as f64;
        Some((path.clone(), *offset_sec, length))
    }

    /// Normalize: the event volume that brings its highest peak to 0 dB.
    pub(super) fn normalize_events(&mut self) {
        for id in self.audio_selection() {
            let Some((path, offset, length)) = self.audio_material(id) else {
                continue;
            };
            let Ok(data) = self.engine.audio_pool.load(&path) else {
                self.status_message = format!("読み込めません: {}", path.display());
                continue;
            };
            let peak = peak_of(&data, offset, length);
            if peak <= 1e-6 {
                continue;
            }
            let db = (-20.0 * peak.log10() * 100.0).round() / 100.0;
            if let Some(c) = self.session.find_clip_mut(id) {
                c.gain_db = db.clamp(GAIN_RANGE_DB.0, GAIN_RANGE_DB.1);
            }
        }
    }

    /// Reverse Audio: the events play new files with their material backwards.
    pub(super) fn reverse_events(&mut self) {
        let dir = self.song_folder("Bounces");
        for id in self.audio_selection() {
            let edited = self
                .session
                .find_clip(id)
                .is_some_and(|(_, c)| self.session.melodyne_of(c).is_some());
            if edited {
                // The new file would not have what Melodyne does to the event
                self.status_message =
                    "Melodyne のイベントは、先にバウンス（Ctrl+B）してから反転してください".to_string();
                continue;
            }
            let Some((path, offset, length)) = self.audio_material(id) else {
                continue;
            };
            let Ok(data) = self.engine.audio_pool.load(&path) else {
                self.status_message = format!("読み込めません: {}", path.display());
                continue;
            };
            let data = reversed(&data, offset, length);
            let name = match self.session.find_clip(id) {
                Some((_, c)) => format!("{} reversed", c.name),
                None => continue,
            };
            match save_new_audio(data, &dir, &name, &mut self.engine.audio_pool) {
                Ok(path) => {
                    if let Some(c) = self.session.find_clip_mut(id) {
                        c.content = ClipContent::Audio {
                            path,
                            offset_sec: 0.0,
                        };
                        std::mem::swap(&mut c.fade_in, &mut c.fade_out);
                    }
                }
                Err(e) => self.status_message = format!("反転できませんでした: {}", e),
            }
        }
    }

    /// Open Event FX Editor: the rack of the selected audio event.
    pub(super) fn toggle_event_fx(&mut self) {
        let ids = self.audio_selection();
        let focus = self.arrange.events.focus().filter(|f| ids.contains(f));
        let id = focus.or_else(|| ids.first().copied());
        self.event_fx = if self.event_fx == id { None } else { id };
    }

    pub(super) fn insert_event_fx(&mut self, clip: ClipId, plugin: PluginDescriptor) -> Option<InsertId> {
        // It runs once per process, and copying an event would need a second one
        if plugin.is_syncroom() {
            self.status_message = "SYNCROOM はイベントには入れられません".to_string();
            return None;
        }
        let sr = self.engine.actual_sample_rate;
        let bs = self.engine.actual_buffer_size as usize;
        match PluginInstance::load(plugin.clone(), sr, bs) {
            Ok(inst) => {
                let id = self.session.alloc_insert_id();
                self.register_plugin(id, inst);
                if let Some(c) = self.session.find_clip_mut(clip) {
                    c.fx.push(InsertSlot {
                        id,
                        plugin,
                        enabled: true,
                        state_hex: None,
                        deactivated: false,
                    });
                    return Some(id);
                }
                None
            }
            Err(e) => {
                self.status_message = format!("プラグイン起動エラー ({}): {}", plugin.name, e);
                None
            }
        }
    }

    /// Settings of a live plugin, to carry into a copy.
    fn plugin_state(&self, id: InsertId) -> Option<String> {
        let inst = self.engine.plugins.lock().get(&id).cloned();
        inst.and_then(|i| i.lock().save_state_hex())
    }

    /// Events on the clipboard take the current settings of their effects along.
    pub(super) fn capture_clipboard_fx(&self, clips: &mut [(TrackId, Clip)]) {
        for slot in clips.iter_mut().flat_map(|(_, c)| c.fx.iter_mut()) {
            if let Some(state) = self.plugin_state(slot.id) {
                slot.state_hex = Some(state);
            }
        }
    }

    /// Pasted events get effects of their own (the clipboard may come from
    /// another song, so its ids mean nothing here).
    pub(super) fn own_pasted_fx(&mut self, made: &[ClipId]) {
        for &id in made {
            let mut next = self.session.next_insert_id;
            if let Some(c) = self.session.find_clip_mut(id) {
                for slot in &mut c.fx {
                    slot.id = next;
                    next += 1;
                }
            }
            self.session.next_insert_id = next;
        }
    }

    /// Duplicating or splitting an event copies its effect slots: each copy gets
    /// a plugin of its own, with the same settings.
    pub(super) fn adopt_event_fx(&mut self) {
        for (from, to) in self.session.separate_event_fx() {
            let state = self.plugin_state(from);
            if let Some(slot) = self.session.all_slots_mut().find(|i| i.id == to) {
                if state.is_some() {
                    slot.state_hex = state;
                }
            }
        }
        let ids: Vec<InsertId> = self
            .session
            .tracks
            .iter()
            .flat_map(|t| &t.clips)
            .flat_map(|c| &c.fx)
            .map(|s| s.id)
            .collect();
        // Only when they changed, so a plugin that fails to load is not retried
        // on every click
        if ids != self.event_fx_ids {
            self.event_fx_ids = ids;
            self.engine.sync_session(&self.session);
            self.instantiate_all_session_plugins();
        }
    }
}
