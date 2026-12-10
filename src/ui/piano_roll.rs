use crate::audio::AudioEngine;
use crate::model::events::merge_notes;
use crate::model::quantize::{grid_name, Quantize};
use crate::model::range::split_notes;
use crate::model::session::{Clip, ClipContent, ClipId, MidiNote, Session, TrackId, BEATS_PER_BAR};
use crate::theme::{mix_color, s1_icon_button, s1_toggle_button, S1Colors, S1Icon};
use crate::ui::pattern_editor::PatternGrid;
use crate::ui::arrange::{dashed_outline, paint_ruler_numbers};
use crate::ui::command::{self, Cmd, NavMode};
use crate::ui::selection::{step_target, Selection};
use crate::ui::zoom::{height_wheel, Zoom, ZoomHistory, Zoomable};
use crate::ui::{EditCmd, Tool, UiAction};
use egui::{
    Align, Align2, Color32, CornerRadius, CursorIcon, FontId, Id, Layout, Pos2, Rect, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2,
};
use std::time::{Duration, Instant};

const TOOLBAR_H: f32 = 26.0;
const RULER_H: f32 = 18.0;
const KEYS_W: f32 = 46.0;
const VEL_H: f32 = 58.0;
/// Note row height: the default and the limits of the vertical zoom
const DEFAULT_ROW_H: f32 = 12.0;
const ROW_H_RANGE: (f32, f32) = (7.0, 32.0);
const PPB_RANGE: (f32, f32) = (8.0, 600.0);

pub struct EditorState {
    pub clip: Option<ClipId>,
    pub px_per_beat: f32,
    pub scroll_beats: f64,
    pub scroll_y: f32,
    /// Height of a note row
    pub row_h: f32,
    zooms: ZoomHistory,
    /// Snap notes to the grid (N); Shift while dragging still moves freely
    pub snap: bool,
    pub focused: bool,
    /// Ruler and note area last frame (zoom to fit, pointer position)
    view: Option<Rect>,
    selected: Selection<usize>,
    drag: Option<NoteDrag>,
    rubber: Option<Pos2>,
    /// Notes the eraser has touched, removed when the button is let go
    erasing: Vec<usize>,
    vel_drag: Option<usize>,
    last_len: f64,
    center_pitch: Option<u8>,
    key_preview: Option<(TrackId, u8)>,
    note_preview: Option<(TrackId, u8, Instant)>,
    /// The step grid shown instead of the notes for pattern events
    pub grid: PatternGrid,
    /// Edit commands from keys and menus, run when the editor is drawn
    pub pending: Vec<EditCmd>,
    clipboard: Vec<MidiNote>,
    /// Song position the clipboard was copied from
    clipboard_at: f64,
}

struct NoteDrag {
    resize: bool,
    grab_beat: f64,
    grab_pitch: i32,
    orig: Vec<(usize, MidiNote)>,
}

impl Default for EditorState {
    fn default() -> Self {
        Self {
            clip: None,
            px_per_beat: 64.0,
            scroll_beats: 0.0,
            scroll_y: 0.0,
            row_h: DEFAULT_ROW_H,
            zooms: ZoomHistory::default(),
            snap: true,
            focused: false,
            view: None,
            selected: Selection::default(),
            drag: None,
            rubber: None,
            erasing: Vec::new(),
            vel_drag: None,
            last_len: 0.25,
            center_pitch: Some(60),
            key_preview: None,
            note_preview: None,
            grid: PatternGrid::default(),
            pending: Vec::new(),
            clipboard: Vec::new(),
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
        }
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

    /// Song range and pitch range of the selected notes of `clip`.
    pub fn selection_span(&self, clip: &Clip) -> Option<(f64, f64, u8, u8)> {
        let ClipContent::Midi { notes } = &clip.content else {
            return None;
        };
        self.selected
            .iter()
            .filter_map(|&i| notes.get(i))
            .map(|n| {
                let start = clip.start + n.start;
                (start, start + n.length, n.pitch, n.pitch)
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1), a.2.min(b.2), a.3.max(b.3)))
    }

