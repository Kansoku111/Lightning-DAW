// The fader curve is also the height of volume automation
use crate::model::automation::{fader_db_to_norm, fader_norm_to_db};
use egui::{
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak,
    Margin, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Style, TextStyle, Ui,
    Vec2, Visuals,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, OnceLock};

/// The colors of the current skin, read as `S1Colors::ACCENT()`
pub struct S1Colors;

macro_rules! palette {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {
        /// One skin's colors
        #[allow(non_snake_case)]
        pub struct Palette { $($(#[$doc])* pub $name: Color32,)* }

        #[allow(non_snake_case)]
        impl S1Colors {
            $($(#[$doc])* #[inline] pub fn $name() -> Color32 { palette().$name })*
        }
    };
}

palette! {
    /// Behind the panels: the gaps between the cards
    BG_APP,
    BG_DEEP,
    BG_LCD,
    BG_PANEL,
    BG_STRIP,
    BG_STRIP_SELECTED,
    /// Arrange lane behind a selected track
    BG_LANE_SELECTED,
    BG_SLOT,
    BG_SLOT_HOVER,
    BG_HEADER,
    BG_BUTTON,
    BG_BUTTON_HOVER,
    BORDER_SUBTLE,
    BORDER_DARK,
    /// Outline of every card, rack and button
    FRAME,
    TEXT_PRIMARY,
    TEXT_SECONDARY,
    TEXT_MUTED,
    ACCENT,
    SEND_FILL,
    SEND_FILL_PRE,
    MUTE_RED,
    SOLO_YELLOW,
    MONITOR,
    ARM_RED,
    PLAY_GREEN,
    INSTRUMENT_VIOLET,
    METER_GREEN,
    METER_YELLOW,
    METER_RED,
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

/// Navy and cyan
const MODERN: Palette = Palette {
    BG_APP: rgb(9, 12, 18),
    BG_DEEP: rgb(13, 18, 27),
    BG_LCD: rgb(7, 10, 16),
    BG_PANEL: rgb(16, 22, 33),
    BG_STRIP: rgb(19, 27, 40),
    BG_STRIP_SELECTED: rgb(22, 42, 58),
    BG_LANE_SELECTED: rgb(17, 31, 45),
    BG_SLOT: rgb(25, 34, 49),
    BG_SLOT_HOVER: rgb(35, 48, 68),
    BG_HEADER: rgb(14, 20, 30),
    BG_BUTTON: rgb(20, 29, 43),
    BG_BUTTON_HOVER: rgb(34, 47, 66),
    BORDER_SUBTLE: rgb(40, 55, 76),
    BORDER_DARK: rgb(5, 7, 11),
    FRAME: rgb(56, 80, 108),
    TEXT_PRIMARY: rgb(224, 234, 244),
    TEXT_SECONDARY: rgb(150, 170, 192),
    TEXT_MUTED: rgb(100, 118, 140),
    ACCENT: rgb(70, 206, 240),
    SEND_FILL: rgb(60, 176, 214),
    SEND_FILL_PRE: rgb(166, 128, 236),
    MUTE_RED: rgb(232, 84, 92),
    SOLO_YELLOW: rgb(238, 210, 70),
    MONITOR: rgb(70, 206, 240),
    ARM_RED: rgb(240, 70, 78),
    PLAY_GREEN: rgb(90, 214, 120),
    INSTRUMENT_VIOLET: rgb(172, 124, 240),
    METER_GREEN: rgb(64, 200, 170),
    METER_YELLOW: rgb(236, 204, 64),
    METER_RED: rgb(240, 70, 78),
};

/// Retro game: indigo windows with white pixel borders and a gold cursor
const INDIGO: Palette = Palette {
    BG_APP: rgb(6, 4, 18),
    BG_DEEP: rgb(14, 12, 38),
    BG_LCD: rgb(0, 0, 0),
    BG_PANEL: rgb(22, 20, 62),
    BG_STRIP: rgb(30, 28, 80),
    BG_STRIP_SELECTED: rgb(56, 46, 124),
    BG_LANE_SELECTED: rgb(30, 26, 74),
    BG_SLOT: rgb(12, 10, 36),
    BG_SLOT_HOVER: rgb(48, 42, 118),
    BG_HEADER: rgb(18, 16, 50),
    BG_BUTTON: rgb(42, 40, 104),
    BG_BUTTON_HOVER: rgb(70, 64, 156),
    BORDER_SUBTLE: rgb(72, 68, 150),
    BORDER_DARK: rgb(0, 0, 0),
    FRAME: rgb(220, 222, 244),
    TEXT_PRIMARY: rgb(252, 252, 252),
    TEXT_SECONDARY: rgb(184, 188, 236),
    TEXT_MUTED: rgb(124, 122, 188),
    ACCENT: rgb(255, 214, 0),
    SEND_FILL: rgb(88, 216, 84),
    SEND_FILL_PRE: rgb(248, 120, 200),
    MUTE_RED: rgb(248, 72, 24),
    SOLO_YELLOW: rgb(255, 214, 0),
    MONITOR: rgb(60, 188, 252),
    ARM_RED: rgb(232, 16, 80),
    PLAY_GREEN: rgb(88, 216, 84),
    INSTRUMENT_VIOLET: rgb(184, 120, 248),
    METER_GREEN: rgb(88, 216, 84),
    METER_YELLOW: rgb(255, 214, 0),
    METER_RED: rgb(248, 56, 0),
};

/// Green handheld LCD
const HANDHELD: Palette = Palette {
    BG_APP: rgb(12, 36, 12),
    BG_DEEP: rgb(20, 52, 20),
    BG_LCD: rgb(8, 26, 8),
    BG_PANEL: rgb(28, 66, 28),
    BG_STRIP: rgb(36, 80, 32),
    BG_STRIP_SELECTED: rgb(62, 112, 30),
    BG_LANE_SELECTED: rgb(32, 72, 28),
    BG_SLOT: rgb(16, 44, 16),
    BG_SLOT_HOVER: rgb(56, 104, 40),
    BG_HEADER: rgb(22, 58, 22),
    BG_BUTTON: rgb(48, 98, 48),
    BG_BUTTON_HOVER: rgb(80, 130, 40),
    BORDER_SUBTLE: rgb(64, 112, 48),
    BORDER_DARK: rgb(4, 16, 4),
    FRAME: rgb(155, 188, 15),
    TEXT_PRIMARY: rgb(208, 234, 128),
    TEXT_SECONDARY: rgb(155, 188, 15),
    TEXT_MUTED: rgb(108, 140, 40),
    ACCENT: rgb(226, 250, 150),
    SEND_FILL: rgb(139, 172, 15),
    SEND_FILL_PRE: rgb(196, 214, 90),
    MUTE_RED: rgb(232, 120, 60),
    SOLO_YELLOW: rgb(240, 222, 80),
    MONITOR: rgb(120, 222, 200),
    ARM_RED: rgb(240, 84, 60),
    PLAY_GREEN: rgb(170, 210, 30),
    INSTRUMENT_VIOLET: rgb(176, 204, 96),
    METER_GREEN: rgb(139, 172, 15),
    METER_YELLOW: rgb(222, 240, 100),
    METER_RED: rgb(240, 90, 60),
};

/// Neon arcade cabinet on black
const ARCADE: Palette = Palette {
    BG_APP: rgb(0, 0, 0),
    BG_DEEP: rgb(8, 4, 16),
    BG_LCD: rgb(0, 0, 0),
    BG_PANEL: rgb(14, 8, 28),
    BG_STRIP: rgb(20, 12, 40),
    BG_STRIP_SELECTED: rgb(52, 16, 72),
    BG_LANE_SELECTED: rgb(30, 10, 48),
    BG_SLOT: rgb(6, 4, 14),
    BG_SLOT_HOVER: rgb(50, 24, 80),
    BG_HEADER: rgb(12, 6, 24),
    BG_BUTTON: rgb(32, 18, 60),
    BG_BUTTON_HOVER: rgb(62, 30, 104),
    BORDER_SUBTLE: rgb(76, 42, 128),
    BORDER_DARK: rgb(0, 0, 0),
    FRAME: rgb(0, 236, 255),
    TEXT_PRIMARY: rgb(255, 255, 255),
    TEXT_SECONDARY: rgb(120, 230, 255),
    TEXT_MUTED: rgb(134, 104, 196),
    ACCENT: rgb(255, 46, 204),
    SEND_FILL: rgb(0, 240, 160),
    SEND_FILL_PRE: rgb(255, 140, 0),
    MUTE_RED: rgb(255, 64, 64),
    SOLO_YELLOW: rgb(255, 240, 0),
    MONITOR: rgb(0, 200, 255),
    ARM_RED: rgb(255, 30, 90),
    PLAY_GREEN: rgb(60, 255, 120),
    INSTRUMENT_VIOLET: rgb(200, 100, 255),
    METER_GREEN: rgb(0, 255, 120),
    METER_YELLOW: rgb(255, 240, 0),
    METER_RED: rgb(255, 40, 40),
};

/// Amber monochrome terminal
const AMBER: Palette = Palette {
    BG_APP: rgb(10, 6, 0),
    BG_DEEP: rgb(18, 10, 0),
    BG_LCD: rgb(4, 2, 0),
    BG_PANEL: rgb(26, 15, 2),
    BG_STRIP: rgb(34, 20, 4),
    BG_STRIP_SELECTED: rgb(72, 42, 6),
    BG_LANE_SELECTED: rgb(40, 22, 4),
    BG_SLOT: rgb(14, 8, 0),
    BG_SLOT_HOVER: rgb(70, 42, 8),
    BG_HEADER: rgb(20, 12, 2),
    BG_BUTTON: rgb(50, 30, 4),
    BG_BUTTON_HOVER: rgb(92, 56, 10),
    BORDER_SUBTLE: rgb(104, 62, 12),
    BORDER_DARK: rgb(0, 0, 0),
    FRAME: rgb(255, 176, 0),
    TEXT_PRIMARY: rgb(255, 206, 84),
    TEXT_SECONDARY: rgb(222, 150, 30),
    TEXT_MUTED: rgb(150, 96, 20),
    ACCENT: rgb(255, 238, 176),
    SEND_FILL: rgb(255, 176, 0),
    SEND_FILL_PRE: rgb(255, 120, 40),
    MUTE_RED: rgb(255, 90, 40),
    SOLO_YELLOW: rgb(255, 230, 120),
    MONITOR: rgb(255, 200, 90),
    ARM_RED: rgb(255, 70, 30),
    PLAY_GREEN: rgb(255, 190, 40),
    INSTRUMENT_VIOLET: rgb(232, 160, 80),
    METER_GREEN: rgb(255, 176, 0),
    METER_YELLOW: rgb(255, 222, 100),
    METER_RED: rgb(255, 80, 30),
};

/// 16-color home computer: blue screen, white text, bright primaries
const BASIC: Palette = Palette {
    BG_APP: rgb(0, 0, 96),
    BG_DEEP: rgb(0, 0, 136),
    BG_LCD: rgb(0, 0, 56),
    BG_PANEL: rgb(0, 0, 170),
    BG_STRIP: rgb(16, 16, 190),
    BG_STRIP_SELECTED: rgb(0, 110, 170),
    BG_LANE_SELECTED: rgb(20, 20, 186),
    BG_SLOT: rgb(0, 0, 110),
    BG_SLOT_HOVER: rgb(40, 40, 220),
    BG_HEADER: rgb(0, 0, 150),
    BG_BUTTON: rgb(40, 40, 200),
    BG_BUTTON_HOVER: rgb(80, 80, 240),
    BORDER_SUBTLE: rgb(85, 85, 255),
    BORDER_DARK: rgb(0, 0, 0),
    FRAME: rgb(255, 255, 255),
    TEXT_PRIMARY: rgb(255, 255, 255),
    TEXT_SECONDARY: rgb(85, 255, 255),
    TEXT_MUTED: rgb(170, 170, 255),
    ACCENT: rgb(255, 255, 85),
    SEND_FILL: rgb(85, 255, 85),
    SEND_FILL_PRE: rgb(255, 85, 255),
    MUTE_RED: rgb(255, 85, 85),
    SOLO_YELLOW: rgb(255, 255, 85),
    MONITOR: rgb(85, 255, 255),
    ARM_RED: rgb(255, 85, 85),
    PLAY_GREEN: rgb(85, 255, 85),
    INSTRUMENT_VIOLET: rgb(255, 85, 255),
    METER_GREEN: rgb(85, 255, 85),
    METER_YELLOW: rgb(255, 255, 85),
    METER_RED: rgb(255, 85, 85),
};

/// The look of the whole app
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skin {
    #[default]
    Navy,
    Indigo,
    Handheld,
    Arcade,
    Amber,
    Basic,
}

impl Skin {
    pub const ALL: [Skin; 6] = [
        Skin::Navy,
        Skin::Indigo,
        Skin::Handheld,
        Skin::Arcade,
        Skin::Amber,
        Skin::Basic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Skin::Navy => "ネイビー",
            Skin::Indigo => "レトロ：紫紺",
            Skin::Handheld => "レトロ：液晶グリーン",
            Skin::Arcade => "レトロ：アーケード",
            Skin::Amber => "レトロ：アンバー",
            Skin::Basic => "レトロ：ブルースクリーン",
        }
    }

    fn colors(self) -> &'static Palette {
        match self {
            Skin::Navy => &MODERN,
            Skin::Indigo => &INDIGO,
            Skin::Handheld => &HANDHELD,
            Skin::Arcade => &ARCADE,
            Skin::Amber => &AMBER,
            Skin::Basic => &BASIC,
        }
    }
}

static SKIN: AtomicU8 = AtomicU8::new(0);

pub fn current_skin() -> Skin {
    Skin::ALL[SKIN.load(Ordering::Relaxed) as usize % Skin::ALL.len()]
}

/// A retro game skin is on
pub fn retro() -> bool {
    current_skin() != Skin::Navy
}

/// CRT scanlines over the whole window
pub fn scanlines() -> bool {
    matches!(current_skin(), Skin::Arcade | Skin::Amber)
}

fn palette() -> &'static Palette {
    current_skin().colors()
}

/// A color that differs between the skins
pub fn skin(modern: Color32, retro_color: Color32) -> Color32 {
    if retro() {
        retro_color
    } else {
        modern
    }
}

/// A line on the dark retro background: 0 = background, 1 = the subtle border
pub fn retro_line(t: f32) -> Color32 {
    mix_color(S1Colors::BG_DEEP(), S1Colors::BORDER_SUBTLE(), t)
}

/// `c` with its alpha replaced
pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Corner radius; the retro skin is all square pixels
pub fn rad(n: u8) -> CornerRadius {
    if retro() {
        CornerRadius::ZERO
    } else {
        CornerRadius::same(n)
    }
}

/// Outline of a card drawn by a Frame
pub fn card_stroke() -> Stroke {
    Stroke::new(if retro() { 2.0_f32 } else { 1.0 }, S1Colors::FRAME())
}

/// Outline of a small field inside a card
pub fn field_stroke() -> Stroke {
    Stroke::new(
        1.0_f32,
        if retro() { S1Colors::BORDER_SUBTLE() } else { S1Colors::FRAME() },
    )
}

/// Corner radius of the panels (cards) and the gap between them
pub const CARD_R: u8 = 6;
pub const CARD_GAP: f32 = 6.0;

/// Studio One style track color swatch palette (12 colors)
pub const S1_TRACK_PALETTE: [[u8; 3]; 12] = [
    [61, 150, 226],  // Blue
    [46, 186, 214],  // Cyan
    [42, 190, 124],  // Emerald
    [118, 196, 68],  // Lime
    [235, 190, 52],  // Amber
    [235, 126, 48],  // Orange
    [224, 74, 74],   // Crimson
    [214, 82, 148],  // Magenta
    [156, 108, 224], // Violet
    [104, 124, 218], // Indigo
    [130, 148, 168], // Slate
    [186, 164, 120], // Sand
];

/// Switches the skin (fonts included).
pub fn set_skin(ctx: &egui::Context, skin: Skin) {
    let index = Skin::ALL.iter().position(|s| *s == skin).unwrap_or(0);
    SKIN.store(index as u8, Ordering::Relaxed);
    install_fonts(ctx);
    apply_studio_one_theme(ctx);
}

/// Japanese system font, plus the pixel font for the retro skin.
fn install_fonts(ctx: &egui::Context) {
    static JP: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let jp = JP.get_or_init(|| {
        #[cfg(windows)]
        let candidates = [
            r"C:\Windows\Fonts\YuGothM.ttc",
            r"C:\Windows\Fonts\meiryo.ttc",
            r"C:\Windows\Fonts\msgothic.ttc",
        ];
        #[cfg(not(windows))]
        let candidates: [&str; 0] = [];
        candidates.iter().find_map(|p| std::fs::read(p).ok())
    });

    let mut fonts = FontDefinitions::default();
    let mut fallbacks = Vec::new();
    if let Some(bytes) = jp {
        fonts
            .font_data
            .insert("jp_font".to_owned(), Arc::new(FontData::from_owned(bytes.clone())));
        fallbacks.push("jp_font".to_owned());
    }
    if retro() {
        let dot = FontData::from_static(include_bytes!("../assets/fonts/DotGothic16-Regular.ttf"))
            .tweak(FontTweak {
                scale: 1.08,
                ..Default::default()
            });
        fonts.font_data.insert("dot".to_owned(), Arc::new(dot));
    }
    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        if let Some(fam) = fonts.families.get_mut(&family) {
            if retro() {
                fam.insert(0, "dot".to_owned());
            }
            fam.extend(fallbacks.iter().cloned());
        }
    }
    ctx.set_fonts(fonts);
}

pub fn apply_studio_one_theme(ctx: &egui::Context) {
    // Always dark: without this egui follows the OS theme and mixes in light widgets.
    ctx.set_theme(egui::Theme::Dark);
    // Dark title bar too
    ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));

    let mut style = Style::default();
    let mut visuals = Visuals::dark();
    let retro = retro();

    visuals.window_fill = S1Colors::BG_PANEL();
    // Also the clear color: what shows between the cards
    visuals.panel_fill = S1Colors::BG_APP();
    visuals.faint_bg_color = S1Colors::BG_DEEP();
    visuals.extreme_bg_color = S1Colors::BG_LCD();
    visuals.code_bg_color = S1Colors::BG_LCD();

    let r = rad(4);
    let active_fg = if retro { text_on(S1Colors::ACCENT()) } else { Color32::WHITE };
    let w = &mut visuals.widgets;
    w.noninteractive.bg_fill = S1Colors::BG_PANEL();
    w.noninteractive.bg_stroke = Stroke::new(1.0_f32, S1Colors::BORDER_SUBTLE());
    w.noninteractive.fg_stroke = Stroke::new(1.0_f32, S1Colors::TEXT_PRIMARY());
    w.noninteractive.corner_radius = r;

    w.inactive.bg_fill = S1Colors::BG_SLOT();
    w.inactive.weak_bg_fill = S1Colors::BG_SLOT();
    w.inactive.bg_stroke = Stroke::NONE;
    w.inactive.fg_stroke = Stroke::new(1.0_f32, S1Colors::TEXT_PRIMARY());
    w.inactive.corner_radius = r;

    w.hovered.bg_fill = S1Colors::BG_SLOT_HOVER();
    w.hovered.weak_bg_fill = S1Colors::BG_SLOT_HOVER();
    w.hovered.bg_stroke = if retro {
        Stroke::new(1.0_f32, S1Colors::ACCENT())
    } else {
        Stroke::NONE
    };
    w.hovered.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    w.hovered.corner_radius = r;
    w.hovered.expansion = 0.0;

    w.active.bg_fill = S1Colors::ACCENT();
    w.active.weak_bg_fill = S1Colors::ACCENT();
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.0_f32, active_fg);
    w.active.corner_radius = r;
    w.active.expansion = 0.0;

    w.open.bg_fill = S1Colors::BG_SLOT_HOVER();
    w.open.weak_bg_fill = S1Colors::BG_SLOT_HOVER();
    w.open.bg_stroke = Stroke::NONE;
    w.open.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    w.open.corner_radius = r;

    visuals.selection.bg_fill = skin(
        rgb(22, 86, 116),
        mix_color(S1Colors::BG_PANEL(), S1Colors::ACCENT(), 0.45),
    );
    visuals.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);

    visuals.window_stroke = card_stroke();
    visuals.window_corner_radius = rad(CARD_R);
    visuals.menu_corner_radius = rad(5);
    if retro {
        // Hard drop shadows, no blur
        let hard = egui::Shadow {
            offset: [4, 4],
            blur: 0,
            spread: 0,
            color: Color32::BLACK,
        };
        visuals.window_shadow = hard;
        visuals.popup_shadow = hard;
    }

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(5.0, 4.0);
    style.spacing.button_padding = Vec2::new(6.0, 2.0);
    style.spacing.window_margin = Margin::same(8);
    style.spacing.indent = 12.0;
    style.interaction.selectable_labels = false;

    for (text_style, font) in style.text_styles.iter_mut() {
        font.size = match text_style {
            TextStyle::Small => 9.5,
            TextStyle::Heading => 14.0,
            TextStyle::Monospace => 11.0,
            _ => 11.5,
        };
    }

    ctx.all_styles_mut(move |s| *s = style.clone());
}

