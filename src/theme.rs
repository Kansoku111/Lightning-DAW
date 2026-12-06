use egui::{
    Color32, CornerRadius, FontId, Margin, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Style,
    Ui, Vec2, Visuals,
};

/// Studio One 6/7 inspired color palette
pub struct S1Colors;

impl S1Colors {
    pub const BG_DEEP: Color32 = Color32::from_rgb(22, 24, 29);
    pub const BG_LCD: Color32 = Color32::from_rgb(17, 19, 24);
    pub const BG_PANEL: Color32 = Color32::from_rgb(32, 35, 42);
    pub const BG_STRIP: Color32 = Color32::from_rgb(41, 45, 53);
    pub const BG_STRIP_SELECTED: Color32 = Color32::from_rgb(51, 57, 68);
    pub const BG_SLOT: Color32 = Color32::from_rgb(28, 31, 38);
    pub const BG_SLOT_ACTIVE: Color32 = Color32::from_rgb(38, 55, 74);
    pub const BG_HEADER: Color32 = Color32::from_rgb(27, 30, 36);

    pub const BORDER: Color32 = Color32::from_rgb(56, 62, 74);
    pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(34, 38, 46);
    pub const BORDER_DARK: Color32 = Color32::from_rgb(18, 20, 24);

    pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(228, 233, 240);
    pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 164, 178);
    pub const TEXT_MUTED: Color32 = Color32::from_rgb(104, 113, 128);

    pub const ACCENT_BLUE: Color32 = Color32::from_rgb(45, 146, 235);
    pub const ACCENT_CYAN: Color32 = Color32::from_rgb(46, 186, 214);
    pub const SEND_FILL: Color32 = Color32::from_rgb(42, 134, 178);
    pub const MUTE_RED: Color32 = Color32::from_rgb(214, 72, 72);
    pub const SOLO_YELLOW: Color32 = Color32::from_rgb(235, 186, 48);
    pub const MONITOR_BLUE: Color32 = Color32::from_rgb(45, 146, 235);
    pub const ARM_RED: Color32 = Color32::from_rgb(224, 58, 58);
    pub const SYNCROOM_GREEN: Color32 = Color32::from_rgb(42, 198, 128);

    pub const METER_GREEN: Color32 = Color32::from_rgb(52, 204, 118);
    pub const METER_YELLOW: Color32 = Color32::from_rgb(236, 194, 50);
    pub const METER_RED: Color32 = Color32::from_rgb(235, 64, 64);
}

/// Studio One style track color swatch palette (12 colors)
pub const S1_TRACK_PALETTE: [[u8; 3]; 12] = [
    [45, 146, 235],  // S1 Blue
    [46, 186, 214],  // Cyan
    [42, 198, 128],  // SYNCROOM Emerald
    [118, 196, 68],  // Lime
    [235, 186, 48],  // Amber
    [235, 126, 48],  // Orange
    [224, 74, 74],   // Crimson
    [214, 82, 148],  // Magenta
    [156, 108, 224], // Violet
    [104, 124, 218], // Indigo
    [130, 148, 168], // Slate
    [186, 164, 120], // Warm Sand
];

