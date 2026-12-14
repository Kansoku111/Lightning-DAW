//! Running commands: from the keys (where the user is working) and from menus
//! (the area used last).

use super::LightningDawApp;
use crate::model::markers::parse_position;
use crate::model::quantize::{grid_name, Quantize};
use crate::model::range::{extent, TimeRange};
use crate::model::session::{ClipId, TrackId, TrackKind, BEATS_PER_BAR};
use crate::ui::command::{self, Cmd, Dir, NavMode};
use crate::ui::export::ExportKind;
use crate::ui::keys;
use crate::ui::prompt::{Prompt, PromptKind};
use crate::ui::selection::step_target;
use crate::ui::finder::FinderKind;
use crate::ui::{format_bbt, BrowserTab, EditArea, EditCmd, LowerView, UiAction};

/// The grid in beats for keys 1-6: 1/1, 1/2, 1/4, 1/8, 1/16, 1/32.
fn grid_for_key(n: u8) -> f64 {
    4.0 / f64::from(1u32 << (n.clamp(1, 6) - 1))
}

impl LightningDawApp {
    /// Runs the commands of the keys pressed since the last frame.
    /// Returns true when there was one.
    pub(super) fn handle_keys(&mut self, typing: bool, actions: &mut Vec<UiAction>) -> bool {
        let mut ran = false;
        for press in keys::take() {
            // While rendering only Esc works: it stops the render
            if self.render_job.is_some() {
                if press.down && command::lookup(&press) == Some(Cmd::Cancel) {
                    self.end_render(true);
                    ran = true;
                }
                continue;
            }
            // A plugin window passes on only its own few keys (see keys::msg_hook)
            if press.window != 0 {
                let cmd = command::lookup(&press).filter(|_| press.down);
                if let Some(cmd) = cmd.filter(|_| self.song_window.is_none()) {
                    self.key_window = press.window;
                    self.run(cmd, self.focused_area(), actions);
                    self.key_window = 0;
                    ran = true;
                }
                continue;
            }
            // The QWERTY keyboard takes its keys before the shortcuts; releases
            // always reach it so no note hangs
            if let Some(keyboard) = self.qwerty.as_mut().filter(|_| !typing || !press.down) {
                if let Some(events) = keyboard.key(&press) {
                    self.send_midi(events);
                    ran = true;
                    continue;
                }
            }
            if !press.down {
                continue;
            }
            // Arrow keys while a note is held change it (Domino)
            if !typing && !press.mods.alt && self.editor.drag_key(press.vk, press.mods.shift) {
                ran = true;
                continue;
            }
            // Step input: ← → step back and on
            let plain = !press.mods.ctrl && !press.mods.shift && !press.mods.alt;
            if !typing && plain && self.step_input_active() && self.editor.step_key(press.vk) {
                ran = true;
                continue;
            }
            let Some(cmd) = command::lookup(&press) else {
                continue;
            };
            // While typing only Save works
            if typing && cmd != Cmd::Save {
                continue;
            }
            // A song window is answered first: its Enter must not start playback
            if self.song_window.is_some() && cmd != Cmd::Cancel {
                continue;
            }
            let area = self.focused_area();
            self.key_window = press.window;
            self.run(cmd, area, actions);
            self.key_window = 0;
            ran = true;
        }
        ran
    }

    fn focused_area(&self) -> Option<EditArea> {
        if self.editor.focused && self.editor_shown() {
            Some(EditArea::Editor)
        } else if self.arrange.focused {
            Some(EditArea::Arrange)
        } else {
            None
        }
    }

