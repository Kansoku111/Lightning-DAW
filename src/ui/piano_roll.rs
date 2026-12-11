use crate::audio::AudioEngine;
use crate::model::events::merge_notes;
use crate::model::note_edit::{duplicate, take_over, Area, Clipboard};
use crate::model::note_ops::{self, Change};
use crate::model::event_list::{bbt_text, eval, parse_pitch, parse_position};
use crate::model::controls::{Control, Lane, Shape};
use crate::model::step_input::{Step, StepInput};
use crate::vst3_host::MidiEvent;
use crate::ui::control_lane::{self, control_lane, paint_shape, CtlState, LaneInput, LaneView};
use crate::model::pen::{self, Grab, PenDefaults};
use crate::model::track_notes::{editable, gather, scatter, NoteRef, PartSpan};
use crate::model::track_view::{step_track, KeyMemory};
use crate::model::session::TrackKind;
use std::collections::HashMap;
use crate::model::quantize::{grid_name, Quantize};
use crate::model::range::split_notes;
use crate::model::session::{Clip, ClipContent, ClipId, MidiNote, Session, TrackId, BEATS_PER_BAR};
use crate::theme::{
    mix_color, octave_tint, s1_icon_button, s1_toggle_button, velocity_color, NoteColors, S1Colors, S1Icon,
};
use egui::RichText;
use crate::ui::pattern_editor::PatternGrid;
use crate::ui::arrange::{dashed_outline, paint_ruler_numbers};
use crate::ui::command::{self, Cmd, NavMode};
use crate::ui::selection::{step_target, Selection};
use crate::ui::zoom::{height_wheel, Zoom, ZoomHistory, Zoomable};
use crate::ui::{EditCmd, NoteOp, Tool, UiAction};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Layout, Pos2, Rect, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::time::{Duration, Instant};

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
    /// Velocities before the stroke
    orig: Vec<u8>,
    /// Only these notes change (the selection at the press)
    only: Option<Vec<usize>>,
    /// Drawing a shape from the press (not freehand)
    line: Option<Shape>,
    /// Random values stay the same through the stroke
    seed: u64,
}

#[derive(Default)]
struct EventList {
    scroll: f32,
    /// The cell being typed in
    cell: Option<Cell>,
    /// A note name typed to add a note at the song cursor
    add: String,
    /// The selection focus the list last scrolled to
    followed: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Column {
    Position,
    Pitch,
    Length,
    Velocity,
}

struct Cell {
    note: usize,
    column: Column,
    text: String,
    fresh: bool,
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

/// A line between the note area and the lanes, or between the first two lanes.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Border {
    /// The note area and the first lane
    Top,
    /// The first lane and the second
    Between,
}

/// A lane border being dragged: where the pointer pressed and the heights drawn then.
struct LaneDrag {
    border: Border,
    press_y: f32,
    start: Vec<f32>,
    /// The heights follow the pointer once it has moved (a click changes nothing)
    moved: bool,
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

    /// Arrow keys while a note is held (Domino): left / right its length, up / down
    /// its velocity (Shift: by 10). False when no note is held.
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
        self.drag.is_some() || self.rubber.is_some()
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

    /// Nothing open (another song).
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
}

/// Studio One numbering: middle C (60) is C3.
pub fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[(pitch % 12) as usize], pitch as i32 / 12 - 2)
}

fn delete_notes(notes: &mut Vec<MidiNote>, selected: &mut Selection<usize>) {
    let mut idx = selected.items().to_vec();
    selected.clear();
    idx.sort_unstable_by(|a, b| b.cmp(a));
    for i in idx {
        if i < notes.len() {
            notes.remove(i);
        }
    }
}

fn transpose(notes: &mut [MidiNote], selected: &[usize], semitones: i32) {
    for &j in selected {
        notes[j].pitch = (notes[j].pitch as i32 + semitones).clamp(0, 127) as u8;
    }
}

/// The select tool's right-click menu.
fn edit_menu(
    ui: &mut Ui,
    st: &mut EditorState,
    count: usize,
    delete_selected: &mut bool,
    quantize: &mut Option<f64>,
    onion: Option<&mut bool>,
) {
    let has_sel = !st.selected.is_empty();
    for (text, cmd, enabled) in [
        ("切り取り", EditCmd::Cut, has_sel),
        ("コピー", EditCmd::Copy, has_sel),
        ("貼り付け", EditCmd::Paste, !st.clipboard.is_empty()),
        ("複製", EditCmd::Duplicate, has_sel),
    ] {
        let text = command::label(text, Cmd::Edit(cmd));
        if ui.add_enabled(enabled, egui::Button::new(text)).clicked() {
            st.pending.push(cmd);
            ui.close_menu();
        }
    }
    ui.separator();
    if ui
        .add_enabled(
            has_sel,
            egui::Button::new(command::label("削除", Cmd::Edit(EditCmd::Delete))),
        )
        .clicked()
    {
        *delete_selected = true;
        ui.close_menu();
    }
    if ui.button("クオンタイズ").clicked() {
        *quantize = Some(1.0);
        ui.close_menu();
    }
    if ui
        .button(command::label("クオンタイズ 50%", Cmd::Edit(EditCmd::QuantizeHalf)))
        .clicked()
    {
        *quantize = Some(0.5);
        ui.close_menu();
    }
    for (text, cmd, enabled) in [
        ("タイミングを戻す", EditCmd::RestoreTiming, true),
        ("結合", EditCmd::Merge, st.selected.items().len() > 1),
    ] {
        let button = egui::Button::new(command::label(text, Cmd::Edit(cmd)));
        if ui.add_enabled(enabled, button).clicked() {
            st.pending.push(cmd);
            ui.close_menu();
        }
    }
    if ui
        .button(command::label("すべて選択", Cmd::Edit(EditCmd::SelectAll)))
        .clicked()
    {
        st.selected.set_all((0..count).collect());
        ui.close_menu();
    }
    ui.separator();
    for (text, ops) in [("加工", &NoteOp::EDITS[..]), ("絞り込み", &NoteOp::FILTERS[..])] {
        ui.menu_button(text, |ui| {
            for &op in ops {
                let enabled = has_sel || NoteOp::FILTERS.contains(&op);
                if ui.add_enabled(enabled, egui::Button::new(op.name())).clicked() {
                    st.ops.push(op);
                    ui.close_menu();
                }
            }
        });
    }
    // The onion skin notes inside the selection, copied to this track
    if let Some(take) = onion {
        ui.separator();
        if ui
            .add_enabled(st.area.is_some() || has_sel, egui::Button::new("重ねた音符を写す"))
            .clicked()
        {
            *take = true;
            ui.close_menu();
        }
    }
}

/// Runs a batch edit on the selection. Narrowing starts from all notes when
/// none is selected.
fn run_op(
    notes: &mut [MidiNote],
    selected: &mut Selection<usize>,
    op: NoteOp,
    values: &[String],
    grid: f64,
    seed: u64,
) {
    let sel: Vec<usize> = selected.iter().copied().collect();
    if sel.is_empty() && !NoteOp::FILTERS.contains(&op) {
        return;
    }
    let which = note_ops::targets(notes.len(), &sel);
    let num = |k: usize| {
        let default = op.fields().get(k).and_then(|(_, v)| v.parse().ok()).unwrap_or(0.0);
        values.get(k).and_then(|v| v.trim().parse::<f64>().ok()).unwrap_or(default)
    };
    let beats = |k: usize| pen::from_ticks(num(k).round() as i64);
    let change = |k: usize| values.get(k).and_then(|v| Change::parse(v));
    let narrowed = match op {
        NoteOp::Batch => {
            note_ops::batch(notes, &which, change(0), change(1), change(2));
            None
        }
        NoteOp::Compress => {
            note_ops::compress(notes, &which, num(0) / 100.0);
            None
        }
        NoteOp::StrumUp | NoteOp::StrumDown => {
            note_ops::strum(notes, &which, beats(0), op == NoteOp::StrumUp);
            None
        }
        NoteOp::Humanize => {
            note_ops::humanize(notes, &which, beats(0), num(1), seed);
            None
        }
        NoteOp::FixOverlaps => {
            note_ops::fix_overlaps(notes, &which);
            None
        }
        NoteOp::Reverse => {
            note_ops::reverse(notes, &which);
            None
        }
        NoteOp::Swing => {
            note_ops::swing_quantize(notes, &which, grid, num(0));
            None
        }
        NoteOp::ChordTop | NoteOp::ChordBottom => {
            Some(note_ops::chord_edge(notes, &which, op == NoteOp::ChordTop))
        }
        NoteOp::OnBeat | NoteOp::OffBeat => {
            Some(note_ops::on_beat(notes, &which, op == NoteOp::OnBeat))
        }
        NoteOp::LengthRange => Some(note_ops::length_range(notes, &which, beats(0), beats(1))),
    };
    if let Some(keep) = narrowed {
        selected.set_all(keep);
    }
}

/// Back / Next of the step input: a triangle pointing that way.
fn step_button(ui: &mut Ui, forward: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), Sense::click());
    let pal = roll_palette();
    let bg = if resp.hovered() { pal.button_hover } else { pal.button };
    ui.painter().rect_filled(rect, crate::theme::rad(4), bg);
    let c = rect.center();
    let d = if forward { 1.0 } else { -1.0 };
    ui.painter().add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(c.x + 4.0 * d, c.y),
            Pos2::new(c.x - 3.0 * d, c.y - 4.5),
            Pos2::new(c.x - 3.0 * d, c.y + 4.5),
        ],
        pal.text,
        Stroke::NONE,
    ));
    resp
}

/// Picks what lane `k` shows; a second lane can be opened or closed. `heights` are the
/// lanes' heights, in the same order.
fn lane_menu(ui: &mut Ui, lanes: &mut Vec<LaneView>, heights: &mut Vec<f32>, k: usize) {
    let pick = |ui: &mut Ui, lanes: &mut Vec<LaneView>, view: LaneView, text: String| {
        if ui.selectable_label(lanes[k] == view, text).clicked() {
            // Shown in the other lane already: they change places
            if let Some(other) = lanes.iter().position(|v| *v == view) {
                lanes.swap(k, other);
            } else {
                lanes[k] = view;
            }
            ui.close_menu();
        }
    };
    pick(ui, lanes, LaneView::Velocity, "ベロシティ".into());
    pick(ui, lanes, LaneView::Control(Lane::Bend), Lane::Bend.name());
    for n in [1, 11, 7, 10, 64] {
        pick(ui, lanes, LaneView::Control(Lane::Cc(n)), Lane::Cc(n).name());
    }
    ui.menu_button("CC", |ui| {
        egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            for n in 0..128u8 {
                pick(ui, lanes, LaneView::Control(Lane::Cc(n)), Lane::Cc(n).name());
            }
        });
    });
    ui.separator();
    if lanes.len() < 2 {
        if ui.button("段を足す").clicked() {
            let next = if lanes[0] == LaneView::Velocity {
                LaneView::Control(Lane::Bend)
            } else {
                LaneView::Velocity
            };
            lanes.push(next);
            heights.resize(lanes.len(), VEL_H);
            ui.close_menu();
        }
    } else if ui.button("この段を閉じる").clicked() {
        lanes.remove(k);
        if k < heights.len() {
            heights.remove(k);
        }
        ui.close_menu();
    }
}

fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// The height the lanes may take in a panel `avail` high: what is left once the note
/// area has `MIN_GRID_H` and the pixel above the lanes.
fn lane_room(avail: f32) -> f32 {
    (avail - MIN_GRID_H - LANE_GAP).max(0.0)
}

/// `v` within `lo..=hi`. Never panics: a `hi` below `lo` gives `lo`.
fn clamp_span(v: f32, lo: f32, hi: f32) -> f32 {
    v.max(lo).min(hi.max(lo))
}

/// The heights the lanes are drawn with in a panel `avail` high. The stored heights are
/// not changed here: while they fit they are drawn as they are; when they do not, each
/// lane gives up the same share of what it has above the minimum.
fn fit_lanes(heights: &[f32], avail: f32) -> Vec<f32> {
    let heights: Vec<f32> = heights.iter().map(|h| h.max(MIN_LANE_H)).collect();
    let room = lane_room(avail);
    let want: f32 = heights.iter().sum();
    if heights.is_empty() || want <= room {
        return heights;
    }
    // The minimum gives way only where the panel cannot hold every lane at it
    let n = heights.len() as f32;
    let floor = MIN_LANE_H.min(room / n);
    let spare: f32 = heights.iter().map(|h| h - floor).sum();
    let share = if spare > 0.0 {
        ((room - floor * n) / spare).clamp(0.0, 1.0)
    } else {
        0.0
    };
    heights.iter().map(|h| floor + (h - floor) * share).collect()
}

/// The (top, bottom) edge of each lane when the lanes are stacked up from `bottom`; the
/// first lane is the top one.
fn stack_lanes(bottom: f32, heights: &[f32]) -> Vec<(f32, f32)> {
    let mut edges = Vec::with_capacity(heights.len());
    let mut y = bottom;
    for h in heights.iter().rev() {
        edges.push((y - h, y));
        y -= h;
    }
    edges.reverse();
    edges
}

/// The range the first lane may take while the top border moves: from the minimum (or
/// its own height, if that is less) up to what the note area leaves beside the other lanes.
fn top_range(start: &[f32], avail: f32) -> (f32, f32) {
    let first = start.first().copied().unwrap_or(MIN_LANE_H);
    let rest: f32 = start.iter().skip(1).sum();
    let lo = MIN_LANE_H.min(first);
    (lo, (lane_room(avail) - rest).max(lo))
}

/// The heights after dragging `border` by `dy` pixels (positive is down) from `start`.
/// Dragging the top border up makes the first lane taller; dragging the border between
/// the first two lanes trades height between them and keeps their total.
fn drag_lanes(border: Border, start: &[f32], dy: f32, avail: f32) -> Vec<f32> {
    let mut out = start.to_vec();
    match border {
        Border::Top => {
            if let Some(first) = out.first_mut() {
                let (lo, hi) = top_range(start, avail);
                *first = clamp_span(start[0] - dy, lo, hi);
            }
        }
        Border::Between => {
            if start.len() >= 2 {
                let total = start[0] + start[1];
                // Both lanes keep the minimum, unless the two together cannot hold it
                let lo = MIN_LANE_H.min(total / 2.0);
                let first = clamp_span(start[0] + dy, lo, total - lo);
                out[0] = first;
                out[1] = total - first;
            }
        }
    }
    out
}