pub fn apply_studio_one_theme(ctx: &egui::Context) {
    let mut style = Style::default();
    let mut visuals = Visuals::dark();

    visuals.window_fill = S1Colors::BG_PANEL;
    visuals.panel_fill = S1Colors::BG_PANEL;
    visuals.faint_bg_color = S1Colors::BG_DEEP;
    visuals.extreme_bg_color = S1Colors::BG_LCD;
    visuals.code_bg_color = S1Colors::BG_SLOT;

    visuals.widgets.noninteractive.bg_fill = S1Colors::BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, S1Colors::BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, S1Colors::TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(2);

    visuals.widgets.inactive.bg_fill = S1Colors::BG_SLOT;
    visuals.widgets.inactive.weak_bg_fill = S1Colors::BG_SLOT;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, S1Colors::BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, S1Colors::TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(2);

    visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 59, 71);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(52, 59, 71);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, S1Colors::ACCENT_BLUE);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(2);

    visuals.widgets.active.bg_fill = S1Colors::ACCENT_BLUE;
    visuals.widgets.active.weak_bg_fill = S1Colors::ACCENT_BLUE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(2);

    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(45, 146, 235, 65);
    visuals.selection.stroke = Stroke::new(1.0_f32, S1Colors::ACCENT_BLUE);

    visuals.window_stroke = Stroke::new(1.0_f32, S1Colors::BORDER);
    visuals.window_corner_radius = CornerRadius::same(4);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(5.0, 4.0);
    style.spacing.button_padding = Vec2::new(6.0, 3.0);
    style.spacing.window_margin = Margin::same(8);

    ctx.set_style(style);
}

/// Non-linear mixer fader curve matching Studio One:
/// 0 dB sits at ~75% height, +10 dB at 100%, -12 dB at ~48%, -60 dB at 0%.
pub fn fader_db_to_norm(db: f32) -> f32 {
    let clamped = db.clamp(-60.0, 10.0);
    if clamped >= 0.0 {
        0.75 + (clamped / 10.0) * 0.25
    } else {
        let t = ((clamped + 60.0) / 60.0).clamp(0.0, 1.0);
        0.75 * t.powf(1.85)
    }
}

pub fn fader_norm_to_db(norm: f32) -> f32 {
    let n = norm.clamp(0.0, 1.0);
    if n >= 0.75 {
        ((n - 0.75) / 0.25) * 10.0
    } else {
        let t = (n / 0.75).clamp(0.0, 1.0).powf(1.0 / 1.85);
        t * 60.0 - 60.0
    }
}

/// Studio One style compact toggle button (M, S, Monitor, Arm, Power, etc.)
pub fn s1_toggle_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    active_color: Color32,
    size: Vec2,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let bg = if active {
            active_color
        } else if response.hovered() {
            Color32::from_rgb(58, 65, 78)
        } else {
            Color32::from_rgb(35, 39, 47)
        };
        let border = if active {
            Color32::from_rgba_unmultiplied(255, 255, 255, 45)
        } else {
            S1Colors::BORDER_DARK
        };
        let fg = if active {
            if active_color == S1Colors::SOLO_YELLOW {
                Color32::from_rgb(20, 22, 26)
            } else {
                Color32::WHITE
            }
        } else {
            S1Colors::TEXT_SECONDARY
        };
        ui.painter().rect(
            rect,
            CornerRadius::same(2),
            bg,
            Stroke::new(1.0_f32, border),
            StrokeKind::Inside,
        );
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.0),
            fg,
        );
    }
    response
}

/// Studio One style underline-accent tab button (used in Browser & Bottom Bar)
pub fn s1_tab_button(ui: &mut Ui, label: &str, active: bool, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let bg = if active {
            S1Colors::BG_STRIP_SELECTED
        } else if resp.hovered() {
            Color32::from_rgb(44, 49, 58)
        } else {
            S1Colors::BG_HEADER
        };
        painter.rect(
            rect,
            CornerRadius::same(2),
            bg,
            Stroke::new(1.0_f32, S1Colors::BORDER_DARK),
            StrokeKind::Inside,
        );
        if active {
            let line = Rect::from_min_max(
                Pos2::new(rect.left() + 2.0, rect.bottom() - 2.5),
                Pos2::new(rect.right() - 2.0, rect.bottom() - 0.5),
            );
            painter.rect_filled(line, CornerRadius::ZERO, S1Colors::ACCENT_BLUE);
        }
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.5),
            if active {
                Color32::WHITE
            } else {
                S1Colors::TEXT_SECONDARY
            },
        );
    }
    resp
}

