//! The piano roll: a whole track's notes as one roll, edited Domino style.
//!
//! `draw_piano_roll` runs one frame: it lays the panes out (`view`), lets the mouse work
//! on the notes (`gestures`), runs what keys and menus asked for (`commands`), paints
//! (`paint`) and puts the edited notes back into the track's parts.

use crate::audio::AudioEngine;
use crate::model::controls::{Control, Shape};
use crate::model::note_edit::{Area, Clipboard};
use crate::model::pen::{Grab, PenDefaults};
use crate::model::quantize::Quantize;
use crate::model::session::{
    Clip, ClipContent, ClipId, MidiNote, Session, Track, TrackId, TrackKind,
};
use crate::model::step_input::{Step, StepInput};
use crate::model::track_notes::{editable, gather, scatter, NoteRef, PartSpan};
use crate::model::track_view::KeyMemory;
use crate::theme::NoteColors;
use crate::ui::control_lane::{control_lane, CtlState, LaneInput, LaneView};
use crate::ui::pattern_editor::PatternGrid;
use crate::ui::selection::Selection;
use crate::ui::zoom::{Zoom, ZoomHistory, Zoomable};
use crate::ui::{EditCmd, NoteOp, Tool, UiAction};
use crate::vst3_host::MidiEvent;
use egui::{Color32, CornerRadius, Id, Pos2, Rect, Sense, Ui, Vec2};
use std::collections::HashMap;
use std::time::{Duration, Instant};

mod commands;
mod event_list;
mod gestures;
mod lanes;
mod ops;
mod paint;
mod palette;
#[cfg(test)]
mod tests;
mod toolbar;
mod track_list;
mod view;

use event_list::{event_list, EventList};
use lanes::{fit_lanes, LaneDrag};
use paint::{NoteTint, Overlays};
pub(crate) use palette::{roll_palette, RollPalette};
use toolbar::{idle_toolbar, toolbar, Head};
use track_list::track_list;
use view::{NoteArea, Panes, Pointer, RollView};

/// The editor's notes are in song positions: this is the `base` the note helpers take
/// (the song position of a part, for notes counted from their part's start).
const SONG_START: f64 = 0.0;

const TOOLBAR_H: f32 = 26.0;
const RULER_H: f32 = 18.0;
const KEYS_W: f32 = 46.0;
/// The track list left of the keys
const LIST_W: f32 = 112.0;
const LIST_ROW_H: f32 = 22.0;
/// Default height of a lane under the notes
const VEL_H: f32 = 58.0;
/// Lanes under the notes are never dragged shorter than this (the Vel button and the bars stay whole)
const MIN_LANE_H: f32 = 28.0;
/// The note area keeps at least this height when the lanes are dragged taller
const MIN_GRID_H: f32 = 48.0;
/// The pixel between the note area and the lanes, and between two lanes
const LANE_GAP: f32 = 1.0;
/// A lane border takes presses this far either side of its line
const BORDER_REACH: f32 = 3.0;
const EVENTS_W: f32 = 200.0;
const EVENT_ROW_H: f32 = 18.0;
/// Note row height: the default and the limits of the vertical zoom
const DEFAULT_ROW_H: f32 = 12.0;
const ROW_H_RANGE: (f32, f32) = (7.0, 32.0);
const PPB_RANGE: (f32, f32) = (8.0, 600.0);