/// The heights after a double click on `border`: the lanes it separates go back to the
/// default height.
fn reset_lanes(border: Border, start: &[f32], avail: f32) -> Vec<f32> {
    let mut out = start.to_vec();
    match border {
        Border::Top => {
            if let Some(first) = out.first_mut() {
                let (lo, hi) = top_range(start, avail);
                *first = clamp_span(VEL_H, lo, hi);
            }
        }
        Border::Between => {
            if out.len() >= 2 {
                out[0] = VEL_H;
                out[1] = VEL_H;
            }
        }
    }
    out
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
    let (pressed, primary_pressed, primary_down, ptr_pos, modifiers) = ui.input(|i| {
        (
            i.pointer.any_pressed(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
            i.pointer.interact_pos(),
            i.modifiers,
        )
    });
    if pressed {
        st.focused = ptr_pos.map(|p| full.contains(p)).unwrap_or(false);
    }


    let pal = roll_palette();
    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, pal.base);
    let toolbar = Rect::from_min_size(full.min, Vec2::new(full.width(), TOOLBAR_H));
    painter.rect_filled(toolbar, CornerRadius::ZERO, pal.chrome);

    let Some(ti) = st
        .track
        .and_then(|id| session.tracks.iter().position(|t| t.id == id))
    else {
        st.close();
        return;
    };
    let track_id = session.tracks[ti].id;
    let rgb = session.tracks[ti].color;
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let track_name = session.tracks[ti].name.clone();
    // The whole track as one list of notes in song positions
    let mut work = match st.work.take() {
        Some(w) => w,
        None => {
            let g = gather(&session.tracks[ti].clips);
            let index: HashMap<NoteRef, usize> =
                g.refs.iter().enumerate().map(|(i, r)| (*r, i)).collect();
            st.selected = st.refs.map(|r| index.get(&r).copied());
            st.ctl.unpark(&g.controls);
            Work {
                original: g.notes.clone(),
                notes: g.notes,
                original_controls: g.controls.clone(),
                controls: g.controls,
                refs: g.refs,
                parts: g.parts,
            }
        }
    };
    let clip_name = st
        .clip
        .and_then(|id| session.tracks[ti].clips.iter().find(|c| c.id == id))
        .map(|c| c.name.clone());
    let parts = work.parts.clone();
    // Other tracks' notes, faint behind (Domino's onion skin)
    let ghosts: Vec<(MidiNote, Color32, TrackId)> = session
        .onion
        .iter()
        .filter(|id| **id != track_id)
        .filter_map(|id| session.find_track(*id))
        .flat_map(|t| {
            let c = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
            let id = t.id;
            gather(&t.clips).notes.into_iter().map(move |n| (n, c, id))
        })
        .collect();
    // Song positions: the notes are not counted from a part's start
    let clip_start = 0.0;
    let notes = &mut work.notes;
    let count = notes.len();
    st.selected.retain(|&i| i < count);
    st.erasing.retain(|&i| i < count);

    // Toolbar: tools and part name left, what the pen puts down and the grid right
    let mut lt = ui.new_child(
        UiBuilder::new()
            .max_rect(toolbar.shrink2(Vec2::new(6.0, 4.0)))
            .layout(Layout::left_to_right(Align::Center)),
    );
    lt.spacing_mut().item_spacing.x = 2.0;
    for (icon, choice, name) in [
        (S1Icon::Pointer, Tool::Arrow, "選択"),
        (S1Icon::Pencil, Tool::Pen, "ペン"),
        (S1Icon::Knife, Tool::Split, "分割"),
        (S1Icon::Eraser, Tool::Eraser, "消しゴム"),
        (S1Icon::Monitor, Tool::Listen, "リッスン"),
    ] {
        if s1_icon_button(&mut lt, icon, st.tool == choice, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
            .on_hover_text(command::label(name, Cmd::Tool(choice)))
            .clicked()
        {
            st.tool = choice;
        }
    }
    lt.add_space(6.0);
    if s1_icon_button(&mut lt, S1Icon::List, st.events_shown, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
        .on_hover_text(command::label("イベントリスト", Cmd::EventList))
        .clicked()
    {
        st.events_shown = !st.events_shown;
    }
    // How the pen draws in the lanes below
    let (shape_rect, shape_resp) = lt.allocate_exact_size(Vec2::new(22.0, 18.0), Sense::click());
    let shape_popup = Id::new("pr_shape");
    lt.painter().rect_filled(
        shape_rect,
        crate::theme::rad(4),
        if shape_resp.hovered() { pal.button_hover } else { pal.button },
    );
    paint_shape(lt.painter(), shape_rect, st.shape, pal.text);
    if shape_resp.clicked() {
        lt.memory_mut(|m| m.toggle_popup(shape_popup));
    }
    egui::popup::popup_below_widget(
        &lt,
        shape_popup,
        &shape_resp,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(120.0);
            for shape in Shape::ALL {
                if ui.selectable_label(st.shape == shape, shape.name()).clicked() {
                    st.shape = shape;
                }
            }
        },
    );
    shape_resp.on_hover_text("描く形");
    // Step input, and its Back / Next while it is on
    if s1_icon_button(&mut lt, S1Icon::Keyboard, st.step.is_some(), S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
        .on_hover_text("ステップ入力")
        .clicked()
    {
        st.step = match st.step {
            Some(_) => None,
            None => {
                let g = session.quantize.grid();
                Some(StepInput::new((playhead / g).floor() * g))
            }
        };
        st.step_events.clear();
    }
    if st.step.is_some() {
        for forward in [false, true] {
            if step_button(&mut lt, forward).clicked() {
                st.step_events.push(if forward { Step::Next } else { Step::Back });
            }
        }
    }
    lt.add_space(8.0);
    let (swatch, _) = lt.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::hover());
    lt.painter().rect_filled(swatch, crate::theme::rad(2), color);
    lt.add_space(4.0);
    lt.label(
        RichText::new(match clip_name {
            Some(part) => format!("{}  ·  {}", track_name, part),
            None => track_name,
        })
            .size(11.5)
            .color(S1Colors::TEXT_PRIMARY()),
    );
    let mut tb = ui.new_child(
        UiBuilder::new()
            .max_rect(toolbar.shrink2(Vec2::new(8.0, 4.0)))
            .layout(Layout::right_to_left(Align::Center)),
    );
    tb.spacing_mut().item_spacing.x = 2.0;
    // Right to left; keys 1-6 pick 1/1 .. 1/32
    for (label, g) in [
        ("1/32", 0.125),
        ("1/16", 0.25),
        ("1/8", 0.5),
        ("1/4", 1.0),
        ("1/2", 2.0),
        ("1/1", 4.0),
    ] {
        if s1_toggle_button(
            &mut tb,
            label,
            (session.quantize.grid() - g).abs() < 1e-9,
            S1Colors::ACCENT(),
            Vec2::new(34.0, 18.0),
        )
        .clicked()
        {
            st.set_grid(&mut session.quantize, g);
        }
    }
    tb.add_space(6.0);
    if s1_icon_button(&mut tb, S1Icon::Magnet, st.snap, S1Colors::ACCENT(), Vec2::new(22.0, 18.0))
        .on_hover_text(command::label("スナップ", Cmd::Snap))
        .clicked()
    {
        st.snap = !st.snap;
    }
    if s1_toggle_button(
        &mut tb,
        "色",
        st.note_colors == NoteColors::Velocity,
        S1Colors::ACCENT(),
        Vec2::new(22.0, 18.0),
    )
    .on_hover_text("ノートの色: ベロシティ / トラックの色")
    .clicked()
    {
        st.note_colors = match st.note_colors {
            NoteColors::Velocity => NoteColors::Track,
            NoteColors::Track => NoteColors::Velocity,
        };
    }
    // Quantize program A-G, left of the grid it holds
    let current = session.quantize.current;
    let programs = session.quantize.programs;
    let letter = Quantize::letter(current).to_string();
    egui::menu::menu_custom_button(
        &mut tb,
        egui::Button::new(egui::RichText::new(letter).size(10.0)).min_size(Vec2::new(20.0, 18.0)),
        |ui| {
            for (i, &g) in programs.iter().enumerate() {
                let cmd = Cmd::QuantizeProgram(i as u8 + 1);
                let text = format!("{}  {}", Quantize::letter(i), grid_name(g));
                if ui
                    .selectable_label(i == current, command::label(&text, cmd))
                    .clicked()
                {
                    st.select_quantize_program(&mut session.quantize, i);
                    ui.close_menu();
                }
            }
        },
    )
    .response
    .on_hover_text("クオンタイズ設定");
    tb.add_space(10.0);
    let mut velocity = st.pen.velocity;
    if tb
        .add(egui::DragValue::new(&mut velocity).range(1..=127).prefix("V "))
        .on_hover_text("ベロシティ")
        .changed()
    {
        st.pen.velocity = velocity;
    }
    let mut ticks = pen::to_ticks(st.pen.length);
    if tb
        .add(egui::DragValue::new(&mut ticks).range(1..=7680).prefix("♪ "))
        .on_hover_text("長さ (Tick)")
        .changed()
    {
        st.pen.length = pen::from_ticks(ticks);
    }

    let body_top = toolbar.bottom();
    let events_w = if st.events_shown { EVENTS_W } else { 0.0 };
    let side = full.left() + LIST_W + events_w;
    let list = Rect::from_min_max(
        Pos2::new(full.left(), body_top),
        Pos2::new(full.left() + LIST_W - 1.0, full.bottom()),
    );
    let events = Rect::from_min_max(Pos2::new(list.right() + 1.0, body_top), Pos2::new(side - 1.0, full.bottom()));
    let ruler = Rect::from_min_max(
        Pos2::new(side + KEYS_W, body_top),
        Pos2::new(full.right(), body_top + RULER_H),
    );
    // The lanes under the notes: velocity, controllers, pitch bend. A border held here
    // moves them before they are laid out, so they follow the pointer without a lag.
    let avail = (full.bottom() - ruler.bottom()).max(0.0);
    st.sync_lane_heights();
    if primary_pressed || !primary_down {
        st.lane_drag = None;
    }
    if let (Some(drag), Some(p)) = (st.lane_drag.as_mut(), ptr_pos) {
        drag.moved |= p.y != drag.press_y;
        if drag.moved {
            st.lane_heights = drag_lanes(drag.border, &drag.start, p.y - drag.press_y, avail);
        }
    }
    let drawn = fit_lanes(&st.lane_heights, avail);
    let bands = stack_lanes(full.bottom(), &drawn);
    let lanes_top = bands.first().map_or(full.bottom(), |b| b.0);
    let lane_rects: Vec<(LaneView, Rect)> = st
        .lanes
        .iter()
        .zip(&bands)
        .enumerate()
        .map(|(k, (v, &(top, bottom)))| {
            // Every lane below the first starts one pixel lower: the gap between them
            let top = if k > 0 { (top + LANE_GAP).min(bottom) } else { top };
            let r = Rect::from_min_max(Pos2::new(side + KEYS_W, top), Pos2::new(full.right(), bottom));
            (*v, r)
        })
        .collect();
    // The borders that drag: above the first lane and between the first two. `gap` is the
    // top of the pixel between the two areas it separates.
    let zone_at = |y: f32| {
        Rect::from_min_max(
            Pos2::new(side, y - BORDER_REACH),
            Pos2::new(full.right(), y + BORDER_REACH),
        )
    };
    let mut borders: Vec<(Border, Rect, f32)> = Vec::new();
    if !bands.is_empty() {
        borders.push((Border::Top, zone_at(lanes_top), lanes_top - LANE_GAP));
    }
    if let Some(&(y, _)) = bands.get(1) {
        borders.push((Border::Between, zone_at(y), y));
    }
    let vel = lane_rects.iter().find(|(v, _)| *v == LaneView::Velocity).map(|(_, r)| *r);
    let vel_shown = vel.is_some();
    let vel = vel.unwrap_or(Rect::NOTHING);
    // A press on a border is not a press in the lanes
    let on_border = pressed && ptr_pos.is_some_and(|p| borders.iter().any(|(_, z, _)| z.contains(p)));
    if pressed && !on_border {
        st.ctl.focused = ptr_pos.is_some_and(|p| {
            lane_rects.iter().any(|(v, r)| matches!(v, LaneView::Control(_)) && r.contains(p))
        });
    }
    let grid = Rect::from_min_max(
        Pos2::new(side + KEYS_W, ruler.bottom()),
        Pos2::new(full.right(), (lanes_top - LANE_GAP).max(ruler.bottom())),
    );
    let keys = Rect::from_min_max(
        Pos2::new(side, grid.top()),
        Pos2::new(grid.left() - 1.0, grid.bottom()),
    );
    // The instrument tracks, for moving between them (Domino's track select pane)
    let order: Vec<TrackId> = session
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Instrument && !session.is_hidden(t.id))
        .map(|t| t.id)
        .collect();
    track_list(ui, session, st, list, &order);
    if pressed {
        st.list_focused = st.events_shown && ptr_pos.is_some_and(|p| events.contains(p));
    }
    if st.events_shown {
        if let Some(i) = event_list(ui, st, notes, events, playhead, color) {
            st.reveal(notes[i].start, notes[i].pitch, grid);
        }
    }

    // Wheel: vertical scroll, Shift = horizontal, Ctrl = zoom, Ctrl+Shift = key height
    if let Some(hover) = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| full.contains(*p) && p.y > toolbar.bottom() && !events.contains(*p))
    {
        let (delta, zoom, height, raw) = ui.input(|i| {
            (i.smooth_scroll_delta, i.zoom_delta(), height_wheel(i), i.raw_scroll_delta)
        });
        if modifiers.alt && st.drag.is_none() {
            // Alt + wheel: the track before / after
            st.alt_wheel += raw.y + raw.x;
            const NOTCH: f32 = 40.0;
            if st.alt_wheel.abs() >= NOTCH {
                let step = if st.alt_wheel > 0.0 { -1 } else { 1 };
                st.alt_wheel = 0.0;
                if let Some(to) = step_track(&order, track_id, step) {
                    st.switch_to = Some(to);
                }
            }
        } else if st.drag.is_some() {
            // Holding a note: notches change its velocity, Shift its length
            st.wheel += raw;
            const NOTCH: f32 = 40.0;
            while st.wheel.y.abs() >= NOTCH {
                let up = st.wheel.y > 0.0;
                st.wheel.y -= NOTCH.copysign(st.wheel.y);
                st.drag_keys.push((0, if up { 5 } else { -5 }));
            }
            while st.wheel.x.abs() >= NOTCH {
                let longer = st.wheel.x > 0.0;
                st.wheel.x -= NOTCH.copysign(st.wheel.x);
                st.drag_keys.push((if longer { 1 } else { -1 }, 0));
            }
        } else if height != 1.0 {
            st.zooms.record_gesture(st.zoom(), Instant::now());
            let old = st.row_h;
            st.row_h = (old * height).clamp(ROW_H_RANGE.0, ROW_H_RANGE.1);
            let at = (hover.y - grid.top()).max(0.0);
            st.scroll_y = (st.scroll_y + at) * st.row_h / old - at;
        } else if zoom != 1.0 {
            st.zooms.record_gesture(st.zoom(), Instant::now());
            let anchor = st.scroll_beats + ((hover.x - grid.left()) / st.px_per_beat) as f64;
            st.px_per_beat = (st.px_per_beat * zoom).clamp(PPB_RANGE.0, PPB_RANGE.1);
            st.scroll_beats = anchor - ((hover.x - grid.left()) / st.px_per_beat) as f64;
        } else {
            st.scroll_y -= delta.y;
            st.scroll_beats -= (delta.x / st.px_per_beat) as f64;
        }
    }
    let row_h = st.row_h;
    if let Some(p) = st.center_pitch.take() {
        st.scroll_y = (127 - p as i32) as f32 * row_h - grid.height() / 2.0;
    }
    st.scroll_y = st
        .scroll_y
        .clamp(0.0, (128.0 * row_h - grid.height()).max(0.0));
    st.scroll_beats = st.scroll_beats.max(0.0);

    let ppb = st.px_per_beat;
    let scroll = st.scroll_beats;
    let scroll_y = st.scroll_y;
    let view_beats = (grid.width() / ppb) as f64;
    let x_of = |b: f64| grid.left() + ((b - scroll) as f32) * ppb;
    let beat_at = |x: f32| scroll + ((x - grid.left()) / ppb) as f64;
    let y_of = |pitch: u8| grid.top() + (127 - pitch as i32) as f32 * row_h - scroll_y;
    let pitch_at = |y: f32| -> i32 { 127 - ((y - grid.top() + scroll_y) / row_h).floor() as i32 };
    let grid_len = session.quantize.grid();
    // Ctrl while holding a note turns the grid around (Domino); Shift is always free
    let ctrl_flips = st.drag.as_ref().is_some_and(|d| !d.ctrl_at_press);
    let snapped = st.snap != (modifiers.command && ctrl_flips);
    let free = modifiers.shift || !snapped;
    let grid_snap = (!free).then_some(grid_len);
    st.view = Some(Rect::from_min_max(ruler.min, grid.max));
    let note_rect = |n: &MidiNote| {
        let x0 = x_of(clip_start + n.start);
        Rect::from_min_max(
            Pos2::new(x0, y_of(n.pitch) + 1.0),
            Pos2::new(
                (x0 + n.length as f32 * ppb).max(x0 + 3.0),
                y_of(n.pitch) + row_h - 1.0,
            ),
        )
    };
    let hit = |notes: &Vec<MidiNote>, pos: Pos2| -> Option<(usize, Grab)> {
        notes.iter().enumerate().rev().find_map(|(i, n)| {
            let r = note_rect(n);
            r.contains(pos).then(|| {
                let ends = r.width() > 10.0;
                let grab = if ends && pos.x > r.right() - 5.0 {
                    Grab::End
                } else if ends && pos.x < r.left() + 4.0 {
                    Grab::Start
                } else {
                    Grab::Body
                };
                (i, grab)
            })
        })
    };

    // ---------- Keyboard (preview) ----------
    let kresp = ui.interact(keys, Id::new("pr_keys"), Sense::click_and_drag());
    if kresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            let pitch = pitch_at(p.y).clamp(0, 127) as u8;
            if st.key_preview != Some((track_id, pitch)) {
                if let Some((t, old)) = st.key_preview.take() {
                    engine.preview_note(t, old, false);
                }
                engine.preview_note(track_id, pitch, true);
                st.key_preview = Some((track_id, pitch));
            }
        }
    } else if let Some((t, old)) = st.key_preview.take() {
        engine.preview_note(t, old, false);
    }

    // ---------- Note grid ----------
    let gresp = ui.interact(grid, Id::new("pr_grid"), Sense::click_and_drag());
    let (secondary_pressed, secondary_down, now) = ui.input(|i| {
        (i.pointer.secondary_pressed(), i.pointer.secondary_down(), i.time)
    });
    // Right button: cancels a held note, and a double click switches pen <-> select
    // (Domino). The press may land on a menu that the first click opened.
    let mut right_double = false;
    if secondary_pressed && st.drag.is_some() {
        st.pending.push(EditCmd::CancelDrag);
        st.right_press = None;
    } else if secondary_pressed {
        // The first press of the two must land on the notes themselves
        let on_grid = gresp.is_pointer_button_down_on() || st.right_press.is_some();
        if let Some(p) = ptr_pos.filter(|p| on_grid && grid.contains(*p)) {
            if st
                .right_press
                .is_some_and(|(t, o)| now - t < 0.35 && o.distance(p) < 8.0)
            {
                right_double = true;
                st.right_press = None;
                st.no_menu = true;
                st.tool = match st.tool {
                    Tool::Arrow => Tool::Pen,
                    Tool::Pen => Tool::Arrow,
                    t => t,
                };
            } else if gresp.is_pointer_button_down_on() {
                st.right_press = Some((now, p));
                st.no_menu = false;
            } else {
                st.right_press = None;
            }
        }
    }
    // Alt swaps the select and pen tools for a moment
    // Bend markers are for audio: here that tool is the select tool
    let tool = match (st.tool, modifiers.alt) {
        (Tool::Bend, _) => Tool::Arrow,
        (Tool::Arrow, true) => Tool::Pen,
        (Tool::Pen, true) => Tool::Arrow,
        (_, true) => Tool::Arrow,
        (t, false) => t,
    };
    let pen = tool == Tool::Pen;
    // Where the pen would put a note (Domino's placement frame)
    let mut ghost = None;
    if let Some(h) = gresp
        .hover_pos()
        .filter(|_| matches!(tool, Tool::Pen | Tool::Arrow) && st.drag.is_none())
    {
        match hit(notes, h) {
            Some((_, Grab::Body)) => ui.ctx().set_cursor_icon(CursorIcon::Move),
            Some(_) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            None if pen => ghost = st.pen.place(beat_at(h.x), pitch_at(h.y), clip_start, grid_snap),
            None => {
                if st.area.is_some_and(|a| a.contains(beat_at(h.x), pitch_at(h.y))) {
                    ui.ctx().set_cursor_icon(CursorIcon::Move);
                }
            }
        }
    }
    // Pen: a press holds a note (a new one on an empty place) until the release
    if pen && primary_pressed && st.drag.is_none() && gresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            let mut drag = NoteDrag {
                grab: Grab::Body,
                grab_beat: beat_at(p.x),
                grab_pitch: pitch_at(p.y),
                orig: Vec::new(),
                placed: false,
                lead: 0,
                origin: p,
                moved: false,
                toggle_off: false,
                ctrl_at_press: modifiers.command,
                whole: false,
                copy_of: None,
                area: None,
            };
            st.area = None;
            match hit(notes, p) {
                Some((i, grab)) => {
                    drag.toggle_off = modifiers.command && st.selected.contains(&i);
                    if !st.selected.contains(&i) {
                        if !modifiers.command {
                            st.selected.clear();
                        }
                        st.selected.insert(i);
                    }
                    drag.grab = grab;
                    drag.lead = i;
                    drag.orig = st.selected.iter().map(|&j| (j, notes[j])).collect();
                    st.drag = Some(drag);
                }
                None => {
                    let placed = st.pen.place(beat_at(p.x), pitch_at(p.y), clip_start, grid_snap);
                    if let Some(n) = placed {
                        notes.push(n);
                        let i = notes.len() - 1;
                        if !modifiers.command {
                            st.selected.clear();
                        }
                        st.selected.insert(i);
                        drag.placed = true;
                        drag.lead = i;
                        drag.orig = vec![(i, n)];
                        st.drag = Some(drag);
                    }
                }
            }
        }
    }
    // Select tool: a press on a note selects it and holds the selection (Ctrl: copies of it);
    // inside the selection area it holds all of that. Never puts a note down.
    let in_area = |st: &EditorState, p: Pos2| {
        st.area.is_some_and(|a| a.contains(beat_at(p.x), pitch_at(p.y)))
    };
    if tool == Tool::Arrow && primary_pressed && st.drag.is_none() && gresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            let additive = modifiers.command || modifiers.shift;
            let mut drag = NoteDrag {
                grab: Grab::Body,
                grab_beat: beat_at(p.x),
                grab_pitch: pitch_at(p.y),
                orig: Vec::new(),
                placed: false,
                lead: 0,
                origin: p,
                moved: false,
                toggle_off: false,
                ctrl_at_press: modifiers.command,
                whole: false,
                copy_of: None,
                area: None,
            };
            match hit(notes, p) {
                Some((i, grab)) => {
                    let was_selected = st.selected.contains(&i);
                    if !was_selected {
                        if !additive {
                            st.selected.clear();
                        }
                        st.selected.insert(i);
                        st.area = None;
                    }
                    drag.grab = grab;
                    drag.lead = i;
                    drag.toggle_off = modifiers.command && was_selected;
                    drag.copy_of = (modifiers.command && was_selected && grab == Grab::Body)
                        .then(Vec::new);
                    drag.orig = st.selected.iter().map(|&j| (j, notes[j])).collect();
                    drag.area = st.area;
                    st.drag = Some(drag);
                }
                None if !st.selected.is_empty() && in_area(st, p) => {
                    drag.lead = st.selected.items()[0];
                    drag.orig = st.selected.iter().map(|&j| (j, notes[j])).collect();
                    drag.whole = true;
                    drag.copy_of = modifiers.command.then(Vec::new);
                    drag.area = st.area;
                    st.drag = Some(drag);
                }
                None => {}
            }
        }
    }
    // Keys and wheel notches while holding: length and velocity
    let adjustments = std::mem::take(&mut st.drag_keys);
    if let Some(d) = &mut st.drag {
        for (steps, velocity) in adjustments {
            for (_, o) in &mut d.orig {
                pen::adjust(o, steps, velocity, grid_len);
            }
            if d.placed {
                st.pen.pick(&d.orig[0].1);
            }
        }
    }
    if let (Some(d), Some(p), true) = (&mut st.drag, ptr_pos, primary_down) {
        d.moved |= p.distance(d.origin) > 3.0;
        // Ctrl + drag: the copies go, the originals stay
        if d.moved && d.copy_of.as_ref().is_some_and(|c| c.is_empty()) {
            let sources: Vec<usize> = d.orig.iter().map(|(j, _)| *j).collect();
            let copies = duplicate(notes, &sources);
            d.lead = sources
                .iter()
                .position(|j| *j == d.lead)
                .map_or(copies[0], |k| copies[k]);
            for ((j, _), c) in d.orig.iter_mut().zip(&copies) {
                *j = *c;
            }
            st.selected.set_all(copies);
            d.copy_of = Some(sources);
        }
        let db = beat_at(p.x) - d.grab_beat;
        let dp = pitch_at(p.y) - d.grab_pitch;
        if let Some(a) = d.area.filter(|_| d.grab == Grab::Body) {
            st.area = Some(a.moved(grid_snap.map_or(db, |g| (db / g).round() * g), dp));
        }
        for (j, o) in &d.orig {
            let new = if d.placed {
                // A new note sits on the row and grid cell under the pointer
                st.pen
                    .place(beat_at(p.x), pitch_at(p.y), clip_start, grid_snap)
                    .map(|n| MidiNote {
                        length: o.length,
                        velocity: o.velocity,
                        ..n
                    })
            } else {
                Some(pen::dragged(o, d.grab, db, dp, clip_start, grid_snap))
            };
            if let (Some(new), Some(n)) = (new, notes.get_mut(*j)) {
                *n = new;
            }
        }
    }
    if !primary_down {
        if let Some(d) = st.drag.take() {
            if !d.moved && !d.placed && !d.whole {
                if d.toggle_off {
                    st.selected.remove(&d.lead);
                } else if !modifiers.command && !(modifiers.shift && tool == Tool::Arrow) {
                    st.selected.clear();
                    st.selected.insert(d.lead);
                }
            }
            // The length last given by hand is the next note's
            if !d.placed && d.grab != Grab::Body && d.orig.len() == 1 {
                if let Some(n) = notes.get(d.lead) {
                    st.pen.length = n.length;
                }
            }
            st.wheel = Vec2::ZERO;
        }
    }
    if pen && gresp.double_clicked() {
        if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| hit(notes, p)) {
            notes.remove(i);
            st.selected.clear();
        }
    }
    // Pen, right button: the dropper on a note, the row's sound on an empty place
    if pen && secondary_pressed && !right_double && st.drag.is_none() && gresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            match hit(notes, p) {
                Some((i, _)) => st.pen.pick(&notes[i]),
                None => st.right_preview = true,
            }
        }
    }
    if !secondary_down || st.drag.is_some() {
        st.right_preview = false;
    }
    let lead = st.drag.as_ref().and_then(|d| notes.get(d.lead));
    let right = ptr_pos
        .filter(|_| st.right_preview)
        .map(|p| pitch_at(p.y).clamp(0, 127) as u8);
    let sounding = lead.map(|n| n.pitch).or(right).map(|p| (track_id, p));
    st.hold(engine, sounding);
    if tool == Tool::Arrow && gresp.secondary_clicked() {
        if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| hit(notes, p)) {
            if !st.selected.contains(&i) {
                st.selected.clear();
                st.selected.insert(i);
            }
        }
    }
    // ---------- The other tools ----------
    let on_grid = |beat: f64| {
        if st.snap {
            (beat / grid_len).round() * grid_len
        } else {
            beat
        }
    };
    // Where the split tool would cut
    let mut split_mark = None;
    match tool {
        Tool::Arrow => {
            if gresp.drag_started() && st.drag.is_none() {
                if !modifiers.shift {
                    st.selected.clear();
                }
                st.rubber = ui.input(|i| i.pointer.press_origin());
            }
            if gresp.drag_stopped() {
                if let (Some(o), Some(p)) = (st.rubber.take(), ptr_pos) {
                    // A rectangle of time and keys
                    let band = Rect::from_two_pos(o, p);
                    let area = Area {
                        start: on_grid(beat_at(band.left())).max(0.0),
                        end: on_grid(beat_at(band.right())),
                        low: pitch_at(band.bottom()).clamp(0, 127) as u8,
                        high: pitch_at(band.top()).clamp(0, 127) as u8,
                    };
                    st.selected.add_all(area.notes(notes, clip_start));
                    st.area = (area.end > area.start).then_some(area);
                }
            }
            let at = gresp.interact_pointer_pos();
            let inside = at.is_some_and(|p| {
                hit(notes, p).is_some_and(|(i, _)| st.selected.contains(&i)) || in_area(st, p)
            });
            if gresp.clicked() && !inside {
                if let Some(p) = at.filter(|p| hit(notes, *p).is_none()) {
                    // On an onion skin note: to its track (Domino)
                    let other = (hit(notes, p).is_none())
                        .then(|| ghosts.iter().rev().find(|g| note_rect(&g.0).contains(p)))
                        .flatten();
                    match other {
                        Some(g) => st.switch_to = Some(g.2),
                        None => {
                            st.selected.clear();
                            st.area = None;
                            actions.push(UiAction::Locate(on_grid(beat_at(p.x)).max(0.0)));
                        }
                    }
                }
            }
            // Double click: copy on the selection, paste anywhere else (Domino)
            if gresp.double_clicked() {
                if inside {
                    st.pending.push(EditCmd::Copy);
                } else if let Some(p) = at.filter(|_| !st.clipboard.is_empty()) {
                    let place = grid_snap.map_or(beat_at(p.x), |g| (beat_at(p.x) / g).floor() * g);
                    let new = st.clipboard.paste(notes, (place - clip_start).max(0.0));
                    st.selected.set_all(new);
                }
            }
        }
        Tool::Split => {
            split_mark = gresp.hover_pos().map(|p| on_grid(beat_at(p.x)));
            if gresp.clicked() {
                let at = gresp.interact_pointer_pos();
                if let Some((p, (i, _))) = at.and_then(|p| Some((p, hit(notes, p)?))) {
                    let which = if st.selected.contains(&i) {
                        st.selected.items().to_vec()
                    } else {
                        vec![i]
                    };
                    split_notes(notes, &which, on_grid(beat_at(p.x)) - clip_start);
                }
            }
        }
        Tool::Eraser => {
            // From an empty place a rectangle: what it holds goes (Domino)
            let origin = ui.input(|i| i.pointer.press_origin());
            if gresp.drag_started() && origin.is_some_and(|o| hit(notes, o).is_none()) {
                st.rubber = origin;
            }
            if gresp.drag_stopped() {
                if let (Some(o), Some(p)) = (st.rubber.take(), ptr_pos) {
                    let band = Rect::from_two_pos(o, p);
                    st.erasing = notes
                        .iter()
                        .enumerate()
                        .filter(|(_, n)| note_rect(n).intersects(band))
                        .map(|(i, _)| i)
                        .collect();
                }
            }
            if st.rubber.is_none() && (gresp.is_pointer_button_down_on() || gresp.clicked()) {
                if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| hit(notes, p)) {
                    if st.erasing.is_empty() && st.selected.contains(&i) {
                        st.erasing = st.selected.items().to_vec();
                    } else if !st.erasing.contains(&i) {
                        st.erasing.push(i);
                    }
                }
            }
        }
        Tool::Listen => {
            if gresp.hovered() && ui.input(|i| i.pointer.primary_pressed()) {
                if let Some(p) = gresp.hover_pos() {
                    actions.push(UiAction::Listen(track_id, beat_at(p.x).max(0.0)));
                }
            }
        }
        Tool::Pen | Tool::Bend => {}
    }
    if !st.erasing.is_empty() && !ui.input(|i| i.pointer.primary_down()) {
        let mut gone = std::mem::take(&mut st.erasing);
        gone.sort_unstable_by(|a, b| b.cmp(a));
        for i in gone {
            notes.remove(i);
        }
        st.selected.clear();
    }

    let mut delete_selected = false;
    let mut take_ghosts = false;
    // Quantize strength (1.0 = fully onto the grid)
    let mut quantize: Option<f64> = None;
    // The menu belongs to the select tool (Domino); one left open by it is closed
    let with_menu = tool == Tool::Arrow && !st.no_menu;
    if with_menu || gresp.context_menu_opened() {
        gresp.context_menu(|ui| {
            if !with_menu {
                ui.close_menu();
                return;
            }
            let take = (!ghosts.is_empty()).then_some(&mut take_ghosts);
            edit_menu(ui, st, notes.len(), &mut delete_selected, &mut quantize, take);
        });
    }

    if take_ghosts {
        let area = st.area.or_else(|| {
            let sel = st.selected.iter().filter_map(|&i| notes.get(i));
            sel.map(|n| Area { start: n.start, end: n.start + n.length, low: n.pitch, high: n.pitch })
                .reduce(|a, b| Area {
                    start: a.start.min(b.start),
                    end: a.end.max(b.end),
                    low: a.low.min(b.low),
                    high: a.high.max(b.high),
                })
        });
        if let Some(area) = area {
            let others: Vec<MidiNote> = ghosts.iter().map(|g| g.0).collect();
            let first = notes.len();
            notes.extend(take_over(&others, &area));
            st.selected.set_all((first..notes.len()).collect());
            st.area = Some(area);
        }
    }

    // Edit commands (keys / menus, routed here by the app)
    let ctl_lanes: Vec<Lane> = st
        .lanes
        .iter()
        .filter_map(|v| match v {
            LaneView::Control(l) => Some(*l),
            LaneView::Velocity => None,
        })
        .collect();
    for cmd in std::mem::take(&mut st.pending) {
        // A controller lane was clicked last: the keys work on its points
        if st.ctl.focused
            && !ctl_lanes.is_empty()
            && control_lane::edit(&mut st.ctl, &mut work.controls, cmd, &ctl_lanes, playhead, grid_len)
        {
            continue;
        }
        // The selection area stays only while the same notes are held
        if !matches!(cmd, EditCmd::Copy | EditCmd::CancelDrag) {
            st.area = None;
        }
        let mut sel: Vec<usize> = st.selected.iter().copied().collect();
        sel.sort_unstable();
        match cmd {
            EditCmd::Copy | EditCmd::Cut => {
                if let Some(base) = st.clipboard.copy(notes, &sel) {
                    st.clipboard_at = clip_start + base;
                    if cmd == EditCmd::Cut {
                        delete_notes(notes, &mut st.selected);
                    }
                }
            }
            EditCmd::Paste | EditCmd::PasteOriginal => {
                if !st.clipboard.is_empty() {
                    // At the song cursor (like Studio One), or where they were
                    let at = if cmd == EditCmd::Paste {
                        ((playhead - clip_start) / grid_len).round() * grid_len
                    } else {
                        st.clipboard_at - clip_start
                    };
                    let new = st.clipboard.paste(notes, at.max(0.0));
                    st.selected.set_all(new);
                }
            }
            EditCmd::Duplicate | EditCmd::DuplicateShared | EditCmd::DuplicateInsert => {
                if !sel.is_empty() {
                    let first = sel.iter().map(|&j| notes[j].start).fold(f64::MAX, f64::min);
                    let last = sel
                        .iter()
                        .map(|&j| notes[j].start + notes[j].length)
                        .fold(f64::MIN, f64::max);
                    // Shift by the selection span rounded up to the grid
                    let span = ((last - first) / grid_len).ceil().max(1.0) * grid_len;
                    if cmd == EditCmd::DuplicateInsert {
                        for (j, n) in notes.iter_mut().enumerate() {
                            if !sel.contains(&j) && n.start >= first + span - 1e-9 {
                                n.start += span;
                            }
                        }
                    }
                    st.selected.clear();
                    for j in sel {
                        let n = notes[j];
                        notes.push(MidiNote {
                            start: n.start + span,
                            ..n
                        });
                        st.selected.insert(notes.len() - 1);
                    }
                }
            }
            EditCmd::Delete => delete_notes(notes, &mut st.selected),
            EditCmd::SelectAll => st.selected.set_all((0..notes.len()).collect()),
            EditCmd::DeselectAll => st.selected.clear(),
            EditCmd::InvertSelection => {
                let rest = (0..notes.len()).filter(|i| !sel.contains(i)).collect();
                st.selected.set_all(rest);
            }
            EditCmd::Navigate(dir, mode) => {
                let mut order: Vec<(f64, usize)> =
                    notes.iter().enumerate().map(|(i, n)| (n.start, i)).collect();
                order.sort_by(|a, b| {
                    a.0.total_cmp(&b.0)
                        .then(notes[a.1].pitch.cmp(&notes[b.1].pitch))
                });
                let focus = st.selected.focus();
                let page = (grid.width() / ppb) as f64;
                if let Some(to) = step_target(&order, focus, dir, page, playhead - clip_start) {
                    let ids: Vec<usize> = order.iter().map(|e| e.1).collect();
                    let mode = match (focus, mode) {
                        (None, NavMode::Extend | NavMode::Add) => NavMode::Move,
                        _ => mode,
                    };
                    st.selected.go(&ids, to, mode);
                    st.reveal(clip_start + notes[to].start, notes[to].pitch, grid);
                }
            }
            EditCmd::CancelDrag => {
                if let Some(drag) = st.drag.take().filter(|d| d.placed) {
                    // A note the pen was about to put down goes away
                    if drag.lead < notes.len() {
                        notes.remove(drag.lead);
                    }
                    st.selected.clear();
                } else if let Some(drag) = st.drag.take() {
                    match drag.copy_of.filter(|c| !c.is_empty()) {
                        // Dragged copies go away, the originals are selected again
                        Some(sources) => {
                            let mut copies: Vec<usize> = drag.orig.iter().map(|(j, _)| *j).collect();
                            copies.sort_unstable_by(|a, b| b.cmp(a));
                            for j in copies {
                                if j < notes.len() {
                                    notes.remove(j);
                                }
                            }
                            st.selected.set_all(sources);
                        }
                        None => {
                            for (j, original) in drag.orig {
                                if let Some(n) = notes.get_mut(j) {
                                    *n = original;
                                }
                            }
                        }
                    }
                    st.area = drag.area;
                }
                st.rubber = None;
                st.ruler_from = None;
            }
            EditCmd::Nudge { forward, bar } => {
                let step = if bar { BEATS_PER_BAR } else { grid_len };
                let step = if forward { step } else { -step };
                for &j in &sel {
                    notes[j].start = (notes[j].start + step).max(0.0);
                }
            }
            EditCmd::MoveToCursor => {
                if let Some(first) = sel.iter().map(|&j| notes[j].start).reduce(f64::min) {
                    let shift = playhead - clip_start - first;
                    for &j in &sel {
                        notes[j].start = (notes[j].start + shift).max(0.0);
                    }
                }
            }
            EditCmd::NudgeVertical { up } => transpose(notes, &sel, if up { 1 } else { -1 }),
            EditCmd::Transpose(step) => transpose(notes, &sel, step as i32),
            EditCmd::QuantizeHalf => quantize = Some(0.5),
            EditCmd::RestoreTiming => {
                let all = sel.is_empty();
                for (j, n) in notes.iter_mut().enumerate() {
                    if all || sel.contains(&j) {
                        n.restore_timing();
                    }
                }
            }
            // Finer than a semitone: the velocity
            EditCmd::NudgeFine { up } => {
                for &j in &sel {
                    let v = i32::from(notes[j].velocity) + if up { 1 } else { -1 };
                    notes[j].velocity = v.clamp(1, 127) as u8;
                }
            }
            EditCmd::Merge => {
                if sel.len() > 1 {
                    let merged = merge_notes(notes, &sel);
                    st.selected.set_all(merged);
                }
            }
            // Event commands (the app runs them)
            EditCmd::Split | EditCmd::SplitLoop | EditCmd::SeparateShared => {}
        }
    }
    if delete_selected {
        delete_notes(notes, &mut st.selected);
    }
    if let Some(strength) = quantize {
        let targets: Vec<usize> = if st.selected.is_empty() {
            (0..notes.len()).collect()
        } else {
            st.selected.iter().copied().collect()
        };
        for j in targets {
            notes[j].quantize(clip_start, grid_len, strength);
        }
    }

    // Step input: keys played put notes down at its position
    if let Some(step) = &mut st.step {
        let events = std::mem::take(&mut st.step_events);
        let moved = !events.is_empty();
        for ev in events {
            if let Some(i) = step.feed(notes, ev, st.pen.length) {
                st.selected.only(i);
            }
        }
        if moved {
            let view = (grid.width() / ppb) as f64;
            if step.at < st.scroll_beats || step.at > st.scroll_beats + view * 0.9 {
                st.scroll_beats = (step.at - view * 0.25).max(0.0);
            }
        }
    }

    // Batch edits: those with values ask for them first
    for op in std::mem::take(&mut st.ops) {
        if st.selected.is_empty() && !NoteOp::FILTERS.contains(&op) {
            continue;
        }
        if op.fields().is_empty() {
            run_op(notes, &mut st.selected, op, &[], grid_len, 0);
        } else {
            let values = op.fields().iter().map(|(_, v)| v.to_string()).collect();
            st.op_window = Some(OpWindow { op, values, fresh: true });
        }
    }
    if let Some(win) = &mut st.op_window {
        let (mut open, mut apply) = (true, false);
        egui::Window::new(win.op.name())
            .id(Id::new("pr_op_window"))
            .pivot(Align2::CENTER_CENTER)
            .default_pos(grid.center())
            .collapsible(false)
            .resizable(false)
            .open(&mut open)
            .show(ui.ctx(), |ui| {
                egui::Grid::new("pr_op_values").num_columns(2).show(ui, |ui| {
                    for (k, (label, _)) in win.op.fields().iter().enumerate() {
                        ui.label(*label);
                        let edit = ui.add(egui::TextEdit::singleline(&mut win.values[k]).desired_width(72.0));
                        if k == 0 && std::mem::take(&mut win.fresh) {
                            edit.request_focus();
                        }
                        apply |= edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                        ui.end_row();
                    }
                });
                apply |= ui.button("OK").clicked();
            });
        if apply {
            let seed = (ui.input(|i| i.time) * 1000.0) as u64;
            run_op(notes, &mut st.selected, win.op, &win.values, grid_len, seed);
        }
        if apply || !open {
            st.op_window = None;
        }
    }

    // ---------- Velocity lane ----------
    // Bars the pointer passes take its height; Shift draws a line, Ctrl a curve
    let vresp = ui.interact(vel, Id::new("pr_vel"), Sense::click_and_drag());
    if vresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            let v = (((vel.bottom() - 2.0 - p.y) / (vel.height() - 6.0)).clamp(0.0, 1.0) * 127.0)
                .round()
                .max(1.0) as f64;
            let here = (beat_at(p.x) - clip_start, v);
            let stroke = st.vel_drag.get_or_insert_with(|| VelStroke {
                from: here,
                last: here,
                orig: notes.iter().map(|n| n.velocity).collect(),
                only: (!st.selected.is_empty()).then(|| st.selected.iter().copied().collect()),
                line: None,
                seed: (ui.input(|i| i.time) * 1000.0) as u64,
            });
            let mods = ui.input(|i| i.modifiers);
            let line = if mods.shift {
                Some(Shape::Line)
            } else if mods.ctrl {
                Some(Shape::Slow)
            } else {
                (st.shape != Shape::Free).then_some(st.shape)
            };
            let (a, shape) = match line {
                Some(shape) => {
                    for (n, &v) in notes.iter_mut().zip(&stroke.orig) {
                        n.velocity = v;
                    }
                    (stroke.from, shape)
                }
                None => (stroke.last, Shape::Line),
            };
            // A few pixels either way, so a click hits the bar under it
            let reach = 5.0 / st.px_per_beat as f64;
            let (lo, hi) = (a.0.min(here.0) - reach, a.0.max(here.0) + reach);
            for (i, n) in notes.iter_mut().enumerate() {
                let open = stroke.only.as_ref().is_none_or(|o| o.contains(&i));
                if open && (lo..=hi).contains(&n.start) {
                    let v = shape.value(a, here, n.start, i as u64 + stroke.seed);
                    n.velocity = v.round().clamp(1.0, 127.0) as u8;
                }
            }
            stroke.last = here;
            stroke.line = line;
        }
    } else {
        st.vel_drag = None;
    }

    // ---------- Controller and bend lanes ----------
    let inp = LaneInput {
        tool,
        shape: st.shape,
        step: (grid_len / 4.0).max(1.0 / 32.0),
        color,
        view: control_lane::View { left: grid.left(), scroll, ppb },
        modifiers,
        seed: (ui.input(|i| i.time) * 1000.0) as u64,
        pal,
    };
    for (v, r) in &lane_rects {
        if let LaneView::Control(lane) = v {
            control_lane(ui, &mut st.ctl, &mut work.controls, *lane, *r, &inp);
        }
    }

    // ---------- Lane borders: drag to resize, double click for the default ----------
    // Registered after the note area and the lanes, so a press on a border is the border's
    let mut border_lines: Vec<(f32, bool)> = Vec::new();
    for &(border, zone, gap) in &borders {
        let resp = ui.interact(zone, Id::new(("pr_lane_border", border)), Sense::click_and_drag());
        if resp.double_clicked() {
            st.lane_heights = reset_lanes(border, &drawn, avail);
            st.lane_drag = None;
        } else if primary_pressed && resp.is_pointer_button_down_on() && st.lane_drag.is_none() {
            if let Some(p) = ptr_pos {
                st.lane_drag = Some(LaneDrag {
                    border,
                    press_y: p.y,
                    start: drawn.clone(),
                    moved: false,
                });
            }
        }
        let held = st.lane_drag.as_ref().is_some_and(|d| d.border == border);
        let hot = held || (resp.hovered() && !primary_down);
        if hot {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        border_lines.push((gap, hot));
    }

    // ---------- Ruler (locate) ----------
    let rresp = ui.interact(ruler, Id::new("pr_ruler"), Sense::click_and_drag());
    // Only the left button, pressed on the ruler itself
    if primary_pressed && rresp.hovered() {
        st.on_ruler = true;
    }
    st.on_ruler &= primary_down;
    let ruler_beat = |p: Pos2| ((beat_at(p.x) / grid_len).round() * grid_len).max(0.0);
    if st.on_ruler && tool == Tool::Arrow {
        // Select tool: a click moves the song cursor, a drag selects a time range
        if let Some(p) = ptr_pos {
            if primary_pressed {
                actions.push(UiAction::Locate(ruler_beat(p)));
            } else if st.ruler_from.is_none() {
                let origin = ui.input(|i| i.pointer.press_origin());
                if let Some(o) = origin.filter(|o| o.distance(p) > 3.0) {
                    st.ruler_from = Some(ruler_beat(o));
                }
            }
        }
    } else if st.on_ruler {
        if let Some(p) = ptr_pos {
            let b = ruler_beat(p);
            if (b - playhead).abs() > 1e-6 {
                actions.push(UiAction::Locate(b));
            }
        }
    }
    if let (Some(from), Some(p)) = (st.ruler_from, ptr_pos) {
        let to = ruler_beat(p);
        let area = Area {
            start: from.min(to),
            end: from.max(to),
            low: 0,
            high: 127,
        };
        st.area = (area.end > area.start).then_some(area);
        st.selected.set_all(area.notes(notes, clip_start));
        if !st.on_ruler {
            st.ruler_from = None;
        }
    }
    // The corner left of the ruler selects everything (Domino)
    let corner = Rect::from_min_max(
        Pos2::new(side, body_top),
        Pos2::new(keys.right(), ruler.bottom()),
    );
    if ui.interact(corner, Id::new("pr_corner"), Sense::click()).clicked() {
        st.area = None;
        st.selected.set_all((0..notes.len()).collect());
    }

    // ---------- Paint ----------
    let first_pitch = pitch_at(grid.bottom()).clamp(0, 127) as u8;
    let last_pitch = pitch_at(grid.top()).clamp(0, 127) as u8;

    // Rows
    let gp = ui.painter_at(grid);
    for pitch in first_pitch..=last_pitch {
        let y = y_of(pitch);
        let r = Rect::from_min_size(Pos2::new(grid.left(), y), Vec2::new(grid.width(), row_h));
        gp.rect_filled(
            r,
            CornerRadius::ZERO,
            octave_tint(if is_black(pitch) { pal.black_row } else { pal.white_row }, pitch),
        );
        if pitch % 12 == 0 {
            gp.line_segment(
                [r.left_bottom(), r.right_bottom()],
                Stroke::new(1.0_f32, pal.octave_line),
            );
        }
    }
    // Vertical grid
    let sub = if grid_len * ppb as f64 >= 6.0 {
        grid_len
    } else {
        1.0
    };
    let first = (scroll / sub).floor() as i64;
    let last = ((scroll + view_beats) / sub).ceil() as i64;
    for k in first..=last {
        let b = k as f64 * sub;
        let x = x_of(b);
        let col = if (b / BEATS_PER_BAR).fract().abs() < 1e-9 {
            pal.bar_line
        } else if b.fract().abs() < 1e-9 {
            pal.beat_line
        } else {
            pal.sub_line
        };
        gp.line_segment(
            [Pos2::new(x, grid.top()), Pos2::new(x, grid.bottom())],
            Stroke::new(1.0_f32, col),
        );
    }
    // Parts: a little lighter than the time outside them, with their edges
    let shade = Color32::from_rgba_unmultiplied(0, 0, 0, pal.outside_alpha);
    let mut from = grid.left();
    let mut spans: Vec<(f32, f32)> = parts.iter().map(|p| (x_of(p.start), x_of(p.end))).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    for &(x0, x1) in spans.iter().chain([(grid.right(), grid.right())].iter()) {
        if x0 > from {
            gp.rect_filled(
                Rect::from_min_max(Pos2::new(from, grid.top()), Pos2::new(x0.min(grid.right()), grid.bottom())),
                CornerRadius::ZERO,
                shade,
            );
        }
        from = from.max(x1);
    }
    for &(x0, x1) in &spans {
        for x in [x0, x1] {
            if x > grid.left() && x < grid.right() {
                gp.vline(x, grid.y_range(), Stroke::new(1.0_f32, color.gamma_multiply(0.6)));
            }
        }
    }
    for (n, c, _) in &ghosts {
        let r = note_rect(n);
        if r.intersects(grid) {
            gp.rect_filled(r, crate::theme::rad(1), c.gamma_multiply(0.4));
            // A full-strength outline keeps them apart from the octave-tinted rows
            gp.rect_stroke(r, crate::theme::rad(1), Stroke::new(1.0_f32, *c), egui::StrokeKind::Inside);
        }
    }
    // Notes
    let note_colors = st.note_colors;
    // The base color of a note; the track's color is darker the softer the note, the velocity
    // colors carry the velocity in their hue and are all about as light
    let note_base = |velocity: u8| match note_colors {
        NoteColors::Velocity => velocity_color(velocity),
        NoteColors::Track => color,
    };
    for (i, n) in notes.iter().enumerate() {
        let r = note_rect(n);
        if !r.intersects(grid) {
            continue;
        }
        // Left outside its part (it does not play)
        let inside = !n.home.is_some_and(|(id, was)| {
            (n.start - was).abs() < 1e-9
                && !parts.iter().any(|p| p.id == id && p.contains(n.start))
        });
        let vel_t = n.velocity as f32 / 127.0;
        let base = note_base(n.velocity);
        let mut fill = match note_colors {
            NoteColors::Velocity => base,
            NoteColors::Track => mix_color(mix_color(base, pal.black_row, 0.55), base, vel_t),
        };
        if !inside {
            fill = mix_color(fill, pal.black_row, 0.6);
        }
        let selected = st.selected.contains(&i);
        if selected {
            fill = mix_color(fill, Color32::WHITE, 0.35);
        }
        gp.rect_filled(r, crate::theme::rad(1), fill);
        gp.rect_stroke(
            r,
            crate::theme::rad(1),
            if selected {
                Stroke::new(1.0_f32, Color32::WHITE)
            } else {
                Stroke::new(1.0_f32, mix_color(fill, Color32::BLACK, 0.45))
            },
            StrokeKind::Inside,
        );
        if st.erasing.contains(&i) {
            gp.rect_filled(
                r,
                crate::theme::rad(1),
                Color32::from_rgba_unmultiplied(20, 20, 24, 190),
            );
        }
        // Keyboard focus moved off the selection (Ctrl + arrows)
        if !selected && st.selected.focus() == Some(i) {
            dashed_outline(&gp, r.expand(1.0));
        }
    }
    if let Some(n) = ghost {
        gp.rect_stroke(
            note_rect(&n),
            crate::theme::rad(1),
            Stroke::new(1.0_f32, note_base(n.velocity).gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
    }
    if let Some(beat) = split_mark {
        gp.vline(x_of(beat), grid.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
    }
    // The selection area (select tool), and a rectangle being dragged
    let area = st
        .area
        .filter(|_| tool == Tool::Arrow)
        .map(|a| {
            Rect::from_min_max(
                Pos2::new(x_of(a.start), y_of(a.high)),
                Pos2::new(x_of(a.end), y_of(a.low) + row_h),
            )
        });
    let rubber = st.rubber.zip(ptr_pos).map(|(o, p)| Rect::from_two_pos(o, p));
    for band in area.into_iter().chain(rubber) {
        let col = if tool == Tool::Eraser {
            Color32::from_rgb(230, 90, 80)
        } else {
            S1Colors::ACCENT()
        };
        gp.rect_filled(band, CornerRadius::ZERO, col.gamma_multiply(0.12));
        gp.rect_stroke(band, CornerRadius::ZERO, Stroke::new(1.0_f32, col), StrokeKind::Inside);
    }

    // Keyboard
    let kp = ui.painter_at(keys);
    kp.rect_filled(keys, CornerRadius::ZERO, Color32::from_rgb(214, 222, 232));
    for pitch in first_pitch..=last_pitch {
        let y = y_of(pitch);
        let r = Rect::from_min_size(Pos2::new(keys.left(), y), Vec2::new(keys.width(), row_h));
        let down = st.key_preview.map(|(_, p)| p) == Some(pitch);
        if is_black(pitch) {
            kp.rect_filled(
                Rect::from_min_size(r.min, Vec2::new(keys.width() * 0.62, row_h)),
                CornerRadius::ZERO,
                if down {
                    S1Colors::ACCENT()
                } else {
                    pal.key_black
                },
            );
        } else {
            if down {
                kp.rect_filled(r, CornerRadius::ZERO, S1Colors::ACCENT());
            }
            if matches!(pitch % 12, 0 | 5) {
                kp.line_segment(
                    [r.left_bottom(), r.right_bottom()],
                    Stroke::new(1.0_f32, Color32::from_rgb(150, 162, 178)),
                );
            }
        }
        if pitch % 12 == 0 {
            kp.text(
                Pos2::new(keys.right() - 3.0, y + row_h / 2.0),
                Align2::RIGHT_CENTER,
                note_name(pitch),
                FontId::proportional(8.5),
                Color32::from_rgb(36, 44, 56),
            );
        }
    }

    // Velocity lane
    let vp = ui.painter_at(vel);
    vp.rect_filled(vel, CornerRadius::ZERO, pal.lane_bg);
    for (i, n) in notes.iter().enumerate().filter(|_| vel_shown) {
        let x = x_of(clip_start + n.start);
        if x < vel.left() - 4.0 || x > vel.right() + 4.0 {
            continue;
        }
        let h = (vel.height() - 6.0) * n.velocity as f32 / 127.0;
        let top = vel.bottom() - 2.0 - h;
        let base = note_base(n.velocity);
        let col = if st.selected.contains(&i) {
            mix_color(base, Color32::WHITE, 0.35)
        } else {
            base
        };
        vp.line_segment(
            [
                Pos2::new(x + 1.0, vel.bottom() - 2.0),
                Pos2::new(x + 1.0, top),
            ],
            Stroke::new(2.0_f32, col),
        );
        vp.circle_filled(Pos2::new(x + 1.0, top), 2.5, col);
    }
    if let Some(VelStroke { from, last, line: Some(shape), .. }) = &st.vel_drag {
        let y_of = |v: f64| vel.bottom() - 2.0 - (vel.height() - 6.0) * v.clamp(1.0, 127.0) as f32 / 127.0;
        let points: Vec<Pos2> = (0..=24)
            .map(|k| {
                let b = from.0 + (last.0 - from.0) * k as f64 / 24.0;
                Pos2::new(x_of(clip_start + b), y_of(shape.value(*from, *last, b, k)))
            })
            .collect();
        vp.add(egui::Shape::line(points, Stroke::new(1.0_f32, Color32::WHITE)));
    }
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(side, lanes_top),
            Pos2::new(keys.right(), full.bottom()),
        ),
        CornerRadius::ZERO,
        pal.chrome,
    );
    // What each lane shows, picked at its left
    for (k, (view, r)) in lane_rects.iter().enumerate() {
        let head = Rect::from_min_max(Pos2::new(side, r.top()), Pos2::new(keys.right(), r.bottom()))
            .shrink(3.0);
        // A lane too short for its button has nothing to pick
        if !head.is_positive() {
            continue;
        }
        let mut hu = ui.new_child(
            UiBuilder::new()
                .max_rect(head)
                .layout(Layout::top_down(Align::Center)),
        );
        egui::menu::menu_custom_button(
            &mut hu,
            egui::Button::new(RichText::new(view.short()).size(10.0)).min_size(Vec2::new(38.0, 16.0)),
            |ui| lane_menu(ui, &mut st.lanes, &mut st.lane_heights, k),
        );
    }
    // The borders: a pixel line in the gap, two pixels in the accent color while hovered or dragged
    for &(gap, hot) in &border_lines {
        let (top, bottom, color) = if hot {
            (gap - 1.0, gap + 1.0, S1Colors::ACCENT())
        } else {
            (gap, gap + LANE_GAP, pal.divider)
        };
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(side, top), Pos2::new(full.right(), bottom)),
            CornerRadius::ZERO,
            color,
        );
    }

    // Ruler
    let rp = ui.painter_at(ruler);
    rp.rect_filled(ruler, CornerRadius::ZERO, pal.chrome);
    for p in &parts {
        let bar = Rect::from_min_max(
            Pos2::new(x_of(p.start), ruler.bottom() - 3.0),
            Pos2::new(x_of(p.end) - 1.0, ruler.bottom()),
        );
        let current = st.clip == Some(p.id);
        rp.rect_filled(bar, CornerRadius::ZERO, if current { color } else { color.gamma_multiply(0.55) });
    }
    paint_ruler_numbers(&rp, ruler, 0.0, scroll, ppb, view_beats);
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(side, body_top),
            Pos2::new(keys.right(), ruler.bottom()),
        ),
        CornerRadius::ZERO,
        pal.chrome,
    );

    // Where step input puts the next note
    if let Some(step) = &st.step {
        let x = x_of(step.at);
        if x >= grid.left() && x <= grid.right() {
            painter.line_segment(
                [Pos2::new(x, ruler.top()), Pos2::new(x, grid.bottom())],
                Stroke::new(2.0_f32, S1Colors::ACCENT().gamma_multiply(0.8)),
            );
        }
    }

    // Playhead
    let px = x_of(playhead);
    if px >= grid.left() && px <= grid.right() {
        let head_col = Color32::from_rgb(236, 238, 242);
        painter.line_segment(
            [Pos2::new(px, ruler.top()), Pos2::new(px, full.bottom())],
            Stroke::new(1.0_f32, head_col),
        );
    }

    st.span = st
        .selected
        .iter()
        .filter_map(|&i| work.notes.get(i))
        .map(|n| (n.start, n.start + n.length, n.pitch, n.pitch))
        .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2), a.3.max(b.3)));
    // While a button is down the edits stay here; then they go into the parts
    if ui.input(|i| i.pointer.any_down()) {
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

/// The track list: color and name, click to show that track; mute and solo.
fn track_list(ui: &mut Ui, session: &mut Session, st: &mut EditorState, rect: Rect, order: &[TrackId]) {
    let p = ui.painter_at(rect);
    let modifiers = ui.input(|i| i.modifiers);
    let mut onion = session.onion.clone();
    let pal = roll_palette();
    p.rect_filled(rect, CornerRadius::ZERO, pal.chrome);
    let rows = order.len() as f32 * LIST_ROW_H;
    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| rect.contains(h)) {
        st.list_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    st.list_scroll = st.list_scroll.clamp(0.0, (rows - rect.height()).max(0.0));
    for (k, &id) in order.iter().enumerate() {
        let top = rect.top() + k as f32 * LIST_ROW_H - st.list_scroll;
        let row = Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(rect.width(), LIST_ROW_H));
        if !row.intersects(rect) {
            continue;
        }
        let layered = onion.contains(&id);
        let Some(t) = session.tracks.iter_mut().find(|t| t.id == id) else {
            continue;
        };
        let current = st.track == Some(id);
        let resp = ui.interact(row.intersect(rect), Id::new(("pr_list", id)), Sense::click());
        if current {
            p.rect_filled(row, CornerRadius::ZERO, pal.row_selected);
        } else if resp.hovered() {
            p.rect_filled(row, CornerRadius::ZERO, pal.row_hover);
        }
        let c = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
        p.rect_filled(
            Rect::from_min_size(row.min + Vec2::new(3.0, 4.0), Vec2::new(3.0, LIST_ROW_H - 8.0)),
            CornerRadius::ZERO,
            c,
        );
        // Shown faintly behind the track being edited
        if layered && !current {
            p.rect_filled(row, CornerRadius::ZERO, c.gamma_multiply(0.12));
        }
        // M and S at the right end
        let button = |n: f32| {
            Rect::from_min_size(
                Pos2::new(row.right() - 18.0 * n, row.top() + 4.0),
                Vec2::new(15.0, LIST_ROW_H - 8.0),
            )
        };
        let (o, m, s) = (button(3.0), button(2.0), button(1.0));
        let name_room = Rect::from_min_max(row.min + Vec2::new(10.0, 0.0), Pos2::new(m.left() - 2.0, row.bottom()));
        ui.painter_at(name_room.intersect(rect)).text(
            Pos2::new(name_room.left(), row.center().y),
            Align2::LEFT_CENTER,
            &t.name,
            FontId::proportional(10.5),
            if current { pal.text } else { pal.text_dim },
        );
        // O: this track on / off the onion skin (the one being edited is always shown)
        {
            let b = ui.interact(o.intersect(rect), Id::new(("pr_list", id, "o")), Sense::click());
            let on = layered && !current;
            p.rect_filled(o, crate::theme::rad(2), if on { c } else { pal.button });
            p.text(
                o.center(),
                Align2::CENTER_CENTER,
                "O",
                FontId::proportional(9.0),
                if on {
                    Color32::BLACK
                } else if current {
                    pal.text_dim.gamma_multiply(0.35)
                } else {
                    pal.text_dim
                },
            );
            if b.clicked() && !current {
                if layered {
                    onion.retain(|x| *x != id);
                } else {
                    onion.push(id);
                }
            }
        }
        for (r, on, label, col, key) in [
            (m, t.mute, "M", S1Colors::MUTE_RED(), "m"),
            (s, t.solo, "S", S1Colors::SOLO_YELLOW(), "s"),
        ] {
            let b = ui.interact(r.intersect(rect), Id::new(("pr_list", id, key)), Sense::click());
            p.rect_filled(r, crate::theme::rad(2), if on { col } else { pal.button });
            p.text(
                r.center(),
                Align2::CENTER_CENTER,
                label,
                FontId::proportional(9.0),
                if on { Color32::BLACK } else { pal.text_dim },
            );
            if b.clicked() {
                if key == "m" {
                    t.mute = !t.mute;
                } else {
                    t.solo = !t.solo;
                }
            }
        }
        if resp.clicked() {
            if modifiers.command {
                // Ctrl: this track on / off the onion skin
                if !onion.contains(&id) {
                    onion.push(id);
                } else {
                    onion.retain(|o| *o != id);
                }
            } else if modifiers.shift {
                // Shift: only this one
                onion = vec![id];
            } else if !current {
                st.switch_to = Some(id);
            }
        }
    }
    session.onion = onion;
}

