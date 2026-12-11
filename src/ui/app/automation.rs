//! Automation in the running app: faders follow their envelopes, controls that
//! are held are written down, MIDI controllers move what they are assigned to,
//! and the commands.
//!
//! Each frame is wrapped in `automation_begin` / `automation_end`: in between the
//! faders show what is playing; outside the song keeps its own values.

use super::LightningDawApp;
use crate::audio::HeldParams;
use crate::model::automation::{
    fader_db_to_norm, insert_point, value_at, AutoMode, CcLink, ParamTarget, Point, Writer,
    RETURN_BEATS,
};
use crate::model::session::{InsertId, Session, Track, TrackId};
use crate::ui::command::Cmd;
use crate::vst3_host::ParamTouch;
use crossbeam_channel::Receiver;
use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

type Key = (TrackId, ParamTarget);

/// How long a controller counts as held after its last message
const HOLD: Duration = Duration::from_millis(400);

#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// A fader or knob of this app, until the button is let go
    Mouse,
    /// A plugin editor, between its begin and end
    Gesture,
    /// A MIDI controller, or a plugin that does not report begin and end
    Until(Instant),
}

#[derive(Clone, Copy)]
struct Hold {
    source: Source,
    /// Plugin parameters: the latest value and the one before the touch
    /// (faders are read from the song)
    value: f32,
    before: f32,
}

#[derive(Default)]
pub(super) struct Automation {
    /// The control touched last
    current: Option<Key>,
    held: HashMap<Key, Hold>,
    /// Passes being written, with the value being written
    writers: HashMap<Key, (Writer, f32)>,
    /// The song's own fader values while a control is held or being written
    statics: HashMap<Key, f32>,
    /// The song's own fader values that envelopes have taken over for a frame
    overlay: Vec<(Key, f32)>,
    /// Fader and pan of every track as drawn, to see what was moved
    drawn: Vec<(TrackId, f32, f32)>,
    /// What the plugin editors report
    pub touches: HashMap<InsertId, Receiver<ParamTouch>>,
    ended: Vec<Key>,
    /// The MIDI controller that moved last (channel, controller)
    last_cc: Option<(u8, u8)>,
    linked: Vec<(u8, u8)>,
    /// Values the open plugin editors were last told
    shown: HashMap<(InsertId, u32), f32>,
    /// The engine needs the song again
    changed: bool,
}

impl Automation {
    pub fn writing(&self) -> bool {
        !self.writers.is_empty()
    }

    /// Drops every pass and hold (another song, or undo).
    pub fn reset(&mut self) {
        self.current = None;
        self.held.clear();
        self.writers.clear();
        self.statics.clear();
        self.overlay.clear();
        self.drawn.clear();
        self.ended.clear();
        self.shown.clear();
        self.changed = true;
    }
}

/// A fader value as the song stores it (dB, -1..1).
fn raw(t: &Track, target: ParamTarget) -> Option<f32> {
    match target {
        ParamTarget::Volume => Some(t.volume_db),
        ParamTarget::Pan => Some(t.pan),
        ParamTarget::Plugin { .. } => None,
    }
}

fn set_raw(session: &mut Session, key: Key, value: f32) {
    if let Some(t) = session.find_track_mut(key.0) {
        match key.1 {
            ParamTarget::Volume => t.volume_db = value,
            ParamTarget::Pan => t.pan = value,
            ParamTarget::Plugin { .. } => {}
        }
    }
}

/// A fader value as the height in its lane.
fn lane_height(target: ParamTarget, raw: f32) -> f32 {
    match target {
        ParamTarget::Volume => fader_db_to_norm(raw),
        ParamTarget::Pan => (raw + 1.0) / 2.0,
        ParamTarget::Plugin { .. } => raw,
    }
}

fn automated(t: &Track, target: ParamTarget) -> bool {
    t.auto_mode != AutoMode::Off && t.envelope(target).is_some_and(|e| !e.points.is_empty())
}

fn put(session: &mut Session, key: Key, points: Vec<Point>) {
    if let Some(e) = session
        .find_track_mut(key.0)
        .and_then(|t| t.envelope_mut(key.1))
    {
        e.points = points;
    }
}