pub struct EditorState {
    /// The track shown: all its parts' notes are one piano roll (Domino)
    pub track: Option<TrackId>,
    /// The part opened last, or of the notes selected last (a pattern opens the step grid)
    pub clip: Option<ClipId>,
    /// The editor's own mouse tool (the arrange view keeps another one)
    pub tool: Tool,
    /// Length and velocity of the next note the pen puts down
    pub pen: PenDefaults,
    pub px_per_beat: f32,
    pub scroll_beats: f64,
    pub scroll_y: f32,
    /// Height of a note row
    pub row_h: f32,
    zooms: ZoomHistory,
    /// Snap notes to the grid (N); Shift while dragging still moves freely
    pub snap: bool,
    /// Notes in a color by their velocity or in the track's color (kept in the app's prefs)
    pub note_colors: NoteColors,
    pub focused: bool,
    /// Ruler and note area last frame (zoom to fit, pointer position)
    view: Option<Rect>,
    /// The selection in the notes of `work`
    selected: Selection<usize>,
    /// The selection between gestures, by part
    refs: Selection<NoteRef>,
    /// The track's notes being edited; kept while a button is down, then put back
    work: Option<Work>,
    /// Song range and pitch range of the selection, last frame
    span: Option<(f64, f64, u8, u8)>,
    /// The keys each track was showing
    keys: KeyMemory,
    /// The track to show next (once no button is down)
    switch_to: Option<TrackId>,
    list_scroll: f32,
    alt_wheel: f32,
    drag: Option<NoteDrag>,
    rubber: Option<Pos2>,
    /// Notes the eraser has touched, removed when the button is let go
    erasing: Vec<usize>,
    /// The stroke drawing velocities in the lane below
    vel_drag: Option<VelStroke>,
    /// Arrow keys and wheel notches while a note is held: (length steps, velocity)
    drag_keys: Vec<(i32, i32)>,
    wheel: Vec2,
    /// The note sounding while a note is held or the right button is down
    held: Option<(TrackId, u8)>,
    /// The right button sounds the row under it (pen on an empty place)
    right_preview: bool,
    /// Last right press, for the right double click (time, place)
    right_press: Option<(f64, Pos2)>,
    /// A right double click just switched tools: no menu from its release
    no_menu: bool,
    /// The left button went down on the ruler and is held
    on_ruler: bool,
    center_pitch: Option<u8>,
    key_preview: Option<(TrackId, u8)>,
    note_preview: Option<(TrackId, u8, Instant)>,
    /// The step grid shown instead of the notes for pattern events
    pub grid: PatternGrid,
    /// Edit commands from keys and menus, run when the editor is drawn
    pub pending: Vec<EditCmd>,
    /// Batch edits from menus and the command search
    pub ops: Vec<NoteOp>,
    /// The values a batch edit asks for
    op_window: Option<OpWindow>,
    /// Step input: on while Some
    pub step: Option<StepInput>,
    /// Keys played and Next / Back, for the step input
    step_events: Vec<Step>,
    /// The lanes under the notes (one or two)
    pub lanes: Vec<LaneView>,
    /// Height of each lane, in the same order as `lanes`; kept while the panel is smaller
    lane_heights: Vec<f32>,
    /// A lane border being dragged
    lane_drag: Option<LaneDrag>,
    /// How the pen draws in the lanes
    pub shape: Shape,
    ctl: CtlState,
    /// The event list left of the keys (Domino)
    pub events_shown: bool,
    /// The event list was clicked last: ↑ ↓ move along its rows
    pub list_focused: bool,
    events: EventList,
    clipboard: Clipboard,
    /// Domino's selection area (select tool): a time and key range
    area: Option<Area>,
    /// Select tool on the ruler: where a time range drag began
    ruler_from: Option<f64>,
    /// Song position the clipboard was copied from
    clipboard_at: f64,
}

/// A track's notes in song positions while the editor works on them.
struct Work {
    notes: Vec<MidiNote>,
    original: Vec<MidiNote>,
    /// Controller and bend values, song positions
    controls: Vec<Control>,
    original_controls: Vec<Control>,
    refs: Vec<NoteRef>,
    parts: Vec<PartSpan>,
}

/// A velocity stroke: freehand, or a line / curve from the press (Shift / Ctrl).
struct VelStroke {
    /// (beat, velocity) at the press and last frame
    from: (f64, f64),
    last: (f64, f64),
    /// Pointer position at the press and last frame (px)
    press_x: f32,
    last_pos: Pos2,
    /// Velocities before the stroke
    orig: Vec<u8>,
    /// Only these notes change (the selection at the press)
    only: Option<Vec<usize>>,
    /// Open notes at the pressed bar's beat (for smooth vertical drags on a bar)
    grabbed: Vec<usize>,
    /// True once the drag has moved horizontally into a sweep across bars
    swept: bool,
    /// Drawing a shape from the press (not freehand)
    line: Option<Shape>,
    /// Random values stay the same through the stroke
    seed: u64,
}

struct OpWindow {
    op: NoteOp,
    values: Vec<String>,
    /// Just opened: the first value takes the keys
    fresh: bool,
}

struct NoteDrag {
    grab: Grab,
    grab_beat: f64,
    grab_pitch: i32,
    orig: Vec<(usize, MidiNote)>,
    /// The pen put this note down with this press: it follows the pointer
    placed: bool,
    /// The note under the pointer (it sounds)
    lead: usize,
    origin: Pos2,
    moved: bool,
    /// Ctrl + press on a selected note: a click takes it out
    toggle_off: bool,
    /// Ctrl was down at the press: it does not turn the grid around
    ctrl_at_press: bool,
    /// Select tool: the selection moves as a whole (no click selecting)
    whole: bool,
    /// Ctrl + drag with the select tool: copies are dragged, from these originals
    copy_of: Option<Vec<usize>>,
    /// The selection area when the drag began
    area: Option<Area>,
}

