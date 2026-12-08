//! Edit groups (tracks that move together) and mixer scenes (stored settings of
//! the console).

use crate::model::session::{
    ClipId, InsertId, InsertSlot, SendSlot, Session, Track, TrackId, TrackOutputRoute,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Fader range a group moves within
const GROUP_DB: (f32, f32) = (-60.0, 10.0);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    pub id: u32,
    pub name: String,
    pub tracks: Vec<TrackId>,
}

/// The group mark of a track: "G1".
#[derive(Debug, Clone, PartialEq)]
pub struct GroupBadge {
    pub text: String,
    /// The first of the track's groups
    pub id: u32,
    pub name: String,
    /// None of them is suspended
    pub active: bool,
}

/// The controls a group links.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkState {
    volume_db: f32,
    mute: bool,
    solo: bool,
    arm: bool,
    monitor: bool,
    color: [u8; 3],
}

impl LinkState {
    fn of(t: &Track) -> Self {
        Self {
            volume_db: t.volume_db,
            mute: t.mute,
            solo: t.solo,
            arm: t.arm,
            monitor: t.monitor,
            color: t.color,
        }
    }
}

/// One channel as a scene stores it.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SceneChannel {
    pub id: TrackId,
    pub hidden: bool,
    pub volume_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub output: TrackOutputRoute,
    pub inserts: Vec<InsertSlot>,
    pub sends: Vec<SendSlot>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Scene {
    pub name: String,
    pub channels: Vec<SceneChannel>,
}

/// Which parts of a scene come back (Recall Options).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SceneRecall {
    pub visibility: bool,
    pub volume: bool,
    pub pan: bool,
    pub mute: bool,
    pub inserts: bool,
    pub sends: bool,
    pub output: bool,
}

impl Default for SceneRecall {
    fn default() -> Self {
        Self {
            visibility: true,
            volume: true,
            pan: true,
            mute: true,
            inserts: true,
            sends: true,
            output: true,
        }
    }
}

/// The name Studio One suggests: what the track names share ("Snare 1",
/// "Snare 2" → "Snare"), otherwise "Group N".
pub fn group_name(names: &[&str], number: usize) -> String {
    let mut shared: Vec<char> = names.first().map_or(Vec::new(), |n| n.chars().collect());
    for name in names.iter().skip(1) {
        let same = shared
            .iter()
            .zip(name.chars())
            .take_while(|(a, b)| **a == *b)
            .count();
        shared.truncate(same);
    }
    let shared: String = shared.into_iter().collect();
    let shared = shared.trim_end_matches(|c: char| c.is_ascii_digit() || " -_.".contains(c));
    if shared.chars().count() >= 2 {
        shared.to_string()
    } else {
        format!("Group {}", number)
    }
}

impl Session {
    /// Makes a group of the tracks (two or more). Returns its number.
    pub fn group_tracks(&mut self, ids: &[TrackId]) -> Option<usize> {
        let members: Vec<(TrackId, String)> = self
            .tracks
            .iter()
            .filter(|t| ids.contains(&t.id))
            .map(|t| (t.id, t.name.clone()))
            .collect();
        let tracks: Vec<TrackId> = members.iter().map(|m| m.0).collect();
        if tracks.len() < 2 || self.groups.iter().any(|g| g.tracks == tracks) {
            return None;
        }
        let number = self.groups.len() + 1;
        let names: Vec<&str> = members.iter().map(|m| m.1.as_str()).collect();
        let id = self.groups.iter().map(|g| g.id).max().unwrap_or(0) + 1;
        self.groups.push(Group {
            id,
            name: group_name(&names, number),
            tracks,
        });
        self.suspended_groups.retain(|&s| s != id);
        Some(number)
    }

    /// Dissolves every group that has one of the tracks. Returns how many.
    pub fn dissolve_groups(&mut self, ids: &[TrackId]) -> usize {
        let before = self.groups.len();
        self.groups
            .retain(|g| !g.tracks.iter().any(|t| ids.contains(t)));
        before - self.groups.len()
    }