    /// Beats the editor shows from left to right.
    pub fn view_beats(&self) -> f64 {
        self.view.map_or(0.0, |v| (v.width() / self.px_per_beat) as f64)
    }

    /// The song position under `pos` (snapped like the editor), if it is over the notes.
    pub fn beat_at_pointer(&self, pos: Pos2, grid: f64) -> Option<f64> {
        let view = self.view.filter(|v| self.clip.is_some() && v.contains(pos))?;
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

    pub fn open(&mut self, clip: &Clip) {
        self.clip = Some(clip.id);
        self.selected.clear();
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

fn is_black(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

pub fn draw_piano_roll(
    ui: &mut Ui,
    session: &mut Session,
    st: &mut EditorState,
    engine: &AudioEngine,
    playhead: f64,
    tool: Tool,
    actions: &mut Vec<UiAction>,
) {
    let full = ui.available_rect_before_wrap();
    ui.allocate_rect(full, Sense::hover());
    let (pressed, ptr_pos, modifiers) = ui.input(|i| {
        (
            i.pointer.any_pressed(),
            i.pointer.interact_pos(),
            i.modifiers,
        )
    });
    if pressed {
        st.focused = ptr_pos.map(|p| full.contains(p)).unwrap_or(false);
    }


    let painter = ui.painter_at(full);
    painter.rect_filled(full, CornerRadius::ZERO, S1Colors::BG_DEEP);
    let toolbar = Rect::from_min_size(full.min, Vec2::new(full.width(), TOOLBAR_H));
    painter.rect_filled(toolbar, CornerRadius::ZERO, S1Colors::BG_HEADER);

    let found = st.clip.and_then(|id| {
        session.tracks.iter().enumerate().find_map(|(ti, t)| {
            t.clips
                .iter()
                .position(|c| c.id == id && c.is_midi())
                .map(|ci| (ti, ci))
        })
    });
    let Some((ti, ci)) = found else {
        st.clip = None;
        return;
    };

    let track_id = session.tracks[ti].id;
    let rgb = session.tracks[ti].color;
    let color = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
    let track_name = session.tracks[ti].name.clone();
    let Clip {
        start: clip_start,
        length: clip_len,
        name: clip_name,
        content,
        ..
    } = &mut session.tracks[ti].clips[ci];
    let (clip_start, clip_len) = (*clip_start, *clip_len);
    let ClipContent::Midi { notes } = content else {
        return;
    };
    let count = notes.len();
    st.selected.retain(|&i| i < count);
    st.erasing.retain(|&i| i < count);

    // Toolbar: part name left, quantize grid right
    painter.rect_filled(
        Rect::from_min_size(toolbar.min + Vec2::new(8.0, 7.0), Vec2::new(12.0, 12.0)),
        CornerRadius::same(2),
        color,
    );
    painter.text(
        toolbar.min + Vec2::new(26.0, TOOLBAR_H / 2.0),
        Align2::LEFT_CENTER,
        format!("{}  ·  {}", track_name, clip_name),
        FontId::proportional(11.5),
        S1Colors::TEXT_PRIMARY,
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
            S1Colors::ACCENT_BLUE,
            Vec2::new(34.0, 18.0),
        )
        .clicked()
        {
            session.quantize.set_grid(g);
        }
    }
    tb.add_space(6.0);
    if s1_icon_button(&mut tb, S1Icon::Magnet, st.snap, S1Colors::ACCENT_BLUE, Vec2::new(22.0, 18.0))
        .on_hover_text(command::label("スナップ", Cmd::Snap))
        .clicked()
    {
        st.snap = !st.snap;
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
                    session.quantize.current = i;
                    ui.close_menu();
                }
            }
        },
    )
    .response
    .on_hover_text("クオンタイズ設定");