/// Linear blend from `a` (t = 0) to `b` (t = 1).
pub fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(ch(a.r(), b.r()), ch(a.g(), b.g()), ch(a.b(), b.b()))
}

/// Readable text color (dark or white) on top of a saturated fill.
pub fn text_on(fill: Color32) -> Color32 {
    let lum = 0.299 * fill.r() as f32 + 0.587 * fill.g() as f32 + 0.114 * fill.b() as f32;
    if lum > 150.0 {
        Color32::from_rgb(18, 20, 24)
    } else {
        Color32::WHITE
    }
}

/// Frameless look for menu buttons / drag values placed on a bar.
pub fn flat_widgets(ui: &mut Ui) {
    let w = &mut ui.visuals_mut().widgets;
    w.inactive.weak_bg_fill = Color32::TRANSPARENT;
    w.inactive.bg_fill = Color32::TRANSPARENT;
}


/// Card outline. A lit card (the selected one) glows in the accent color.
pub fn s1_frame(p: &Painter, rect: Rect, r: CornerRadius, lit: bool) {
    if retro() {
        retro_frame(p, rect, lit);
    } else if lit {
        p.rect_stroke(
            rect,
            r,
            Stroke::new(5.0_f32, S1Colors::ACCENT().gamma_multiply(0.16)),
            StrokeKind::Inside,
        );
        p.rect_stroke(rect, r, Stroke::new(1.5_f32, S1Colors::ACCENT()), StrokeKind::Inside);
    } else {
        p.rect_stroke(rect, r, Stroke::new(1.0_f32, S1Colors::FRAME()), StrokeKind::Inside);
    }
}

