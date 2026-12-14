use crate::audio::bounce::{mix_events, save_new_audio};
use crate::audio::media::is_audio_file;
use crate::model::automation::ParamTarget;
use crate::audio::{AudioDeviceLists, AudioEngine, MidiManager, RetroEvent};
use crate::model::plugin::{PluginCache, PluginDescriptor};
use crate::model::plugin_defaults::PluginDefaults;
use crate::model::prefs::Prefs;
use crate::model::range::extent;
use crate::model::ripple::Origin;
use crate::model::session::{
    AudioInputRoute, Clip, ClipContent, ClipId, InsertId, InsertSlot, Session, TrackId, TrackKind,
    TrackOutputRoute, BEATS_PER_BAR,
};
use crate::ui::arrange::{draw_arrange, ArrangeCtx, ArrangeState, DropTarget};
use crate::ui::piano_roll::EditorState;
use crate::ui::pad_tabs::draw_pad_tabs;
use crate::ui::prompt::{draw_prompt, Prompt, PromptKind};
use crate::ui::selection::Selection;
use crate::ui::event_fx::draw_event_fx;
use crate::ui::export::{ExportDialog, ExportSettings};
use crate::ui::mixer_windows::ScenesWindow;
use crate::model::pattern::Pattern;
use crate::model::song::kind_name;
use crate::model::songs_folder::{gather_media, relink_media, song_path, unsaved_folder};
use crate::ui::song_windows::{Leave, SongWindow};
use crate::ui::command::NavMode;
use crate::audio::recorder::{retro_parts, Recorder};
use crate::ui::qwerty::Qwerty;
use crate::ui::record_panel::{draw_record_panel, free_space, ArmedTrack};
use crate::ui::{EditArea, EditCmd, LowerView, Tool};
use std::path::{Path, PathBuf};
use crate::theme::{set_look, S1Colors, CARD_R};
use crate::ui::browser::{draw_browser, BrowserCtx};
use crate::ui::finder::{draw_finder, Finder};
use crate::ui::settings_modal::draw_settings_modal;
use crate::ui::top_bar::{draw_bottom_transport, draw_top_bar};
use crate::model::plugin::PluginCategory;
use crate::ui::{BrowserState, BrowserTab, UiAction};
use crate::vst3_host::editor_window::{self, EditorSpec, EditorWindow, Tab, TabClick};
use crate::vst3_host::{scan_plugins, MidiEvent, PluginInstance, ScanResult};
use crossbeam_channel::{bounded, Receiver, TryRecvError};
use egui::{Color32, FontId, Frame, Margin, Stroke};
use parking_lot::Mutex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

mod automation;
mod commands;
mod events;
mod melodyne;
mod mixer;
#[cfg(all(test, windows))]
mod plugin_tab_tests;
mod render;
mod song;
#[cfg(test)]
mod song_tests;
mod views;

use views::{Activity, Float, Levels};

/// What to put back when the Listen tool lets go.
struct Listening {
    solos: Vec<(TrackId, bool)>,
    position: f64,
}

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
    clip_clipboard: Vec<(TrackId, Clip)>,
    /// Where the clipboard was copied from (a range can start before its events)
    clip_clipboard_at: f64,
    /// The mouse tool
    tool: Tool,
    listening: Option<Listening>,
    /// Selected tracks; `selected_track_id` is the current one among them
    track_sel: Selection<TrackId>,
    /// Modifier keys held this frame (Ctrl / Shift click)
    modifiers: egui::Modifiers,
    /// Event selection the loop range last followed
    loop_selection: Vec<ClipId>,
    updates: crate::ui::updates::Updates,
    send_update: crossbeam_channel::Sender<tempfile::NamedTempFile>,
    quit_requested: bool,
    /// Unsaved changes were answered: the window may close
    quit_confirmed: bool,
    /// The first frame already asked the OS to maximize the window
    maximize_sent: bool,
    /// Mouse position in the window, for commands that act where the pointer is
    pointer: Option<egui::Pos2>,
    /// Where playback started (Return to Start on Stop)
    play_origin: f64,
    prompt: Option<Prompt>,
    recorder: Option<Recorder>,
    /// Notes played without recording, for Retrospective Record
    retro: Vec<RetroEvent>,
    /// The QWERTY keyboard while it is open
    qwerty: Option<Qwerty>,
    record_panel: bool,
    /// Free disk space for recordings, and when it was last read
    disk_free: Option<(Instant, Option<u64>)>,
    /// Whether the window had the keyboard last frame
    had_focus: bool,
    dragging_plugin: Option<PluginDescriptor>,
    new_scan_path_input: String,
    status_message: String,
    scan_rx: Option<Receiver<ScanResult>>,
    /// The running scan is the startup check: report only what changed.
    scan_quiet: bool,
    test_note_off_at: Option<Instant>,
    /// Next attempt to reconnect a lost audio device
    audio_retry_at: Option<Instant>,
    /// The output that dropped off, and since when
    audio_lost: Option<(String, Instant)>,
    /// One selected editor per window. Only these count for presets, F12 and the mixer.
    open_editors: HashMap<InsertId, Arc<EditorWindow>>,
    /// Previously visited tabs, still attached but hidden in the same frame.
    parked_editors: HashMap<InsertId, Arc<EditorWindow>>,
    effect_picker: Option<EffectPicker>,
    pending_drops: Vec<Arc<Mutex<PluginInstance>>>,
    /// Settings of the app (browser folders, audio device)
    prefs: Prefs,
    /// Why the audio device could not be opened, until dismissed
    audio_alert: Option<String>,
    /// An audio file being dragged out of the browser
    dragging_file: Option<PathBuf>,
    finder: Option<Finder>,
    editor_float: Float,
    console_float: Float,
    /// F12: floating windows are out of the way
    floating_hidden: bool,
    /// Browser and lower zone as Shift+F12 hid them
    hidden_views: Option<(bool, Option<LowerView>)>,
    fullscreen_requested: bool,
    visibility_undo: Vec<Vec<TrackId>>,
    visibility_redo: Vec<Vec<TrackId>>,
    /// Channel the console should scroll to
    console_reveal: Option<TrackId>,
    browser_rect: Option<egui::Rect>,
    lower_rect: Option<egui::Rect>,
    /// Mouse position inside the detached windows
    editor_pointer: Option<egui::Pos2>,
    console_pointer: Option<egui::Pos2>,
    detached_typing: bool,
    /// Session plugins wait for retired instances to be released first
    instantiate_pending: bool,
    /// The export window while it is open
    export: Option<ExportDialog>,
    /// Last choices for each export command in this song
    export_memory: [Option<ExportSettings>; 4],
    /// A render in progress (exporting, bouncing)
    render_job: Option<render::RenderJob>,
    /// Event whose Event FX window is open
    event_fx: Option<ClipId>,
    /// Event FX the plugins were last brought in line with
    event_fx_ids: Vec<InsertId>,
    peak_holds: HashMap<TrackId, PeakHoldEntry>,
    automation: automation::Automation,
    /// The Channel Editor window is open
    channel_editor: bool,
    /// The scenes window while it is open
    scenes: Option<ScenesWindow>,
    /// Pages the console should move by
    console_page: i32,
    /// Fader levels from when the mouse went down, for grouped faders
    group_held: HashMap<TrackId, f32>,
    /// The plugin window the running key came from (0: our own windows)
    key_window: isize,
    /// The preset file each plugin was last set from
    preset_at: HashMap<InsertId, PathBuf>,
    /// What plugins start with when they are added
    defaults: PluginDefaults,
    /// A window of the song as a whole (add tracks, setup, import, closing)
    song_window: Option<SongWindow>,
    /// The song as it was last saved or opened, to know about unsaved changes
    saved: String,
    /// The scratch pad shown or filled last: the next copy goes there
    last_pad: Option<u32>,
    /// Latency (samples) of each live plugin and the flag it raises when that changes
    plugin_latency: HashMap<InsertId, (u32, Arc<AtomicBool>)>,
    melodyne: melodyne::MelodyneHost,
    /// The look last applied, to notice changes in the prefs
    look: crate::theme::Look,
}

struct EffectPicker {
    from: InsertId,
    anchor_px: egui::Pos2,
    fresh: bool,
}

impl LightningDawApp {
    /// Build the in-memory state before connecting devices or opening a song.
    fn initial_state(
        prefs: Prefs,
        plugin_cache: PluginCache,
        defaults: PluginDefaults,
        ui_only: bool,
        send_update: crossbeam_channel::Sender<tempfile::NamedTempFile>,
    ) -> Self {
        let mut session = Session::new_song();
        if let Some(audio) = &prefs.audio {
            session.audio_config = audio.clone();
        }
        let mut app = Self {
            selected_track_id: session.tracks.first().map(|t| t.id).unwrap_or(0),
            arm_follows: (None, None),
            engine: AudioEngine::new(&session),
            session,
            midi: MidiManager::new(),
            devices: AudioDeviceLists::default(),
            midi_ports: Vec::new(),
            plugin_cache,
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
            clip_clipboard: Vec::new(),
            clip_clipboard_at: 0.0,
            tool: Tool::default(),
            listening: None,
            track_sel: Selection::default(),
            modifiers: egui::Modifiers::NONE,
            loop_selection: Vec::new(),
            updates: Default::default(),
            send_update,
            quit_requested: false,
            quit_confirmed: false,
            maximize_sent: false,
            pointer: None,
            play_origin: 0.0,
            prompt: None,
            recorder: None,
            retro: Vec::new(),
            qwerty: None,
            record_panel: false,
            disk_free: None,
            had_focus: false,
            dragging_plugin: None,
            new_scan_path_input: String::new(),
            status_message: String::new(),
            scan_rx: None,
            scan_quiet: false,
            test_note_off_at: None,
            audio_retry_at: None,
            audio_lost: None,
            open_editors: HashMap::new(),
            parked_editors: HashMap::new(),
            effect_picker: None,
            pending_drops: Vec::new(),
            audio_alert: None,
            dragging_file: None,
            finder: None,
            editor_float: Float::default(),
            console_float: Float::default(),
            floating_hidden: false,
            hidden_views: None,
            fullscreen_requested: false,
            visibility_undo: Vec::new(),
            visibility_redo: Vec::new(),
            console_reveal: None,
            browser_rect: None,
            lower_rect: None,
            editor_pointer: None,
            console_pointer: None,
            detached_typing: false,
            instantiate_pending: false,
            export: None,
            export_memory: Default::default(),
            render_job: None,
            event_fx: None,
            event_fx_ids: Vec::new(),
            peak_holds: HashMap::new(),
            automation: Default::default(),
            channel_editor: false,
            scenes: None,
            console_page: 0,
            group_held: HashMap::new(),
            key_window: 0,
            preset_at: HashMap::new(),
            defaults,
            song_window: None,
            saved: String::new(),
            last_pad: None,
            plugin_latency: HashMap::new(),
            melodyne: Default::default(),
            look: prefs.look(),
            prefs,
        };
        app.editor.note_colors = app.prefs.note_colors;
        app.editor.pen.velocity = app.prefs.pen_velocity;
        app
    }