/// Studio One style horizontal Send bar: the entire slot is a cyan level bar you drag left/right.
/// Returns `(level_changed, toggle_enabled_clicked, toggle_pre_clicked, remove_clicked)`.
pub fn s1_send_bar(
    ui: &mut Ui,
    bus_name: &str,
    level_db: &mut f32,
    enabled: bool,
    pre_fader: bool,
) -> (bool, bool, bool, bool) {
    let width = ui.available_width();
    let h = 20.0;
    let mut level_changed = false;
    let mut toggle_en = false;
    let mut toggle_pre = false;
    let mut remove = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 1.0;

        if s1_toggle_button(ui, "●", enabled, S1Colors::ACCENT_CYAN, Vec2::new(14.0, h))
            .on_hover_text("センド ON/OFF")
            .clicked()
        {
            toggle_en = true;
        }

        let bar_w = (width - 46.0).max(36.0);
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(bar_w, h), Sense::click_and_drag());
        if resp.double_clicked() {
            *level_db = 0.0;
            level_changed = true;
        } else if resp.dragged() {
            let fine = if ui.input(|i| i.modifiers.shift) {
                0.25
            } else {
                1.0
            };
            let delta = (resp.drag_delta().x / bar_w.max(1.0)) * 66.0 * fine;
            *level_db = (*level_db + delta).clamp(-60.0, 6.0);
            level_changed = true;
        }

        if ui.is_rect_visible(rect) {
            let p = ui.painter().with_clip_rect(rect);
            p.rect(
                rect,
                CornerRadius::same(2),
                S1Colors::BG_LCD,
                Stroke::new(1.0_f32, S1Colors::BORDER_DARK),
                StrokeKind::Inside,
            );
            let norm = ((*level_db + 60.0) / 66.0).clamp(0.0, 1.0);
            let fill_w = (rect.width() - 2.0) * norm;
            if fill_w > 0.5 {
                let fill_color = if enabled {
                    if pre_fader {
                        Color32::from_rgb(176, 138, 38)
                    } else {
                        S1Colors::SEND_FILL
                    }
                } else {
                    Color32::from_rgb(54, 58, 66)
                };
                p.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
                        Pos2::new(rect.left() + 1.0 + fill_w, rect.bottom() - 1.0),
                    ),
                    CornerRadius::same(1),
                    fill_color,
                );
            }
            p.text(
                Pos2::new(rect.left() + 4.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                bus_name,
                FontId::proportional(9.5),
                if enabled {
                    Color32::WHITE
                } else {
                    S1Colors::TEXT_MUTED
                },
            );
        }
        resp.on_hover_text(format!(
            "{}: {:+.1} dB\n左右ドラッグで調整 / ダブルクリックで 0 dB / Shift で微調整",
            bus_name, *level_db
        ));

        if s1_toggle_button(
            ui,
            "P",
            pre_fader,
            S1Colors::SOLO_YELLOW,
            Vec2::new(14.0, h),
        )
        .on_hover_text(if pre_fader {
            "Pre-Fader (ON)"
        } else {
            "Post-Fader (クリックでPre-Faderへ)"
        })
        .clicked()
        {
            toggle_pre = true;
        }

        if s1_toggle_button(ui, "×", false, S1Colors::MUTE_RED, Vec2::new(14.0, h)).clicked() {
            remove = true;
        }
    });

    (level_changed, toggle_en, toggle_pre, remove)
}