impl LightningDawApp {
    /// Before the frame is drawn: takes in plugin editors and controllers, and
    /// moves the faders to what their envelopes play.
    pub(super) fn automation_begin(&mut self) {
        self.plugin_touches();
        self.controller_input();
        let pos = self.engine.transport_position();
        let a = &mut self.automation;
        a.overlay.clear();
        for t in &mut self.session.tracks {
            for target in [ParamTarget::Volume, ParamTarget::Pan] {
                let key = (t.id, target);
                if a.statics.contains_key(&key) || !automated(t, target) {
                    continue;
                }
                let value = t.envelope(target).and_then(|e| value_at(&e.points, pos));
                if let (Some(value), Some(own)) = (value, raw(t, target)) {
                    a.overlay.push((key, own));
                    t.set_lane_value(target, value);
                }
            }
        }
        a.drawn = self
            .session
            .tracks
            .iter()
            .map(|t| (t.id, t.volume_db, t.pan))
            .collect();
    }

    /// After the frame is drawn and before anything is saved or undone: what was
    /// moved is written, and the song gets its own values back. Returns true
    /// when the engine needs the song again.
    pub(super) fn automation_end(&mut self, down: bool) -> bool {
        self.mouse_touches();
        self.write_automation();
        let now = Instant::now();
        let ended = std::mem::take(&mut self.automation.ended);
        self.automation.held.retain(|key, h| match h.source {
            Source::Mouse => down,
            Source::Gesture => !ended.contains(key),
            Source::Until(until) => now < until,
        });

        let a = &mut self.automation;
        let session = &mut self.session;
        let live: HeldParams = a.held.keys().chain(a.writers.keys()).copied().collect();
        // Faders nobody holds any more: an envelope takes them back
        a.statics.retain(|&key, &mut own| {
            if live.contains(&key) {
                return true;
            }
            if session
                .find_track(key.0)
                .is_some_and(|t| automated(t, key.1))
            {
                set_raw(session, key, own);
            }
            false
        });
        for (key, own) in a.overlay.drain(..) {
            if !live.contains(&key) {
                set_raw(session, key, own);
            }
        }
        if live != self.engine.held_params {
            self.engine.held_params = live;
            a.changed = true;
        }
        let linked: Vec<(u8, u8)> = session
            .cc_links
            .iter()
            .filter(|l| session.find_track(l.track).is_some())
            .map(|l| (l.channel, l.cc))
            .collect();
        if linked != a.linked {
            self.midi.set_linked(linked.iter().copied());
            a.linked = linked;
        }
        self.show_automated_params();
        std::mem::take(&mut self.automation.changed)
    }

    fn mouse_touches(&mut self) {
        let a = &mut self.automation;
        for (id, volume, pan) in std::mem::take(&mut a.drawn) {
            let Some(t) = self.session.find_track(id) else {
                continue;
            };
            for (target, before, after) in [
                (ParamTarget::Volume, volume, t.volume_db),
                (ParamTarget::Pan, pan, t.pan),
            ] {
                if before == after {
                    continue;
                }
                let key = (id, target);
                let own = a.overlay.iter().find(|o| o.0 == key).map_or(before, |o| o.1);
                a.statics.entry(key).or_insert(own);
                a.held.insert(
                    key,
                    Hold {
                        source: Source::Mouse,
                        value: 0.0,
                        before: 0.0,
                    },
                );
                a.current = Some(key);
            }
        }
    }

    fn plugin_touches(&mut self) {
        let events: Vec<(InsertId, ParamTouch)> = self
            .automation
            .touches
            .iter()
            .flat_map(|(&id, rx)| rx.try_iter().map(move |e| (id, e)))
            .collect();
        let until = Instant::now() + HOLD;
        for (insert, event) in events {
            // Only tracks with a timeline have automation
            let Some(track) = self
                .session
                .tracks
                .iter()
                .find(|t| t.has_timeline() && t.plugin_slots().any(|i| i.id == insert))
                .map(|t| t.id)
            else {
                continue;
            };
            let (param, value) = match event {
                ParamTouch::Begin(p) => (p, None),
                ParamTouch::Change(p, v) => (p, Some(v)),
                ParamTouch::End(p) => {
                    let key = (track, ParamTarget::Plugin { insert, param: p });
                    self.automation.ended.push(key);
                    continue;
                }
            };
            let key = (track, ParamTarget::Plugin { insert, param });
            let now = value.unwrap_or_else(|| self.plugin_value(insert, param));
            let old = self.automation.held.get(&key).copied();
            let source = match (value, old.map(|h| h.source)) {
                (None, _) | (Some(_), Some(Source::Gesture)) => Source::Gesture,
                _ => Source::Until(until),
            };
            let before = old.map_or(now, |h| h.before);
            self.automation.held.insert(
                key,
                Hold {
                    source,
                    value: now,
                    before,
                },
            );
            self.automation.shown.insert((insert, param), now);
            self.automation.current = Some(key);
        }
    }

