//! Painting the timeline: the grid, the ruler's numbers and the events.

use super::view::{Snap, View};
use super::{bend_beat, track_color, ArrangeState, CLIP_HEAD_H, LOOP_BAND_H};
use crate::audio::media::AudioPool;
use crate::model::session::{Clip, ClipContent, Session, TrackId, BEATS_PER_BAR};
use crate::model::takes::{pieces, same_material};
use crate::theme::{mix_color, text_on, S1Colors, CARD_R};
use crate::ui::selection::Selection;
use egui::{Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};

pub(crate) fn dashed_outline(p: &Painter, r: Rect) {
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
        r.left_top(),
    ];
    p.extend(Shape::dashed_line(
        &corners,
        Stroke::new(1.0_f32, Color32::WHITE),
        4.0,
        3.0,
    ));
}

/// Bars stronger, beats lighter; zoomed out shows every n-th bar only.
fn paint_grid(p: &Painter, area: Rect, scroll: f64, ppb: f32, view_beats: f64) {
    let bar_px = ppb * BEATS_PER_BAR as f32;
    let first = scroll.floor() as i64;
    let last = (scroll + view_beats).ceil() as i64;
    let bar_every = bar_stride(bar_px, 14.0);
    for b in first..=last {
        let x = area.left() + ((b as f64 - scroll) as f32) * ppb;
        let is_bar = b % BEATS_PER_BAR as i64 == 0;
        let col = if is_bar {
            if (b / BEATS_PER_BAR as i64) % bar_every != 0 {
                continue;
            }
            crate::theme::skin(Color32::from_rgb(38, 52, 70), crate::theme::retro_line(0.8))
        } else if ppb >= 9.0 {
            crate::theme::skin(Color32::from_rgb(25, 35, 49), crate::theme::retro_line(0.4))
        } else {
            continue;
        };
        p.line_segment(
            [Pos2::new(x, area.top()), Pos2::new(x, area.bottom())],
            Stroke::new(1.0_f32, col),
        );
    }
}

fn bar_stride(bar_px: f32, min_px: f32) -> i64 {
    let mut every = 1;
    while (bar_px * every as f32) < min_px && every < 256 {
        every *= 2;
    }
    every
}

pub(crate) fn paint_ruler_numbers(
    p: &Painter,
    ruler: Rect,
    top_inset: f32,
    scroll: f64,
    ppb: f32,
    view_beats: f64,
) {
    let bar_px = ppb * BEATS_PER_BAR as f32;
    let every = bar_stride(bar_px, 34.0);
    let first_bar = (scroll / BEATS_PER_BAR).floor() as i64;
    let last_bar = ((scroll + view_beats) / BEATS_PER_BAR).ceil() as i64;
    for bar in first_bar..=last_bar {
        let x = ruler.left() + ((bar as f64 * BEATS_PER_BAR - scroll) as f32) * ppb;
        if bar % every == 0 {
            p.line_segment(
                [
                    Pos2::new(x, ruler.top() + top_inset),
                    Pos2::new(x, ruler.bottom()),
                ],
                Stroke::new(1.0_f32, S1Colors::TEXT_MUTED()),
            );
            p.text(
                Pos2::new(x + 3.0, ruler.top() + top_inset + 1.0),
                Align2::LEFT_TOP,
                format!("{}", bar + 1),
                FontId::proportional(10.0),
                S1Colors::TEXT_SECONDARY(),
            );
        } else if bar_px >= 8.0 {
            p.line_segment(
                [
                    Pos2::new(x, ruler.bottom() - 4.0),
                    Pos2::new(x, ruler.bottom()),
                ],
                Stroke::new(1.0_f32, S1Colors::TEXT_MUTED()),
            );
        }
    }
}

