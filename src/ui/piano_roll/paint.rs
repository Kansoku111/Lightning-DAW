//! Painting the editor: the note area, the keys, the lanes' chrome, the ruler and the cursors.

use super::view::{NoteArea, Panes, RollView};
use super::{is_black, note_name, pitch_class_name, EditorState, OnionNote, RollPalette, VelStroke, LANE_GAP};
use crate::model::session::{MidiNote, BEATS_PER_BAR};
use crate::model::track_notes::PartSpan;
use crate::theme::{mix_color, octave_tint, velocity_color, NoteColors, S1Colors};
use crate::ui::arrange::{dashed_outline, paint_ruler_numbers};
use crate::ui::Tool;
use egui::emath::GuiRounding;
use egui::{Align2, Color32, CornerRadius, FontId, Mesh, Painter, Pos2, Rect, Stroke, StrokeKind, Ui, Vec2};

/// The least height of a note that has its name written in it, px
const NAME_MIN_H: f32 = 8.0;
/// The largest font of the names in the notes
const NAME_MAX_FONT: f32 = 11.0;
/// The size a name is set in when the note is too narrow for it at full size
const NAME_NARROW_FONT: f32 = 9.0;
/// Px kept free left and right of a name, inside the note
const NAME_PAD: f32 = 2.5;
/// The smallest note that gets bevel edges and a shadow, px
const BEVEL_MIN_W: f32 = 6.0;
const BEVEL_MIN_H: f32 = 7.0;
/// How dark the shadow under a note is
const SHADOW_ALPHA: u8 = 90;

/// How the notes are colored: by their velocity, or in the track's color.
pub(super) struct NoteTint {
    colors: NoteColors,
    track: Color32,
    selected: Vec<bool>,
}

impl NoteTint {
    pub(super) fn new(st: &EditorState, track: Color32, count: usize) -> Self {
        // Share a membership mask between the notes and both passes of the
        // velocity lane. Searching the selection per stem is quadratic on Select All.
        let mut selected = Vec::new();
        if !st.selected.is_empty() {
            selected.resize(count, false);
            for &i in st.selected.iter() {
                if let Some(mark) = selected.get_mut(i) {
                    *mark = true;
                }
            }
        }
        Self { colors: st.note_colors, track, selected }
    }