    fn controller_input(&mut self) {
        let until = Instant::now() + HOLD;
        for (channel, cc, value) in self.midi.controls() {
            self.automation.last_cc = Some((channel, cc));
            let links: Vec<CcLink> = self
                .session
                .cc_links
                .iter()
                .filter(|l| l.channel == channel && l.cc == cc)
                .copied()
                .collect();
            for link in links {
                let key = (link.track, link.target);
                let mut before = value;
                match link.target {
                    ParamTarget::Plugin { insert, param } => {
                        before = self.plugin_value(insert, param);
                        let inst = self.engine.plugins.lock().get(&insert).cloned();
                        if let Some(inst) = inst {
                            let mut inst = inst.lock();
                            inst.queue_param(param, value);
                            inst.show_param(param, value);
                        }
                    }
                    target => {
                        let Some(t) = self.session.find_track_mut(link.track) else {
                            continue;
                        };
                        if let Some(own) = raw(t, target) {
                            self.automation.statics.entry(key).or_insert(own);
                            t.set_lane_value(target, value);
                            self.automation.changed = true;
                            self.history_dirty = true;
                        }
                    }
                }
                let before = self.automation.held.get(&key).map_or(before, |h| h.before);
                self.automation.held.insert(
                    key,
                    Hold {
                        source: Source::Until(until),
                        value,
                        before,
                    },
                );
                self.automation.current = Some(key);
            }
        }
    }

    /// Writes the controls that are held (and everything in Write mode) while
    /// the song plays.
    fn write_automation(&mut self) {
        let playing = self.engine.transport_playing();
        let pos = self.engine.transport_position();
        if !playing {
            if self.automation.writing() {
                for (key, (writer, _)) in self.automation.writers.drain() {
                    put(&mut self.session, key, writer.points(Some(RETURN_BEATS)));
                }
                self.history_dirty = true;
            }
            return;
        }
        // A loop or a locate ends the pass and starts one from there
        for (&key, (writer, _)) in &mut self.automation.writers {
            if pos < writer.reached() - 1e-6 || pos > writer.reached() + 2.0 {
                let points = writer.points(None);
                *writer = Writer::new(&points, pos);
                put(&mut self.session, key, points);
            }
        }

        // Passes that start now: (control, value to write, value before)
        let mut starting = Vec::new();
        for (&key, hold) in &self.automation.held {
            let Some(t) = self.session.find_track(key.0) else {
                continue;
            };
            if !t.auto_mode.writes() || self.automation.writers.contains_key(&key) {
                continue;
            }
            let (value, before) = match t.lane_value(key.1) {
                Some(value) => {
                    let own = self.automation.statics.get(&key);
                    (value, own.map_or(value, |&v| lane_height(key.1, v)))
                }
                None => (hold.value, hold.before),
            };
            starting.push((key, value, before));
        }
        for t in &self.session.tracks {
            if t.auto_mode != AutoMode::Write {
                continue;
            }
            for e in &t.automation {
                let key = (t.id, e.target);
                if self.automation.writers.contains_key(&key)
                    || self.automation.held.contains_key(&key)
                {
                    continue;
                }
                if let Some(v) = value_at(&e.points, pos) {
                    starting.push((key, v, v));
                }
            }
        }
        for (key, value, before) in starting {
            let name = self.parameter_name(key.1);
            let a = &mut self.automation;
            let Some(t) = self.session.find_track_mut(key.0) else {
                continue;
            };
            // The fader holds what is being written
            if let Some(shown) = raw(t, key.1) {
                let own = a.overlay.iter().find(|o| o.0 == key).map_or(shown, |o| o.1);
                a.statics.entry(key).or_insert(own);
                if !a.held.contains_key(&key) {
                    t.set_lane_value(key.1, value);
                }
            }
            let e = t.ensure_envelope(key.1, &name);
            if e.points.is_empty() {
                insert_point(&mut e.points, 0.0, before);
            }
            a.writers
                .insert(key, (Writer::new(&e.points, pos), value));
        }

        let held = &self.automation.held;
        let session = &mut self.session;
        let mut finished = false;
        self.automation.writers.retain(|&key, (writer, value)| {
            let Some(t) = session.find_track(key.0) else {
                return false;
            };
            let mode = t.auto_mode;
            let hold = held.get(&key);
            if let Some(h) = hold {
                *value = t.lane_value(key.1).unwrap_or(h.value);
            }
            if !mode.writes() || (hold.is_none() && mode == AutoMode::Touch) {
                put(session, key, writer.points(Some(RETURN_BEATS)));
                finished = true;
                return false;
            }
            writer.push(pos, *value);
            put(session, key, writer.points(None));
            true
        });
        if finished {
            self.history_dirty = true;
        }
    }