/// The event list: one row per note in time order. Click selects, double
/// click types a value, the last row adds a note by name at the song cursor.
/// Returns a note picked here, to bring into view.
fn event_list(
    ui: &mut Ui,
    st: &mut EditorState,
    notes: &mut Vec<MidiNote>,
    rect: Rect,
    playhead: f64,
    color: Color32,
) -> Option<usize> {
    let pal = roll_palette();
    let p = ui.painter_at(rect);
    p.rect_filled(rect, CornerRadius::ZERO, pal.events);
    let mut order: Vec<usize> = (0..notes.len()).collect();
    order.sort_by(|&a, &b| {
        notes[a].start.total_cmp(&notes[b].start).then(notes[a].pitch.cmp(&notes[b].pitch))
    });
    let add_row = Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - EVENT_ROW_H - 4.0), rect.max);
    let rows = Rect::from_min_max(rect.min + Vec2::new(0.0, RULER_H), Pos2::new(rect.right(), add_row.top()));
    // Columns: position, note, length (ticks), velocity
    let edges = [6.0, 72.0, 112.0, 156.0, rect.width() - 6.0];
    let cell_rect = |top: f32, k: usize| {
        Rect::from_min_max(
            Pos2::new(rect.left() + edges[k], top),
            Pos2::new(rect.left() + edges[k + 1] - 4.0, top + EVENT_ROW_H),
        )
    };
    let total = order.len() as f32 * EVENT_ROW_H;
    let ev = &mut st.events;
    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|h| rows.contains(h)) {
        ev.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
    }
    // Follow the selection made elsewhere
    let focus = st.selected.focus();
    if focus != ev.followed {
        ev.followed = focus;
        if let Some(k) = focus.and_then(|f| order.iter().position(|&i| i == f)) {
            let top = k as f32 * EVENT_ROW_H;
            if top < ev.scroll || top + EVENT_ROW_H > ev.scroll + rows.height() {
                ev.scroll = top - rows.height() / 2.0;
            }
        }
    }
    ev.scroll = ev.scroll.clamp(0.0, (total - rows.height()).max(0.0));
    let first = (ev.scroll / EVENT_ROW_H) as usize;
    let modifiers = ui.input(|i| i.modifiers);
    let mut picked = None;
    let rp = ui.painter_at(rows);
    for (k, &i) in order.iter().enumerate().skip(first) {
        let top = rows.top() + k as f32 * EVENT_ROW_H - ev.scroll;
        if top > rows.bottom() {
            break;
        }
        let row = Rect::from_min_size(Pos2::new(rect.left(), top), Vec2::new(rect.width(), EVENT_ROW_H));
        let selected = st.selected.contains(&i);
        if selected {
            rp.rect_filled(row, CornerRadius::ZERO, color.gamma_multiply(0.35));
        }
        if focus == Some(i) {
            rp.rect_stroke(row.shrink(0.5), CornerRadius::ZERO, Stroke::new(1.0_f32, color), StrokeKind::Inside);
        }
        let n = notes[i];
        let texts = [
            bbt_text(n.start),
            note_name(n.pitch),
            pen::to_ticks(n.length).to_string(),
            n.velocity.to_string(),
        ];
        let columns = [Column::Position, Column::Pitch, Column::Length, Column::Velocity];
        for (c, text) in texts.iter().enumerate() {
            let r = cell_rect(top, c);
            let typing = ev.cell.as_ref().is_some_and(|e| e.note == i && e.column == columns[c]);
            if !typing {
                rp.text(
                    Pos2::new(if c == 0 { r.left() } else { r.right() }, r.center().y),
                    if c == 0 { Align2::LEFT_CENTER } else { Align2::RIGHT_CENTER },
                    text,
                    FontId::monospace(10.5),
                    if selected { pal.text } else { pal.text_dim },
                );
            }
            let resp = ui.interact(r.intersect(rows), Id::new(("pr_event", i, c)), Sense::click());
            if resp.double_clicked() {
                ev.cell = Some(Cell { note: i, column: columns[c], text: text.clone(), fresh: true });
            } else if resp.clicked() {
                let ids: Vec<usize> = order.clone();
                let mode = if modifiers.shift {
                    NavMode::Extend
                } else if modifiers.command {
                    NavMode::Focus
                } else {
                    NavMode::Move
                };
                if mode == NavMode::Focus {
                    st.selected.toggle(i);
                } else {
                    st.selected.go(&ids, i, mode);
                }
                ev.followed = st.selected.focus();
                picked = Some(i);
            }
        }
    }

    // Typing in a cell: Enter puts the value in, leaving the cell drops it
    if let Some(cell) = &mut ev.cell {
        let k = order.iter().position(|&i| i == cell.note);
        let c = cell.column as usize;
        let mut done = k.is_none();
        if let Some(k) = k {
            let top = rows.top() + k as f32 * EVENT_ROW_H - ev.scroll;
            let r = cell_rect(top, c).expand2(Vec2::new(3.0, 0.0));
            let edit = ui.put(
                r,
                egui::TextEdit::singleline(&mut cell.text)
                    .font(FontId::monospace(10.5))
                    .margin(Vec2::new(2.0, 1.0)),
            );
            if std::mem::take(&mut cell.fresh) {
                edit.request_focus();
            } else if edit.lost_focus() {
                done = true;
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    let n = &mut notes[cell.note];
                    let t = &cell.text;
                    match cell.column {
                        Column::Position => {
                            if let Some(b) = parse_position(t, n.start) {
                                n.start = b;
                            }
                        }
                        Column::Pitch => {
                            if let Some(v) = parse_pitch(t, n.pitch) {
                                n.pitch = v;
                            }
                        }
                        Column::Length => {
                            if let Some(v) = eval(t, pen::to_ticks(n.length) as f64) {
                                n.length = pen::from_ticks(v.round() as i64).max(pen::MIN_LEN);
                            }
                        }
                        Column::Velocity => {
                            if let Some(v) = eval(t, f64::from(n.velocity)) {
                                n.velocity = v.round().clamp(1.0, 127.0) as u8;
                            }
                        }
                    }
                }
            }
        }
        if done {
            ev.cell = None;
        }
    }

    // The last row: a note name adds a note at the song cursor
    p.line_segment(
        [Pos2::new(rect.left(), add_row.top()), Pos2::new(rect.right(), add_row.top())],
        Stroke::new(1.0_f32, pal.divider),
    );
    let at = playhead.max(0.0);
    p.text(
        Pos2::new(rect.left() + edges[0], add_row.center().y),
        Align2::LEFT_CENTER,
        bbt_text(at),
        FontId::monospace(10.5),
        pal.text_muted,
    );
    let r = Rect::from_min_max(
        Pos2::new(rect.left() + edges[1] - 3.0, add_row.top() + 2.0),
        Pos2::new(rect.left() + edges[2] - 1.0, add_row.bottom() - 2.0),
    );
    let add = ui.put(
        r,
        egui::TextEdit::singleline(&mut ev.add)
            .hint_text("+")
            .font(FontId::monospace(10.5))
            .margin(Vec2::new(2.0, 1.0)),
    );
    if add.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
        if let Some(pitch) = parse_pitch(&ev.add, 60) {
            notes.push(MidiNote::new(pitch, at, st.pen.length, st.pen.velocity));
            st.selected.only(notes.len() - 1);
            ev.add.clear();
            // Ready for the next note of the chord
            add.request_focus();
        }
    }
    picked
}

