use crate::theme::{mix_color, S1Colors};
use egui::Color32;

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
