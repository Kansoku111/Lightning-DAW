//! Moving between tracks in the piano roll (Domino): each track keeps the keys
//! it was showing; time and zoom are shared.

use crate::model::session::TrackId;
use std::collections::HashMap;

/// The pitch in the middle of a view `height` high, scrolled `scroll_y` down
/// with rows `row_h` high (fractions: between two rows).
pub fn centre(scroll_y: f32, row_h: f32, height: f32) -> f32 {
    127.5 - (scroll_y + height / 2.0) / row_h
}

/// The scroll that puts `pitch` in the middle.
pub fn scroll_for(pitch: f32, row_h: f32, height: f32) -> f32 {
    ((127.5 - pitch) * row_h - height / 2.0).max(0.0)
}

/// The middle pitch each track was left at.
#[derive(Debug, Clone, Default)]
pub struct KeyMemory {
    centres: HashMap<TrackId, f32>,
}

impl KeyMemory {
    pub fn leave(&mut self, track: TrackId, scroll_y: f32, row_h: f32, height: f32) {
        self.centres.insert(track, centre(scroll_y, row_h, height));
    }

    /// The scroll to show `track` with, if it was shown before.
    pub fn enter(&self, track: TrackId, row_h: f32, height: f32) -> Option<f32> {
        self.centres
            .get(&track)
            .map(|c| scroll_for(*c, row_h, height))
    }
}

/// The track `step` places from `current` in `order` (it stops at the ends).
pub fn step_track(order: &[TrackId], current: TrackId, step: i32) -> Option<TrackId> {
    let at = order.iter().position(|t| *t == current)? as i32;
    let to = (at + step).clamp(0, order.len() as i32 - 1) as usize;
    (to as i32 != at).then(|| order[to])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_track_keeps_its_keys() {
        let mut m = KeyMemory::default();
        assert_eq!(m.enter(1, 12.0, 300.0), None);
        // Left at pitch 60 in the middle
        let at60 = scroll_for(60.0, 12.0, 300.0);
        assert!((centre(at60, 12.0, 300.0) - 60.0).abs() < 1e-4);
        m.leave(1, at60, 12.0, 300.0);
        m.leave(2, scroll_for(36.0, 12.0, 300.0), 12.0, 300.0);
        // Back with taller rows: still 60 in the middle
        let back = m.enter(1, 20.0, 300.0).unwrap();
        assert!((centre(back, 20.0, 300.0) - 60.0).abs() < 1e-4);
        assert!((centre(m.enter(2, 12.0, 300.0).unwrap(), 12.0, 300.0) - 36.0).abs() < 1e-4);
        // Never above the top
        assert_eq!(scroll_for(127.5, 12.0, 300.0), 0.0);
    }

    #[test]
    fn next_and_previous_track() {
        let order = [4, 7, 9];
        assert_eq!(step_track(&order, 7, 1), Some(9));
        assert_eq!(step_track(&order, 7, -1), Some(4));
        assert_eq!(step_track(&order, 9, 1), None);
        assert_eq!(step_track(&order, 4, -3), None);
        assert_eq!(step_track(&order, 5, 1), None);
    }
}
