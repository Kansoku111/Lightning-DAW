//! A loaded plugin of either format, behind one interface.

use crate::model::plugin::{PluginDescriptor, PluginFormat};
use crate::vst3_host::editor_window::{EditorSpec, EditorWindow};
use crate::vst3_host::host_app::ParamTouch;
use crate::vst3_host::instance::{MidiEvent, Vst3Instance};
use crate::vst3_host::presets::Preset;
use crate::vst3_host::vst2::Vst2Instance;
use crossbeam_channel::Receiver;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

pub enum PluginInstance {
    Vst3(Vst3Instance),
    Vst2(Vst2Instance),
}

macro_rules! each {
    ($self:expr, $p:ident => $body:expr) => {
        match $self {
            PluginInstance::Vst3($p) => $body,
            PluginInstance::Vst2($p) => $body,
        }
    };
}

impl PluginInstance {
    pub fn load(
        descriptor: PluginDescriptor,
        sample_rate: u32,
        max_block_size: usize,
    ) -> Result<Self, String> {
        match descriptor.format {
            PluginFormat::Vst3 => {
                Vst3Instance::load(descriptor, sample_rate, max_block_size).map(Self::Vst3)
            }
            PluginFormat::Vst2 => {
                Vst2Instance::load(descriptor, sample_rate, max_block_size).map(Self::Vst2)
            }
        }
    }

    pub fn descriptor(&self) -> &PluginDescriptor {
        each!(self, p => &p.descriptor)
    }

    pub fn deactivate(&mut self) {
        each!(self, p => p.deactivate())
    }

    /// A block of an ARA event (VST3 only).
    pub fn process_ara(
        &mut self,
        buf_l: &mut [f32],
        buf_r: &mut [f32],
        bpm: f64,
        sample_pos: i64,
        ppq: f64,
        playing: bool,
    ) {
        if let Self::Vst3(p) = self {
            p.process_ara(buf_l, buf_r, bpm, sample_pos, ppq, playing);
        }
    }

    pub fn reconfigure(&mut self, sample_rate: u32, max_block_size: usize) {
        each!(self, p => p.reconfigure(sample_rate, max_block_size))
    }

    pub fn latency_samples(&self) -> u32 {
        each!(self, p => p.latency_samples())
    }

    pub fn latency_changed_flag(&self) -> Arc<AtomicBool> {
        each!(self, p => p.latency_changed_flag())
    }

    pub fn refresh_latency(&mut self) {
        each!(self, p => p.refresh_latency())
    }

    pub fn touches(&self) -> Receiver<ParamTouch> {
        each!(self, p => p.touches())
    }

    pub fn queue_param(&mut self, id: u32, value: f32) {
        each!(self, p => p.queue_param(id, value))
    }

    pub fn parameters(&self) -> Vec<(u32, String)> {
        each!(self, p => p.parameters())
    }

    pub fn programs(&self) -> Option<(u32, Vec<String>)> {
        each!(self, p => p.programs())
    }

    /// Loads a `.vstpreset`. False when it is another plugin's (always for VST2).
    pub fn apply_preset(&mut self, preset: &Preset) -> bool {
        match self {
            Self::Vst3(p) => p.apply_preset(preset),
            Self::Vst2(_) => false,
        }
    }

    pub fn editor_window(&self) -> Option<isize> {
        each!(self, p => p.editor_window())
    }

    pub fn param_value(&self, id: u32) -> Option<f32> {
        each!(self, p => p.param_value(id))
    }

    pub fn show_param(&mut self, id: u32, value: f32) {
        each!(self, p => p.show_param(id, value))
    }

    pub fn process_stereo(
        &mut self,
        buf_l: &mut [f32],
        buf_r: &mut [f32],
        midi_events: &[(u32, MidiEvent)],
        bpm: f64,
        sample_pos: i64,
        ppq: Option<f64>,
    ) {
        each!(self, p => p.process_stereo(buf_l, buf_r, midi_events, bpm, sample_pos, ppq))
    }

    pub fn open_editor(&mut self, spec: &EditorSpec) -> Result<Arc<AtomicBool>, String> {
        each!(self, p => p.open_editor(spec))
    }

    /// Shows the editor in a window another plugin had (see `take_editor_window`).
    pub fn open_editor_in(
        &mut self,
        spec: &EditorSpec,
        window: EditorWindow,
    ) -> Result<Arc<AtomicBool>, (String, Option<EditorWindow>)> {
        each!(self, p => p.open_editor_in(spec, window))
    }

    pub fn take_editor_window(&mut self) -> Option<EditorWindow> {
        each!(self, p => p.take_editor_window())
    }

    pub fn set_editor_visible(&mut self, visible: bool) {
        each!(self, p => p.set_editor_visible(visible))
    }

    pub fn close_editor(&mut self) {
        each!(self, p => p.close_editor())
    }

    pub fn save_state_hex(&self) -> Option<String> {
        each!(self, p => p.save_state_hex())
    }

    pub fn load_state_hex(&mut self, hex: &str) {
        each!(self, p => p.load_state_hex(hex))
    }
}
