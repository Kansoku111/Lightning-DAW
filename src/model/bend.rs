//! Bend markers: points of an audio file that can be dragged in time, stretching
//! the audio around them. They belong to the file, so every event playing it
//! follows. Events keep their positions in the stretched file.

use crate::model::session::Session;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Markers closer than this (seconds) would be one.
const GAP: f64 = 0.02;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BendMarker {
    /// Seconds into the file as it was recorded
    pub source: f64,
    /// Seconds into the file as it plays
    pub time: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bend {
    pub path: PathBuf,
    /// Ascending, in both times
    pub markers: Vec<BendMarker>,
}

/// Where the material heard at `time` is in the recorded file.
fn source_at(markers: &[BendMarker], duration: f64, time: f64) -> f64 {
    let mut before = (0.0, 0.0);
    for m in markers {
        if time < m.time {
            return before.1 + (time - before.0) * (m.source - before.1) / (m.time - before.0);
        }
        before = (m.time, m.source);
    }
    let span = (duration - before.0).max(1e-9);
    before.1 + (time - before.0) * (duration - before.1) / span
}

/// The times marker `index` may be at without passing its neighbours.
fn room(markers: &[BendMarker], index: usize, duration: f64) -> (f64, f64) {
    let low = index.checked_sub(1).map_or(0.0, |i| markers[i].time);
    let high = markers.get(index + 1).map_or(duration, |m| m.time);
    (low + GAP, (high - GAP).max(low + GAP))
}

impl Session {
    pub fn bend_markers(&self, path: &Path) -> &[BendMarker] {
        self.bends
            .iter()
            .find(|b| b.path == path)
            .map_or(&[], |b| &b.markers)
    }

    fn bend_mut(&mut self, path: &Path) -> Option<&mut Bend> {
        self.bends.iter_mut().find(|b| b.path == path)
    }

    /// A marker where the file is heard at `time`. None when one is there already
    /// or that is an end of the file.
    pub fn add_bend(&mut self, path: &Path, time: f64, duration: f64) -> Option<usize> {
        let markers = self.bend_markers(path);
        if time < GAP
            || time > duration - GAP
            || markers.iter().any(|m| (m.time - time).abs() < GAP)
        {
            return None;
        }
        let marker = BendMarker {
            source: source_at(markers, duration, time),
            time,
        };
        if self.bend_mut(path).is_none() {
            self.bends.push(Bend {
                path: path.to_path_buf(),
                markers: Vec::new(),
            });
        }
        let markers = &mut self.bend_mut(path)?.markers;
        let index = markers.partition_point(|m| m.time < time);
        markers.insert(index, marker);
        Some(index)
    }

    /// Drags a marker: the audio on both sides is stretched to follow.
    pub fn move_bend(&mut self, path: &Path, index: usize, to: f64, duration: f64) {
        if let Some(b) = self.bend_mut(path).filter(|b| index < b.markers.len()) {
            let (low, high) = room(&b.markers, index, duration);
            b.markers[index].time = to.clamp(low, high);
        }
    }

    /// Puts a marker somewhere else without changing what is heard.
    pub fn relocate_bend(&mut self, path: &Path, index: usize, to: f64, duration: f64) {
        if let Some(b) = self.bend_mut(path).filter(|b| index < b.markers.len()) {
            let (low, high) = room(&b.markers, index, duration);
            let time = to.clamp(low, high);
            b.markers.remove(index);
            let source = source_at(&b.markers, duration, time);
            b.markers.insert(index, BendMarker { source, time });
        }
    }

    /// Back to where the material was recorded.
    pub fn reset_bend(&mut self, path: &Path, index: usize, duration: f64) {
        let source = self.bend_markers(path).get(index).map(|m| m.source);
        if let Some(source) = source {
            self.move_bend(path, index, source, duration);
        }
    }

    pub fn remove_bend(&mut self, path: &Path, index: usize) {
        if let Some(b) = self.bend_mut(path).filter(|b| index < b.markers.len()) {
            b.markers.remove(index);
        }
        self.bends.retain(|b| !b.markers.is_empty());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_one_marker_leaves_the_others() {
        let mut s = Session::new_song();
        let p = Path::new("a.wav");
        assert_eq!(s.add_bend(p, 4.0, 10.0), Some(0));
        assert_eq!(s.add_bend(p, 2.0, 10.0), Some(0));
        assert_eq!(s.add_bend(p, 2.01, 10.0), None);
        assert_eq!(s.add_bend(p, 9.999, 10.0), None);
        // It stops short of its neighbour
        s.move_bend(p, 0, 7.0, 10.0);
        let m = s.bend_markers(p);
        assert!((m[0].time - 3.98).abs() < 1e-9 && m[0].source == 2.0);
        s.reset_bend(p, 0, 10.0);
        assert_eq!(s.bend_markers(p)[0].time, 2.0);
    }

    #[test]
    fn a_new_marker_takes_the_stretching_into_account() {
        let mut s = Session::new_song();
        let p = Path::new("a.wav");
        s.add_bend(p, 4.0, 10.0);
        s.move_bend(p, 0, 8.0, 10.0);
        // Heard at 4 s: halfway to the marker, so recorded at 2 s
        let i = s.add_bend(p, 4.0, 10.0).unwrap();
        assert_eq!(s.bend_markers(p)[i].source, 2.0);
        // Relocating changes which material it holds, not how it sounds
        s.relocate_bend(p, i, 6.0, 10.0);
        assert_eq!(s.bend_markers(p)[i].source, 3.0);
        s.remove_bend(p, 1);
        s.remove_bend(p, 0);
        assert!(s.bends.is_empty());
    }
}