/// Pixel window border: black rim around a light 2px line. Small fields get a thin rim.
fn retro_frame(p: &Painter, rect: Rect, lit: bool) {
    let z = CornerRadius::ZERO;
    if rect.height() < 24.0 {
        let line = if lit { S1Colors::ACCENT() } else { S1Colors::BORDER_SUBTLE() };
        p.rect_stroke(rect, z, Stroke::new(1.0_f32, line), StrokeKind::Inside);
        return;
    }
    let line = if lit { S1Colors::ACCENT() } else { S1Colors::FRAME() };
    p.rect_stroke(rect, z, Stroke::new(1.0_f32, Color32::BLACK), StrokeKind::Inside);
    p.rect_stroke(rect.shrink(1.0), z, Stroke::new(2.0_f32, line), StrokeKind::Inside);
    if lit {
        // Cursor notches in the corners
        for (c, dx, dy) in [
            (rect.left_top(), 1.0, 1.0),
            (rect.right_top(), -1.0, 1.0),
            (rect.left_bottom(), 1.0, -1.0),
            (rect.right_bottom(), -1.0, -1.0),
        ] {
            p.rect_filled(
                Rect::from_two_pos(c, c + Vec2::new(6.0 * dx, 6.0 * dy)),
                z,
                S1Colors::ACCENT(),
            );
        }
    }
}