    /// Knobs in the open plugin editors follow their envelopes.
    fn show_automated_params(&mut self) {
        let open = &self.open_editors;
        self.automation.shown.retain(|k, _| open.contains_key(&k.0));
        if open.is_empty() {
            return;
        }
        let pos = self.engine.transport_position();
        for t in &self.session.tracks {
            if t.auto_mode == AutoMode::Off {
                continue;
            }
            for e in &t.automation {
                let ParamTarget::Plugin { insert, param } = e.target else {
                    continue;
                };
                if !open.contains_key(&insert) || self.engine.held_params.contains(&(t.id, e.target))
                {
                    continue;
                }
                let Some(v) = value_at(&e.points, pos) else {
                    continue;
                };
                if self.automation.shown.insert((insert, param), v) != Some(v) {
                    let inst = self.engine.plugins.lock().get(&insert).cloned();
                    if let Some(inst) = inst {
                        inst.lock().show_param(param, v);
                    }
                }
            }
        }
    }

    fn plugin_value(&self, insert: InsertId, param: u32) -> f32 {
        let inst = self.engine.plugins.lock().get(&insert).cloned();
        inst.and_then(|i| i.lock().param_value(param))
            .unwrap_or(0.0)
    }

    /// "Plugin: parameter" for a plugin parameter, "" for the faders.
    fn parameter_name(&self, target: ParamTarget) -> String {
        let ParamTarget::Plugin { insert, param } = target else {
            return String::new();
        };
        let plugin = self
            .session
            .all_slots()
            .find(|i| i.id == insert)
            .map(|i| i.plugin.name.clone())
            .unwrap_or_default();
        let inst = self.engine.plugins.lock().get(&insert).cloned();
        let title = inst
            .and_then(|i| i.lock().parameters().into_iter().find(|p| p.0 == param))
            .map(|p| p.1)
            .unwrap_or_else(|| format!("{}", param));
        format!("{}: {}", plugin, title)
    }

    /// Shows a plugin parameter of a track, starting its envelope where the
    /// knob stands.
    pub(super) fn add_automation(&mut self, track: TrackId, insert: InsertId, param: u32) {
        let target = ParamTarget::Plugin { insert, param };
        let name = self.parameter_name(target);
        let value = self.plugin_value(insert, param);
        let Some(t) = self.session.find_track_mut(track) else {
            return;
        };
        let e = t.ensure_envelope(target, &name);
        if e.points.is_empty() {
            insert_point(&mut e.points, 0.0, value);
        }
        self.arrange.lane.show = true;
        self.arrange.lane.shown.insert(track, target);
        self.automation.current = Some((track, target));
    }

    /// The selected tracks that can have automation.
    fn automation_tracks(&self) -> Vec<TrackId> {
        let mut ids: HashSet<TrackId> = self.track_sel.items().iter().copied().collect();
        if ids.is_empty() {
            ids.insert(self.selected_track_id);
        }
        self.session
            .tracks
            .iter()
            .filter(|t| t.has_timeline() && ids.contains(&t.id))
            .map(|t| t.id)
            .collect()
    }

