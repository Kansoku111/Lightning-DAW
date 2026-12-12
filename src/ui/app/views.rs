//! What is on screen: the lower zone and the detached windows, zooming, hidden
//! tracks and the search panel.

use super::LightningDawApp;
use crate::audio::MeterLevels;
use crate::model::session::{InsertId, TrackId};
use crate::theme::S1Colors;
use crate::ui::command::Cmd;
use crate::ui::console::{draw_console, ConsoleState};
use crate::model::range::extent;
use crate::ui::finder::{Finder, FinderKind, Pick, Place};
use crate::ui::keys;
use crate::ui::pattern_editor::draw_pattern_editor;
use crate::ui::piano_roll::draw_piano_roll;
use crate::ui::top_bar::toggle_lower;
use crate::ui::zoom::Zoomable;
use crate::ui::{BrowserTab, LowerView, UiAction};
use egui::{Frame, ViewportBuilder, ViewportId};
use std::collections::{HashMap, HashSet};

/// The editor or the console as a window of its own (Ctrl+F2 / Ctrl+F3).
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Float {
    pub detached: bool,
    /// The detached window is open (F2 / F3 while detached)
    pub open: bool,
}

/// What happened in a window this frame: decides syncing and undo steps.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Activity {
    pub active: bool,
    pub edited: bool,
    pub down: bool,
    pub typing: bool,
}

impl Activity {
    pub fn of(ctx: &egui::Context) -> Self {
        let typing = ctx.wants_keyboard_input();
        ctx.input(|i| Self {
            active: i.pointer.any_down() || i.pointer.any_released() || !i.events.is_empty(),
            edited: i.pointer.any_released()
                || i.events.iter().any(|e| {
                    !matches!(e, egui::Event::PointerMoved(_) | egui::Event::MouseMoved(_))
                }),
            down: i.pointer.any_down(),
            typing,
        })
    }

    pub fn merge(self, other: Self) -> Self {
        Self {
            active: self.active || other.active,
            edited: self.edited || other.edited,
            down: self.down || other.down,
            typing: self.typing || other.typing,
        }
    }
}

/// What the console and its detached window show besides the song.
pub(super) struct Levels<'a> {
    pub meters: &'a HashMap<TrackId, MeterLevels>,
    pub holds: &'a HashMap<TrackId, (f32, f32)>,
    pub open_editor_ids: &'a HashSet<InsertId>,
}

fn detached_window(title: &str, size: [f32; 2], visible: bool) -> ViewportBuilder {
    let window = ViewportBuilder::default()
        .with_title(title)
        .with_inner_size(size)
        .with_visible(visible);
    // Scripted UI checks must not appear on the user's screen or take the focus
    if keys::scripted() {
        window.with_position([-4000.0, 200.0]).with_active(false)
    } else {
        window
    }
}

impl LightningDawApp {
    fn float(&mut self, view: LowerView) -> &mut Float {
        match view {
            LowerView::Editor => &mut self.editor_float,
            LowerView::Console => &mut self.console_float,
        }
    }

    fn is_shown(&self, view: LowerView) -> bool {
        let float = match view {
            LowerView::Editor => self.editor_float,
            LowerView::Console => self.console_float,
        };
        if float.detached {
            float.open && !self.floating_hidden
        } else {
            self.lower == Some(view)
        }
    }

    /// The editor (piano roll or pattern) is on screen, docked or detached.
    pub(super) fn editor_shown(&self) -> bool {
        self.is_shown(LowerView::Editor)
    }

    fn editing_pattern(&self) -> bool {
        self.editor
            .clip
            .and_then(|id| self.session.find_clip(id))
            .is_some_and(|(_, c)| c.pattern.is_some())
    }

    pub(super) fn step_input_active(&self) -> bool {
        self.editor.step.is_some()
            && self.editor_shown()
            && self.editor.track.is_some_and(|id| self.session.find_track(id).is_some())
            && !self.editing_pattern()
    }

    pub(super) fn console_shown(&self) -> bool {
        self.is_shown(LowerView::Console)
    }

    /// F2 / F3: show or hide, wherever the view lives.
    pub(super) fn toggle_view(&mut self, view: LowerView) {
        if !self.float(view).detached {
            toggle_lower(&mut self.lower, view);
        } else if self.is_shown(view) {
            self.float(view).open = false;
        } else {
            self.show_view(view);
        }
    }