    pub fn new(
        cc: &eframe::CreationContext<'_>,
        send_update: crossbeam_channel::Sender<tempfile::NamedTempFile>,
    ) -> Self {
        // Ctrl++ / Ctrl+- zoom the timeline, not the whole window
        cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let ctx = cc.egui_ctx.clone();
        editor_window::set_tab_waker(move || ctx.request_repaint_of(egui::ViewportId::ROOT));

        let plugin_cache = PluginCache::load_from_disk();

        let prefs = Prefs::load();
        // UI-only mode for layout work: no audio device, no plugin loading, no auto scan.
        let ui_only = std::env::var_os("LIGHTNING_DAW_UI_ONLY").is_some();
        let mut app = Self::initial_state(
            prefs, plugin_cache, PluginDefaults::of_app(), ui_only, send_update,
        );
        set_look(&cc.egui_ctx, &app.look);
        app.devices = AudioEngine::list_devices();
        app.midi_ports = MidiManager::list_input_ports();
        app.midi.connect(app.session.audio_config.midi_input_port.as_deref(), &app.engine.midi_tx);
        app.status_message = if ui_only {
            "UI only".to_string()
        } else {
            match app.engine.start(&app.session.audio_config) {
                Ok(()) => format!(
                    "Ready · {} ({} Hz)",
                    app.engine.active_output_name, app.engine.actual_sample_rate
                ),
                Err(e) => format!("Audio 未起動: {}", e),
            }
        };

        // A session file given on the command line (e.g. opened from Explorer)
        if let Some(path) = std::env::args_os()
            .nth(1)
            .map(PathBuf::from)
            .filter(|p| {
                p.extension()
                    .is_some_and(|e| song::SONG_FILES.iter().any(|k| e.eq_ignore_ascii_case(k)))
            })
        {
            app.load_session(path, false);
        }

        if let Ok(flags) = std::env::var("LIGHTNING_DAW_UI_ONLY") {
            if flags.contains("editor") {
                let first_part = app
                    .session
                    .tracks
                    .iter()
                    .flat_map(|t| t.clips.iter().map(move |c| (t.id, c)))
                    .find(|(_, c)| c.is_midi())
                    .map(|(t, c)| (t, c.clone()));
                if let Some((t, c)) = first_part {
                    app.editor.open(t, &c);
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
            if flags.contains("favorites") {
                app.browser.tab = BrowserTab::Favorites;
            }
            app.show_settings = flags.contains("settings");
        } else {
            app.instantiate_all_session_plugins();
        }
        app.engine.sync_session(&app.session);

        if !ui_only {
            app.start_startup_scan();
            app.updates.start();
        }

        app.reset_history();
        app.mark_saved();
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
        self.visibility_undo.clear();
        self.visibility_redo.clear();
    }

    /// Records the finished change (if any) as one undo step.
    fn commit_history(&mut self) {
        // Settings are not edits: bring them into the last step before comparing
        if self.committed.keep_settings(&self.session) {
            self.committed_json = serde_json::to_string(&self.committed).unwrap_or_default();
        }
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
            .all_slots()
            .filter(|i| i.deactivated)
            .filter_map(|i| i.state_hex.clone().map(|h| (i.id, h)))
            .collect();
        for slot in snap.all_slots_mut() {
            if let Some(h) = kept.get(&slot.id) {
                slot.state_hex = Some(h.clone());
            }
        }
        snap.file_path = self.session.file_path.clone();
        snap.audio_config = self.session.audio_config.clone();
        snap.keep_settings(&self.session);
        self.automation.reset();
        self.engine.held_params.clear();
        let grid_before = self.session.quantize.grid();
        self.session = snap;
        self.editor
            .follow_restored_grid(grid_before, self.session.quantize.grid());
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.session).unwrap_or_default();

        self.match_plugins_to_song();
        if self.session.find_track(self.selected_track_id).is_none() {
            self.selected_track_id = self.first_visible_track();
        }
    }

    /// Hands the song to the engine, then unloads and loads plugins until they are
    /// the ones it asks for.
    fn match_plugins_to_song(&mut self) {
        let wanted: HashSet<InsertId> = self
            .session
            .all_slots()
            .filter(|i| !i.deactivated)
            .map(|i| i.id)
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
        self.keep_states(&stale);
        self.retire_plugins(&stale);
        self.instantiate_all_session_plugins();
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
        self.status_message = "プラグインをスキャン中...".to_string();

        std::thread::spawn(move || {
            let _ = tx.send(scan_plugins(&paths, &[], &[]));
        });
    }

    /// At startup, pick up plugins installed (or removed) since the last scan
    /// without reloading the ones already known.
    fn start_startup_scan(&mut self) {
        if self.plugin_cache.plugins.is_empty() {
            self.start_background_scan();
            return;
        }
        let paths = self.plugin_cache.scan_paths.clone();
        let cached = self.plugin_cache.plugins.clone();
        let failed = self.plugin_cache.failed.clone();
        let (tx, rx) = bounded(1);
        self.scan_rx = Some(rx);
        self.scan_quiet = true;
        std::thread::spawn(move || {
            let _ = tx.send(scan_plugins(&paths, &cached, &failed));
        });
    }

    /// Plugin settings are not edits: what is about to be unloaded leaves its live
    /// settings in the song and in every undo and redo step that holds it, so
    /// whatever brings it back finds them. Call before `retire_plugins`, except
    /// when the song is replaced (its ids mean other plugins in the next one).
    fn keep_states(&mut self, ids: &[InsertId]) {
        let states: HashMap<InsertId, (String, String)> = ids
            .iter()
            .filter_map(|&id| {
                let plugin = self.engine.plugins.lock().get(&id).cloned()?;
                let plugin = plugin.lock();
                let state = plugin.save_state_hex()?;
                Some((id, (plugin.descriptor().cid_hex.clone(), state)))
            })
            .collect();
        if states.is_empty() {
            return;
        }
        let history = self.undo_stack.iter_mut().chain(&mut self.redo_stack);
        for song in history.chain([&mut self.committed, &mut self.session]) {
            song.keep_plugin_states(&states);
        }
        self.committed_json = serde_json::to_string(&self.committed).unwrap_or_default();
    }

    fn retire_plugins(&mut self, ids: &[InsertId]) {
        if ids.is_empty() {
            return;
        }
        // Detach all children of a retiring frame before unregistering any
        // plugins. A hidden tab going away only releases that one child.
        for &id in ids {
            self.close_plugin_editor(id);
        }
        let mut removed = Vec::with_capacity(ids.len());
        {
            let mut reg = self.engine.plugins.lock();
            for id in ids {
                self.plugin_latency.remove(id);
                self.automation.touches.remove(id);
                self.preset_at.remove(id);
                if let Some(arc) = reg.remove(id) {
                    removed.push(arc);
                }
            }
        }
        self.pending_drops.extend(removed);
        self.engine.notify_plugins_changed();
    }

    fn retire_all_plugins(&mut self) {
        let all_ids: Vec<InsertId> = self.engine.plugins.lock().keys().copied().collect();
        self.retire_plugins(&all_ids);
    }

    fn drain_pending_drops(&mut self) {
        self.engine.drop_retired();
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
            .all_slots()
            .filter(|i| !i.deactivated)
            .cloned()
            .collect();

        for ins in all_inserts {
            if self.engine.plugins.lock().contains_key(&ins.id) {
                continue;
            }
            match PluginInstance::load(ins.plugin.clone(), sr, bs) {
                Ok(mut inst) => {
                    if let Some(ref hex) = ins.state_hex {
                        inst.load_state_hex(hex);
                        inst.refresh_latency();
                    }
                    self.register_plugin(ins.id, inst);
                }
                Err(e) => {
                    self.status_message = format!("プラグインを読み込めません ({}): {}", ins.plugin.name, e);
                }
            }
        }
    }

    fn capture_all_plugin_states(&mut self) {
        // Finish the pending undo step first; the plugin state itself is not an edit
        self.commit_history();
        let registry = self.engine.plugins.lock().clone();
        let capture = |ins: &mut InsertSlot| {
            if let Some(inst_arc) = registry.get(&ins.id) {
                ins.state_hex = inst_arc.lock().save_state_hex();
            }
        };
        self.session.all_slots_mut().for_each(capture);
        // Events waiting in a layer keep what their effects were set to
        for track in &mut self.session.tracks {
            track
                .layers
                .iter_mut()
                .flat_map(|l| l.clips.iter_mut())
                .flat_map(|c| c.fx.iter_mut())
                .for_each(capture);
        }
        self.capture_melodyne();
        self.committed = self.session.clone();
        self.committed_json = serde_json::to_string(&self.session).unwrap_or_default();
    }

    fn open_plugin_editor(&mut self, id: InsertId) {
        self.set_floating_hidden(false);
        if let Some(window) = self.open_editors.get(&id).filter(|w| !w.is_closed()) {
            window.bring_to_front();
            return;
        }
        // An explicit open from the mixer is a separate window, not a tab
        // click. Release any hidden editor before opening it independently.
        self.close_plugin_editor(id);
        let (name, title) = self.editor_labels(id);
        if let Some(window) = self.attach_plugin_editor(id, &title, None) {
            self.status_message = format!("エディタを開きました: {name}");
            self.open_editors.insert(id, window);
        }
    }

    fn attach_plugin_editor(
        &mut self,
        id: InsertId,
        title: &str,
        sibling: Option<&EditorWindow>,
    ) -> Option<Arc<EditorWindow>> {
        let instance = self.engine.plugins.lock().get(&id).cloned()?;
        let spec = EditorSpec { title, tabs: self.session.slot_rack(id).is_some(), at: None };
        match PluginInstance::open_editor(&instance, &spec, sibling) {
            Ok(window) => Some(window),
            Err(e) => {
                self.status_message = format!("エディタ表示エラー: {}", e);
                None
            }
        }
    }

    fn editor_labels(&self, id: InsertId) -> (String, String) {
        let name = self.session.all_slots()
            .find(|i| i.id == id)
            .map(|i| i.plugin.name.clone())
            .unwrap_or_else(|| "Plugin Editor".to_string());
        let title = match self.session.slot_owner(id) {
            Some(owner) => format!("{name} — {owner} | Lightning DAW"),
            None => format!("{name} | Lightning DAW"),
        };
        (name, title)
    }

    /// Opens a newly added plugin in front, reusing its rack's window when one is open.
    fn show_added_plugin(&mut self, insert_id: InsertId) {
        if let Some((from, hwnd)) = self.open_rack_window(insert_id) {
            if self.switch_plugin_editor(from, insert_id, hwnd) {
                if let Some(window) = self.open_editors.get(&insert_id) {
                    window.bring_to_front();
                }
                return;
            }
        }
        self.open_plugin_editor(insert_id);
    }

    /// An open, non-closed editor window belonging to another plugin in the same rack.
    fn open_rack_window(&self, insert_id: InsertId) -> Option<(InsertId, isize)> {
        let rack = self.session.slot_rack(insert_id)?;
        find_open_rack_window(rack, insert_id, |id| {
            let window = self.open_editors.get(&id)?;
            (!window.is_closed()).then(|| window.hwnd())
        })
    }

    /// Keep the old tab visible until the next one is ready. Once visited,
    /// neither plugin needs to be locked or reattached to switch between them.
    /// Returns false if the source window is no longer available.
    fn switch_plugin_editor(&mut self, from: InsertId, to: InsertId, hwnd: isize) -> bool {
        self.set_floating_hidden(false);
        let Some(current) = self.open_editors.get(&from).cloned() else {
            return false;
        };
        if current.hwnd() != hwnd || current.is_closed() {
            return false;
        }
        let Some(slot) = self.session.slot_rack(from).and_then(|r| r.iter().find(|s| s.id == to)) else {
            return false;
        };
        if from == to || slot.deactivated {
            return true;
        }
        if let Some(other) = self.open_editors.get(&to).filter(|w| !w.is_closed()) {
            // Already selected in a separate window: keep the existing behaviour.
            other.bring_to_front();
            self.close_plugin_editor(from);
            return true;
        }
        let (name, title) = self.editor_labels(to);
        let next = if self.parked_editors.get(&to).is_some_and(|w| w.hwnd() == hwnd) {
            self.parked_editors.remove(&to).unwrap()
        } else {
            // A plugin may have been parked in another window of this rack.
            self.close_plugin_editor(to);
            let Some(window) = self.attach_plugin_editor(to, &title, Some(&current)) else {
                return true;
            };
            window
        };
        next.show_tab(&title);
        self.status_message = format!("エディタを開きました: {name}");
        self.open_editors.remove(&from);
        self.parked_editors.insert(from, current);
        self.open_editors.insert(to, next);
        self.sync_editor_tabs();
        true
    }

    /// Clicks on the rack tabs above plugin windows: the dot turns a plugin on
    /// or off, the name shows that plugin in place of the one shown.
    fn take_tab_clicks(&mut self, actions: &mut Vec<UiAction>) {
        for (hwnd, click) in editor_window::take_tab_clicks() {
            let Some(from) = self
                .open_editors
                .iter()
                .find_map(|(&id, w)| (w.hwnd() == hwnd && !w.is_closed()).then_some(id))
            else {
                continue;
            };
            match click {
                TabClick::Power(insert_id) => {
                    let Some(slot) = self.session.all_slots().find(|i| i.id == insert_id) else {
                        continue;
                    };
                    actions.push(if slot.deactivated {
                        UiAction::ToggleInsertActive { insert_id }
                    } else {
                        UiAction::ToggleInsertBypass { insert_id }
                    });
                }
                TabClick::Add { x, y } => {
                    self.effect_picker = Some(EffectPicker {
                        from,
                        anchor_px: egui::pos2(x as f32, y as f32),
                        fresh: true,
                    });
                }
                TabClick::Move { id, target } => {
                    let Some(rack) = self.session.slot_rack(from) else { continue };
                    let index = |id| rack.iter().position(|slot| slot.id == id);
                    if let (Some(src), Some(dst)) = (index(id), index(target)) {
                        actions.push(UiAction::MoveInsert {
                            insert_id: id,
                            delta: dst as isize - src as isize,
                        });
                    }
                }
                TabClick::Show(to) => {
                    self.switch_plugin_editor(from, to, hwnd);
                }
                TabClick::SaveDefault(insert_id) => self.save_plugin_default(insert_id),
                TabClick::ResetDefault(insert_id) => self.reset_plugin_default(insert_id),
                TabClick::Delete(insert_id) => {
                    // The window shown loses its plugin: the neighbour takes it
                    // over first. With none to show, removing closes it.
                    if insert_id == from {
                        if let Some(to) = self.neighbour_of(insert_id) {
                            self.switch_plugin_editor(from, to, hwnd);
                        }
                    }
                    actions.push(UiAction::RemoveInsert { insert_id });
                }
            }
        }
    }

    fn draw_effect_picker(&mut self, ctx: &egui::Context, actions: &mut Vec<UiAction>) {
        let Some(mut picker) = self.effect_picker.take() else { return };
        if self.floating_hidden || !self.open_editors.contains_key(&picker.from) {
            return;
        }
        let window = egui::ViewportBuilder::default()
            .with_title("エフェクトを追加")
            .with_decorations(false)
            .with_taskbar(false)
            .with_resizable(false)
            .with_active(true)
            .with_inner_size(editor_window::PICKER_SIZE)
            .with_position(picker.anchor_px / ctx.pixels_per_point());
        let mut close = false;
        let mut picked = None;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("tab_fx"), window, |ctx, _| {
            if std::mem::take(&mut picker.fresh) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            close = ctx.input(|i| {
                i.viewport().close_requested()
                    || i.key_pressed(egui::Key::Escape)
                    || i.events.contains(&egui::Event::WindowFocused(false))
            });
            egui::CentralPanel::default().show(ctx, |ui| {
                picked = crate::ui::plugin_pick_menu(
                    ui, &self.plugin_cache.plugins, crate::ui::PickKind::Effects,
                );
            });
        });
        if let Some(plugin) = picked {
            if let Some(action) = self.add_to_rack(picker.from, plugin) {
                actions.push(action);
            }
        } else if !close {
            self.effect_picker = Some(picker);
        }
    }