    pub(super) fn automation_command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::ShowEnvelopes => self.arrange.lane.show = !self.arrange.lane.show,
            Cmd::AutomationRead => self.toggle_mode(AutoMode::Read, AutoMode::Off),
            Cmd::AutomationTouch => self.toggle_mode(AutoMode::Touch, AutoMode::Read),
            Cmd::NextParameter => self.step_parameter(1),
            Cmd::PreviousParameter => self.step_parameter(-1),
            Cmd::TransformRange => self.transform_range(),
            Cmd::ShowCurrentParameter => self.show_current_parameter(),
            Cmd::AssignParameter => self.assign_parameter(),
            _ => {}
        }
    }

    /// `mode` on the selected tracks, or `other` when they all have it already.
    fn toggle_mode(&mut self, mode: AutoMode, other: AutoMode) {
        let ids = self.automation_tracks();
        if ids.is_empty() {
            self.status_message = "オートメーションはトラックで使います".to_string();
            return;
        }
        let all = ids
            .iter()
            .all(|&id| self.session.find_track(id).is_some_and(|t| t.auto_mode == mode));
        let to = if all { other } else { mode };
        for id in ids {
            if let Some(t) = self.session.find_track_mut(id) {
                t.auto_mode = to;
            }
        }
        self.status_message = format!("オートメーション: {}", to.label());
    }

    fn step_parameter(&mut self, by: isize) {
        for id in self.automation_tracks() {
            let Some(t) = self.session.find_track(id) else {
                continue;
            };
            let all = t.parameters();
            let now = self.arrange.lane.target(t);
            let at = all.iter().position(|&p| p == now).unwrap_or(0) as isize;
            let next = all[(at + by).rem_euclid(all.len() as isize) as usize];
            self.arrange.lane.shown.insert(id, next);
        }
        self.arrange.lane.selected = None;
        self.arrange.lane.show = true;
    }

    fn transform_range(&mut self) {
        let Some(range) = self.arrange.ranges.first().copied() else {
            self.status_message = "Ctrl+ドラッグで範囲を選んでください".to_string();
            return;
        };
        self.arrange.lane.show = true;
        self.arrange
            .lane
            .begin_transform(&self.session, range.track, range.start, range.end);
    }

    fn show_current_parameter(&mut self) {
        let Some((track, target)) = self
            .automation
            .current
            .filter(|k| self.session.find_track(k.0).is_some_and(|t| t.has_timeline()))
        else {
            self.status_message = "先にフェーダーかつまみを動かしてください".to_string();
            return;
        };
        self.select_track(track);
        self.arrange.reveal_track = Some(track);
        match target {
            ParamTarget::Plugin { insert, param } => self.add_automation(track, insert, param),
            _ => {
                self.arrange.lane.show = true;
                self.arrange.lane.shown.insert(track, target);
            }
        }
    }

    /// Links the controller moved last to the control touched last; the same
    /// pair again takes the link away.
    fn assign_parameter(&mut self) {
        let Some((track, target)) = self.automation.current else {
            self.status_message = "先に割り当てたいつまみを動かしてください".to_string();
            return;
        };
        let Some((channel, cc)) = self.automation.last_cc else {
            self.status_message = "先に MIDI コントローラーを動かしてください".to_string();
            return;
        };
        let link = CcLink {
            channel,
            cc,
            track,
            target,
        };
        let name = match target {
            ParamTarget::Volume => "Volume".to_string(),
            ParamTarget::Pan => "Pan".to_string(),
            ParamTarget::Plugin { .. } => self.parameter_name(target),
        };
        let track = self
            .session
            .find_track(track)
            .map(|t| t.name.clone())
            .unwrap_or_default();
        let links = &mut self.session.cc_links;
        if links.contains(&link) {
            links.retain(|l| *l != link);
            self.status_message = format!("CC {} の割り当てを解除しました", cc);
        } else {
            links.retain(|l| l.channel != channel || l.cc != cc);
            links.push(link);
            self.status_message = format!("CC {} → {} / {}", cc, track, name);
        }
    }
}
