use crate::audio::media::is_audio_file;
use crate::audio::{AudioDeviceLists, AudioEngine, MidiManager};
use crate::model::plugin::{PluginCache, PluginDescriptor};
use crate::model::session::{
    Clip, ClipContent, ClipId, InsertId, InsertSlot, Session, TrackId, TrackKind, TrackOutputRoute,
    BEATS_PER_BAR,
};
use crate::ui::arrange::{draw_arrange, ArrangeCtx, ArrangeState, DropTarget};
use crate::ui::piano_roll::{draw_piano_roll, EditorState};
use crate::ui::top_bar::toggle_lower;
use crate::audio::recorder::Recorder;
use crate::ui::{EditArea, EditCmd, LowerView};
use std::path::PathBuf;
use crate::theme::{apply_studio_one_theme, S1Colors};
use crate::ui::browser::draw_browser;
use crate::ui::console::{draw_console, ConsoleState};
use crate::ui::inspector::draw_inspector;
use crate::ui::settings_modal::draw_settings_modal;
use crate::ui::top_bar::{draw_bottom_transport, draw_top_bar};
use crate::model::plugin::PluginCategory;
use crate::ui::keys::{self, Numpad};
use crate::ui::{BrowserState, BrowserTab, UiAction};
use crate::vst3_host::{scan_vst3_paths, MidiEvent, Vst3Instance};
use crossbeam_channel::{bounded, Receiver, TryRecvError};
use egui::{Color32, CornerRadius, FontId, Frame, Margin, Stroke};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct PeakHoldEntry {
    hold_l: f32,
    hold_r: f32,
    updated_l: Instant,
    updated_r: Instant,
}

pub struct LightningDawApp {
    session: Session,
    engine: AudioEngine,
    midi: MidiManager,
    devices: AudioDeviceLists,
    midi_ports: Vec<String>,
    plugin_cache: PluginCache,
    selected_track_id: TrackId,
    /// Selection the record arm last followed, and the track it armed
    arm_follows: (Option<TrackId>, Option<TrackId>),
    show_inspector: bool,
    show_browser: bool,
    show_settings: bool,
    console_narrow: bool,
    console_channel_list: bool,
    console_instruments: bool,
    renaming_track: Option<TrackId>,
    browser: BrowserState,
    arrange: ArrangeState,
    editor: EditorState,
    lower: Option<LowerView>,
    ui_only: bool,
    /// Undo history: whole-session snapshots, one per finished gesture
    undo_stack: Vec<Session>,
    redo_stack: Vec<Session>,
    committed: Session,
    committed_json: String,
    history_dirty: bool,
    last_area: EditArea,
    clip_clipboard: Option<Clip>,
    /// Text put on the OS clipboard after a copy, so Ctrl+V reaches us as a paste
    pending_copy_text: Option<String>,
    recorder: Option<Recorder>,
    dragging_plugin: Option<PluginDescriptor>,
    new_scan_path_input: String,
    status_message: String,
    scan_rx: Option<Receiver<Vec<PluginDescriptor>>>,
    test_note_off_at: Option<Instant>,
    open_editors: HashMap<InsertId, Arc<AtomicBool>>,
    pending_drops: Vec<Arc<Mutex<Vst3Instance>>>,
    /// Session plugins wait for retired instances to be released first
    instantiate_pending: bool,
    peak_holds: HashMap<TrackId, PeakHoldEntry>,
    /// Latency (samples) of each live plugin and the flag it raises when that changes
    plugin_latency: HashMap<InsertId, (u32, Arc<AtomicBool>)>,
}