    // The selected channel may have changed while the plugin stayed open.
    fn add_to_rack(&self, from: InsertId, plugin: PluginDescriptor) -> Option<UiAction> {
        for track in self.session.tracks.iter().chain(std::iter::once(&self.session.master)) {
            if track.inserts.iter().any(|s| s.id == from) {
                return Some(UiAction::InsertPlugin { track_id: track.id, plugin });
            }
            if let Some(c) = track.clips.iter().find(|c| c.fx.iter().any(|s| s.id == from)) {
                return Some(UiAction::InsertEventFx { clip: c.id, plugin });
            }
        }
        None
    }

    fn neighbour_of(&self, insert_id: InsertId) -> Option<InsertId> {
        let rack = self.session.slot_rack(insert_id)?;
        let plugins = self.engine.plugins.lock();
        neighbour_tab(rack, insert_id, |slot| {
            !slot.deactivated && plugins.contains_key(&slot.id)
        })
    }

    fn save_plugin_default(&mut self, insert_id: InsertId) {
        let Some(slot) = self.session.all_slots().find(|i| i.id == insert_id).cloned() else {
            return;
        };
        // A deactivated plugin's settings are the ones the song holds
        let inst = self.engine.plugins.lock().get(&insert_id).cloned();
        let state = match inst {
            Some(inst) => inst.lock().save_state_hex(),
            None => slot.state_hex,
        };
        let saved = state
            .ok_or_else(|| "設定を読み取れません".to_string())
            .and_then(|state| self.defaults.save(&slot.plugin, &state));
        self.status_message = match saved {
            Ok(()) => format!("{} のデフォルトを保存しました", slot.plugin.name),
            Err(e) => format!("デフォルトを保存できません ({}): {}", slot.plugin.name, e),
        };
        self.sync_editor_tabs();
    }

    fn reset_plugin_default(&mut self, insert_id: InsertId) {
        let Some(slot) = self.session.all_slots().find(|i| i.id == insert_id) else {
            return;
        };
        let name = &slot.plugin.name;
        self.status_message = match self.defaults.reset(&slot.plugin) {
            Ok(true) => format!("{name} のデフォルトをリセットしました"),
            Ok(false) => format!("{name} のデフォルトはありません"),
            Err(e) => format!("デフォルトをリセットできません ({name}): {e}"),
        };
        self.sync_editor_tabs();
    }

    /// Closing a frame releases every editor it owns. Removing a parked
    /// plugin must not close the selected one (or any other frame).
    fn close_plugin_editor(&mut self, id: InsertId) {
        if let Some(window) = self.open_editors.remove(&id) {
            let parked: Vec<_> = self.parked_editors
                .iter()
                .filter_map(|(&other, w)| (w.hwnd() == window.hwnd()).then_some(other))
                .collect();
            for other in parked {
                self.close_plugin_editor(other);
            }
        } else if self.parked_editors.remove(&id).is_none() {
            return;
        }
        let instance = self.engine.plugins.lock().get(&id).cloned();
        if let Some(instance) = instance {
            PluginInstance::close_editor(&instance);
        }
    }

    /// Brings the tabs of every open plugin window in line with its rack.
    fn sync_editor_tabs(&mut self) {
        // A deleted event may keep its instances alive for undo. Don't leave
        // its windows or a tab that moved to a different rack behind.
        let mut stale = Vec::new();
        for (&id, window) in &self.open_editors {
            if window.is_closed() {
                stale.push(id);
                continue;
            }
            if !window.has_tabs() {
                continue;
            }
            let hwnd = window.hwnd();
            let Some(rack) = self.session.slot_rack(id) else {
                stale.push(id);
                continue;
            };
            editor_window::update_tabs(hwnd, |tabs| {
                if tabs.len() == rack.len() && tabs.iter().zip(rack).all(|(t, s)| {
                    t.id == s.id && t.current == (s.id == id) && t.name == s.plugin.name
                        && t.on == s.enabled && t.loaded != s.deactivated
                }) {
                    return None;
                }
                for (&other, parked) in &self.parked_editors {
                    if parked.hwnd() == hwnd && !rack.iter().any(|s| s.id == other) {
                        stale.push(other);
                    }
                }
                Some(rack.iter().map(|s| Tab {
                    id: s.id,
                    name: s.plugin.name.clone(),
                    on: s.enabled,
                    loaded: !s.deactivated,
                    current: s.id == id,
                    default_path: self.defaults.path(&s.plugin),
                }).collect())
            });
        }
        for id in stale {
            self.close_plugin_editor(id);
        }
    }

