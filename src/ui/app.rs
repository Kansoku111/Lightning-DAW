use crate::audio::media::is_audio_file;
use crate::audio::{AudioDeviceLists, AudioEngine, MidiManager};
use crate::model::plugin::{PluginCache, PluginDescriptor};
use crate::model::session::{
    Clip, ClipContent, InsertId, InsertSlot, Session, TrackId, TrackKind, TrackOutputRoute,
    BEATS_PER_BAR,
};
use crate::ui::arrange::{draw_arrange, ArrangeCtx, ArrangeState, DropTarget};
use crate::ui::piano_roll::{draw_piano_roll, EditorState};
use crate::ui::top_bar::toggle_lower;
use crate::ui::LowerView;
use std::path::PathBuf;
use crate::theme::{apply_studio_one_theme, S1Colors};
use crate::ui::browser::draw_browser;
use crate::ui::console::{draw_console, ConsoleState};
use crate::ui::inspector::draw_inspector;
use crate::ui::settings_modal::draw_settings_modal;
use crate::ui::top_bar::{draw_bottom_transport, draw_top_bar};
use crate::model::plugin::PluginCategory;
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
    show_inspector: bool,
    show_browser: bool,
    show_settings: bool,
    console_narrow: bool,
    renaming_track: Option<TrackId>,
    browser: BrowserState,
    arrange: ArrangeState,
    editor: EditorState,
    lower: Option<LowerView>,
    dragging_plugin: Option<PluginDescriptor>,
    new_scan_path_input: String,
    status_message: String,
    scan_rx: Option<Receiver<Vec<PluginDescriptor>>>,
    test_note_off_at: Option<Instant>,
    open_editors: HashMap<InsertId, Arc<AtomicBool>>,
    pending_drops: Vec<Arc<Mutex<Vst3Instance>>>,
    peak_holds: HashMap<TrackId, PeakHoldEntry>,
}