    /// The base color of a note. The track's color is made darker the softer the note is;
    /// the velocity colors carry the velocity in their hue and are all about as light.
    fn base(&self, velocity: u8) -> Color32 {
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
    tint: &NoteTint,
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
    tint: &NoteTint,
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
    // All shadows first, so none of them falls on top of a neighboring note
    for r in notes.iter().map(|n| view.note_rect(n)).filter(|r| r.intersects(grid)) {
        note_shadow(gp, r);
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
        let selected = tint.selected.get(i).copied().unwrap_or(false);
        if selected {
            fill = mix_color(fill, Color32::WHITE, 0.35);
        }
        let outline = if selected { Color32::WHITE } else { mix_color(fill, Color32::BLACK, 0.45) };
        note_body(gp, r, fill, outline);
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

/// Whether a note is large enough to be raised off the roll; a smaller one stays flat, the
/// edges and the shadow would crowd it out.
fn is_raised(r: Rect) -> bool {
    // The size comes out of float positions: a hair under still counts
    r.width() >= BEVEL_MIN_W - 0.01 && r.height() >= BEVEL_MIN_H - 0.01
}

/// The faint shadow under a raised note, 1 px down and to the right.
fn note_shadow(gp: &Painter, r: Rect) {
    if is_raised(r) {
        gp.rect_filled(r.translate(Vec2::splat(1.0)), crate::theme::rad(1), Color32::from_black_alpha(SHADOW_ALPHA));
    }
}

/// A note's fill and outline; a raised one is a little lighter at the top than at the bottom,
/// with a lit edge at the top and left and a shaded one at the bottom and right.
fn note_body(gp: &Painter, r: Rect, fill: Color32, outline: Color32) {
    let z = CornerRadius::ZERO;
    // The gradient's mesh is not snapped to pixels by egui, so the whole note is snapped here
    let raised = is_raised(r);
    let r = if raised { r.round_to_pixels(gp.pixels_per_point()) } else { r };
    gp.rect_filled(r, crate::theme::rad(1), fill);
    if raised {
        let inner = r.shrink(1.0);
        let mut mesh = Mesh::default();
        let (top, bottom) = (mix_color(fill, Color32::WHITE, 0.08), mix_color(fill, Color32::BLACK, 0.08));
        for (pos, color) in [
            (inner.left_top(), top),
            (inner.right_top(), top),
            (inner.right_bottom(), bottom),
            (inner.left_bottom(), bottom),
        ] {
            mesh.colored_vertex(pos, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        gp.add(mesh);

        let edge = |min: Pos2, max: Pos2, color: Color32| {
            gp.rect_filled(Rect::from_min_max(min, max), z, color);
        };
        // Top, then left
        edge(inner.min, Pos2::new(inner.right() - 1.0, inner.top() + 1.0), mix_color(fill, Color32::WHITE, 0.4));
        edge(
            Pos2::new(inner.left(), inner.top() + 1.0),
            Pos2::new(inner.left() + 1.0, inner.bottom() - 1.0),
            mix_color(fill, Color32::WHITE, 0.2),
        );
        // Bottom, then right
        let shade = mix_color(fill, Color32::BLACK, 0.25);
        edge(Pos2::new(inner.left(), inner.bottom() - 1.0), inner.max, shade);
        edge(Pos2::new(inner.right() - 1.0, inner.top()), Pos2::new(inner.right(), inner.bottom() - 1.0), shade);
    }
    gp.rect_stroke(r, crate::theme::rad(1), Stroke::new(1.0_f32, outline), StrokeKind::Inside);
}

/// The pitch name at the left end of a note; nothing when the note is too small for it.
fn note_label(gp: &Painter, r: Rect, pitch: u8, fill: Color32) {
    // The height comes out of float positions: a hair under still counts
    if r.height() < NAME_MIN_H - 0.01 {
        return;
    }
    let color = name_color(fill);
    let full = r.height().min(NAME_MAX_FONT);
    // The box of the glyphs themselves (with a little margin around them): the line box has
    // much more room above and below. A capital is lower than the font size, so the height
    // is settled by NAME_MIN_H
    let fitting = [full, full.min(NAME_NARROW_FONT)].into_iter().find_map(|size| {
        let font = FontId::proportional(size);
        let galley = gp.layout_no_wrap(pitch_class_name(pitch).to_owned(), font, color);
        let ink = galley.mesh_bounds;
        (ink.width() + 2.0 * NAME_PAD <= r.width()).then_some((galley, ink))
    });
    let Some((galley, ink)) = fitting else {
        return;
    };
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
fn frames(gp: &Painter, st: &EditorState, na: NoteArea, tint: &NoteTint, over: &Overlays) {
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
    tint: &NoteTint,
    notes: &[MidiNote],
) {
    let Some(vel) = lane else {
        return;
    };
    let vp = ui.painter_at(vel);
    vp.rect_filled(vel, CornerRadius::ZERO, pal.lane_bg);
    let has_sel = !tint.selected.is_empty();
    let span = (vel.height() - 6.0).max(1.0);
    let draw_stem = |n: &MidiNote, selected: bool| {
        let x = view.x_of(n.start);
        if x < vel.left() - 4.0 || x > vel.right() + 4.0 {
            return;
        }
        let h = span * n.velocity as f32 / 127.0;
        let top = vel.bottom() - 2.0 - h;
        let base = tint.base(n.velocity);
        let (col, width, radius) = if has_sel && !selected {
            (mix_color(base, pal.lane_bg, 0.65), 1.5_f32, 1.8_f32)
        } else if selected {
            (mix_color(base, Color32::WHITE, 0.3), 2.0_f32, 3.0_f32)
        } else {
            (base, 2.0_f32, 2.5_f32)
        };
        let cx = x + 1.0;
        vp.line_segment(
            [Pos2::new(cx, vel.bottom() - 2.0), Pos2::new(cx, top)],
            Stroke::new(width, col),
        );
        vp.circle_filled(Pos2::new(cx, top), radius, col);
        if selected {
            vp.circle_stroke(Pos2::new(cx, top), radius, Stroke::new(0.8_f32, Color32::WHITE));
        }
    };
    if has_sel {
        for (i, n) in notes.iter().enumerate() {
            if !tint.selected[i] {
                draw_stem(n, false);
            }
        }
        for (i, n) in notes.iter().enumerate() {
            if tint.selected[i] {
                draw_stem(n, true);
            }
        }
    } else {
        for n in notes {
            draw_stem(n, false);
        }
    }
    if let Some(VelStroke { from, last, line: Some(shape), .. }) = &st.vel_drag {
        let y_at = |v: f64| vel.bottom() - 2.0 - span * v.clamp(1.0, 127.0) as f32 / 127.0;
        let points: Vec<Pos2> = (0..=24)
            .map(|k| {
                let b = from.0 + (last.0 - from.0) * k as f64 / 24.0;
                Pos2::new(view.x_of(b), y_at(shape.value(*from, *last, b, k)))
            })
            .collect();
        vp.add(egui::Shape::line(points, Stroke::new(1.0_f32, Color32::WHITE)));
    }
    // Live velocity value while dragging or hovering over the lane
    let shown = st.vel_drag.as_ref().map(|s| s.last.1.round().clamp(1.0, 127.0) as u8).or_else(|| {
        let p = ui.input(|i| i.pointer.hover_pos())?;
        vel.contains(p).then(|| {
            (((vel.bottom() - 2.0 - p.y) / span).clamp(0.0, 1.0) * 127.0)
                .round()
                .max(1.0) as u8
        })
    });
    if let Some(v) = shown {
        vp.text(
            vel.left_top() + Vec2::new(4.0, 2.0),
            Align2::LEFT_TOP,
            v.to_string(),
            FontId::monospace(9.5),
            pal.text_dim,
        );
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