    /// Studio One "無効化": unloads the plugin (no CPU, no latency) and keeps its
    /// settings in the song; activating loads it again with those settings.
    fn toggle_plugin_active(&mut self, insert_id: InsertId) {
        let Some(slot) = self.session.all_slots().find(|i| i.id == insert_id).cloned() else {
            return;
        };
        if slot.deactivated {
            if slot.plugin.is_syncroom() && !self.wait_retired_released() {
                self.status_message = "前の SYNCROOM を終了中です。もう一度有効化してください".to_string();
                return;
            }
            let sr = self.engine.actual_sample_rate;
            let bs = self.engine.actual_buffer_size as usize;
            match PluginInstance::load(slot.plugin.clone(), sr, bs) {
                Ok(mut inst) => {
                    if let Some(ref hex) = slot.state_hex {
                        inst.load_state_hex(hex);
                        inst.refresh_latency();
                    }
                    self.register_plugin(insert_id, inst);
                    self.set_deactivated(insert_id, false, None);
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
            self.set_deactivated(insert_id, true, state);
            self.engine.sync_session(&self.session);
            self.retire_plugins(&[insert_id]);
            self.status_message = format!("{} を無効化しました", slot.plugin.name);
        }
    }

    fn set_deactivated(&mut self, insert_id: InsertId, deactivated: bool, state: Option<String>) {
        if let Some(slot) = self.session.all_slots_mut().find(|i| i.id == insert_id) {
            slot.deactivated = deactivated;
            if state.is_some() {
                slot.state_hex = state;
            }
        }
    }

    fn register_plugin(&mut self, id: InsertId, inst: PluginInstance) {
        self.automation.touches.insert(id, inst.touches());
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
        match PluginInstance::load(plugin.clone(), sr, bs) {
            Ok(mut inst) => {
                let ins_id = self.session.alloc_insert_id();
                let slot = self.defaults.new_slot(ins_id, plugin.clone());
                apply_state(&mut inst, &slot);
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
                let mut replaced = None;
                if let Some(tr) = self.session.find_track_mut(target) {
                    if is_instrument {
                        replaced = tr.instrument.replace(slot).map(|old| old.id);
                        tr.automation.retain(|e| {
                            !matches!(e.target, ParamTarget::Plugin { insert, .. }
                                if Some(insert) == replaced)
                        });
                    } else {
                        tr.inserts.push(slot);
                    }
                    self.status_message = format!("{} を {} に挿入しました", plugin.name, tr.name);
                }
                if let Some(old) = replaced {
                    self.engine.sync_session(&self.session);
                    self.keep_states(&[old]);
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

    /// Asks where to save. Returns true when the song was written.
    /// Starts in the songs folder; a song saved there gets a folder of its own.
    fn save_session_as(&mut self) -> bool {
        self.capture_all_plugin_states();
        let folder = self.prefs.songs_folder();
        let _ = std::fs::create_dir_all(&folder);
        let Some(picked) = rfd::FileDialog::new()
            .add_filter("Lightning Session", &["ldaw"])
            .set_directory(&folder)
            .set_file_name(format!("{}.ldaw", self.session.display_name()))
            .save_file()
        else {
            return false;
        };
        let path = song_path(&folder, &picked);
        // The save window only asked about overwriting the name it showed
        if path != picked && path.exists() && self.session.file_path.as_ref() != Some(&path) {
            self.status_message = format!("同じ名前のソングがあります: {}", path.display());
            return false;
        }
        self.save_as_path(path, &unsaved_folder())
    }

    fn save_as_path(&mut self, path: PathBuf, unsaved: &Path) -> bool {
        let result = self.write_with_media(path, unsaved);
        self.save_result(result)
    }

    fn write_with_media(&mut self, path: PathBuf, unsaved: &Path) -> Result<(), String> {
        let dir = path.parent().unwrap_or(Path::new(""));
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        // Keep the original links until the song itself has been written.
        let mut song = self.session.clone();
        let moved = gather_media(&mut song, unsaved, dir)?;
        song.save_to_file(path)?;
        self.session = song;
        if !moved.is_empty() {
            // A new file location isn't an edit. Keep both sides of undo in sync.
            for snapshot in self.undo_stack.iter_mut().chain(&mut self.redo_stack) {
                relink_media(snapshot, &moved);
            }
            relink_media(&mut self.committed, &moved);
            self.committed_json = serde_json::to_string(&self.committed).unwrap_or_default();
            self.engine.sync_session(&self.session);
        }
        Ok(())
    }

    /// Saves to the song's own file, asking for one the first time.
    fn save_current(&mut self) -> bool {
        let Some(path) = self.session.file_path.clone() else {
            return self.save_session_as();
        };
        self.capture_all_plugin_states();
        let result = self.session.save_to_file(path);
        self.save_result(result)
    }

    fn save_result(&mut self, result: Result<(), String>) -> bool {
        match result {
            Ok(()) => {
                self.mark_saved();
                self.status_message = "セッションを保存しました".to_string();
                true
            }
            Err(e) => {
                self.status_message = format!("保存エラー: {}", e);
                false
            }
        }
    }

    /// Replaces the song with an empty one. Returns false while that is not
    /// possible.
    fn new_song(&mut self) -> bool {
        if self.song_switch_blocked() {
            return false;
        }
        let keep_audio_cfg = self.session.audio_config.clone();
        self.close_melodyne();
        self.session = Session::new_song();
        self.session.audio_config = keep_audio_cfg;
        self.editor.follow_grid(self.session.quantize.grid());
        self.engine.sync_session(&self.session);
        self.retire_all_plugins();
        self.forget_previous_song();
        self.instantiate_all_session_plugins();
        self.engine.transport_stop();
        self.engine.transport_locate(0.0);
        self.reset_history();
        self.mark_saved();
        self.status_message = "新規ソング".to_string();
        true
    }

    /// A take belongs to this song until poll_recording has committed it.
    fn song_switch_blocked(&mut self) -> bool {
        if self.recorder.is_some() {
            self.status_message = "録音が完了するまで曲を閉じられません".to_string();
            return true;
        }
        false
    }

    /// Closing the window asks about unsaved changes like Ctrl+Q.
    fn window_close_requested(&mut self, ctx: &egui::Context) {
        if self.song_switch_blocked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        } else if !self.quit_confirmed && self.song_changed() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.leave_song(Leave::Quit);
        }
    }

    /// Restore one keyboard target within the saved mix. Prefer a live instrument
    /// over an empty MIDI track, then the one listening when the song was saved.
    fn initial_midi_target(&self) -> Option<TrackId> {
        let soloing = self.session.tracks.iter().any(|t| t.solo);
        self.session
            .tracks
            .iter()
            .filter(|t| {
                t.kind == TrackKind::Instrument
                    && t.midi_input_enabled
                    && !t.mute
                    && (!soloing || t.solo)
                    && !self.session.is_hidden(t.id)
            })
            .min_by_key(|t| {
                let live = t.instrument.as_ref().is_some_and(InsertSlot::is_running);
                (!live, !(t.arm || t.monitor))
            })
            .map(|t| t.id)
    }

    /// Only after a successful switch: IDs in the new song can match unrelated
    /// tracks and events in the old one. Keep the clipboards and view settings.
    fn forget_previous_song(&mut self) {
        let target = self.initial_midi_target();
        self.select_track(target.unwrap_or_else(|| self.first_visible_track()));
        self.arm_follows = (Some(self.selected_track_id), target);
        for tr in &mut self.session.tracks {
            if tr.kind == TrackKind::Instrument {
                tr.arm = Some(tr.id) == target;
                tr.monitor = tr.arm;
            }
        }
        self.loop_selection.clear();
        self.arrange.forget_song();
        self.editor.forget_song();
        self.listening = None;
        self.test_note_off_at = None;
        self.retro.clear();
        let _ = self.engine.drain_retro();
        self.renaming_track = None;
        self.console_reveal = None;
        self.prompt = None;
        self.export = None;
        self.export_memory = Default::default();
        self.event_fx = None;
        self.event_fx_ids.clear();
        self.automation.reset();
        self.engine.held_params.clear();
        self.channel_editor = false;
        self.scenes = None;
        self.console_page = 0;
        self.group_held.clear();
        self.song_window = None;
        self.last_pad = None;
    }

    fn load_session(&mut self, path: PathBuf, instantiate: bool) {
        if self.song_switch_blocked() {
            return;
        }
        match self.read_song_file(path) {
            Ok((loaded, converted)) => {
                let keep_audio_cfg = self.session.audio_config.clone();
                self.engine.transport_stop();
                self.close_melodyne();
                self.session = loaded;
                self.session.audio_config = keep_audio_cfg;
                self.editor.follow_grid(self.session.quantize.grid());
                self.retire_all_plugins();
                self.forget_previous_song();
                self.engine.sync_session(&self.session);
                self.engine.transport_locate(0.0);
                if instantiate {
                    self.instantiate_all_session_plugins();
                }
                self.reset_history();
                self.mark_saved();
                self.status_message =
                    format!("セッションを読み込みました: {}", self.session.display_name());
                if let Some(shortfall) = converted {
                    // Not saved anywhere yet: closing asks about it
                    self.saved.clear();
                    self.status_message = format!(
                        "Studio One のソングを読み込みました: {}{}",
                        self.session.display_name(),
                        shortfall
                    );
                }
            }
            Err(e) => self.status_message = format!("読込エラー: {}", e),
        }
    }

    /// Studio One "Insert Pattern": an empty pattern of one pass, opened in the
    /// editor.
    /// An empty MIDI clip on the track, opened in the editor.
    fn create_midi_clip(&mut self, track_id: TrackId, start: f64, length: f64) {
        let clip_id = self.session.alloc_clip_id();
        if let Some(tr) = self.session.find_track_mut(track_id) {
            let clip = Clip {
                id: clip_id,
                name: tr.name.clone(),
                start: start.max(0.0),
                length,
                muted: false,
                shared: None,
                content: ClipContent::Midi { notes: Vec::new() },
                quantized_by: 0.0,
                gain_db: 0.0,
                fade_in: 0.0,
                fade_out: 0.0,
                fx: Vec::new(),
                melodyne: None,
                pattern: None,
                controls: Vec::new(),
            };
            self.editor.open(track_id, &clip);
            tr.clips.push(clip);
            self.selected_track_id = track_id;
            self.arrange.events.only(clip_id);
            self.show_view(LowerView::Editor);
        }
    }

    fn create_pattern(&mut self, track_id: TrackId, beat: f64) {
        let id = self.session.alloc_clip_id();
        let Some(track) = self
            .session
            .find_track_mut(track_id)
            .filter(|t| t.kind == TrackKind::Instrument)
        else {
            self.status_message = "インストゥルメントトラックを選んでください".to_string();
            return;
        };
        let mut clip = Clip::new(id, track.name.clone(), ClipContent::Midi { notes: Vec::new() });
        let pattern = Pattern::default();
        (clip.start, clip.length) = (beat.max(0.0), pattern.cycle());
        clip.pattern = Some(pattern);
        self.editor.open(track_id, &clip);
        track.clips.push(clip);
        self.selected_track_id = track_id;
        self.arrange.events.only(id);
        self.show_view(LowerView::Editor);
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
                    quantized_by: 0.0,
                    gain_db: 0.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    fx: Vec::new(),
                    melodyne: None,
                    pattern: None,
                    controls: Vec::new(),
                });
            }
            self.select_track(tid);
            self.arrange.events.only(clip_id);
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
            match cmd {
                // These work on events: on the part that is open
                EditCmd::SeparateShared => {
                    if let Some(id) = self.editor.clip {
                        self.session.separate_shared(&[id]);
                    }
                    return;
                }
                EditCmd::SplitLoop => {}
                _ => {
                    if self.editor_shown() && self.editor.track.is_some() {
                        self.editor.pending.push(cmd);
                    }
                    return;
                }
            }
        }
        if cmd == EditCmd::Delete {
            if self.arrange.events.is_empty() {
                if let Some(id) = self.arrange.selected_lyric.take() {
                    self.session.lyrics.retain(|l| l.id != id);
                    return;
                }
            }
            if let Some(id) = self.arrange.selected_marker.take() {
                self.session.markers.retain(|m| m.id != id);
                return;
            }
            if self.arrange.lane.show && self.arrange.lane.delete_selected(&mut self.session) {
                return;
            }
        }
        self.arrange.lane.selected = None;
        let cursor = self.engine.transport_position();
        if !self.arrange.ranges.is_empty() && self.apply_range_edit(cmd) {
            return;
        }
        let ids = self.arrange.events.items().to_vec();
        let places = self.session.event_places();
        match cmd {
            EditCmd::Copy | EditCmd::Cut => {
                let copied: Vec<(TrackId, Clip)> = ids
                    .iter()
                    .filter_map(|id| self.session.find_clip(*id))
                    .map(|(t, c)| (t.id, c.clone()))
                    .collect();
                if let Some((first, _)) = self.session.events_span(&ids) {
                    let mut copied = copied;
                    self.capture_clipboard_fx(&mut copied);
                    self.clip_clipboard = copied;
                    self.clip_clipboard_at = first;
                    if cmd == EditCmd::Cut {
                        self.delete_events(&ids);
                    }
                }
            }
            EditCmd::Paste => self.paste_clips(cursor),
            EditCmd::PasteOriginal => self.paste_clips(self.clip_clipboard_at),
            EditCmd::Duplicate | EditCmd::DuplicateShared | EditCmd::DuplicateInsert => {
                let shared = cmd == EditCmd::DuplicateShared;
                // With Ripple Edit every duplicate is inserted
                let made = if cmd == EditCmd::DuplicateInsert || self.session.ripple_edit {
                    self.session.duplicate_insert(&ids, shared)
                } else {
                    self.session.duplicate_events(&ids, shared)
                };
                if !made.is_empty() {
                    self.arrange.events.set_all(made);
                }
            }
            EditCmd::Delete => self.delete_events(&ids),
            EditCmd::Split => self.split_events(&ids, cursor),
            EditCmd::SelectAll => {
                let all = self.all_events(|_, _| true);
                self.arrange.events.set_all(all);
            }
            EditCmd::DeselectAll => self.arrange.events.clear(),
            EditCmd::InvertSelection => {
                let rest = self.all_events(|_, c| !ids.contains(&c.id));
                self.arrange.events.set_all(rest);
            }
            EditCmd::Nudge { forward, bar } => {
                let step = if bar { BEATS_PER_BAR } else { 1.0 };
                let delta = if forward { step } else { -step };
                if self.session.ripple_edit {
                    self.session.ripple_shift(&ids, delta);
                } else {
                    self.session.shift_events(&ids, delta);
                }
            }
            EditCmd::MoveToCursor => {
                if let Some((first, _)) = self.session.events_span(&ids) {
                    let from: Vec<Origin> = ids
                        .iter()
                        .filter_map(|id| self.session.find_clip(*id))
                        .map(|(t, c)| (c.id, t.id, c.start))
                        .collect();
                    self.session.shift_events(&ids, cursor - first);
                    if self.session.ripple_edit {
                        self.session.ripple_drop(&from);
                    }
                }
            }
            // Events have no pitch: up / down is the next track
            EditCmd::NudgeVertical { up } | EditCmd::NudgeFine { up } => {
                let order = self.shown_tracks();
                if self.session.move_events_vertically(&ids, up, &order) {
                    if let Some((t, _)) = ids.first().and_then(|id| self.session.find_clip(*id)) {
                        let track = t.id;
                        self.select_track(track);
                        self.arrange.reveal_track = Some(track);
                    }
                }
            }
            EditCmd::QuantizeHalf => {
                let grid = self.session.quantize.grid();
                self.session.quantize_events(&ids, grid, 0.5);
            }
            EditCmd::RestoreTiming => self.session.restore_event_timing(&ids),
            EditCmd::SplitLoop => self.split_loop(&ids),
            EditCmd::Merge => self.merge_events(&ids),
            EditCmd::SeparateShared => self.session.separate_shared(&ids),
            // Note editing only
            EditCmd::Transpose(_) | EditCmd::Navigate(..) | EditCmd::CancelDrag => {}
        }
        // Automation follows events (deleting does this itself; a merged event
        // is not one that moved)
        if !matches!(cmd, EditCmd::Cut | EditCmd::Delete | EditCmd::Merge) {
            self.session.follow_events(&places);
        }
    }