impl LightningDawApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_studio_one_theme(&cc.egui_ctx);

        let plugin_cache = PluginCache::load_from_disk();

        let session = Session::new_song();
        let mut engine = AudioEngine::new(&session);
        let devices = AudioEngine::list_devices();
        let midi_ports = MidiManager::list_input_ports();
        let mut midi = MidiManager::new();
        midi.connect(session.audio_config.midi_input_port.as_deref(), &engine.midi_tx);

        // UI-only mode for layout work: no audio device, no plugin loading, no auto scan.
        let ui_only = std::env::var_os("LIGHTNING_DAW_UI_ONLY").is_some();
        let status = if ui_only {
            "UI only".to_string()
        } else {
            match engine.start(&session.audio_config) {
            Ok(()) => format!(
                "Ready · {} ({} Hz)",
                engine.active_output_name, engine.actual_sample_rate
            ),
            Err(e) => format!("Audio 未起動: {}", e),
            }
        };

        let mut app = Self {
            selected_track_id: session.tracks.first().map(|t| t.id).unwrap_or(0),
            arm_follows: (None, None),
            session,
            engine,
            midi,
            devices,
            midi_ports,
            plugin_cache,
            show_inspector: true,
            show_browser: true,
            show_settings: false,
            console_narrow: false,
            console_channel_list: true,
            console_instruments: true,
            renaming_track: None,
            browser: BrowserState::default(),
            arrange: ArrangeState::default(),
            editor: EditorState::default(),
            lower: Some(LowerView::Console),
            ui_only,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            committed: Session::new_song(),
            committed_json: String::new(),
            history_dirty: false,
            last_area: EditArea::Arrange,
            clip_clipboard: None,
            pending_copy_text: None,
            recorder: None,
            dragging_plugin: None,
            new_scan_path_input: String::new(),
            status_message: status,
            scan_rx: None,
            test_note_off_at: None,
            open_editors: HashMap::new(),
            pending_drops: Vec::new(),
            instantiate_pending: false,
            peak_holds: HashMap::new(),
            plugin_latency: HashMap::new(),
        };

        // A session file given on the command line (e.g. opened from Explorer)
        if let Some(path) = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .filter(|p| p.extension().map(|e| e == "ldaw").unwrap_or(false))
        {
            app.load_session(path, false);
        }

        if let Some(flags) = std::env::var("LIGHTNING_DAW_UI_ONLY").ok() {
            if flags.contains("editor") {
                let first_part = app
                    .session
                    .tracks
                    .iter()
                    .flat_map(|t| t.clips.iter())
                    .find(|c| c.is_midi())
                    .cloned();
                if let Some(c) = first_part {
                    app.editor.open(&c);
                    app.lower = Some(LowerView::Editor);
                }
            }
            // Optional start-up view flags for layout checks, e.g. "narrow,vendor,effects"
            app.console_narrow = flags.contains("narrow");
            if flags.contains("vendor") {
                app.browser.sort = crate::ui::BrowserSort::Vendor;
            }
            if flags.contains("type") {
                app.browser.sort = crate::ui::BrowserSort::Type;
            }
            if flags.contains("effects") {
                app.browser.tab = BrowserTab::Effects;
            }
        } else {
            app.instantiate_all_session_plugins();
        }
        app.engine.sync_session(&app.session);

        if !ui_only && app.plugin_cache.plugins.is_empty() {
            app.start_background_scan();
        }

        app.reset_history();
        app
    }

    /// Studio One: record arm and monitor follow the selected instrument track,
    /// so only that instrument plays what you play. Tracks armed by hand stay armed.
    fn follow_selection_arm(&mut self) {
        let sel = self.selected_track_id;
        if self.arm_follows.0 == Some(sel) {
            return;
        }
        self.arm_follows.0 = Some(sel);
        if !self
            .session
            .find_track(sel)
            .is_some_and(|t| t.kind == TrackKind::Instrument)
        {
            return;
        }
        let prev = self.arm_follows.1.replace(sel);
        let apply = |s: &mut Session| {
            if let Some(tr) = prev.filter(|p| *p != sel).and_then(|p| s.find_track_mut(p)) {
                tr.arm = false;
                tr.monitor = false;
            }
            if let Some(tr) = s.find_track_mut(sel) {
                tr.arm = true;
                tr.monitor = true;
            }
        };
        apply(&mut self.session);
        // Not an edit: keep it out of the undo history
        apply(&mut self.committed);
        self.committed_json = serde_json::to_string(&self.committed).unwrap_or_default();
        self.engine.sync_session(&self.session);
    }

    fn reset_history(&mut self) {
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.session).unwrap_or_default();
        self.history_dirty = false;
    }

    /// Records the finished change (if any) as one undo step.
    fn commit_history(&mut self) {
        let json = serde_json::to_string(&self.session).unwrap_or_default();
        if json != self.committed_json {
            let prev = std::mem::replace(&mut self.committed, self.session.clone());
            self.undo_stack.push(prev);
            if self.undo_stack.len() > 100 {
                self.undo_stack.remove(0);
            }
            self.redo_stack.clear();
            self.committed_json = json;
        }
        self.history_dirty = false;
    }

    /// Puts a snapshot back, keeping the file path and device settings, and
    /// brings the plugin instances in line with it.
    fn restore_snapshot(&mut self, mut snap: Session) {
        // A deactivated plugin holds its latest settings; an undo that brings it
        // back should not fall back to older ones.
        let kept: HashMap<InsertId, String> = self
            .session
            .tracks
            .iter()
            .chain(std::iter::once(&self.session.master))
            .flat_map(|t| t.plugin_slots())
            .filter(|i| i.deactivated)
            .filter_map(|i| i.state_hex.clone().map(|h| (i.id, h)))
            .collect();
        for slot in snap
            .tracks
            .iter_mut()
            .chain(std::iter::once(&mut snap.master))
            .flat_map(|t| t.plugin_slots_mut())
        {
            if let Some(h) = kept.get(&slot.id) {
                slot.state_hex = Some(h.clone());
            }
        }
        snap.file_path = self.session.file_path.clone();
        snap.audio_config = self.session.audio_config.clone();
        self.session = snap;
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.session).unwrap_or_default();

        let wanted: HashSet<InsertId> = self
            .session
            .tracks
            .iter()
            .chain(std::iter::once(&self.session.master))
            .flat_map(|t| t.plugin_slots().filter(|i| !i.deactivated).map(|i| i.id))
            .collect();
        self.engine.sync_session(&self.session);
        let stale: Vec<InsertId> = self
            .engine
            .plugins
            .lock()
            .keys()
            .copied()
            .filter(|id| !wanted.contains(id))
            .collect();
        self.retire_plugins(&stale);
        self.instantiate_all_session_plugins();
        if self.session.find_track(self.selected_track_id).is_none() {
            self.selected_track_id = self.session.tracks.first().map(|t| t.id).unwrap_or(0);
        }
        if let Some(id) = self.arrange.selected_clip {
            if self.session.find_clip(id).is_none() {
                self.arrange.selected_clip = None;
            }
        }
    }

    fn undo(&mut self) {
        self.commit_history();
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(self.session.clone());
            self.restore_snapshot(prev);
            self.status_message = "元に戻しました".to_string();
        }
    }

    fn redo(&mut self) {
        self.commit_history();
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(self.session.clone());
            self.restore_snapshot(next);
            self.status_message = "やり直しました".to_string();
        }
    }

    fn start_background_scan(&mut self) {
        if self.scan_rx.is_some() {
            return;
        }
        let paths = self.plugin_cache.scan_paths.clone();
        let (tx, rx) = bounded(1);
        self.scan_rx = Some(rx);
        self.status_message = "VST3 プラグインをスキャン中...".to_string();

        std::thread::spawn(move || {
            let found = scan_vst3_paths(&paths);
            let _ = tx.send(found);
        });
    }

    fn retire_plugins(&mut self, ids: &[InsertId]) {
        if ids.is_empty() {
            return;
        }
        let mut removed = Vec::with_capacity(ids.len());
        {
            let mut reg = self.engine.plugins.lock();
            for id in ids {
                self.open_editors.remove(id);
                self.plugin_latency.remove(id);
                if let Some(arc) = reg.remove(id) {
                    removed.push(arc);
                }
            }
        }
        for arc in removed {
            arc.lock().close_editor();
            self.pending_drops.push(arc);
        }
        self.engine.notify_plugins_changed();
    }

    fn retire_all_plugins(&mut self) {
        let all_ids: Vec<InsertId> = self.engine.plugins.lock().keys().copied().collect();
        self.retire_plugins(&all_ids);
    }

    fn drain_pending_drops(&mut self) {
        self.pending_drops.retain(|arc| Arc::strong_count(arc) > 1);
    }

    /// Retired instances are released by the audio thread within a block or two.
    fn wait_retired_released(&mut self) -> bool {
        let until = Instant::now() + Duration::from_millis(300);
        loop {
            self.drain_pending_drops();
            if self.pending_drops.is_empty() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn instantiate_all_session_plugins(&mut self) {
        if self.ui_only {
            return;
        }
        // A retired instance may still be alive on the audio thread; loading the
        // same plugin again before it is gone can collide (SYNCROOM allows one).
        self.drain_pending_drops();
        if !self.pending_drops.is_empty() {
            self.instantiate_pending = true;
            return;
        }
        self.instantiate_pending = false;
        let sr = self.engine.actual_sample_rate;
        let bs = self.engine.actual_buffer_size as usize;

        let all_inserts: Vec<InsertSlot> = self
            .session
            .tracks
            .iter()
            .chain(std::iter::once(&self.session.master))
            .flat_map(|t| t.plugin_slots().filter(|i| !i.deactivated).cloned().collect::<Vec<_>>())
            .collect();

        for ins in all_inserts {
            if self.engine.plugins.lock().contains_key(&ins.id) {
                continue;
            }
            match Vst3Instance::load(ins.plugin.clone(), sr, bs) {
                Ok(mut inst) => {
                    if let Some(ref hex) = ins.state_hex {
                        inst.load_state_hex(hex);
                        inst.refresh_latency();
                    }
                    self.register_plugin(ins.id, inst);
                }
                Err(e) => {
                    self.status_message = format!("VST3ロード失敗 ({}): {}", ins.plugin.name, e);
                }
            }
        }
    }

    fn capture_all_plugin_states(&mut self) {
        // Finish the pending undo step first; the plugin state itself is not an edit
        self.commit_history();
        let registry = self.engine.plugins.lock().clone();
        for tr in self
            .session
            .tracks
            .iter_mut()
            .chain(std::iter::once(&mut self.session.master))
        {
            for ins in tr.plugin_slots_mut() {
                if let Some(inst_arc) = registry.get(&ins.id) {
                    let inst = inst_arc.lock();
                    ins.state_hex = inst.save_state_hex();
                }
            }
        }
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.session).unwrap_or_default();
    }

    fn open_plugin_editor(&mut self, track_id: TrackId, insert_id: InsertId) {
        let title = self
            .session
            .find_track(track_id)
            .and_then(|tr| {
                tr.plugin_slots()
                    .find(|i| i.id == insert_id)
                    .map(|i| format!("{} — {} | Lightning DAW", i.plugin.name, tr.name))
            })
            .unwrap_or_else(|| "VST3 Editor | Lightning DAW".to_string());

        let inst_opt = self.engine.plugins.lock().get(&insert_id).cloned();
        if let Some(inst_arc) = inst_opt {
            let mut inst = inst_arc.lock();
            match inst.open_editor(&title) {
                Ok(closed_flag) => {
                    self.open_editors.insert(insert_id, closed_flag);
                    self.status_message =
                        format!("エディタを開きました: {}", inst.descriptor.name);
                }
                Err(e) => {
                    self.status_message = format!("エディタ表示エラー: {}", e);
                }
            }
        }
    }

    /// Studio One "無効化": unloads the plugin (no CPU, no latency) and keeps its
    /// settings in the song; activating loads it again with those settings.
    fn toggle_plugin_active(&mut self, track_id: TrackId, insert_id: InsertId) {
        let Some(slot) = self
            .session
            .find_track(track_id)
            .and_then(|t| t.plugin_slots().find(|i| i.id == insert_id))
            .cloned()
        else {
            return;
        };
        if slot.deactivated {
            if slot.plugin.is_syncroom() && !self.wait_retired_released() {
                self.status_message = "前の SYNCROOM を終了中です。もう一度有効化してください".to_string();
                return;
            }
            let sr = self.engine.actual_sample_rate;
            let bs = self.engine.actual_buffer_size as usize;
            match Vst3Instance::load(slot.plugin.clone(), sr, bs) {
                Ok(mut inst) => {
                    if let Some(ref hex) = slot.state_hex {
                        inst.load_state_hex(hex);
                        inst.refresh_latency();
                    }
                    self.register_plugin(insert_id, inst);
                    self.set_deactivated(track_id, insert_id, false, None);
                    self.status_message = format!("{} を有効化しました", slot.plugin.name);
                }
                Err(e) => {
                    self.status_message =
                        format!("プラグイン起動エラー ({}): {}", slot.plugin.name, e);
                }
            }
        } else {
            let inst = self.engine.plugins.lock().get(&insert_id).cloned();
            let state = inst.and_then(|i| i.lock().save_state_hex());
            self.set_deactivated(track_id, insert_id, true, state);
            self.engine.sync_session(&self.session);
            self.retire_plugins(&[insert_id]);
            self.status_message = format!("{} を無効化しました", slot.plugin.name);
        }
    }

    fn set_deactivated(
        &mut self,
        track_id: TrackId,
        insert_id: InsertId,
        deactivated: bool,
        state: Option<String>,
    ) {
        if let Some(slot) = self
            .session
            .find_track_mut(track_id)
            .and_then(|t| t.plugin_slots_mut().find(|i| i.id == insert_id))
        {
            slot.deactivated = deactivated;
            if state.is_some() {
                slot.state_hex = state;
            }
        }
    }

    fn register_plugin(&mut self, id: InsertId, inst: Vst3Instance) {
        self.plugin_latency
            .insert(id, (inst.latency_samples(), inst.latency_changed_flag()));
        self.engine
            .plugins
            .lock()
            .insert(id, Arc::new(Mutex::new(inst)));
        self.engine.notify_plugins_changed();
    }

    /// Plugins that reported a new latency are asked for it again.
    fn refresh_changed_latencies(&mut self) {
        let changed: Vec<InsertId> = self
            .plugin_latency
            .iter()
            .filter(|(_, (_, flag))| flag.load(Ordering::Acquire))
            .map(|(id, _)| *id)
            .collect();
        for id in changed {
            let inst = self.engine.plugins.lock().get(&id).cloned();
            if let Some(inst) = inst {
                let mut inst = inst.lock();
                inst.refresh_latency();
                if let Some(entry) = self.plugin_latency.get_mut(&id) {
                    entry.0 = inst.latency_samples();
                }
            }
        }
    }

    /// Delay the plugins add on the way to the main output, in ms, like Studio One's
    /// transport: the longest path through instruments, inserts, FX channels and the
    /// main inserts. The audio device's own latency is not part of it, so it starts at 0.
    fn plugin_latency_ms(&self) -> f32 {
        let samples = self.session.plugin_latency_samples(|id| {
            self.plugin_latency.get(&id).map(|(n, _)| *n).unwrap_or(0)
        });
        samples as f32 * 1000.0 / self.engine.actual_sample_rate.max(1) as f32
    }

    /// Effects go to the end of the insert chain. An instrument goes to the instrument
    /// slot of an instrument track (replacing the one there); dropped anywhere else it
    /// gets an instrument track of its own.
    fn insert_plugin_on_track(
        &mut self,
        track_id: TrackId,
        plugin: PluginDescriptor,
    ) -> Option<InsertId> {
        let kind = self.session.find_track(track_id)?.kind;
        if plugin.is_syncroom() && !self.wait_retired_released() {
            // SYNCROOM runs once per process: never load it next to one still alive
            self.status_message = "前の SYNCROOM を終了中です。もう一度追加してください".to_string();
            return None;
        }
        let sr = self.engine.actual_sample_rate;
        let bs = self.engine.actual_buffer_size as usize;
        match Vst3Instance::load(plugin.clone(), sr, bs) {
            Ok(inst) => {
                let ins_id = self.session.alloc_insert_id();
                self.register_plugin(ins_id, inst);
                let is_instrument = plugin.category == PluginCategory::Instrument;
                let target = if is_instrument && kind != TrackKind::Instrument {
                    let tr = self
                        .session
                        .create_track(plugin.name.clone(), TrackKind::Instrument);
                    let id = tr.id;
                    self.session.tracks.push(tr);
                    self.selected_track_id = id;
                    id
                } else {
                    track_id
                };
                let slot = InsertSlot {
                    id: ins_id,
                    plugin: plugin.clone(),
                    enabled: true,
                    state_hex: None,
                    deactivated: false,
                };
                let mut replaced = None;
                if let Some(tr) = self.session.find_track_mut(target) {
                    if is_instrument {
                        replaced = tr.instrument.replace(slot).map(|old| old.id);
                    } else {
                        tr.inserts.push(slot);
                    }
                    self.status_message = format!("{} を {} に挿入しました", plugin.name, tr.name);
                }
                if let Some(old) = replaced {
                    self.engine.sync_session(&self.session);
                    self.retire_plugins(&[old]);
                }
                Some(ins_id)
            }
            Err(e) => {
                self.status_message = format!("プラグイン起動エラー ({}): {}", plugin.name, e);
                None
            }
        }
    }

    fn save_session_as(&mut self) {
        self.capture_all_plugin_states();
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Lightning Session", &["ldaw"])
            .set_file_name(format!("{}.ldaw", self.session.display_name()))
            .save_file()
        {
            match self.session.save_to_file(path) {
                Ok(()) => self.status_message = "セッションを保存しました".to_string(),
                Err(e) => self.status_message = format!("保存エラー: {}", e),
            }
        }
    }

    /// Replaces the current session with a file (keeps the audio settings).
    /// A take still being recorded belongs to the current song.
    fn song_switch_blocked(&mut self) -> bool {
        if self.recorder.is_some() {
            self.status_message = "録音中は曲を切り替えられません".to_string();
            return true;
        }
        false
    }

    fn load_session(&mut self, path: PathBuf, instantiate: bool) {
        if self.song_switch_blocked() {
            return;
        }
        match Session::load_from_file(path) {
            Ok(loaded) => {
                let keep_audio_cfg = self.session.audio_config.clone();
                self.engine.transport_stop();
                self.session = loaded;
                self.session.audio_config = keep_audio_cfg;
                self.engine.sync_session(&self.session);
                self.retire_all_plugins();
                self.test_note_off_at = None;
                self.selected_track_id = self.session.tracks.first().map(|t| t.id).unwrap_or(0);
                // Only the selected instrument track listens to the keyboard
                for tr in &mut self.session.tracks {
                    if tr.kind == TrackKind::Instrument {
                        tr.arm = false;
                        tr.monitor = false;
                    }
                }
                self.arm_follows = (None, None);
                self.arrange.selected_clip = None;
                self.editor.clip = None;
                self.engine.transport_locate(0.0);
                if instantiate {
                    self.instantiate_all_session_plugins();
                }
                self.reset_history();
                self.status_message = format!("セッションを読み込みました: {}", self.session.name);
            }
            Err(e) => self.status_message = format!("読込エラー: {}", e),
        }
    }

    /// Audio files become audio events: the first on `track_id` (if it is an audio
    /// track), the rest on new audio tracks.
    fn import_audio_files(&mut self, paths: Vec<PathBuf>, track_id: Option<TrackId>, beat: f64) {
        let mut target = track_id.filter(|id| {
            self.session
                .find_track(*id)
                .map(|t| t.kind == TrackKind::Audio)
                .unwrap_or(false)
        });
        let mut imported = 0;
        let mut failed = Vec::new();
        for path in paths {
            let name = path
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Audio".to_string());
            if !is_audio_file(&path) {
                failed.push(name);
                continue;
            }
            let data = match self.engine.audio_pool.load(&path) {
                Ok(d) => d,
                Err(e) => {
                    failed.push(format!("{} ({})", name, e));
                    continue;
                }
            };
            let tid = match target.take() {
                Some(id) => id,
                None => {
                    let mut tr = self.session.create_track(name.clone(), TrackKind::Audio);
                    tr.monitor = false;
                    let id = tr.id;
                    self.session.tracks.push(tr);
                    id
                }
            };
            let clip_id = self.session.alloc_clip_id();
            let length = data.duration_sec() * self.session.bpm as f64 / 60.0;
            if let Some(tr) = self.session.find_track_mut(tid) {
                tr.clips.push(Clip {
                    id: clip_id,
                    name,
                    start: beat.max(0.0),
                    length,
                    muted: false,
                    shared: None,
                    content: ClipContent::Audio {
                        path: path.clone(),
                        offset_sec: 0.0,
                    },
                });
            }
            self.selected_track_id = tid;
            self.arrange.selected_clip = Some(clip_id);
            imported += 1;
        }
        self.status_message = match (imported, failed.is_empty()) {
            (_, true) => format!("オーディオを {} 件読み込みました", imported),
            (0, false) => format!("読み込めませんでした: {}", failed.join(", ")),
            _ => format!(
                "オーディオを {} 件読み込みました（失敗: {}）",
                imported,
                failed.join(", ")
            ),
        };
    }

    fn apply_edit(&mut self, cmd: EditCmd, area: EditArea) {
        if area == EditArea::Editor {
            if self.lower == Some(LowerView::Editor) && self.editor.clip.is_some() {
                self.editor.pending_cmd = Some(cmd);
            }
            return;
        }
        let selected = self.arrange.selected_clip;
        match cmd {
            EditCmd::Copy | EditCmd::Cut => {
                if let Some((_, c)) = selected.and_then(|id| self.session.find_clip(id)) {
                    self.clip_clipboard = Some(c.clone());
                    self.pending_copy_text = Some(c.name.clone());
                    if cmd == EditCmd::Cut {
                        self.handle_actions(vec![UiAction::DeleteClip(c.id)]);
                    }
                }
            }
            EditCmd::Paste => self.paste_clip(),
            EditCmd::Duplicate => {
                if let Some(id) = selected {
                    self.handle_actions(vec![UiAction::DuplicateClip(id)]);
                }
            }
            EditCmd::DuplicateShared => {
                if let Some(id) = selected {
                    self.handle_actions(vec![UiAction::DuplicateClipShared(id)]);
                }
            }
            EditCmd::Delete => {
                if let Some(id) = selected {
                    self.handle_actions(vec![UiAction::DeleteClip(id)]);
                }
            }
            EditCmd::Split => {
                if let Some(id) = selected {
                    self.split_clip(id, self.engine.transport_position());
                }
            }
            EditCmd::SelectAll => {}
            EditCmd::DeselectAll => self.arrange.selected_clip = None,
            EditCmd::Nudge { forward, bar } => {
                let step = if bar { BEATS_PER_BAR } else { 1.0 };
                if let Some(c) = selected.and_then(|id| self.session.find_clip_mut(id)) {
                    c.start = (c.start + if forward { step } else { -step }).max(0.0);
                }
            }
            EditCmd::MoveToCursor => {
                let pos = self.engine.transport_position();
                if let Some(c) = selected.and_then(|id| self.session.find_clip_mut(id)) {
                    c.start = pos.max(0.0);
                }
            }
        }
    }

    /// Pastes the copied event at the song cursor on the selected track
    /// (or the first track that can hold it).
    fn paste_clip(&mut self) {
        let Some(mut clip) = self.clip_clipboard.clone() else {
            return;
        };
        let kind = if clip.is_midi() {
            TrackKind::Instrument
        } else {
            TrackKind::Audio
        };
        let target = self
            .session
            .find_track(self.selected_track_id)
            .filter(|t| t.kind == kind)
            .or_else(|| self.session.tracks.iter().find(|t| t.kind == kind))
            .map(|t| t.id);
        let Some(tid) = target else {
            self.status_message = "貼り付け先のトラックがありません".to_string();
            return;
        };
        clip.id = self.session.alloc_clip_id();
        clip.shared = None;
        clip.start = self.engine.transport_position();
        let new_id = clip.id;
        if let Some(tr) = self.session.find_track_mut(tid) {
            tr.clips.push(clip);
        }
        self.selected_track_id = tid;
        self.arrange.selected_clip = Some(new_id);
    }

    /// Splits an event in two at `beat` (Studio One: Alt+X at the song cursor).
    fn split_clip(&mut self, id: ClipId, beat: f64) {
        let new_id = self.session.alloc_clip_id();
        let Some((tid, clip)) = self.session.find_clip(id).map(|(t, c)| (t.id, c.clone())) else {
            return;
        };
        if beat <= clip.start || beat >= clip.end() {
            self.status_message = "カーソルがイベントの中にありません".to_string();
            return;
        }
        let Some((left, right)) = clip.split(beat, self.session.bpm, new_id) else {
            return;
        };
        if let Some(tr) = self.session.find_track_mut(tid) {
            if let Some(slot) = tr.clips.iter_mut().find(|c| c.id == id) {
                *slot = left;
            }
            tr.clips.push(right);
        }
        self.arrange.selected_clip = Some(new_id);
    }

    fn toggle_record(&mut self) {
        if self.engine.transport_recording() {
            self.engine.set_recording(false);
            return;
        }
        if !self.engine.is_running() {
            self.status_message = "Audio Engine が停止中です".to_string();
            return;
        }
        let armed = self
            .session
            .tracks
            .iter()
            .any(|t| t.arm && matches!(t.kind, TrackKind::Audio | TrackKind::Instrument));
        if !armed {
            self.status_message = "録音待機（●）のトラックがありません".to_string();
            return;
        }
        let records_audio = self
            .session
            .tracks
            .iter()
            .any(|t| t.arm && t.kind == TrackKind::Audio);
        if records_audio && self.engine.input_sample_rate != Some(self.engine.actual_sample_rate) {
            self.status_message = match self.engine.input_sample_rate {
                None => "入力デバイスがありません".to_string(),
                Some(r) => format!(
                    "入力 {} Hz と出力 {} Hz が違うため録音できません",
                    r, self.engine.actual_sample_rate
                ),
            };
            return;
        }
        let _ = self.engine.drain_recorded();
        self.recorder = Some(Recorder::new(self.engine.transport_position()));
        self.engine.set_recording(true);
        self.engine.transport_play();
    }

    /// Recordings go next to the song file, or to Documents when the song is unsaved.
    fn recordings_dir(&self) -> PathBuf {
        if let Some(dir) = self.session.file_path.as_ref().and_then(|p| p.parent()) {
            return dir.join("Recordings");
        }
        directories::UserDirs::new()
            .and_then(|u| u.document_dir().map(|d| d.to_path_buf()))
            .unwrap_or_else(std::env::temp_dir)
            .join("Lightning DAW")
            .join("Recordings")
    }

    fn poll_recording(&mut self) {
        let msgs = self.engine.drain_recorded();
        let Some(rec) = self.recorder.as_mut() else {
            return;
        };
        for m in msgs {
            rec.feed(m);
        }
        if self.engine.transport_recording() {
            return;
        }
        if self.engine.is_running() {
            // Wait until the audio thread has sent the whole take
            let Some(total) = self.engine.take_closed_recording() else {
                return;
            };
            for m in self.engine.drain_recorded() {
                rec.feed(m);
            }
            rec.pad_to(total);
        } else {
            self.engine.abandon_recording();
        }
        let mut rec = self.recorder.take().expect("checked");
        let lost_sec = rec.lost_frames as f64 / self.engine.actual_sample_rate.max(1) as f64;
        rec.lost_frames = 0;
        let stop = self.engine.transport_position();
        let (audio, parts) = rec.finish(stop);
        let bpm = self.session.bpm.max(1.0) as f64;
        let sr = self.engine.actual_sample_rate.max(1);
        let dir = self.recordings_dir();
        let mut made = 0;
        let mut errors = Vec::new();
        for take in audio {
            let Some(name) = self.session.find_track(take.track).map(|t| t.name.clone()) else {
                continue;
            };
            let safe: String = name
                .chars()
                .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' })
                .collect();
            let mut n = 1;
            let path = loop {
                let p = dir.join(format!("{} {}.wav", safe.trim(), n));
                if !p.exists() {
                    break p;
                }
                n += 1;
            };
            if let Err(e) = crate::audio::media::write_wav_f32(&path, sr, &take.left, &take.right) {
                errors.push(format!("{}: {}", name, e));
                continue;
            }
            let frames = take.left.len();
            self.engine.audio_pool.insert(
                path.clone(),
                crate::audio::media::AudioData::from_channels(sr, take.left, take.right),
            );
            let clip_id = self.session.alloc_clip_id();
            if let Some(tr) = self.session.find_track_mut(take.track) {
                tr.clips.push(Clip {
                    id: clip_id,
                    name: format!("{} {}", name, n),
                    start: take.start,
                    length: frames as f64 / sr as f64 * bpm / 60.0,
                    muted: false,
                    shared: None,
                    content: ClipContent::Audio {
                        path,
                        offset_sec: 0.0,
                    },
                });
                made += 1;
            }
        }
        for part in parts {
            let clip_id = self.session.alloc_clip_id();
            if let Some(tr) = self.session.find_track_mut(part.track) {
                tr.clips.push(Clip {
                    id: clip_id,
                    name: tr.name.clone(),
                    start: part.start,
                    length: part.length,
                    muted: false,
                    shared: None,
                    content: ClipContent::Midi { notes: part.notes },
                });
                made += 1;
            }
        }
        self.history_dirty = true;
        self.engine.sync_session(&self.session);
        self.status_message = if !errors.is_empty() {
            format!("録音の保存に失敗: {}", errors.join(", "))
        } else if made == 0 {
            "録音された内容がありません".to_string()
        } else if lost_sec > 0.0 {
            format!("{} 件録音しました（{:.0} ms 欠落）", made, lost_sec * 1000.0)
        } else {
            format!("{} 件録音しました", made)
        };
    }

    fn handle_actions(&mut self, actions: Vec<UiAction>) {
        for action in actions {
            match action {
                UiAction::SelectTrack(id) => {
                    self.selected_track_id = id;
                }
                UiAction::ClearAllMutes => {
                    for tr in &mut self.session.tracks {
                        tr.mute = false;
                    }
                    self.session.master.mute = false;
                }
                UiAction::ClearAllSolos => {
                    for tr in &mut self.session.tracks {
                        tr.solo = false;
                    }
                }
                UiAction::AddTrack(kind) => {
                    let prefix = match kind {
                        TrackKind::Audio => "Audio",
                        TrackKind::Instrument => "Inst",
                        TrackKind::FxBus => "FX Bus",
                        TrackKind::Master => "Main",
                    };
                    let mut n = 1usize;
                    let default_name = loop {
                        let cand = format!("{} {}", prefix, n);
                        if !self.session.tracks.iter().any(|t| t.name == cand) {
                            break cand;
                        }
                        n += 1;
                    };
                    let tr = self.session.create_track(default_name, kind);
                    self.selected_track_id = tr.id;
                    self.session.tracks.push(tr);
                }
                UiAction::DeleteTrack(id) => {
                    if id == 0 {
                        continue;
                    }
                    if let Some(pos) = self.session.tracks.iter().position(|t| t.id == id) {
                        let removed = self.session.tracks.remove(pos);
                        for tr in &mut self.session.tracks {
                            if tr.output == TrackOutputRoute::Bus(id) {
                                tr.output = TrackOutputRoute::Master;
                            }
                            tr.sends.retain(|s| s.target_bus_id != id);
                        }
                        self.engine.sync_session(&self.session);
                        let retired_ids: Vec<InsertId> =
                            removed.plugin_slots().map(|i| i.id).collect();
                        self.retire_plugins(&retired_ids);

                        if self.selected_track_id == id {
                            self.selected_track_id =
                                self.session.tracks.first().map(|t| t.id).unwrap_or(0);
                        }
                    }
                }
                UiAction::InsertPlugin { track_id, plugin } => {
                    let _ = self.insert_plugin_on_track(track_id, plugin);
                }
                UiAction::InsertPluginOnNewTrack(plugin) => {
                    let kind = if plugin.category == PluginCategory::Instrument {
                        TrackKind::Instrument
                    } else {
                        TrackKind::FxBus
                    };
                    let tr = self.session.create_track(plugin.name.clone(), kind);
                    let id = tr.id;
                    self.session.tracks.push(tr);
                    self.selected_track_id = id;
                    let _ = self.insert_plugin_on_track(id, plugin);
                }
                UiAction::ToggleInsertBypass {
                    track_id,
                    insert_id,
                } => {
                    if let Some(tr) = self.session.find_track_mut(track_id) {
                        if let Some(ins) = tr.plugin_slots_mut().find(|i| i.id == insert_id) {
                            ins.enabled = !ins.enabled;
                        }
                    }
                }
                UiAction::RemoveInsert {
                    track_id,
                    insert_id,
                } => {
                    if let Some(tr) = self.session.find_track_mut(track_id) {
                        tr.inserts.retain(|i| i.id != insert_id);
                        if tr.instrument.as_ref().is_some_and(|i| i.id == insert_id) {
                            tr.instrument = None;
                        }
                    }
                    self.engine.sync_session(&self.session);
                    self.retire_plugins(&[insert_id]);
                }
                UiAction::MoveInsert {
                    track_id,
                    index,
                    delta,
                } => {
                    if let Some(tr) = self.session.find_track_mut(track_id) {
                        if let Some(new_idx) = index.checked_add_signed(delta) {
                            if index < tr.inserts.len() && new_idx < tr.inserts.len() {
                                tr.inserts.swap(index, new_idx);
                            }
                        }
                    }
                }
                UiAction::OpenPluginEditor {
                    track_id,
                    insert_id,
                } => {
                    self.open_plugin_editor(track_id, insert_id);
                }
                UiAction::ToggleInsertActive {
                    track_id,
                    insert_id,
                } => {
                    self.toggle_plugin_active(track_id, insert_id);
                }
                UiAction::AddSend {
                    track_id,
                    target_bus_id,
                } => {
                    if let Some(tr) = self.session.find_track_mut(track_id) {
                        if !tr.sends.iter().any(|s| s.target_bus_id == target_bus_id) {
                            tr.sends.push(crate::model::session::SendSlot {
                                target_bus_id,
                                level_db: -6.0,
                                enabled: true,
                                pre_fader: false,
                            });
                        }
                    }
                }
                UiAction::RemoveSend {
                    track_id,
                    send_index,
                } => {
                    if let Some(tr) = self.session.find_track_mut(track_id) {
                        if send_index < tr.sends.len() {
                            tr.sends.remove(send_index);
                        }
                    }
                }
                UiAction::NewSong => {
                    if self.song_switch_blocked() {
                        continue;
                    }
                    let keep_audio_cfg = self.session.audio_config.clone();
                    self.session = Session::new_song();
                    self.session.audio_config = keep_audio_cfg;
                    self.engine.sync_session(&self.session);
                    self.retire_all_plugins();
                    self.test_note_off_at = None;
                    self.selected_track_id =
                        self.session.tracks.first().map(|t| t.id).unwrap_or(0);
                    self.instantiate_all_session_plugins();
                    self.editor.clip = None;
                    self.arrange.selected_clip = None;
                    self.engine.transport_stop();
                    self.engine.transport_locate(0.0);
                    self.reset_history();
                    self.status_message = "新規ソング".to_string();
                }
                UiAction::SaveSession => {
                    self.capture_all_plugin_states();
                    if let Some(path) = self.session.file_path.clone() {
                        match self.session.save_to_file(path) {
                            Ok(()) => self.status_message = "セッションを保存しました".to_string(),
                            Err(e) => self.status_message = format!("保存エラー: {}", e),
                        }
                    } else {
                        self.save_session_as();
                    }
                }
                UiAction::SaveSessionAs => {
                    self.save_session_as();
                }
                UiAction::OpenSession => {
                    if self.song_switch_blocked() {
                        continue;
                    }
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Lightning Session", &["ldaw"])
                        .pick_file()
                    {
                        self.load_session(path, true);
                    }
                }
                UiAction::ImportAudioDialog => {
                    if let Some(paths) = rfd::FileDialog::new()
                        .add_filter(
                            "Audio",
                            &crate::audio::media::AUDIO_FILE_EXTENSIONS,
                        )
                        .pick_files()
                    {
                        let beat = self.engine.transport_position();
                        self.import_audio_files(paths, Some(self.selected_track_id), beat);
                    }
                }
                UiAction::ImportAudioFiles {
                    paths,
                    track_id,
                    beat,
                } => {
                    self.import_audio_files(paths, track_id, beat);
                }
                UiAction::CreateMidiClip { track_id, beat } => {
                    let clip_id = self.session.alloc_clip_id();
                    if let Some(tr) = self.session.find_track_mut(track_id) {
                        let clip = Clip {
                            id: clip_id,
                            name: tr.name.clone(),
                            start: beat.max(0.0),
                            length: 4.0 * BEATS_PER_BAR,
                            muted: false,
                            shared: None,
                            content: ClipContent::Midi { notes: Vec::new() },
                        };
                        self.editor.open(&clip);
                        tr.clips.push(clip);
                        self.selected_track_id = track_id;
                        self.arrange.selected_clip = Some(clip_id);
                        self.lower = Some(LowerView::Editor);
                    }
                }
                UiAction::OpenClipEditor(id) => {
                    if let Some((_, clip)) = self.session.find_clip(id) {
                        let clip = clip.clone();
                        self.editor.open(&clip);
                        self.lower = Some(LowerView::Editor);
                    }
                }
                UiAction::DeleteClip(id) => {
                    self.session.take_clip(id);
                    if self.arrange.selected_clip == Some(id) {
                        self.arrange.selected_clip = None;
                    }
                    if self.editor.clip == Some(id) {
                        self.editor.clip = None;
                    }
                }
                UiAction::DuplicateClip(id) => {
                    let new_id = self.session.alloc_clip_id();
                    let found = self
                        .session
                        .find_clip(id)
                        .map(|(t, c)| (t.id, c.clone()));
                    if let Some((tid, mut copy)) = found {
                        copy.id = new_id;
                        copy.start = copy.end();
                        copy.shared = None;
                        if let Some(tr) = self.session.find_track_mut(tid) {
                            tr.clips.push(copy);
                        }
                        self.arrange.selected_clip = Some(new_id);
                    }
                }
                UiAction::DuplicateClipShared(id) => {
                    if let Some(new_id) = self.session.duplicate_shared(id) {
                        self.arrange.selected_clip = Some(new_id);
                    }
                }
                UiAction::ToggleClipMute(id) => {
                    if let Some(c) = self.session.find_clip_mut(id) {
                        c.muted = !c.muted;
                    }
                }
                UiAction::Locate(beat) => {
                    self.engine.transport_locate(beat);
                }
                UiAction::Undo => self.undo(),
                UiAction::Redo => self.redo(),
                UiAction::Edit(cmd, area) => {
                    let area = area.unwrap_or(self.last_area);
                    self.last_area = area;
                    self.apply_edit(cmd, area);
                }
                UiAction::ToggleRecord => self.toggle_record(),
                UiAction::RescanPlugins => {
                    self.start_background_scan();
                }
                UiAction::ToggleAudioEngine => {
                    if self.engine.is_running() {
                        self.engine.set_recording(false);
                        self.engine.stop();
                        self.test_note_off_at = None;
                        self.status_message = "Audio Engine 停止".to_string();
                    } else {
                        match self.engine.start(&self.session.audio_config) {
                            Ok(()) => {
                                self.status_message = format!(
                                    "Audio Engine 起動: {}",
                                    self.engine.active_output_name
                                );
                            }
                            Err(e) => self.status_message = format!("Audio 起動エラー: {}", e),
                        }
                    }
                }
                UiAction::ApplyAudioMidiSettings => {
                    // The restarted stream cannot continue a take
                    self.engine.set_recording(false);
                    let prev_sr = self.engine.actual_sample_rate;
                    self.devices = AudioEngine::list_devices();
                    self.midi_ports = MidiManager::list_input_ports();
                    let midi_errors = self.midi.connect(
                        self.session.audio_config.midi_input_port.as_deref(),
                        &self.engine.midi_tx,
                    );
                    match self.engine.start(&self.session.audio_config) {
                        Ok(()) => {
                            let new_sr = self.engine.actual_sample_rate;
                            if new_sr != prev_sr {
                                let bs = self.engine.actual_buffer_size as usize;
                                let reg = self.engine.plugins.lock().clone();
                                for (id, inst_arc) in &reg {
                                    let mut inst = inst_arc.lock();
                                    inst.reconfigure(new_sr, bs);
                                    if let Some(entry) = self.plugin_latency.get_mut(id) {
                                        entry.0 = inst.latency_samples();
                                    }
                                }
                            }
                            let mut midi_info = format!(
                                " / MIDI: {}",
                                self.midi.connected_ports().join(", ")
                            );
                            if !midi_errors.is_empty() {
                                midi_info += &format!(" / MIDI エラー: {}", midi_errors.join(", "));
                            }
                            self.status_message = format!(
                                "設定適用完了: {} ({} Hz){}",
                                self.engine.active_output_name, new_sr, midi_info
                            );
                        }
                        Err(e) => {
                            self.status_message = format!("Audio 再起動エラー: {}", e);
                        }
                    }
                }
                UiAction::SendTestMidiNote => {
                    if self.test_note_off_at.is_some() {
                        let _ = self.engine.midi_tx.try_send(MidiEvent::NoteOff {
                            channel: 0,
                            note: 60,
                            velocity: 0.0,
                        });
                    }
                    let _ = self.engine.midi_tx.try_send(MidiEvent::NoteOn {
                        channel: 0,
                        note: 60,
                        velocity: 0.8,
                    });
                    self.test_note_off_at = Some(Instant::now() + Duration::from_millis(350));
                }
            }
        }
    }

    fn update_peak_holds(
        &mut self,
        meters: &HashMap<TrackId, crate::audio::MeterLevels>,
    ) -> HashMap<TrackId, (f32, f32)> {
        let now = Instant::now();
        let hold_dur = Duration::from_millis(1200);
        let mut out = HashMap::with_capacity(meters.len());
        for (&id, lv) in meters {
            let entry = self.peak_holds.entry(id).or_insert(PeakHoldEntry {
                hold_l: 0.0,
                hold_r: 0.0,
                updated_l: now,
                updated_r: now,
            });
            if lv.peak_l >= entry.hold_l {
                entry.hold_l = lv.peak_l;
                entry.updated_l = now;
            } else if now.duration_since(entry.updated_l) > hold_dur {
                entry.hold_l *= 0.90;
            }
            if lv.peak_r >= entry.hold_r {
                entry.hold_r = lv.peak_r;
                entry.updated_r = now;
            } else if now.duration_since(entry.updated_r) > hold_dur {
                entry.hold_r *= 0.90;
            }
            out.insert(id, (entry.hold_l, entry.hold_r));
        }
        out
    }
}