    /// A deleted track leaves its groups; a group of one is no group.
    pub fn leave_groups(&mut self, track: TrackId) {
        for g in &mut self.groups {
            g.tracks.retain(|&t| t != track);
        }
        self.groups.retain(|g| g.tracks.len() > 1);
    }

    pub fn group_active(&self, group: &Group) -> bool {
        !self.groups_suspended && !self.suspended_groups.contains(&group.id)
    }

    /// Suspends group `number` (from 1), or brings it back. Returns its name and
    /// whether it is now suspended.
    pub fn toggle_group(&mut self, number: usize) -> Option<(String, bool)> {
        let group = self.groups.get(number.checked_sub(1)?)?;
        let (id, name) = (group.id, group.name.clone());
        let was = self.suspended_groups.contains(&id);
        if was {
            self.suspended_groups.retain(|&s| s != id);
        } else {
            self.suspended_groups.push(id);
        }
        Some((name, !was))
    }

    /// The numbers and names of the groups of a track.
    pub fn groups_of(&self, track: TrackId) -> impl Iterator<Item = (usize, &Group)> {
        self.groups
            .iter()
            .enumerate()
            .filter(move |(_, g)| g.tracks.contains(&track))
            .map(|(i, g)| (i + 1, g))
    }

    pub fn group_badge(&self, track: TrackId) -> Option<GroupBadge> {
        let (_, first) = self.groups_of(track).next()?;
        let numbers: Vec<String> = self.groups_of(track).map(|(n, _)| n.to_string()).collect();
        Some(GroupBadge {
            text: format!("G{}", numbers.join(",")),
            id: first.id,
            name: self
                .groups_of(track)
                .map(|(_, g)| g.name.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            active: self.groups_of(track).all(|(_, g)| self.group_active(g)),
        })
    }

    /// The other tracks that move with this one.
    pub fn linked_tracks(&self, track: TrackId) -> Vec<TrackId> {
        let mut out = Vec::new();
        for (_, g) in self.groups_of(track) {
            if !self.group_active(g) {
                continue;
            }
            for &t in &g.tracks {
                if t != track && !out.contains(&t) {
                    out.push(t);
                }
            }
        }
        out
    }

    pub fn link_snapshot(&self) -> Vec<(TrackId, LinkState)> {
        if self.groups.is_empty() {
            return Vec::new();
        }
        self.tracks
            .iter()
            .map(|t| (t.id, LinkState::of(t)))
            .collect()
    }

    /// Carries what changed since `before` to the rest of each group: the faders
    /// by the same number of dB, the buttons and the colour as they are.
    /// `held` has the fader levels from when the mouse went down, so a drag keeps
    /// the distances even past the end of the scale.
    pub fn follow_groups(
        &mut self,
        before: &[(TrackId, LinkState)],
        held: &HashMap<TrackId, f32>,
    ) {
        let changed: HashMap<TrackId, (LinkState, LinkState)> = before
            .iter()
            .filter_map(|&(id, was)| {
                let now = LinkState::of(self.find_track(id)?);
                (now != was).then_some((id, (was, now)))
            })
            .collect();
        if changed.is_empty() {
            return;
        }
        let was_of: HashMap<TrackId, LinkState> = before.iter().copied().collect();
        for &(id, _) in before {
            let Some(&(was, now)) = changed.get(&id) else {
                continue;
            };
            for peer in self.linked_tracks(id) {
                if changed.contains_key(&peer) {
                    continue;
                }
                let Some(&peer_was) = was_of.get(&peer) else {
                    continue;
                };
                let Some(t) = self.find_track_mut(peer) else {
                    continue;
                };
                if now.volume_db != was.volume_db {
                    let from = held.get(&id).copied().unwrap_or(was.volume_db);
                    let base = held.get(&peer).copied().unwrap_or(peer_was.volume_db);
                    t.volume_db = (base + now.volume_db - from).clamp(GROUP_DB.0, GROUP_DB.1);
                }
                if now.mute != was.mute {
                    t.mute = now.mute;
                }
                if now.solo != was.solo {
                    t.solo = now.solo;
                }
                if now.arm != was.arm {
                    t.arm = now.arm;
                }
                if now.monitor != was.monitor {
                    t.monitor = now.monitor;
                }
                if now.color != was.color {
                    t.color = now.color;
                }
            }
        }
    }

    /// The events plus those of grouped tracks over the same time.
    pub fn with_group_events(&self, ids: &[ClipId]) -> Vec<ClipId> {
        let mut out = ids.to_vec();
        if self.groups.is_empty() {
            return out;
        }
        for &id in ids {
            let Some((track, clip)) = self.find_clip(id) else {
                continue;
            };
            for peer in self.linked_tracks(track.id) {
                let Some(t) = self.find_track(peer) else {
                    continue;
                };
                for c in &t.clips {
                    if c.start < clip.end() - 1e-9
                        && clip.start < c.end() - 1e-9
                        && !out.contains(&c.id)
                    {
                        out.push(c.id);
                    }
                }
            }
        }
        out
    }

    /// The console as it is now. `state` gives a live plugin's settings.
    pub fn take_scene(
        &self,
        name: impl Into<String>,
        state: impl Fn(InsertId) -> Option<String>,
    ) -> Scene {
        let channels = self
            .tracks
            .iter()
            .chain(std::iter::once(&self.master))
            .map(|t| SceneChannel {
                id: t.id,
                hidden: self.is_hidden(t.id),
                volume_db: t.volume_db,
                pan: t.pan,
                mute: t.mute,
                output: t.output.clone(),
                inserts: t
                    .inserts
                    .iter()
                    .map(|i| {
                        let mut slot = i.clone();
                        slot.state_hex = state(i.id).or(slot.state_hex);
                        slot
                    })
                    .collect(),
                sends: t.sends.clone(),
            })
            .collect();
        Scene {
            name: name.into(),
            channels,
        }
    }

    /// Puts a scene back, as far as the recall options say. Returns the inserts
    /// whose stored settings should go into the running plugins.
    pub fn recall_scene(&mut self, scene: &Scene) -> Vec<(InsertId, String)> {
        let options = self.scene_recall;
        let buses: Vec<TrackId> = self.buses().into_iter().map(|b| b.0).collect();
        let mut states = Vec::new();
        for c in &scene.channels {
            let hidden = &mut self.hidden_tracks;
            if options.visibility && c.id != 0 {
                hidden.retain(|&h| h != c.id);
                if c.hidden {
                    hidden.push(c.id);
                }
            }
            let Some(t) = self.find_track_mut(c.id) else {
                continue;
            };
            if options.volume {
                t.volume_db = c.volume_db;
            }
            if options.pan {
                t.pan = c.pan;
            }
            if options.mute {
                t.mute = c.mute;
            }
            if options.output {
                t.output = match c.output {
                    TrackOutputRoute::Bus(b) if !buses.contains(&b) => TrackOutputRoute::Master,
                    ref other => other.clone(),
                };
            }
            if options.inserts {
                t.inserts = c.inserts.clone();
                states.extend(
                    c.inserts
                        .iter()
                        .filter_map(|i| i.state_hex.clone().map(|s| (i.id, s))),
                );
                // Automation of inserts that are gone goes with them
                let kept: Vec<InsertId> = t.plugin_slots().map(|i| i.id).collect();
                t.automation.retain(|e| {
                    !matches!(e.target,
                        crate::model::automation::ParamTarget::Plugin { insert, .. }
                            if !kept.contains(&insert))
                });
            }
            if options.sends {
                t.sends = c.sends.clone();
                t.sends.retain(|s| buses.contains(&s.target_bus_id));
            }
        }
        states
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::session::{Clip, ClipContent, TrackKind};

    fn song(names: &[&str]) -> (Session, Vec<TrackId>) {
        let mut s = Session::new_song();
        s.tracks.clear();
        let mut ids = Vec::new();
        for name in names {
            let t = s.create_track(*name, TrackKind::Audio);
            ids.push(t.id);
            s.tracks.push(t);
        }
        (s, ids)
    }

    #[test]
    fn group_names_come_from_the_tracks() {
        assert_eq!(group_name(&["Snare 1", "Snare 2"], 3), "Snare");
        assert_eq!(group_name(&["Kick", "Snare"], 3), "Group 3");
        assert_eq!(group_name(&["コーラス上", "コーラス下"], 1), "コーラス");
    }

    #[test]
    fn faders_move_together_and_keep_their_distance() {
        let (mut s, ids) = song(&["a", "b", "c"]);
        s.tracks[1].volume_db = -6.0;
        assert_eq!(s.group_tracks(&ids[..2]), Some(1));
        let badge = s.group_badge(ids[1]).unwrap();
        assert_eq!((badge.text.as_str(), badge.active), ("G1", true));
        assert!(s.group_badge(ids[2]).is_none());
        let before = s.link_snapshot();
        s.tracks[0].volume_db = -3.0;
        s.tracks[0].mute = true;
        s.follow_groups(&before, &HashMap::new());
        assert_eq!(s.tracks[1].volume_db, -9.0);
        assert!(s.tracks[1].mute);
        assert_eq!(s.tracks[2].volume_db, 0.0);

        // Past the bottom and back within one drag: the distance survives
        let held: HashMap<TrackId, f32> = s.tracks.iter().map(|t| (t.id, t.volume_db)).collect();
        for level in [-58.0, -3.0] {
            let before = s.link_snapshot();
            s.tracks[0].volume_db = level;
            s.follow_groups(&before, &held);
        }
        assert_eq!(s.tracks[1].volume_db, -9.0);

        // Suspended, nothing follows
        assert_eq!(s.toggle_group(1), Some(("Group 1".to_string(), true)));
        let before = s.link_snapshot();
        s.tracks[0].volume_db = 0.0;
        s.follow_groups(&before, &HashMap::new());
        assert_eq!(s.tracks[1].volume_db, -9.0);
        s.toggle_group(1);
        s.groups_suspended = true;
        assert!(s.linked_tracks(ids[0]).is_empty());
    }

    #[test]
    fn grouped_events_are_edited_together() {
        let (mut s, ids) = song(&["a", "b"]);
        let mut made = Vec::new();
        for (track, start) in [(0, 0.0), (1, 2.0), (1, 4.0)] {
            let id = s.alloc_clip_id();
            let mut c = Clip::new(id, "e", ClipContent::Midi { notes: Vec::new() });
            (c.start, c.length) = (start, 4.0);
            s.tracks[track].clips.push(c);
            made.push(id);
        }
        assert_eq!(s.with_group_events(&made[..1]), made[..1]);
        s.group_tracks(&ids);
        // Only what overlaps (the one starting at the end does not)
        assert_eq!(s.with_group_events(&made[..1]), made[..2]);
        s.leave_groups(ids[1]);
        assert!(s.groups.is_empty());
    }

    #[test]
    fn a_scene_comes_back_as_far_as_the_options_say() {
        let (mut s, ids) = song(&["a", "b"]);
        s.tracks[0].volume_db = -6.0;
        s.tracks[0].pan = 0.5;
        s.hidden_tracks.push(ids[1]);
        let scene = s.take_scene("one", |_| None);
        s.tracks[0].volume_db = 3.0;
        s.tracks[0].pan = -0.5;
        s.master.volume_db = -12.0;
        s.hidden_tracks.clear();
        s.scene_recall.pan = false;
        s.recall_scene(&scene);
        assert_eq!(s.tracks[0].volume_db, -6.0);
        assert_eq!(s.tracks[0].pan, -0.5);
        assert_eq!(s.master.volume_db, 0.0);
        assert!(s.is_hidden(ids[1]));
    }
}