#[cfg(test)]
impl EditorState {
    /// Selects notes by place (for the UI snapshots, which have no pointer to click with)
    pub(crate) fn select_note_refs(&mut self, refs: &[NoteRef]) {
        self.refs.set_all(refs.to_vec());
    }

    /// Scrolls so that `pitch` is in the middle of the rows (for the UI snapshots)
    pub(crate) fn center_on_pitch(&mut self, pitch: u8) {
        self.center_pitch = Some(pitch);
    }
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            track: None,
            clip: None,
            tool: Tool::Arrow,
            pen: PenDefaults::default(),
            px_per_beat: 64.0,
            scroll_beats: 0.0,
            scroll_y: 0.0,
            row_h: DEFAULT_ROW_H,
            zooms: ZoomHistory::default(),
            snap: true,
            note_colors: NoteColors::default(),
            focused: false,
            view: None,
            selected: Selection::default(),
            refs: Selection::default(),
            work: None,
            span: None,
            keys: KeyMemory::default(),
            switch_to: None,
            list_scroll: 0.0,
            alt_wheel: 0.0,
            drag: None,
            rubber: None,
            erasing: Vec::new(),
            vel_drag: None,
            ops: Vec::new(),
            op_window: None,
            step: None,
            step_events: Vec::new(),
            lanes: vec![LaneView::Velocity],
            lane_heights: vec![VEL_H],
            lane_drag: None,
            shape: Shape::Free,
            ctl: CtlState::default(),
            events_shown: false,
            list_focused: false,
            events: EventList::default(),
            drag_keys: Vec::new(),
            wheel: Vec2::ZERO,
            held: None,
            right_preview: false,
            right_press: None,
            no_menu: false,
            on_ruler: false,
            center_pitch: Some(60),
            key_preview: None,
            note_preview: None,
            grid: PatternGrid::default(),
            pending: Vec::new(),
            clipboard: Clipboard::default(),
            area: None,
            ruler_from: None,
            clipboard_at: 0.0,
        }
    }
}

impl Zoomable for EditorState {
    fn zoom(&self) -> Zoom {
        Zoom {
            px_per_beat: self.px_per_beat,
            scroll_beats: self.scroll_beats,
            row_h: self.row_h,
            scroll_y: self.scroll_y,
        }
    }

    fn set_zoom(&mut self, z: Zoom) {
        self.px_per_beat = z.px_per_beat;
        self.scroll_beats = z.scroll_beats;
        self.row_h = z.row_h;
        self.scroll_y = z.scroll_y;
    }

    fn zooms(&mut self) -> &mut ZoomHistory {
        &mut self.zooms
    }
}

impl EditorState {
    /// Every way of changing the grid goes through here or the two helpers below:
    /// the next note the pen puts down is as long as the new grid step.
    pub fn follow_grid(&mut self, grid: f64) {
        self.pen.length = grid;
    }

    /// The grid button for `grid`: the current program holds it and the pen
    /// length goes back to it, also when it was already chosen.
    pub fn set_grid(&mut self, quantize: &mut Quantize, grid: f64) {
        quantize.set_grid(grid);
        self.follow_grid(quantize.grid());
    }

    /// Switches to quantize program `index` (A-G); the pen takes its grid.
    pub fn select_quantize_program(&mut self, quantize: &mut Quantize, index: usize) {
        quantize.current = index;
        self.follow_grid(quantize.grid());
    }

    /// The song's quantize came from somewhere else (new, loaded, undone):
    /// the pen follows only if the grid really changed, so a hand-set length
    /// survives an undo of note edits.
    pub fn follow_restored_grid(&mut self, before: f64, after: f64) {
        if (before - after).abs() > 1e-9 {
            self.follow_grid(after);
        }
    }

    /// Sounds a note for a moment (one that was just entered or picked).
    pub fn preview(&mut self, engine: &AudioEngine, track: TrackId, pitch: u8) {
        if let Some((t, old, _)) = self.note_preview.take() {
            engine.preview_note(t, old, false);
        }
        engine.preview_note(track, pitch, true);
        self.note_preview = Some((track, pitch, Instant::now() + Duration::from_millis(220)));
    }

