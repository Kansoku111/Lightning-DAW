// The fader curve is also the height of volume automation
use crate::model::automation::{fader_db_to_norm, fader_norm_to_db};
use egui::{
    Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak,
    Margin, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Style, TextStyle, Ui,
    Vec2, Visuals,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicPtr, AtomicU8, Ordering};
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

const fn blend(x: u8, y: u8, t: u16) -> u8 {
    ((x as u16 * (100 - t) + y as u16 * t) / 100) as u8
}

/// Blend of two colors, `t` in percent toward `b`
const fn lerp(a: [u8; 3], b: [u8; 3], t: u16) -> Color32 {
    Color32::from_rgb(blend(a[0], b[0], t), blend(a[1], b[1], t), blend(a[2], b[2], t))
}

/// A calm retro skin: near-neutral panels, frames in one hue, buttons in another and
/// the selection cursor in a third, so the screen is never one color throughout.
const fn retro_palette(
    bg: [u8; 3],
    frame: [u8; 3],
    button: [u8; 3],
    text: [u8; 3],
    accent: [u8; 3],
) -> Palette {
    const K: [u8; 3] = [0, 0, 0];
    const SOFT: u16 = 28;
    Palette {
        BG_APP: lerp(bg, K, 40),
        BG_DEEP: lerp(bg, K, 22),
        BG_LCD: lerp(bg, K, 55),
        BG_PANEL: lerp(bg, K, 0),
        BG_STRIP: lerp(bg, frame, 6),
        BG_STRIP_SELECTED: lerp(bg, accent, 14),
        BG_LANE_SELECTED: lerp(bg, accent, 6),
        BG_SLOT: lerp(bg, K, 30),
        BG_SLOT_HOVER: lerp(bg, button, 40),
        BG_HEADER: lerp(bg, button, 18),
        BG_BUTTON: lerp(bg, button, 55),
        BG_BUTTON_HOVER: lerp(bg, button, 85),
        BORDER_SUBTLE: lerp(bg, frame, 40),
        BORDER_DARK: lerp(bg, K, 70),
        FRAME: lerp(frame, K, 0),
        TEXT_PRIMARY: lerp(text, K, 0),
        TEXT_SECONDARY: lerp(text, bg, 30),
        TEXT_MUTED: lerp(text, bg, 55),
        ACCENT: lerp(accent, K, 0),
        SEND_FILL: lerp([112, 178, 132], bg, SOFT),
        SEND_FILL_PRE: lerp([184, 140, 200], bg, SOFT),
        MUTE_RED: lerp([206, 100, 92], bg, SOFT),
        SOLO_YELLOW: lerp([220, 196, 104], bg, SOFT),
        MONITOR: lerp([110, 176, 204], bg, SOFT),
        ARM_RED: lerp([210, 88, 88], bg, SOFT),
        PLAY_GREEN: lerp([120, 190, 124], bg, SOFT),
        INSTRUMENT_VIOLET: lerp([168, 140, 210], bg, SOFT),
        METER_GREEN: lerp([112, 186, 128], bg, SOFT),
        METER_YELLOW: lerp([220, 196, 104], bg, SOFT),
        METER_RED: lerp([212, 92, 84], bg, SOFT),
    }
}

/// The five colors a retro skin is built from
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkinColors {
    pub background: [u8; 3],
    pub frame: [u8; 3],
    pub button: [u8; 3],
    pub text: [u8; 3],
    pub accent: [u8; 3],
}

impl SkinColors {
    const fn new(
        background: [u8; 3],
        frame: [u8; 3],
        button: [u8; 3],
        text: [u8; 3],
        accent: [u8; 3],
    ) -> Self {
        Self { background, frame, button, text, accent }
    }

    const fn palette(&self) -> Palette {
        retro_palette(self.background, self.frame, self.button, self.text, self.accent)
    }
}

impl Default for SkinColors {
    fn default() -> Self {
        NIGHT_COLORS
    }
}

