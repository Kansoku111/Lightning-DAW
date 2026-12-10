//! Song markers and the positions the cursor jumps between.

use crate::model::session::{Session, TrackId, BEATS_PER_BAR};
use serde::{Deserialize, Serialize};

/// Positions closer than this are the same place.
const SAME: f64 = 1e-6;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Marker {
    pub id: u32,
    pub beat: f64,
    /// Empty: the marker is shown by its number
    #[serde(default)]
    pub name: String,
}

fn first_after(positions: impl Iterator<Item = f64>, pos: f64) -> Option<f64> {
    positions.filter(|p| *p > pos + SAME).reduce(f64::min)
}

fn last_before(positions: impl Iterator<Item = f64>, pos: f64) -> Option<f64> {
    positions.filter(|p| *p < pos - SAME).reduce(f64::max)
}

impl Session {
    /// Puts a marker at `beat`; None when one is already there.
    pub fn add_marker(&mut self, beat: f64, name: &str) -> Option<u32> {
        let beat = beat.max(0.0);
        if self.markers.iter().any(|m| (m.beat - beat).abs() < SAME) {
            return None;
        }
        self.next_marker_id += 1;
        let id = self.next_marker_id;
        self.markers.push(Marker {
            id,
            beat,
            name: name.to_string(),
        });
        self.sort_markers();
        Some(id)
    }

    /// Markers are numbered in song order.
    pub fn sort_markers(&mut self) {
        self.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
    }

    pub fn marker_label(&self, index: usize) -> String {
        match self.markers.get(index) {
            Some(m) if !m.name.is_empty() => m.name.clone(),
            _ => (index + 1).to_string(),
        }
    }

    /// Start marker, markers and end marker. Like Studio One the song always has
    /// its start and end, also before they are set.
    fn marker_positions(&self) -> impl Iterator<Item = f64> + '_ {
        self.markers
            .iter()
            .map(|m| m.beat)
            .chain([self.start_position(), self.end_position()])
    }

    pub fn next_marker(&self, pos: f64) -> Option<f64> {
        first_after(self.marker_positions(), pos)
    }

    pub fn previous_marker(&self, pos: f64) -> Option<f64> {
        last_before(self.marker_positions(), pos)
    }

    pub fn last_event_end(&self) -> f64 {
        self.tracks
            .iter()
            .flat_map(|t| t.clips.iter().map(|c| c.end()))
            .fold(0.0, f64::max)
    }

    /// Where "go to the start" goes: the start marker, or the very beginning.
    pub fn start_position(&self) -> f64 {
        self.song_start.unwrap_or(0.0)
    }

    /// Where "go to the end" goes: the end marker, or the end of the last event.
    pub fn end_position(&self) -> f64 {
        self.song_end.unwrap_or_else(|| self.last_event_end())
    }

    /// Events of `tracks`, or of every track when those hold none.
    fn events_of(&self, tracks: &[TrackId]) -> Vec<(f64, f64)> {
        let of = |only: Option<&[TrackId]>| -> Vec<(f64, f64)> {
            self.tracks
                .iter()
                .filter(|t| only.is_none_or(|ids| ids.contains(&t.id)))
                .flat_map(|t| t.clips.iter().map(|c| (c.start, c.end())))
                .collect()
        };
        let picked = of(Some(tracks));
        if picked.is_empty() {
            of(None)
        } else {
            picked
        }
    }

    pub fn next_event_start(&self, pos: f64, tracks: &[TrackId]) -> Option<f64> {
        first_after(self.events_of(tracks).into_iter().map(|e| e.0), pos)
    }

    pub fn previous_event_start(&self, pos: f64, tracks: &[TrackId]) -> Option<f64> {
        last_before(self.events_of(tracks).into_iter().map(|e| e.0), pos)
    }

    /// Studio One "previous hotspot": the nearest event edge, marker or loop
    /// locator before `pos`, or the beginning of the song.
    pub fn previous_hotspot(&self, pos: f64, tracks: &[TrackId]) -> Option<f64> {
        let edges = self.events_of(tracks).into_iter().flat_map(|e| [e.0, e.1]);
        let all = edges
            .chain(self.marker_positions())
            .chain([0.0, self.loop_start, self.loop_end]);
        last_before(all, pos)
    }
}