    /// The notes are not on screen: nothing there to point at.
    pub fn forget_view(&mut self) {
        self.view = None;
    }

    /// Ends preview notes; runs every frame, also when the editor is hidden.
    pub fn release_previews(&mut self, engine: &AudioEngine, shown: bool) {
        if let Some((tid, pitch, until)) = self.note_preview {
            if !shown || Instant::now() >= until {
                engine.preview_note(tid, pitch, false);
                self.note_preview = None;
            }
        }
        if !shown {
            if let Some((tid, pitch)) = self.key_preview.take() {
                engine.preview_note(tid, pitch, false);
            }
            self.hold(engine, None);
        }
    }

    /// Keeps `to` sounding (a held note, the right button), ending the one before.
    fn hold(&mut self, engine: &AudioEngine, to: Option<(TrackId, u8)>) {
        if self.held == to {
            return;
        }
        if let Some((t, p)) = self.held.take() {
            engine.preview_note(t, p, false);
        }
        if let Some((t, p)) = to {
            engine.preview_note(t, p, true);
        }
        self.held = to;
    }

    /// Discard keys that never reached the roll, keeping the mode and cursor.
    pub(super) fn pause_step_input(&mut self) {
        self.step_events.clear();
        if let Some(step) = &mut self.step {
            step.release_all();
        }
    }

    /// Keys played (MIDI or the QWERTY keyboard) go to the step input when it is on.
    pub fn step_played(&mut self, events: &[MidiEvent]) {
        if self.step.is_none() {
            return;
        }
        for ev in events {
            match *ev {
                MidiEvent::NoteOn { note, velocity, .. } => self.step_events.push(Step::Down {
                    pitch: note,
                    velocity: (velocity * 127.0).round().clamp(1.0, 127.0) as u8,
                }),
                MidiEvent::NoteOff { note, .. } => self.step_events.push(Step::Up(note)),
                _ => {}
            }
        }
    }

    /// Step input: → is Next (a rest, or a tie while keys are held), ← is Back.
    pub fn step_key(&mut self, vk: u16) -> bool {
        const LEFT: u16 = 0x25;
        const RIGHT: u16 = 0x27;
        if self.step.is_none() || !matches!(vk, LEFT | RIGHT) {
            return false;
        }
        self.step_events.push(if vk == RIGHT { Step::Next } else { Step::Back });
        true
    }

    /// Arrow keys while a note is held (Domino): left / right its length, up / down
    /// its velocity (Shift: by 10). False when no note is held.
    pub fn drag_key(&mut self, vk: u16, shift: bool) -> bool {
        if self.drag.is_none() {
            return false;
        }
        let v = if shift { 10 } else { 1 };
        let adjust = match vk {
            0x25 => (-1, 0),
            0x27 => (1, 0),
            0x26 => (0, v),
            0x28 => (0, -v),
            _ => return false,
        };
        self.drag_keys.push(adjust);
        true
    }

    /// Height of the note area (`view` also holds the ruler).
    fn grid_height(&self) -> f32 {
        self.view.map_or(0.0, |v| v.height() - RULER_H)
    }

    /// Zooms in time and note height by the factors, as one step of the history.
    /// The pitch in the middle stays in the middle.
    pub fn scale(&mut self, time: f32, height: f32) {
        self.zooms.record(self.zoom());
        self.px_per_beat = (self.px_per_beat * time).clamp(PPB_RANGE.0, PPB_RANGE.1);
        let old = self.row_h;
        self.row_h = (old * height).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
        let half = self.grid_height() / 2.0;
        self.scroll_y = ((self.scroll_y + half) * self.row_h / old - half).max(0.0);
    }

    /// Zoom so the part (`start`, `length` in beats) fills the view.
    pub fn zoom_full(&mut self, start: f64, length: f64) {
        if let Some(view) = self.view {
            self.zooms.record(self.zoom());
            self.px_per_beat =
                (view.width() / length.max(1.0) as f32).clamp(PPB_RANGE.0, PPB_RANGE.1);
            self.scroll_beats = start;
        }
    }