/// Lavender frames, teal buttons, gold cursor
const INDIGO_COLORS: SkinColors =
    SkinColors::new([36, 36, 42], [124, 116, 168], [64, 104, 116], [222, 220, 230], [222, 188, 104]);
/// Moss frames, brick buttons, cream cursor
const MOSS_COLORS: SkinColors =
    SkinColors::new([37, 37, 35], [112, 134, 92], [128, 82, 66], [214, 216, 200], [226, 206, 130]);
/// Dusty teal frames, plum buttons, rose cursor
const NIGHT_COLORS: SkinColors =
    SkinColors::new([33, 33, 36], [94, 120, 124], [92, 76, 98], [212, 216, 218], [198, 144, 164]);
/// Tan frames, slate-blue buttons, orange cursor
const SEPIA_COLORS: SkinColors =
    SkinColors::new([40, 38, 35], [140, 116, 84], [72, 90, 118], [230, 218, 198], [226, 160, 92]);
/// Steel-blue frames, rust buttons, mint cursor
const SLATE_COLORS: SkinColors =
    SkinColors::new([35, 37, 43], [104, 120, 160], [128, 84, 62], [222, 226, 234], [130, 206, 170]);

const INDIGO: Palette = INDIGO_COLORS.palette();
const MOSS: Palette = MOSS_COLORS.palette();
const NIGHT: Palette = NIGHT_COLORS.palette();
const SEPIA: Palette = SEPIA_COLORS.palette();
const SLATE: Palette = SLATE_COLORS.palette();

/// The look of the whole app
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Skin {
    Navy,
    Indigo,
    Moss,
    #[default]
    Night,
    Sepia,
    Slate,
    /// Built from the user's own five colors
    Custom,
}

impl Skin {
    /// In declaration order
    pub const ALL: [Skin; 7] = [
        Skin::Navy,
        Skin::Indigo,
        Skin::Moss,
        Skin::Night,
        Skin::Sepia,
        Skin::Slate,
        Skin::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Skin::Navy => "ネイビー",
            Skin::Indigo => "レトロ：紫紺",
            Skin::Moss => "レトロ：苔",
            Skin::Night => "レトロ：夜光",
            Skin::Sepia => "レトロ：セピア",
            Skin::Slate => "レトロ：スレート",
            Skin::Custom => "カスタム",
        }
    }

    /// The colors a retro skin is built from (navy is not built this way)
    pub fn base_colors(self) -> Option<SkinColors> {
        match self {
            Skin::Navy | Skin::Custom => None,
            Skin::Indigo => Some(INDIGO_COLORS),
            Skin::Moss => Some(MOSS_COLORS),
            Skin::Night => Some(NIGHT_COLORS),
            Skin::Sepia => Some(SEPIA_COLORS),
            Skin::Slate => Some(SLATE_COLORS),
        }
    }

    fn colors(self) -> &'static Palette {
        match self {
            Skin::Navy => &MODERN,
            Skin::Indigo => &INDIGO,
            Skin::Moss => &MOSS,
            Skin::Night => &NIGHT,
            Skin::Sepia => &SEPIA,
            Skin::Slate => &SLATE,
            Skin::Custom => {
                let p = CUSTOM.load(Ordering::Acquire);
                if p.is_null() {
                    &NIGHT
                } else {
                    // SAFETY: only leaked boxes are stored and they are never freed.
                    unsafe { &*p }
                }
            }
        }
    }
}

/// The UI font
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UiFont {
    /// Meiryo with Consolas for the monospaced numbers; on a machine without Meiryo, the
    /// pixel font on the retro skins and the system font on navy
    #[default]
    Auto,
    Dot,
    YuGothic,
    Meiryo,
    MsGothic,
}

impl UiFont {
    pub const ALL: [UiFont; 5] =
        [UiFont::Auto, UiFont::Dot, UiFont::YuGothic, UiFont::Meiryo, UiFont::MsGothic];

    pub fn label(self) -> &'static str {
        match self {
            UiFont::Auto => "標準",
            UiFont::Dot => "ドット",
            UiFont::YuGothic => "游ゴシック",
            UiFont::Meiryo => "メイリオ",
            UiFont::MsGothic => "MS ゴシック",
        }
    }
}