/// The piano roll's own grays, lifted from the current skin so a skin never turns the
/// note area black. Every skin gets the same levels; only a little of its tint is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RollPalette {
    /// Behind everything
    pub base: Color32,
    /// White key rows
    pub white_row: Color32,
    /// Black key rows
    pub black_row: Color32,
    /// Bar, beat and finer lines of the grid
    pub bar_line: Color32,
    pub beat_line: Color32,
    pub sub_line: Color32,
    /// Under every C
    pub octave_line: Color32,
    /// Alpha of the black laid over the time outside the parts
    pub outside_alpha: u8,
    /// Velocity, controller and bend lanes
    pub lane_bg: Color32,
    /// The bend lane's center line
    pub lane_mid: Color32,
    /// Toolbar, ruler, lane headers and the track list
    pub chrome: Color32,
    /// The event list
    pub events: Color32,
    /// Lines between the chrome and the lanes
    pub divider: Color32,
    pub button: Color32,
    pub button_hover: Color32,
    pub row_hover: Color32,
    pub row_selected: Color32,
    /// Black piano keys
    pub key_black: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_muted: Color32,
}

fn luma(c: Color32) -> f32 {
    0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32
}

impl RollPalette {
    /// From a skin's panel color, text color and accent
    pub(crate) fn from_skin(panel: Color32, text: Color32, accent: Color32) -> Self {
        // A hint of the skin's tint rides on every gray (at most 14 levels off)
        let l = luma(panel);
        let tint = [panel.r(), panel.g(), panel.b()].map(|v| (v as f32 - l).clamp(-14.0, 14.0));
        // ...without changing the brightness
        let shift = 0.299 * tint[0] + 0.587 * tint[1] + 0.114 * tint[2];
        let tint = tint.map(|t| t - shift);
        let tone = |level: f32| {
            let ch = |k: usize| (level + tint[k]).round().clamp(0.0, 255.0) as u8;
            Color32::from_rgb(ch(0), ch(1), ch(2))
        };
        let chrome = tone(57.0);
        // Text stays light even if the skin's own text is dark
        let text = if luma(text) < 190.0 { Color32::from_rgb(224, 226, 230) } else { text };
        Self {
            base: tone(50.0),
            white_row: tone(68.0),
            black_row: tone(53.0),
            bar_line: tone(112.0),
            beat_line: tone(89.0),
            sub_line: tone(79.0),
            octave_line: tone(100.0),
            outside_alpha: 34,
            lane_bg: tone(49.0),
            lane_mid: tone(80.0),
            chrome,
            events: tone(59.0),
            divider: tone(84.0),
            button: tone(66.0),
            button_hover: tone(76.0),
            row_hover: tone(66.0),
            row_selected: mix_color(chrome, accent, 0.28),
            key_black: Color32::from_rgb(40, 44, 50),
            text,
            text_dim: mix_color(text, chrome, 0.3),
            text_muted: mix_color(text, chrome, 0.5),
        }
    }
}