impl LightningDawApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        apply_studio_one_theme(&cc.egui_ctx);

        let plugin_cache = PluginCache::load_from_disk();
        let syncroom_plugin = plugin_cache
            .plugins
            .iter()
            .find(|p| p.is_syncroom())
            .cloned();

        let mut session = Session::new_syncroom_template(syncroom_plugin);
        let mut engine = AudioEngine::new(&session);
        let devices = AudioEngine::list_devices();
        let midi_ports = MidiManager::list_input_ports();
        let mut midi = MidiManager::new();

        if let Some(first_midi) = midi_ports.first() {
            if midi
                .connect(Some(first_midi), engine.midi_tx.clone())
                .is_ok()
            {
                session.audio_config.midi_input_port = Some(first_midi.clone());
            }
        }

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
            renaming_track: None,
            browser: BrowserState::default(),
            arrange: ArrangeState::default(),
            editor: EditorState::default(),
            lower: Some(LowerView::Console),
            dragging_plugin: None,
            new_scan_path_input: String::new(),
            status_message: status,
            scan_rx: None,
            test_note_off_at: None,
            open_editors: HashMap::new(),
            pending_drops: Vec::new(),
            peak_holds: HashMap::new(),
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
            // Optional start-up view flags for layout checks, e.g. "narrow,vendor,instruments"
            app.console_narrow = flags.contains("narrow");
            if flags.contains("vendor") {
                app.browser.sort = crate::ui::BrowserSort::Vendor;
            }
            if flags.contains("type") {
                app.browser.sort = crate::ui::BrowserSort::Type;
            }
            if flags.contains("instruments") {
                app.browser.tab = BrowserTab::Instruments;
            }
        } else {
            app.instantiate_all_session_plugins();
        }
        app.engine.sync_session(&app.session);

        if !ui_only && app.plugin_cache.plugins.is_empty() {
            app.start_background_scan();
        }

        app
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

    fn instantiate_all_session_plugins(&mut self) {
        let sr = self.engine.actual_sample_rate;
        let bs = self.engine.actual_buffer_size as usize;

        let all_inserts: Vec<InsertSlot> = self
            .session
            .tracks
            .iter()
            .chain(std::iter::once(&self.session.master))
            .flat_map(|t| t.inserts.clone())
            .collect();

        for ins in all_inserts {
            if self.engine.plugins.lock().contains_key(&ins.id) {
                continue;
            }
            match Vst3Instance::load(ins.plugin.clone(), sr, bs) {
                Ok(mut inst) => {
                    if let Some(ref hex) = ins.state_hex {
                        inst.load_state_hex(hex);
                    }
                    self.engine
                        .plugins
                        .lock()
                        .insert(ins.id, Arc::new(Mutex::new(inst)));
                    self.engine.notify_plugins_changed();
                }
                Err(e) => {
                    self.status_message = format!("VST3ロード失敗 ({}): {}", ins.plugin.name, e);
                }
            }
        }
    }

    fn capture_all_plugin_states(&mut self) {
        let registry = self.engine.plugins.lock().clone();
        for tr in self
            .session
            .tracks
            .iter_mut()
            .chain(std::iter::once(&mut self.session.master))
        {
            for ins in &mut tr.inserts {
                if let Some(inst_arc) = registry.get(&ins.id) {
                    let inst = inst_arc.lock();
                    ins.state_hex = inst.save_state_hex();
                }
            }
        }
    }

    fn open_plugin_editor(&mut self, track_id: TrackId, insert_id: InsertId) {
        let title = self
            .session
            .find_track(track_id)
            .and_then(|tr| {
                tr.inserts
                    .iter()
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

    fn insert_plugin_on_track(
        &mut self,
        track_id: TrackId,
        plugin: PluginDescriptor,
    ) -> Option<InsertId> {
        self.session.find_track(track_id)?;
        let sr = self.engine.actual_sample_rate;
        let bs = self.engine.actual_buffer_size as usize;
        match Vst3Instance::load(plugin.clone(), sr, bs) {
            Ok(inst) => {
                let ins_id = self.session.alloc_insert_id();
                self.engine
                    .plugins
                    .lock()
                    .insert(ins_id, Arc::new(Mutex::new(inst)));
                self.engine.notify_plugins_changed();
                if let Some(tr) = self.session.find_track_mut(track_id) {
                    tr.inserts.push(InsertSlot {
                        id: ins_id,
                        plugin: plugin.clone(),
                        enabled: true,
                        state_hex: None,
                    });
                    self.status_message = format!("{} を {} に挿入しました", plugin.name, tr.name);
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
            .set_file_name("session.ldaw")
            .save_file()
        {
            match self.session.save_to_file(path) {
                Ok(()) => self.status_message = "セッションを保存しました".to_string(),
                Err(e) => self.status_message = format!("保存エラー: {}", e),
            }
        }
    }

    /// Replaces the current session with a file (keeps the audio settings).
    fn load_session(&mut self, path: PathBuf, instantiate: bool) {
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
                self.arrange.selected_clip = None;
                self.editor.clip = None;
                self.engine.transport_locate(0.0);
                if instantiate {
                    self.instantiate_all_session_plugins();
                }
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
                        TrackKind::SyncroomBus => "SYNCROOM",
                        TrackKind::Master => "Main",
                    };
                    let mut n = 1usize;
                    let default_name = loop {
                        let cand = if kind == TrackKind::SyncroomBus && n == 1 {
                            prefix.to_string()
                        } else {
                            format!("{} {}", prefix, n)
                        };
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
                            removed.inserts.iter().map(|i| i.id).collect();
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
                    let kind = if plugin.is_syncroom() {
                        TrackKind::SyncroomBus
                    } else if plugin.category == PluginCategory::Instrument {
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
                        if let Some(ins) = tr.inserts.iter_mut().find(|i| i.id == insert_id) {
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
                UiAction::QuickSyncroomBridge => {
                    let existing = self
                        .session
                        .tracks
                        .iter()
                        .chain(std::iter::once(&self.session.master))
                        .find_map(|tr| {
                            tr.inserts
                                .iter()
                                .find(|i| i.plugin.is_syncroom())
                                .map(|i| (tr.id, i.id))
                        });

                    if let Some((tid, iid)) = existing {
                        self.selected_track_id = tid;
                        self.open_plugin_editor(tid, iid);
                    } else if let Some(sr_desc) = self
                        .plugin_cache
                        .plugins
                        .iter()
                        .find(|p| p.is_syncroom())
                        .cloned()
                    {
                        let sr_bus_id = if let Some(tr) = self
                            .session
                            .tracks
                            .iter()
                            .find(|t| t.kind == TrackKind::SyncroomBus)
                        {
                            tr.id
                        } else {
                            let tr = self
                                .session
                                .create_track("SYNCROOM", TrackKind::SyncroomBus);
                            let id = tr.id;
                            self.session.tracks.push(tr);
                            id
                        };
                        self.selected_track_id = sr_bus_id;
                        if let Some(iid) = self.insert_plugin_on_track(sr_bus_id, sr_desc) {
                            self.open_plugin_editor(sr_bus_id, iid);
                        }
                    } else {
                        self.status_message =
                            "SYNCROOM VST3 が未検出です。「VST3 スキャン」を実行してください。"
                                .to_string();
                    }
                }
                UiAction::NewSyncroomTemplate => {
                    let keep_audio_cfg = self.session.audio_config.clone();
                    let sr = self
                        .plugin_cache
                        .plugins
                        .iter()
                        .find(|p| p.is_syncroom())
                        .cloned();
                    self.session = Session::new_syncroom_template(sr);
                    self.session.audio_config = keep_audio_cfg;
                    self.engine.sync_session(&self.session);
                    self.retire_all_plugins();
                    self.test_note_off_at = None;
                    self.selected_track_id =
                        self.session.tracks.first().map(|t| t.id).unwrap_or(0);
                    self.instantiate_all_session_plugins();
                    self.status_message = "SYNCROOM テンプレートを作成しました".to_string();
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
                        if let Some(tr) = self.session.find_track_mut(tid) {
                            tr.clips.push(copy);
                        }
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
                UiAction::RescanPlugins => {
                    self.start_background_scan();
                }
                UiAction::ToggleAudioEngine => {
                    if self.engine.is_running() {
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
                    let prev_sr = self.engine.actual_sample_rate;
                    self.devices = AudioEngine::list_devices();
                    self.midi_ports = MidiManager::list_input_ports();
                    let midi_res = self.midi.connect(
                        self.session.audio_config.midi_input_port.as_deref(),
                        self.engine.midi_tx.clone(),
                    );
                    match self.engine.start(&self.session.audio_config) {
                        Ok(()) => {
                            let new_sr = self.engine.actual_sample_rate;
                            if new_sr != prev_sr {
                                let bs = self.engine.actual_buffer_size as usize;
                                let reg = self.engine.plugins.lock().clone();
                                for inst_arc in reg.values() {
                                    inst_arc.lock().reconfigure(new_sr, bs);
                                }
                            }
                            let midi_info = match midi_res {
                                Ok(Some(p)) => format!(" / MIDI: {}", p),
                                Ok(None) => String::new(),
                                Err(e) => format!(" / MIDI Err: {}", e),
                            };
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
                    let has_sr = found.iter().any(|p| p.is_syncroom());
                    self.plugin_cache.plugins = found;
                    self.plugin_cache.save_to_disk();
                    self.scan_rx = None;
                    self.status_message = if has_sr {
                        format!("VST3 スキャン完了: {} 個検出 (SYNCROOM 検出済み!)", count)
                    } else {
                        format!("VST3 スキャン完了: {} 個検出", count)
                    };
                }
                Err(TryRecvError::Disconnected) => {
                    self.scan_rx = None;
                    self.status_message =
                        "VST3 スキャンが中断されました。再度お試しください。".to_string();
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let mut actions = Vec::new();
        let typing = ctx.wants_keyboard_input();
        ctx.input(|i| {
            if !typing {
                if i.key_pressed(egui::Key::F4) {
                    self.show_inspector = !self.show_inspector;
                }
                if i.key_pressed(egui::Key::F5) {
                    self.show_browser = !self.show_browser;
                }
                // Studio One: F2 = Edit, F3 = Mix
                if i.key_pressed(egui::Key::F2) {
                    toggle_lower(&mut self.lower, LowerView::Editor);
                }
                if i.key_pressed(egui::Key::F3) {
                    toggle_lower(&mut self.lower, LowerView::Console);
                }
                if i.modifiers.is_none() {
                    if i.key_pressed(egui::Key::Space) {
                        self.engine.transport_toggle();
                    }
                    if i.key_pressed(egui::Key::Home) {
                        self.engine.transport_locate(0.0);
                    }
                    if i.key_pressed(egui::Key::Slash) {
                        self.session.loop_enabled = !self.session.loop_enabled;
                    }
                }
                // Studio One: F6 = Instruments, F7 = Effects
                if i.key_pressed(egui::Key::F6) {
                    self.show_browser = true;
                    self.browser.tab = BrowserTab::Instruments;
                }
                if i.key_pressed(egui::Key::F7) {
                    self.show_browser = true;
                    self.browser.tab = BrowserTab::Effects;
                }
            }
            if !typing && i.modifiers.is_none() {
                // Studio One: M / S / R / U act on the selected channel, arrows move the selection
                let sel = self.selected_track_id;
                if let Some(tr) = self.session.find_track_mut(sel) {
                    let is_master = tr.kind == TrackKind::Master;
                    let is_source = matches!(tr.kind, TrackKind::Audio | TrackKind::Instrument);
                    if i.key_pressed(egui::Key::M) {
                        tr.mute = !tr.mute;
                    }
                    if i.key_pressed(egui::Key::S) && !is_master {
                        tr.solo = !tr.solo;
                    }
                    if i.key_pressed(egui::Key::R) && is_source {
                        tr.arm = !tr.arm;
                    }
                    if i.key_pressed(egui::Key::U) && is_source {
                        tr.monitor = !tr.monitor;
                    }
                }
                let step = i.key_pressed(egui::Key::ArrowRight) as isize
                    - i.key_pressed(egui::Key::ArrowLeft) as isize;
                if step != 0 {
                    let mut order: Vec<TrackId> = self.session.tracks.iter().map(|t| t.id).collect();
                    order.push(0);
                    if let Some(pos) = order.iter().position(|id| *id == sel) {
                        let next = (pos as isize + step).clamp(0, order.len() as isize - 1);
                        self.selected_track_id = order[next as usize];
                    }
                }
            }
            if i.modifiers.ctrl && i.key_pressed(egui::Key::S) {
                actions.push(UiAction::SaveSession);
            }
        });

        let was_settings_open = self.show_settings;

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
                    &mut self.show_settings,
                    &mut self.lower,
                    &mut actions,
                );
            });

        if !was_settings_open && self.show_settings {
            self.devices = AudioEngine::list_devices();
            self.midi_ports = MidiManager::list_input_ports();
        }

        // Bottom Studio One Transport & Panel Switcher Bar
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
        let ui_active = had_actions
            || ctx.input(|i| i.pointer.any_down() || i.pointer.any_released() || !i.events.is_empty());
        if ui_active {
            self.engine.sync_session(&self.session);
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