/// A range selection.
fn paint_range(p: &Painter, area: Rect) {
    p.rect_filled(
        area,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(200, 230, 250, 50),
    );
    p.vline(area.left(), area.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
    p.vline(area.right(), area.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
}

/// Studio One's mark on shared parts.
fn paint_ghost(p: &Painter, c: Pos2, ink: Color32, back: Color32) {
    p.circle_filled(c - Vec2::new(0.0, 0.5), 3.5, ink);
    p.rect_filled(
        Rect::from_min_max(c + Vec2::new(-3.5, -0.5), c + Vec2::new(3.5, 4.5)),
        CornerRadius::ZERO,
        ink,
    );
    for dx in [-1.4, 1.4] {
        p.circle_filled(c + Vec2::new(dx, -1.0), 0.9, back);
    }
    for dx in [-1.75, 1.75] {
        p.circle_filled(c + Vec2::new(dx, 4.7), 1.1, back);
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_clip(
    p: &Painter,
    view: &View,
    r: Rect,
    c: &Clip,
    color: Color32,
    selected: bool,
    pool: &AudioPool,
    bpm: f32,
) {
    let clip_area = view.lanes;
    let base = if c.muted {
        Color32::from_rgb(96, 108, 124)
    } else {
        color
    };
    let body = mix_color(base, S1Colors::BG_DEEP(), 0.58);
    let rounding = crate::theme::rad(2);
    p.rect_filled(r, rounding, body);
    let head = Rect::from_min_max(
        r.min,
        Pos2::new(r.right(), (r.top() + CLIP_HEAD_H).min(r.bottom())),
    );
    p.rect_filled(
        head,
        CornerRadius {
            nw: 2,
            ne: 2,
            sw: 0,
            se: 0,
        },
        base,
    );
    let name_clip = head.shrink2(Vec2::new(3.0, 0.0)).intersect(clip_area);
    p.with_clip_rect(name_clip).text(
        Pos2::new(r.left().max(clip_area.left()) + 4.0, head.center().y),
        Align2::LEFT_CENTER,
        &c.name,
        FontId::proportional(10.0),
        text_on(base),
    );
    if c.shared.is_some() && r.width() > 16.0 {
        paint_ghost(p, Pos2::new(r.right() - 7.0, head.center().y), text_on(base), base);
    }
    // What the event plays through: Melodyne, its own effects
    let through = match (c.melodyne.is_some(), !c.fx.is_empty()) {
        (true, true) => "M FX",
        (true, false) => "M",
        (false, true) => "FX",
        (false, false) => "",
    };
    if !through.is_empty() && r.width() > 24.0 {
        p.with_clip_rect(head.intersect(clip_area)).text(
            Pos2::new(r.right() - 3.0, head.center().y),
            Align2::RIGHT_CENTER,
            through,
            FontId::proportional(9.0),
            text_on(base),
        );
    }

    let content = Rect::from_min_max(
        Pos2::new(r.left(), head.bottom() + 1.0),
        Pos2::new(r.right(), r.bottom() - 1.0),
    );
    let ink = mix_color(base, Color32::WHITE, 0.45);
    let x0 = content.left().max(clip_area.left()).floor() as i32;
    let x1 = content.right().min(clip_area.right()).ceil() as i32;
    match &c.content {
        ClipContent::Audio { path, offset_sec } => {
            if let Some(data) = pool.get(path) {
                let cy = content.center().y;
                let half = content.height() * 0.5 - 1.0;
                let sr = data.sample_rate as f64;
                let to_frame = |b: f64| ((b - c.start) * 60.0 / bpm as f64 + offset_sec) * sr;
                // The waveform shows the event volume
                let gain = 10.0_f32.powf(c.gain_db / 20.0);
                let mut shapes = Vec::with_capacity((x1 - x0).max(0) as usize);
                for x in x0..x1 {
                    let f0 = to_frame(view.beat_at(x as f32));
                    let f1 = to_frame(view.beat_at(x as f32 + 1.0));
                    let (lo, hi) = data.peak_range(f0, f1);
                    if hi - lo < 1e-4 {
                        continue;
                    }
                    let (lo, hi) = ((lo * gain).clamp(-1.0, 1.0), (hi * gain).clamp(-1.0, 1.0));
                    shapes.push(Shape::line_segment(
                        [
                            Pos2::new(x as f32 + 0.5, cy - hi * half),
                            Pos2::new(x as f32 + 0.5, cy - lo * half + 0.5),
                        ],
                        Stroke::new(1.0_f32, ink),
                    ));
                }
                p.extend(shapes);
            } else {
                p.text(
                    content.left_center() + Vec2::new(4.0, 0.0),
                    Align2::LEFT_CENTER,
                    "?",
                    FontId::proportional(11.0),
                    S1Colors::MUTE_RED(),
                );
            }
        }
        ClipContent::Midi { .. } => {
            let notes = c.played_notes();
            // A mark where the pattern starts over
            if let Some(pat) = c.pattern {
                let mut at = c.start + pat.cycle() - pat.offset;
                while at < c.end() - 1e-9 {
                    let x = view.x_of(at);
                    if x >= x0 as f32 && x <= x1 as f32 {
                        p.vline(x, content.y_range(), Stroke::new(1.0_f32, ink.gamma_multiply(0.4)));
                    }
                    at += pat.cycle();
                }
            }
            if !notes.is_empty() {
                let lo = notes.iter().map(|n| n.pitch).min().unwrap_or(60) as f32;
                let hi = notes.iter().map(|n| n.pitch).max().unwrap_or(60) as f32;
                let span = (hi - lo + 1.0).max(12.0);
                let mid = (hi + lo) * 0.5;
                let row = (content.height() - 2.0) / span;
                for n in notes.iter() {
                    let nx0 = view.x_of(c.start + n.start);
                    let nx1 = view.x_of(c.start + (n.start + n.length).min(c.length)).max(nx0 + 1.5);
                    if nx1 < x0 as f32 || nx0 > x1 as f32 {
                        continue;
                    }
                    let y = content.center().y - (n.pitch as f32 - mid) * row;
                    p.rect_filled(
                        Rect::from_min_max(
                            Pos2::new(nx0, y - row.max(2.0) * 0.5),
                            Pos2::new(nx1, y + row.max(2.0) * 0.5),
                        ),
                        CornerRadius::ZERO,
                        ink,
                    );
                }
            }
        }
    }

    paint_fades(&p.with_clip_rect(content.intersect(clip_area)), content, c, view);
    if c.gain_db != 0.0 && r.width() > 52.0 {
        p.with_clip_rect(content.intersect(clip_area)).text(
            Pos2::new(content.left().max(clip_area.left()) + 4.0, content.bottom() - 1.0),
            Align2::LEFT_BOTTOM,
            format!("{:+.1} dB", c.gain_db),
            FontId::proportional(9.0),
            Color32::WHITE,
        );
    }

    p.rect_stroke(
        r,
        rounding,
        if selected {
            Stroke::new(1.5_f32, Color32::WHITE)
        } else {
            Stroke::new(1.0_f32, mix_color(base, Color32::BLACK, 0.35))
        },
        StrokeKind::Inside,
    );
}

/// Fade in and out: a ramp over the start and the end, shaded above it.
fn paint_fades(p: &Painter, content: Rect, c: &Clip, view: &View) {
    let shade = Color32::from_black_alpha(110);
    let line = Stroke::new(1.0_f32, Color32::from_white_alpha(170));
    let ends = [
        (c.fade_in, content.left(), view.x_of(c.start + c.fade_in)),
        (c.fade_out, content.right(), view.x_of(c.end() - c.fade_out)),
    ];
    for (length, edge, to) in ends {
        if length <= 0.0 {
            continue;
        }
        let silent = Pos2::new(edge, content.bottom());
        let full = Pos2::new(to, content.top());
        p.add(Shape::convex_polygon(
            vec![Pos2::new(edge, content.top()), full, silent],
            shade,
            Stroke::NONE,
        ));
        p.line_segment([silent, full], line);
    }
}

/// Rounded top of a card (the bottom meets what is under it)
pub(super) fn top_corners() -> CornerRadius {
    if crate::theme::retro() {
        return CornerRadius::ZERO;
    }
    CornerRadius { nw: CARD_R, ne: CARD_R, sw: 0, se: 0 }
}

pub(super) fn bottom_corners() -> CornerRadius {
    if crate::theme::retro() {
        return CornerRadius::ZERO;
    }
    CornerRadius { nw: 0, ne: 0, sw: CARD_R, se: CARD_R }
}

/// The lanes behind the events: a row for each track, the grid, and the loop range.
pub(super) fn lanes_background(lp: &Painter, session: &Session, view: View, selected: &Selection<TrackId>) {
    let View { lanes, rows, row_h, ppb, scroll, .. } = view;
    for (ri, &ti) in rows.iter().enumerate() {
        let r = Rect::from_min_size(
            Pos2::new(lanes.left(), view.row_top(ri)),
            Vec2::new(lanes.width(), row_h),
        );
        let selected = selected.contains(&session.tracks[ti].id);
        lp.rect_filled(
            r.shrink2(Vec2::new(0.0, 0.5)),
            CornerRadius::ZERO,
            if selected {
                S1Colors::BG_LANE_SELECTED()
            } else {
                crate::theme::skin(Color32::from_rgb(15, 21, 31), crate::theme::mix_color(S1Colors::BG_DEEP(), S1Colors::BG_PANEL(), 0.4))
            },
        );
    }
    paint_grid(lp, lanes, scroll, ppb, view.beats());
    if session.loop_enabled {
        let lr = Rect::from_x_y_ranges(
            view.x_of(session.loop_start)..=view.x_of(session.loop_end),
            lanes.y_range(),
        );
        lp.rect_filled(
            lr,
            CornerRadius::ZERO,
            crate::theme::alpha(S1Colors::ACCENT(), 6),
        );
    }
}

/// The events of every track.
pub(super) fn events(lp: &Painter, session: &Session, st: &ArrangeState, view: View, pool: &AudioPool) {
    let View { lanes, rows, row_h, .. } = view;
    for (ri, &ti) in rows.iter().enumerate() {
        let t = &session.tracks[ti];
        let y0 = view.row_top(ri);
        if y0 > lanes.bottom() || y0 + row_h < lanes.top() {
            continue;
        }
        let col = track_color(t.color);
        for c in &t.clips {
            let r = view.clip_rect(c, y0, row_h);
            if r.right() < lanes.left() || r.left() > lanes.right() {
                continue;
            }
            paint_clip(lp, &view, r, c, col, st.events.contains(&c.id), pool, session.bpm);
        }
    }
}

/// The layers under the tracks: their takes, those now on the track outlined, and the
/// stretch selected on one.
pub(super) fn layers(lp: &Painter, session: &Session, st: &ArrangeState, view: View, pool: &AudioPool) {
    let View { lanes, rows, row_h, layer_h, layers: shown, .. } = view;
    for (ri, &ti) in rows.iter().enumerate() {
        let t = &session.tracks[ti];
        let col = mix_color(track_color(t.color), S1Colors::BG_DEEP(), 0.45);
        for (k, layer) in t.layers.iter().enumerate().take(shown[ri]) {
            let top = view.row_top(ri) + row_h + k as f32 * layer_h;
            if top > lanes.bottom() || top + layer_h < lanes.top() {
                continue;
            }
            let lane = Rect::from_min_size(
                Pos2::new(lanes.left(), top),
                Vec2::new(lanes.width(), layer_h),
            );
            lp.rect_filled(
                lane.shrink2(Vec2::new(0.0, 0.5)),
                CornerRadius::ZERO,
                crate::theme::skin(Color32::from_rgb(12, 17, 26), crate::theme::mix_color(S1Colors::BG_LCD(), S1Colors::BG_DEEP(), 0.5)),
            );
            for c in &layer.clips {
                let r = view.clip_rect(c, top, layer_h);
                if r.right() < lanes.left() || r.left() > lanes.right() {
                    continue;
                }
                paint_clip(lp, &view, r, c, col, false, pool, session.bpm);
            }
            for c in &t.clips {
                let there = pieces(&layer.clips, session.bpm, c.start, c.end());
                let here = pieces(std::slice::from_ref(c), session.bpm, c.start, c.end());
                if same_material(&there, &here) {
                    lp.rect_stroke(
                        view.clip_rect(c, top, layer_h),
                        crate::theme::rad(2),
                        Stroke::new(1.5_f32, S1Colors::ACCENT()),
                        StrokeKind::Inside,
                    );
                }
            }
            let range = st
                .layer_range
                .filter(|g| g.track == t.id && g.layer == layer.id);
            if let Some(g) = range {
                paint_range(
                    lp,
                    Rect::from_x_y_ranges(view.x_of(g.start)..=view.x_of(g.end), lane.y_range()),
                );
            }
        }
    }
}

/// What is selected or about to change: the keyboard focus, the rubber band, the
/// ranges, and the events the eraser is about to remove.
pub(super) fn selection_marks(
    lp: &Painter,
    session: &Session,
    st: &ArrangeState,
    view: View,
    pointer: Option<Pos2>,
) {
    let View { rows, row_h, scroll_y, .. } = view;
    if let Some(focus) = st.events.focus().filter(|f| !st.events.contains(f)) {
        for (ri, &ti) in rows.iter().enumerate() {
            if let Some(c) = session.tracks[ti].clips.iter().find(|c| c.id == focus) {
                dashed_outline(lp, view.clip_rect(c, view.row_top(ri), row_h));
            }
        }
    }
    if let (Some(rubber), Some(p)) = (&st.rubber, pointer) {
        let band = Rect::from_two_pos(Pos2::new(view.x_of(rubber.beat), rubber.y - scroll_y), p);
        lp.rect_filled(
            band,
            CornerRadius::ZERO,
            crate::theme::alpha(S1Colors::ACCENT(), 30),
        );
        lp.rect_stroke(
            band,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, S1Colors::ACCENT()),
            StrokeKind::Inside,
        );
    }

    // Range selection
    for r in &st.ranges {
        if let Some(ri) = rows.iter().position(|&ti| session.tracks[ti].id == r.track) {
            let area = Rect::from_min_max(
                Pos2::new(view.x_of(r.start), view.row_top(ri)),
                Pos2::new(view.x_of(r.end), view.row_top(ri) + row_h),
            );
            paint_range(lp, area);
        }
    }
    // What the eraser is about to remove
    for (ri, &ti) in rows.iter().enumerate() {
        for c in &session.tracks[ti].clips {
            if st.erasing.contains(&c.id) {
                lp.rect_filled(
                    view.clip_rect(c, view.row_top(ri), row_h),
                    crate::theme::rad(2),
                    Color32::from_rgba_unmultiplied(20, 20, 24, 170),
                );
            }
        }
    }
}

/// What the tools show: bend markers (with a flag at the foot of the ones that were
/// moved), the part the pen is drawing, and where the split tool would cut.
pub(super) fn tool_marks(
    lp: &Painter,
    session: &Session,
    st: &ArrangeState,
    view: View,
    snap: Snap,
    split_mark: Option<(usize, f64)>,
) {
    let View { lanes, rows, row_h, .. } = view;
    for (ri, &ti) in rows.iter().enumerate() {
        let (top, bottom) = (view.row_top(ri) + 1.0, view.row_top(ri) + row_h - 1.0);
        if top > lanes.bottom() || bottom < lanes.top() {
            continue;
        }
        for c in &session.tracks[ti].clips {
            let ClipContent::Audio { path, offset_sec } = &c.content else {
                continue;
            };
            for (i, m) in session.bend_markers(path).iter().enumerate() {
                let dragged = st.bend_drag.as_ref().filter(|d| d.index == i && d.path == *path);
                let time = dragged.map_or(m.time, |d| d.time);
                let Some(beat) = bend_beat(c, *offset_sec, time, session.bpm) else {
                    continue;
                };
                let x = view.x_of(beat);
                let ink = crate::theme::skin(Color32::from_rgb(150, 230, 250), crate::theme::mix_color(S1Colors::ACCENT(), Color32::WHITE, 0.4));
                lp.vline(x, top..=bottom, Stroke::new(1.0_f32, ink));
                if (time - m.source).abs() > 1e-4 {
                    let side = if time > m.source { 6.0 } else { -6.0 };
                    lp.add(Shape::convex_polygon(
                        vec![
                            Pos2::new(x, bottom - 8.0),
                            Pos2::new(x + side, bottom - 4.0),
                            Pos2::new(x, bottom),
                        ],
                        ink,
                        Stroke::NONE,
                    ));
                }
            }
        }
    }
    if let Some((track, a, b)) = st.pen_clip {
        if let Some(ri) = rows.iter().position(|&ti| session.tracks[ti].id == track) {
            let (a, b) = (a.min(b), a.max(b).max(a.min(b) + snap.min_len()));
            let r = Rect::from_min_max(
                Pos2::new(view.x_of(a), view.row_top(ri) + 2.0),
                Pos2::new(view.x_of(b), view.row_top(ri) + row_h - 2.0),
            );
            lp.rect_filled(r, crate::theme::rad(2), S1Colors::ACCENT().gamma_multiply(0.25));
            lp.rect_stroke(r, crate::theme::rad(2), Stroke::new(1.5_f32, S1Colors::ACCENT()), StrokeKind::Inside);
        }
    }
    if let Some((ri, beat)) = split_mark {
        let y = view.row_top(ri)..=view.row_top(ri) + row_h;
        lp.vline(view.x_of(beat), y, Stroke::new(1.5_f32, Color32::WHITE));
        lp.vline(view.x_of(beat), lanes.y_range(), Stroke::new(1.0_f32, Color32::from_white_alpha(60)));
    }
}

/// A recording in progress on the armed tracks, from where it began to the song cursor.
pub(super) fn recording(lp: &Painter, session: &Session, view: View, from: f64, playhead: f64) {
    let View { rows, row_h, .. } = view;
    for (ri, &ti) in rows.iter().enumerate() {
        if !session.tracks[ti].arm {
            continue;
        }
        let y0 = view.row_top(ri);
        let r = Rect::from_min_max(
            Pos2::new(view.x_of(from), y0 + 2.0),
            Pos2::new(view.x_of(playhead).max(view.x_of(from) + 2.0), y0 + row_h - 2.0),
        );
        lp.rect_filled(
            r,
            crate::theme::rad(2),
            Color32::from_rgba_unmultiplied(226, 52, 52, 60),
        );
        lp.rect_stroke(
            r,
            crate::theme::rad(2),
            Stroke::new(1.0_f32, S1Colors::ARM_RED()),
            StrokeKind::Inside,
        );
    }
}

/// The ruler: the loop range on its top band (red with autopunch) and the bar numbers.
pub(super) fn ruler(rp: &Painter, session: &Session, view: View, ruler: Rect) {
    let View { ppb, scroll, .. } = view;
    rp.rect_filled(ruler, top_corners(), S1Colors::BG_HEADER());
    let band = Rect::from_min_max(
        ruler.min,
        Pos2::new(ruler.right(), ruler.top() + LOOP_BAND_H),
    );
    rp.rect_filled(band, top_corners(), S1Colors::BG_LCD());
    let lr = Rect::from_x_y_ranges(
        view.x_of(session.loop_start)..=view.x_of(session.loop_end),
        band.y_range(),
    );
    // With autopunch the range is where recording happens: red
    let punch = session.record.autopunch;
    if session.loop_enabled {
        rp.rect_filled(
            lr.shrink2(Vec2::new(0.0, 1.0)),
            crate::theme::rad(1),
            if punch {
                S1Colors::ARM_RED()
            } else {
                S1Colors::ACCENT()
            },
        );
    } else {
        rp.rect_stroke(
            lr.shrink2(Vec2::new(0.0, 1.5)),
            crate::theme::rad(1),
            Stroke::new(
                1.0_f32,
                if punch {
                    S1Colors::ARM_RED()
                } else {
                    S1Colors::TEXT_MUTED()
                },
            ),
            StrokeKind::Inside,
        );
    }
    paint_ruler_numbers(rp, ruler, LOOP_BAND_H, scroll, ppb, view.beats());
    rp.line_segment(
        [ruler.left_bottom(), ruler.right_bottom()],
        Stroke::new(1.0_f32, S1Colors::BORDER_DARK()),
    );
}

/// The song cursor: a line over the lanes and a triangle on the ruler.
pub(super) fn playhead(lp: &Painter, rp: &Painter, view: View, ruler: Rect, playhead: f64) {
    let View { lanes, .. } = view;
    let px = view.x_of(playhead);
    if px >= lanes.left() && px <= lanes.right() {
        let head_col = Color32::from_rgb(236, 238, 242);
        lp.line_segment(
            [Pos2::new(px, lanes.top()), Pos2::new(px, lanes.bottom())],
            Stroke::new(1.0_f32, head_col),
        );
        rp.add(Shape::convex_polygon(
            vec![
                Pos2::new(px - 5.0, ruler.bottom() - 8.0),
                Pos2::new(px + 5.0, ruler.bottom() - 8.0),
                Pos2::new(px, ruler.bottom()),
            ],
            head_col,
            Stroke::NONE,
        ));
    }
}

/// Where a drop would land: the track (or the space below the tracks) a plugin is
/// dragged over at `plugin_at`, and the lanes while a file hovers over the window.
pub(super) fn drop_targets(
    painter: &Painter,
    view: View,
    full: Rect,
    below: Rect,
    plugin_at: Option<Pos2>,
    file_hover: bool,
) {
    let lanes = view.lanes;
    if let Some(p) = plugin_at.filter(|p| full.contains(*p) && p.y > lanes.top()) {
        let r = match view.row_at(p.y) {
            Some(ri) => Rect::from_min_size(
                Pos2::new(full.left(), view.row_top(ri)),
                Vec2::new(full.width(), view.row_h),
            ),
            None => below,
        };
        painter.rect_stroke(
            r.shrink(1.0),
            crate::theme::rad(2),
            Stroke::new(1.5_f32, S1Colors::ACCENT()),
            StrokeKind::Inside,
        );
    }
    if file_hover {
        painter.rect_stroke(
            lanes.shrink(1.0),
            crate::theme::rad(2),
            Stroke::new(2.0_f32, S1Colors::ACCENT()),
            StrokeKind::Inside,
        );
    }
}