/// The roll's colors for the skin that is on
pub(crate) fn roll_palette() -> RollPalette {
    RollPalette::from_skin(S1Colors::BG_PANEL(), S1Colors::TEXT_PRIMARY(), S1Colors::ACCENT())
}

#[cfg(test)]
mod palette_tests {
    use super::*;
    use crate::theme::Skin;

    /// Panel, text and accent of each skin (Custom: a few extremes)
    fn skins() -> Vec<(String, Color32, Color32, Color32)> {
        let c = |a: [u8; 3]| Color32::from_rgb(a[0], a[1], a[2]);
        let mut v = vec![(
            "Navy".to_string(),
            Color32::from_rgb(16, 22, 33),
            Color32::from_rgb(224, 234, 244),
            Color32::from_rgb(70, 206, 240),
        )];
        for s in Skin::ALL {
            if let Some(b) = s.base_colors() {
                v.push((s.label().to_string(), c(b.background), c(b.text), c(b.accent)));
            }
        }
        // Custom colors: black, white and saturated backgrounds, dark text
        for (name, bg, text) in [
            ("black", [0, 0, 0], [30, 30, 30]),
            ("white", [255, 255, 255], [20, 20, 20]),
            ("red", [200, 20, 20], [240, 240, 240]),
            ("blue", [10, 20, 220], [10, 10, 10]),
        ] {
            v.push((format!("custom {name}"), c(bg), c(text), c([200, 150, 40])));
        }
        v
    }