    /// Edits on a range selection. Returns false when the command should go on
    /// to work on events (the range is then cut out and selected).
    fn apply_range_edit(&mut self, cmd: EditCmd) -> bool {
        let ranges = self.arrange.ranges.clone();
        match cmd {
            EditCmd::Copy | EditCmd::Cut | EditCmd::Delete => {
                if cmd != EditCmd::Delete {
                    let mut copied = self.session.copy_ranges(&ranges);
                    self.capture_clipboard_fx(&mut copied);
                    if let Some((first, _)) = extent(&ranges) {
                        if !copied.is_empty() {
                            self.clip_clipboard = copied;
                            self.clip_clipboard_at = first;
                        }
                    }
                }
                if cmd != EditCmd::Copy {
                    let inside = self.session.split_ranges(&ranges);
                    self.delete_events(&inside);
                }
                true
            }
            EditCmd::Duplicate | EditCmd::DuplicateShared | EditCmd::DuplicateInsert => {
                let insert = cmd == EditCmd::DuplicateInsert || self.session.ripple_edit;
                self.arrange.ranges = self.session.duplicate_ranges(&ranges, insert);
                true
            }
            EditCmd::SelectAll | EditCmd::DeselectAll | EditCmd::InvertSelection => {
                self.arrange.ranges.clear();
                false
            }
            EditCmd::Paste | EditCmd::PasteOriginal => false,
            _ => {
                self.cut_out_ranges();
                false
            }
        }
    }

    /// Split Range: the range becomes selected events.
    fn cut_out_ranges(&mut self) {
        if self.arrange.ranges.is_empty() {
            return;
        }
        let inside = self.session.split_ranges(&self.arrange.ranges);
        self.arrange.ranges.clear();
        self.arrange.events.set_all(inside);
    }

    /// Ids of the events `want` accepts, track by track.
    fn all_events(&self, want: impl Fn(TrackId, &Clip) -> bool) -> Vec<ClipId> {
        self.session
            .tracks
            .iter()
            .filter(|t| !self.session.is_hidden(t.id))
            .flat_map(|t| t.clips.iter().filter(|c| want(t.id, c)).map(|c| c.id))
            .collect()
    }

    fn delete_events(&mut self, ids: &[ClipId]) {
        if self.session.ripple_edit {
            let mut places = self.session.event_places();
            places.retain(|p| !ids.contains(&p.0));
            self.session.ripple_delete(ids);
            self.session.follow_events(&places);
        }
        for &id in ids {
            self.session.take_clip(id);
            if self.editor.clip == Some(id) {
                self.editor.clip = None;
            }
        }
        self.arrange.events.retain(|id| !ids.contains(id));
    }

    /// Pastes the copied events at `beat`, onto the selected track.
    fn paste_clips(&mut self, beat: f64) {
        let Some(first) = self.clip_clipboard.iter().map(|(_, c)| c.start).reduce(f64::min) else {
            return;
        };
        // A copied range may have space before its first event
        let beat = beat + first - self.clip_clipboard_at;
        let made = self
            .session
            .paste_events(&self.clip_clipboard, beat, self.selected_track_id);
        let Some(&(track, _)) = made.first() else {
            self.status_message = "貼り付け先のトラックがありません".to_string();
            return;
        };
        self.select_track(track);
        let made: Vec<ClipId> = made.into_iter().map(|m| m.1).collect();
        self.own_pasted_fx(&made);
        if self.session.ripple_edit {
            self.session.insert_events(&made);
        }
        self.arrange.events.set_all(made);
    }

    /// Listen tool: solo the track and play from where it was pressed.
    fn start_listening(&mut self, track: TrackId, beat: f64) {
        if self.listening.is_some() || self.engine.transport_recording() {
            return;
        }
        self.listening = Some(Listening {
            solos: self.session.tracks.iter().map(|t| (t.id, t.solo)).collect(),
            position: self.engine.transport_position(),
        });
        for t in &mut self.session.tracks {
            t.solo = t.id == track;
        }
        self.engine.sync_session(&self.session);
        self.engine.transport_locate(beat);
        self.engine.transport_play();
    }

    /// The button was let go: stop, and everything back as it was.
    fn stop_listening(&mut self) {
        let Some(was) = self.listening.take() else {
            return;
        };
        for (id, solo) in was.solos {
            if let Some(t) = self.session.find_track_mut(id) {
                t.solo = solo;
            }
        }
        self.engine.transport_stop();
        self.engine.transport_locate(was.position);
        self.engine.sync_session(&self.session);
    }

    /// Splits the events at `beat` (Studio One: Alt+X at the song cursor);
    /// the right halves stay selected.
    fn split_events(&mut self, ids: &[ClipId], beat: f64) {
        let right_halves = self.session.split_events_at(ids, beat);
        if right_halves.is_empty() {
            if !ids.is_empty() {
                self.status_message = "カーソルがイベントの中にありません".to_string();
            }
        } else {
            self.arrange.events.set_all(right_halves);
        }
    }

    /// Split Loop: cuts the selected events (all of them when none are selected)
    /// at both ends of the loop range; what is inside stays selected.
    fn split_loop(&mut self, ids: &[ClipId]) {
        let mut ids = if ids.is_empty() {
            self.all_events(|_, _| true)
        } else {
            ids.to_vec()
        };
        let (start, end) = (self.session.loop_start, self.session.loop_end);
        let mut made = self.session.split_events_at(&ids, start);
        ids.extend_from_slice(&made);
        made.extend(self.session.split_events_at(&ids, end));
        if made.is_empty() {
            return;
        }
        ids.extend_from_slice(&made);
        ids.retain(|id| {
            self.session
                .find_clip(*id)
                .is_some_and(|(_, c)| c.start >= start - 1e-9 && c.end() <= end + 1e-9)
        });
        ids.dedup();
        self.arrange.events.set_all(ids);
    }

    /// Merge Events: new audio, when needed, goes where recordings go.
    fn merge_events(&mut self, ids: &[ClipId]) {
        let dir = self.recordings_dir();
        let bpm = self.session.bpm;
        // Event FX are only heard through the engine, with the device stopped
        let song = self.session.clone();
        let through_plugins = |c: &Clip| !c.fx.is_empty() || c.melodyne.is_some();
        let with_fx = ids
            .iter()
            .filter_map(|id| song.find_clip(*id))
            .any(|(_, c)| through_plugins(c));
        if with_fx && self.recorder.is_some() {
            self.status_message = "録音中は結合できません".to_string();
            return;
        }
        let restart = with_fx && self.engine.is_running();
        if restart {
            self.engine.transport_stop();
            self.engine.stop();
        }
        let engine = &mut self.engine;
        let merged = self.session.merge_events(ids, |parts, start, end| {
            let data = if parts.iter().any(through_plugins) {
                let kept: Vec<ClipId> = parts.iter().map(|c| c.id).collect();
                let (track, _) = song
                    .find_clip(parts[0].id)
                    .ok_or_else(|| "イベントがありません".to_string())?;
                let alone = song.isolated(track.id, &kept, false, false);
                engine.render_offline(&alone, start, end, 0.0)
            } else {
                mix_events(parts, start, end, bpm, &mut engine.audio_pool)?
            };
            let name = format!("{} merged", parts[0].name);
            save_new_audio(data, &dir, &name, &mut engine.audio_pool)
        });
        if restart {
            if let Err(e) = self.engine.start(&self.session.audio_config) {
                self.status_message = format!("Audio 再起動エラー: {}", e);
            }
        }
        match merged {
            Ok(made) if !made.is_empty() => {
                if self.editor.clip.is_some_and(|id| self.session.find_clip(id).is_none()) {
                    self.editor.clip = None;
                }
                let mut selected: Vec<ClipId> = ids.to_vec();
                selected.retain(|id| self.session.find_clip(*id).is_some());
                selected.extend(made);
                self.arrange.events.set_all(selected);
            }
            Ok(_) => {}
            Err(e) => self.status_message = format!("結合できませんでした: {}", e),
        }
    }

    /// Removes a track (Main stays), its plugins and the routes into it.
    fn delete_track(&mut self, id: TrackId) {
        let Some(pos) = self.session.tracks.iter().position(|t| t.id == id) else {
            return;
        };
        let removed = self.session.tracks.remove(pos);
        self.session.leave_groups(id);
        for tr in &mut self.session.tracks {
            if tr.output == TrackOutputRoute::Bus(id) {
                tr.output = TrackOutputRoute::Master;
            }
            tr.sends.retain(|s| s.target_bus_id != id);
        }
        self.engine.sync_session(&self.session);
        let event_fx = removed
            .clips
            .iter()
            .chain(removed.layers.iter().flat_map(|l| &l.clips))
            .flat_map(|c| &c.fx);
        let retired_ids: Vec<InsertId> = removed
            .plugin_slots()
            .chain(event_fx)
            .map(|i| i.id)
            .collect();
        self.keep_states(&retired_ids);
        self.retire_plugins(&retired_ids);

        if self.selected_track_id == id {
            self.selected_track_id = self.first_visible_track();
        }
    }

    /// Fall back to Main when the song has no visible tracks.
    fn first_visible_track(&self) -> TrackId {
        self.session
            .tracks
            .iter()
            .find(|t| !self.session.is_hidden(t.id))
            .map_or(self.session.master.id, |t| t.id)
    }

    /// Selects one track (with the rest of its group).
    fn select_track(&mut self, id: TrackId) {
        self.selected_track_id = id;
        self.track_sel.only(id);
        self.select_group_peers();
    }

    /// Studio One: selecting a grouped track selects the group (Alt: the one
    /// track alone).
    fn select_group_peers(&mut self) {
        if self.modifiers.alt {
            return;
        }
        let peers: Vec<TrackId> = self
            .track_sel
            .iter()
            .flat_map(|&id| self.session.linked_tracks(id))
            .filter(|&id| !self.session.is_hidden(id))
            .collect();
        self.track_sel.add_all(peers);
    }

    /// A click on a track: Ctrl adds / removes it, Shift selects a range.
    fn click_track(&mut self, id: TrackId) {
        if id != 0 && self.modifiers.command {
            self.track_sel.toggle(id);
            if self.track_sel.contains(&id) {
                self.select_group_peers();
            } else if !self.modifiers.alt {
                for peer in self.session.linked_tracks(id) {
                    self.track_sel.remove(&peer);
                }
            }
            if self.track_sel.contains(&id) {
                self.selected_track_id = id;
            } else if let Some(&other) = self.track_sel.items().first() {
                self.selected_track_id = other;
            } else {
                self.select_track(id);
            }
        } else if id != 0 && self.modifiers.shift {
            let order = self.shown_tracks();
            self.track_sel.go(&order, id, NavMode::Extend);
            self.selected_track_id = id;
            self.select_group_peers();
        } else {
            self.select_track(id);
        }
    }