/// Fill, outline and glyph color of a pill button
fn button_colors(active: bool, active_color: Color32, hovered: bool) -> (Color32, Color32, Color32) {
    if retro() {
        return if active {
            (active_color, Color32::BLACK, text_on(active_color))
        } else if hovered {
            (S1Colors::BG_BUTTON_HOVER(), Color32::BLACK, Color32::WHITE)
        } else {
            (S1Colors::BG_BUTTON(), Color32::BLACK, S1Colors::TEXT_SECONDARY())
        };
    }
    if active {
        (
            mix_color(S1Colors::BG_BUTTON(), active_color, 0.32),
            active_color,
            mix_color(active_color, Color32::WHITE, 0.45),
        )
    } else if hovered {
        (S1Colors::BG_BUTTON_HOVER(), S1Colors::TEXT_SECONDARY(), Color32::WHITE)
    } else {
        (S1Colors::BG_BUTTON(), S1Colors::FRAME(), S1Colors::TEXT_SECONDARY())
    }
}

fn paint_button(p: &Painter, rect: Rect, bg: Color32, line: Color32) {
    if retro() {
        bevel_box(p, rect, bg);
        return;
    }
    let r = CornerRadius::same((rect.height() * 0.5).min(9.0) as u8);
    p.rect_filled(rect, r, bg);
    p.rect_stroke(rect, r, Stroke::new(1.0_f32, line), StrokeKind::Inside);
}

/// Raised pixel block: black outline, light top-left edge, dark bottom-right edge.
fn bevel_box(p: &Painter, rect: Rect, fill: Color32) {
    let z = CornerRadius::ZERO;
    p.rect_filled(rect, z, Color32::BLACK);
    let inner = rect.shrink(1.0);
    p.rect_filled(inner, z, mix_color(fill, Color32::BLACK, 0.45));
    p.rect_filled(
        Rect::from_min_max(inner.min, inner.max - Vec2::splat(1.0)),
        z,
        mix_color(fill, Color32::WHITE, 0.35),
    );
    p.rect_filled(
        Rect::from_min_max(inner.min + Vec2::splat(1.0), inner.max - Vec2::splat(1.0)),
        z,
        fill,
    );
}

/// Studio One style compact toggle button (M, S, ...)
pub fn s1_toggle_button(
    ui: &mut Ui,
    label: &str,
    active: bool,
    active_color: Color32,
    size: Vec2,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (bg, line, fg) = button_colors(active, active_color, response.hovered());
        paint_button(ui.painter(), rect, bg, line);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(10.5),
            fg,
        );
    }
    response
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum S1Icon {
    Power,
    Record,
    Monitor,
    Metronome,
    Play,
    Stop,
    ToStart,
    Loop,
    /// Snap (Studio One's magnet)
    Magnet,
    /// Instrument editor
    Keyboard,
    /// Autoscroll (follow the playhead)
    Follow,
    /// Ripple Edit: what follows closes up
    Ripple,
    // Mouse tools
    Pointer,
    RangeTool,
    Knife,
    Eraser,
    Bend,
    /// The piano roll's pen (Domino)
    Pencil,
    /// The piano roll's event list
    List,
}