/// Studio One style vertical channel fader with dB scale markings, metallic cap,
/// non-linear mixer taper, Shift fine-drag, scroll wheel, and double-click 0 dB reset.
pub fn s1_vertical_fader(
    ui: &mut Ui,
    volume_db: &mut f32,
    height: f32,
    show_scale: bool,
) -> Response {
    let scale_w = if show_scale { 20.0 } else { 0.0 };
    let fader_w = 32.0;
    let total_w = scale_w + fader_w;
    let (full_rect, mut response) =
        ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click_and_drag());

    let fader_rect = Rect::from_min_max(
        Pos2::new(full_rect.left() + scale_w, full_rect.top()),
        full_rect.right_bottom(),
    );

    if response.double_clicked() {
        *volume_db = 0.0;
        response.mark_changed();
    } else if response.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) {
            0.25
        } else {
            1.0
        };
        let cur_norm = fader_db_to_norm(*volume_db);
        let travel = (height - 24.0).max(1.0);
        let delta_norm = (-response.drag_delta().y / travel) * fine;
        *volume_db = fader_norm_to_db((cur_norm + delta_norm).clamp(0.0, 1.0));
        response.mark_changed();
    } else if response.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        if scroll.abs() > 0.1 {
            let step = if scroll > 0.0 { 0.5 } else { -0.5 };
            *volume_db = (*volume_db + step).clamp(-60.0, 10.0);
            response.mark_changed();
        }
    }

    if ui.is_rect_visible(full_rect) {
        let painter = ui.painter();
        let groove_x = fader_rect.center().x;
        let top = fader_rect.top() + 12.0;
        let bottom = fader_rect.bottom() - 12.0;

        let groove_rect = Rect::from_min_max(
            Pos2::new(groove_x - 2.5, top),
            Pos2::new(groove_x + 2.5, bottom),
        );
        painter.rect(
            groove_rect,
            CornerRadius::same(1),
            S1Colors::BG_LCD,
            Stroke::new(1.0_f32, Color32::from_rgb(12, 14, 18)),
            StrokeKind::Inside,
        );

        let ticks: &[(f32, &str, bool)] = &[
            (10.0, "+10", false),
            (5.0, "+5", false),
            (0.0, "0", true),
            (-5.0, "-5", false),
            (-10.0, "-10", false),
            (-20.0, "-20", false),
            (-40.0, "-40", false),
            (-60.0, "-∞", false),
        ];
        for &(db, label, is_unity) in ticks {
            let y = egui::lerp(bottom..=top, fader_db_to_norm(db));
            let tick_color = if is_unity {
                S1Colors::ACCENT_BLUE
            } else {
                Color32::from_rgb(70, 77, 90)
            };
            painter.line_segment(
                [Pos2::new(fader_rect.left() + 1.0, y), Pos2::new(groove_x - 4.0, y)],
                Stroke::new(if is_unity { 1.5_f32 } else { 1.0_f32 }, tick_color),
            );
            painter.line_segment(
                [Pos2::new(groove_x + 4.0, y), Pos2::new(fader_rect.right() - 1.0, y)],
                Stroke::new(if is_unity { 1.5_f32 } else { 1.0_f32 }, tick_color),
            );
            if show_scale {
                painter.text(
                    Pos2::new(fader_rect.left() - 2.0, y),
                    egui::Align2::RIGHT_CENTER,
                    label,
                    FontId::proportional(8.0),
                    if is_unity {
                        S1Colors::ACCENT_BLUE
                    } else {
                        S1Colors::TEXT_MUTED
                    },
                );
            }
        }

        let norm = fader_db_to_norm(*volume_db);
        let cap_y = egui::lerp(bottom..=top, norm);
        let cap_rect = Rect::from_center_size(Pos2::new(groove_x, cap_y), Vec2::new(22.0, 22.0));

        painter.rect_filled(
            cap_rect.translate(Vec2::new(0.0, 2.0)),
            CornerRadius::same(2),
            Color32::from_rgba_unmultiplied(0, 0, 0, 110),
        );

        let top_half = Rect::from_min_max(cap_rect.left_top(), Pos2::new(cap_rect.right(), cap_y));
        let bot_half =
            Rect::from_min_max(Pos2::new(cap_rect.left(), cap_y), cap_rect.right_bottom());
        let (hi, lo) = if response.dragged() || response.hovered() {
            (
                Color32::from_rgb(122, 134, 152),
                Color32::from_rgb(88, 98, 114),
            )
        } else {
            (
                Color32::from_rgb(98, 108, 124),
                Color32::from_rgb(70, 78, 92),
            )
        };
        painter.rect_filled(top_half, CornerRadius::same(2), hi);
        painter.rect_filled(bot_half, CornerRadius::same(2), lo);
        painter.rect_stroke(
            cap_rect,
            CornerRadius::same(2),
            Stroke::new(1.0_f32, Color32::from_rgb(154, 166, 184)),
            StrokeKind::Inside,
        );
        painter.line_segment(
            [
                Pos2::new(cap_rect.left() + 2.0, cap_y),
                Pos2::new(cap_rect.right() - 2.0, cap_y),
            ],
            Stroke::new(2.0_f32, Color32::WHITE),
        );
    }

    response
}