    #[test]
    fn night_levels() {
        let p = RollPalette::from_skin(Color32::from_rgb(33, 33, 36), Color32::from_rgb(212, 216, 218), Color32::from_rgb(198, 144, 164));
        let near = |c: Color32, lo: u8, hi: u8| (lo..=hi).contains(&c.r()) && (lo..=hi).contains(&c.g());
        assert!(near(p.white_row, 66, 72), "{:?}", p.white_row);
        assert!(near(p.black_row, 50, 56), "{:?}", p.black_row);
        assert!(near(p.lane_bg, 46, 52), "{:?}", p.lane_bg);
        assert!(near(p.chrome, 54, 60), "{:?}", p.chrome);
        assert!(near(p.events, 56, 62), "{:?}", p.events);
        assert!(near(p.bar_line, 108, 116), "{:?}", p.bar_line);
        assert!(near(p.beat_line, 86, 92), "{:?}", p.beat_line);
        assert!(near(p.sub_line, 76, 82), "{:?}", p.sub_line);
        assert!(near(p.octave_line, 96, 104), "{:?}", p.octave_line);
        assert!((32..=36).contains(&p.outside_alpha));
    }

    #[test]
    fn every_skin_is_light_gray_and_ordered() {
        for (name, panel, text, accent) in skins() {
            let p = RollPalette::from_skin(panel, text, accent);
            let (w, b, lane) = (luma(p.white_row), luma(p.black_row), luma(p.lane_bg));
            assert!(w > b + 10.0 && b > lane + 2.0, "{name}: rows {w} {b} {lane}");
            assert!(lane >= 40.0, "{name}: lane too dark {lane}");
            assert!(luma(p.chrome) >= 50.0 && luma(p.events) >= 50.0, "{name}: chrome too dark");
            // Grid lines stand out over both kinds of row, bar over beat over sub
            let (bar, beat, sub) = (luma(p.bar_line), luma(p.beat_line), luma(p.sub_line));
            assert!(bar > beat + 12.0 && beat > sub + 6.0, "{name}: lines {bar} {beat} {sub}");
            assert!(sub >= w + 6.0, "{name}: sub lines vanish on white rows");
            let oct = luma(p.octave_line);
            assert!(oct > w + 20.0 && oct < bar, "{name}: octave line {oct}");
            // Lanes read apart from the grid, the center line and divider show on them
            assert!(luma(p.lane_mid) >= lane + 20.0 && luma(p.divider) >= luma(p.chrome) + 15.0, "{name}");
            // Neutral enough to stay gray
            for c in [p.white_row, p.black_row, p.lane_bg, p.chrome] {
                let (mx, mn) = (c.r().max(c.g()).max(c.b()), c.r().min(c.g()).min(c.b()));
                assert!(mx - mn <= 30, "{name}: too colorful {c:?}");
            }
            // Text stays readable on the chrome, the lanes and the event list
            for bg in [p.chrome, p.lane_bg, p.events] {
                assert!(luma(p.text) - luma(bg) >= 110.0, "{name}: text");
                assert!(luma(p.text_dim) - luma(bg) >= 70.0, "{name}: dim text");
                assert!(luma(p.text_muted) - luma(bg) >= 40.0, "{name}: muted text");
            }
            assert!(luma(p.button) > luma(p.chrome) && luma(p.button_hover) > luma(p.button), "{name}");
            assert!(luma(p.key_black) < luma(p.white_row), "{name}");
        }
    }
}