    /// Keeps the track selection in step with the current track and the song.
    fn sync_track_selection(&mut self) {
        let session = &self.session;
        self.track_sel
            .retain(|id| session.find_track(*id).is_some());
        if !self.track_sel.contains(&self.selected_track_id) {
            self.track_sel.only(self.selected_track_id);
            self.select_group_peers();
        }
    }

    /// Loop Follows Selection: while stopped, the loop range goes around newly
    /// selected events.
    fn follow_selection_loop(&mut self) {
        let ids = self.arrange.events.items();
        if ids == self.loop_selection.as_slice() {
            return;
        }
        self.loop_selection = ids.to_vec();
        if !self.session.loop_follows_selection || self.engine.transport_playing() {
            return;
        }
        if let Some((start, end)) = self.session.events_span(&self.loop_selection) {
            self.session.loop_start = start;
            self.session.loop_end = end;
        }
    }

    fn toggle_record(&mut self) {
        if self.engine.transport_recording() {
            self.engine.end_recording();
            return;
        }
        if self.recorder.is_some() {
            self.status_message = "録音を確定中です".to_string();
            return;
        }
        if self.quit_confirmed {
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
        self.play_origin = self.engine.transport_position();
        let playing = self.engine.transport_playing();
        let plan = self.session.record_plan(self.play_origin, playing);
        if !playing && (plan.start_at - self.play_origin).abs() > 1e-9 {
            self.engine.transport_locate(plan.start_at);
        }
        let samples_per_beat = self.engine.actual_sample_rate as f64 * 60.0
            / self.session.bpm.clamp(30.0, 300.0) as f64;
        self.recorder = Some(Recorder::new(plan, samples_per_beat));
        self.engine.arm_recording(plan.count_in, plan.loops.is_some());
        self.engine.transport_play();
    }

    /// Recall Retrospective Recording: what was just played becomes a part.
    fn recall_retrospective(&mut self) {
        if self.recorder.is_some() {
            return;
        }
        let parts = retro_parts(&self.retro, self.engine.transport_position(), self.session.bpm);
        if parts.is_empty() {
            self.status_message = "取り出せる演奏がありません".to_string();
            return;
        }
        self.retro.clear();
        let keep = self.session.record.takes_to_layers;
        for part in parts {
            let Some(name) = self.session.find_track(part.track).map(|t| t.name.clone()) else {
                continue;
            };
            let mut clip = Clip::new(0, name, ClipContent::Midi { notes: part.notes });
            (clip.start, clip.length) = (part.start, part.length);
            clip.controls = part.controls;
            self.session.add_takes(part.track, vec![clip], keep);
        }
        self.history_dirty = true;
        self.engine.sync_session(&self.session);
    }

    /// MIDI and QWERTY share this gate. Only step entry pauses, not live MIDI.
    fn route_step_input(&mut self, events: &[MidiEvent]) {
        if self.step_input_active() {
            self.editor.step_played(events);
        } else {
            self.editor.pause_step_input();
        }
    }

    fn send_midi(&mut self, events: Vec<MidiEvent>) {
        self.route_step_input(&events);
        for ev in events {
            let _ = self.engine.midi_tx.try_send(ev);
        }
    }

    fn set_qwerty(&mut self, on: bool) {
        if on {
            self.qwerty.get_or_insert_with(Qwerty::default);
        } else if let Some(mut keyboard) = self.qwerty.take() {
            self.send_midi(keyboard.release_all());
        }
    }

    fn all_notes_off(&mut self) {
        if let Some(keyboard) = &mut self.qwerty {
            let released = keyboard.release_all();
            self.send_midi(released);
        }
        self.engine.all_notes_off();
    }

    /// Record panel and QWERTY keyboard windows.
    fn draw_recording_windows(&mut self, ctx: &egui::Context) {
        let mut open = self.qwerty.is_some();
        if let Some(keyboard) = &mut self.qwerty {
            let played = keyboard.draw(ctx, &mut open);
            self.send_midi(played);
            if !open {
                self.set_qwerty(false);
            }
        }
        if !self.record_panel {
            return;
        }
        let [left, right] = self.engine.input_peaks();
        let armed: Vec<ArmedTrack> = self
            .session
            .tracks
            .iter()
            .filter(|t| t.arm && t.has_timeline())
            .map(|t| ArmedTrack {
                name: t.name.clone(),
                level: (t.kind == TrackKind::Audio).then_some(match t.input {
                    AudioInputRoute::None => 0.0,
                    AudioInputRoute::Mono(ch) => [left, right][ch % 2],
                    AudioInputRoute::StereoPair(_) => left.max(right),
                }),
            })
            .collect();
        // Asking the disk every frame is wasteful
        let free = match self.disk_free {
            Some((at, free)) if at.elapsed() < Duration::from_secs(2) => free,
            _ => {
                let free = free_space(&self.recordings_dir());
                self.disk_free = Some((Instant::now(), free));
                free
            }
        };
        // 32-bit float stereo for every armed audio track
        let tracks = armed.iter().filter(|a| a.level.is_some()).count().max(1) as u64;
        let per_sec = self.engine.actual_sample_rate.max(1) as u64 * 8 * tracks;
        draw_record_panel(
            ctx,
            &mut self.record_panel,
            &mut self.session.record,
            &armed,
            free.map(|bytes| bytes / per_sec),
        );
    }

    /// Recordings go next to the song file, or to Documents when the song is unsaved.
    fn recordings_dir(&self) -> PathBuf {
        self.song_folder("Recordings")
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
        let mut errors = Vec::new();
        // Per track, in the order played: loop recording gives several takes
        let mut takes: BTreeMap<TrackId, Vec<Clip>> = BTreeMap::new();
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
            let content = ClipContent::Audio {
                path,
                offset_sec: 0.0,
            };
            let mut clip = Clip::new(0, format!("{} {}", name, n), content);
            clip.start = take.start;
            clip.length = frames as f64 / sr as f64 * bpm / 60.0;
            takes.entry(take.track).or_default().push(clip);
        }
        for part in parts {
            let Some(name) = self.session.find_track(part.track).map(|t| t.name.clone()) else {
                continue;
            };
            let mut clip = Clip::new(0, name, ClipContent::Midi { notes: part.notes });
            (clip.start, clip.length) = (part.start, part.length);
            clip.controls = part.controls;
            takes.entry(part.track).or_default().push(clip);
        }
        let keep = self.session.record.takes_to_layers;
        let mut made = 0;
        for (track, clips) in takes {
            made += clips.len();
            self.session.add_takes(track, clips, keep);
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
                    if self.track_sel.contains(&id) {
                        self.selected_track_id = id;
                    } else {
                        self.select_track(id);
                    }
                }
                UiAction::ClickTrack(id) => self.click_track(id),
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
                    let default_name = self.session.free_track_name(kind_name(kind));
                    let tr = self.session.create_track(default_name, kind);
                    self.selected_track_id = tr.id;
                    self.session.tracks.push(tr);
                }
                UiAction::DeleteTrack(id) => {
                    // On a selected track, the whole selection goes
                    let ids = if self.track_sel.contains(&id) {
                        self.track_sel.items().to_vec()
                    } else {
                        vec![id]
                    };
                    for id in ids {
                        self.delete_track(id);
                    }
                }
                UiAction::InsertPlugin { track_id, plugin } => {
                    if let Some(ins_id) = self.insert_plugin_on_track(track_id, plugin) {
                        self.show_added_plugin(ins_id);
                    }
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
                    if let Some(ins_id) = self.insert_plugin_on_track(id, plugin) {
                        self.show_added_plugin(ins_id);
                    }
                }
                UiAction::ToggleInsertBypass { insert_id } => {
                    if let Some(ins) = self.session.all_slots_mut().find(|i| i.id == insert_id) {
                        ins.enabled = !ins.enabled;
                    }
                }
                UiAction::SavePluginDefault { insert_id } => self.save_plugin_default(insert_id),
                UiAction::ResetPluginDefault { insert_id } => self.reset_plugin_default(insert_id),
                UiAction::RemoveInsert { insert_id } => {
                    self.session.remove_slot(insert_id);
                    self.engine.sync_session(&self.session);
                    self.keep_states(&[insert_id]);
                    self.retire_plugins(&[insert_id]);
                }
                UiAction::MoveInsert { insert_id, delta } => {
                    self.session.move_insert(insert_id, delta);
                }
                UiAction::InsertEventFx { clip, plugin } => {
                    if let Some(ins_id) = self.insert_event_fx(clip, plugin) {
                        self.show_added_plugin(ins_id);
                    }
                }
                UiAction::OpenPluginEditor { insert_id } => self.open_plugin_editor(insert_id),
                UiAction::ToggleInsertActive { insert_id } => {
                    self.toggle_plugin_active(insert_id);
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
                UiAction::NewSong => self.leave_song(Leave::New),
                UiAction::SaveSession => {
                    self.save_current();
                }
                UiAction::SaveSessionAs => {
                    self.save_session_as();
                }
                UiAction::CloseSong => self.leave_song(Leave::Close),
                UiAction::ImportSongData => self.pick_song_to_import(),
                UiAction::OpenSession => {
                    if self.song_switch_blocked() {
                        continue;
                    }
                    let folder = self.prefs.songs_folder();
                    let _ = std::fs::create_dir_all(&folder);
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter("Song", &song::SONG_FILES)
                        .set_directory(&folder)
                        .pick_file()
                    {
                        self.leave_song(Leave::Open(path));
                    }
                }
                UiAction::OpenSongFile(path) => self.leave_song(Leave::Open(path)),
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
                UiAction::DeleteEvents(ids) => self.delete_events(&ids),
                UiAction::Listen(track, beat) => self.start_listening(track, beat),
                UiAction::CreateMidiClip { track_id, beat } => {
                    self.create_midi_clip(track_id, beat, 4.0 * BEATS_PER_BAR)
                }
                UiAction::DrawMidiClip { track_id, start, length } => {
                    self.create_midi_clip(track_id, start, length)
                }
                UiAction::CreatePattern { track_id, beat } => self.create_pattern(track_id, beat),
                UiAction::NewLyric(beat) => {
                    self.prompt = Some(Prompt::new(PromptKind::NewLyric(beat), ""));
                }
                UiAction::EditLyric(id) => {
                    if let Some(l) = self.session.lyrics.iter().find(|l| l.id == id) {
                        self.prompt = Some(Prompt::new(PromptKind::EditLyric(id), l.text.clone()));
                    }
                }
                UiAction::PasteLyrics(beat) => self.paste_lyrics(beat),
                UiAction::ToggleLyrics => self.session.show_lyrics = !self.session.show_lyrics,
                UiAction::SetSkin(skin) => self.prefs.skin = skin,
                UiAction::ShowPad(pad) => self.show_pad(pad),
                UiAction::DeletePad(id) => self.delete_pad(id),
                UiAction::RenamePad(id) => {
                    if let Some(p) = self.session.scratch_pads.iter().find(|p| p.id == id) {
                        self.prompt = Some(Prompt::new(PromptKind::RenamePad(id), p.name.clone()));
                    }
                }
                UiAction::PatternToPart(id) => {
                    if let Some((track, part)) = self.session.pattern_to_part(id) {
                        if self.editor.clip == Some(id) {
                            self.editor.open(track.id, part);
                        }
                    }
                }
                UiAction::OpenClipEditor(id) => {
                    if let Some((t, clip)) = self.session.find_clip(id) {
                        let (t, clip) = (t.id, clip.clone());
                        self.editor.open(t, &clip);
                        self.show_view(LowerView::Editor);
                    }
                }
                UiAction::SelectFileEvents(path) => {
                    let using = self.all_events(|_, c| {
                        matches!(&c.content, ClipContent::Audio { path: p, .. } if *p == path)
                    });
                    self.arrange.events.set_all(using);
                }
                UiAction::AddAutomation {
                    track,
                    insert,
                    param,
                } => self.add_automation(track, insert, param),
                UiAction::HideTracks(id) => self.hide_tracks(id),
                UiAction::ToggleTrackHidden(id) => self.toggle_hidden(id),
                UiAction::Locate(beat) => {
                    self.engine.transport_locate(beat);
                }
                UiAction::RenameMarker(id) => {
                    if let Some(m) = self.session.markers.iter().find(|m| m.id == id) {
                        self.prompt = Some(Prompt::new(PromptKind::RenameMarker(id), m.name.clone()));
                    }
                }
                UiAction::Scene(action) => self.scene_action(action),
                UiAction::RenameGroup(id) => {
                    if let Some(g) = self.session.groups.iter().find(|g| g.id == id) {
                        self.prompt =
                            Some(Prompt::new(PromptKind::RenameGroup(id), g.name.clone()));
                    }
                }
                UiAction::Undo => self.undo(),
                UiAction::Redo => self.redo(),
                UiAction::Edit(cmd, area) => {
                    let area = area.unwrap_or(self.last_area);
                    self.last_area = area;
                    self.apply_edit(cmd, area);
                }
                UiAction::ToggleRecord => self.toggle_record(),
                UiAction::Cmd(cmd) => {
                    let mut more = Vec::new();
                    self.run(cmd, Some(self.last_area), &mut more);
                    self.handle_actions(more);
                }
                UiAction::RescanPlugins => {
                    self.start_background_scan();
                }
                UiAction::ToggleAudioEngine => {
                    self.audio_retry_at = None;
                    self.audio_lost = None;
                    if self.engine.is_running() {
                        self.engine.end_recording();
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
                    self.engine.end_recording();
                    self.audio_retry_at = None;
                    self.audio_lost = None;
                    self.devices = AudioEngine::list_devices();
                    self.midi_ports = MidiManager::list_input_ports();
                    if !self.ui_only {
                        self.prefs.audio = Some(self.session.audio_config.clone());
                        self.prefs.save();
                    }
                    let midi_errors = self.midi.connect(
                        self.session.audio_config.midi_input_port.as_deref(),
                        &self.engine.midi_tx,
                    );
                    match self.restart_audio(None) {
                        Ok(()) => {
                            let new_sr = self.engine.actual_sample_rate;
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
                UiAction::AsioControlPanel => self.engine.asio_control_panel(),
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

    /// Starts the device again, on `output` only when one is named;
    /// plugins follow a changed sample rate.
    fn restart_audio(&mut self, output: Option<&str>) -> Result<(), String> {
        let prev_sr = self.engine.actual_sample_rate;
        match output {
            Some(name) => self.engine.start_on(&self.session.audio_config, name)?,
            None => self.engine.start(&self.session.audio_config)?,
        }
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
            self.reconfigure_melodyne(new_sr, bs);
        }
        Ok(())
    }

    /// The interface drops off for a few seconds when its buffer size is
    /// changed, and Windows moves the default output elsewhere meanwhile.
    /// Wait for the same device; play on the default only if it stays away,
    /// and go back to it once it returns.
    fn watch_audio_device(&mut self) {
        let now = Instant::now();
        if self.audio_retry_at.is_none() && self.engine.stream_lost() {
            self.audio_lost = Some((self.engine.active_output_name.clone(), now));
            self.audio_retry_at = Some(now);
        }
        let (Some(at), Some((name, since))) = (self.audio_retry_at, self.audio_lost.clone()) else {
            return;
        };
        if now < at {
            return;
        }
        let fallback = !AudioEngine::has_output(&name) && now - since > Duration::from_secs(10);
        if fallback && self.engine.is_running() && !self.engine.stream_lost() {
            self.audio_retry_at = Some(now + Duration::from_secs(2));
            return;
        }
        // The restarted stream cannot continue a take
        self.engine.end_recording();
        let result = self.restart_audio((!fallback).then_some(name.as_str()));
        match result {
            Ok(()) if fallback => {
                self.audio_retry_at = Some(now + Duration::from_secs(2));
                self.status_message = format!(
                    "{} が見つからないため {} で再生中",
                    name, self.engine.active_output_name
                );
            }
            Ok(()) => {
                self.audio_retry_at = None;
                self.audio_lost = None;
                self.status_message = format!(
                    "オーディオ再接続: {} ({} Hz)",
                    self.engine.active_output_name, self.engine.actual_sample_rate
                );
            }
            Err(e) => {
                self.audio_retry_at = Some(now + Duration::from_secs(1));
                self.status_message = format!("オーディオ再接続待ち: {}", e);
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
    /// Tab is a Studio One command, not egui's "focus the next button".
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if !ctx.wants_keyboard_input() {
            raw_input.events.retain(|e| {
                !matches!(e, egui::Event::Key { key: egui::Key::Tab, .. })
            });
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // winit applies `with_maximized` while the window is still hidden, so Windows reports
        // it as zoomed but keeps the normal size. Ask once more when the window is up (scripted
        // UI checks stay un-maximized and off screen).
        if !self.maximize_sent {
            self.maximize_sent = true;
            if !crate::ui::keys::scripted() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
            }
        }
        ctx.request_repaint_after(Duration::from_millis(33));
        if self.prefs.look() != self.look {
            self.look = self.prefs.look();
            set_look(ctx, &self.look);
            if !self.ui_only {
                self.prefs.save();
            }
        }

        // The roll's note color toggle lives in the prefs, not in the song (no undo step)
        if self.prefs.note_colors != self.editor.note_colors {
            self.prefs.note_colors = self.editor.note_colors;
            if !self.ui_only {
                self.prefs.save();
            }
        }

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
                Ok(ScanResult { plugins, failed }) => {
                    let count = plugins.len();
                    let before = self.plugin_cache.plugins.len();
                    let broken = failed.len();
                    self.plugin_cache.plugins = plugins;
                    self.plugin_cache.failed = failed;
                    self.plugin_cache.save_to_disk();
                    self.scan_rx = None;
                    let quiet = std::mem::take(&mut self.scan_quiet);
                    if !quiet {
                        self.status_message = if broken > 0 {
                            format!("スキャン完了: {} 個（読み込めないもの {} 個）", count, broken)
                        } else {
                            format!("スキャン完了: {} 個", count)
                        };
                    } else if count > before {
                        self.status_message =
                            format!("新しいプラグイン: {} 個", count - before);
                    }
                }
                Err(TryRecvError::Disconnected) => {
                    self.scan_rx = None;
                    self.scan_quiet = false;
                    self.status_message =
                        "プラグインのスキャンが中断されました。もう一度お試しください。".to_string();
                }
                Err(TryRecvError::Empty) => {}
            }
        }

        let was_settings_open = self.show_settings;
        let mut actions = Vec::new();
        self.modifiers = ctx.input(|i| i.modifiers);
        self.sync_track_selection();
        self.pointer = ctx.input(|i| i.pointer.hover_pos().or_else(|| i.pointer.interact_pos()));
        // A click in this window takes the keys back from a detached editor
        if self.editor_float.detached && ctx.input(|i| i.pointer.any_pressed()) {
            self.editor.focused = false;
        }
        let typing = ctx.wants_keyboard_input() || self.detached_typing || self.effect_picker.is_some();
        // Always drain the keyboard, even while the roll is hidden. An empty
        // frame also lets a hidden roll finish a chord held when it disappeared.
        let played = self.midi.notes();
        self.route_step_input(&played);
        let ran_key = self.handle_keys(typing, &mut actions);
        self.take_tab_clicks(&mut actions);
        self.draw_effect_picker(ctx, &mut actions);
        if std::mem::take(&mut self.fullscreen_requested) {
            let now = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!now));
        }
        if std::mem::take(&mut self.quit_requested) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            self.window_close_requested(ctx);
        }
        // Until `automation_end` the faders show what the envelopes play
        self.automation_begin();
        // What the widgets change on a grouped track goes to its group
        self.hold_group_faders(ctx.input(|i| i.pointer.any_down()));
        let linked = self.session.link_snapshot();
        if self.editor.focused {
            self.last_area = EditArea::Editor;
        } else if self.arrange.focused {
            self.last_area = EditArea::Arrange;
        }

        // Top Studio One Slim Toolbar
        let (editor_shown, console_shown) = (self.editor_shown(), self.console_shown());
        egui::TopBottomPanel::top("s1_top_bar")
            .frame(
                Frame::new()
                    .fill(S1Colors::BG_APP())
                    .inner_margin(Margin::symmetric(8, 4)),
            )
            .show(ctx, |ui| {
                draw_top_bar(
                    ui,
                    &self.session,
                    self.selected_track_id,
                    &mut self.show_browser,
                    &mut self.console_narrow,
                    &mut self.console_channel_list,
                    &mut self.console_instruments,
                    &mut self.show_settings,
                    &self.prefs,
                    &mut self.updates,
                    editor_shown,
                    console_shown,
                    !self.undo_stack.is_empty() || self.history_dirty,
                    !self.redo_stack.is_empty(),
                    self.last_area,
                    &mut self.tool,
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
                    .fill(S1Colors::BG_PANEL())
                    .stroke(crate::theme::card_stroke())
                    .corner_radius(crate::theme::rad(CARD_R))
                    .outer_margin(Margin { left: 6, right: 6, top: 3, bottom: 6 })
                    .inner_margin(Margin::symmetric(10, 6)),
            )
            .show(ctx, |ui| {
                draw_bottom_transport(
                    ui,
                    &mut self.session,
                    &self.engine,
                    plugin_latency_ms,
                    &self.status_message,
                    &mut self.show_browser,
                    editor_shown,
                    console_shown,
                    &mut actions,
                );
            });

        let open_editor_ids: HashSet<InsertId> = self.open_editors.keys().copied().collect();
        let plugins = self.engine.plugins.clone();
        let parameters = move |id: InsertId| {
            let inst = plugins.lock().get(&id).cloned();
            inst.map(|i| i.lock().parameters()).unwrap_or_default()
        };

        // Right Plugin Browser Panel (F5)
        let playhead = self.engine.transport_position();
        self.browser_rect = None;
        if self.show_browser {
            let before = self.prefs.clone();
            let panel = egui::SidePanel::right("s1_browser")
                .resizable(true)
                .default_width(250.0)
                .min_width(240.0)
                .max_width(360.0)
                .frame(
                    Frame::new()
                        .fill(S1Colors::BG_PANEL())
                        .stroke(crate::theme::card_stroke())
                        .corner_radius(crate::theme::rad(CARD_R))
                        .outer_margin(Margin { left: 3, right: 6, top: 3, bottom: 3 })
                        .inner_margin(Margin::same(10)),
                )
                .show(ctx, |ui| {
                    draw_browser(
                        ui,
                        BrowserCtx {
                            plugins: &self.plugin_cache.plugins,
                            session: &self.session,
                            prefs: &mut self.prefs,
                            selected_track_id: self.selected_track_id,
                            dragging_plugin: &mut self.dragging_plugin,
                            dragging_file: &mut self.dragging_file,
                            scanning: self.scan_rx.is_some(),
                            cursor: playhead,
                        },
                        &mut self.browser,
                        &mut actions,
                    );
                });
            self.browser_rect = Some(panel.response.rect);
            if self.prefs != before && !self.ui_only {
                self.prefs.save();
            }
        }

        // Lower zone: Console (F3) or Editor (F2), full width up to the browser
        let meters = self.engine.read_meters();
        let holds = self.update_peak_holds(&meters);
        let levels = Levels {
            meters: &meters,
            holds: &holds,
            open_editor_ids: &open_editor_ids,
        };
        let allow_drop = !self.show_settings;
        self.lower_rect = None;
        // The console is cards of its own; the editor is one card
        let zone = |id: &'static str, height: f32, min: f32, fill: Color32, frame: bool| {
            egui::TopBottomPanel::bottom(id)
                .resizable(true)
                .default_height(height)
                .min_height(min)
                .frame(
                    Frame::new()
                        .fill(fill)
                        .stroke(if frame {
                            crate::theme::card_stroke()
                        } else {
                            Stroke::NONE
                        })
                        .corner_radius(crate::theme::rad(CARD_R))
                        .outer_margin(Margin { left: 6, right: 3, top: 3, bottom: 3 })
                        .inner_margin(Margin::same(0)),
                )
        };
        match self.lower {
            Some(LowerView::Console) if !self.console_float.detached => {
                let panel = zone("s1_console_zone", 392.0, 360.0, S1Colors::BG_APP(), false).show(ctx, |ui| {
                    self.draw_console_view(ui, &levels, allow_drop, &mut actions)
                });
                self.lower_rect = Some(panel.response.rect);
            }
            Some(LowerView::Editor) if !self.editor_float.detached => {
                let panel = zone("s1_editor_zone", 340.0, 180.0, S1Colors::BG_DEEP(), true)
                    .show(ctx, |ui| self.draw_editor_view(ui, playhead, &mut actions));
                self.lower_rect = Some(panel.response.rect);
            }
            _ => {}
        }

        // Center: Arrange view
        let file_hover =
            self.dragging_file.is_some() || ctx.input(|i| !i.raw.hovered_files.is_empty());
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(S1Colors::BG_APP())
                    .outer_margin(Margin { left: 6, right: 3, top: 3, bottom: 3 })
                    .inner_margin(Margin::same(0)),
            )
            .show(ctx, |ui| {
                if !self.session.scratch_pads.is_empty() {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    draw_pad_tabs(ui, &self.session, &mut actions);
                }
                draw_arrange(
                    ui,
                    &mut self.session,
                    &mut self.arrange,
                    ArrangeCtx {
                        tool: self.tool,
                        pool: &self.engine.audio_pool,
                        playhead,
                        playing: self.engine.transport_playing(),
                        tracks: &self.track_sel,
                        dragging_plugin: &mut self.dragging_plugin,
                        file_hover,
                        allow_drop,
                        recording_from: self.recorder.as_ref().map(|r| r.shown_from()),
                        open_editor_ids: &open_editor_ids,
                        parameters: &parameters,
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
            self.engine.on_asio(),
            &self.devices,
            &self.midi_ports,
            &mut self.plugin_cache,
            &mut self.new_scan_path_input,
            &mut self.prefs,
            &mut actions,
        );

        if let Some(e) = self.engine.asio_error.take() {
            self.audio_alert = Some(e);
        }
        if let Some(msg) = &self.audio_alert {
            let mut close = false;
            egui::Modal::new(egui::Id::new("audio_alert")).show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(egui::RichText::new("オーディオデバイスに接続できません").strong());
                ui.label(msg.as_str());
                ui.label(format!("{} で再生しています", self.engine.active_output_name));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("再試行").clicked() {
                        actions.push(UiAction::ApplyAudioMidiSettings);
                        close = true;
                    }
                    if ui.button("OK").clicked() {
                        close = true;
                    }
                });
            });
            if close {
                self.audio_alert = None;
            }
        }

        if let Some((kind, text)) = draw_prompt(ctx, &mut self.prompt) {
            self.answer_prompt(kind, &text);
        }
        if let Some(pick) = draw_finder(ctx, &mut self.finder, &self.session) {
            self.picked(pick, &mut actions);
        }
        self.draw_recording_windows(ctx);
        draw_event_fx(
            ctx,
            &mut self.event_fx,
            &self.session,
            &self.plugin_cache.plugins,
            &open_editor_ids,
            &mut actions,
        );
        self.draw_render_windows(ctx);
        self.draw_mixer_windows(ctx, &open_editor_ids, &mut actions);
        self.draw_song_windows(ctx);
        let busy = self.recorder.is_some() || self.render_job.is_some()
            || self.song_window.is_some() || self.quit_confirmed;
        if self.updates.draw(ctx, busy) {
            self.leave_song(Leave::Update);
        }

        // Floating drag-and-drop ghost pill
        let ghost = self
            .dragging_plugin
            .as_ref()
            .map(|p| p.name.clone())
            .or_else(|| {
                let file = self.dragging_file.as_deref()?.file_name()?;
                Some(file.to_string_lossy().to_string())
            });
        if let Some(name) = ghost {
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
                    crate::theme::rad(3),
                    crate::theme::skin(Color32::from_rgba_unmultiplied(16, 52, 70, 240), crate::theme::alpha(crate::theme::mix_color(S1Colors::BG_APP(), S1Colors::ACCENT(), 0.2), 240)),
                    Stroke::new(1.0_f32, S1Colors::ACCENT()),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    format!("+ {}", name),
                    FontId::proportional(11.0),
                    Color32::WHITE,
                );
            }
            if ctx.input(|i| i.pointer.any_released()) {
                self.dragging_plugin = None;
                // A file from the browser lands where it is dropped
                if let Some(path) = self.dragging_file.take() {
                    let target = ctx
                        .pointer_interact_pos()
                        .map(|p| self.arrange.drop_target(p));
                    let place = match target {
                        Some(DropTarget::Track(id, TrackKind::Audio, beat)) => {
                            Some((Some(id), beat))
                        }
                        Some(DropTarget::Track(_, _, beat) | DropTarget::NewTrack(beat)) => {
                            Some((None, beat))
                        }
                        _ => None,
                    };
                    if let Some((track_id, beat)) = place {
                        actions.push(UiAction::ImportAudioFiles {
                            paths: vec![path],
                            track_id,
                            beat,
                        });
                    }
                }
            }
        }

        let detached = self.draw_detached(ctx, &levels, playhead, &mut actions);
        self.detached_typing = detached.typing;
        let activity = Activity::of(ctx).merge(detached);

        let had_actions = !actions.is_empty();
        self.follow_groups(&linked);
        let automated = self.automation_end(activity.down);
        self.handle_actions(actions);
        if !activity.down {
            self.stop_listening();
        }
        self.sync_track_selection();
        self.follow_selection_arm();
        self.follow_selection_loop();
        self.poll_recording();
        self.watch_audio_device();
        self.retro.extend(self.engine.drain_retro());
        let old = self.retro.len().saturating_sub(4096);
        self.retro.drain(..old);
        // Keys released while another window has the keyboard never arrive
        let focused = ctx.input(|i| i.focused);
        if std::mem::replace(&mut self.had_focus, focused) && !focused {
            if let Some(keyboard) = &mut self.qwerty {
                let released = keyboard.release_all();
                self.send_midi(released);
            }
        }
        let editor_shown = self.editor_shown() && self.editor.track.is_some();
        self.editor.release_previews(&self.engine, editor_shown);
        // Media keys reach us without an egui event
        let had_actions = had_actions || ran_key;
        if had_actions || activity.active || automated {
            self.adopt_event_fx();
            self.engine.sync_session(&self.session);
        }
        if had_actions || activity.edited {
            self.history_dirty = true;
        }
        // The pen's velocity is kept like a setting, once a drag on it is over
        if !activity.down && self.prefs.pen_velocity != self.editor.pen.velocity {
            self.prefs.pen_velocity = self.editor.pen.velocity;
            if !self.ui_only {
                self.prefs.save();
            }
        }
        // One undo step per finished gesture (not while dragging or typing)
        if self.history_dirty && !activity.down && !activity.typing && !self.automation.writing() {
            self.commit_history();
        }

        self.sync_melodyne();
        self.sync_editor_tabs();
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

