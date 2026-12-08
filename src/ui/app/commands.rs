//! Running commands: from the keys (where the user is working) and from menus
//! (the area used last).

use super::LightningDawApp;
use crate::model::markers::parse_position;
use crate::model::session::{TrackId, TrackKind, BEATS_PER_BAR};
use crate::ui::command::{self, Cmd, Dir, NavMode};
use crate::ui::keys;
use crate::ui::prompt::{Prompt, PromptKind};
use crate::ui::top_bar::toggle_lower;
use crate::ui::{format_bbt, BrowserTab, EditArea, EditCmd, LowerView, UiAction};

impl LightningDawApp {
    /// Runs the commands of the keys pressed since the last frame.
    /// Returns true when there was one.
    pub(super) fn handle_keys(&mut self, typing: bool, actions: &mut Vec<UiAction>) -> bool {
        let mut ran = false;
        for press in keys::take().into_iter().filter(|p| p.down) {
            let Some(cmd) = command::lookup(&press) else {
                continue;
            };
            // While typing only Save works
            if typing && cmd != Cmd::Save {
                continue;
            }
            let area = self.focused_area();
            self.run(cmd, area, actions);
            ran = true;
        }
        ran
    }

    fn focused_area(&self) -> Option<EditArea> {
        if self.editor.focused && self.lower == Some(LowerView::Editor) {
            Some(EditArea::Editor)
        } else if self.arrange.focused {
            Some(EditArea::Arrange)
        } else {
            None
        }
    }

    /// `area`: where the user is working. Edit commands need one.
    pub(super) fn run(&mut self, cmd: Cmd, area: Option<EditArea>, actions: &mut Vec<UiAction>) {
        let in_editor = area == Some(EditArea::Editor) && self.lower == Some(LowerView::Editor);
        let pos = self.engine.transport_position();
        let selected_clip = self.arrange.selected_clip;
        let selected_range = selected_clip
            .and_then(|id| self.session.find_clip(id))
            .map(|(_, c)| (c.start, c.end()));
        match cmd {
            // ---- File ----
            Cmd::NewSong => actions.push(UiAction::NewSong),
            Cmd::OpenSong => actions.push(UiAction::OpenSession),
            Cmd::ImportFile => actions.push(UiAction::ImportAudioDialog),
            Cmd::Save => actions.push(UiAction::SaveSession),
            Cmd::Options => self.show_settings = true,
            Cmd::Quit => self.quit_requested = true,

            // ---- View ----
            Cmd::Editor => toggle_lower(&mut self.lower, LowerView::Editor),
            Cmd::Console => toggle_lower(&mut self.lower, LowerView::Console),
            Cmd::NarrowConsole => self.console_narrow = !self.console_narrow,
            Cmd::Inspector => self.show_inspector = !self.show_inspector,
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
                    actions.push(UiAction::OpenPluginEditor {
                        track_id: tid,
                        insert_id: ins.id,
                    });
                }
            }
            Cmd::ZoomIn | Cmd::ZoomOut => {
                let zoom = if cmd == Cmd::ZoomIn { 1.25 } else { 0.8 };
                if in_editor {
                    self.editor.px_per_beat = (self.editor.px_per_beat * zoom).clamp(8.0, 600.0);
                } else {
                    self.arrange.px_per_beat = (self.arrange.px_per_beat * zoom).clamp(1.5, 400.0);
                }
            }
            Cmd::ZoomFull => {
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
            Cmd::Snap => {
                if in_editor {
                    self.editor.snap = !self.editor.snap;
                } else {
                    self.arrange.snap = !self.arrange.snap;
                }
            }
            Cmd::Autoscroll => self.arrange.follow = !self.arrange.follow,

            // ---- Transport ----
            Cmd::TogglePlay => self.toggle_play(),
            Cmd::Play => self.play(),
            Cmd::Stop => self.stop(),
            Cmd::Record => actions.push(UiAction::ToggleRecord),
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
                if let Some(beat) = self.pointer.and_then(|p| self.beat_at_pointer(p)) {
                    self.engine.transport_locate(beat);
                }
            }
            Cmd::PreviousHotspot => {
                let to = self.session.previous_hotspot(pos, &[self.selected_track_id]);
                self.locate_found(to);
            }
            Cmd::NextEvent => {
                let to = self.session.next_event_start(pos, &[self.selected_track_id]);
                self.locate_found(to);
            }
            Cmd::PreviousEvent => {
                let to = self.session.previous_event_start(pos, &[self.selected_track_id]);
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
            Cmd::Mute | Cmd::Solo | Cmd::Monitor => {
                if let Some(tr) = self.session.find_track_mut(self.selected_track_id) {
                    match cmd {
                        Cmd::Mute => tr.mute = !tr.mute,
                        Cmd::Solo if tr.kind != TrackKind::Master => tr.solo = !tr.solo,
                        Cmd::Monitor
                            if matches!(tr.kind, TrackKind::Audio | TrackKind::Instrument) =>
                        {
                            tr.monitor = !tr.monitor
                        }
                        _ => {}
                    }
                }
            }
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
                if let Some(id) = selected_clip {
                    actions.push(UiAction::ToggleClipMute(id));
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
                    self.editor.grid = 4.0 / f64::from(1u32 << (n.clamp(1, 6) - 1));
                }
            }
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
    fn beat_at_pointer(&self, pos: egui::Pos2) -> Option<f64> {
        let editor = (self.lower == Some(LowerView::Editor))
            .then(|| self.editor.beat_at_pointer(pos))
            .flatten();
        editor.or_else(|| self.arrange.beat_at_pointer(pos))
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
        }
    }

    fn report_toggle(&mut self, what: &str, on: bool) {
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

    fn show_browser_tab(&mut self, tab: BrowserTab) {
        self.show_browser = true;
        self.browser.tab = tab;
    }

    /// Arrow keys: notes in the editor, channels / tracks elsewhere.
    fn navigate(&mut self, dir: Dir, mode: NavMode, in_editor: bool) {
        match (dir, mode) {
            (Dir::Home | Dir::End | Dir::PageUp | Dir::PageDown, NavMode::Move) => {
                self.move_cursor(dir, in_editor)
            }
            (Dir::Up | Dir::Down, _) if in_editor => {
                // A semitone; Shift: an octave
                let step = if mode == NavMode::Extend { 12 } else { 1 };
                let step = if dir == Dir::Up { step } else { -step };
                self.editor.pending.push(EditCmd::Transpose(step));
            }
            (Dir::Left, NavMode::Move) => self.step_channel(-1, true),
            (Dir::Right, NavMode::Move) => self.step_channel(1, true),
            (Dir::Up, NavMode::Move) => self.step_channel(-1, false),
            (Dir::Down, NavMode::Move) => self.step_channel(1, false),
            _ => {}
        }
    }

    /// Selects the previous / next track; `with_main`: Main comes after the last one.
    fn step_channel(&mut self, step: isize, with_main: bool) {
        let mut order: Vec<TrackId> = self.session.tracks.iter().map(|t| t.id).collect();
        if with_main {
            order.push(0);
        }
        if let Some(pos) = order.iter().position(|id| *id == self.selected_track_id) {
            let next = (pos as isize + step).clamp(0, order.len() as isize - 1);
            self.selected_track_id = order[next as usize];
        } else if let Some(&first) = order.first() {
            self.selected_track_id = first;
        }
    }
}
