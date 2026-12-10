use crate::vst3_host::MidiEvent;
use crossbeam_channel::{bounded, Receiver, Sender};
use midir::{Ignore, MidiInput, MidiInputConnection};
use parking_lot::Mutex;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{Duration, Instant};

const RESCAN_EVERY: Duration = Duration::from_secs(2);

/// Listens to MIDI inputs. Like Studio One, every connected keyboard plays
/// unless one port is picked; ports plugged in later are picked up too.
pub struct MidiManager {
    /// `None` = every input port
    wanted: Option<String>,
    connections: Vec<(String, MidiInputConnection<()>)>,
    /// Ports that refused to open (e.g. held by another app); retried when the port list changes
    failed: Vec<String>,
    known_ports: Vec<String>,
    last_scan: Instant,
    controls: Controls,
    control_rx: Receiver<(u8, u8, f32)>,
    note_rx: Receiver<MidiEvent>,
}

/// Where control changes go besides the instruments.
#[derive(Clone)]
struct Controls {
    /// Every control change (channel, number, value), for assigning
    seen: Sender<(u8, u8, f32)>,
    /// Controls assigned to a parameter: instruments do not get them
    linked: Arc<Mutex<HashSet<(u8, u8)>>>,
    /// Keys played, for the piano roll's step input
    notes: Sender<MidiEvent>,
}

impl Controls {
    /// Takes note of the event; false when it is only for the parameter.
    fn pass(&self, event: &MidiEvent) -> bool {
        if matches!(event, MidiEvent::NoteOn { .. } | MidiEvent::NoteOff { .. }) {
            let _ = self.notes.try_send(*event);
        }
        let MidiEvent::ControlChange { channel, cc, value } = *event else {
            return true;
        };
        let _ = self.seen.try_send((channel, cc, value));
        !self.linked.lock().contains(&(channel, cc))
    }
}

impl MidiManager {
    pub fn new() -> Self {
        let (seen, control_rx) = bounded(256);
        let (notes, note_rx) = bounded(256);
        Self {
            controls: Controls {
                seen,
                linked: Arc::default(),
                notes,
            },
            control_rx,
            note_rx,
            wanted: None,
            connections: Vec::new(),
            failed: Vec::new(),
            known_ports: Vec::new(),
            last_scan: Instant::now(),
        }
    }

    /// Control changes since the last call: (channel, number, value).
    pub fn controls(&self) -> Vec<(u8, u8, f32)> {
        self.control_rx.try_iter().collect()
    }

    /// Keys played since the last call.
    pub fn notes(&self) -> Vec<MidiEvent> {
        self.note_rx.try_iter().collect()
    }

    /// The controls that move a parameter instead of reaching the instruments.
    pub fn set_linked(&self, linked: impl Iterator<Item = (u8, u8)>) {
        *self.controls.linked.lock() = linked.collect();
    }

    pub fn list_input_ports() -> Vec<String> {
        let Ok(midi_in) = MidiInput::new("Lightning DAW Enum") else {
            return Vec::new();
        };
        midi_in
            .ports()
            .iter()
            .filter_map(|p| midi_in.port_name(p).ok())
            .collect()
    }

    pub fn connected_ports(&self) -> Vec<String> {
        self.connections.iter().map(|(n, _)| n.clone()).collect()
    }

    /// Choose the input (`None` = all) and connect now. Returns the errors of ports that failed.
    pub fn connect(&mut self, port_name: Option<&str>, midi_tx: &Sender<MidiEvent>) -> Vec<String> {
        self.wanted = port_name.map(str::to_string);
        self.connections.clear();
        self.failed.clear();
        self.known_ports.clear();
        self.sync(midi_tx)
    }

