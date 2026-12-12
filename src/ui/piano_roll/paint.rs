//! Painting the editor: the note area, the keys, the lanes' chrome, the ruler and the cursors.

use super::view::{NoteArea, Panes, RollView};
use super::{is_black, note_name, pitch_class_name, EditorState, OnionNote, RollPalette, VelStroke, LANE_GAP};
use crate::model::session::{MidiNote, BEATS_PER_BAR};
use crate::model::track_notes::PartSpan;
use crate::theme::{mix_color, octave_tint, velocity_color, NoteColors, S1Colors};
use crate::ui::arrange::{dashed_outline, paint_ruler_numbers};
use crate::ui::Tool;
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2};

/// The least height of a note that has its name written in it, px
const NAME_MIN_H: f32 = 8.0;
/// The largest font of the names in the notes
const NAME_MAX_FONT: f32 = 11.0;
/// Px kept free left and right of a name, inside the note
const NAME_PAD: f32 = 2.5;

/// How the notes are colored: by their velocity, or in the track's color.
#[derive(Clone, Copy)]
pub(super) struct NoteTint {
    pub colors: NoteColors,
    pub track: Color32,
}

impl NoteTint {
    /// The base color of a note. The track's color is made darker the softer the note is;
    /// the velocity colors carry the velocity in their hue and are all about as light.
    fn base(self, velocity: u8) -> Color32 {
        match self.colors {
            NoteColors::Velocity => velocity_color(velocity),
            NoteColors::Track => self.track,
        }
    }
}

/// What lies on the note area besides the track's own notes.
pub(super) struct Overlays<'a> {
    /// The track's parts: the time outside them is darker
    pub parts: &'a [PartSpan],
    /// Other tracks' notes, faint behind
    pub onion: &'a [OnionNote],
    /// Where the pen would put a note
    pub placing: Option<MidiNote>,
    /// Where the split tool would cut
    pub split_mark: Option<f64>,
}

/// The note area: rows, grid lines, parts, onion skin, notes, and the frames on top.
pub(super) fn note_area(
    ui: &Ui,
    st: &EditorState,
    na: NoteArea,
    pal: &RollPalette,
    tint: NoteTint,
    notes: &[MidiNote],
    over: &Overlays,
) {
    let gp = ui.painter_at(na.view.grid);
    rows_and_lines(&gp, &na.view, pal, na.grid_len);
    parts(&gp, &na.view, pal, tint.track, over.parts);
    own_and_onion_notes(&gp, st, &na.view, pal, tint, notes, over);
    frames(&gp, st, na, tint, over);
}

