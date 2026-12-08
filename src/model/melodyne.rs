//! Events edited with Melodyne (Ctrl+M / Ctrl+Alt+M).

use crate::model::session::{Clip, ClipContent, ClipId, Session, TrackId};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Audio Melodyne keeps data for. Events made from one (split, copied) go on
/// sharing it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MelodyneSource {
    pub id: u32,
    pub path: PathBuf,
}

/// An event that plays through Melodyne. Times are in seconds.
#[derive(Clone, Debug, PartialEq)]
pub struct MelodyneEvent {
    pub clip: ClipId,
    pub name: String,
    pub source: u32,
    pub path: PathBuf,
    pub track: TrackId,
    pub track_name: String,
    /// Place of the track in the song
    pub order: i32,
    /// Where the event starts in its audio
    pub offset: f64,
    pub start: f64,
    pub length: f64,
}

impl Session {
    /// The Melodyne data an event plays through. An event that has since got
    /// other audio (reversed, bounced) has none.
    pub fn melodyne_of(&self, clip: &Clip) -> Option<&MelodyneSource> {
        let id = clip.melodyne?;
        let ClipContent::Audio { path, .. } = &clip.content else {
            return None;
        };
        self.melodyne.iter().find(|s| s.id == id && &s.path == path)
    }

    /// Edit with Melodyne: gives every audio event of `ids` that has none its
    /// own data. Returns how many got it.
    pub fn add_melodyne(&mut self, ids: &[ClipId]) -> usize {
        let mut added = 0;
        for &id in ids {
            let Some((_, clip)) = self.find_clip(id) else {
                continue;
            };
            if self.melodyne_of(clip).is_some() {
                continue;
            }
            let ClipContent::Audio { path, .. } = &clip.content else {
                continue;
            };
            let path = path.clone();
            self.next_melodyne_id += 1;
            let source = self.next_melodyne_id;
            self.melodyne.push(MelodyneSource { id: source, path });
            if let Some(clip) = self.find_clip_mut(id) {
                clip.melodyne = Some(source);
                added += 1;
            }
        }
        added
    }

    /// Remove Melodyne: the events play their audio as it is again.
    pub fn remove_melodyne(&mut self, ids: &[ClipId]) -> usize {
        let mut removed = 0;
        for &id in ids {
            if let Some(clip) = self.find_clip_mut(id) {
                removed += clip.melodyne.take().is_some() as usize;
            }
        }
        removed
    }

    /// The events on the timeline that play through Melodyne.
    pub fn melodyne_events(&self) -> Vec<MelodyneEvent> {
        let beat = 60.0 / self.bpm.max(1.0) as f64;
        let mut events = Vec::new();
        for (order, track) in self.tracks.iter().enumerate() {
            for clip in &track.clips {
                let (Some(source), ClipContent::Audio { offset_sec, .. }) =
                    (self.melodyne_of(clip), &clip.content)
                else {
                    continue;
                };
                events.push(MelodyneEvent {
                    clip: clip.id,
                    name: clip.name.clone(),
                    source: source.id,
                    path: source.path.clone(),
                    track: track.id,
                    track_name: track.name.clone(),
                    order: order as i32,
                    offset: *offset_sec,
                    start: clip.start * beat,
                    length: clip.length * beat,
                });
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::TrackKind;

    fn song() -> (Session, ClipId) {
        let mut s = Session::new_song();
        let mut t = s.create_track("Vocal", TrackKind::Audio);
        let id = s.alloc_clip_id();
        let content = ClipContent::Audio {
            path: "take.wav".into(),
            offset_sec: 1.0,
        };
        let mut clip = Clip::new(id, "take", content);
        (clip.start, clip.length) = (4.0, 8.0);
        t.clips.push(clip);
        s.tracks.push(t);
        (s, id)
    }

    #[test]
    fn an_event_gets_its_data_once_and_loses_it_again() {
        let (mut s, id) = song();
        assert_eq!(s.add_melodyne(&[id]), 1);
        assert_eq!(s.add_melodyne(&[id]), 0);
        assert_eq!(s.melodyne.len(), 1);
        let events = s.melodyne_events();
        // 120 BPM: a beat is half a second
        assert_eq!((events[0].start, events[0].length), (2.0, 4.0));
        assert_eq!((events[0].offset, events[0].track_name.as_str()), (1.0, "Vocal"));
        assert_eq!(s.remove_melodyne(&[id]), 1);
        assert!(s.melodyne_events().is_empty());
        // Applying it again starts over with new data
        s.add_melodyne(&[id]);
        assert_eq!(s.melodyne_events()[0].source, 2);
    }

    #[test]
    fn pieces_of_a_split_event_share_the_data() {
        let (mut s, id) = song();
        s.add_melodyne(&[id]);
        s.split_events_at(&[id], 6.0);
        let events = s.melodyne_events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].source, events[1].source);
        assert!(events[0].clip != events[1].clip);
    }

    #[test]
    fn an_event_with_other_audio_has_none() {
        let (mut s, id) = song();
        s.add_melodyne(&[id]);
        s.find_clip_mut(id).unwrap().content = ClipContent::Audio {
            path: "bounce.wav".into(),
            offset_sec: 0.0,
        };
        assert!(s.melodyne_events().is_empty());
    }
}
