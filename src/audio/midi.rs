use crate::vst3_host::MidiEvent;
use crossbeam_channel::Sender;
use midir::{Ignore, MidiInput, MidiInputConnection};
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
}

impl MidiManager {
    pub fn new() -> Self {
        Self {
            wanted: None,
            connections: Vec::new(),
            failed: Vec::new(),
            known_ports: Vec::new(),
            last_scan: Instant::now(),
        }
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
            match open_port(name, midi_tx.clone()) {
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

fn open_port(name: &str, midi_tx: Sender<MidiEvent>) -> Result<MidiInputConnection<()>, String> {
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
                    let _ = midi_tx.try_send(ev);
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