/// A row for every key, tinted by its octave, and the bar, beat and grid lines.
fn rows_and_lines(gp: &Painter, view: &RollView, pal: &RollPalette, grid_len: f64) {
    let RollView { grid, ppb, scroll, row_h, .. } = *view;
    let view_beats = view.beats();

    for pitch in view.pitches() {
        let y = view.y_of(pitch);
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
        let x = view.x_of(b);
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
}

/// The parts: a little lighter than the time outside them, with their edges.
fn parts(gp: &Painter, view: &RollView, pal: &RollPalette, color: Color32, parts: &[PartSpan]) {
    let grid = view.grid;
    let shade = Color32::from_rgba_unmultiplied(0, 0, 0, pal.outside_alpha);
    let mut from = grid.left();
    let mut spans: Vec<(f32, f32)> = parts.iter().map(|p| (view.x_of(p.start), view.x_of(p.end))).collect();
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
}

/// The onion skin notes behind, then the track's notes.
fn own_and_onion_notes(
    gp: &Painter,
    st: &EditorState,
    view: &RollView,
    pal: &RollPalette,
    tint: NoteTint,
    notes: &[MidiNote],
    over: &Overlays,
) {
    let grid = view.grid;
    let Overlays { parts, onion, .. } = *over;
    for OnionNote { note, color, .. } in onion {
        let r = view.note_rect(note);
        if r.intersects(grid) {
            gp.rect_filled(r, crate::theme::rad(1), color.gamma_multiply(0.4));
            // A full-strength outline keeps them apart from the octave-tinted rows
            gp.rect_stroke(r, crate::theme::rad(1), Stroke::new(1.0_f32, *color), egui::StrokeKind::Inside);
        }
    }
    for (i, n) in notes.iter().enumerate() {
        let r = view.note_rect(n);
        if !r.intersects(grid) {
            continue;
        }
        // Left outside its part (it does not play)
        let inside = !n.home.is_some_and(|(id, was)| {
            (n.start - was).abs() < 1e-9
                && !parts.iter().any(|p| p.id == id && p.contains(n.start))
        });
        let vel_t = n.velocity as f32 / 127.0;
        let base = tint.base(n.velocity);
        let mut fill = match tint.colors {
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
        note_label(gp, r, n.pitch, fill);
        if st.erasing.contains(&i) {
            gp.rect_filled(
                r,
                crate::theme::rad(1),
                Color32::from_rgba_unmultiplied(20, 20, 24, 190),
            );
        }
        // Keyboard focus moved off the selection (Ctrl + arrows)
        if !selected && st.selected.focus() == Some(i) {
            dashed_outline(gp, r.expand(1.0));
        }
    }
}

/// The pitch name at the left end of a note; nothing when the note is too small for it.
fn note_label(gp: &Painter, r: Rect, pitch: u8, fill: Color32) {
    // The height comes out of float positions: a hair under still counts
    if r.height() < NAME_MIN_H - 0.01 {
        return;
    }
    let color = name_color(fill);
    let font = FontId::proportional(r.height().min(NAME_MAX_FONT));
    let galley = gp.layout_no_wrap(pitch_class_name(pitch).to_owned(), font, color);
    // The box of the glyphs themselves (with a little margin around them): the line box has
    // much more room above and below. A capital is lower than the font size, so the height
    // is settled by NAME_MIN_H
    let ink = galley.mesh_bounds;
    if ink.width() + 2.0 * NAME_PAD > r.width() {
        return;
    }
    let pos = Pos2::new(r.left() + NAME_PAD - ink.left(), r.center().y - ink.center().y);
    gp.with_clip_rect(r).galley(pos, galley, color);
}

/// Dark or light text, whichever stands out more from a note of this fill.
pub(super) fn name_color(fill: Color32) -> Color32 {
    let luminance = |c: Color32| {
        let c = egui::Rgba::from(c);
        0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
    };
    let (dark, light) = (Color32::from_rgb(22, 24, 30), Color32::from_rgb(240, 242, 246));
    let l = luminance(fill) + 0.05;
    if l / (luminance(dark) + 0.05) >= (luminance(light) + 0.05) / l {
        dark
    } else {
        light
    }
}

/// On top of the notes: the pen's placement frame, the split line, the selection area
/// (select tool) and a rectangle being dragged.
fn frames(gp: &Painter, st: &EditorState, na: NoteArea, tint: NoteTint, over: &Overlays) {
    let NoteArea { view, ptr, tool, .. } = na;
    let (grid, row_h) = (view.grid, view.row_h);
    if let Some(n) = over.placing {
        gp.rect_stroke(
            view.note_rect(&n),
            crate::theme::rad(1),
            Stroke::new(1.0_f32, tint.base(n.velocity).gamma_multiply(0.7)),
            StrokeKind::Inside,
        );
    }
    if let Some(beat) = over.split_mark {
        gp.vline(view.x_of(beat), grid.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
    }
    let area = st
        .area
        .filter(|_| tool == Tool::Arrow)
        .map(|a| {
            Rect::from_min_max(
                Pos2::new(view.x_of(a.start), view.y_of(a.high)),
                Pos2::new(view.x_of(a.end), view.y_of(a.low) + row_h),
            )
        });
    let rubber = st.rubber.zip(ptr.pos).map(|(o, p)| Rect::from_two_pos(o, p));
    for band in area.into_iter().chain(rubber) {
        let col = if tool == Tool::Eraser {
            Color32::from_rgb(230, 90, 80)
        } else {
            S1Colors::ACCENT()
        };
        gp.rect_filled(band, CornerRadius::ZERO, col.gamma_multiply(0.12));
        gp.rect_stroke(band, CornerRadius::ZERO, Stroke::new(1.0_f32, col), StrokeKind::Inside);
    }
}

/// The piano keys left of the notes.
pub(super) fn keys(ui: &Ui, st: &EditorState, view: &RollView, keys: Rect, pal: &RollPalette) {
    let row_h = view.row_h;
    let kp = ui.painter_at(keys);
    kp.rect_filled(keys, CornerRadius::ZERO, Color32::from_rgb(214, 222, 232));
    for pitch in view.pitches() {
        let y = view.y_of(pitch);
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
}

/// The velocity lane: a stem for every note, and the line or curve being drawn.
pub(super) fn velocity_lane(
    ui: &Ui,
    st: &EditorState,
    view: &RollView,
    lane: Option<Rect>,
    pal: &RollPalette,
    tint: NoteTint,
    notes: &[MidiNote],
) {
    let vel_shown = lane.is_some();
    let vel = lane.unwrap_or(Rect::NOTHING);
    let vp = ui.painter_at(vel);
    vp.rect_filled(vel, CornerRadius::ZERO, pal.lane_bg);
    for (i, n) in notes.iter().enumerate().filter(|_| vel_shown) {
        let x = view.x_of(n.start);
        if x < vel.left() - 4.0 || x > vel.right() + 4.0 {
            continue;
        }
        let h = (vel.height() - 6.0) * n.velocity as f32 / 127.0;
        let top = vel.bottom() - 2.0 - h;
        let base = tint.base(n.velocity);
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
        let y_at = |v: f64| vel.bottom() - 2.0 - (vel.height() - 6.0) * v.clamp(1.0, 127.0) as f32 / 127.0;
        let points: Vec<Pos2> = (0..=24)
            .map(|k| {
                let b = from.0 + (last.0 - from.0) * k as f64 / 24.0;
                Pos2::new(view.x_of(b), y_at(shape.value(*from, *last, b, k)))
            })
            .collect();
        vp.add(egui::Shape::line(points, Stroke::new(1.0_f32, Color32::WHITE)));
    }
}

/// The lane borders: a pixel line in the gap, two pixels in the accent color while
/// hovered or dragged.
pub(super) fn border_lines(painter: &Painter, panes: &Panes, lines: &[(f32, bool)], pal: &RollPalette) {
    let (side, full) = (panes.keys.left(), panes.full);
    for &(gap, hot) in lines {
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
}

/// The ruler: bar numbers, and a bar under it for each part.
pub(super) fn ruler(
    ui: &Ui,
    st: &EditorState,
    view: &RollView,
    ruler: Rect,
    pal: &RollPalette,
    color: Color32,
    parts: &[PartSpan],
) {
    let rp = ui.painter_at(ruler);
    rp.rect_filled(ruler, CornerRadius::ZERO, pal.chrome);
    for p in parts {
        let bar = Rect::from_min_max(
            Pos2::new(view.x_of(p.start), ruler.bottom() - 3.0),
            Pos2::new(view.x_of(p.end) - 1.0, ruler.bottom()),
        );
        let current = st.clip == Some(p.id);
        rp.rect_filled(bar, CornerRadius::ZERO, if current { color } else { color.gamma_multiply(0.55) });
    }
    paint_ruler_numbers(&rp, ruler, 0.0, view.scroll, view.ppb, view.beats());
}

/// The step input's position and the song cursor.
pub(super) fn cursors(painter: &Painter, st: &EditorState, view: &RollView, panes: &Panes, playhead: f64) {
    let Panes { full, ruler, grid, .. } = *panes;
    // Where step input puts the next note
    if let Some(step) = &st.step {
        let x = view.x_of(step.at);
        if x >= grid.left() && x <= grid.right() {
            painter.line_segment(
                [Pos2::new(x, ruler.top()), Pos2::new(x, grid.bottom())],
                Stroke::new(2.0_f32, S1Colors::ACCENT().gamma_multiply(0.8)),
            );
        }
    }

    // Playhead
    let px = view.x_of(playhead);
    if px >= grid.left() && px <= grid.right() {
        let head_col = Color32::from_rgb(236, 238, 242);
        painter.line_segment(
            [Pos2::new(px, ruler.top()), Pos2::new(px, full.bottom())],
            Stroke::new(1.0_f32, head_col),
        );
    }
}