/// Same as the toggle button but with a painted glyph (no font dependency).
pub fn s1_icon_button(
    ui: &mut Ui,
    icon: S1Icon,
    active: bool,
    active_color: Color32,
    size: Vec2,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let (bg, line, fg) = button_colors(active, active_color, response.hovered());
        paint_button(ui.painter(), rect, bg, line);
        paint_icon(ui.painter(), icon, rect.center(), fg);
    }
    response
}

fn paint_icon(p: &Painter, icon: S1Icon, c: Pos2, col: Color32) {
    let stroke = Stroke::new(1.4_f32, col);
    match icon {
        S1Icon::Record => {
            p.circle_filled(c, 4.0, col);
        }
        S1Icon::Power => {
            let r = 4.5_f32;
            let pts: Vec<Pos2> = (0..=18)
                .map(|i| {
                    let a = (40.0 + 280.0 * i as f32 / 18.0).to_radians();
                    Pos2::new(c.x + r * a.sin(), c.y + 0.5 - r * a.cos())
                })
                .collect();
            p.add(Shape::line(pts, stroke));
            p.line_segment([Pos2::new(c.x, c.y - 5.5), Pos2::new(c.x, c.y - 0.5)], stroke);
        }
        S1Icon::Monitor => {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(c.x - 5.5, c.y - 2.0), Pos2::new(c.x - 2.5, c.y + 2.0)),
                CornerRadius::ZERO,
                col,
            );
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 3.5, c.y),
                    Pos2::new(c.x + 0.5, c.y - 5.0),
                    Pos2::new(c.x + 0.5, c.y + 5.0),
                ],
                col,
                Stroke::NONE,
            ));
            let pts: Vec<Pos2> = (0..=8)
                .map(|i| {
                    let a = (-50.0 + 100.0 * i as f32 / 8.0).to_radians();
                    Pos2::new(c.x + 1.0 + 4.5 * a.cos(), c.y + 4.5 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, stroke));
        }
        S1Icon::Metronome => {
            p.add(Shape::closed_line(
                vec![
                    Pos2::new(c.x - 4.5, c.y + 5.5),
                    Pos2::new(c.x + 4.5, c.y + 5.5),
                    Pos2::new(c.x + 2.0, c.y - 5.5),
                    Pos2::new(c.x - 2.0, c.y - 5.5),
                ],
                stroke,
            ));
            p.line_segment([Pos2::new(c.x, c.y + 3.0), Pos2::new(c.x + 3.5, c.y - 4.0)], stroke);
        }
        S1Icon::Magnet => {
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    let a = (180.0 * i as f32 / 12.0).to_radians();
                    Pos2::new(c.x - 4.0 * a.cos(), c.y + 1.0 + 4.0 * a.sin())
                })
                .collect();
            p.add(Shape::line(pts, Stroke::new(2.2_f32, col)));
            for x in [c.x - 4.0, c.x + 4.0] {
                p.line_segment(
                    [Pos2::new(x, c.y - 3.0), Pos2::new(x, c.y + 1.0)],
                    Stroke::new(2.2_f32, col),
                );
                p.rect_filled(
                    Rect::from_center_size(Pos2::new(x, c.y - 4.5), Vec2::new(2.2, 2.0)),
                    CornerRadius::ZERO,
                    col,
                );
            }
        }
        S1Icon::Keyboard => {
            let body = Rect::from_center_size(c, Vec2::new(12.0, 9.0));
            p.rect_stroke(body, rad(1), stroke, StrokeKind::Inside);
            for dx in [-2.0, 2.0] {
                p.line_segment(
                    [Pos2::new(c.x + dx, body.top()), Pos2::new(c.x + dx, body.bottom())],
                    Stroke::new(1.0_f32, col),
                );
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(c.x + dx - 1.2, body.top()),
                        Vec2::new(2.4, 5.0),
                    ),
                    CornerRadius::ZERO,
                    col,
                );
            }
        }
        S1Icon::Follow => {
            p.line_segment([Pos2::new(c.x - 1.5, c.y - 5.5), Pos2::new(c.x - 1.5, c.y + 5.5)], stroke);
            p.line_segment([Pos2::new(c.x - 6.0, c.y), Pos2::new(c.x + 5.5, c.y)], stroke);
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x + 6.0, c.y),
                    Pos2::new(c.x + 2.5, c.y - 3.0),
                    Pos2::new(c.x + 2.5, c.y + 3.0),
                ],
                col,
                Stroke::NONE,
            ));
        }
        S1Icon::Ripple => {
            p.line_segment([Pos2::new(c.x - 6.0, c.y - 5.0), Pos2::new(c.x - 6.0, c.y + 5.0)], stroke);
            p.line_segment([Pos2::new(c.x - 2.0, c.y), Pos2::new(c.x + 1.0, c.y)], stroke);
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 4.5, c.y),
                    Pos2::new(c.x - 1.5, c.y - 3.0),
                    Pos2::new(c.x - 1.5, c.y + 3.0),
                ],
                col,
                Stroke::NONE,
            ));
            p.rect_filled(
                Rect::from_min_max(Pos2::new(c.x + 2.0, c.y - 4.0), Pos2::new(c.x + 6.5, c.y + 4.0)),
                CornerRadius::ZERO,
                col,
            );
        }
        S1Icon::Pointer => {
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 3.5, c.y - 6.0),
                    Pos2::new(c.x + 4.5, c.y + 2.0),
                    Pos2::new(c.x - 3.5, c.y + 3.5),
                ],
                col,
                Stroke::NONE,
            ));
            p.line_segment(
                [Pos2::new(c.x - 0.5, c.y + 1.5), Pos2::new(c.x + 2.0, c.y + 6.0)],
                Stroke::new(2.0_f32, col),
            );
        }
        S1Icon::RangeTool => {
            p.rect_filled(
                Rect::from_center_size(c, Vec2::new(9.0, 8.0)),
                CornerRadius::ZERO,
                col.gamma_multiply(0.4),
            );
            for x in [c.x - 5.0, c.x + 5.0] {
                p.line_segment([Pos2::new(x, c.y - 6.0), Pos2::new(x, c.y + 6.0)], stroke);
            }
        }
        // A marker with room to be pushed either way
        S1Icon::Bend => {
            p.line_segment([Pos2::new(c.x, c.y - 6.0), Pos2::new(c.x, c.y + 6.0)], stroke);
            for side in [-1.0_f32, 1.0] {
                p.add(Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x + side * 6.5, c.y),
                        Pos2::new(c.x + side * 2.5, c.y - 3.5),
                        Pos2::new(c.x + side * 2.5, c.y + 3.5),
                    ],
                    col,
                    Stroke::NONE,
                ));
            }
        }
        S1Icon::Knife => {
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 6.0, c.y + 5.0),
                    Pos2::new(c.x + 2.0, c.y - 3.0),
                    Pos2::new(c.x + 3.0, c.y + 1.0),
                ],
                col,
                Stroke::NONE,
            ));
            p.line_segment(
                [Pos2::new(c.x + 2.5, c.y - 2.0), Pos2::new(c.x + 6.0, c.y - 5.5)],
                Stroke::new(2.2_f32, col),
            );
        }
        S1Icon::List => {
            for k in [-4.0_f32, 0.0, 4.0] {
                p.circle_filled(Pos2::new(c.x - 5.0, c.y + k), 1.1, col);
                p.line_segment(
                    [Pos2::new(c.x - 2.5, c.y + k), Pos2::new(c.x + 6.0, c.y + k)],
                    Stroke::new(1.4_f32, col),
                );
            }
        }
        S1Icon::Pencil => {
            p.line_segment(
                [Pos2::new(c.x - 2.5, c.y + 2.5), Pos2::new(c.x + 4.5, c.y - 4.5)],
                Stroke::new(3.2_f32, col),
            );
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 6.0, c.y + 6.0),
                    Pos2::new(c.x - 4.6, c.y + 1.4),
                    Pos2::new(c.x - 1.4, c.y + 4.6),
                ],
                col,
                Stroke::NONE,
            ));
        }
        S1Icon::Eraser => {
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 6.0, c.y + 1.0),
                    Pos2::new(c.x + 1.0, c.y - 6.0),
                    Pos2::new(c.x + 6.0, c.y - 1.0),
                    Pos2::new(c.x - 1.0, c.y + 6.0),
                ],
                Color32::TRANSPARENT,
                stroke,
            ));
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 6.0, c.y + 1.0),
                    Pos2::new(c.x - 2.5, c.y - 2.5),
                    Pos2::new(c.x + 2.5, c.y + 2.5),
                    Pos2::new(c.x - 1.0, c.y + 6.0),
                ],
                col,
                Stroke::NONE,
            ));
        }
        S1Icon::Play => {
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x - 3.5, c.y - 5.0),
                    Pos2::new(c.x + 5.0, c.y),
                    Pos2::new(c.x - 3.5, c.y + 5.0),
                ],
                col,
                Stroke::NONE,
            ));
        }
        S1Icon::Stop => {
            p.rect_filled(Rect::from_center_size(c, Vec2::splat(8.0)), CornerRadius::ZERO, col);
        }
        S1Icon::ToStart => {
            p.rect_filled(
                Rect::from_min_max(Pos2::new(c.x - 5.0, c.y - 4.5), Pos2::new(c.x - 3.4, c.y + 4.5)),
                CornerRadius::ZERO,
                col,
            );
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(c.x + 4.5, c.y - 4.5),
                    Pos2::new(c.x + 4.5, c.y + 4.5),
                    Pos2::new(c.x - 2.5, c.y),
                ],
                col,
                Stroke::NONE,
            ));
        }
        S1Icon::Loop => {
            let r = Rect::from_center_size(Pos2::new(c.x, c.y + 0.5), Vec2::new(11.0, 7.0));
            p.add(Shape::line(
                vec![
                    Pos2::new(r.left() + 3.0, r.top()),
                    Pos2::new(r.left(), r.top()),
                    r.left_bottom(),
                    r.right_bottom(),
                    r.right_top(),
                    Pos2::new(r.right() - 4.0, r.top()),
                ],
                stroke,
            ));
            p.add(Shape::convex_polygon(
                vec![
                    Pos2::new(r.right() - 6.5, r.top()),
                    Pos2::new(r.right() - 3.0, r.top() - 3.0),
                    Pos2::new(r.right() - 3.0, r.top() + 3.0),
                ],
                col,
                Stroke::NONE,
            ));
        }
    }
}