/// A typed position: "bar", "bar.beat", "bar.beat.16th" (counted from 1) or
/// "minutes:seconds". Returns beats from the start of the song.
pub fn parse_position(text: &str, bpm: f32) -> Option<f64> {
    let text = text.trim();
    if let Some((min, sec)) = text.split_once(':') {
        let min: f64 = min.trim().parse().ok().filter(|v| *v >= 0.0)?;
        let sec: f64 = sec.trim().parse().ok().filter(|v| *v >= 0.0)?;
        let beats = (min * 60.0 + sec) * bpm.max(1.0) as f64 / 60.0;
        return beats.is_finite().then_some(beats);
    }
    let mut parts = text.split('.').map(|p| p.trim().parse::<u32>().ok().filter(|v| *v >= 1));
    let bar = parts.next()??;
    let beat = parts.next().unwrap_or(Some(1))?;
    let sixteenth = parts.next().unwrap_or(Some(1))?;
    if parts.next().is_some() {
        return None;
    }
    Some((bar - 1) as f64 * BEATS_PER_BAR + (beat - 1) as f64 + (sixteenth - 1) as f64 / 4.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{Clip, ClipContent, TrackKind};

    fn song_with_events() -> Session {
        let mut s = Session::new_song();
        for (name, events) in [("a", vec![(4.0, 4.0), (16.0, 2.0)]), ("b", vec![(10.0, 1.0)])] {
            let mut t = s.create_track(name, TrackKind::Instrument);
            for (start, length) in events {
                t.clips.push(Clip {
                    id: s.alloc_clip_id(),
                    name: name.into(),
                    start,
                    length,
                    muted: false,
                    shared: None,
                    content: ClipContent::Midi { notes: Vec::new() },
                    quantized_by: 0.0,
                    gain_db: 0.0,
                    fade_in: 0.0,
                    fade_out: 0.0,
                    fx: Vec::new(),
                    melodyne: None,
                    pattern: None,
                    controls: Vec::new(),
                });
            }
            s.tracks.push(t);
        }
        s
    }

    #[test]
    fn markers_are_numbered_in_song_order_and_never_stack() {
        let mut s = Session::new_song();
        s.add_marker(8.0, "");
        s.add_marker(4.0, "Verse");
        assert_eq!(s.add_marker(8.0, "again"), None);
        assert_eq!((s.marker_label(0), s.marker_label(1)), ("Verse".into(), "2".into()));
        assert_eq!(s.next_marker(0.0), Some(4.0));
        assert_eq!(s.next_marker(4.0), Some(8.0));
        assert_eq!(s.previous_marker(8.0), Some(4.0));
        // Like Studio One the song always has its start and end markers: with
        // none set they are the beginning and the end of the last event
        assert_eq!(s.previous_marker(4.0), Some(0.0));
        assert_eq!(s.previous_marker(0.0), None);
        s.song_end = Some(32.0);
        assert_eq!(s.next_marker(8.0), Some(32.0));
    }

    #[test]
    fn start_and_end_count_as_markers_without_any_set() {
        let s = song_with_events();
        assert!(s.markers.is_empty() && s.song_start.is_none() && s.song_end.is_none());
        assert_eq!(s.previous_marker(9.0), Some(0.0));
        assert_eq!(s.next_marker(9.0), Some(18.0));
        assert_eq!(s.next_marker(18.0), None);
    }

    #[test]
    fn events_and_hotspots_follow_the_selected_tracks() {
        let mut s = song_with_events();
        let a = s.tracks[0].id;
        assert_eq!(s.next_event_start(4.0, &[a]), Some(16.0));
        assert_eq!(s.previous_event_start(16.0, &[a]), Some(4.0));
        // Nothing on the selection (Main): every track counts
        assert_eq!(s.next_event_start(4.0, &[0]), Some(10.0));
        assert_eq!(s.previous_hotspot(17.0, &[a]), Some(16.0));
        s.loop_start = 0.0;
        s.loop_end = 12.0;
        assert_eq!(s.previous_hotspot(13.0, &[a]), Some(12.0));
        assert_eq!(s.previous_hotspot(0.0, &[a]), None);
        assert_eq!(s.end_position(), 18.0);
        s.song_end = Some(40.0);
        assert_eq!(s.end_position(), 40.0);
    }

    #[test]
    fn typed_positions() {
        assert_eq!(parse_position("1", 120.0), Some(0.0));
        assert_eq!(parse_position(" 3.2 ", 120.0), Some(9.0));
        assert_eq!(parse_position("2.1.3", 120.0), Some(4.5));
        assert_eq!(parse_position("1:30", 120.0), Some(180.0));
        assert_eq!(parse_position("0", 120.0), None);
        assert_eq!(parse_position("2.x", 120.0), None);
        assert_eq!(parse_position("", 120.0), None);
    }

    #[test]
    fn markers_survive_saving_and_old_songs_have_none() {
        let mut s = song_with_events();
        s.add_marker(12.0, "Chorus");
        s.song_start = Some(4.0);
        s.play_start = Some(8.0);
        s.play_start_enabled = true;
        s.return_on_stop = false;
        let json = serde_json::to_string(&s).unwrap();
        let back: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(back.markers, s.markers);
        assert_eq!((back.song_start, back.play_start), (Some(4.0), Some(8.0)));
        assert!(back.play_start_enabled && !back.return_on_stop);

        let mut old: serde_json::Value = serde_json::from_str(&json).unwrap();
        for key in [
            "markers",
            "next_marker_id",
            "song_start",
            "song_end",
            "play_start",
            "play_start_enabled",
            "stop_returns",
        ] {
            old.as_object_mut().unwrap().remove(key);
        }
        let old: Session = serde_json::from_value(old).unwrap();
        assert!(old.markers.is_empty() && old.song_start.is_none() && old.return_on_stop);
    }
}