/// Everything that decides how the app looks
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Look {
    pub skin: Skin,
    pub font: UiFont,
    pub custom: SkinColors,
}

/// Index into `Skin::ALL`
static SKIN: AtomicU8 = AtomicU8::new(Skin::Night as u8);
/// The custom palette; each change leaks one small box so readers never wait
static CUSTOM: AtomicPtr<Palette> = AtomicPtr::new(std::ptr::null_mut());

pub fn current_skin() -> Skin {
    Skin::ALL[SKIN.load(Ordering::Relaxed) as usize % Skin::ALL.len()]
}

/// A retro game skin is on
pub fn retro() -> bool {
    current_skin() != Skin::Navy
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

/// Applies a look: colors, fonts and widget style.
pub fn set_look(ctx: &egui::Context, look: &Look) {
    let custom = Box::leak(Box::new(look.custom.palette()));
    CUSTOM.store(custom, Ordering::Release);
    SKIN.store(look.skin as u8, Ordering::Relaxed);
    install_fonts(ctx, look.font);
    apply_studio_one_theme(ctx);
}

/// Bytes of a file in the Windows font folder
fn read_windows_font(file: &str) -> Option<Vec<u8>> {
    std::fs::read(format!(r"C:\Windows\Fonts\{file}")).ok().or_else(|| {
        let windir = std::env::var_os("WINDIR")?;
        std::fs::read(std::path::Path::new(&windir).join("Fonts").join(file)).ok()
    })
}

/// Bytes of a Windows font, read once (of a .ttc the first face is used)
fn system_font(font: UiFont) -> Option<&'static [u8]> {
    static CACHE: [OnceLock<Option<Vec<u8>>>; 3] = [OnceLock::new(), OnceLock::new(), OnceLock::new()];
    let (slot, file) = match font {
        UiFont::YuGothic => (0, "YuGothM.ttc"),
        UiFont::Meiryo => (1, "meiryo.ttc"),
        UiFont::MsGothic => (2, "msgothic.ttc"),
        UiFont::Auto | UiFont::Dot => return None,
    };
    CACHE[slot].get_or_init(|| read_windows_font(file)).as_deref()
}

/// The monospaced face beside Meiryo, read once
fn consolas() -> Option<&'static [u8]> {
    static CACHE: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    CACHE.get_or_init(|| read_windows_font("consola.ttf")).as_deref()
}

/// Meiryo and Consolas draw their capitals and digits above the middle of the line box,
/// so they are moved down by this share of the font size
const MEIRYO_DROP: f32 = 0.06;
const CONSOLAS_DROP: f32 = 0.14;

fn dropped(bytes: &'static [u8], drop: f32) -> FontData {
    FontData::from_static(bytes).tweak(FontTweak {
        y_offset_factor: drop,
        ..Default::default()
    })
}