#[cfg(test)]
mod lane_tests {
    use super::*;

    /// A panel 300 px high: its note area starts at the bottom minus this
    const AVAIL: f32 = 300.0;
    const BOTTOM: f32 = 500.0;

    /// The note area's height for `heights`, as the drawing lays it out
    fn grid_height(avail: f32, heights: &[f32]) -> f32 {
        let lanes_top = stack_lanes(BOTTOM, heights).first().map_or(BOTTOM, |e| e.0);
        (lanes_top - LANE_GAP) - (BOTTOM - avail)
    }

    /// The top edge of lane `k` as drawn: the line above it
    fn border_y(heights: &[f32], k: usize) -> f32 {
        stack_lanes(BOTTOM, heights)[k].0
    }

    #[test]
    fn lanes_stack_up_from_the_bottom() {
        assert_eq!(stack_lanes(BOTTOM, &[58.0, 58.0]), vec![(384.0, 442.0), (442.0, 500.0)]);
        assert!(stack_lanes(BOTTOM, &[]).is_empty());
    }

    #[test]
    fn stored_heights_are_drawn_as_they_are_when_the_panel_fits() {
        assert_eq!(fit_lanes(&[58.0], 200.0), vec![58.0]);
        assert_eq!(fit_lanes(&[58.0, 90.0], AVAIL), vec![58.0, 90.0]);
        assert_eq!(fit_lanes(&[], AVAIL), Vec::<f32>::new());
    }

    #[test]
    fn short_panel_shares_the_room_but_keeps_the_note_area() {
        let heights = [58.0, 58.0];
        let drawn = fit_lanes(&heights, 100.0);
        let sum: f32 = drawn.iter().sum();
        assert!((sum - lane_room(100.0)).abs() < 1e-3);
        assert!(drawn.iter().all(|h| *h >= 25.0));
        assert!(grid_height(100.0, &drawn) >= MIN_GRID_H - 1e-3);
        // The stored heights are not touched by drawing
        assert_eq!(heights, [58.0, 58.0]);
    }

    #[test]
    fn top_border_drag_on_one_lane_follows_the_pointer() {
        // Up 20 px: the lane grows 20 px and the border moves up with the pointer
        let up = drag_lanes(Border::Top, &[58.0], -20.0, AVAIL);
        assert_eq!(up, vec![78.0]);
        assert_eq!(border_y(&up, 0), border_y(&[58.0], 0) - 20.0);
        // Down 30 px: the lane shrinks, and stops at the minimum
        assert_eq!(drag_lanes(Border::Top, &[58.0], 30.0, AVAIL), vec![28.0]);
        assert_eq!(drag_lanes(Border::Top, &[58.0], 0.0, AVAIL), vec![58.0]);
    }

    #[test]
    fn top_border_drag_stops_where_the_note_area_keeps_its_minimum() {
        let grown = drag_lanes(Border::Top, &[58.0], -1000.0, AVAIL);
        assert_eq!(grown, vec![251.0]);
        assert_eq!(grid_height(AVAIL, &grown), MIN_GRID_H);
    }

    #[test]
    fn top_border_of_two_lanes_takes_only_from_the_note_area() {
        assert_eq!(drag_lanes(Border::Top, &[58.0, 58.0], -10.0, AVAIL), vec![68.0, 58.0]);
        // The second lane is kept: the first can only grow into what it leaves
        let grown = drag_lanes(Border::Top, &[58.0, 58.0], -1000.0, AVAIL);
        assert_eq!(grown, vec![193.0, 58.0]);
        assert_eq!(grid_height(AVAIL, &grown), MIN_GRID_H);
        assert_eq!(drag_lanes(Border::Top, &[58.0, 58.0], 1000.0, AVAIL), vec![MIN_LANE_H, 58.0]);
    }

    #[test]
    fn border_between_two_lanes_moves_one_to_one_and_keeps_the_total() {
        let start = [58.0, 58.0];
        let moved = drag_lanes(Border::Between, &start, 10.0, AVAIL);
        assert_eq!(moved, vec![68.0, 48.0]);
        // The border between the lanes moved 10 px; the top border did not move
        assert_eq!(border_y(&moved, 1), border_y(&start, 1) + 10.0);
        assert_eq!(border_y(&moved, 0), border_y(&start, 0));
    }

    #[test]
    fn border_between_two_lanes_clamps_both_lanes_to_the_minimum() {
        let start = [58.0, 58.0];
        assert_eq!(drag_lanes(Border::Between, &start, 1000.0, AVAIL), vec![88.0, MIN_LANE_H]);
        assert_eq!(drag_lanes(Border::Between, &start, -1000.0, AVAIL), vec![MIN_LANE_H, 88.0]);
        let total: f32 = drag_lanes(Border::Between, &start, 7.0, AVAIL).iter().sum();
        assert_eq!(total, 116.0);
    }

    #[test]
    fn double_click_goes_back_to_the_default_heights() {
        assert_eq!(reset_lanes(Border::Between, &[100.0, 30.0], AVAIL), vec![VEL_H, VEL_H]);
        assert_eq!(reset_lanes(Border::Top, &[200.0], AVAIL), vec![VEL_H]);
        // The first lane's reset stays within what the second lane leaves
        assert_eq!(reset_lanes(Border::Top, &[150.0, 58.0], AVAIL), vec![58.0, 58.0]);
        assert_eq!(reset_lanes(Border::Top, &[150.0, 240.0], AVAIL)[1], 240.0);
    }

    #[test]
    fn tiny_panels_never_invert_the_lanes() {
        for avail in [0.0_f32, 0.5, 5.0, 20.0, 60.0] {
            for heights in [vec![58.0], vec![58.0, 58.0]] {
                let drawn = fit_lanes(&heights, avail);
                assert!(drawn.iter().all(|h| h.is_finite() && *h >= 0.0));
                assert!(drawn.iter().sum::<f32>() <= lane_room(avail) + 1e-3);
                for (top, bottom) in stack_lanes(BOTTOM, &drawn) {
                    assert!(top <= bottom);
                }
                for border in [Border::Top, Border::Between] {
                    for dy in [-500.0_f32, -3.0, 0.0, 3.0, 500.0] {
                        let moved = drag_lanes(border, &drawn, dy, avail);
                        assert_eq!(moved.len(), drawn.len());
                        assert!(moved.iter().all(|h| h.is_finite() && *h >= 0.0));
                        let reset = reset_lanes(border, &moved, avail);
                        assert!(reset.iter().all(|h| h.is_finite() && *h >= 0.0));
                    }
                }
            }
        }
        assert_eq!(clamp_span(5.0, 10.0, 2.0), 10.0);
        assert!(fit_lanes(&[58.0, 58.0], -10.0).iter().all(|h| *h == 0.0));
    }

    #[test]
    fn lane_heights_follow_the_number_of_lanes() {
        let mut st = EditorState::default();
        assert_eq!(st.lane_heights, vec![VEL_H]);
        st.lanes.push(LaneView::Control(Lane::Bend));
        st.sync_lane_heights();
        assert_eq!(st.lane_heights, vec![VEL_H, VEL_H]);
        st.lanes.truncate(1);
        st.sync_lane_heights();
        assert_eq!(st.lane_heights, vec![VEL_H]);
    }

    // ---- The editor driven through egui frames: the borders against the lanes ----

    use crate::model::session::Track;
    use egui::{Event, Frame, Modifiers, PointerButton};

    const WIN_W: f32 = 800.0;
    const WIN_H: f32 = 600.0;

