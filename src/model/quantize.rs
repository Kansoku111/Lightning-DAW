//! Quantize: the stored settings (programs A–G), and moving notes / events to the
//! grid in a way Restore Timing can take back.

use crate::model::session::{ClipContent, ClipId, MidiNote, Session};
use serde::{Deserialize, Serialize};

pub const PROGRAMS: usize = 7;

/// Studio One's quantize programs. Each keeps its own grid, in beats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Quantize {
    pub programs: [f64; PROGRAMS],
    pub current: usize,
}

impl Default for Quantize {
    fn default() -> Self {
        Self {
            programs: [0.25, 0.5, 1.0, 2.0, 4.0, 0.125, 0.25],
            current: 0,
        }
    }
}

impl Quantize {
    /// The grid of the current program.
    pub fn grid(&self) -> f64 {
        self.programs[self.current.min(PROGRAMS - 1)].max(1.0 / 64.0)
    }

    pub fn set_grid(&mut self, grid: f64) {
        self.programs[self.current.min(PROGRAMS - 1)] = grid;
    }

    pub fn letter(program: usize) -> char {
        (b'A' + program.min(PROGRAMS - 1) as u8) as char
    }
}

/// "1/16" for a grid in beats.
pub fn grid_name(grid: f64) -> String {
    format!("1/{}", (4.0 / grid).round() as u32)
}

/// Moves `start` (song position `base + start`) toward the grid by `strength`;
/// `moved` collects how far, for Restore Timing.
fn pull(start: &mut f64, moved: &mut f64, base: f64, grid: f64, strength: f64) {
    let at = base + *start;
    let target = (at / grid).round() * grid;
    let new = (at + (target - at) * strength - base).max(0.0);
    *moved += new - *start;
    *start = new;
}

/// Takes back what quantizing moved; moves made by hand since then stay.
fn put_back(start: &mut f64, moved: &mut f64) {
    *start = (*start - *moved).max(0.0);
    *moved = 0.0;
}

impl MidiNote {
    pub fn quantize(&mut self, clip_start: f64, grid: f64, strength: f64) {
        pull(&mut self.start, &mut self.quantized_by, clip_start, grid, strength);
    }

    pub fn restore_timing(&mut self) {
        put_back(&mut self.start, &mut self.quantized_by);
    }
}

impl Session {
    /// Quantize in the arrangement: the notes of instrument parts, the position of
    /// audio events.
    pub fn quantize_events(&mut self, ids: &[ClipId], grid: f64, strength: f64) {
        for &id in ids {
            let Some(c) = self.find_clip_mut(id) else {
                continue;
            };
            let clip_start = c.start;
            match &mut c.content {
                // A pattern is on its steps already
                ClipContent::Midi { .. } if c.pattern.is_some() => {}
                ClipContent::Midi { notes } => {
                    for n in notes {
                        n.quantize(clip_start, grid, strength);
                    }
                    self.sync_shared(id);
                }
                ClipContent::Audio { .. } => {
                    pull(&mut c.start, &mut c.quantized_by, 0.0, grid, strength);
                }
            }
        }
    }

    pub fn restore_event_timing(&mut self, ids: &[ClipId]) {
        for &id in ids {
            let Some(c) = self.find_clip_mut(id) else {
                continue;
            };
            match &mut c.content {
                ClipContent::Midi { notes } => {
                    for n in notes {
                        n.restore_timing();
                    }
                    self.sync_shared(id);
                }
                ClipContent::Audio { .. } => put_back(&mut c.start, &mut c.quantized_by),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restore_takes_back_only_what_quantizing_moved() {
        let mut n = MidiNote::new(60, 0.9, 0.5, 100);
        n.quantize(4.0, 1.0, 0.5);
        assert!((n.start - 0.95).abs() < 1e-9);
        n.quantize(4.0, 1.0, 1.0);
        assert!((n.start - 1.0).abs() < 1e-9);
        // Moved by hand afterwards: that move stays
        n.start += 2.0;
        n.restore_timing();
        assert!((n.start - 2.9).abs() < 1e-9);
        assert_eq!(n.quantized_by, 0.0);
    }

    #[test]
    fn programs_keep_their_own_grid() {
        let mut q = Quantize::default();
        assert_eq!(grid_name(q.grid()), "1/16");
        q.current = 1;
        q.set_grid(4.0);
        assert_eq!((grid_name(q.grid()).as_str(), Quantize::letter(q.current)), ("1/1", 'B'));
        q.current = 0;
        assert_eq!(q.grid(), 0.25);
    }
}
