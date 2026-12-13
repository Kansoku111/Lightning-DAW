//! Zoom states of a timeline view: history (Undo / Redo Zoom), the stored state
//! (Z / Shift+Z) and "zoom to ..." which goes back when pressed again.

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy)]
pub struct Zoom {
    pub px_per_beat: f32,
    pub scroll_beats: f64,
    pub row_h: f32,
    pub scroll_y: f32,
}

impl Zoom {
    /// Equal as far as the eye can tell (scrolling clamps by fractions).
    fn same(&self, other: &Zoom) -> bool {
        (self.px_per_beat - other.px_per_beat).abs() < 0.01
            && (self.scroll_beats - other.scroll_beats).abs() < 0.01
            && (self.row_h - other.row_h).abs() < 0.5
            && (self.scroll_y - other.scroll_y).abs() < 1.0
    }
}

/// A view that zooms: the arrangement and the editor.
pub trait Zoomable {
    fn zoom(&self) -> Zoom;
    fn set_zoom(&mut self, z: Zoom);
    fn zooms(&mut self) -> &mut ZoomHistory;
}

/// Ctrl zooms row height, Ctrl+Shift zooms time. Read the modifiers of each
/// notch: egui turns Shift-wheel sideways before smoothing Ctrl zoom.
pub fn wheel_zoom(i: &egui::InputState) -> egui::Vec2 {
    if let Some(touch) = i.multi_touch() {
        return egui::vec2(touch.zoom_delta, 1.0);
    }
    let mut zoom = egui::Vec2::splat(1.0);
    for event in &i.events {
        match event {
            egui::Event::MouseWheel { unit, delta, modifiers }
                if modifiers.ctrl || modifiers.command =>
            {
                let d = delta.y + delta.x;
                let factor = match unit {
                    egui::MouseWheelUnit::Point => (d / 200.0).exp(),
                    _ => 1.15_f32.powf(d),
                };
                if modifiers.shift {
                    zoom.x *= factor;
                } else {
                    zoom.y *= factor;
                }
            }
            // Native pinch gestures still zoom the timeline.
            egui::Event::Zoom(factor) => zoom.x *= factor,
            _ => {}
        }
    }
    zoom
}

/// Wheel zooming within this time is one step of the history.
const GESTURE: Duration = Duration::from_millis(500);
const KEPT: usize = 50;

#[derive(Debug, Default)]
pub struct ZoomHistory {
    undo: Vec<Zoom>,
    redo: Vec<Zoom>,
    stored: Option<Zoom>,
    /// What was shown before jumping to the stored state
    before_stored: Option<Zoom>,
    /// Before the last "zoom to ...", and what that showed
    fitted: Option<(Zoom, Zoom)>,
    last_gesture: Option<Instant>,
}

