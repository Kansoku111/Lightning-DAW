//! Scratch pads (Studio One): spare timelines for trying out an arrangement
//! without touching the song. A pad is shown in place of the song; the events
//! that are not on the timeline wait in the pad.

use crate::model::range::TimeRange;
use crate::model::session::{Clip, Session, TrackId, BEATS_PER_BAR};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScratchPad {
    pub id: u32,
    pub name: String,
    /// The pad's own events while the song is shown, the song's while this pad is
    #[serde(default)]
    pub parked: Vec<(TrackId, Vec<Clip>)>,
}

impl Session {
    fn pad_index(&self, id: u32) -> Option<usize> {
        self.scratch_pads.iter().position(|p| p.id == id)
    }

    fn add_scratch_pad(&mut self) -> u32 {
        self.next_pad_id += 1;
        let id = self.next_pad_id;
        let name = (1..)
            .map(|n| format!("Scratch Pad {n}"))
            .find(|name| self.scratch_pads.iter().all(|p| &p.name != name))
            .unwrap_or_default();
        self.scratch_pads.push(ScratchPad {
            id,
            name,
            parked: Vec::new(),
        });
        id
    }

    /// Exchanges the events on the timeline with the ones waiting in pad `index`.
    fn swap_pad(&mut self, index: usize) {
        let mut waiting = std::mem::take(&mut self.scratch_pads[index].parked);
        let mut leaving = Vec::new();
        for track in &mut self.tracks {
            let coming = waiting
                .iter()
                .position(|(id, _)| *id == track.id)
                .map(|i| waiting.swap_remove(i).1)
                .unwrap_or_default();
            let gone = std::mem::replace(&mut track.clips, coming);
            if !gone.is_empty() {
                leaving.push((track.id, gone));
            }
        }
        self.scratch_pads[index].parked = leaving;
    }

    /// Shows a pad, or the song (None).
    pub fn show_pad(&mut self, pad: Option<u32>) {
        if pad == self.shown_pad {
            return;
        }
        if let Some(index) = self.shown_pad.take().and_then(|id| self.pad_index(id)) {
            self.swap_pad(index);
        }
        if let Some(index) = pad.and_then(|id| self.pad_index(id)) {
            self.swap_pad(index);
            self.shown_pad = pad;
        }
    }

    pub fn delete_pad(&mut self, id: u32) {
        if self.shown_pad == Some(id) {
            self.show_pad(None);
        }
        self.scratch_pads.retain(|p| p.id != id);
    }

    /// "Copy Loop Range to Scratch Pad": what every track has between `start` and
    /// `end` goes to the end of pad `into` (the last pad, or a new one). Only
    /// while the song is shown. Returns the pad and how many events went there.
    pub fn copy_to_pad(&mut self, start: f64, end: f64, into: Option<u32>) -> Option<(u32, usize)> {
        if self.shown_pad.is_some() || end <= start {
            return None;
        }
        let ranges: Vec<TimeRange> = self
            .tracks
            .iter()
            .map(|t| TimeRange {
                track: t.id,
                start,
                end,
            })
            .collect();
        let mut pieces = self.copy_ranges(&ranges);
        if pieces.is_empty() {
            return None;
        }
        let id = into
            .filter(|id| self.pad_index(*id).is_some())
            .or_else(|| self.scratch_pads.last().map(|p| p.id))
            .unwrap_or_else(|| self.add_scratch_pad());
        let index = self.pad_index(id)?;
        let used = self.scratch_pads[index]
            .parked
            .iter()
            .flat_map(|(_, clips)| clips.iter().map(Clip::end))
            .fold(0.0, f64::max);
        let at = (used / BEATS_PER_BAR - 1e-9).ceil().max(0.0) * BEATS_PER_BAR;
        let count = pieces.len();
        for (_, clip) in &mut pieces {
            clip.id = self.alloc_clip_id();
            clip.shared = None;
            clip.start += at - start;
            for slot in &mut clip.fx {
                slot.id = self.alloc_insert_id();
            }
        }
        for (track, clip) in pieces {
            let parked = &mut self.scratch_pads[index].parked;
            match parked.iter_mut().find(|(t, _)| *t == track) {
                Some((_, clips)) => clips.push(clip),
                None => parked.push((track, vec![clip])),
            }
        }
        Some((id, count))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{ClipContent, TrackKind};

    fn song() -> (Session, TrackId) {
        let mut s = Session::new_song();
        let mut t = s.create_track("a", TrackKind::Instrument);
        let id = t.id;
        let mut c = Clip::new(s.alloc_clip_id(), "e", ClipContent::Midi { notes: Vec::new() });
        (c.start, c.length) = (4.0, 8.0);
        t.clips.push(c);
        s.tracks.push(t);
        (s, id)
    }

    fn spans(s: &Session, track: TrackId) -> Vec<(f64, f64)> {
        s.find_track(track)
            .unwrap()
            .clips
            .iter()
            .map(|c| (c.start, c.length))
            .collect()
    }

    #[test]
    fn loop_ranges_line_up_in_the_pad_and_the_song_stays() {
        let (mut s, track) = song();
        let (pad, _) = s.copy_to_pad(6.0, 9.0, None).unwrap();
        // The next one starts on the next bar
        assert_eq!(s.copy_to_pad(4.0, 6.0, Some(pad)), Some((pad, 1)));
        assert_eq!(spans(&s, track), vec![(4.0, 8.0)]);
        s.show_pad(Some(pad));
        assert_eq!(spans(&s, track), vec![(0.0, 3.0), (4.0, 2.0)]);
        // New events get ids no waiting event has
        let ids: Vec<_> = s.find_track(track).unwrap().clips.iter().map(|c| c.id).collect();
        assert!(!ids.contains(&s.alloc_clip_id()));
        assert!(s.copy_to_pad(0.0, 4.0, None).is_none());
        s.show_pad(None);
        assert_eq!(spans(&s, track), vec![(4.0, 8.0)]);
    }

    #[test]
    fn deleting_the_shown_pad_brings_the_song_back() {
        let (mut s, track) = song();
        let (pad, _) = s.copy_to_pad(4.0, 8.0, None).unwrap();
        s.show_pad(Some(pad));
        s.delete_pad(pad);
        assert!(s.scratch_pads.is_empty() && s.shown_pad.is_none());
        assert_eq!(spans(&s, track), vec![(4.0, 8.0)]);
    }
}