    pub(super) fn show_view(&mut self, view: LowerView) {
        if self.float(view).detached {
            self.float(view).open = true;
            self.set_floating_hidden(false);
        } else {
            self.lower = Some(view);
        }
    }

    /// Ctrl+F2 / Ctrl+F3: into a window of its own, or back into the lower zone.
    pub(super) fn toggle_detached(&mut self, view: LowerView) {
        let detach = !self.float(view).detached;
        *self.float(view) = Float {
            detached: detach,
            open: detach,
        };
        if detach {
            if self.lower == Some(view) {
                self.lower = None;
            }
            self.set_floating_hidden(false);
        } else {
            self.lower = Some(view);
        }
    }

    pub(super) fn set_floating_hidden(&mut self, hidden: bool) {
        if self.floating_hidden == hidden {
            return;
        }
        self.floating_hidden = hidden;
        let ids: Vec<InsertId> = self.open_editors.keys().copied().collect();
        for id in ids {
            let instance = self.engine.plugins.lock().get(&id).cloned();
            if let Some(instance) = instance {
                instance.lock().set_editor_visible(!hidden);
            }
        }
        self.set_melodyne_visible(!hidden);
    }

    /// F12: hides every floating window (plugins, detached views), or brings them back.
    pub(super) fn toggle_floating(&mut self) {
        let plugins = !self.open_editors.is_empty() || self.melodyne_editor_open();
        let any = plugins || self.editor_float.open || self.console_float.open;
        if any || self.floating_hidden {
            self.set_floating_hidden(!self.floating_hidden);
        }
    }

    /// Shift+F12: hides the Browser and the lower zone, or brings them back.
    pub(super) fn toggle_optional_views(&mut self) {
        if self.show_browser || self.lower.is_some() {
            self.hidden_views = Some((self.show_browser, self.lower));
            self.show_browser = false;
            self.lower = None;
        } else {
            let (browser, lower) =
                self.hidden_views.take().unwrap_or((true, Some(LowerView::Console)));
            self.show_browser = browser;
            self.lower = lower.filter(|view| !self.float(*view).detached);
        }
    }

    pub(super) fn show_browser_tab(&mut self, tab: BrowserTab) {
        self.show_browser = true;
        self.browser.show(tab);
    }

    pub(super) fn zoom(&mut self, cmd: Cmd, in_editor: bool) {
        match cmd {
            Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ZoomInV | Cmd::ZoomOutV => {
                let (time, height) = match cmd {
                    Cmd::ZoomIn => (1.25, 1.0),
                    Cmd::ZoomOut => (0.8, 1.0),
                    Cmd::ZoomInV => (1.0, 1.25),
                    _ => (1.0, 0.8),
                };
                if in_editor {
                    self.editor.scale(time, height);
                } else {
                    self.arrange.scale(time, height);
                }
            }
            Cmd::ZoomFull => {
                if in_editor {
                    // All the parts of the track
                    let track = self.editor.track.and_then(|id| self.session.find_track(id));
                    let span = track.and_then(|t| {
                        t.clips
                            .iter()
                            .filter(|c| c.is_midi())
                            .map(|c| (c.start, c.end()))
                            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
                    });
                    if let Some((start, end)) = span {
                        self.editor.zoom_full(start, end - start);
                    }
                } else {
                    let end = self.session.content_end();
                    self.arrange.zoom_full(end);
                }
            }
            Cmd::ZoomLoop | Cmd::ZoomSelection | Cmd::ZoomSelectionH => {
                let Some(target) = self.fit_target(cmd, in_editor) else {
                    return;
                };
                let view: &mut dyn Zoomable = if in_editor {
                    &mut self.editor
                } else {
                    &mut self.arrange
                };
                let now = view.zoom();
                let to = view.zooms().fit(now, target);
                view.set_zoom(to);
            }
            _ => {
                let view: &mut dyn Zoomable = if in_editor {
                    &mut self.editor
                } else {
                    &mut self.arrange
                };
                let now = view.zoom();
                let to = match cmd {
                    Cmd::UndoZoom => view.zooms().undo(now),
                    Cmd::RedoZoom => view.zooms().redo(now),
                    Cmd::ToggleZoom => view.zooms().toggle_stored(now),
                    Cmd::StoreZoom => {
                        view.zooms().store(now);
                        None
                    }
                    _ => None,
                };
                if let Some(to) = to {
                    view.set_zoom(to);
                }
            }
        }
    }