/// Studio One style text tab with a blue underline when active.
pub fn s1_tab_button(ui: &mut Ui, label: &str, active: bool, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fg = if active {
            Color32::WHITE
        } else if resp.hovered() {
            S1Colors::TEXT_PRIMARY()
        } else {
            S1Colors::TEXT_SECONDARY()
        };
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            FontId::proportional(11.5),
            fg,
        );
        if active {
            painter.rect_filled(
                Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 2.0), rect.right_bottom()),
                CornerRadius::ZERO,
                S1Colors::ACCENT(),
            );
        }
    }
    resp
}

fn paint_power_dot(p: &Painter, c: Pos2, on: bool, accent: Color32, hovered: bool) {
    if on {
        p.circle_filled(c, 3.5, accent);
    } else {
        p.circle_stroke(
            c,
            3.0,
            Stroke::new(
                1.2_f32,
                if hovered {
                    S1Colors::TEXT_PRIMARY()
                } else {
                    S1Colors::TEXT_MUTED()
                },
            ),
        );
    }
}

const SLOT_H: f32 = 18.0;
const SLOT_POWER_W: f32 = 15.0;

pub struct InsertSlotResponse {
    pub power_clicked: bool,
    pub body: Response,
}

/// Insert rack slot: [power dot][plugin name]. Click the name to open the editor,
/// drag it to reorder.
/// A deactivated plugin (`active` false) is drawn dimmer than a bypassed one.
pub fn s1_insert_slot(
    ui: &mut Ui,
    name: &str,
    enabled: bool,
    active: bool,
    editor_open: bool,
    accent: Color32,
) -> InsertSlotResponse {
    let w = ui.available_width();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (pr, presp) = ui.allocate_exact_size(Vec2::new(SLOT_POWER_W, SLOT_H), Sense::click());
        let (br, bresp) = ui.allocate_exact_size(
            Vec2::new((w - SLOT_POWER_W).max(10.0), SLOT_H),
            Sense::click_and_drag(),
        );
        let rect = pr.union(br);
        if ui.is_rect_visible(rect) {
            let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            let hovered = presp.hovered() || bresp.hovered();
            p.rect_filled(
                rect,
                rad(2),
                if hovered {
                    S1Colors::BG_SLOT_HOVER()
                } else {
                    S1Colors::BG_SLOT()
                },
            );
            if editor_open {
                p.rect_filled(
                    Rect::from_min_max(Pos2::new(rect.left(), rect.bottom() - 1.5), rect.right_bottom()),
                    CornerRadius::ZERO,
                    accent,
                );
            }
            paint_power_dot(&p, pr.center(), enabled && active, accent, presp.hovered());
            p.text(
                Pos2::new(br.left() + 1.0, br.center().y),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(10.0),
                if !active {
                    S1Colors::TEXT_MUTED().gamma_multiply(0.55)
                } else if enabled {
                    S1Colors::TEXT_PRIMARY()
                } else {
                    S1Colors::TEXT_MUTED()
                },
            );
        }
        InsertSlotResponse {
            power_clicked: presp.clicked(),
            body: bresp,
        }
    })
    .inner
}

#[derive(Default)]
pub struct SendBarResponse {
    pub toggle_enabled: bool,
    pub toggle_pre: bool,
    pub remove: bool,
}

