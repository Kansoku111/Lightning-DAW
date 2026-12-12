//! Painting the timeline: the grid, the ruler's numbers and the events.

use super::CLIP_HEAD_H;
use crate::audio::media::AudioPool;
use crate::model::session::{Clip, ClipContent, BEATS_PER_BAR};
use crate::theme::{mix_color, text_on, S1Colors, CARD_R};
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

pub(super) fn clip_rect(c: &Clip, row_y: f32, row_h: f32, x_of: &impl Fn(f64) -> f32) -> Rect {
    Rect::from_min_max(
        Pos2::new(x_of(c.start), row_y + 2.0),
        Pos2::new(x_of(c.end()).max(x_of(c.start) + 4.0), row_y + row_h - 2.0),
    )
}

/// Bars stronger, beats lighter; zoomed out shows every n-th bar only.
pub(super) fn paint_grid(p: &Painter, area: Rect, scroll: f64, ppb: f32, view_beats: f64) {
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

pub(super) fn bar_stride(bar_px: f32, min_px: f32) -> i64 {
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
pub(super) fn paint_range(p: &Painter, area: Rect) {
    p.rect_filled(
        area,
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(200, 230, 250, 50),
    );
    p.vline(area.left(), area.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
    p.vline(area.right(), area.y_range(), Stroke::new(1.0_f32, Color32::WHITE));
}

/// Studio One's mark on shared parts.
pub(super) fn paint_ghost(p: &Painter, c: Pos2, ink: Color32, back: Color32) {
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
pub(super) fn paint_clip(
    p: &Painter,
    r: Rect,
    clip_area: Rect,
    c: &Clip,
    color: Color32,
    selected: bool,
    pool: &AudioPool,
    bpm: f32,
    x_of: &impl Fn(f64) -> f32,
    beat_at: &impl Fn(f32) -> f64,
) {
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
                    let f0 = to_frame(beat_at(x as f32));
                    let f1 = to_frame(beat_at(x as f32 + 1.0));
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
                    let x = x_of(at);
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
                    let nx0 = x_of(c.start + n.start);
                    let nx1 = x_of(c.start + (n.start + n.length).min(c.length)).max(nx0 + 1.5);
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

    paint_fades(&p.with_clip_rect(content.intersect(clip_area)), content, c, x_of);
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
pub(super) fn paint_fades(p: &Painter, content: Rect, c: &Clip, x_of: &impl Fn(f64) -> f32) {
    let shade = Color32::from_black_alpha(110);
    let line = Stroke::new(1.0_f32, Color32::from_white_alpha(170));
    let ends = [
        (c.fade_in, content.left(), x_of(c.start + c.fade_in)),
        (c.fade_out, content.right(), x_of(c.end() - c.fade_out)),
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