    /// The zoom that shows `start..end` and, with `pitches` (lowest, highest), makes
    /// those rows fill the height.
    pub fn fit_target(&self, start: f64, end: f64, pitches: Option<(u8, u8)>) -> Option<Zoom> {
        let view = self.view?;
        let span = (end - start).max(0.25);
        let margin = span * 0.02;
        let mut z = self.zoom();
        z.px_per_beat =
            (view.width() / (span + margin * 2.0) as f32).clamp(PPB_RANGE.0, PPB_RANGE.1);
        z.scroll_beats = (start - margin).max(0.0);
        if let Some((low, high)) = pitches {
            let rows = (high - low) as f32 + 3.0;
            z.row_h = (self.grid_height() / rows).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
            let middle = (127.5 - (low as f32 + high as f32) / 2.0) * z.row_h;
            z.scroll_y = (middle - self.grid_height() / 2.0).max(0.0);
        }
        Some(z)
    }

    /// Song range and pitch range of the selected notes.
    pub fn selection_span(&self) -> Option<(f64, f64, u8, u8)> {
        self.span
    }

    /// Beats the editor shows from left to right.
    pub fn view_beats(&self) -> f64 {
        self.view.map_or(0.0, |v| (v.width() / self.px_per_beat) as f64)
    }

    /// The song position under `pos` (snapped like the editor), if it is over the notes.
    pub fn beat_at_pointer(&self, pos: Pos2, grid: f64) -> Option<f64> {
        let view = self.view.filter(|v| self.track.is_some() && v.contains(pos))?;
        let beat = self.scroll_beats + ((pos.x - view.left()) / self.px_per_beat) as f64;
        let beat = if self.snap {
            (beat / grid).round() * grid
        } else {
            beat
        };
        Some(beat.max(0.0))
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
            || self.rubber.is_some()
            || self.vel_drag.is_some()
            || self.ctl.is_dragging()
    }

    /// Scrolls so a note can be seen in `grid`.
    fn reveal(&mut self, beat: f64, pitch: u8, grid: Rect) {
        let view = (grid.width() / self.px_per_beat) as f64;
        if beat < self.scroll_beats || beat > self.scroll_beats + view * 0.95 {
            self.scroll_beats = (beat - view * 0.1).max(0.0);
        }
        let y = (127 - pitch as i32) as f32 * self.row_h;
        if y < self.scroll_y || y + self.row_h > self.scroll_y + grid.height() {
            self.center_pitch = Some(pitch);
        }
    }

    /// Opens `track` at its part `clip`.
    pub fn open(&mut self, track: TrackId, clip: &Clip) {
        self.leave_track();
        self.track = Some(track);
        self.clip = Some(clip.id);
        self.selected.clear();
        self.refs.clear();
        self.work = None;
        self.area = None;
        self.drag = None;
        self.rubber = None;
        self.scroll_beats = (clip.start - 0.5).max(0.0);
        let center = match &clip.content {
            ClipContent::Midi { notes } if !notes.is_empty() => {
                (notes.iter().map(|n| n.pitch as u32).sum::<u32>() / notes.len() as u32) as u8
            }
            _ => 60,
        };
        self.center_pitch = Some(center);
    }

    /// Remembers the keys the track shows.
    fn leave_track(&mut self) {
        self.ctl.reset();
        if let Some(old) = self.track {
            self.keys.leave(old, self.scroll_y, self.row_h, self.grid_height());
        }
    }

    /// Shows another track of the song, with the keys it showed last time.
    fn show_track(&mut self, session: &Session, to: TrackId) {
        let Some(t) = session.find_track(to) else {
            return;
        };
        self.leave_track();
        self.track = Some(to);
        let view = (self.scroll_beats, self.scroll_beats + self.view_beats());
        let parts: Vec<&Clip> = t.clips.iter().filter(|c| editable(c)).collect();
        self.clip = parts
            .iter()
            .find(|c| c.start < view.1 && c.end() > view.0)
            .or(parts.first())
            .map(|c| c.id);
        self.selected.clear();
        self.refs.clear();
        self.area = None;
        self.work = None;
        match self.keys.enter(to, self.row_h, self.grid_height()) {
            Some(y) => self.scroll_y = y,
            None => {
                let pitches: Vec<u32> = parts
                    .iter()
                    .flat_map(|c| match &c.content {
                        ClipContent::Midi { notes } => notes.iter().map(|n| n.pitch as u32).collect(),
                        _ => Vec::new(),
                    })
                    .collect();
                let mid = pitches.iter().sum::<u32>().checked_div(pitches.len() as u32);
                self.center_pitch = Some(mid.unwrap_or(60) as u8);
            }
        }
    }