/// Puts the settings a slot carries into its freshly loaded plugin.
fn apply_state(inst: &mut PluginInstance, slot: &InsertSlot) {
    if let Some(ref hex) = slot.state_hex {
        inst.load_state_hex(hex);
        inst.refresh_latency();
    }
}

/// The tab that takes over when `gone` is removed: the next one that can be
/// shown, else the nearest before it.
fn neighbour_tab(
    rack: &[InsertSlot],
    gone: InsertId,
    shows: impl Fn(&InsertSlot) -> bool,
) -> Option<InsertId> {
    let at = rack.iter().position(|s| s.id == gone)?;
    let after = rack[at + 1..].iter();
    after
        .chain(rack[..at].iter().rev())
        .find(|s| shows(s))
        .map(|s| s.id)
}

fn find_open_rack_window(
    rack: &[InsertSlot],
    insert_id: InsertId,
    window: impl Fn(InsertId) -> Option<isize>,
) -> Option<(InsertId, isize)> {
    rack.iter().find_map(|slot| {
        if slot.id == insert_id {
            return None;
        }
        window(slot.id).map(|hwnd| (slot.id, hwnd))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::plugin::PluginFormat;

    fn slot(id: InsertId) -> InsertSlot {
        InsertSlot {
            id,
            plugin: PluginDescriptor {
                name: format!("Plugin {id}"),
                vendor: String::new(),
                category: PluginCategory::Effect,
                subcategories: String::new(),
                cid_hex: String::new(),
                path: PathBuf::new(),
                binary_path: PathBuf::new(),
                format: PluginFormat::Vst3,
            },
            enabled: true,
            state_hex: None,
            deactivated: false,
        }
    }

    #[test]
    fn added_plugin_finds_open_window_in_same_rack() {
        let rack = [slot(1), slot(2), slot(3)];
        // Closed windows are skipped, as is the plugin itself.
        let window = |id| match id {
            2 => Some(200),
            3 => Some(300),
            _ => None,
        };
        assert_eq!(find_open_rack_window(&rack, 3, window), Some((2, 200)));
        assert_eq!(find_open_rack_window(&rack, 2, window), Some((3, 300)));
        assert_eq!(find_open_rack_window(&rack, 3, |_| None), None);
    }

    #[test]
    fn a_deleted_tab_hands_over_to_its_neighbour() {
        let mut rack = [slot(1), slot(2), slot(3), slot(4)];
        rack[2].deactivated = true;
        let next = |rack: &[InsertSlot], gone| neighbour_tab(rack, gone, |s| !s.deactivated);
        assert_eq!(next(&rack, 1), Some(2));
        // Past the one that cannot be shown
        assert_eq!(next(&rack, 2), Some(4));
        // The last one: the nearest before it
        assert_eq!(next(&rack, 4), Some(2));
        assert_eq!(next(&rack[..1], 1), None);
    }

    #[test]
    fn a_removed_plugin_leaves_its_rack_and_event() {
        let mut session = Session::new_song();
        let mut track = session.create_track("t", TrackKind::Audio);
        track.inserts = vec![slot(1), slot(2)];
        session.tracks.push(track);
        session.master.inserts = vec![slot(3)];
        session.remove_slot(1);
        session.remove_slot(3);
        let left: Vec<InsertId> = session.all_slots().map(|s| s.id).collect();
        assert_eq!(left, vec![2]);
        assert!(session.slot_rack(1).is_none());
    }

    /// `restore_snapshot` / `new_song` / `load_session` use these two helpers.
    #[test]
    fn undo_moves_the_pen_only_when_the_grid_changed() {
        let mut editor = crate::ui::piano_roll::EditorState::default();
        // Undo of a note edit: the grid is the same, the hand-set length stays
        editor.pen.length = 0.75;
        editor.follow_restored_grid(0.25, 0.25);
        assert_eq!(editor.pen.length, 0.75);
        // Undo that brings another grid back
        editor.follow_restored_grid(0.25, 1.0);
        assert_eq!(editor.pen.length, 1.0);
        // New song / loaded song: the pen takes the song's grid
        let session = Session::new_song();
        editor.pen.length = 0.75;
        editor.follow_grid(session.quantize.grid());
        assert_eq!(editor.pen.length, session.quantize.grid());
    }
}
