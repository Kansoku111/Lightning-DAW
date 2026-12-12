//! Event processing, and the songs the offline render is given for exporting
//! and bouncing: the same song with only what should be heard left in.

use crate::model::automation::ParamTarget;
use crate::model::session::{ClipId, Session, Track, TrackId, TrackKind};

/// Range of the event volume
pub const GAIN_RANGE_DB: (f32, f32) = (-40.0, 24.0);
/// Create Autofades
const AUTOFADE_SEC: f64 = 0.01;

/// Event volume and fades at song position `beat`: `gain` times the ramps of the
/// fades (in beats) at both ends of `start..end`.
pub fn event_level(gain: f32, fade_in: f64, fade_out: f64, start: f64, end: f64, beat: f64) -> f32 {
    let ramp = |into: f64, length: f64| {
        if length > 0.0 {
            (into / length).clamp(0.0, 1.0) as f32
        } else {
            1.0
        }
    };
    gain * ramp(beat - start, fade_in) * ramp(end - beat, fade_out)
}

impl Session {
    /// Increase / Decrease Volume of the audio events.
    pub fn change_event_gain(&mut self, ids: &[ClipId], delta_db: f32) {
        for &id in ids {
            if let Some(c) = self.find_clip_mut(id).filter(|c| !c.is_midi()) {
                // Whole tenths, so that the way back lands on 0 again
                let db = ((c.gain_db + delta_db) * 10.0).round() / 10.0;
                c.gain_db = db.clamp(GAIN_RANGE_DB.0, GAIN_RANGE_DB.1);
            }
        }
    }

    /// Create Autofades: a short fade at both ends where there is none.
    pub fn autofade(&mut self, ids: &[ClipId]) {
        let beats = AUTOFADE_SEC * self.bpm.max(1.0) as f64 / 60.0;
        for &id in ids {
            if let Some(c) = self.find_clip_mut(id).filter(|c| !c.is_midi()) {
                let fade = beats.min(c.length / 2.0);
                c.fade_in = c.fade_in.max(fade);
                c.fade_out = c.fade_out.max(fade);
            }
        }
    }

    /// The range to export: the loop, or between the song start and end markers
    /// (without them: from the beginning to the last event).
    pub fn export_range(&self, loop_range: bool) -> Option<(f64, f64)> {
        let (start, end) = if loop_range {
            (self.loop_start, self.loop_end)
        } else {
            let last = self
                .tracks
                .iter()
                .flat_map(|t| &t.clips)
                .map(|c| c.end())
                .fold(0.0, f64::max);
            (
                self.song_start.unwrap_or(0.0),
                self.song_end.unwrap_or(last),
            )
        };
        (end - start > 1e-6).then_some((start, end))
    }

    /// Cut MIDI at the render end. Keep crossing audio events intact: the
    /// renderer stops their input at the boundary without reshaping fades.
    pub fn cut_at(&mut self, end: f64) {
        let bpm = self.bpm;
        for t in &mut self.tracks {
            t.clips.retain_mut(|clip| {
                if clip.start >= end - 1e-6 {
                    return false;
                }
                if clip.is_midi() {
                    if let Some((left, _)) = clip.split(end, bpm, clip.id) {
                        *clip = left;
                    }
                }
                true
            });
            t.clips.sort_by(|a, b| a.start.total_cmp(&b.start));
        }
    }

    fn neutral_main(&mut self) {
        let m = &mut self.master;
        *m = Track::new(0, m.name.clone(), TrackKind::Master);
    }

    /// Export Stems: the track as it sounds soloed, without the Main channel.
    pub fn stem(&self, track: TrackId) -> Session {
        let mut s = self.clone();
        for t in &mut s.tracks {
            t.solo = t.id == track;
            if t.id == track {
                t.mute = false;
            }
        }
        s.neutral_main();
        s
    }

