use crate::vst3_host::MidiEvent;
use crossbeam_channel::Sender;
use midir::{Ignore, MidiInput, MidiInputConnection};

pub struct MidiManager {
    connection: Option<MidiInputConnection<()>>,
    pub active_port: Option<String>,
}

impl MidiManager {
    pub fn new() -> Self {
        Self {
            connection: None,
            active_port: None,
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

    pub fn connect(
        &mut self,
        port_name: Option<&str>,
        midi_tx: Sender<MidiEvent>,
    ) -> Result<Option<String>, String> {
        self.disconnect();
        let Some(target_name) = port_name else {
            return Ok(None);
        };

        let mut midi_in = MidiInput::new("Lightning DAW MIDI")
            .map_err(|e| format!("MIDI init failed: {}", e))?;
        midi_in.ignore(Ignore::SysexAndTime);

        let ports = midi_in.ports();
        let found = ports.into_iter().find(|p| {
            midi_in
                .port_name(p)
                .map(|n| n == target_name)
                .unwrap_or(false)
        });

        let Some(port) = found else {
            return Err(format!("MIDI port '{}' not found", target_name));
        };

        let conn = midi_in
            .connect(
                &port,
                "lightning-daw-in",
                move |_stamp, message, _| {
                    if message.len() >= 3 {
                        let status = message[0] & 0xF0;
                        let channel = message[0] & 0x0F;
                        let data1 = message[1] & 0x7F;
                        let data2 = message[2] & 0x7F;
                        match status {
                            0x90 if data2 > 0 => {
                                let _ = midi_tx.try_send(MidiEvent::NoteOn {
                                    channel,
                                    note: data1,
                                    velocity: data2 as f32 / 127.0,
                                });
                            }
                            0x80 | 0x90 => {
                                let _ = midi_tx.try_send(MidiEvent::NoteOff {
                                    channel,
                                    note: data1,
                                    velocity: data2 as f32 / 127.0,
                                });
                            }
                            0xB0 => {
                                let _ = midi_tx.try_send(MidiEvent::ControlChange {
                                    channel,
                                    cc: data1,
                                    value: data2 as f32 / 127.0,
                                });
                            }
                            0xE0 => {
                                let val14 = ((data2 as u16) << 7) | (data1 as u16);
                                let _ = midi_tx.try_send(MidiEvent::PitchBend {
                                    channel,
                                    value: val14 as f32 / 16383.0,
                                });
                            }
                            _ => {}
                        }
                    }
                },
                (),
            )
            .map_err(|e| format!("MIDI connect failed: {}", e))?;

        self.connection = Some(conn);
        self.active_port = Some(target_name.to_string());
        Ok(self.active_port.clone())
    }

    pub fn disconnect(&mut self) {
        self.connection = None;
        self.active_port = None;
    }
}