/// Studio One style stereo peak meter (logarithmic dBFS: -60..0 dB) with peak-hold line & clip LED.
pub fn s1_stereo_meter_with_hold(
    ui: &mut Ui,
    peak_l: f32,
    peak_r: f32,
    hold_l: f32,
    hold_r: f32,
    height: f32,
    wide: bool,
) {
    let width = if wide { 22.0 } else { 15.0 };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();
    painter.rect(
        rect,
        CornerRadius::same(1),
        S1Colors::BG_LCD,
        Stroke::new(1.0_f32, S1Colors::BORDER_DARK),
        StrokeKind::Inside,
    );

    let to_norm = |peak: f32| -> f32 {
        if peak <= 1e-4 {
            0.0
        } else {
            let db = 20.0 * peak.log10();
            ((db + 60.0) / 60.0).clamp(0.0, 1.0)
        }
    };

    let clip_h = 5.0;
    let meter_top = rect.top() + clip_h + 2.0;
    let meter_bottom = rect.bottom() - 1.0;
    let meter_h = (meter_bottom - meter_top).max(1.0);
    let bar_w = if wide { 8.0 } else { 5.0 };

    let draw_ch = |x: f32, peak: f32, hold: f32| {
        let clip_rect = Rect::from_min_max(
            Pos2::new(x, rect.top() + 1.0),
            Pos2::new(x + bar_w, rect.top() + 1.0 + clip_h),
        );
        painter.rect_filled(
            clip_rect,
            CornerRadius::ZERO,
            if hold >= 0.98 {
                S1Colors::METER_RED
            } else {
                Color32::from_rgb(38, 22, 24)
            },
        );

        let norm = to_norm(peak);
        let filled_h = meter_h * norm;
        if filled_h > 0.5 {
            let green_top = meter_bottom - meter_h * norm.min(0.76);
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(x, green_top), Pos2::new(x + bar_w, meter_bottom)),
                CornerRadius::ZERO,
                S1Colors::METER_GREEN,
            );
            if norm > 0.76 {
                let yellow_top = meter_bottom - meter_h * norm.min(0.93);
                painter.rect_filled(
                    Rect::from_min_max(Pos2::new(x, yellow_top), Pos2::new(x + bar_w, green_top)),
                    CornerRadius::ZERO,
                    S1Colors::METER_YELLOW,
                );
            }
            if norm > 0.93 {
                let red_top = meter_bottom - filled_h;
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(x, red_top),
                        Pos2::new(x + bar_w, meter_bottom - meter_h * 0.93),
                    ),
                    CornerRadius::ZERO,
                    S1Colors::METER_RED,
                );
            }
        }

        let hold_norm = to_norm(hold);
        if hold_norm > 0.02 {
            let hy = meter_bottom - meter_h * hold_norm;
            painter.line_segment(
                [Pos2::new(x, hy), Pos2::new(x + bar_w, hy)],
                Stroke::new(
                    1.5_f32,
                    if hold >= 0.98 {
                        S1Colors::METER_RED
                    } else {
                        Color32::from_rgb(220, 232, 244)
                    },
                ),
            );
        }
    };

    let gap = if wide { 3.0 } else { 2.0 };
    draw_ch(rect.left() + 1.5, peak_l, hold_l);
    draw_ch(rect.left() + 1.5 + bar_w + gap, peak_r, hold_r);
}