    /// One track on its own, with only the events in `keep` (muted ones stay
    /// silent unless all of them are). `fader`: its volume and pan count;
    /// `inserts`: its insert effects count.
    pub fn isolated(
        &self,
        track: TrackId,
        keep: &[ClipId],
        fader: bool,
        inserts: bool,
    ) -> Session {
        let mut s = self.clone();
        s.tracks.retain(|t| t.id == track);
        for t in &mut s.tracks {
            t.clips.retain(|c| keep.contains(&c.id));
            if t.clips.iter().all(|c| c.muted) {
                for c in &mut t.clips {
                    c.muted = false;
                }
            }
            (t.mute, t.solo) = (false, false);
            (t.monitor, t.arm) = (false, false);
            t.sends.clear();
            t.output = crate::model::session::TrackOutputRoute::Master;
            if !fader {
                (t.volume_db, t.pan) = (0.0, 0.0);
                t.automation
                    .retain(|e| matches!(e.target, ParamTarget::Plugin { .. }));
            }
            if !inserts {
                t.inserts.clear();
                let instrument = t.instrument.as_ref().map(|i| i.id);
                t.automation.retain(|e| {
                    !matches!(e.target, ParamTarget::Plugin { insert, .. } if Some(insert) != instrument)
                });
            }
        }
        s.neutral_main();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{Clip, ClipContent};
    use std::path::PathBuf;

    fn song() -> (Session, TrackId, ClipId) {
        let mut s = Session::new_song();
        let mut t = s.create_track("a", TrackKind::Audio);
        let content = ClipContent::Audio {
            path: PathBuf::from("a.wav"),
            offset_sec: 0.0,
        };
        let mut c = Clip::new(s.alloc_clip_id(), "a", content);
        (c.start, c.length) = (4.0, 8.0);
        let (track, id) = (t.id, c.id);
        t.clips.push(c);
        s.tracks.push(t);
        (s, track, id)
    }

    #[test]
    fn event_volume_and_autofades() {
        let (mut s, _, id) = song();
        for _ in 0..3 {
            s.change_event_gain(&[id], 0.1);
        }
        s.change_event_gain(&[id], -0.3);
        assert_eq!(s.find_clip(id).unwrap().1.gain_db, 0.0);
        s.change_event_gain(&[id], 99.0);
        assert_eq!(s.find_clip(id).unwrap().1.gain_db, 24.0);
        s.autofade(&[id]);
        let c = s.find_clip(id).unwrap().1;
        assert_eq!((c.fade_in, c.fade_out), (0.02, 0.02));
        // A split keeps each fade at its own end
        let (l, r) = c.split(8.0, s.bpm, 99).unwrap();
        assert_eq!((l.fade_in, l.fade_out, r.fade_in, r.fade_out), (0.02, 0.0, 0.0, 0.02));
    }

    #[test]
    fn export_ranges_and_cut() {
        let (mut s, _, id) = song();
        assert_eq!(s.export_range(false), Some((0.0, 12.0)));
        s.song_end = Some(10.0);
        s.song_start = Some(2.0);
        assert_eq!(s.export_range(false), Some((2.0, 10.0)));
        (s.loop_start, s.loop_end) = (4.0, 4.0);
        assert_eq!(s.export_range(true), None);
        let mut t = s.create_track("m", TrackKind::Instrument);
        let midi = s.alloc_clip_id();
        let mut part = Clip::new(midi, "p", ClipContent::Midi { notes: vec![] });
        (part.start, part.length) = (4.0, 8.0);
        t.clips.push(part);
        s.tracks.push(t);
        s.cut_at(6.0);
        assert_eq!(s.find_clip(midi).unwrap().1.length, 2.0);
        assert_eq!(s.find_clip(id).unwrap().1.length, 8.0);
    }

    #[test]
    fn stems_and_isolated_tracks() {
        let (mut s, track, id) = song();
        let other = s.create_track("b", TrackKind::Audio);
        let other_id = other.id;
        s.tracks.push(other);
        s.master.volume_db = -6.0;
        s.find_track_mut(track).unwrap().volume_db = -3.0;
        let stem = s.stem(track);
        assert!(stem.find_track(track).unwrap().solo);
        assert!(!stem.find_track(other_id).unwrap().solo);
        assert_eq!(stem.master.volume_db, 0.0);
        let alone = s.isolated(track, &[id], false, false);
        assert_eq!(alone.tracks.len(), 1);
        assert_eq!(alone.tracks[0].volume_db, 0.0);
        assert_eq!(s.isolated(track, &[], true, true).tracks[0].volume_db, -3.0);
    }

    #[test]
    fn copied_events_get_their_own_effects() {
        let (mut s, track, id) = song();
        let slot = crate::model::session::InsertSlot {
            id: s.alloc_insert_id(),
            plugin: crate::model::plugin::PluginDescriptor {
                name: "fx".into(),
                vendor: String::new(),
                category: crate::model::plugin::PluginCategory::Effect,
                subcategories: String::new(),
                cid_hex: String::new(),
                path: PathBuf::new(),
                binary_path: PathBuf::new(),
                format: Default::default(),
            },
            enabled: true,
            state_hex: None,
            deactivated: false,
        };
        s.find_clip_mut(id).unwrap().fx.push(slot.clone());
        assert!(s.separate_event_fx().is_empty());
        let mut copy = s.find_clip(id).unwrap().1.clone();
        copy.id = s.alloc_clip_id();
        s.find_track_mut(track).unwrap().clips.push(copy);
        assert_eq!(s.separate_event_fx(), [(slot.id, slot.id + 1)]);
        assert_eq!(s.all_slots().count(), 2);
    }
}