impl ZoomHistory {
    /// Call with the state about to be left.
    pub fn record(&mut self, before: Zoom) {
        self.undo.push(before);
        if self.undo.len() > KEPT {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.last_gesture = None;
    }

    pub fn record_gesture(&mut self, before: Zoom, now: Instant) {
        if self.last_gesture.is_none_or(|t| now.duration_since(t) > GESTURE) {
            self.record(before);
        }
        self.last_gesture = Some(now);
    }

    pub fn undo(&mut self, current: Zoom) -> Option<Zoom> {
        let to = self.undo.pop()?;
        self.redo.push(current);
        self.last_gesture = None;
        Some(to)
    }

    pub fn redo(&mut self, current: Zoom) -> Option<Zoom> {
        let to = self.redo.pop()?;
        self.undo.push(current);
        self.last_gesture = None;
        Some(to)
    }

    pub fn store(&mut self, current: Zoom) {
        self.stored = Some(current);
        self.before_stored = None;
    }

    /// Switches between the stored state and the one before it.
    pub fn toggle_stored(&mut self, current: Zoom) -> Option<Zoom> {
        let stored = self.stored?;
        let to = if current.same(&stored) {
            self.before_stored?
        } else {
            self.before_stored = Some(current);
            stored
        };
        self.record(current);
        Some(to)
    }

    /// "Zoom to ...": shows `target`; asked for again while it is shown, goes back.
    pub fn fit(&mut self, current: Zoom, target: Zoom) -> Zoom {
        let back = self
            .fitted
            .filter(|(_, shown)| shown.same(&target) && current.same(shown))
            .map(|(before, _)| before);
        self.record(current);
        match back {
            Some(before) => {
                self.fitted = None;
                before
            }
            None => {
                self.fitted = Some((current, target));
                target
            }
        }
    }
}

/// Drive the same wheel gestures through both views, including egui's scroll tail.
#[cfg(test)]
pub fn check_wheel_axes(pos: egui::Pos2, mut frame: impl FnMut(Vec<egui::Event>) -> Zoom) {
    use egui::{Event, Modifiers, MouseWheelUnit};
    let mut before = frame(vec![Event::PointerMoved(pos)]);
    for (ctrl, shift) in [(true, false), (true, true), (false, true), (false, false)] {
        let mut after = frame(vec![Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: egui::vec2(0.0, if ctrl { 1.0 } else { -1.0 }),
            modifiers: Modifiers { ctrl, command: ctrl, shift, ..Default::default() },
        }]);
        for _ in 0..40 {
            after = frame(Vec::new());
        }
        assert_eq!(after.row_h > before.row_h, ctrl && !shift);
        assert_eq!(after.px_per_beat > before.px_per_beat, ctrl && shift);
        if !ctrl {
            assert_eq!(after.scroll_beats > before.scroll_beats, shift);
            assert_eq!(after.scroll_y > before.scroll_y, !shift);
        }
        before = after;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(px_per_beat: f32) -> Zoom {
        Zoom {
            px_per_beat,
            scroll_beats: 0.0,
            row_h: 48.0,
            scroll_y: 0.0,
        }
    }

    #[test]
    fn ctrl_wheel_zooms_rows_and_shift_switches_to_time() {
        let wheel = |ctrl, shift, y| {
            let mut i = egui::InputState::default();
            i.events.push(egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: egui::vec2(0.0, y),
                modifiers: egui::Modifiers { ctrl, shift, ..Default::default() },
            });
            wheel_zoom(&i)
        };
        assert_eq!(wheel(true, true, 1.0), egui::vec2(1.15, 1.0));
        assert!(wheel(true, true, -1.0).x < 1.0);
        assert_eq!(wheel(true, false, 1.0), egui::vec2(1.0, 1.15));
        assert!(wheel(true, false, -1.0).y < 1.0);
        assert_eq!(wheel(false, true, 1.0), egui::Vec2::splat(1.0));
    }

    #[test]
    fn undo_redo_and_one_step_per_wheel_gesture() {
        let mut h = ZoomHistory::default();
        let start = Instant::now();
        h.record_gesture(z(10.0), start);
        h.record_gesture(z(11.0), start + Duration::from_millis(100));
        h.record_gesture(z(12.0), start + Duration::from_millis(200));
        assert_eq!(h.undo(z(13.0)).unwrap().px_per_beat, 10.0);
        assert!(h.undo(z(10.0)).is_none());
        assert_eq!(h.redo(z(10.0)).unwrap().px_per_beat, 13.0);
        // A new zoom drops what could be redone
        h.undo(z(13.0));
        h.record(z(10.0));
        assert!(h.redo(z(20.0)).is_none());
    }

    #[test]
    fn stored_state_and_fit_toggle_back() {
        let mut h = ZoomHistory::default();
        assert!(h.toggle_stored(z(10.0)).is_none());
        h.store(z(40.0));
        assert_eq!(h.toggle_stored(z(10.0)).unwrap().px_per_beat, 40.0);
        assert_eq!(h.toggle_stored(z(40.0)).unwrap().px_per_beat, 10.0);

        assert_eq!(h.fit(z(10.0), z(99.0)).px_per_beat, 99.0);
        assert_eq!(h.fit(z(99.0), z(99.0)).px_per_beat, 10.0);
        // Fitting something else does not go back
        assert_eq!(h.fit(z(10.0), z(99.0)).px_per_beat, 99.0);
        assert_eq!(h.fit(z(99.0), z(55.0)).px_per_beat, 55.0);
    }
}