    /// What "Zoom to Loop / Selection" should show.
    fn fit_target(&self, cmd: Cmd, in_editor: bool) -> Option<crate::ui::zoom::Zoom> {
        let looped = (self.session.loop_start, self.session.loop_end);
        let vertical = cmd == Cmd::ZoomSelection;
        if in_editor {
            if cmd == Cmd::ZoomLoop {
                return self.editor.fit_target(looped.0, looped.1, None);
            }
            let (start, end, low, high) = self.editor.selection_span()?;
            return self
                .editor
                .fit_target(start, end, vertical.then_some((low, high)));
        }
        if cmd == Cmd::ZoomLoop {
            return self.arrange.fit_target(looped.0, looped.1, None);
        }
        let ids = self.arrange.events.items();
        let ranges = &self.arrange.ranges;
        let (start, end) = extent(ranges).or_else(|| self.session.events_span(ids))?;
        let tracks: Vec<TrackId> = ids
            .iter()
            .filter_map(|id| self.session.find_clip(*id))
            .map(|(t, _)| t.id)
            .chain(ranges.iter().map(|r| r.track))
            .collect();
        self.arrange
            .fit_target(start, end, vertical.then_some(tracks.as_slice()))
    }

    /// Changes which tracks are hidden, as one step of the visibility history.
    pub(super) fn change_visibility(&mut self, hidden: Vec<TrackId>) {
        if hidden == self.session.hidden_tracks {
            return;
        }
        self.visibility_undo
            .push(self.session.hidden_tracks.clone());
        self.visibility_redo.clear();
        self.set_hidden(hidden);
    }

    fn set_hidden(&mut self, hidden: Vec<TrackId>) {
        self.session.hidden_tracks = hidden.clone();
        // Not an edit: keep it out of the undo history
        self.committed.hidden_tracks = hidden;
        self.committed_json = serde_json::to_string(&self.committed).unwrap_or_default();
        // Nothing hidden stays selected
        let session = &self.session;
        self.arrange.events.retain(|id| {
            session
                .find_clip(*id)
                .is_some_and(|(t, _)| !session.is_hidden(t.id))
        });
        self.track_sel.retain(|id| !session.is_hidden(*id));
        if session.is_hidden(self.selected_track_id) {
            self.selected_track_id = self.first_visible_track();
        }
    }

    /// Ctrl+Alt+W / Ctrl+Alt+E.
    pub(super) fn step_visibility(&mut self, undo: bool) {
        let (from, to) = if undo {
            (&mut self.visibility_undo, &mut self.visibility_redo)
        } else {
            (&mut self.visibility_redo, &mut self.visibility_undo)
        };
        if let Some(hidden) = from.pop() {
            to.push(self.session.hidden_tracks.clone());
            self.set_hidden(hidden);
        }
    }

    /// "Hide" in a track menu: the whole selection when the track is part of it.
    pub(super) fn hide_tracks(&mut self, id: TrackId) {
        let ids = if self.track_sel.contains(&id) {
            self.track_sel.items().to_vec()
        } else {
            vec![id]
        };
        let mut hidden = self.session.hidden_tracks.clone();
        hidden.extend(
            ids.into_iter()
                .filter(|id| *id != 0 && !self.session.is_hidden(*id)),
        );
        self.change_visibility(hidden);
    }

    pub(super) fn toggle_hidden(&mut self, id: TrackId) {
        let mut hidden = self.session.hidden_tracks.clone();
        if self.session.is_hidden(id) {
            hidden.retain(|h| *h != id);
        } else if id != 0 {
            hidden.push(id);
        }
        self.change_visibility(hidden);
    }

    pub(super) fn open_finder(&mut self, kind: FinderKind) {
        self.prompt = None;
        self.finder = Some(Finder::new(kind));
    }

    pub(super) fn picked(&mut self, pick: Pick, actions: &mut Vec<UiAction>) {
        let id = match pick {
            Pick::Command(cmd) => {
                actions.push(UiAction::Cmd(cmd));
                return;
            }
            Pick::Track(id) | Pick::Channel(id) => id,
        };
        if self.session.is_hidden(id) {
            self.toggle_hidden(id);
        }
        self.select_track(id);
        self.arrange.reveal_track = Some(id);
        if matches!(pick, Pick::Channel(_)) {
            self.show_view(LowerView::Console);
            self.console_reveal = Some(id);
        }
    }

