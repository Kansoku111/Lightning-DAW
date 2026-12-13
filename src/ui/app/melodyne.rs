//! Edit with Melodyne (Ctrl+M) and Remove Melodyne (Ctrl+Alt+M): keeps
//! Melodyne's ARA document and the instances that play its events in line with
//! the song.

use super::LightningDawApp;
use crate::model::melodyne::MelodyneEvent;
use crate::model::plugin::{PluginCache, PluginCategory, PluginDescriptor};
use crate::model::session::ClipId;
use crate::vst3_host::ara::{AraDocument, AraExtension, AraRegion, AraRequest, RegionSpec};
use crate::vst3_host::instance::{from_hex, to_hex};
use crate::vst3_host::{scan_vst3_paths, PluginInstance, Vst3Instance};
use crossbeam_channel::{bounded, Receiver};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The instance of one event.
struct Voice {
    instance: Arc<Mutex<PluginInstance>>,
    extension: AraExtension,
    region: AraRegion,
    editor: Option<Arc<crate::vst3_host::editor_window::EditorWindow>>,
}

#[derive(Default)]
pub struct MelodyneHost {
    voices: HashMap<ClipId, Voice>,
    document: Option<AraDocument>,
    plugin: Option<PluginDescriptor>,
    requests: Option<Receiver<AraRequest>>,
    /// Some stored data could not come back: what the song holds is left alone
    incomplete: bool,
    /// Melodyne could not be started; not tried again until it is asked for
    failed: bool,
    /// Events whose instance could not be loaded
    broken: HashSet<ClipId>,
    /// Event the open editor was last told to show
    shown: Option<ClipId>,
    /// The data as the saved song has it, to know about unsaved edits
    pub(super) saved: Option<String>,
}

impl MelodyneHost {
    /// Lets go of one event and returns its instance, to be dropped once the
    /// audio thread has let go of it too.
    fn release(&mut self, clip: ClipId) -> Option<Arc<Mutex<PluginInstance>>> {
        let voice = self.voices.remove(&clip)?;
        PluginInstance::close_editor(&voice.instance);
        {
            let mut instance = voice.instance.lock();
            instance.deactivate();
            voice.extension.remove_region(voice.region);
        }
        Some(voice.instance)
    }

    /// Ends the song's document.
    fn close(&mut self) -> Vec<Arc<Mutex<PluginInstance>>> {
        let clips: Vec<ClipId> = self.voices.keys().copied().collect();
        let retired = clips.into_iter().filter_map(|c| self.release(c)).collect();
        self.document = None;
        self.requests = None;
        (self.incomplete, self.failed, self.shown) = (false, false, None);
        self.broken.clear();
        retired
    }
}

impl Drop for MelodyneHost {
    fn drop(&mut self) {
        drop(self.close());
    }
}

fn is_melodyne(plugin: &PluginDescriptor) -> bool {
    plugin.name.eq_ignore_ascii_case("Melodyne") && plugin.category != PluginCategory::Instrument
}