impl eframe::App for LightningDawApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_millis(33));

        self.drain_pending_drops();
        if self.instantiate_pending {
            self.instantiate_all_session_plugins();
        }
        self.refresh_changed_latencies();

        if self.midi.poll_hotplug(&self.engine.midi_tx) {
            self.midi_ports = MidiManager::list_input_ports();
            self.status_message = format!("MIDI: {}", self.midi.connected_ports().join(", "));
        }

        if let Some(off_at) = self.test_note_off_at {
            if Instant::now() >= off_at {
                let _ = self.engine.midi_tx.try_send(MidiEvent::NoteOff {
                    channel: 0,
                    note: 60,
                    velocity: 0.0,
                });
                self.test_note_off_at = None;
            }
        }

        if let Some(ref rx) = self.scan_rx {
            match rx.try_recv() {
                Ok(found) => {
                    let count = found.len();
                    self.plugin_cache.plugins = found;
                    self.plugin_cache.save_to_disk();
                    self.scan_rx = None;
                    self.status_message = format!("VST3 スキャン完了: {} 個検出", count);
                }
                Err(TryRecvError::Disconnected) => {
                    self.scan_rx = None;
                    self.status_message =
                        "VST3 スキャンが中断されました。再度お試しください。".to_string();
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let was_settings_open = self.show_settings;
        let mut actions = Vec::new();
        let mut quit = false;
        let typing = ctx.wants_keyboard_input();
        let pad = Numpad::take();
        ctx.input(|i| {
            // Shortcuts follow the user's Studio One key scheme (user.keyscheme).
            use egui::{Key, Modifiers};
            let m = i.modifiers;
            let none = m.is_none();
            let ctrl = m.matches_exact(Modifiers::COMMAND);
            let shift = m.matches_exact(Modifiers::SHIFT);
            let alt = m.matches_exact(Modifiers::ALT);
            let ctrl_shift = m.matches_exact(Modifiers::COMMAND | Modifiers::SHIFT);
            let key = |k: Key| i.key_pressed(k);
            // Main-row digit (the numpad digit of the same value has other commands)
            let digit = |k: Key, n: u32| i.key_pressed(k) && !pad.pressed(n);

            if ctrl && key(Key::S) {
                actions.push(UiAction::SaveSession);
            }
            if typing {
                return;
            }
            let pos = self.engine.transport_position();
            let selected_clip = self.arrange.selected_clip;
            let in_editor = self.editor.focused && self.lower == Some(LowerView::Editor);

            // ---- View ----
            if none && key(Key::F2) {
                toggle_lower(&mut self.lower, LowerView::Editor);
            }
            if none && key(Key::F3) {
                toggle_lower(&mut self.lower, LowerView::Console);
            }
            if shift && key(Key::F3) {
                self.console_narrow = !self.console_narrow;
            }
            if none && key(Key::F4) {
                self.show_inspector = !self.show_inspector;
            }
            if none && key(Key::F5) {
                self.show_browser = !self.show_browser;
            }
            if none && key(Key::F6) {
                self.show_browser = true;
                self.browser.tab = BrowserTab::Instruments;
            }
            if none && key(Key::F7) {
                self.show_browser = true;
                self.browser.tab = BrowserTab::Effects;
            }
            if shift && key(Key::F11) {
                if let Some(ins) = self
                    .session
                    .find_track(self.selected_track_id)
                    .and_then(|t| t.instrument.as_ref())
                {
                    actions.push(UiAction::OpenPluginEditor {
                        track_id: self.selected_track_id,
                        insert_id: ins.id,
                    });
                }
            }

            // ---- File ----
            if ctrl && key(Key::N) {
                actions.push(UiAction::NewSong);
            }
            if ctrl && key(Key::O) {
                actions.push(UiAction::OpenSession);
            }
            if ctrl_shift && key(Key::O) {
                actions.push(UiAction::ImportAudioDialog);
            }
            if ctrl && key(Key::Comma) {
                self.show_settings = true;
            }
            if ctrl && key(Key::Q) {
                quit = true;
            }
            if none && key(Key::N) {
                if in_editor {
                    self.editor.snap = !self.editor.snap;
                } else {
                    self.arrange.snap = !self.arrange.snap;
                }
            }
            if none && key(Key::F) {
                self.arrange.follow = !self.arrange.follow;
            }
            if alt && key(Key::Z) {
                if in_editor {
                    let part = self.editor.clip.and_then(|id| self.session.find_clip(id));
                    if let Some((_, c)) = part {
                        let (start, len) = (c.start, c.length);
                        self.editor.zoom_full(start, len);
                    }
                } else {
                    let end = self.session.content_end();
                    self.arrange.zoom_full(end);
                }
            }

            // ---- Transport ----
            if none && key(Key::Space) {
                self.engine.transport_toggle();
            }
            if none && key(Key::Enter) {
                self.engine.transport_play();
            }
            if none && pad.pressed(0) {
                self.engine.transport_stop();
            }
            if none && key(Key::R) {
                actions.push(UiAction::ToggleRecord);
            }
            if none && (pad.pressed(keys::PAD_DECIMAL) || key(Key::Comma) || key(Key::Home)) {
                actions.push(UiAction::Locate(0.0));
            }
            if none && (key(Key::Slash) || pad.pressed(keys::PAD_DIVIDE)) {
                self.session.loop_enabled = !self.session.loop_enabled;
            }
            if none && key(Key::C) {
                self.session.metronome_enabled = !self.session.metronome_enabled;
            }
            // Rewind / forward (Shift: by bar); a held key keeps stepping
            if (none || shift) && pad.pressed(keys::PAD_SUBTRACT) {
                actions.push(UiAction::Locate((pos - BEATS_PER_BAR).max(0.0)));
            }
            if (none || shift) && pad.pressed(keys::PAD_ADD) {
                actions.push(UiAction::Locate(pos + BEATS_PER_BAR));
            }
            if none && pad.pressed(1) {
                actions.push(UiAction::Locate(self.session.loop_start));
            }
            if none && pad.pressed(2) {
                actions.push(UiAction::Locate(self.session.loop_end));
            }
            if alt && pad.pressed(1) {
                self.session.loop_start = pos;
                if self.session.loop_end <= pos {
                    self.session.loop_end = pos + BEATS_PER_BAR;
                }
            }
            if alt && pad.pressed(2) && pos > 0.0 {
                self.session.loop_end = pos;
                if self.session.loop_start >= pos {
                    self.session.loop_start = (pos - BEATS_PER_BAR).max(0.0);
                }
            }
            let sel_range = selected_clip
                .and_then(|id| self.session.find_clip(id))
                .map(|(_, c)| (c.start, c.end()));
            if let Some((start, end)) = sel_range {
                // L: locate selection; P / Shift+P: loop the selection
                if none && key(Key::L) {
                    actions.push(UiAction::Locate(start));
                }
                if (none || shift) && key(Key::P) {
                    self.session.loop_start = start;
                    self.session.loop_end = end;
                    self.session.loop_enabled = true;
                }
            }

            // ---- Track / Console ----
            if none {
                let sel = self.selected_track_id;
                if let Some(tr) = self.session.find_track_mut(sel) {
                    let is_master = tr.kind == TrackKind::Master;
                    let is_source = matches!(tr.kind, TrackKind::Audio | TrackKind::Instrument);
                    if key(Key::M) {
                        tr.mute = !tr.mute;
                    }
                    if key(Key::S) && !is_master {
                        tr.solo = !tr.solo;
                    }
                    if key(Key::U) && is_source {
                        tr.monitor = !tr.monitor;
                    }
                }
                // [ ] and Left / Right: previous / next channel (Main last)
                let step = (key(Key::CloseBracket) || key(Key::ArrowRight)) as isize
                    - (key(Key::OpenBracket) || key(Key::ArrowLeft)) as isize;
                // Up / Down: previous / next track (the editor uses them for notes)
                let track_step = if in_editor {
                    0
                } else {
                    key(Key::ArrowDown) as isize - key(Key::ArrowUp) as isize
                };
                let mut order: Vec<TrackId> = self.session.tracks.iter().map(|t| t.id).collect();
                for (step, with_main) in [(step, true), (track_step, false)] {
                    if step == 0 {
                        continue;
                    }
                    if with_main {
                        order.push(0);
                    }
                    if let Some(pos) = order.iter().position(|id| *id == self.selected_track_id) {
                        let next = (pos as isize + step).clamp(0, order.len() as isize - 1);
                        self.selected_track_id = order[next as usize];
                    } else if let Some(&first) = order.first() {
                        self.selected_track_id = first;
                    }
                    order.retain(|id| *id != 0);
                }
            }
            if shift && key(Key::T) && self.selected_track_id != 0 {
                actions.push(UiAction::DeleteTrack(self.selected_track_id));
            }
            if ctrl_shift && key(Key::M) {
                actions.push(UiAction::ClearAllMutes);
            }
            if ctrl_shift && key(Key::S) {
                actions.push(UiAction::ClearAllSolos);
            }
            if ctrl && key(Key::P) {
                let tid = self.selected_track_id;
                if self
                    .session
                    .find_track(tid)
                    .is_some_and(|t| t.kind == TrackKind::Instrument)
                {
                    actions.push(UiAction::CreateMidiClip {
                        track_id: tid,
                        beat: (pos / BEATS_PER_BAR).floor() * BEATS_PER_BAR,
                    });
                }
            }
            if shift && key(Key::M) {
                if let Some(id) = selected_clip {
                    actions.push(UiAction::ToggleClipMute(id));
                }
            }

            // ---- Edit ----
            // Undo / Redo (Studio One: Ctrl+Z, Ctrl+Shift+Z)
            if ctrl && key(Key::Z) {
                actions.push(UiAction::Undo);
            }
            if ctrl_shift && key(Key::Z) {
                actions.push(UiAction::Redo);
            }
            // Zoom where the user is working: Ctrl++ in, W / Ctrl+- out
            let zoom = if ctrl && (key(Key::Plus) || key(Key::Equals)) {
                1.25
            } else if (none && key(Key::W)) || (ctrl && key(Key::Minus)) {
                0.8
            } else {
                1.0
            };
            if zoom != 1.0 {
                if in_editor {
                    self.editor.px_per_beat = (self.editor.px_per_beat * zoom).clamp(8.0, 600.0);
                } else {
                    self.arrange.px_per_beat = (self.arrange.px_per_beat * zoom).clamp(1.5, 400.0);
                }
            }
            // 1-6: quantize grid 1/1 .. 1/32 (editor)
            if in_editor && none {
                for (k, n, grid) in [
                    (Key::Num1, 1, 4.0),
                    (Key::Num2, 2, 2.0),
                    (Key::Num3, 3, 1.0),
                    (Key::Num4, 4, 0.5),
                    (Key::Num5, 5, 0.25),
                    (Key::Num6, 6, 0.125),
                ] {
                    if digit(k, n) {
                        self.editor.grid = grid;
                    }
                }
            }
            // Edit commands go to the area that was clicked last (arrange or editor)
            let area = if in_editor {
                Some(EditArea::Editor)
            } else if self.arrange.focused {
                Some(EditArea::Arrange)
            } else {
                None
            };
            if let Some(area) = area {
                let mut cmds = Vec::new();
                for ev in &i.events {
                    match ev {
                        egui::Event::Copy => cmds.push(EditCmd::Copy),
                        egui::Event::Cut => cmds.push(EditCmd::Cut),
                        egui::Event::Paste(_) => cmds.push(EditCmd::Paste),
                        _ => {}
                    }
                }
                if ctrl && key(Key::V) && !cmds.contains(&EditCmd::Paste) {
                    cmds.push(EditCmd::Paste);
                }
                if none && key(Key::D) {
                    cmds.push(EditCmd::Duplicate);
                }
                if shift && key(Key::D) {
                    cmds.push(EditCmd::DuplicateShared);
                }
                if ctrl && key(Key::D) {
                    cmds.push(EditCmd::DeselectAll);
                }
                if ctrl && key(Key::A) {
                    cmds.push(EditCmd::SelectAll);
                }
                if alt && key(Key::X) {
                    cmds.push(EditCmd::Split);
                }
                if ctrl && key(Key::L) {
                    cmds.push(EditCmd::MoveToCursor);
                }
                // Nudge: Alt+Left/Right by grid, Ctrl+Alt+Left/Right by bar
                let ctrl_alt = m.matches_exact(Modifiers::COMMAND | Modifiers::ALT);
                for (bar, held) in [(false, alt), (true, ctrl_alt)] {
                    if held && key(Key::ArrowLeft) {
                        cmds.push(EditCmd::Nudge { forward: false, bar });
                    }
                    if held && key(Key::ArrowRight) {
                        cmds.push(EditCmd::Nudge { forward: true, bar });
                    }
                }
                if none && (key(Key::Delete) || key(Key::Backspace)) {
                    cmds.push(EditCmd::Delete);
                }
                for cmd in cmds {
                    actions.push(UiAction::Edit(cmd, Some(area)));
                }
            }
        });
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.editor.focused {
            self.last_area = EditArea::Editor;
        } else if self.arrange.focused {
            self.last_area = EditArea::Arrange;
        }

        // Top Studio One Slim Toolbar
        egui::TopBottomPanel::top("s1_top_bar")
            .frame(
                Frame::new()
                    .fill(S1Colors::BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                    .inner_margin(Margin::symmetric(6, 3)),
            )
            .show(ctx, |ui| {
                draw_top_bar(
                    ui,
                    &self.session,
                    self.selected_track_id,
                    &mut self.show_inspector,
                    &mut self.show_browser,
                    &mut self.console_narrow,
                    &mut self.console_channel_list,
                    &mut self.console_instruments,
                    &mut self.show_settings,
                    &mut self.lower,
                    !self.undo_stack.is_empty() || self.history_dirty,
                    !self.redo_stack.is_empty(),
                    self.last_area,
                    &mut actions,
                );
            });

        if !was_settings_open && self.show_settings {
            self.devices = AudioEngine::list_devices();
            self.midi_ports = MidiManager::list_input_ports();
        }

        // Bottom Studio One Transport & Panel Switcher Bar
        let plugin_latency_ms = self.plugin_latency_ms();
        egui::TopBottomPanel::bottom("s1_bottom_transport")
            .frame(
                Frame::new()
                    .fill(S1Colors::BG_HEADER)
                    .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                    .inner_margin(Margin::symmetric(8, 4)),
            )
            .show(ctx, |ui| {
                draw_bottom_transport(
                    ui,
                    &mut self.session,
                    &self.engine,
                    plugin_latency_ms,
                    &self.status_message,
                    &mut self.show_browser,
                    &mut self.lower,
                    &mut actions,
                );
            });

        let open_editor_ids: HashSet<InsertId> = self.open_editors.keys().copied().collect();

        // Right Plugin Browser Panel (F5)
        if self.show_browser {
            egui::SidePanel::right("s1_browser")
                .resizable(true)
                .default_width(250.0)
                .min_width(220.0)
                .max_width(360.0)
                .frame(
                    Frame::new()
                        .fill(S1Colors::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                        .inner_margin(Margin::same(8)),
                )
                .show(ctx, |ui| {
                    draw_browser(
                        ui,
                        &self.plugin_cache.plugins,
                        &mut self.browser,
                        self.selected_track_id,
                        &mut self.dragging_plugin,
                        self.scan_rx.is_some(),
                        &mut actions,
                    );
                });
        }

        // Lower zone: Console (F3) or Editor (F2), full width up to the browser
        let meters = self.engine.read_meters();
        let holds = self.update_peak_holds(&meters);
        let allow_drop = !self.show_settings;
        let playhead = self.engine.transport_position();
        match self.lower {
            Some(LowerView::Console) => {
                egui::TopBottomPanel::bottom("s1_console_zone")
                    .resizable(true)
                    .default_height(392.0)
                    .min_height(360.0)
                    .frame(
                        Frame::new()
                            .fill(S1Colors::BG_DEEP)
                            .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                            .inner_margin(Margin::same(0)),
                    )
                    .show(ctx, |ui| {
                        let mut cstate = ConsoleState {
                            selected_track_id: self.selected_track_id,
                            meters: &meters,
                            peak_holds: &holds,
                            open_editor_ids: &open_editor_ids,
                            available_plugins: &self.plugin_cache.plugins,
                            dragging_plugin: &mut self.dragging_plugin,
                            renaming_track: &mut self.renaming_track,
                            narrow_mode: &mut self.console_narrow,
                            show_channel_list: &mut self.console_channel_list,
                            show_instruments: &mut self.console_instruments,
                            allow_drop,
                        };
                        draw_console(ui, &mut self.session, &mut cstate, &mut actions);
                    });
            }
            Some(LowerView::Editor) => {
                egui::TopBottomPanel::bottom("s1_editor_zone")
                    .resizable(true)
                    .default_height(340.0)
                    .min_height(180.0)
                    .frame(
                        Frame::new()
                            .fill(S1Colors::BG_DEEP)
                            .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                            .inner_margin(Margin::same(0)),
                    )
                    .show(ctx, |ui| {
                        draw_piano_roll(
                            ui,
                            &mut self.session,
                            &mut self.editor,
                            &self.engine,
                            playhead,
                            &mut actions,
                        );
                    });
                // Edits in a shared part show up in all its copies
                if let Some(id) = self.editor.clip {
                    self.session.sync_shared(id);
                }
            }
            None => {}
        }

        // Left Inspector Panel (F4)
        if self.show_inspector {
            egui::SidePanel::left("s1_inspector")
                .resizable(true)
                .default_width(196.0)
                .min_width(170.0)
                .max_width(280.0)
                .frame(
                    Frame::new()
                        .fill(S1Colors::BG_PANEL)
                        .stroke(Stroke::new(1.0_f32, S1Colors::BORDER_DARK))
                        .inner_margin(Margin::same(8)),
                )
                .show(ctx, |ui| {
                    draw_inspector(
                        ui,
                        &mut self.session,
                        self.selected_track_id,
                        &open_editor_ids,
                        &self.plugin_cache.plugins,
                        &mut actions,
                    );
                });
        }

        // Center: Arrange view
        let file_hover = ctx.input(|i| !i.raw.hovered_files.is_empty());
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(S1Colors::BG_DEEP)
                    .inner_margin(Margin::same(0)),
            )
            .show(ctx, |ui| {
                draw_arrange(
                    ui,
                    &mut self.session,
                    &mut self.arrange,
                    ArrangeCtx {
                        pool: &self.engine.audio_pool,
                        playhead,
                        playing: self.engine.transport_playing(),
                        selected_track_id: self.selected_track_id,
                        dragging_plugin: &mut self.dragging_plugin,
                        file_hover,
                        allow_drop,
                        recording_from: self.recorder.as_ref().map(|r| r.start),
                        open_editor_ids: &open_editor_ids,
                    },
                    &mut actions,
                );
            });

        // Files dropped from Explorer: audio events where the pointer is
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            let (track_id, beat) = match os_cursor_pos(ctx)
                .or_else(|| ctx.input(|i| i.pointer.latest_pos()))
                .map(|p| self.arrange.drop_target(p))
                .unwrap_or(DropTarget::Outside)
            {
                DropTarget::Track(id, TrackKind::Audio, beat) => (Some(id), beat),
                DropTarget::Track(_, _, beat) | DropTarget::NewTrack(beat) => (None, beat),
                DropTarget::Outside => (None, playhead),
            };
            actions.push(UiAction::ImportAudioFiles {
                paths: dropped,
                track_id,
                beat,
            });
        }

        // Settings Modal
        draw_settings_modal(
            ctx,
            &mut self.show_settings,
            &mut self.session.audio_config,
            &self.devices,
            &self.midi_ports,
            &mut self.plugin_cache,
            &mut self.new_scan_path_input,
            &mut actions,
        );

        // Floating drag-and-drop ghost pill
        if let Some(ref dragged) = self.dragging_plugin {
            if let Some(pos) = ctx.pointer_interact_pos() {
                let painter = ctx.layer_painter(egui::LayerId::new(
                    egui::Order::Tooltip,
                    egui::Id::new("drag_plugin_ghost"),
                ));
                let rect = egui::Rect::from_min_size(
                    pos + egui::vec2(10.0, -10.0),
                    egui::vec2(180.0, 24.0),
                );
                painter.rect(
                    rect,
                    CornerRadius::same(3),
                    Color32::from_rgba_unmultiplied(40, 62, 86, 240),
                    Stroke::new(1.0_f32, S1Colors::ACCENT_BLUE),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("+ {}", dragged.name),
                    FontId::proportional(11.0),
                    Color32::WHITE,
                );
            }
            if ctx.input(|i| i.pointer.any_released()) {
                self.dragging_plugin = None;
            }
        }

        let had_actions = !actions.is_empty();
        self.handle_actions(actions);
        self.follow_selection_arm();
        self.poll_recording();
        let editor_shown = self.lower == Some(LowerView::Editor) && self.editor.clip.is_some();
        self.editor.release_previews(&self.engine, editor_shown);
        if let Some(text) = self.pending_copy_text.take() {
            ctx.copy_text(text);
        }
        let ui_active = had_actions
            || ctx.input(|i| i.pointer.any_down() || i.pointer.any_released() || !i.events.is_empty());
        if ui_active {
            self.engine.sync_session(&self.session);
        }
        let may_have_edited = had_actions
            || ctx.input(|i| {
                i.pointer.any_released()
                    || i.events.iter().any(|e| {
                        !matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_))
                    })
            });
        if may_have_edited {
            self.history_dirty = true;
        }
        // One undo step per finished gesture (not while dragging or typing)
        if self.history_dirty
            && !ctx.input(|i| i.pointer.any_down())
            && !ctx.wants_keyboard_input()
        {
            self.commit_history();
        }

        // Lock-free poll for closed VST3 editor windows
        let closed_ids: Vec<InsertId> = self
            .open_editors
            .iter()
            .filter_map(|(&id, flag)| {
                if flag.load(Ordering::Relaxed) {
                    Some(id)
                } else {
                    None
                }
            })
            .collect();
        for id in closed_ids {
            self.open_editors.remove(&id);
            let inst_opt = self.engine.plugins.lock().get(&id).cloned();
            if let Some(inst_arc) = inst_opt {
                inst_arc.lock().close_editor();
            }
        }
    }
}

/// Mouse position in window points, read from the OS. During a file drag from
/// Explorer the window gets no mouse-move events, so egui's own position is stale.
#[cfg(windows)]
fn os_cursor_pos(ctx: &egui::Context) -> Option<egui::Pos2> {
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
    let mut pt = POINT { x: 0, y: 0 };
    if unsafe { GetCursorPos(&mut pt) } == 0 {
        return None;
    }
    let (inner, native_ppp) =
        ctx.input(|i| (i.viewport().inner_rect, i.viewport().native_pixels_per_point));
    let inner = inner?;
    let ppp = native_ppp.unwrap_or(1.0);
    Some(egui::Pos2::new(
        pt.x as f32 / ppp - inner.min.x,
        pt.y as f32 / ppp - inner.min.y,
    ))
}

#[cfg(not(windows))]
fn os_cursor_pos(_ctx: &egui::Context) -> Option<egui::Pos2> {
    None
}