    /// Clear edits waiting for a later frame only when changing songs, not
    /// when hiding the editor or moving to another part of the same song.
    pub(super) fn forget_song(&mut self) {
        self.close();
        self.step = None;
        self.step_events.clear();
        self.pending.clear();
        self.ops.clear();
        self.op_window = None;
        self.switch_to = None;
        self.grid = PatternGrid::default();
        self.events = EventList::default();
        self.span = None;
        self.area = None;
        self.on_ruler = false;
        self.ruler_from = None;
        self.erasing.clear();
        self.vel_drag = None;
        self.drag_keys.clear();
    }

    /// Nothing open.
    pub fn close(&mut self) {
        self.ctl.reset();
        self.track = None;
        self.clip = None;
        self.selected.clear();
        self.refs.clear();
        self.work = None;
        self.drag = None;
        self.rubber = None;
        self.lane_drag = None;
    }

    /// One height for each lane: a lane added without one gets the default height.
    fn sync_lane_heights(&mut self) {
        self.lane_heights.resize(self.lanes.len(), VEL_H);
    }

    /// The whole track as one list of notes in song positions: the one kept while a
    /// button was down, or gathered from the parts.
    fn take_work(&mut self, track: &Track) -> Work {
        if let Some(work) = self.work.take() {
            return work;
        }
        let g = gather(&track.clips);
        // gather keeps each part contiguous. Index only its first note; check the
        // full reference in case the part has shrunk since the previous frame.
        let starts: HashMap<ClipId, usize> = g.refs.iter()
            .enumerate()
            .filter(|(_, r)| r.index == 0)
            .map(|(i, r)| (r.part, i))
            .collect();
        self.selected = self.refs.map(|r| {
            let i = starts.get(&r.part)?.checked_add(r.index)?;
            (g.refs.get(i) == Some(&r)).then_some(i)
        });
        self.ctl.unpark(&g.controls);
        Work {
            original: g.notes.clone(),
            notes: g.notes,
            original_controls: g.controls.clone(),
            controls: g.controls,
            refs: g.refs,
            parts: g.parts,
        }
    }

    /// Keeps the scroll inside the keys and the song. Returns where beats and pitches
    /// are in `grid` this frame.
    fn settle_scroll(&mut self, grid: Rect) -> RollView {
        let row_h = self.row_h;
        if let Some(p) = self.center_pitch.take() {
            self.scroll_y = (127 - p as i32) as f32 * row_h - grid.height() / 2.0;
        }
        self.scroll_y = self
            .scroll_y
            .clamp(0.0, (128.0 * row_h - grid.height()).max(0.0));
        self.scroll_beats = self.scroll_beats.max(0.0);
        RollView {
            grid,
            ppb: self.px_per_beat,
            scroll: self.scroll_beats,
            scroll_y: self.scroll_y,
            row_h,
        }
    }
}

/// The name of a pitch without its octave, sharps only.
fn pitch_class_name(pitch: u8) -> &'static str {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    NAMES[(pitch % 12) as usize]
}

/// Studio One numbering: middle C (60) is C3.
pub fn note_name(pitch: u8) -> String {
    format!("{}{}", pitch_class_name(pitch), pitch as i32 / 12 - 2)
}

fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// A note of another track, shown faintly behind the notes (Domino's onion skin).
struct OnionNote {
    note: MidiNote,
    color: Color32,
    track: TrackId,
}

/// The notes of the tracks on the onion skin, without the track `shown` itself.
fn onion_notes(session: &Session, shown: TrackId) -> Vec<OnionNote> {
    session
        .onion
        .iter()
        .filter(|id| **id != shown)
        .filter_map(|id| session.find_track(*id))
        .flat_map(|t| {
            let color = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
            let track = t.id;
            gather(&t.clips).notes.into_iter().map(move |note| OnionNote { note, color, track })
        })
        .collect()
}