/// Studio One style send slot: the slot itself is the level bar (drag left/right).
/// Right-click: Pre/Post fader, remove.
pub fn s1_send_bar(
    ui: &mut Ui,
    bus_name: &str,
    level_db: &mut f32,
    enabled: bool,
    pre_fader: bool,
) -> SendBarResponse {
    let w = ui.available_width();
    let mut out = SendBarResponse::default();
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (pr, presp) = ui.allocate_exact_size(Vec2::new(SLOT_POWER_W, SLOT_H), Sense::click());
        let bar_w = (w - SLOT_POWER_W).max(10.0);
        let (br, bresp) =
            ui.allocate_exact_size(Vec2::new(bar_w, SLOT_H), Sense::click_and_drag());
        out.toggle_enabled = presp.clicked();

        let ctrl = ui.input(|i| i.modifiers.command);
        if bresp.double_clicked() || (bresp.clicked() && ctrl) {
            *level_db = 0.0;
        } else if bresp.dragged() {
            let fine = if ui.input(|i| i.modifiers.shift) { 0.25 } else { 1.0 };
            let delta = (bresp.drag_delta().x / bar_w) * 66.0 * fine;
            *level_db = (*level_db + delta).clamp(-60.0, 6.0);
        }

        let rect = pr.union(br);
        if ui.is_rect_visible(rect) {
            let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
            let active = bresp.hovered() || bresp.dragged();
            p.rect_filled(
                rect,
                rad(2),
                if active || presp.hovered() {
                    S1Colors::BG_SLOT_HOVER()
                } else {
                    S1Colors::BG_SLOT()
                },
            );
            let norm = ((*level_db + 60.0) / 66.0).clamp(0.0, 1.0);
            let fill = if !enabled {
                Color32::from_rgb(60, 72, 88)
            } else if pre_fader {
                S1Colors::SEND_FILL_PRE()
            } else {
                S1Colors::SEND_FILL()
            };
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(br.left(), br.bottom() - 3.0),
                    Pos2::new(br.left() + (br.width() - 2.0) * norm, br.bottom() - 1.0),
                ),
                CornerRadius::ZERO,
                fill,
            );
            paint_power_dot(&p, pr.center(), enabled, S1Colors::ACCENT(), presp.hovered());
            let text = if bresp.dragged() {
                format!("{:+.1}", *level_db)
            } else {
                bus_name.to_owned()
            };
            p.text(
                Pos2::new(br.left() + 1.0, br.center().y - 1.0),
                Align2::LEFT_CENTER,
                text,
                FontId::proportional(10.0),
                if enabled {
                    S1Colors::TEXT_PRIMARY()
                } else {
                    S1Colors::TEXT_MUTED()
                },
            );
        }

        bresp
            .on_hover_text(format!("{}  {:+.1} dB", bus_name, *level_db))
            .context_menu(|ui| {
                if ui
                    .button(if pre_fader { "Post-Fader" } else { "Pre-Fader" })
                    .clicked()
                {
                    out.toggle_pre = true;
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("削除").clicked() {
                    out.remove = true;
                    ui.close_menu();
                }
            });
    });
    out
}

pub fn pan_label(pan: f32) -> String {
    if pan.abs() < 0.005 {
        "<C>".to_string()
    } else if pan < 0.0 {
        format!("L{:.0}", -pan * 100.0)
    } else {
        format!("R{:.0}", pan * 100.0)
    }
}

/// Studio One style horizontal pan bar (fill grows from the center).
pub fn s1_pan_bar(ui: &mut Ui, pan: &mut f32, size: Vec2) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let ctrl = ui.input(|i| i.modifiers.command);
    if resp.double_clicked() || (resp.clicked() && ctrl) {
        *pan = 0.0;
        resp.mark_changed();
    } else if resp.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.25 } else { 1.0 };
        let delta = resp.drag_delta().x / (rect.width() * 0.5).max(1.0) * fine;
        *pan = (*pan + delta).clamp(-1.0, 1.0);
        resp.mark_changed();
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, rad(2), S1Colors::BG_LCD());
        s1_frame(painter, rect, rad(2), false);
        let cx = rect.center().x;
        let x = cx + (*pan) * (rect.width() * 0.5 - 2.0);
        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(cx.min(x), rect.top() + 2.0),
                Pos2::new(cx.max(x), rect.bottom() - 2.0),
            ),
            CornerRadius::ZERO,
            S1Colors::ACCENT(),
        );
        painter.line_segment(
            [Pos2::new(x, rect.top() + 1.0), Pos2::new(x, rect.bottom() - 1.0)],
            Stroke::new(2.0_f32, Color32::from_rgb(220, 240, 250)),
        );
    }
    resp
}

/// Frameless numeric dB field: drag to change, click to type.
pub fn s1_db_drag(ui: &mut Ui, db: &mut f32, min: f32, max: f32, font_size: f32) -> Response {
    ui.scope(|ui| {
        flat_widgets(ui);
        ui.style_mut().override_font_id = Some(FontId::proportional(font_size));
        ui.spacing_mut().button_padding = Vec2::new(2.0, 0.0);
        ui.spacing_mut().interact_size = Vec2::new(30.0, 14.0);
        let has_inf = min <= -60.0;
        ui.add(
            egui::DragValue::new(db)
                .speed(0.1)
                .range(min..=max)
                .custom_formatter(move |v, _| {
                    if has_inf && v <= -59.5 {
                        "-∞".to_string()
                    } else {
                        format!("{:+.1}", v)
                    }
                })
                .custom_parser(|s| {
                    s.trim()
                        .trim_end_matches("dB")
                        .trim()
                        .parse::<f64>()
                        .ok()
                }),
        )
    })
    .inner
}

pub const FADER_W: f32 = 22.0;
pub const FADER_SCALE_W: f32 = 15.0;
const FADER_CAP_H: f32 = 26.0;