    /// Where F1 was pressed.
    pub(super) fn place(&self) -> Place {
        let over = |rect: Option<egui::Rect>| {
            rect.zip(self.pointer)
                .is_some_and(|(r, p)| r.contains(p))
        };
        if self.editor_pointer.is_some() {
            Place::Editor
        } else if self.console_pointer.is_some() {
            Place::Console
        } else if over(self.browser_rect) {
            Place::Browser
        } else if over(self.lower_rect) {
            match self.lower {
                Some(LowerView::Editor) => Place::Editor,
                _ => Place::Console,
            }
        } else {
            Place::Arrange
        }
    }

    pub(super) fn draw_console_view(
        &mut self,
        ui: &mut egui::Ui,
        levels: &Levels<'_>,
        allow_drop: bool,
        actions: &mut Vec<UiAction>,
    ) {
        let mut state = ConsoleState {
            tracks: &self.track_sel,
            meters: levels.meters,
            peak_holds: levels.holds,
            open_editor_ids: levels.open_editor_ids,
            available_plugins: &self.plugin_cache.plugins,
            dragging_plugin: &mut self.dragging_plugin,
            renaming_track: &mut self.renaming_track,
            narrow_mode: &mut self.console_narrow,
            show_channel_list: &mut self.console_channel_list,
            show_instruments: &mut self.console_instruments,
            reveal: &mut self.console_reveal,
            page: &mut self.console_page,
            allow_drop,
        };
        draw_console(ui, &mut self.session, &mut state, actions);
    }

    pub(super) fn draw_editor_view(
        &mut self,
        ui: &mut egui::Ui,
        playhead: f64,
        actions: &mut Vec<UiAction>,
    ) {
        // One tool for the whole app: the editor draws with it and hands back a change
        self.editor.tool = self.tool;
        let pattern = self.editing_pattern();
        // F12 can hide a detached editor after keys were read, yet it still draws.
        if pattern || !self.editor_shown() {
            self.editor.pause_step_input();
        }
        if pattern {
            let tool = self.editor.tool;
            draw_pattern_editor(
                ui,
                &mut self.session,
                &mut self.editor,
                &self.engine,
                playhead,
                tool,
            );
            // Edits in a shared pattern show up in all its copies (the piano roll
            // passes its own on when it puts notes back)
            if let Some(id) = self.editor.clip {
                self.session.sync_shared(id);
            }
        } else {
            draw_piano_roll(
                ui,
                &mut self.session,
                &mut self.editor,
                &self.engine,
                playhead,
                actions,
            );
        }
        self.tool = self.editor.tool;
    }

    /// The detached editor and console windows. Returns what happened in them.
    pub(super) fn draw_detached(
        &mut self,
        ctx: &egui::Context,
        levels: &Levels<'_>,
        playhead: f64,
        actions: &mut Vec<UiAction>,
    ) -> Activity {
        let mut activity = Activity::default();
        let frame = Frame::new().fill(S1Colors::BG_DEEP());
        let visible = !self.floating_hidden;
        self.editor_pointer = None;
        self.console_pointer = None;
        if self.editor_float.detached && self.editor_float.open {
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of("detached_editor"),
                detached_window("エディタ — Lightning DAW", [1000.0, 460.0], visible),
                |ctx, _| {
                    egui::CentralPanel::default()
                        .frame(frame)
                        .show(ctx, |ui| self.draw_editor_view(ui, playhead, actions));
                    self.editor_pointer = ctx.input(|i| i.pointer.hover_pos());
                    if ctx.input(|i| i.pointer.any_pressed()) {
                        // The keys now go to this window
                        self.arrange.focused = false;
                        self.modifiers = ctx.input(|i| i.modifiers);
                    }
                    if ctx.input(|i| i.viewport().close_requested()) {
                        self.editor_float.open = false;
                    }
                    activity = activity.merge(Activity::of(ctx));
                },
            );
        }
        if self.console_float.detached && self.console_float.open {
            ctx.show_viewport_immediate(
                ViewportId::from_hash_of("detached_console"),
                detached_window("コンソール — Lightning DAW", [1100.0, 420.0], visible),
                |ctx, _| {
                    egui::CentralPanel::default().frame(frame).show(ctx, |ui| {
                        self.draw_console_view(ui, levels, false, actions)
                    });
                    self.console_pointer = ctx.input(|i| i.pointer.hover_pos());
                    if ctx.input(|i| i.pointer.any_pressed()) {
                        self.modifiers = ctx.input(|i| i.modifiers);
                    }
                    if ctx.input(|i| i.viewport().close_requested()) {
                        self.console_float.open = false;
                    }
                    activity = activity.merge(Activity::of(ctx));
                },
            );
        }
        activity
    }
}