    /// One frame of the editor with `events`; returns the UI actions it asked for.
    fn frame(
        ctx: &egui::Context,
        session: &mut Session,
        st: &mut EditorState,
        engine: &AudioEngine,
        time: &mut f64,
        events: Vec<Event>,
        modifiers: Modifiers,
    ) -> Vec<UiAction> {
        *time += 1.0 / 60.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(WIN_W, WIN_H))),
            time: Some(*time),
            events,
            modifiers,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                draw_piano_roll(ui, session, st, engine, 0.0, &mut actions);
            });
        });
        actions
    }

    /// A song with one instrument track holding a part of one note, shown in the editor.
    struct Editor {
        ctx: egui::Context,
        session: Session,
        st: EditorState,
        engine: AudioEngine,
        time: f64,
        actions: Vec<UiAction>,
        /// Keys held during the coming frames
        mods: Modifiers,
    }

    impl Editor {
        fn new() -> Self {
            let mut session = Session::new_song();
            let mut track = Track::new(1, "Lead", TrackKind::Instrument);
            let mut part = Clip::new(
                1,
                "Part",
                ClipContent::Midi { notes: vec![MidiNote::new(60, 0.0, 1.0, 100)] },
            );
            part.length = 4.0;
            track.clips.push(part);
            session.tracks.push(track);
            let engine = AudioEngine::new(&session);
            let st = EditorState { track: Some(1), ..EditorState::default() };
            let mut editor = Editor {
                ctx: egui::Context::default(),
                session,
                st,
                engine,
                time: 0.0,
                actions: Vec::new(),
                mods: Modifiers::NONE,
            };
            // The first frames only learn where the widgets are
            for _ in 0..3 {
                editor.step(Vec::new());
            }
            editor
        }

        fn step(&mut self, events: Vec<Event>) {
            let actions = frame(&self.ctx, &mut self.session, &mut self.st, &self.engine, &mut self.time, events, self.mods);
            self.actions.extend(actions);
        }

        /// Presses at `from`, moves in `steps` frames to `to`, and releases there.
        fn drag_in(&mut self, from: Pos2, to: Pos2, steps: usize) {
            self.step(vec![pointer_at(from), button(from, true)]);
            for k in 1..=steps {
                let t = k as f32 / steps as f32;
                self.step(vec![pointer_at(from + (to - from) * t)]);
            }
            self.step(vec![pointer_at(to), button(to, false)]);
        }

        fn drag(&mut self, from: Pos2, to: Pos2) {
            self.drag_in(from, to, 1);
        }

        fn click(&mut self, at: Pos2) {
            self.step(vec![pointer_at(at), button(at, true)]);
            self.step(vec![button(at, false)]);
        }

        fn notes(&self) -> Vec<MidiNote> {
            match &self.session.tracks[0].clips[0].content {
                ClipContent::Midi { notes } => notes.clone(),
                _ => Vec::new(),
            }
        }

        /// The middle of the cell for `beat` and `pitch` in the note grid.
        fn cell(&self, beat: f64, pitch: u8) -> Pos2 {
            let x = LIST_W + KEYS_W + ((beat - self.st.scroll_beats) as f32) * self.st.px_per_beat;
            let y = TOOLBAR_H + RULER_H + (127 - pitch as i32) as f32 * self.st.row_h
                - self.st.scroll_y
                + self.st.row_h / 2.0;
            Pos2::new(x, y)
        }

        fn double_click(&mut self, at: Pos2) {
            self.click(at);
            self.click(at);
        }

        fn right_click(&mut self, at: Pos2) {
            let press = |pressed| Event::PointerButton {
                pos: at,
                button: PointerButton::Secondary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.step(vec![pointer_at(at), press(true)]);
            self.step(vec![press(false)]);
        }

        /// The top edge of the first lane as drawn now.
        fn lanes_top(&self) -> f32 {
            WIN_H - self.st.lane_heights.iter().sum::<f32>()
        }
    }

    fn pointer_at(p: Pos2) -> Event {
        Event::PointerMoved(p)
    }

    fn button(p: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: p,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    /// Where a grid button of the toolbar sits (they run right to left from the
    /// panel's edge: 1/32, 1/16, 1/8, 1/4, 1/2, 1/1).
    fn grid_button(index: usize) -> Pos2 {
        let right = WIN_W - 8.0;
        let x = right - 34.0 * (index as f32 + 0.5) - 2.0 * index as f32;
        Pos2::new(x, TOOLBAR_H / 2.0)
    }

    const BUTTON_1_8: usize = 2;

    /// A second instrument track (id 2) with one note, pitch 72 at beat 0.
    fn add_second_track(ed: &mut Editor) {
        let mut track = Track::new(2, "Bass", TrackKind::Instrument);
        let mut part = Clip::new(
            2,
            "Part",
            ClipContent::Midi { notes: vec![MidiNote::new(72, 0.0, 1.0, 100)] },
        );
        part.length = 4.0;
        track.clips.push(part);
        ed.session.tracks.push(track);
        for _ in 0..3 {
            ed.step(Vec::new());
        }
    }

    /// The onion button of track list row `k` (the left one of the three on the right).
    fn onion_button(k: usize) -> Pos2 {
        let right = LIST_W - 1.0;
        Pos2::new(right - 18.0 * 3.0 + 7.5, TOOLBAR_H + k as f32 * LIST_ROW_H + LIST_ROW_H / 2.0)
    }

    fn row_name(k: usize) -> Pos2 {
        Pos2::new(14.0, TOOLBAR_H + k as f32 * LIST_ROW_H + LIST_ROW_H / 2.0)
    }

    #[test]
    fn the_onion_button_puts_the_track_on_and_off_the_onion_skin() {
        let mut ed = Editor::new();
        add_second_track(&mut ed);
        assert!(ed.session.onion.is_empty());
        ed.click(onion_button(1));
        assert_eq!(ed.session.onion, vec![2]);
        ed.click(onion_button(1));
        assert!(ed.session.onion.is_empty());
    }

    #[test]
    fn the_onion_button_does_not_switch_the_track() {
        let mut ed = Editor::new();
        add_second_track(&mut ed);
        ed.click(onion_button(1));
        ed.step(Vec::new());
        assert_eq!(ed.session.onion, vec![2]);
        assert_eq!(ed.st.track, Some(1));
        assert!(ed.st.switch_to.is_none());
        assert!(!ed.actions.iter().any(|a| matches!(a, UiAction::SelectTrack(_))));
        // The row itself still switches
        ed.click(row_name(1));
        ed.step(Vec::new());
        assert_eq!(ed.st.track, Some(2));
        assert!(ed.actions.iter().any(|a| matches!(a, UiAction::SelectTrack(2))));
    }

    #[test]
    fn the_onion_button_of_the_edited_track_does_nothing() {
        let mut ed = Editor::new();
        add_second_track(&mut ed);
        ed.click(onion_button(0));
        assert!(ed.session.onion.is_empty());
        assert_eq!(ed.st.track, Some(1));
        assert!(ed.st.switch_to.is_none());
    }

    #[test]
    fn ctrl_and_shift_click_on_a_row_still_set_the_onion_skin() {
        let mut ed = Editor::new();
        add_second_track(&mut ed);
        let at = row_name(1);
        for (modifiers, expect) in [
            (Modifiers::COMMAND, vec![2]),
            (Modifiers::COMMAND, vec![]),
            (Modifiers::SHIFT, vec![2]),
        ] {
            ed.mods = modifiers;
            ed.click(at);
            assert_eq!(ed.session.onion, expect);
            assert_eq!(ed.st.track, Some(1));
        }
    }

    #[test]
    fn onion_skin_notes_are_not_selected_or_edited_by_clicks_and_drags() {
        let mut ed = Editor::new();
        add_second_track(&mut ed);
        ed.session.onion = vec![2];
        ed.step(Vec::new());
        let own = ed.notes();
        let ghost = ed.cell(0.5, 72);
        // Click: nothing of this track is selected, no note changes
        ed.click(ghost);
        ed.step(Vec::new());
        assert!(ed.st.selected.items().is_empty());
        assert_eq!(ed.notes(), own);
        // Drag across it: the ghost is not moved either
        ed.drag_in(ghost, ghost + Vec2::new(40.0, -20.0), 4);
        let moved = match &ed.session.tracks[1].clips[0].content {
            ClipContent::Midi { notes } => notes.clone(),
            _ => Vec::new(),
        };
        assert_eq!(moved, vec![MidiNote::new(72, 0.0, 1.0, 100)]);
        assert_eq!(ed.notes(), own);
        assert!(ed.st.selected.items().is_empty());
    }

    /// The note color toggle: the second item left of the grid buttons and the snap magnet.
    fn color_toggle() -> Pos2 {
        let right = WIN_W - 8.0;
        let used = 6.0 * (34.0 + 2.0) + 6.0 + (22.0 + 2.0);
        Pos2::new(right - used - 11.0, TOOLBAR_H / 2.0)
    }

    #[test]
    fn the_note_color_toggle_switches_between_velocity_and_track_colors_without_touching_the_song() {
        let mut ed = Editor::new();
        // Velocity colors are the default
        assert_eq!(ed.st.note_colors, NoteColors::Velocity);
        let song = serde_json::to_string(&ed.session).unwrap();
        ed.click(color_toggle());
        assert_eq!(ed.st.note_colors, NoteColors::Track);
        ed.click(color_toggle());
        assert_eq!(ed.st.note_colors, NoteColors::Velocity);
        ed.click(color_toggle());
        assert_eq!(ed.st.note_colors, NoteColors::Track);
        // Not an edit: no note moved, no song change
        assert_eq!(ed.notes(), vec![MidiNote::new(60, 0.0, 1.0, 100)]);
        assert_eq!(serde_json::to_string(&ed.session).unwrap(), song);
    }

    #[test]
    fn the_note_color_setting_is_kept_in_the_prefs() {
        use crate::model::prefs::Prefs;
        assert_eq!(Prefs::default().note_colors, NoteColors::Velocity);
        let prefs = Prefs { note_colors: NoteColors::Track, ..Prefs::default() };
        let back: Prefs = serde_json::from_str(&serde_json::to_string(&prefs).unwrap()).unwrap();
        assert_eq!(back.note_colors, NoteColors::Track);
        // A prefs file from before, or with a name this build does not know, reads as the default
        let old: Prefs = serde_json::from_str("{}").unwrap();
        assert_eq!(old.note_colors, NoteColors::Velocity);
        for name in ["Rainbow", "Pitch"] {
            let odd: Prefs = serde_json::from_str(&format!(r#"{{"note_colors":"{name}"}}"#)).unwrap();
            assert_eq!(odd.note_colors, NoteColors::Velocity, "{name}");
        }
    }

    #[test]
    fn the_grid_button_sets_the_grid_and_the_pen_length_and_the_pen_places_that_long_a_note() {
        let mut ed = Editor::new();
        // 1/16 to start with: the pen is that long
        assert_eq!(ed.session.quantize.grid(), 0.25);
        assert_eq!(ed.st.pen.length, 0.25);
        ed.click(grid_button(BUTTON_1_8));
        assert_eq!(ed.session.quantize.grid(), 0.5);
        assert_eq!(ed.st.pen.length, 0.5);
        assert_eq!(pen::to_ticks(ed.st.pen.length), 240);
        // The next note the pen puts down is 1/8 long (not a double click with the button)
        for _ in 0..60 {
            ed.step(Vec::new());
        }
        ed.st.tool = Tool::Pen;
        ed.click(ed.cell(2.0, 64));
        let placed = ed.notes().into_iter().find(|n| n.pitch == 64).expect("a note was placed");
        assert!((placed.length - 0.5).abs() < 1e-9, "length {}", placed.length);
    }

    #[test]
    fn the_grid_button_takes_back_a_hand_set_length_even_when_already_chosen() {
        let mut ed = Editor::new();
        ed.st.pen.length = 0.75;
        // No grid touched: the hand-set length stays through frames
        ed.step(Vec::new());
        ed.step(Vec::new());
        assert_eq!(ed.st.pen.length, 0.75);
        ed.click(grid_button(BUTTON_1_8));
        assert_eq!(ed.st.pen.length, 0.5);
        // Set by hand again, then the same grid is clicked once more
        ed.st.pen.length = 0.75;
        ed.click(grid_button(BUTTON_1_8));
        assert_eq!(ed.session.quantize.grid(), 0.5);
        assert_eq!(ed.st.pen.length, 0.5);
    }

    #[test]
    fn the_quantize_program_menu_moves_the_pen_length_with_the_program() {
        let mut ed = Editor::new();
        ed.session.quantize.programs = [0.25, 0.5, 1.0, 2.0, 4.0, 0.125, 0.75];
        ed.st.pen.length = 0.3;
        // Open the menu (the letter button sits left of the snap magnet and the note color toggle), then pick C
        let letter = Pos2::new(WIN_W - 8.0 - 6.0 * 36.0 - 6.0 - 22.0 - 2.0 - 22.0 - 2.0 - 10.0 - 2.0, TOOLBAR_H / 2.0);
        ed.click(letter);
        ed.step(Vec::new());
        ed.step(Vec::new());
        // Rows A..G are listed under the button; try each row position until C is chosen
        let mut at = Pos2::new(letter.x, letter.y + 14.0);
        let mut tried = Vec::new();
        for _ in 0..40 {
            ed.click(at);
            if ed.session.quantize.current != 0 {
                break;
            }
            tried.push(at.y);
            at.y += 2.0;
            // A closed menu is opened again
            ed.click(letter);
            ed.step(Vec::new());
        }
        let current = ed.session.quantize.current;
        assert_ne!(current, 0, "a program was chosen from the menu");
        assert_eq!(ed.st.pen.length, ed.session.quantize.programs[current]);
    }

    #[test]
    fn grid_helpers_cover_every_entry_and_keep_hand_set_lengths_otherwise() {
        let mut st = EditorState::default();
        let mut q = Quantize::default();
        // Shortcut 1-6 path
        st.pen.length = 0.75;
        st.set_grid(&mut q, 1.0);
        assert_eq!((q.grid(), st.pen.length), (1.0, 1.0));
        // Program path: every program A-G brings its own grid
        for i in 0..crate::model::quantize::PROGRAMS {
            st.pen.length = 0.75;
            st.select_quantize_program(&mut q, i);
            assert_eq!(st.pen.length, q.grid());
        }
        // Restored song: only a real change of the grid moves the pen
        st.pen.length = 0.75;
        st.follow_restored_grid(0.25, 0.25 + 1e-12);
        assert_eq!(st.pen.length, 0.75);
        st.follow_restored_grid(0.25, 0.5);
        assert_eq!(st.pen.length, 0.5);
    }

    #[test]
    fn dragging_the_top_border_resizes_the_lane_and_changes_no_notes() {
        let mut ed = Editor::new();
        let notes = ed.notes();
        let saved = serde_json::to_string(&ed.session).unwrap();
        let top = ed.lanes_top();
        assert_eq!(top, WIN_H - VEL_H);
        ed.drag(Pos2::new(400.0, top), Pos2::new(400.0, top - 20.0));
        assert_eq!(ed.st.lane_heights, vec![VEL_H + 20.0]);
        assert_eq!(ed.lanes_top(), top - 20.0);
        assert!(ed.st.lane_drag.is_none());
        assert_eq!(ed.notes(), notes);
        assert_eq!(serde_json::to_string(&ed.session).unwrap(), saved);
        assert!(ed.actions.is_empty());
    }

    #[test]
    fn a_press_on_the_note_area_next_to_the_border_places_no_note() {
        let mut ed = Editor::new();
        ed.st.tool = Tool::Pen;
        let count = ed.notes().len();
        // Just above the first lane: the note area's edge, where the border's reach is
        let at = Pos2::new(300.0, ed.lanes_top() - 2.0);
        ed.drag(at, Pos2::new(300.0, at.y + 10.0));
        assert_eq!(ed.notes().len(), count);
        assert_eq!(ed.st.lane_heights, vec![VEL_H - 10.0]);
    }

    #[test]
    fn a_velocity_drag_that_crosses_the_border_leaves_the_border_alone() {
        let mut ed = Editor::new();
        let top = ed.lanes_top();
        let start = Pos2::new(LIST_W + KEYS_W, top + 30.0);
        let end = Pos2::new(LIST_W + KEYS_W, top - 40.0);
        // In steps, so the pointer rests inside the border's reach on the way up
        ed.drag_in(start, end, 12);
        assert_eq!(ed.st.lane_heights, vec![VEL_H]);
        assert_eq!(ed.notes()[0].velocity, 127);
    }

    #[test]
    fn the_border_between_two_lanes_trades_height_and_double_click_restores_it() {
        let mut ed = Editor::new();
        ed.st.lanes.push(LaneView::Control(Lane::Bend));
        ed.step(Vec::new());
        ed.step(Vec::new());
        assert_eq!(ed.st.lane_heights, vec![VEL_H, VEL_H]);
        let lanes_top = ed.lanes_top();
        let between = lanes_top + VEL_H;
        ed.drag(Pos2::new(400.0, between), Pos2::new(400.0, between + 10.0));
        assert_eq!(ed.st.lane_heights, vec![VEL_H + 10.0, VEL_H - 10.0]);
        assert_eq!(ed.lanes_top(), lanes_top);
        // Two clicks on the border go back to the default heights
        let between = ed.lanes_top() + VEL_H + 10.0;
        ed.click(Pos2::new(400.0, between));
        ed.click(Pos2::new(400.0, between));
        assert_eq!(ed.st.lane_heights, vec![VEL_H, VEL_H]);
        assert!(ed.actions.is_empty());
    }

    #[test]
    fn a_press_on_the_top_border_does_not_focus_the_lane_below_it() {
        let mut ed = Editor::new();
        ed.st.lanes = vec![LaneView::Control(Lane::Bend), LaneView::Velocity];
        ed.step(Vec::new());
        ed.step(Vec::new());
        let top = ed.lanes_top();
        // Control: a press inside the bend lane focuses it
        ed.click(Pos2::new(400.0, top + 20.0));
        assert!(ed.st.ctl.focused);
        // On the border, the focus stays where it was
        ed.st.ctl.focused = false;
        ed.click(Pos2::new(400.0, top));
        assert!(!ed.st.ctl.focused);
        assert_eq!(ed.st.lane_heights, vec![VEL_H, VEL_H]);
    }

    #[test]
    fn the_select_tool_places_no_note_on_a_click_or_a_drag_over_empty_space() {
        let mut ed = Editor::new();
        assert_eq!(ed.st.tool, Tool::Arrow);
        ed.click(ed.cell(2.0, 64));
        ed.drag(ed.cell(2.0, 66), ed.cell(3.0, 66));
        assert_eq!(ed.notes(), vec![MidiNote::new(60, 0.0, 1.0, 100)]);
        // The click on empty space moved the song cursor
        assert!(ed.actions.iter().any(|a| matches!(a, UiAction::Locate(_))));
    }

    #[test]
    fn the_select_tool_selects_with_a_rectangle_dragged_over_empty_space() {
        let mut ed = Editor::new();
        ed.drag_in(ed.cell(0.0, 63) - Vec2::new(0.0, 0.0), ed.cell(2.0, 58), 4);
        assert_eq!(ed.notes().len(), 1);
        assert!(ed.st.selected.contains(&0));
        assert!(ed.st.area.is_some());
        // A click on empty space lets go of it again
        ed.click(ed.cell(3.0, 70));
        assert!(!ed.st.selected.contains(&0));
        assert!(ed.st.area.is_none());
    }

    #[test]
    fn the_select_tool_moves_a_note_by_its_body_and_resizes_it_by_its_end() {
        let mut ed = Editor::new();
        ed.drag_in(ed.cell(0.5, 60), ed.cell(2.5, 62), 4);
        let n = ed.notes();
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].pitch, n[0].start, n[0].length), (62, 2.0, 1.0));
        // The right end, a beat further out
        let end = ed.cell(3.0, 62) - Vec2::new(2.0, 0.0);
        ed.drag_in(end, end + Vec2::new(ed.st.px_per_beat, 0.0), 4);
        let n = ed.notes();
        assert_eq!(n.len(), 1);
        assert_eq!((n[0].pitch, n[0].start, n[0].length), (62, 2.0, 2.0));
    }

    #[test]
    fn the_pen_places_a_note_on_a_click_and_deletes_one_on_a_double_click() {
        let mut ed = Editor::new();
        ed.st.tool = Tool::Pen;
        ed.click(ed.cell(2.0, 64));
        let n = ed.notes();
        assert_eq!(n.len(), 2);
        assert_eq!((n[1].pitch, n[1].start), (64, 2.0));
        // Long enough after the placing click not to be part of a double click with it
        for _ in 0..60 {
            ed.step(Vec::new());
        }
        ed.double_click(ed.cell(2.2, 64));
        let n = ed.notes();
        assert_eq!(n.len(), 1);
        assert_eq!(n[0].pitch, 60);
    }

    #[test]
    fn a_right_double_click_switches_between_select_and_pen() {
        let mut ed = Editor::new();
        assert_eq!(ed.st.tool, Tool::Arrow);
        let at = ed.cell(2.0, 64);
        ed.right_click(at);
        ed.right_click(at);
        assert_eq!(ed.st.tool, Tool::Pen);
        ed.right_click(at);
        ed.right_click(at);
        assert_eq!(ed.st.tool, Tool::Arrow);
    }
}