fn file_name(path: &Path) -> String {
    path.file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl LightningDawApp {
    /// The installed Melodyne: from the scanned plugins, or its usual folder.
    fn melodyne_plugin(&mut self) -> Option<PluginDescriptor> {
        if self.melodyne.plugin.is_none() {
            let scanned = self.plugin_cache.plugins.iter().find(|p| is_melodyne(p));
            self.melodyne.plugin = scanned.cloned().or_else(|| {
                let folders: Vec<PathBuf> = PluginCache::default_scan_paths()
                    .iter()
                    .map(|p| p.join("Celemony"))
                    .collect();
                scan_vst3_paths(&folders).into_iter().find(is_melodyne)
            });
        }
        self.melodyne.plugin.clone()
    }

    fn beat_seconds(&self) -> f64 {
        60.0 / self.session.bpm.max(1.0) as f64
    }

    /// Edit with Melodyne: the selected audio events play through Melodyne from
    /// now on, and its editor shows the one in focus.
    pub(super) fn edit_with_melodyne(&mut self) {
        let ids = self.audio_selection();
        let Some(&first) = ids.first() else {
            return;
        };
        let focus = self.arrange.events.focus().filter(|f| ids.contains(f));
        let clip = focus.unwrap_or(first);
        if !self.ui_only && self.melodyne_plugin().is_none() {
            self.status_message = "Melodyne が見つかりません".to_string();
            return;
        }
        self.melodyne.failed = false;
        self.melodyne.broken.clear();
        let new: Vec<ClipId> = ids
            .iter()
            .copied()
            .filter(|id| {
                let event = self.session.find_clip(*id);
                event.is_some_and(|(_, c)| self.session.melodyne_of(c).is_none())
            })
            .collect();
        self.session.add_melodyne(&ids);
        self.engine.sync_session(&self.session);
        self.sync_melodyne();
        // An event Melodyne could not take stays as it was
        if !self.ui_only {
            let refused: Vec<ClipId> = new
                .into_iter()
                .filter(|id| !self.melodyne.voices.contains_key(id))
                .collect();
            if self.session.remove_melodyne(&refused) > 0 {
                self.engine.sync_session(&self.session);
            }
        }
        self.open_melodyne_editor(clip);
    }

    /// Remove Melodyne: the selected events play their audio as it is again.
    pub(super) fn remove_melodyne(&mut self) {
        let ids = self.audio_selection();
        if self.session.remove_melodyne(&ids) > 0 {
            self.engine.sync_session(&self.session);
            self.sync_melodyne();
            self.status_message = "Melodyne を削除しました".to_string();
        }
    }

    /// One Melodyne window at a time, like Studio One's one editor.
    fn open_melodyne_editor(&mut self, clip: ClipId) {
        if !self.melodyne.voices.contains_key(&clip) {
            return;
        }
        for (_, voice) in self.melodyne.voices.iter_mut().filter(|(id, _)| **id != clip) {
            if voice.editor.take().is_some() {
                PluginInstance::close_editor(&voice.instance);
            }
        }
        self.set_floating_hidden(false);
        let name = self.session.find_clip(clip).map(|(_, c)| c.name.clone());
        let title = format!("Melodyne — {} | Lightning DAW", name.unwrap_or_default());
        let Some(voice) = self.melodyne.voices.get_mut(&clip) else {
            return;
        };
        let spec = crate::vst3_host::editor_window::EditorSpec::titled(&title);
        let opened = PluginInstance::open_editor(&voice.instance, &spec, None);
        match opened {
            Ok(window) => {
                voice.editor = Some(window);
                voice.extension.select(voice.region);
                self.melodyne.shown = Some(clip);
                self.status_message = "Melodyne を開きました".to_string();
            }
            Err(e) => self.status_message = format!("エディタ表示エラー: {}", e),
        }
    }

    pub(super) fn melodyne_editor_open(&self) -> bool {
        self.melodyne.voices.values().any(|v| v.editor.is_some())
    }

    pub(super) fn set_melodyne_visible(&self, visible: bool) {
        for editor in self.melodyne.voices.values().filter_map(|v| v.editor.as_ref()) {
            if !editor.is_closed() {
                editor.set_visible(visible);
            }
        }
    }

    pub(super) fn reconfigure_melodyne(&self, sample_rate: u32, block: usize) {
        for voice in self.melodyne.voices.values() {
            voice.instance.lock().reconfigure(sample_rate, block);
        }
    }

    /// Before another song takes this one's place.
    pub(super) fn close_melodyne(&mut self) {
        let retired = self.melodyne.close();
        self.pending_drops.extend(retired);
        self.engine.ara.clear();
    }

    /// Puts Melodyne's current data into the song, for saving.
    pub(super) fn capture_melodyne(&mut self) {
        if self.melodyne.incomplete {
            return;
        }
        let Some(document) = &mut self.melodyne.document else {
            return;
        };
        if let Some(bytes) = document.store() {
            self.session.melodyne_data = Some(to_hex(&bytes));
        }
    }

    /// Starts the song's document and brings the stored data back into it.
    fn open_melodyne(&mut self) -> Result<(), String> {
        let plugin = self
            .melodyne_plugin()
            .ok_or_else(|| "Melodyne が見つかりません".to_string())?;
        let (sender, requests) = bounded(32);
        let beat = self.beat_seconds();
        let name = self.session.display_name();
        let mut document = AraDocument::open(&plugin, &name, beat, sender)?;
        // Everything the data speaks of has to exist before it comes back
        let mut audio = Vec::new();
        let mut incomplete = false;
        for source in &self.session.melodyne {
            match self.engine.audio_pool.load(&source.path) {
                Ok(data) => audio.push((source.id, file_name(&source.path), data)),
                Err(_) => incomplete = true,
            }
        }
        let data = self.session.melodyne_data.as_deref().and_then(from_hex);
        let restored = document.edit(|d| {
            for (id, name, data) in audio {
                d.add_source(id, &name, data);
            }
            data.as_ref().is_none_or(|data| d.restore(data))
        });
        self.melodyne.incomplete = self.session.melodyne_data.is_some() && (incomplete || !restored);
        if self.melodyne.incomplete {
            self.status_message =
                "Melodyne の編集を読み戻せないため、保存されている内容はそのままにします".to_string();
        }
        self.melodyne.document = Some(document);
        self.melodyne.requests = Some(requests);
        Ok(())
    }

    /// Brings one event into the document and gives it an instance. True when
    /// the instances changed.
    fn sync_melodyne_event(&mut self, event: &MelodyneEvent) -> bool {
        // Not tried again every frame; Edit with Melodyne retries
        if self.melodyne.broken.contains(&event.clip) {
            return false;
        }
        let Ok(audio) = self.engine.audio_pool.load(&event.path) else {
            self.melodyne.broken.insert(event.clip);
            self.status_message = format!("読み込めません: {}", event.path.display());
            return false;
        };
        let sample_rate = self.engine.actual_sample_rate;
        let block = self.engine.actual_buffer_size as usize;
        let host = &mut self.melodyne;
        let (Some(document), Some(plugin)) = (&mut host.document, &host.plugin) else {
            return false;
        };
        let name = file_name(&event.path);
        match document.source_audio(event.source) {
            None => document.edit(|d| d.add_source(event.source, &name, Arc::clone(&audio))),
            // Bend markers made the file play differently
            Some(known) if !Arc::ptr_eq(&known, &audio) => {
                document.replace_audio(event.source, &name, Arc::clone(&audio))
            }
            Some(_) => {}
        }
        let spec = RegionSpec {
            source: event.source,
            track: event.track,
            offset: event.offset,
            duration: event.length.min(audio.duration_sec() - event.offset).max(0.0),
            start: event.start,
            name: event.name.clone(),
        };
        let current = document.region(event.clip).map(|(_, s)| s);
        if current != Some(&spec)
            || !document.has_sequence(event.track, &event.track_name, event.order)
        {
            document.edit(|d| {
                d.set_sequence(event.track, &event.track_name, event.order);
                d.set_region(event.clip, spec);
            });
        }
        if host.voices.contains_key(&event.clip) {
            return false;
        }
        let Some((region, _)) = document.region(event.clip) else {
            return false;
        };
        let mut extension = None;
        let loaded = Vst3Instance::load_with(plugin.clone(), sample_rate, block, |component| {
            let bound = document.bind(component)?;
            bound.add_region(region);
            extension = Some(bound);
            Ok(())
        });
        match (loaded, extension) {
            (Ok(instance), Some(extension)) => {
                let voice = Voice {
                    instance: Arc::new(Mutex::new(PluginInstance::Vst3(instance))),
                    extension,
                    region,
                    editor: None,
                };
                host.voices.insert(event.clip, voice);
                true
            }
            (loaded, _) => {
                host.broken.insert(event.clip);
                if let Err(e) = loaded {
                    self.status_message = format!("Melodyne を読み込めません: {}", e);
                }
                false
            }
        }
    }

    /// True when Melodyne's data differs from the saved song's.
    pub(super) fn melodyne_unsaved(&self) -> bool {
        self.melodyne.saved.is_some() && self.session.melodyne_data != self.melodyne.saved
    }

    /// Run every frame: follows the song and passes on what Melodyne asks.
    pub(super) fn sync_melodyne(&mut self) {
        if self.ui_only {
            return;
        }
        let events = self.session.melodyne_events();
        let opening = self.melodyne.document.is_none();
        if opening {
            if events.is_empty() || self.melodyne.failed {
                return;
            }
            if let Err(e) = self.open_melodyne() {
                self.melodyne.failed = true;
                self.status_message = format!("Melodyne を使えません: {}", e);
                return;
            }
        }
        for voice in self.melodyne.voices.values_mut() {
            if voice.editor.as_ref().is_some_and(|editor| editor.is_closed()) {
                voice.editor = None;
                PluginInstance::close_editor(&voice.instance);
            }
        }

        // Events that left the timeline, or took other data
        let Some(document) = &self.melodyne.document else {
            return;
        };
        let gone: Vec<ClipId> = document
            .region_events()
            .filter(|&id| {
                let source = document.region(id).map(|(_, s)| s.source);
                !events.iter().any(|e| e.clip == id && Some(e.source) == source)
            })
            .collect();
        let mut changed = false;
        for &id in &gone {
            if let Some(instance) = self.melodyne.release(id) {
                self.pending_drops.push(instance);
                changed = true;
            }
            self.melodyne.broken.remove(&id);
        }
        let beat = self.beat_seconds();
        if let Some(document) = &mut self.melodyne.document {
            if !gone.is_empty() {
                document.edit(|d| gone.iter().for_each(|&id| d.remove_region(id)));
            }
            document.set_tempo(beat);
        }
        for event in &events {
            changed |= self.sync_melodyne_event(event);
        }
        // Data read back is written a little differently the first time; that
        // alone is not an edit
        if opening && self.session.melodyne_data == self.melodyne.saved {
            self.capture_melodyne();
            if self.melodyne.saved.is_some() {
                self.melodyne.saved = self.session.melodyne_data.clone();
            }
        }
        if changed {
            self.engine.ara = self
                .melodyne
                .voices
                .iter()
                .map(|(id, v)| (*id, Arc::clone(&v.instance)))
                .collect();
            self.engine.sync_session(&self.session);
        }

        // The editor follows the selection
        let focus = self.arrange.events.focus();
        if let Some(focus) = focus.filter(|f| self.melodyne.shown != Some(*f)) {
            let region = self.melodyne.voices.get(&focus).map(|v| v.region);
            if let Some(region) = region {
                for voice in self.melodyne.voices.values().filter(|v| v.editor.is_some()) {
                    voice.extension.select(region);
                }
                self.melodyne.shown = Some(focus);
            }
        }

        if let Some(document) = &mut self.melodyne.document {
            document.notify();
        }
        let requests: Vec<AraRequest> = self
            .melodyne
            .requests
            .as_ref()
            .map(|r| r.try_iter().collect())
            .unwrap_or_default();
        for request in requests {
            self.answer_melodyne(request);
        }
    }

    /// Playback and loop as asked from Melodyne's window.
    fn answer_melodyne(&mut self, request: AraRequest) {
        let beat = self.beat_seconds();
        match request {
            AraRequest::Start => self.play(),
            AraRequest::Stop => {
                if self.engine.transport_playing() {
                    self.stop();
                }
            }
            AraRequest::Locate(time) => self.locate((time / beat).max(0.0)),
            AraRequest::Cycle(start, duration) => {
                self.session.loop_start = (start / beat).max(0.0);
                self.session.loop_end = ((start + duration) / beat).max(0.0);
                self.engine.sync_session(&self.session);
                self.history_dirty = true;
            }
            AraRequest::CycleOn(on) => {
                self.session.loop_enabled = on;
                self.engine.sync_session(&self.session);
                self.history_dirty = true;
            }
        }
    }
}