/// Studio One style channel fader: thin groove, light cap, mixer taper.
/// Shift = fine, Ctrl+click / double-click = 0 dB, wheel = 0.5 dB steps.
pub fn s1_vertical_fader(
    ui: &mut Ui,
    volume_db: &mut f32,
    height: f32,
    show_scale: bool,
) -> Response {
    let total_w = FADER_W + if show_scale { FADER_SCALE_W } else { 0.0 };
    let (full_rect, mut response) =
        ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click_and_drag());
    let fader_rect = Rect::from_min_size(full_rect.min, Vec2::new(FADER_W, height));
    let travel = (height - FADER_CAP_H).max(1.0);

    let ctrl = ui.input(|i| i.modifiers.command);
    if response.double_clicked() || (response.clicked() && ctrl) {
        *volume_db = 0.0;
        response.mark_changed();
    } else if response.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.25 } else { 1.0 };
        let cur_norm = fader_db_to_norm(*volume_db);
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
        let top = fader_rect.top() + FADER_CAP_H * 0.5;
        let bottom = fader_rect.bottom() - FADER_CAP_H * 0.5;

        painter.rect_filled(
            Rect::from_min_max(
                Pos2::new(groove_x - 1.5, top - 2.0),
                Pos2::new(groove_x + 1.5, bottom + 2.0),
            ),
            rad(1),
            S1Colors::BG_LCD(),
        );

        let ticks: &[(f32, &str)] = &[
            (10.0, "10"),
            (0.0, "0"),
            (-10.0, "10"),
            (-20.0, "20"),
            (-40.0, "40"),
        ];
        for &(db, label) in ticks {
            let y = egui::lerp(bottom..=top, fader_db_to_norm(db));
            let unity = db == 0.0;
            let col = if unity {
                S1Colors::TEXT_SECONDARY()
            } else {
                S1Colors::TEXT_MUTED()
            };
            painter.line_segment(
                [
                    Pos2::new(groove_x - 9.0, y),
                    Pos2::new(groove_x - 4.0, y),
                ],
                Stroke::new(1.0_f32, col),
            );
            if show_scale {
                painter.text(
                    Pos2::new(fader_rect.right() + 1.0, y),
                    Align2::LEFT_CENTER,
                    label,
                    FontId::proportional(8.0),
                    col,
                );
            }
        }

        let cap_y = egui::lerp(bottom..=top, fader_db_to_norm(*volume_db));
        let cap = Rect::from_center_size(Pos2::new(groove_x, cap_y), Vec2::new(15.0, FADER_CAP_H));
        let lit = response.dragged() || response.hovered();
        if retro() {
            // Pixel block cap with grip lines
            let z = CornerRadius::ZERO;
            painter.rect_filled(cap.translate(Vec2::splat(2.0)), z, Color32::BLACK);
            let fill = if lit { S1Colors::ACCENT() } else { rgb(196, 198, 220) };
            bevel_box(painter, cap, fill);
            for dy in [-6.0, -3.0, 3.0, 6.0] {
                painter.hline(
                    cap.left() + 3.0..=cap.right() - 3.0,
                    cap_y + dy,
                    Stroke::new(1.0_f32, mix_color(fill, Color32::BLACK, 0.35)),
                );
            }
            painter.hline(
                cap.left() + 1.0..=cap.right() - 1.0,
                cap_y,
                Stroke::new(2.0_f32, Color32::BLACK),
            );
            return response;
        }
        painter.rect_filled(
            cap.translate(Vec2::new(0.0, 1.5)),
            rad(3),
            Color32::from_rgba_unmultiplied(0, 0, 0, 90),
        );
        let (hi, lo) = if lit {
            (Color32::from_rgb(160, 236, 252), Color32::from_rgb(72, 198, 232))
        } else {
            (Color32::from_rgb(120, 216, 242), Color32::from_rgb(48, 166, 206))
        };
        painter.rect_filled(cap, rad(3), lo);
        painter.rect_filled(
            Rect::from_min_max(cap.left_top(), Pos2::new(cap.right(), cap_y)),
            CornerRadius {
                nw: 3,
                ne: 3,
                sw: 0,
                se: 0,
            },
            hi,
        );
        painter.line_segment(
            [
                Pos2::new(cap.left() + 1.5, cap_y),
                Pos2::new(cap.right() - 1.5, cap_y),
            ],
            Stroke::new(1.5_f32, Color32::from_rgb(8, 40, 56)),
        );
    }

    response
}

pub const METER_W: f32 = 11.0;
pub const METER_W_WIDE: f32 = 19.0;

/// Stereo peak meter (-60..0 dBFS) with peak-hold line and clip segment.
pub fn s1_stereo_meter_with_hold(
    ui: &mut Ui,
    peak_l: f32,
    peak_r: f32,
    hold_l: f32,
    hold_r: f32,
    height: f32,
    wide: bool,
) {
    let width = if wide { METER_W_WIDE } else { METER_W };
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    if !ui.is_rect_visible(rect) {
        return;
    }
    let painter = ui.painter();

    let to_norm = |peak: f32| -> f32 {
        if peak <= 1e-4 {
            0.0
        } else {
            let db = 20.0 * peak.log10();
            ((db + 60.0) / 60.0).clamp(0.0, 1.0)
        }
    };

    let gap = 1.0;
    let bar_w = (width - gap) * 0.5;
    let clip_h = 3.0;
    let meter_top = rect.top() + clip_h + 1.0;
    let meter_bottom = rect.bottom();
    let meter_h = (meter_bottom - meter_top).max(1.0);

    let draw_ch = |x: f32, peak: f32, hold: f32| {
        painter.rect_filled(
            Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(x + bar_w, meter_bottom)),
            CornerRadius::ZERO,
            S1Colors::BG_LCD(),
        );
        if hold >= 0.98 {
            painter.rect_filled(
                Rect::from_min_max(
                    Pos2::new(x, rect.top()),
                    Pos2::new(x + bar_w, rect.top() + clip_h),
                ),
                CornerRadius::ZERO,
                S1Colors::METER_RED(),
            );
        }

        let norm = to_norm(peak);
        let zones = [
            (0.0, 0.80, S1Colors::METER_GREEN()),
            (0.80, 0.95, S1Colors::METER_YELLOW()),
            (0.95, 1.0, S1Colors::METER_RED()),
        ];
        for (lo, hi, col) in zones {
            if norm > lo {
                painter.rect_filled(
                    Rect::from_min_max(
                        Pos2::new(x, meter_bottom - meter_h * norm.min(hi)),
                        Pos2::new(x + bar_w, meter_bottom - meter_h * lo),
                    ),
                    CornerRadius::ZERO,
                    col,
                );
            }
        }

        if retro() {
            // LED segments
            let mut y = meter_bottom - 3.0;
            while y > meter_top {
                painter.hline(x..=x + bar_w, y, Stroke::new(1.0_f32, S1Colors::BG_LCD()));
                y -= 3.0;
            }
        }
        let hold_norm = to_norm(hold);
        if hold_norm > 0.02 {
            let hy = meter_bottom - meter_h * hold_norm;
            painter.line_segment(
                [Pos2::new(x, hy), Pos2::new(x + bar_w, hy)],
                Stroke::new(
                    1.0_f32,
                    if hold >= 0.98 {
                        S1Colors::METER_RED()
                    } else {
                        Color32::from_rgb(220, 236, 248)
                    },
                ),
            );
        }
    };

    draw_ch(rect.left(), peak_l, hold_l);
    draw_ch(rect.left() + bar_w + gap, peak_r, hold_r);
}

/// Dark recessed field with centered text (static I/O labels etc).
pub fn s1_field(ui: &mut Ui, text: &str, color: Color32, size: Vec2) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        p.rect_filled(rect, rad(3), S1Colors::BG_LCD());
        s1_frame(&p, rect, rad(3), false);
        p.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(9.5),
            color,
        );
    }
    resp
}

/// 1px frame helper used for drop-target highlights.
pub fn s1_highlight(p: &Painter, rect: Rect) {
    p.rect_stroke(
        rect,
        rad(2),
        Stroke::new(1.0_f32, S1Colors::ACCENT()),
        StrokeKind::Inside,
    );
}