pub fn draw_piano_roll(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut EditorState,
    engine: &AudioEngine,
    playhead: f64,
    actions: &mut Vec<UiAction>,
) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let ptr = Pointer::read(ui);
    if ptr.pressed {
        st.focused = ptr.pos.map(|p| full.contains(p)).unwrap_or(false);
    }

    let pal = roll_palette();
    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, pal.base);
    let toolbar_rect = Rect::from_min_size(full.min, Vec2::new(full.width(), TOOLBAR_H));
    painter.rect_filled(toolbar_rect, CornerRadius::ZERO, pal.chrome);

    let Some(track) = st.track.and_then(|id| session.tracks.iter().find(|t| t.id == id)) else {
        st.close();
        idle_toolbar(ui, toolbar_rect);
        return;
    };
    let track_id = track.id;
    let color = Color32::from_rgb(track.color[0], track.color[1], track.color[2]);
    let mut work = st.take_work(track);
    let title = match st.clip.and_then(|id| track.clips.iter().find(|c| c.id == id)) {
        Some(part) => format!("{}  ·  {}", track.name, part.name),
        None => track.name.clone(),
    };
    let onion = onion_notes(session, track_id);
    let count = work.notes.len();
    st.selected.retain(|&i| i < count);
    st.erasing.retain(|&i| i < count);

    // The volume is the mixer channel's own value: the app's groups, automation, undo and the
    // engine take it up as they do the console's fader
    let volume_db = session
        .tracks
        .iter_mut()
        .find(|t| t.id == track_id && t.kind == TrackKind::Instrument)
        .map(|t| &mut t.volume_db);
    let head = Head { color, title, volume_db };
    if toolbar(ui, st, &mut session.quantize, toolbar_rect, playhead, head) {
        actions.push(UiAction::SelectTrack(track_id));
    }

    // ---------- Layout ----------
    let avail = Panes::under_ruler(full, toolbar_rect);
    st.sync_lane_heights();
    gestures::follow_lane_drag(st, &ptr, avail);
    let panes = Panes::new(
        full,
        toolbar_rect,
        st.events_shown,
        &st.lanes,
        fit_lanes(&st.lane_heights, avail),
    );
    // A press on a border is not a press in the lanes
    if ptr.pressed && !ptr.pos.is_some_and(|p| panes.on_border(p)) {
        st.ctl.focused = ptr.pos.is_some_and(|p| panes.in_control_lane(p));
    }

    // ---------- The lists left of the keys ----------
    // The instrument tracks, for moving between them (Domino's track select pane)
    let order: Vec<TrackId> = session
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Instrument && !session.is_hidden(t.id))
        .map(|t| t.id)
        .collect();
    track_list(ui, session, st, panes.list, &order);
    if ptr.pressed {
        st.list_focused = st.events_shown && ptr.pos.is_some_and(|p| panes.events.contains(p));
    }
    if st.events_shown {
        if let Some(i) = event_list(ui, st, &mut work.notes, panes.events, playhead, color) {
            st.reveal(work.notes[i].start, work.notes[i].pitch, panes.grid);
        }
    }

    // ---------- Scroll and zoom ----------
    gestures::wheel(ui, st, &panes, ptr.modifiers.alt, &order, track_id);
    let view = st.settle_scroll(panes.grid);
    st.view = Some(Rect::from_min_max(panes.ruler.min, panes.grid.max));
    let grid_len = session.quantize.grid();
    // Ctrl while holding a note turns the grid around (Domino); Shift is always free
    let ctrl_flips = st.drag.as_ref().is_some_and(|d| !d.ctrl_at_press);
    let snapped = st.snap != (ptr.modifiers.command && ctrl_flips);
    let free = ptr.modifiers.shift || !snapped;

    gestures::key_preview(ui, st, engine, panes.keys, &view, &ptr, track_id);

    // ---------- The mouse on the notes ----------
    let gresp = ui.interact(panes.grid, Id::new("pr_grid"), Sense::click_and_drag());
    let right_double = gestures::right_press(st, &gresp, panes.grid, &ptr);
    let na = NoteArea {
        view,
        ptr,
        tool: gestures::tool_in_effect(st.tool, ptr.modifiers.alt),
        grid_len,
        snap: (!free).then_some(grid_len),
        snap_on: st.snap,
    };
    let placing = gestures::hover(ui, st, na, &gresp, &work.notes);
    gestures::press(st, na, &gresp, &mut work.notes);
    gestures::drag_held(st, na, &mut work.notes);
    gestures::clicks(st, na, &gresp, &mut work.notes, right_double);
    gestures::sound_held(st, engine, &view, &ptr, &work.notes, track_id);
    let split_mark = gestures::tools(st, na, &gresp, &mut work.notes, &onion, track_id, actions);
    let mut asked = gestures::menu(st, na.tool, &gresp, &mut work.notes, &onion);

    // ---------- Keys and menus ----------
    commands::run_commands(st, &mut work, &view, grid_len, playhead, &mut asked);
    commands::run_asked(st, &mut work.notes, asked, grid_len);
    commands::step_input(st, &mut work.notes, &view);
    commands::batch_edits(ui, st, &mut work.notes, grid_len, panes.grid.center(), &ptr);

    // ---------- The lanes under the notes ----------
    let velocity = panes.velocity();
    gestures::velocity_stroke(ui, st, &view, &ptr, velocity.unwrap_or(Rect::NOTHING), &mut work.notes);
    let sel_spans = if panes.lanes.iter().any(|(lane, _)| matches!(lane, LaneView::Control(_))) {
        selected_spans(&work.notes, &st.selected)
    } else {
        Vec::new()
    };
    let inp = LaneInput {
        tool: na.tool,
        shape: st.shape,
        step: control_step(st.px_per_beat),
        color,
        view: view.lanes(),
        modifiers: ptr.modifiers,
        seed: ptr.seed(),
        only: (!sel_spans.is_empty()).then_some(sel_spans.as_slice()),
        pal,
    };
    for (shown, rect) in &panes.lanes {
        if let LaneView::Control(lane) = shown {
            control_lane(ui, &mut st.ctl, &mut work.controls, *lane, *rect, &inp);
        }
    }
    let border_lines = gestures::lane_borders(ui, st, &panes, &ptr);

    gestures::ruler(ui, st, na, &panes, &work.notes, playhead, actions);

    // ---------- Paint ----------
    let tint = NoteTint::new(st, color, work.notes.len());
    let over = Overlays { parts: &work.parts, onion: &onion, placing, split_mark };
    paint::note_area(ui, st, na, &pal, &tint, &work.notes, &over);
    paint::keys(ui, st, &view, panes.keys, &pal);
    paint::velocity_lane(ui, st, &view, velocity, &pal, &tint, &work.notes);
    lanes::lane_heads(ui, &painter, st, &panes, &pal);
    paint::border_lines(&painter, &panes, &border_lines, &pal);
    paint::ruler(ui, st, &view, panes.ruler, &pal, color, &work.parts);
    painter.rect_filled(panes.corner, CornerRadius::ZERO, pal.chrome);
    paint::cursors(&painter, st, &view, &panes, playhead);

    put_back(st, session, work, track_id, ptr.any_down, actions);
}