    /// `area`: where the user is working. Edit commands need one.
    pub(super) fn run(&mut self, cmd: Cmd, area: Option<EditArea>, actions: &mut Vec<UiAction>) {
        let in_editor = area == Some(EditArea::Editor) && self.editor_shown();
        let pos = self.engine.transport_position();
        let selected_range = extent(&self.arrange.ranges)
            .or_else(|| self.session.events_span(self.arrange.events.items()));
        match cmd {
            // ---- File ----
            Cmd::NewSong => actions.push(UiAction::NewSong),
            Cmd::OpenSong => actions.push(UiAction::OpenSession),
            Cmd::ImportFile => actions.push(UiAction::ImportAudioDialog),
            Cmd::Save => actions.push(UiAction::SaveSession),
            Cmd::Options => self.show_settings = true,
            Cmd::SongSetup => self.open_song_setup(),
            Cmd::CloseSong => actions.push(UiAction::CloseSong),
            Cmd::SaveNewVersion => self.ask_new_version(),
            Cmd::ImportSongData => actions.push(UiAction::ImportSongData),
            Cmd::AddTracks => self.open_add_tracks(),
            Cmd::CopyLoopToPad => self.copy_loop_to_pad(),
            Cmd::AlignLyrics => self.align_lyric(),
            Cmd::InsertBendMarker => self.insert_bend_markers(),
            Cmd::InsertPattern => actions.push(UiAction::CreatePattern {
                track_id: self.selected_track_id,
                beat: (pos / BEATS_PER_BAR).floor() * BEATS_PER_BAR,
            }),
            Cmd::Quit => self.leave_song(crate::ui::song_windows::Leave::Quit),

            // ---- View ----
            Cmd::Editor => self.toggle_view(LowerView::Editor),
            Cmd::Console => self.toggle_view(LowerView::Console),
            Cmd::DetachedEditor => self.toggle_detached(LowerView::Editor),
            Cmd::DetachedConsole => self.toggle_detached(LowerView::Console),
            Cmd::FloatingWindows => self.toggle_floating(),
            Cmd::OptionalViews => self.toggle_optional_views(),
            Cmd::Fullscreen => self.fullscreen_requested = true,
            Cmd::ShowPool => self.show_browser_tab(BrowserTab::Pool),
            Cmd::Search => {
                self.show_browser = true;
                self.browser.focus_search = true;
            }
            Cmd::FindCommand => self.open_finder(FinderKind::Commands),
            Cmd::FindTrack => self.open_finder(FinderKind::Tracks),
            Cmd::FindChannel => self.open_finder(FinderKind::Channels),
            Cmd::Shortcuts => self.open_finder(FinderKind::Shortcuts),
            Cmd::ContextHelp => {
                let place = self.place();
                self.open_finder(FinderKind::Help(place));
            }
            Cmd::UndoVisibility => self.step_visibility(true),
            Cmd::RedoVisibility => self.step_visibility(false),
            Cmd::NarrowConsole => self.console_narrow = !self.console_narrow,
            Cmd::Browser => self.show_browser = !self.show_browser,
            Cmd::ShowInstruments => self.show_browser_tab(BrowserTab::Instruments),
            Cmd::ShowEffects => self.show_browser_tab(BrowserTab::Effects),
            Cmd::InstrumentEditor => {
                let tid = self.selected_track_id;
                if let Some(ins) = self
                    .session
                    .find_track(tid)
                    .and_then(|t| t.instrument.as_ref())
                {
                    actions.push(UiAction::OpenPluginEditor { insert_id: ins.id });
                }
            }
            Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::ZoomFull
            | Cmd::ZoomInV
            | Cmd::ZoomOutV
            | Cmd::ZoomLoop
            | Cmd::ZoomSelection
            | Cmd::ZoomSelectionH
            | Cmd::UndoZoom
            | Cmd::RedoZoom
            | Cmd::ToggleZoom
            | Cmd::StoreZoom => self.zoom(cmd, in_editor),
            Cmd::Snap => {
                if in_editor {
                    self.editor.snap = !self.editor.snap;
                } else {
                    self.arrange.snap = !self.arrange.snap;
                }
            }
            Cmd::Autoscroll => self.arrange.follow = !self.arrange.follow,
            // One tool for the whole app
            Cmd::Tool(tool) => {
                self.tool = tool;
                self.editor.tool = tool;
            }
            Cmd::CreateRanges => self.create_ranges(),
            Cmd::CreateRangesOnTracks => self.create_ranges_on_tracks(),
            Cmd::SplitRange => self.cut_out_ranges(),
            Cmd::ShrinkRange => self.shrink_ranges(),
            Cmd::DeleteTime | Cmd::InsertSilence => self.edit_time(cmd),
            Cmd::ToggleRipple => {
                self.session.ripple_edit = !self.session.ripple_edit;
                self.report_toggle("リップル編集", self.session.ripple_edit);
            }

            // ---- Transport ----
            Cmd::TogglePlay => self.toggle_play(),
            Cmd::Play => self.play(),
            Cmd::Stop => self.stop(),
            Cmd::Record => actions.push(UiAction::ToggleRecord),
            Cmd::RetrospectiveRecord => self.recall_retrospective(),
            Cmd::Autopunch => {
                self.session.record.autopunch = !self.session.record.autopunch;
                self.report_toggle("オートパンチ", self.session.record.autopunch);
            }
            Cmd::Preroll => {
                self.session.record.preroll = !self.session.record.preroll;
                self.report_toggle("プリロール", self.session.record.preroll);
            }
            Cmd::Precount => {
                self.session.record.precount = !self.session.record.precount;
                self.report_toggle("プリカウント", self.session.record.precount);
            }
            Cmd::RecordPanel => self.record_panel = !self.record_panel,
            Cmd::AllNotesOff => self.all_notes_off(),
            Cmd::QwertyKeyboard => self.set_qwerty(self.qwerty.is_none()),
            Cmd::ExportMixdown => self.open_export(ExportKind::Mix),
            Cmd::ExportStems => self.open_export(ExportKind::Stems),
            Cmd::ExportMidi => self.open_export(ExportKind::Midi),
            Cmd::ExportProject => self.open_export(ExportKind::Project),
            Cmd::Bounce => self.bounce_selection(),
            Cmd::BounceToNewTrack => self.bounce_to_new_track(),
            Cmd::EventVolume { up, fine } => {
                let step = if fine { 0.1 } else { 1.0 };
                self.change_event_volume(if up { step } else { -step });
            }
            Cmd::Normalize => self.normalize_events(),
            Cmd::Reverse => self.reverse_events(),
            Cmd::Autofades => self.autofade_events(),
            Cmd::EventFx => self.toggle_event_fx(),
            Cmd::EditMelodyne => self.edit_with_melodyne(),
            Cmd::RemoveMelodyne => self.remove_melodyne(),
            Cmd::ShowEnvelopes
            | Cmd::AutomationRead
            | Cmd::AutomationTouch
            | Cmd::NextParameter
            | Cmd::PreviousParameter
            | Cmd::TransformRange
            | Cmd::ShowCurrentParameter
            | Cmd::AssignParameter => self.automation_command(cmd),
            Cmd::ChannelEditor
            | Cmd::GroupTracks
            | Cmd::DissolveGroup
            | Cmd::NextBank
            | Cmd::PreviousBank
            | Cmd::Scenes
            | Cmd::Scene(_)
            | Cmd::SuspendAllGroups
            | Cmd::SuspendGroup
            | Cmd::SuspendGroupNumber(_)
            | Cmd::NextPreset
            | Cmd::PreviousPreset => self.mixer_command(cmd),
            Cmd::NextLayer => self.step_layers(true),
            Cmd::PreviousLayer => self.step_layers(false),
            Cmd::CopyToTrack => self.copy_layer_range(),
            Cmd::Rewind | Cmd::RewindBar => {
                self.engine.transport_locate((pos - BEATS_PER_BAR).max(0.0))
            }
            Cmd::Forward | Cmd::ForwardBar => self.engine.transport_locate(pos + BEATS_PER_BAR),
            Cmd::ReturnToZero => self.engine.transport_locate(0.0),
            Cmd::Loop => self.session.loop_enabled = !self.session.loop_enabled,
            Cmd::Click => self.session.metronome_enabled = !self.session.metronome_enabled,
            Cmd::GotoLoopStart => self.engine.transport_locate(self.session.loop_start),
            Cmd::GotoLoopEnd => self.engine.transport_locate(self.session.loop_end),
            Cmd::SetLoopStart => {
                self.session.loop_start = pos;
                if self.session.loop_end <= pos {
                    self.session.loop_end = pos + BEATS_PER_BAR;
                }
            }
            Cmd::SetLoopEnd => {
                if pos > 0.0 {
                    self.session.loop_end = pos;
                    if self.session.loop_start >= pos {
                        self.session.loop_start = (pos - BEATS_PER_BAR).max(0.0);
                    }
                }
            }
            Cmd::LocateSelection => {
                if let Some((start, _)) = selected_range {
                    self.engine.transport_locate(start);
                }
            }
            Cmd::LoopSelection | Cmd::LoopSelectionSnapped => {
                if let Some((mut start, mut end)) = selected_range {
                    if cmd == Cmd::LoopSelectionSnapped && self.arrange.snap {
                        let unit = self.arrange.snap_unit();
                        start = (start / unit + 1e-6).floor() * unit;
                        end = (end / unit - 1e-6).ceil() * unit;
                    }
                    self.session.loop_start = start;
                    self.session.loop_end = end;
                    self.session.loop_enabled = true;
                }
            }

            Cmd::ReturnOnStop => {
                self.session.return_on_stop = !self.session.return_on_stop;
                self.report_toggle("停止で再生開始位置に戻る", self.session.return_on_stop);
            }
            Cmd::SetPlayStart => {
                self.session.play_start = Some(pos);
                self.session.play_start_enabled = true;
            }
            Cmd::PlayStartMarker => {
                let on = !self.session.play_start_enabled;
                self.session.play_start_enabled = on;
                if on && self.session.play_start.is_none() {
                    self.session.play_start = Some(pos);
                }
                self.report_toggle("再生開始マーカー", on);
            }
            Cmd::GotoTime => {
                self.prompt = Some(Prompt::new(PromptKind::GotoTime, format_bbt(pos)));
            }
            Cmd::LocateMouse => {
                if let Some(beat) = self.pointer_beat() {
                    self.engine.transport_locate(beat);
                }
            }
            Cmd::PreviousHotspot => {
                let to = self.session.previous_hotspot(pos, self.track_sel.items());
                self.locate_found(to);
            }
            Cmd::NextEvent => {
                let to = self.session.next_event_start(pos, self.track_sel.items());
                self.locate_found(to);
            }
            Cmd::PreviousEvent => {
                let to = self.session.previous_event_start(pos, self.track_sel.items());
                self.locate_found(to);
            }

            // ---- Markers ----
            Cmd::InsertMarker => {
                self.session.add_marker(pos, "");
            }
            Cmd::InsertNamedMarker => {
                self.prompt = Some(Prompt::new(PromptKind::NewMarker(pos), ""));
            }
            Cmd::StartEndToSelection => {
                if let Some((start, end)) = selected_range {
                    self.session.song_start = Some(start);
                    self.session.song_end = Some(end);
                }
            }
            Cmd::NextMarker => {
                let to = self.session.next_marker(pos);
                self.locate_found(to);
            }
            Cmd::PreviousMarker => {
                let to = self.session.previous_marker(pos);
                self.locate_found(to);
            }
            Cmd::RecallMarker => {
                self.prompt = Some(Prompt::new(PromptKind::RecallMarker, ""));
            }
            Cmd::Marker(n) => self.recall_marker(n as usize),

            // ---- Tracks and events ----
            Cmd::Mute | Cmd::Solo | Cmd::Monitor => self.toggle_tracks(cmd),
            Cmd::PreviousChannel => self.step_channel(-1, true),
            Cmd::NextChannel => self.step_channel(1, true),
            Cmd::Nav(dir, mode) => self.navigate(dir, mode, in_editor),
            Cmd::RemoveTrack => {
                if self.selected_track_id != 0 {
                    actions.push(UiAction::DeleteTrack(self.selected_track_id));
                }
            }
            Cmd::GlobalMute => actions.push(UiAction::ClearAllMutes),
            Cmd::GlobalSolo => actions.push(UiAction::ClearAllSolos),
            Cmd::InsertPart => {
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
            Cmd::ToggleEventMute => {
                self.cut_out_ranges();
                self.toggle_event_mute();
            }

            // ---- Selection ----
            Cmd::FocusNext => self.navigate(Dir::Right, NavMode::Move, in_editor),
            Cmd::FocusPrevious => self.navigate(Dir::Left, NavMode::Move, in_editor),
            Cmd::Cancel => self.cancel(),
            Cmd::SelectOnTracks => {
                let tracks = self.track_sel.items().to_vec();
                let on = self.all_events(|t, _| tracks.contains(&t));
                self.arrange.events.set_all(on);
            }
            Cmd::DeselectOnTracks => {
                let tracks = self.track_sel.items().to_vec();
                let on = self.all_events(|t, _| tracks.contains(&t));
                self.arrange.events.retain(|id| !on.contains(id));
            }
            Cmd::SelectFromStart | Cmd::SelectToEnd => {
                let current = self
                    .arrange
                    .events
                    .focus()
                    .and_then(|id| self.session.find_clip(id))
                    .map(|(_, c)| c.start);
                if let Some(current) = current {
                    let before = cmd == Cmd::SelectFromStart;
                    let picked = self.all_events(|_, c| {
                        if before {
                            c.start <= current
                        } else {
                            c.start >= current
                        }
                    });
                    self.arrange.events.set_all(picked);
                }
            }
            Cmd::SelectInLoop => {
                let (start, end) = (self.session.loop_start, self.session.loop_end);
                let picked = self.all_events(|_, c| c.start < end && c.end() > start);
                self.arrange.events.set_all(picked);
            }
            Cmd::LoopFollowsSelection => {
                let on = !self.session.loop_follows_selection;
                self.session.loop_follows_selection = on;
                // Apply to what is already selected
                self.loop_selection.clear();
                self.report_toggle("ループ範囲を選択に合わせる", on);
            }
            Cmd::InvertSelection => {
                if let Some(area) = area {
                    actions.push(UiAction::Edit(EditCmd::InvertSelection, Some(area)));
                }
            }

            // ---- Editing ----
            Cmd::Undo => actions.push(UiAction::Undo),
            Cmd::Redo => actions.push(UiAction::Redo),
            Cmd::Edit(edit) => {
                if let Some(area) = area {
                    actions.push(UiAction::Edit(edit, Some(area)));
                }
            }
            Cmd::Grid(n) => {
                if in_editor {
                    let grid = grid_for_key(n);
                    self.editor.set_grid(&mut self.session.quantize, grid);
                }
            }
            Cmd::EventList => {
                if self.editor_shown() {
                    self.editor.events_shown = !self.editor.events_shown;
                }
            }
            Cmd::Notes(op) => {
                if self.editor_shown() && self.editor.track.is_some() {
                    self.editor.ops.push(op);
                }
            }
            Cmd::QuantizeProgram(n) => {
                self.editor.select_quantize_program(
                    &mut self.session.quantize,
                    usize::from(n.clamp(1, 7) - 1),
                );
                self.status_message = format!(
                    "クオンタイズ {}: {}",
                    Quantize::letter(self.session.quantize.current),
                    grid_name(self.session.quantize.grid())
                );
            }
        }
    }

    /// Create Ranges: one for each selected event.
    fn create_ranges(&mut self) {
        let ranges: Vec<TimeRange> = self
            .arrange
            .events
            .items()
            .iter()
            .filter_map(|id| self.session.find_clip(*id))
            .map(|(t, c)| TimeRange {
                track: t.id,
                start: c.start,
                end: c.end(),
            })
            .collect();
        if !ranges.is_empty() {
            self.arrange.events.clear();
            self.arrange.ranges = ranges;
        }
    }

    /// Create Ranges on Tracks: the selected time (or the loop) on every selected
    /// track.
    fn create_ranges_on_tracks(&mut self) {
        let (start, end) = extent(&self.arrange.ranges)
            .or_else(|| self.session.events_span(self.arrange.events.items()))
            .unwrap_or((self.session.loop_start, self.session.loop_end));
        let ranges: Vec<TimeRange> = self
            .shown_tracks()
            .into_iter()
            .filter(|id| self.track_sel.contains(id))
            .filter(|&id| self.session.find_track(id).is_some_and(|t| t.has_timeline()))
            .map(|track| TimeRange { track, start, end })
            .collect();
        if !ranges.is_empty() && end > start {
            self.arrange.events.clear();
            self.arrange.ranges = ranges;
        }
    }

    /// Size Range End to Hotspot Back: the end goes to the event edge, marker or
    /// loop end before it.
    fn shrink_ranges(&mut self) {
        let Some((first, last)) = extent(&self.arrange.ranges) else {
            return;
        };
        let tracks: Vec<TrackId> = self.arrange.ranges.iter().map(|r| r.track).collect();
        let Some(to) = self.session.previous_hotspot(last, &tracks) else {
            return;
        };
        if to <= first {
            return;
        }
        for r in &mut self.arrange.ranges {
            r.end = r.end.min(to);
        }
        self.arrange.ranges.retain(|r| r.end > r.start);
    }

    /// Delete Time / Insert Silence: on the range; without one, ask for the time
    /// and do it on every track.
    fn edit_time(&mut self, cmd: Cmd) {
        let ranges = std::mem::take(&mut self.arrange.ranges);
        if ranges.is_empty() {
            let kind = if cmd == Cmd::DeleteTime {
                PromptKind::DeleteTime
            } else {
                PromptKind::InsertSilence
            };
            let text = format!(
                "{} {}",
                format_bbt(self.session.loop_start),
                format_bbt(self.session.loop_end)
            );
            self.prompt = Some(Prompt::new(kind, text));
            return;
        }
        // Markers and the loop follow when the range covers every shown track
        let song_wide = self
            .shown_tracks()
            .into_iter()
            .filter(|&id| self.session.find_track(id).is_some_and(|t| t.has_timeline()))
            .all(|id| ranges.iter().any(|r| r.track == id));
        if cmd == Cmd::DeleteTime {
            self.session.delete_time(&ranges, song_wide);
        } else {
            self.session.insert_silence(&ranges, song_wide);
        }
    }

    /// The time typed for Delete Time / Insert Silence, on every track.
    fn edit_typed_time(&mut self, kind: PromptKind, text: &str) {
        let bpm = self.session.bpm;
        let mut typed = text.split_whitespace().map(|t| parse_position(t, bpm));
        let (Some(Some(start)), Some(Some(end))) = (typed.next(), typed.next()) else {
            self.status_message = "開始と終了を入力してください".to_string();
            return;
        };
        if end <= start {
            return;
        }
        let ranges: Vec<TimeRange> = self
            .session
            .tracks
            .iter()
            .filter(|t| t.has_timeline())
            .map(|t| TimeRange {
                track: t.id,
                start,
                end,
            })
            .collect();
        if kind == PromptKind::DeleteTime {
            self.session.delete_time(&ranges, true);
        } else {
            self.session.insert_silence(&ranges, true);
        }
    }

    /// Starts playback, from the play start marker while that is enabled.
    pub(super) fn play(&mut self) {
        if !self.engine.transport_playing() {
            self.play_origin = self.engine.transport_position();
            if self.session.play_start_enabled {
                if let Some(start) = self.session.play_start {
                    self.engine.transport_locate(start);
                    self.play_origin = start;
                }
            }
        }
        self.engine.transport_play();
    }

    /// Stop; stopping while stopped goes back to the beginning.
    pub(super) fn stop(&mut self) {
        let was_playing = self.engine.transport_playing();
        self.engine.transport_stop();
        if was_playing && self.session.return_on_stop {
            self.engine.transport_locate(self.play_origin);
        }
    }

    pub(super) fn toggle_play(&mut self) {
        if self.engine.transport_playing() {
            self.stop();
        } else {
            self.play();
        }
    }

    /// Moves the cursor and scrolls the arrangement to it.
    pub(super) fn locate(&mut self, beat: f64) {
        self.engine.transport_locate(beat);
        self.arrange.reveal(beat);
    }

    fn locate_found(&mut self, beat: Option<f64>) {
        if let Some(beat) = beat {
            self.locate(beat);
        }
    }

    /// `number`: counted from 1.
    fn recall_marker(&mut self, number: usize) {
        let marker = number.checked_sub(1).and_then(|i| self.session.markers.get(i));
        let beat = marker.map(|m| m.beat);
        self.locate_found(beat);
    }

    /// The song position under the mouse, in the arrangement or the editor.
    fn pointer_beat(&self) -> Option<f64> {
        let in_editor = if self.editor_float.detached {
            self.editor_pointer
        } else {
            self.pointer
        };
        let editor = in_editor
            .filter(|_| self.editor_shown())
            .and_then(|p| self.editor.beat_at_pointer(p, self.session.quantize.grid()));
        editor.or_else(|| self.pointer.and_then(|p| self.arrange.beat_at_pointer(p)))
    }

    pub(super) fn answer_prompt(&mut self, kind: PromptKind, text: &str) {
        match kind {
            PromptKind::NewMarker(beat) => {
                self.session.add_marker(beat, text.trim());
            }
            PromptKind::RenameMarker(id) => {
                if let Some(m) = self.session.markers.iter_mut().find(|m| m.id == id) {
                    m.name = text.trim().to_string();
                }
            }
            PromptKind::RecallMarker => {
                if let Ok(n) = text.trim().parse() {
                    self.recall_marker(n);
                }
            }
            PromptKind::GotoTime => match parse_position(text, self.session.bpm) {
                Some(beat) => self.locate(beat),
                None => self.status_message = format!("位置が読めません: {}", text.trim()),
            },
            PromptKind::DeleteTime | PromptKind::InsertSilence => {
                self.edit_typed_time(kind, text);
            }
            PromptKind::SuspendGroup => self.suspend_group_named(text),
            PromptKind::RenameGroup(id) => {
                let group = self.session.groups.iter_mut().find(|g| g.id == id);
                if let Some(group) = group.filter(|_| !text.trim().is_empty()) {
                    group.name = text.trim().to_string();
                }
            }
            PromptKind::NewVersion => self.save_version(text),
            PromptKind::NewLyric(beat) => {
                self.arrange.selected_lyric = self.session.add_words(beat, text).first().copied();
            }
            PromptKind::EditLyric(id) => {
                let text = text.trim();
                if text.is_empty() {
                    self.session.lyrics.retain(|l| l.id != id);
                } else if let Some(l) = self.session.lyrics.iter_mut().find(|l| l.id == id) {
                    l.text = text.to_string();
                }
            }
            PromptKind::RenamePad(id) => {
                let name = text.trim();
                if let Some(pad) = self.session.scratch_pads.iter_mut().find(|p| p.id == id) {
                    if !name.is_empty() {
                        pad.name = name.to_string();
                    }
                }
            }
            PromptKind::RenameScene(index) => {
                let scene = self.session.scenes.get_mut(index);
                if let Some(scene) = scene.filter(|_| !text.trim().is_empty()) {
                    scene.name = text.trim().to_string();
                }
            }
        }
    }

    /// Replace Event With Next / Previous Layer, for the selected events (or
    /// what is inside the ranges).
    fn step_layers(&mut self, forward: bool) {
        let ids = if self.arrange.ranges.is_empty() {
            self.arrange.events.items().to_vec()
        } else {
            self.session.split_ranges(&self.arrange.ranges)
        };
        if ids.is_empty() {
            return;
        }
        let mut now = Vec::new();
        let mut stepped = false;
        for id in ids {
            match self.session.step_layer(id, forward) {
                Some(made) => {
                    stepped = true;
                    now.extend(made);
                }
                None => now.push(id),
            }
        }
        if !stepped {
            self.status_message = "差し替えられるテイクがありません".to_string();
        }
        if self.arrange.ranges.is_empty() {
            self.arrange.events.set_all(now);
        }
    }

    /// Copy Ranges to Track: the stretch selected on a layer.
    fn copy_layer_range(&mut self) {
        if let Some(r) = self.arrange.layer_range {
            self.session.take_from_layer(r.track, r.layer, r.start, r.end);
        }
    }

    pub(super) fn report_toggle(&mut self, what: &str, on: bool) {
        self.status_message = format!("{}: {}", what, if on { "オン" } else { "オフ" });
    }

    /// Home / End / Page Up / Page Down: the song cursor.
    fn move_cursor(&mut self, dir: Dir, in_editor: bool) {
        let pos = self.engine.transport_position();
        let page = if in_editor {
            self.editor.view_beats()
        } else {
            self.arrange.view_beats()
        };
        match dir {
            Dir::Home => self.locate(self.session.start_position()),
            Dir::End => self.locate(self.session.end_position()),
            Dir::PageUp | Dir::PageDown => {
                let delta = if dir == Dir::PageUp { -page } else { page };
                let to = (pos + delta).max(0.0);
                self.engine.transport_locate(to);
                let scroll = if in_editor {
                    &mut self.editor.scroll_beats
                } else {
                    &mut self.arrange.scroll_beats
                };
                *scroll = (*scroll + to - pos).max(0.0);
            }
            _ => {}
        }
    }

    /// Arrow, Home / End and Page keys. Without a modifier Home / End / Page move
    /// the song cursor; arrows pick notes, events or tracks.
    fn navigate(&mut self, dir: Dir, mode: NavMode, in_editor: bool) {
        let cursor_key = matches!(dir, Dir::Home | Dir::End | Dir::PageUp | Dir::PageDown);
        if cursor_key && mode == NavMode::Move {
            self.move_cursor(dir, in_editor);
        } else if in_editor {
            let list = self.editor.events_shown && self.editor.list_focused;
            match (dir, mode) {
                // In the event list Up / Down go along the rows
                (Dir::Up | Dir::Down, _) if list => {
                    self.editor.pending.push(EditCmd::Navigate(dir, mode))
                }
                // Up / Down move the notes: a semitone, with Shift an octave
                (Dir::Up | Dir::Down, NavMode::Move | NavMode::Extend) => {
                    let step = if mode == NavMode::Extend { 12 } else { 1 };
                    let step = if dir == Dir::Up { step } else { -step };
                    self.editor.pending.push(EditCmd::Transpose(step));
                }
                (Dir::Up | Dir::Down, _) => {}
                _ => self.editor.pending.push(EditCmd::Navigate(dir, mode)),
            }
        } else if matches!(dir, Dir::Up | Dir::Down) {
            self.navigate_tracks(dir, mode);
        } else {
            self.navigate_events(dir, mode);
        }
    }

    /// Selects events along the track of the focused event (or the current track).
    fn navigate_events(&mut self, dir: Dir, mode: NavMode) {
        let focus = self.arrange.events.focus();
        let on = focus.and_then(|id| self.session.find_clip(id));
        let focus = on.map(|(_, c)| c.id);
        let track = on.map_or(self.selected_track_id, |(t, _)| t.id);
        let Some(track) = self.session.find_track(track) else {
            return;
        };
        let mut order: Vec<(f64, ClipId)> = track.clips.iter().map(|c| (c.start, c.id)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let cursor = self.engine.transport_position();
        let Some(to) = step_target(&order, focus, dir, self.arrange.view_beats(), cursor) else {
            return;
        };
        let ids: Vec<ClipId> = order.iter().map(|e| e.1).collect();
        // With nothing focused yet there is no range to extend
        let mode = match (focus, mode) {
            (None, NavMode::Extend | NavMode::Add) => NavMode::Move,
            _ => mode,
        };
        self.arrange.events.go(&ids, to, mode);
        if mode != NavMode::Focus && !self.modifiers.alt {
            let all = self.session.with_group_events(self.arrange.events.items());
            self.arrange.events.set_all(all);
        }
        if let Some(beat) = self.session.find_clip(to).map(|(_, c)| c.start) {
            self.arrange.reveal(beat);
        }
    }

    fn navigate_tracks(&mut self, dir: Dir, mode: NavMode) {
        let step = if dir == Dir::Up { -1 } else { 1 };
        if mode == NavMode::Move {
            self.step_channel(step, false);
            return;
        }
        let order = self.shown_tracks();
        let from = self.track_sel.focus().unwrap_or(self.selected_track_id);
        let Some(at) = order.iter().position(|id| *id == from) else {
            return;
        };
        let to = order[at.saturating_add_signed(step).min(order.len() - 1)];
        self.track_sel.go(&order, to, mode);
        if mode != NavMode::Focus {
            self.select_group_peers();
        }
        self.arrange.reveal_track = Some(to);
        // Keep the current track inside the selection
        if self.track_sel.contains(&to) {
            self.selected_track_id = to;
        }
    }

    /// Selects the previous / next track; `with_main`: Main comes after the last one.
    fn step_channel(&mut self, step: isize, with_main: bool) {
        let mut order = self.shown_tracks();
        if with_main {
            order.push(0);
        }
        if let Some(pos) = order.iter().position(|id| *id == self.selected_track_id) {
            let next = (pos as isize + step).clamp(0, order.len() as isize - 1);
            self.select_track(order[next as usize]);
            self.arrange.reveal_track = Some(order[next as usize]);
        } else if let Some(&first) = order.first() {
            self.select_track(first);
        }
    }

    pub(super) fn shown_tracks(&self) -> Vec<TrackId> {
        let ids = self.session.tracks.iter().map(|t| t.id);
        ids.filter(|id| !self.session.is_hidden(*id)).collect()
    }

    /// M / S / U on every selected track, following the current one.
    fn toggle_tracks(&mut self, cmd: Cmd) {
        let Some(current) = self.session.find_track(self.selected_track_id) else {
            return;
        };
        let on = !match cmd {
            Cmd::Mute => current.mute,
            Cmd::Solo => current.solo,
            _ => current.monitor,
        };
        let linked = self.session.link_snapshot();
        for &id in self.track_sel.items() {
            let Some(tr) = self.session.find_track_mut(id) else {
                continue;
            };
            match cmd {
                Cmd::Mute => tr.mute = on,
                Cmd::Solo if tr.kind != TrackKind::Master => tr.solo = on,
                Cmd::Monitor if tr.has_timeline() => tr.monitor = on,
                _ => {}
            }
        }
        self.follow_groups(&linked);
    }

    /// Mutes / unmutes the selected events, following the focused one.
    fn toggle_event_mute(&mut self) {
        let ids = self.arrange.events.items();
        let lead = self
            .arrange
            .events
            .focus()
            .filter(|f| ids.contains(f))
            .or_else(|| ids.first().copied());
        let Some(muted) = lead
            .and_then(|id| self.session.find_clip(id))
            .map(|(_, c)| c.muted)
        else {
            return;
        };
        for &id in self.arrange.events.items() {
            if let Some(c) = self.session.find_clip_mut(id) {
                c.muted = !muted;
            }
        }
    }

    /// Esc: give up a drag, or close the window that is open.
    fn cancel(&mut self) {
        if self.finder.take().is_some()
            || self.prompt.take().is_some()
            || self.export.take().is_some()
            || self.event_fx.take().is_some()
            || self.scenes.take().is_some()
            || self.song_window.take().is_some()
            || std::mem::take(&mut self.channel_editor)
            || self.arrange.lane.cancel(&mut self.session)
            || self.arrange.cancel_drag(&mut self.session)
        {
            return;
        }
        if self.editor.is_dragging() {
            self.editor.pending.push(EditCmd::CancelDrag);
        } else if self.show_settings {
            self.show_settings = false;
        } else {
            self.arrange.ranges.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::piano_roll::EditorState;

    #[test]
    fn keys_one_to_six_pick_one_whole_down_to_one_thirty_second() {
        let grids: Vec<f64> = (1..=6).map(grid_for_key).collect();
        assert_eq!(grids, vec![4.0, 2.0, 1.0, 0.5, 0.25, 0.125]);
        assert_eq!(grid_for_key(0), 4.0);
        assert_eq!(grid_for_key(9), 0.125);
    }

    /// What `Cmd::Grid(n)` does: the same helper the toolbar uses.
    #[test]
    fn grid_keys_bring_the_pen_length_along() {
        let mut editor = EditorState::default();
        let mut quantize = Quantize::default();
        for n in 1..=6 {
            editor.pen.length = 0.75;
            editor.set_grid(&mut quantize, grid_for_key(n));
            assert_eq!(quantize.grid(), grid_for_key(n));
            assert_eq!(editor.pen.length, grid_for_key(n));
        }
    }

    /// What `Cmd::QuantizeProgram(n)` does.
    #[test]
    fn quantize_program_keys_bring_the_pen_length_along() {
        let mut editor = EditorState::default();
        let mut quantize = Quantize::default();
        for n in 1..=7u8 {
            editor.pen.length = 0.75;
            editor.select_quantize_program(&mut quantize, usize::from(n - 1));
            assert_eq!(quantize.current, usize::from(n - 1));
            assert_eq!(editor.pen.length, quantize.grid());
        }
    }
}