/// The chosen font first, then a Japanese system font for what it lacks.
fn install_fonts(ctx: &egui::Context, choice: UiFont) {
    let mut fonts = FontDefinitions::default();
    let add = |fonts: &mut FontDefinitions, name: &str, data: FontData| {
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        name.to_owned()
    };

    let first = match choice {
        UiFont::Auto if system_font(UiFont::Meiryo).is_some() => Some(UiFont::Meiryo),
        UiFont::Auto if retro() => Some(UiFont::Dot),
        UiFont::Auto => None,
        other => Some(other),
    };
    let lead = match first {
        Some(UiFont::Dot) => Some(add(
            &mut fonts,
            "dot",
            FontData::from_static(include_bytes!("../assets/fonts/DotGothic16-Regular.ttf"))
                .tweak(FontTweak {
                    scale: 1.08,
                    ..Default::default()
                }),
        )),
        Some(UiFont::Meiryo) => system_font(UiFont::Meiryo)
            .map(|b| add(&mut fonts, "lead", dropped(b, MEIRYO_DROP))),
        Some(f) => system_font(f).map(|b| add(&mut fonts, "lead", FontData::from_static(b))),
        None => None,
    };
    // Meiryo's letters are proportional: numbers keep their columns in Consolas
    let mono = match first {
        Some(UiFont::Meiryo) => consolas().map(|b| add(&mut fonts, "mono", dropped(b, CONSOLAS_DROP))),
        _ => None,
    };
    let fallback = [UiFont::YuGothic, UiFont::Meiryo, UiFont::MsGothic]
        .into_iter()
        .find_map(system_font)
        .map(|b| add(&mut fonts, "jp_font", FontData::from_static(b)));

    for family in [FontFamily::Proportional, FontFamily::Monospace] {
        let monospace = family == FontFamily::Monospace;
        if let Some(fam) = fonts.families.get_mut(&family) {
            if let Some(lead) = &lead {
                fam.insert(0, lead.clone());
            }
            if let Some(mono) = mono.as_ref().filter(|_| monospace) {
                fam.insert(0, mono.clone());
            }
            fam.extend(fallback.iter().cloned());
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

    // Also the color of strong text, so it stays light
    let pressed = skin(
        S1Colors::ACCENT(),
        mix_color(S1Colors::BG_BUTTON(), S1Colors::ACCENT(), 0.55),
    );
    w.active.bg_fill = pressed;
    w.active.weak_bg_fill = pressed;
    w.active.bg_stroke = Stroke::NONE;
    w.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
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

/// What the piano roll paints its notes with
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteColors {
    /// Cool blue for soft notes through green and yellow to orange and red for loud ones
    #[default]
    Velocity,
    /// The color of the track, darker for soft notes
    Track,
}

/// Lightness and chroma of the velocity colors (OKLCH): bright enough for the roll's gray
/// rows and calm; only the hue moves with the velocity.
const VELOCITY_L: f32 = 0.74;
const VELOCITY_C: f32 = 0.07;
/// Hue (degrees) of the softest and of the loudest note: blue .. red through green and yellow
const VELOCITY_HUE_SOFT: f32 = 255.0;
const VELOCITY_HUE_LOUD: f32 = 30.0;

/// How much color the roll's background rows take, and where the octaves' hues start and how
/// far they step (11 octaves, MIDI 0..=127, go once around the wheel)
const OCTAVE_TINT_C: f32 = 0.028;
const OCTAVE_HUE0: f32 = 40.0;
const OCTAVE_HUE_STEP: f32 = 360.0 / 11.0;

fn srgb_decode(v: u8) -> f32 {
    let v = v as f32 / 255.0;
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn srgb_encode(v: f32) -> u8 {
    let v = v.clamp(0.0, 1.0);
    let s = if v <= 0.003_130_8 { 12.92 * v } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round().clamp(0.0, 255.0) as u8
}

/// sRGB to OKLab (L, a, b)
pub fn srgb_to_oklab(c: Color32) -> (f32, f32, f32) {
    let (r, g, b) = (srgb_decode(c.r()), srgb_decode(c.g()), srgb_decode(c.b()));
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

/// OKLab to sRGB; out-of-gamut channels are clamped.
pub fn oklab_to_srgb(l: f32, a: f32, b: f32) -> Color32 {
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    Color32::from_rgb(
        srgb_encode(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_93 * s_),
        srgb_encode(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_),
        srgb_encode(-0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
    )
}

/// OKLCH (hue in degrees) to sRGB; out-of-gamut channels are clamped.
pub fn oklch_to_srgb(l: f32, c: f32, hue_deg: f32) -> Color32 {
    let (sin, cos) = hue_deg.to_radians().sin_cos();
    oklab_to_srgb(l, c * cos, c * sin)
}

/// The color of a note by its velocity (1..=127): one lightness and chroma, the hue running
/// from blue (soft) over green and yellow to orange and red (loud).
pub fn velocity_color(velocity: u8) -> Color32 {
    static TABLE: OnceLock<[Color32; 128]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|v| {
            let t = (v.clamp(1, 127) - 1) as f32 / 126.0;
            let hue = VELOCITY_HUE_SOFT + (VELOCITY_HUE_LOUD - VELOCITY_HUE_SOFT) * t;
            oklch_to_srgb(VELOCITY_L, VELOCITY_C, hue)
        })
    });
    table[velocity.min(127) as usize]
}

/// The hue (degrees) a pitch's octave (C to B) gives the roll's rows: fixed per MIDI octave,
/// so it does not depend on the scroll position.
pub fn octave_hue(pitch: u8) -> f32 {
    (OCTAVE_HUE0 + OCTAVE_HUE_STEP * (pitch / 12) as f32).rem_euclid(360.0)
}

/// A background row color with the tint of its octave: the lightness is kept exactly, and the
/// row's own (skin) tint is kept too, with the octave's hue added.
pub fn octave_tint(row: Color32, pitch: u8) -> Color32 {
    let (l, a, b) = srgb_to_oklab(row);
    let (sin, cos) = octave_hue(pitch).to_radians().sin_cos();
    oklab_to_srgb(l, a + OCTAVE_TINT_C * cos, b + OCTAVE_TINT_C * sin)
}

/// A track color a little toward gray, for large areas that carry it.
pub fn tame(c: Color32) -> Color32 {
    let lum = (0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32) as u8;
    mix_color(c, Color32::from_rgb(lum, lum, lum), 0.3)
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
    p.rect_stroke(rect, z, Stroke::new(1.0_f32, S1Colors::BORDER_DARK()), StrokeKind::Inside);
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
    p.rect_filled(rect, z, S1Colors::BORDER_DARK());
    let inner = rect.shrink(1.0);
    p.rect_filled(inner, z, mix_color(fill, Color32::BLACK, 0.45));
    p.rect_filled(
        Rect::from_min_max(inner.min, inner.max - Vec2::splat(1.0)),
        z,
        mix_color(fill, Color32::WHITE, 0.18),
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

/// An icon on its own, as the sign of the control beside it.
pub fn s1_glyph(ui: &mut Ui, icon: S1Icon, color: Color32) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(14.0, 14.0), Sense::hover());
    if ui.is_rect_visible(rect) {
        paint_icon(ui.painter(), icon, rect.center(), color);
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

/// What a mini fader was asked to do in a frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MiniFaderMove {
    /// Double click or Ctrl+click: back to the default
    Reset,
    /// Dragged by this share of the travel (a quarter as far with Shift)
    Drag(f32),
    /// The wheel up (1.0) or down (-1.0)
    Wheel(f32),
}

const MINI_CAP_W: f32 = 5.0;

/// A small horizontal fader for a toolbar, worked like the channel fader. `apply` takes what
/// was asked this frame and returns where the level stands now (0..1) and the color of its
/// fill; `mark` is a tick on the groove.
pub fn s1_mini_fader(
    ui: &mut Ui,
    id: &str,
    width: f32,
    mark: Option<f32>,
    apply: impl FnOnce(Option<MiniFaderMove>) -> (f32, Color32),
) -> Response {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 14.0), Sense::hover());
    let mut response = ui.interact(rect, egui::Id::new(id), Sense::click_and_drag());
    let travel = (width - MINI_CAP_W).max(1.0);

    let ctrl = ui.input(|i| i.modifiers.command);
    let asked = if response.double_clicked() || (response.clicked() && ctrl) {
        Some(MiniFaderMove::Reset)
    } else if response.dragged() {
        let fine = if ui.input(|i| i.modifiers.shift) { 0.25 } else { 1.0 };
        Some(MiniFaderMove::Drag(response.drag_delta().x / travel * fine))
    } else if response.hovered() {
        let scroll = ui.input(|i| i.raw_scroll_delta.y);
        (scroll.abs() > 0.1).then(|| MiniFaderMove::Wheel(scroll.signum()))
    } else {
        None
    };
    if asked.is_some() {
        response.mark_changed();
    }
    let (norm, fill) = apply(asked);

    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let x_of = |n: f32| rect.left() + MINI_CAP_W * 0.5 + n.clamp(0.0, 1.0) * travel;
        let x = x_of(norm);
        let groove = Rect::from_center_size(rect.center(), Vec2::new(width, 6.0));
        painter.rect_filled(groove, rad(2), S1Colors::BG_LCD());
        painter.rect_filled(
            Rect::from_min_max(groove.min, Pos2::new(x, groove.bottom())).shrink(1.0),
            rad(1),
            fill,
        );
        painter.rect_stroke(groove, rad(2), Stroke::new(1.0_f32, S1Colors::FRAME()), StrokeKind::Outside);
        if let Some(mark) = mark {
            let at = x_of(mark);
            painter.line_segment(
                [Pos2::new(at, rect.top()), Pos2::new(at, groove.top() - 1.0)],
                Stroke::new(1.0_f32, S1Colors::TEXT_SECONDARY()),
            );
        }
        let cap = Rect::from_center_size(Pos2::new(x, rect.center().y), Vec2::new(MINI_CAP_W, 12.0));
        let lit = response.dragged() || response.hovered();
        let cap_color = if lit { Color32::WHITE } else { S1Colors::TEXT_PRIMARY() };
        painter.rect_filled(cap, rad(1), cap_color);
        painter.rect_stroke(cap, rad(1), Stroke::new(1.0_f32, Color32::BLACK), StrokeKind::Outside);
    }
    response
}

/// Fader column without a scale (narrow strips): groove, cap overhanging by 3 px a side.
pub const FADER_W: f32 = 22.0;
/// Left gutter of the scaled fader: dB numbers (right-aligned) and tick marks.
pub const FADER_SCALE_W: f32 = 15.0;
/// Cap column of the scaled fader, wide enough for "+10.0" on the cap screen.
const FADER_CAP_COL_W: f32 = 32.0;
const FADER_CAP_H: f32 = 20.0;

/// Width `s1_vertical_fader` takes up.
pub fn fader_total_w(show_scale: bool) -> f32 {
    if show_scale {
        FADER_SCALE_W + FADER_CAP_COL_W
    } else {
        FADER_W
    }
}

/// Studio One style channel fader: thin groove, light cap, mixer taper.
/// Shift = fine, Ctrl+click / double-click = 0 dB, wheel = 0.5 dB steps.
pub fn s1_vertical_fader(
    ui: &mut Ui,
    volume_db: &mut f32,
    height: f32,
    show_scale: bool,
) -> Response {
    // Scaled: [numbers + ticks | groove and cap]; the cap never reaches into the gutter, so the
    // numbers stay readable. Unscaled: just the groove column.
    let total_w = fader_total_w(show_scale);
    let (full_rect, mut response) =
        ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click_and_drag());
    let gutter_w = if show_scale { FADER_SCALE_W } else { 0.0 };
    let fader_rect = Rect::from_min_max(
        Pos2::new(full_rect.left() + gutter_w, full_rect.top()),
        full_rect.right_bottom(),
    );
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
            if show_scale {
                // Tick on the gutter's inner edge, number right-aligned before it
                let tick_x = full_rect.left() + gutter_w;
                painter.line_segment(
                    [Pos2::new(tick_x - 3.0, y), Pos2::new(tick_x, y)],
                    Stroke::new(1.0_f32, col),
                );
                // Number centered on its tick by the drawn glyphs, not the line box
                let galley = painter.layout_no_wrap(label.to_string(), FontId::proportional(8.0), col);
                let ink = if galley.mesh_bounds.is_positive() { galley.mesh_bounds } else { galley.rect };
                painter.galley(
                    Pos2::new(tick_x - 5.0 - ink.max.x, y - ink.center().y),
                    galley,
                    col,
                );
            } else {
                painter.line_segment(
                    [Pos2::new(groove_x - 9.0, y), Pos2::new(groove_x - 4.0, y)],
                    Stroke::new(1.0_f32, col),
                );
            }
        }

        let cap_y = egui::lerp(bottom..=top, fader_db_to_norm(*volume_db));
        let lit = response.dragged() || response.hovered();
        let cap_w = if show_scale { FADER_CAP_COL_W } else { FADER_W + 6.0 };
        let cap = Rect::from_center_size(Pos2::new(groove_x, cap_y), Vec2::new(cap_w, FADER_CAP_H));
        paint_fader_monitor(painter, cap, *volume_db, lit);
    }

    response
}

