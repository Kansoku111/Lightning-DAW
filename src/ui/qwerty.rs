//! Studio One's QWERTY keyboard: the computer keys play notes on the tracks
//! that listen to the keyboard.

use crate::theme::S1Colors;
use crate::ui::keys::KeyPress;
use crate::vst3_host::MidiEvent;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

/// (key, semitones above the C of the octave), black keys on the row above
const KEYS: [(u8, u8); 16] = [
    (b'A', 0),
    (b'W', 1),
    (b'S', 2),
    (b'E', 3),
    (b'D', 4),
    (b'F', 5),
    (b'T', 6),
    (b'G', 7),
    (b'Y', 8),
    (b'H', 9),
    (b'U', 10),
    (b'J', 11),
    (b'K', 12),
    (b'O', 13),
    (b'L', 14),
    (b'P', 15),
];
/// Held-key id of the note played with the mouse
const MOUSE: u16 = 0;

pub struct Qwerty {
    /// MIDI note of the lowest key
    base: u8,
    velocity: u8,
    /// (key, note) now sounding
    held: Vec<(u16, u8)>,
}

impl Default for Qwerty {
    fn default() -> Self {
        Self {
            base: 60,
            velocity: 100,
            held: Vec::new(),
        }
    }
}

impl Qwerty {
    fn on(&mut self, key: u16, pitch: u8) -> MidiEvent {
        self.held.push((key, pitch));
        MidiEvent::NoteOn {
            channel: 0,
            note: pitch,
            velocity: self.velocity as f32 / 127.0,
        }
    }

    fn off(&mut self, key: u16) -> Option<MidiEvent> {
        let at = self.held.iter().position(|h| h.0 == key)?;
        let (_, note) = self.held.remove(at);
        Some(MidiEvent::NoteOff {
            channel: 0,
            note,
            velocity: 0.0,
        })
    }

    /// What a key does: None leaves it to the shortcuts. Z / X move the octave,
    /// C / V the velocity.
    pub fn key(&mut self, press: &KeyPress) -> Option<Vec<MidiEvent>> {
        if !press.down {
            return self.off(press.vk).map(|e| vec![e]);
        }
        let m = press.mods;
        if m.ctrl || m.alt || m.shift {
            return None;
        }
        let letter = u8::try_from(press.vk).ok()?;
        let note = KEYS.iter().find(|k| k.0 == letter).map(|k| k.1);
        if note.is_none() && !b"ZXCV".contains(&letter) {
            return None;
        }
        if press.repeat || self.held.iter().any(|h| h.0 == press.vk) {
            return Some(Vec::new());
        }
        if let Some(up) = note {
            let pitch = (self.base as u16 + up as u16).min(127) as u8;
            return Some(vec![self.on(press.vk, pitch)]);
        }
        match letter {
            b'Z' => self.base = self.base.saturating_sub(12),
            b'X' => self.base = (self.base + 12).min(108),
            b'C' => self.velocity = self.velocity.saturating_sub(10).max(1),
            _ => self.velocity = (self.velocity + 10).min(127),
        }
        Some(Vec::new())
    }

    pub fn release_all(&mut self) -> Vec<MidiEvent> {
        let keys: Vec<u16> = self.held.iter().map(|h| h.0).collect();
        keys.into_iter().filter_map(|k| self.off(k)).collect()
    }