/// While a button is down the edits stay in the editor; then they go into the track's
/// parts, and a track asked for meanwhile is shown.
fn put_back(
    st: &mut EditorState,
    session: &mut Session,
    work: Work,
    track_id: TrackId,
    button_down: bool,
    actions: &mut Vec<UiAction>,
) {
    st.span = st
        .selected
        .iter()
        .filter_map(|&i| work.notes.get(i))
        .map(|n| (n.start, n.start + n.length, n.pitch, n.pitch))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2), a.3.max(b.3)));
    if button_down {
        st.work = Some(work);
    } else if work.notes != work.original || work.controls != work.original_controls {
        st.ctl.park(&work.controls);
        let refs = scatter(session, track_id, &work.notes, &work.controls);
        st.refs = st.selected.map(|i| refs.get(i).copied());
        if let Some(r) = st.refs.items().first() {
            st.clip = Some(r.part);
        }
    } else {
        st.ctl.park(&work.controls);
        st.refs = st.selected.map(|i| work.refs.get(i).copied());
    }
    if st.work.is_none() {
        if let Some(to) = st.switch_to.take().filter(|to| st.track != Some(*to)) {
            st.show_track(session, to);
            actions.push(UiAction::SelectTrack(to));
        }
    }
}

/// Clean power-of-two beat step (`1/64 ..= 1/4`) targeting ~2 px spacing so control
/// curves draw smoothly at any zoom level and grid setting.
fn control_step(ppb: f32) -> f64 {
    let target = 2.0 / ppb.max(1.0) as f64;
    let mut step = 1.0 / 64.0;
    while step < target && step < 0.25 {
        step *= 2.0;
    }
    step
}

/// Merged, sorted `(start, end)` beat spans of the selected notes.
fn selected_spans(notes: &[MidiNote], selected: &Selection<usize>) -> Vec<(f64, f64)> {
    let mut spans: Vec<(f64, f64)> = selected
        .iter()
        .filter_map(|&i| notes.get(i))
        .map(|n| (n.start, n.start + n.length.max(0.0)))
        .collect();
    if spans.is_empty() {
        return spans;
    }
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut merged: Vec<(f64, f64)> = Vec::with_capacity(spans.len());
    for (s, e) in spans {
        if let Some(last) = merged.last_mut().filter(|last| s <= last.1 + 1e-9) {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    merged
}