/// The level a fader shows on its cap: "0" at unity, one decimal elsewhere.
pub fn fader_readout(db: f32) -> String {
    if db <= -59.5 {
        "-∞".to_string()
    } else if db.abs() < 0.05 {
        "0".to_string()
    } else {
        format!("{:+.1}", db)
    }
}

/// Fader cap drawn as a small monitor whose screen shows the level.
fn paint_fader_monitor(p: &Painter, cap: Rect, db: f32, lit: bool) {
    let bezel = if lit {
        S1Colors::ACCENT()
    } else {
        mix_color(S1Colors::FRAME(), S1Colors::TEXT_PRIMARY(), 0.4)
    };
    let shadow = Color32::from_black_alpha(if retro() { 255 } else { 110 });
    if retro() {
        p.rect_filled(cap.translate(Vec2::splat(2.0)), CornerRadius::ZERO, shadow);
        bevel_box(p, cap, bezel);
    } else {
        p.rect_filled(cap.translate(Vec2::new(0.0, 1.5)), rad(3), shadow);
        p.rect_filled(cap, rad(3), bezel);
        p.rect_stroke(
            cap,
            rad(3),
            Stroke::new(1.0_f32, S1Colors::BORDER_DARK()),
            StrokeKind::Inside,
        );
    }

    // The screen, with a faint glow
    let screen = Rect::from_min_max(cap.min + Vec2::new(3.0, 3.0), cap.max - Vec2::new(3.0, 3.0));
    let glass = mix_color(S1Colors::BG_LCD(), S1Colors::FRAME(), 0.14);
    p.rect_filled(screen, rad(1), glass);
    p.hline(
        screen.left()..=screen.right(),
        screen.top() + 0.5,
        Stroke::new(1.0_f32, S1Colors::BORDER_DARK()),
    );

    let ink = if lit {
        S1Colors::ACCENT()
    } else {
        mix_color(S1Colors::FRAME(), Color32::WHITE, 0.55)
    };
    let text = fader_readout(db);
    let mut galley = p.layout_no_wrap(text.clone(), FontId::monospace(9.0), ink);
    if galley.size().x > screen.width() - 2.0 {
        galley = p.layout_no_wrap(text, FontId::monospace(8.0), ink);
    }
    // Center the drawn glyphs, not the line box: the font's line box has room above
    // the digits, which put the readout too high on the screen.
    let ink_box = galley.mesh_bounds;
    let center = if ink_box.is_positive() { ink_box.center() } else { galley.rect.center() };
    p.with_clip_rect(screen).galley(screen.center() - center.to_vec2(), galley, ink);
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

#[cfg(test)]
mod note_color_tests {
    use super::*;

    /// (L, chroma, hue in degrees) of an sRGB color in OKLCH
    fn oklch(c: Color32) -> (f32, f32, f32) {
        let (l, a, b) = srgb_to_oklab(c);
        (l, a.hypot(b), b.atan2(a).to_degrees().rem_euclid(360.0))
    }

    fn hue_gap(a: f32, b: f32) -> f32 {
        let d = (a - b).rem_euclid(360.0);
        d.min(360.0 - d)
    }

    #[test]
    fn oklch_known_colors() {
        assert_eq!(oklch_to_srgb(1.0, 0.0, 0.0), Color32::from_rgb(255, 255, 255));
        assert_eq!(oklch_to_srgb(0.0, 0.0, 0.0), Color32::from_rgb(0, 0, 0));
        // Pure sRGB red is about L 0.628, C 0.258, hue 29.2
        let red = oklch_to_srgb(0.628, 0.2577, 29.23);
        assert!(red.r() >= 250 && red.g() <= 5 && red.b() <= 5, "{red:?}");
        // Far outside the gamut: clamped, not wrapped
        let c = oklch_to_srgb(0.5, 0.5, 140.0);
        assert!(c.g() > c.r() && c.g() > c.b());
        // Round trip
        let back = {
            let (l, a, b) = srgb_to_oklab(Color32::from_rgb(70, 120, 200));
            oklab_to_srgb(l, a, b)
        };
        assert_eq!(back, Color32::from_rgb(70, 120, 200));
    }

    #[test]
    fn velocity_color_runs_from_blue_over_green_and_yellow_to_red() {
        let hue = |v: u8| oklch(velocity_color(v)).2;
        // Soft is blue, loud is orange-red
        assert!((200.0..=280.0).contains(&hue(1)), "{}", hue(1));
        assert!(hue(127) < 45.0 || hue(127) > 340.0, "{}", hue(127));
        // Mid velocities are green to yellow
        assert!((85.0..=170.0).contains(&hue(64)), "{}", hue(64));
        // The hue only goes one way as the velocity grows
        let hues: Vec<f32> = (1..=127u8).map(hue).collect();
        assert!(hues.windows(2).all(|w| w[1] <= w[0] + 1.0), "not monotonic");
        assert!(hues[0] - hues[126] > 180.0);
        // Every step is a different color from its neighbour two steps away
        assert!((1..=125u8).all(|v| velocity_color(v) != velocity_color(v + 2)));
    }

    #[test]
    fn velocity_colors_look_equally_bright_and_calm() {
        for v in 1..=127u8 {
            let c = velocity_color(v);
            let (l, chroma, _) = oklch(c);
            assert!((l - VELOCITY_L).abs() <= 0.02, "{v}: L {l}");
            assert!((0.05..=VELOCITY_C + 0.01).contains(&chroma), "{v}: C {chroma}");
            // Far lighter than the roll's gray rows (about 50-70 of 255)
            let luma = 0.299 * c.r() as f32 + 0.587 * c.g() as f32 + 0.114 * c.b() as f32;
            assert!(luma >= 120.0, "{v}: {luma}");
        }
        // Velocity 0 and above 127 do not panic
        let _ = (velocity_color(0), velocity_color(255));
    }

    #[test]
    fn octave_rows_keep_their_lightness_and_take_a_hint_of_color() {
        for row in [Color32::from_rgb(68, 68, 68), Color32::from_rgb(53, 53, 53), Color32::from_rgb(66, 68, 72)] {
            let (l0, ..) = srgb_to_oklab(row);
            for pitch in 0..=127u8 {
                let (l, c, _) = oklch(octave_tint(row, pitch));
                assert!((l - l0).abs() <= 0.006, "{row:?} {pitch}: L {l} vs {l0}");
                assert!((0.02..=0.036).contains(&c), "{pitch}: C {c}");
            }
        }
    }

    #[test]
    fn a_whole_octave_c_to_b_has_one_tint_and_it_changes_at_c() {
        let row = Color32::from_rgb(68, 68, 68);
        for octave in 0..=10u8 {
            let base = octave * 12;
            let tint = octave_tint(row, base);
            for pitch in base..(base + 12).min(128) {
                assert_eq!(octave_tint(row, pitch), tint, "octave {octave} pitch {pitch}");
            }
            if base >= 12 {
                // B of the octave below is not the same color as this C
                assert_ne!(octave_tint(row, base - 1), tint, "boundary at {base}");
            }
        }
    }

    #[test]
    fn neighbouring_octaves_differ_in_hue_and_no_two_octaves_share_one() {
        for o in 0..10u8 {
            let gap = hue_gap(octave_hue(o * 12), octave_hue((o + 1) * 12));
            assert!(gap >= 25.0, "octave {o}: {gap}");
        }
        for a in 0..=10u8 {
            for b in a + 1..=10 {
                assert!(hue_gap(octave_hue(a * 12), octave_hue(b * 12)) >= 25.0, "{a} {b}");
            }
        }
        // The tint is by pitch alone: any scroll position paints the same row the same
        let row = Color32::from_rgb(68, 68, 68);
        assert_eq!(octave_tint(row, 60), octave_tint(row, 71));
    }
}