    /// The little keyboard. Returns what the mouse played; `open` is cleared by
    /// its close button.
    pub fn draw(&mut self, ctx: &egui::Context, open: &mut bool) -> Vec<MidiEvent> {
        const WHITE: Vec2 = Vec2::new(26.0, 76.0);
        const BLACK: Vec2 = Vec2::new(17.0, 46.0);
        let mut events = Vec::new();
        egui::Window::new("キーボード")
            .open(open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -40.0])
            .show(ctx, |ui| {
                let whites = KEYS.iter().filter(|k| !is_black(k.1)).count();
                let (area, resp) = ui.allocate_exact_size(
                    Vec2::new(whites as f32 * WHITE.x, WHITE.y),
                    Sense::click_and_drag(),
                );
                // Black keys are drawn over, and hit before, the white ones
                let mut keys: Vec<(u8, u8, Rect)> = Vec::new();
                let mut x = area.left();
                for &(letter, up) in &KEYS {
                    if is_black(up) {
                        let r = Rect::from_min_size(Pos2::new(x - BLACK.x / 2.0, area.top()), BLACK);
                        keys.push((letter, up, r));
                    } else {
                        let r = Rect::from_min_size(Pos2::new(x, area.top()), WHITE);
                        keys.insert(0, (letter, up, r));
                        x += WHITE.x;
                    }
                }
                let pointed = resp
                    .interact_pointer_pos()
                    .filter(|_| resp.is_pointer_button_down_on())
                    .and_then(|p| keys.iter().rev().find(|k| k.2.contains(p)))
                    .map(|k| (self.base as u16 + k.1 as u16).min(127) as u8);
                let playing = self.held.iter().find(|h| h.0 == MOUSE).map(|h| h.1);
                if pointed != playing {
                    events.extend(self.off(MOUSE));
                    if let Some(pitch) = pointed {
                        events.push(self.on(MOUSE, pitch));
                    }
                }
                let painter = ui.painter();
                for &(letter, up, r) in &keys {
                    let pitch = (self.base as u16 + up as u16).min(127) as u8;
                    let down = self.held.iter().any(|h| h.1 == pitch);
                    let black = is_black(up);
                    let fill = match (down, black) {
                        (true, _) => S1Colors::ACCENT_BLUE,
                        (false, true) => Color32::from_rgb(28, 30, 34),
                        (false, false) => Color32::from_rgb(222, 224, 228),
                    };
                    painter.rect_filled(r.shrink(0.5), CornerRadius::same(2), fill);
                    painter.rect_stroke(
                        r.shrink(0.5),
                        CornerRadius::same(2),
                        Stroke::new(1.0_f32, Color32::from_rgb(20, 22, 26)),
                        StrokeKind::Inside,
                    );
                    painter.text(
                        r.center_bottom() - Vec2::new(0.0, 8.0),
                        Align2::CENTER_CENTER,
                        letter as char,
                        FontId::proportional(10.0),
                        if black || down {
                            Color32::WHITE
                        } else {
                            Color32::from_rgb(70, 74, 82)
                        },
                    );
                }
                ui.horizontal(|ui| {
                    ui.label(format!("Z X   C{}", self.base as i32 / 12 - 2));
                    ui.add_space(18.0);
                    ui.label(format!("C V   {}", self.velocity));
                });
            });
        events
    }
}

fn is_black(semitone: u8) -> bool {
    matches!(semitone % 12, 1 | 3 | 6 | 8 | 10)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::keys::Mods;

    fn press(letter: u8, down: bool) -> KeyPress {
        KeyPress {
            vk: letter as u16,
            mods: Mods::default(),
            down,
            repeat: false,
            window: 0,
        }
    }

    fn note(events: Option<Vec<MidiEvent>>) -> (bool, u8) {
        match events.expect("handled")[0] {
            MidiEvent::NoteOn { note, .. } => (true, note),
            MidiEvent::NoteOff { note, .. } => (false, note),
            _ => unreachable!(),
        }
    }

    #[test]
    fn letters_play_notes_and_z_x_move_the_octave() {
        let mut q = Qwerty::default();
        assert_eq!(note(q.key(&press(b'A', true))), (true, 60));
        // Auto-repeat does not retrigger
        assert!(q.key(&press(b'A', true)).unwrap().is_empty());
        assert!(q.key(&press(b'X', true)).unwrap().is_empty());
        // Releasing ends the note that was started, not one of the new octave
        assert_eq!(note(q.key(&press(b'A', false))), (false, 60));
        assert_eq!(note(q.key(&press(b'W', true))), (true, 73));
        assert_eq!(q.release_all().len(), 1);
        // Other keys stay shortcuts, and so does Shift + a note key
        assert!(q.key(&press(b'R', true)).is_none());
        let mut shifted = press(b'A', true);
        shifted.mods.shift = true;
        assert!(q.key(&shifted).is_none());
    }
}