    let body_top = toolbar.bottom();
    let ruler = Rect::from_min_max(
        Pos2::new(full.left() + KEYS_W, body_top),
        Pos2::new(full.right(), body_top + RULER_H),
    );
    let vel = Rect::from_min_max(
        Pos2::new(full.left() + KEYS_W, full.bottom() - VEL_H),
        full.right_bottom(),
    );
    let grid = Rect::from_min_max(
        Pos2::new(full.left() + KEYS_W, ruler.bottom()),
        Pos2::new(full.right(), vel.top() - 1.0),
    );
    let keys = Rect::from_min_max(
        Pos2::new(full.left(), grid.top()),
        Pos2::new(grid.left() - 1.0, grid.bottom()),
    );

    // Wheel: vertical scroll, Shift = horizontal, Ctrl = zoom, Ctrl+Shift = key height
    if let Some(hover) = ui
        .input(|i| i.pointer.hover_pos())
        .filter(|p| full.contains(*p) && p.y > toolbar.bottom())
    {
        let (delta, zoom, height) =
            ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta(), height_wheel(i)));
        if height != 1.0 {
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
    let free = modifiers.shift || !st.snap;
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
    let hit = |notes: &Vec<MidiNote>, pos: Pos2| -> Option<(usize, bool)> {
        notes.iter().enumerate().rev().find_map(|(i, n)| {
            let r = note_rect(n);
            r.contains(pos)
                .then(|| (i, pos.x > r.right() - 5.0 && r.width() > 10.0))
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
    // Alt gives the arrow for a moment
    // Bend markers are for audio: here that tool is the arrow
    let tool = if modifiers.alt || tool == Tool::Bend {
        Tool::Arrow
    } else {
        tool
    };
    let arrow = tool == Tool::Arrow;
    if let Some(h) = gresp.hover_pos().filter(|_| arrow) {
        match hit(notes, h) {
            Some((_, true)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
            Some((_, false)) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
            None => {}
        }
    }
    let press_origin = ui.input(|i| i.pointer.press_origin());
    if gresp.drag_started() && arrow {
        let origin = press_origin.unwrap_or_default();
        if let Some((i, edge)) = hit(notes, origin) {
            if !st.selected.contains(&i) {
                if !modifiers.command {
                    st.selected.clear();
                }
                st.selected.insert(i);
            }
            st.drag = Some(NoteDrag {
                resize: edge,
                grab_beat: beat_at(origin.x),
                grab_pitch: pitch_at(origin.y),
                orig: st.selected.iter().map(|&j| (j, notes[j])).collect(),
            });
        } else {
            if !modifiers.command {
                st.selected.clear();
            }
            st.rubber = Some(origin);
        }
    }
    if let (Some(d), Some(p)) = (&st.drag, ptr_pos) {
        if gresp.dragged() {
            let db = beat_at(p.x) - d.grab_beat;
            if d.resize {
                for (j, o) in &d.orig {
                    let end = clip_start + o.start + o.length + db;
                    let end = if free {
                        end
                    } else {
                        (end / grid_len).round() * grid_len
                    };
                    let min = if free {
                        1.0 / 64.0
                    } else {
                        grid_len
                    };
                    if let Some(n) = notes.get_mut(*j) {
                        n.length = (end - clip_start - o.start).max(min);
                    }
                }
            } else {
                let db = if free {
                    db
                } else {
                    (db / grid_len).round() * grid_len
                };
                let dp = pitch_at(p.y) - d.grab_pitch;
                for (j, o) in &d.orig {
                    if let Some(n) = notes.get_mut(*j) {
                        n.start = (o.start + db).max(0.0);
                        n.pitch = (o.pitch as i32 + dp).clamp(0, 127) as u8;
                    }
                }
            }
        }
    }
    if gresp.drag_stopped() {
        if let Some(d) = st.drag.take() {
            if d.resize && d.orig.len() == 1 {
                if let Some(n) = notes.get(d.orig[0].0) {
                    st.last_len = n.length;
                }
            }
        }
        if let (Some(o), Some(p)) = (st.rubber.take(), ptr_pos) {
            let mut band = Rect::from_two_pos(o, p);
            if tool == Tool::Range {
                band.min.y = f32::MIN;
                band.max.y = f32::MAX;
            }
            for (i, n) in notes.iter().enumerate() {
                if note_rect(n).intersects(band) {
                    st.selected.insert(i);
                }
            }
        }
    }
    if gresp.clicked() && arrow {
        if let Some(p) = gresp.interact_pointer_pos() {
            match hit(notes, p) {
                Some((i, _)) => {
                    if modifiers.command {
                        if !st.selected.remove(&i) {
                            st.selected.insert(i);
                        }
                    } else {
                        st.selected.clear();
                        st.selected.insert(i);
                    }
                }
                None => {
                    let at = beat_at(p.x);
                    let start_abs = if free {
                        at
                    } else {
                        (at / grid_len).floor() * grid_len
                    };
                    let rel = start_abs - clip_start;
                    let pitch = pitch_at(p.y);
                    if rel >= 0.0 && (0..=127).contains(&pitch) {
                        let pitch = pitch as u8;
                        let length = st.last_len.max(1.0 / 64.0);
                        notes.push(MidiNote::new(pitch, rel, length, 100));
                        st.selected.clear();
                        st.selected.insert(notes.len() - 1);
                        if let Some((t, old, _)) = st.note_preview.take() {
                            engine.preview_note(t, old, false);
                        }
                        engine.preview_note(track_id, pitch, true);
                        st.note_preview =
                            Some((track_id, pitch, Instant::now() + Duration::from_millis(220)));
                    }
                }
            }
        }
    }
    if gresp.double_clicked() && arrow {
        if let Some((i, _)) = gresp.interact_pointer_pos().and_then(|p| hit(notes, p)) {
            notes.remove(i);
            st.selected.clear();
        }
    }
    if gresp.secondary_clicked() {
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
        Tool::Range => {
            if gresp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
            if gresp.drag_started() {
                if !modifiers.shift {
                    st.selected.clear();
                }
                st.rubber = Some(press_origin.unwrap_or_default());
            }
            if gresp.clicked() {
                if let Some(p) = gresp.interact_pointer_pos() {
                    st.selected.clear();
                    actions.push(UiAction::Locate(on_grid(beat_at(p.x)).max(0.0)));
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
            if gresp.is_pointer_button_down_on() || gresp.clicked() {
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
        Tool::Arrow | Tool::Bend => {}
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
    // Quantize strength (1.0 = fully onto the grid)
    let mut quantize: Option<f64> = None;
    gresp.context_menu(|ui| {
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
            delete_selected = true;
            ui.close_menu();
        }
        if ui.button("クオンタイズ").clicked() {
            quantize = Some(1.0);
            ui.close_menu();
        }
        if ui
            .button(command::label("クオンタイズ 50%", Cmd::Edit(EditCmd::QuantizeHalf)))
            .clicked()
        {
            quantize = Some(0.5);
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
            st.selected.set_all((0..notes.len()).collect());
            ui.close_menu();
        }
    });

    // Edit commands (keys / menus, routed here by the app)
    for cmd in std::mem::take(&mut st.pending) {
        let mut sel: Vec<usize> = st.selected.iter().copied().collect();
        sel.sort_unstable();
        match cmd {
            EditCmd::Copy | EditCmd::Cut => {
                if !sel.is_empty() {
                    let base = sel.iter().map(|&j| notes[j].start).fold(f64::MAX, f64::min);
                    st.clipboard_at = clip_start + base;
                    st.clipboard = sel
                        .iter()
                        .map(|&j| MidiNote {
                            start: notes[j].start - base,
                            ..notes[j]
                        })
                        .collect();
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
                    let at = at.max(0.0);
                    st.selected.clear();
                    for n in st.clipboard.clone() {
                        notes.push(MidiNote {
                            start: n.start + at,
                            ..n
                        });
                        st.selected.insert(notes.len() - 1);
                    }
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
                if let Some(drag) = st.drag.take() {
                    for (j, original) in drag.orig {
                        if let Some(n) = notes.get_mut(j) {
                            *n = original;
                        }
                    }
                }
                st.rubber = None;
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

    // ---------- Velocity lane ----------
    let vresp = ui.interact(vel, Id::new("pr_vel"), Sense::click_and_drag());
    if vresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            if st.vel_drag.is_none() {
                st.vel_drag = notes
                    .iter()
                    .enumerate()
                    .map(|(i, n)| (i, (x_of(clip_start + n.start) - p.x).abs()))
                    .filter(|(_, d)| *d < 7.0)
                    .min_by(|a, b| {
                        let sel = |i: usize| !st.selected.contains(&i) as u8;
                        (sel(a.0), a.1)
                            .partial_cmp(&(sel(b.0), b.1))
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .map(|(i, _)| i);
            }
            if let Some(i) = st.vel_drag {
                let v = (((vel.bottom() - 2.0 - p.y) / (vel.height() - 6.0)).clamp(0.0, 1.0)
                    * 127.0)
                    .round()
                    .max(1.0) as u8;
                if st.selected.contains(&i) {
                    for &j in st.selected.iter() {
                        notes[j].velocity = v;
                    }
                } else if let Some(n) = notes.get_mut(i) {
                    n.velocity = v;
                }
            }
        }
    } else {
        st.vel_drag = None;
    }

    // ---------- Ruler (locate) ----------
    let rresp = ui.interact(ruler, Id::new("pr_ruler"), Sense::click_and_drag());
    if rresp.is_pointer_button_down_on() {
        if let Some(p) = ptr_pos {
            let b = ((beat_at(p.x) / grid_len).round() * grid_len).max(0.0);
            if (b - playhead).abs() > 1e-6 {
                actions.push(UiAction::Locate(b));
            }
        }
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
            if is_black(pitch) {
                Color32::from_rgb(30, 33, 38)
            } else {
                Color32::from_rgb(37, 41, 47)
            },
        );
        if pitch % 12 == 0 {
            gp.line_segment(
                [r.left_bottom(), r.right_bottom()],
                Stroke::new(1.0_f32, Color32::from_rgb(58, 63, 72)),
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
            Color32::from_rgb(70, 76, 86)
        } else if b.fract().abs() < 1e-9 {
            Color32::from_rgb(52, 57, 65)
        } else {
            Color32::from_rgb(43, 47, 54)
        };
        gp.line_segment(
            [Pos2::new(x, grid.top()), Pos2::new(x, grid.bottom())],
            Stroke::new(1.0_f32, col),
        );
    }
    // Outside the part
    let shade = Color32::from_rgba_unmultiplied(0, 0, 0, 90);
    let (cx0, cx1) = (x_of(clip_start), x_of(clip_start + clip_len));
    if cx0 > grid.left() {
        gp.rect_filled(
            Rect::from_min_max(grid.min, Pos2::new(cx0, grid.bottom())),
            CornerRadius::ZERO,
            shade,
        );
    }
    if cx1 < grid.right() {
        gp.rect_filled(
            Rect::from_min_max(Pos2::new(cx1, grid.top()), grid.max),
            CornerRadius::ZERO,
            shade,
        );
    }
    // Notes
    for (i, n) in notes.iter().enumerate() {
        let r = note_rect(n);
        if !r.intersects(grid) {
            continue;
        }
        let inside = n.start < clip_len;
        let vel_t = n.velocity as f32 / 127.0;
        let mut fill = mix_color(mix_color(color, S1Colors::BG_DEEP, 0.55), color, vel_t);
        if !inside {
            fill = mix_color(fill, S1Colors::BG_DEEP, 0.6);
        }
        let selected = st.selected.contains(&i);
        if selected {
            fill = mix_color(fill, Color32::WHITE, 0.35);
        }
        gp.rect_filled(r, CornerRadius::same(1), fill);
        gp.rect_stroke(
            r,
            CornerRadius::same(1),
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
                CornerRadius::same(1),
                Color32::from_rgba_unmultiplied(20, 20, 24, 190),
            );
        }
        // Keyboard focus moved off the selection (Ctrl + arrows)
        if !selected && st.selected.focus() == Some(i) {
            dashed_outline(&gp, r.expand(1.0));
        }
    }
    if let Some(beat) = split_mark {
        gp.vline(x_of(beat), grid.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
    }
    if let (Some(o), Some(p)) = (st.rubber, ptr_pos) {
        let mut band = Rect::from_two_pos(o, p);
        if tool == Tool::Range {
            (band.min.y, band.max.y) = (grid.top(), grid.bottom());
        }
        gp.rect_filled(
            band,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(72, 160, 228, 30),
        );
        gp.rect_stroke(
            band,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, S1Colors::ACCENT_BLUE),
            StrokeKind::Inside,
        );
    }

    // Keyboard
    let kp = ui.painter_at(keys);
    kp.rect_filled(keys, CornerRadius::ZERO, Color32::from_rgb(210, 213, 218));
    for pitch in first_pitch..=last_pitch {
        let y = y_of(pitch);
        let r = Rect::from_min_size(Pos2::new(keys.left(), y), Vec2::new(keys.width(), row_h));
        let down = st.key_preview.map(|(_, p)| p) == Some(pitch);
        if is_black(pitch) {
            kp.rect_filled(
                Rect::from_min_size(r.min, Vec2::new(keys.width() * 0.62, row_h)),
                CornerRadius::ZERO,
                if down {
                    S1Colors::ACCENT_BLUE
                } else {
                    Color32::from_rgb(28, 30, 34)
                },
            );
        } else {
            if down {
                kp.rect_filled(r, CornerRadius::ZERO, S1Colors::ACCENT_BLUE);
            }
            if matches!(pitch % 12, 0 | 5) {
                kp.line_segment(
                    [r.left_bottom(), r.right_bottom()],
                    Stroke::new(1.0_f32, Color32::from_rgb(150, 154, 160)),
                );
            }
        }
        if pitch % 12 == 0 {
            kp.text(
                Pos2::new(keys.right() - 3.0, y + row_h / 2.0),
                Align2::RIGHT_CENTER,
                note_name(pitch),
                FontId::proportional(8.5),
                Color32::from_rgb(40, 42, 46),
            );
        }
    }

    // Velocity lane
    let vp = ui.painter_at(vel);
    vp.rect_filled(vel, CornerRadius::ZERO, S1Colors::BG_LCD);
    for (i, n) in notes.iter().enumerate() {
        let x = x_of(clip_start + n.start);
        if x < vel.left() - 4.0 || x > vel.right() + 4.0 {
            continue;
        }
        let h = (vel.height() - 6.0) * n.velocity as f32 / 127.0;
        let top = vel.bottom() - 2.0 - h;
        let col = if st.selected.contains(&i) {
            mix_color(color, Color32::WHITE, 0.35)
        } else {
            color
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
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(full.left(), vel.top()),
            Pos2::new(keys.right(), full.bottom()),
        ),
        CornerRadius::ZERO,
        S1Colors::BG_HEADER,
    );

    // Ruler
    let rp = ui.painter_at(ruler);
    rp.rect_filled(ruler, CornerRadius::ZERO, S1Colors::BG_HEADER);
    rp.rect_filled(
        Rect::from_min_max(
            Pos2::new(cx0, ruler.bottom() - 3.0),
            Pos2::new(cx1, ruler.bottom()),
        ),
        CornerRadius::ZERO,
        color,
    );
    paint_ruler_numbers(&rp, ruler, 0.0, scroll, ppb, view_beats);
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(full.left(), body_top),
            Pos2::new(keys.right(), ruler.bottom()),
        ),
        CornerRadius::ZERO,
        S1Colors::BG_HEADER,
    );

    // Playhead
    let px = x_of(playhead);
    if px >= grid.left() && px <= grid.right() {
        let head_col = Color32::from_rgb(236, 238, 242);
        painter.line_segment(
            [Pos2::new(px, ruler.top()), Pos2::new(px, full.bottom())],
            Stroke::new(1.0_f32, head_col),
        );
    }
}