    /// Follow keyboards being plugged in or out. Returns true when the connections changed.
    pub fn poll_hotplug(&mut self, midi_tx: &Sender<MidiEvent>) -> bool {
        if self.last_scan.elapsed() < RESCAN_EVERY {
            return false;
        }
        let before = self.connected_ports();
        let ports = Self::list_input_ports();
        if ports == self.known_ports {
            self.last_scan = Instant::now();
            return false;
        }
        self.sync(midi_tx);
        before != self.connected_ports()
    }

    fn sync(&mut self, midi_tx: &Sender<MidiEvent>) -> Vec<String> {
        self.last_scan = Instant::now();
        let ports = Self::list_input_ports();
        if ports != self.known_ports {
            self.failed.clear();
        }
        let targets: Vec<String> = match &self.wanted {
            None => ports.clone(),
            Some(w) => ports.iter().filter(|p| *p == w).cloned().collect(),
        };
        self.connections.retain(|(n, _)| targets.contains(n));

        let mut errors = Vec::new();
        for name in &targets {
            if self.connections.iter().any(|(n, _)| n == name) || self.failed.contains(name) {
                continue;
            }
            match open_port(name, midi_tx.clone(), self.controls.clone()) {
                Ok(conn) => self.connections.push((name.clone(), conn)),
                Err(e) => {
                    self.failed.push(name.clone());
                    errors.push(format!("{}: {}", name, e));
                }
            }
        }
        if let Some(w) = &self.wanted {
            if targets.is_empty() {
                errors.push(format!("{}: 見つかりません", w));
            }
        }
        self.known_ports = ports;
        errors
    }
}

fn open_port(
    name: &str,
    midi_tx: Sender<MidiEvent>,
    controls: Controls,
) -> Result<MidiInputConnection<()>, String> {
    let mut midi_in = MidiInput::new("Lightning DAW MIDI").map_err(|e| e.to_string())?;
    midi_in.ignore(Ignore::SysexAndTime);
    let port = midi_in
        .ports()
        .into_iter()
        .find(|p| midi_in.port_name(p).map(|n| n == name).unwrap_or(false))
        .ok_or_else(|| "見つかりません".to_string())?;
    midi_in
        .connect(
            &port,
            "lightning-daw-in",
            move |_stamp, message, _| {
                if let Some(ev) = parse(message) {
                    if controls.pass(&ev) {
                        let _ = midi_tx.try_send(ev);
                    }
                }
            },
            (),
        )
        .map_err(|e| e.to_string())
}

fn parse(message: &[u8]) -> Option<MidiEvent> {
    if message.len() < 3 {
        return None;
    }
    let status = message[0] & 0xF0;
    let channel = message[0] & 0x0F;
    let data1 = message[1] & 0x7F;
    let data2 = message[2] & 0x7F;
    match status {
        0x90 if data2 > 0 => Some(MidiEvent::NoteOn {
            channel,
            note: data1,
            velocity: data2 as f32 / 127.0,
        }),
        0x80 | 0x90 => Some(MidiEvent::NoteOff {
            channel,
            note: data1,
            velocity: data2 as f32 / 127.0,
        }),
        0xB0 => Some(MidiEvent::ControlChange {
            channel,
            cc: data1,
            value: data2 as f32 / 127.0,
        }),
        0xE0 => {
            let val14 = ((data2 as u16) << 7) | (data1 as u16);
            Some(MidiEvent::PitchBend {
                channel,
                value: val14 as f32 / 16383.0,
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assigned_controls_stay_away_from_the_instruments() {
        let manager = MidiManager::new();
        let control = |cc| parse(&[0xB0, cc, 127]).unwrap();
        assert!(manager.controls.pass(&control(7)));
        manager.set_linked([(0, 7)].into_iter());
        assert!(!manager.controls.pass(&control(7)));
        assert!(manager.controls.pass(&control(10)));
        assert!(manager.controls.pass(&parse(&[0x90, 60, 100]).unwrap()));
        assert_eq!(manager.controls(), [(0, 7, 1.0), (0, 7, 1.0), (0, 10, 1.0)]);
    }
}
