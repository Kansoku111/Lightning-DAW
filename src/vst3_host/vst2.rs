//! VST 2.4 plugins: the `AEffect` C interface, loaded from a `.dll` that
//! exports `VSTPluginMain` (or the older `main`).

use crate::model::plugin::{PluginCategory, PluginDescriptor, PluginFormat};
use crate::vst3_host::editor_window::{resize_editor_hwnd, EditorSpec, EditorWindow};
use crate::vst3_host::host_app::ParamTouch;
use crate::vst3_host::instance::{from_hex, to_hex, MidiEvent};
use crate::vst3_host::scanner::load_plugin_library;
use crossbeam_channel::{bounded, Receiver, Sender};
use libloading::Library;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;

// ---- The VST 2.4 ABI -------------------------------------------------------

type Dispatcher = unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
type ProcessFn = unsafe extern "C" fn(*mut AEffect, *mut *mut f32, *mut *mut f32, i32);
type ProcessDoubleFn = unsafe extern "C" fn(*mut AEffect, *mut *mut f64, *mut *mut f64, i32);
type SetParameterFn = unsafe extern "C" fn(*mut AEffect, i32, f32);
type GetParameterFn = unsafe extern "C" fn(*mut AEffect, i32) -> f32;
type HostCallback =
    unsafe extern "C" fn(*mut AEffect, i32, i32, isize, *mut c_void, f32) -> isize;
type PluginMain = unsafe extern "C" fn(HostCallback) -> *mut AEffect;

#[repr(C)]
pub struct AEffect {
    magic: i32,
    dispatcher: Dispatcher,
    _process: Option<ProcessFn>,
    set_parameter: SetParameterFn,
    get_parameter: GetParameterFn,
    num_programs: i32,
    num_params: i32,
    num_inputs: i32,
    num_outputs: i32,
    flags: i32,
    /// Reserved for the host: points to this instance's `HostData`.
    resvd1: isize,
    _resvd2: isize,
    initial_delay: i32,
    _real_qualities: i32,
    _off_qualities: i32,
    _io_ratio: f32,
    _object: *mut c_void,
    _user: *mut c_void,
    unique_id: i32,
    _version: i32,
    process_replacing: Option<ProcessFn>,
    _process_double_replacing: Option<ProcessDoubleFn>,
    _future: [u8; 56],
}

const MAGIC: i32 = i32::from_be_bytes(*b"VstP");

const EFF_OPEN: i32 = 0;
const EFF_CLOSE: i32 = 1;
const EFF_SET_PROGRAM: i32 = 2;
const EFF_GET_PROGRAM: i32 = 3;
const EFF_GET_PARAM_NAME: i32 = 8;
const EFF_SET_SAMPLE_RATE: i32 = 10;
const EFF_SET_BLOCK_SIZE: i32 = 11;
const EFF_MAINS_CHANGED: i32 = 12;
const EFF_EDIT_GET_RECT: i32 = 13;
const EFF_EDIT_OPEN: i32 = 14;
const EFF_EDIT_CLOSE: i32 = 15;
const EFF_EDIT_IDLE: i32 = 19;
const EFF_GET_CHUNK: i32 = 23;
const EFF_SET_CHUNK: i32 = 24;
const EFF_PROCESS_EVENTS: i32 = 25;
const EFF_GET_PROGRAM_NAME_INDEXED: i32 = 29;
const EFF_GET_PLUG_CATEGORY: i32 = 35;
const EFF_GET_EFFECT_NAME: i32 = 45;
const EFF_GET_VENDOR_STRING: i32 = 47;
const EFF_GET_PRODUCT_STRING: i32 = 48;
const EFF_START_PROCESS: i32 = 71;
const EFF_STOP_PROCESS: i32 = 72;
const EFF_SET_PROCESS_PRECISION: i32 = 77;

const FLAG_HAS_EDITOR: i32 = 1;
const FLAG_CAN_REPLACING: i32 = 1 << 4;
const FLAG_PROGRAM_CHUNKS: i32 = 1 << 5;
const FLAG_IS_SYNTH: i32 = 1 << 8;

const CATEGORY_SYNTH: isize = 2;
const CATEGORY_SHELL: isize = 10;

const MASTER_AUTOMATE: i32 = 0;
const MASTER_VERSION: i32 = 1;
const MASTER_CURRENT_ID: i32 = 2;
const MASTER_IDLE: i32 = 3;
const MASTER_WANT_MIDI: i32 = 6;
const MASTER_GET_TIME: i32 = 7;
const MASTER_IO_CHANGED: i32 = 13;
const MASTER_SIZE_WINDOW: i32 = 15;
const MASTER_GET_SAMPLE_RATE: i32 = 16;
const MASTER_GET_BLOCK_SIZE: i32 = 17;
const MASTER_GET_AUTOMATION_STATE: i32 = 24;
const MASTER_GET_VENDOR_STRING: i32 = 32;
const MASTER_GET_PRODUCT_STRING: i32 = 33;
const MASTER_GET_VENDOR_VERSION: i32 = 34;
const MASTER_CAN_DO: i32 = 37;
const MASTER_GET_LANGUAGE: i32 = 38;
const MASTER_UPDATE_DISPLAY: i32 = 42;
const MASTER_BEGIN_EDIT: i32 = 43;
const MASTER_END_EDIT: i32 = 44;

#[repr(C)]
#[derive(Default)]
struct VstTimeInfo {
    sample_pos: f64,
    sample_rate: f64,
    nano_seconds: f64,
    ppq_pos: f64,
    tempo: f64,
    bar_start_pos: f64,
    cycle_start_pos: f64,
    cycle_end_pos: f64,
    time_sig_numerator: i32,
    time_sig_denominator: i32,
    smpte_offset: i32,
    smpte_frame_rate: i32,
    samples_to_next_clock: i32,
    flags: i32,
}

const TRANSPORT_CHANGED: i32 = 1;
const TRANSPORT_PLAYING: i32 = 1 << 1;
const PPQ_POS_VALID: i32 = 1 << 9;
const TEMPO_VALID: i32 = 1 << 10;
const BARS_VALID: i32 = 1 << 11;
const TIME_SIG_VALID: i32 = 1 << 13;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct VstMidiEvent {
    kind: i32,
    byte_size: i32,
    delta_frames: i32,
    flags: i32,
    note_length: i32,
    note_offset: i32,
    midi_data: [u8; 4],
    detune: i8,
    note_off_velocity: u8,
    _reserved: [u8; 2],
}

const MAX_EVENTS: usize = 512;

/// `VstEvents` with room for `MAX_EVENTS` pointers.
#[repr(C)]
struct VstEvents {
    num_events: i32,
    _reserved: isize,
    events: [*mut VstMidiEvent; MAX_EVENTS],
}

#[repr(C)]
struct ERect {
    top: i16,
    left: i16,
    bottom: i16,
    right: i16,
}

// ---- The host side ---------------------------------------------------------

/// What the host callback needs to answer a plugin; `AEffect::resvd1` points here.
struct HostData {
    sample_rate: f64,
    block_size: i32,
    time: VstTimeInfo,
    touch_tx: Sender<ParamTouch>,
    latency_changed: Arc<AtomicBool>,
    editor_hwnd: AtomicIsize,
}

unsafe fn host_data<'a>(effect: *mut AEffect) -> Option<&'a mut HostData> {
    if effect.is_null() {
        return None;
    }
    ((*effect).resvd1 as *mut HostData).as_mut()
}

fn write_cstr(ptr: *mut c_void, text: &str, max: usize) {
    if ptr.is_null() {
        return;
    }
    let bytes = text.as_bytes();
    let n = bytes.len().min(max - 1);
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, n);
        *(ptr as *mut u8).add(n) = 0;
    }
}

unsafe extern "C" fn host_callback(
    effect: *mut AEffect,
    opcode: i32,
    index: i32,
    value: isize,
    ptr: *mut c_void,
    opt: f32,
) -> isize {
    let data = host_data(effect);
    match opcode {
        MASTER_VERSION => 2400,
        MASTER_CURRENT_ID => 0,
        MASTER_IDLE | MASTER_UPDATE_DISPLAY => 1,
        MASTER_WANT_MIDI => 1,
        MASTER_AUTOMATE => {
            if let Some(d) = data {
                let _ = d.touch_tx.try_send(ParamTouch::Change(index as u32, opt));
            }
            0
        }
        MASTER_BEGIN_EDIT => {
            if let Some(d) = data {
                let _ = d.touch_tx.try_send(ParamTouch::Begin(index as u32));
            }
            1
        }
        MASTER_END_EDIT => {
            if let Some(d) = data {
                let _ = d.touch_tx.try_send(ParamTouch::End(index as u32));
            }
            1
        }
        MASTER_GET_TIME => match data {
            Some(d) => &mut d.time as *mut VstTimeInfo as isize,
            None => 0,
        },
        MASTER_IO_CHANGED => {
            if let Some(d) = data {
                d.latency_changed.store(true, Ordering::Release);
            }
            1
        }
        MASTER_SIZE_WINDOW => {
            let hwnd = data.map(|d| d.editor_hwnd.load(Ordering::Relaxed)).unwrap_or(0);
            if hwnd == 0 {
                return 0;
            }
            resize_editor_hwnd(hwnd, index, value as i32);
            1
        }
        MASTER_GET_SAMPLE_RATE => data.map(|d| d.sample_rate as isize).unwrap_or(44100),
        MASTER_GET_BLOCK_SIZE => data.map(|d| d.block_size as isize).unwrap_or(2048),
        MASTER_GET_AUTOMATION_STATE => 1,
        MASTER_GET_VENDOR_STRING => {
            write_cstr(ptr, "Lightning DAW", 64);
            1
        }
        MASTER_GET_PRODUCT_STRING => {
            write_cstr(ptr, "Lightning DAW", 64);
            1
        }
        MASTER_GET_VENDOR_VERSION => 1,
        MASTER_GET_LANGUAGE => 1,
        MASTER_CAN_DO => {
            if ptr.is_null() {
                return 0;
            }
            let what = std::ffi::CStr::from_ptr(ptr as *const std::ffi::c_char);
            let yes = [
                "sendVstEvents",
                "sendVstMidiEvent",
                "sendVstTimeInfo",
                "receiveVstEvents",
                "receiveVstMidiEvent",
                "sizeWindow",
                "supplyIdle",
                "startStopProcess",
            ];
            what.to_str().is_ok_and(|w| yes.contains(&w)) as isize
        }
        _ => 0,
    }
}

// ---- Loading ---------------------------------------------------------------

/// A plugin's `AEffect`, opened, with the library it came from.
struct Opened {
    effect: *mut AEffect,
    _lib: Library,
}

unsafe fn open(binary: &Path) -> Result<Opened, String> {
    let lib = load_plugin_library(binary).map_err(|e| format!("{:?}: {}", binary, e))?;
    let main: PluginMain = match lib.get::<PluginMain>(b"VSTPluginMain\0") {
        Ok(f) => *f,
        Err(_) => *lib
            .get::<PluginMain>(b"main\0")
            .map_err(|_| "not a VST2 plugin".to_string())?,
    };
    let effect = main(host_callback);
    if effect.is_null() || (*effect).magic != MAGIC {
        return Err("the plugin did not start".to_string());
    }
    Ok(Opened { effect, _lib: lib })
}

unsafe fn dispatch(effect: *mut AEffect, op: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
    ((*effect).dispatcher)(effect, op, index, value, ptr, opt)
}

unsafe fn get_string(effect: *mut AEffect, op: i32, index: i32) -> String {
    let mut buf = [0u8; 256];
    dispatch(effect, op, index, 0, buf.as_mut_ptr() as *mut c_void, 0.0);
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).trim().to_string()
}

/// Reads a VST2 plugin's name, vendor and kind (the scanner's job).
pub fn inspect(dll: &Path) -> Result<Vec<PluginDescriptor>, String> {
    unsafe {
        let opened = open(dll)?;
        let effect = opened.effect;
        dispatch(effect, EFF_OPEN, 0, 0, std::ptr::null_mut(), 0.0);
        let category = dispatch(effect, EFF_GET_PLUG_CATEGORY, 0, 0, std::ptr::null_mut(), 0.0);
        let result = if category == CATEGORY_SHELL {
            Err("shell plugins are not supported".to_string())
        } else if (*effect).flags & FLAG_CAN_REPLACING == 0 {
            Err("the plugin cannot process in place".to_string())
        } else {
            let mut name = get_string(effect, EFF_GET_EFFECT_NAME, 0);
            if name.is_empty() {
                name = get_string(effect, EFF_GET_PRODUCT_STRING, 0);
            }
            if name.is_empty() {
                name = dll
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
            }
            let synth = (*effect).flags & FLAG_IS_SYNTH != 0 || category == CATEGORY_SYNTH;
            Ok(vec![PluginDescriptor {
                name,
                vendor: get_string(effect, EFF_GET_VENDOR_STRING, 0),
                category: if synth {
                    PluginCategory::Instrument
                } else {
                    PluginCategory::Effect
                },
                subcategories: subcategories(synth, category).to_string(),
                cid_hex: format!("{:08x}", (*effect).unique_id as u32),
                path: dll.to_path_buf(),
                binary_path: dll.to_path_buf(),
                format: PluginFormat::Vst2,
            }])
        };
        dispatch(effect, EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        result
    }
}

/// The VST2 category as VST3 sub-categories, for the browser's "Type" folders.
fn subcategories(synth: bool, category: isize) -> &'static str {
    if synth {
        return "Instrument|Synth";
    }
    match category {
        3 => "Fx|Analyzer",
        4 => "Fx|Mastering",
        5 | 7 => "Fx|Spatial",
        6 => "Fx|Reverb",
        8 => "Fx|Restoration",
        11 => "Fx|Generator",
        _ => "Fx",
    }
}

// ---- A running plugin ------------------------------------------------------

/// The selection of a VST2 program, shown as a parameter id past the real ones.
pub const PROGRAM_PARAM: u32 = 0x7fff_0000;

struct Editor {
    window: EditorWindow,
}

pub struct Vst2Instance {
    pub descriptor: PluginDescriptor,
    effect: *mut AEffect,
    host: Box<HostData>,
    touch_rx: Receiver<ParamTouch>,
    queued: Vec<(u32, f32)>,
    ins: Vec<Vec<f32>>,
    outs: Vec<Vec<f32>>,
    in_ptrs: Vec<*mut f32>,
    out_ptrs: Vec<*mut f32>,
    midi: Box<[VstMidiEvent; MAX_EVENTS]>,
    events: Box<VstEvents>,
    max_block_size: usize,
    latency_samples: u32,
    playing: bool,
    active: bool,
    editor: Option<Editor>,
    _lib: Library,
}

// SAFETY: as with `Vst3Instance`, every use goes through a Mutex and the
// instance is dropped on the UI thread.
unsafe impl Send for Vst2Instance {}

impl Vst2Instance {
    pub fn load(
        descriptor: PluginDescriptor,
        sample_rate: u32,
        max_block_size: usize,
    ) -> Result<Self, String> {
        let block_cap = max_block_size.max(2048);
        let (touch_tx, touch_rx) = bounded(1024);
        let mut host = Box::new(HostData {
            sample_rate: sample_rate as f64,
            block_size: block_cap as i32,
            time: VstTimeInfo::default(),
            touch_tx,
            latency_changed: Arc::new(AtomicBool::new(false)),
            editor_hwnd: AtomicIsize::new(0),
        });
        unsafe {
            let Opened { effect, _lib } = open(&descriptor.binary_path)?;
            if (*effect).flags & FLAG_CAN_REPLACING == 0 {
                dispatch(effect, EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
                return Err("the plugin cannot process in place".to_string());
            }
            (*effect).resvd1 = host.as_mut() as *mut HostData as isize;
            dispatch(effect, EFF_OPEN, 0, 0, std::ptr::null_mut(), 0.0);
            let channels = |n: i32| (0..n.max(2) as usize).map(|_| vec![0.0; block_cap]).collect();
            let mut ins: Vec<Vec<f32>> = channels((*effect).num_inputs);
            let mut outs: Vec<Vec<f32>> = channels((*effect).num_outputs);
            let in_ptrs = ins.iter_mut().map(|c| c.as_mut_ptr()).collect();
            let out_ptrs = outs.iter_mut().map(|c| c.as_mut_ptr()).collect();
            let mut instance = Self {
                descriptor,
                effect,
                host,
                touch_rx,
                queued: Vec::with_capacity(256),
                ins,
                outs,
                in_ptrs,
                out_ptrs,
                midi: Box::new([VstMidiEvent::default(); MAX_EVENTS]),
                events: Box::new(VstEvents {
                    num_events: 0,
                    _reserved: 0,
                    events: [std::ptr::null_mut(); MAX_EVENTS],
                }),
                max_block_size: block_cap,
                latency_samples: 0,
                playing: false,
                active: false,
                editor: None,
                _lib,
            };
            instance.resume();
            Ok(instance)
        }
    }

    fn dispatch(&self, op: i32, index: i32, value: isize, ptr: *mut c_void, opt: f32) -> isize {
        unsafe { dispatch(self.effect, op, index, value, ptr, opt) }
    }

    fn resume(&mut self) {
        let null = std::ptr::null_mut();
        self.dispatch(EFF_SET_SAMPLE_RATE, 0, 0, null, self.host.sample_rate as f32);
        self.dispatch(EFF_SET_BLOCK_SIZE, 0, self.max_block_size as isize, null, 0.0);
        self.dispatch(EFF_SET_PROCESS_PRECISION, 0, 0, null, 0.0);
        self.dispatch(EFF_MAINS_CHANGED, 0, 1, null, 0.0);
        self.dispatch(EFF_START_PROCESS, 0, 0, null, 0.0);
        self.latency_samples = unsafe { (*self.effect).initial_delay.max(0) as u32 };
        self.active = true;
    }

    fn suspend(&mut self) {
        if !std::mem::take(&mut self.active) {
            return;
        }
        let null = std::ptr::null_mut();
        self.dispatch(EFF_STOP_PROCESS, 0, 0, null, 0.0);
        self.dispatch(EFF_MAINS_CHANGED, 0, 0, null, 0.0);
    }

    pub fn deactivate(&mut self) {
        self.suspend();
    }

    pub fn reconfigure(&mut self, sample_rate: u32, max_block_size: usize) {
        let was_active = self.active;
        self.suspend();
        self.host.sample_rate = sample_rate as f64;
        let block_cap = max_block_size.max(2048);
        if block_cap > self.max_block_size {
            self.max_block_size = block_cap;
            self.host.block_size = block_cap as i32;
            for c in self.ins.iter_mut().chain(self.outs.iter_mut()) {
                c.resize(block_cap, 0.0);
            }
            self.in_ptrs = self.ins.iter_mut().map(|c| c.as_mut_ptr()).collect();
            self.out_ptrs = self.outs.iter_mut().map(|c| c.as_mut_ptr()).collect();
        }
        if was_active {
            self.resume();
        }
    }

    pub fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    pub fn latency_changed_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.host.latency_changed)
    }

    pub fn refresh_latency(&mut self) {
        self.host.latency_changed.store(false, Ordering::Release);
        self.latency_samples = unsafe { (*self.effect).initial_delay.max(0) as u32 };
    }

    pub fn touches(&self) -> Receiver<ParamTouch> {
        self.touch_rx.clone()
    }

    pub fn queue_param(&mut self, id: u32, value: f32) {
        if id == PROGRAM_PARAM {
            self.show_param(id, value);
        } else if self.queued.len() < 256 {
            self.queued.push((id, value));
        }
    }

    pub fn parameters(&self) -> Vec<(u32, String)> {
        let count = unsafe { (*self.effect).num_params };
        (0..count)
            .map(|i| {
                let name = unsafe { get_string(self.effect, EFF_GET_PARAM_NAME, i) };
                let name = if name.is_empty() { format!("Param {}", i + 1) } else { name };
                (i as u32, name)
            })
            .collect()
    }

    pub fn programs(&self) -> Option<(u32, Vec<String>)> {
        let count = unsafe { (*self.effect).num_programs };
        if count < 2 {
            return None;
        }
        let names = (0..count)
            .map(|i| {
                let name = unsafe { get_string(self.effect, EFF_GET_PROGRAM_NAME_INDEXED, i) };
                if name.is_empty() {
                    format!("Program {}", i + 1)
                } else {
                    name
                }
            })
            .collect();
        Some((PROGRAM_PARAM, names))
    }

    pub fn editor_window(&self) -> Option<isize> {
        self.editor.as_ref().map(|ed| ed.window.hwnd)
    }

    pub fn param_value(&self, id: u32) -> Option<f32> {
        unsafe {
            if id == PROGRAM_PARAM {
                let count = (*self.effect).num_programs;
                let now = self.dispatch(EFF_GET_PROGRAM, 0, 0, std::ptr::null_mut(), 0.0);
                return Some(now as f32 / (count - 1).max(1) as f32);
            }
            ((id as i32) < (*self.effect).num_params)
                .then(|| ((*self.effect).get_parameter)(self.effect, id as i32))
        }
    }

    pub fn show_param(&mut self, id: u32, value: f32) {
        unsafe {
            if id == PROGRAM_PARAM {
                let count = (*self.effect).num_programs;
                let program = (value * (count - 1).max(0) as f32).round() as isize;
                self.dispatch(EFF_SET_PROGRAM, 0, program, std::ptr::null_mut(), 0.0);
            } else if (id as i32) < (*self.effect).num_params {
                ((*self.effect).set_parameter)(self.effect, id as i32, value);
            }
        }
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
        let total = buf_l.len().min(buf_r.len());
        if total == 0 || !self.active {
            return;
        }
        let Some(process) = (unsafe { (*self.effect).process_replacing }) else {
            return;
        };
        for (id, value) in self.queued.drain(..) {
            if (id as i32) < unsafe { (*self.effect).num_params } {
                unsafe { ((*self.effect).set_parameter)(self.effect, id as i32, value) };
            }
        }
        let sr = self.host.sample_rate;
        let mut offset = 0;
        while offset < total {
            let frames = (total - offset).min(self.max_block_size);
            let last = offset + frames >= total;

            // Transport
            let at = sample_pos + offset as i64;
            let beat = match ppq {
                Some(p) => p + offset as f64 * bpm / 60.0 / sr,
                None => at as f64 * bpm / 60.0 / sr,
            };
            let mut flags = PPQ_POS_VALID | TEMPO_VALID | BARS_VALID | TIME_SIG_VALID;
            flags |= TRANSPORT_PLAYING;
            if !self.playing {
                flags |= TRANSPORT_CHANGED;
                self.playing = true;
            }
            self.host.time = VstTimeInfo {
                sample_pos: at as f64,
                sample_rate: sr,
                ppq_pos: beat,
                tempo: bpm,
                bar_start_pos: (beat / 4.0).floor() * 4.0,
                time_sig_numerator: 4,
                time_sig_denominator: 4,
                flags,
                ..Default::default()
            };

            // MIDI
            let mut n = 0;
            for &(ev_offset, ev) in midi_events {
                let ev_offset = ev_offset as usize;
                if ev_offset < offset || (!last && ev_offset >= offset + frames) || n == MAX_EVENTS {
                    continue;
                }
                let delta = (ev_offset - offset).min(frames - 1) as i32;
                let to7 = |v: f32| (v.clamp(0.0, 1.0) * 127.0).round() as u8;
                let bytes = match ev {
                    MidiEvent::NoteOn { channel, note, velocity } => {
                        [0x90 | (channel & 15), note & 127, to7(velocity).max(1)]
                    }
                    MidiEvent::NoteOff { channel, note, velocity } => {
                        [0x80 | (channel & 15), note & 127, to7(velocity)]
                    }
                    MidiEvent::ControlChange { channel, cc, value } => {
                        [0xB0 | (channel & 15), cc & 127, to7(value)]
                    }
                    MidiEvent::PitchBend { channel, value } => {
                        let v = (value.clamp(0.0, 1.0) * 16383.0).round() as u16;
                        [0xE0 | (channel & 15), (v & 127) as u8, (v >> 7) as u8]
                    }
                };
                self.midi[n] = VstMidiEvent {
                    kind: 1,
                    byte_size: std::mem::size_of::<VstMidiEvent>() as i32,
                    delta_frames: delta,
                    flags: 1,
                    midi_data: [bytes[0], bytes[1], bytes[2], 0],
                    ..Default::default()
                };
                self.events.events[n] = &mut self.midi[n];
                n += 1;
            }
            if n > 0 {
                self.events.num_events = n as i32;
                let events = self.events.as_mut() as *mut VstEvents as *mut c_void;
                self.dispatch(EFF_PROCESS_EVENTS, 0, 0, events, 0.0);
            }

            // Audio: the stereo signal goes to the first two inputs
            for c in &mut self.ins {
                c[..frames].fill(0.0);
            }
            for c in &mut self.outs {
                c[..frames].fill(0.0);
            }
            self.ins[0][..frames].copy_from_slice(&buf_l[offset..offset + frames]);
            self.ins[1][..frames].copy_from_slice(&buf_r[offset..offset + frames]);
            unsafe {
                process(
                    self.effect,
                    self.in_ptrs.as_mut_ptr(),
                    self.out_ptrs.as_mut_ptr(),
                    frames as i32,
                );
            }
            let mono = unsafe { (*self.effect).num_outputs } == 1;
            buf_l[offset..offset + frames].copy_from_slice(&self.outs[0][..frames]);
            let right = if mono { 0 } else { 1 };
            buf_r[offset..offset + frames].copy_from_slice(&self.outs[right][..frames]);
            offset += frames;
        }
    }

    pub fn open_editor(&mut self, spec: &EditorSpec) -> Result<Arc<AtomicBool>, String> {
        self.poll_editor_closed();
        if let Some(ref ed) = self.editor {
            ed.window.bring_to_front();
            return Ok(Arc::clone(&ed.window.closed_flag));
        }
        self.attach_editor(spec, None).map_err(|(e, _)| e)
    }

    /// Shows the editor in a window another plugin of the rack had, so no
    /// window closes and opens. On failure the window comes back, still open.
    pub fn open_editor_in(
        &mut self,
        spec: &EditorSpec,
        window: EditorWindow,
    ) -> Result<Arc<AtomicBool>, (String, Option<EditorWindow>)> {
        self.close_editor();
        self.attach_editor(spec, Some(window))
    }

    fn attach_editor(
        &mut self,
        spec: &EditorSpec,
        reuse: Option<EditorWindow>,
    ) -> Result<Arc<AtomicBool>, (String, Option<EditorWindow>)> {
        if unsafe { (*self.effect).flags } & FLAG_HAS_EDITOR == 0 {
            return Err((format!("{} has no editor", self.descriptor.name), reuse));
        }
        let (w, h) = self.editor_size().unwrap_or((400, 300));
        let window = match reuse {
            Some(window) => {
                window.show_as(spec.title, w, h);
                window
            }
            None => EditorWindow::create(spec, w, h).map_err(|e| (e, None))?,
        };
        self.host.editor_hwnd.store(window.hwnd, Ordering::Relaxed);
        self.dispatch(EFF_EDIT_OPEN, 0, 0, window.view as *mut c_void, 0.0);
        // Many plugins only know their size once the editor is open
        if let Some((w, h)) = self.editor_size() {
            resize_editor_hwnd(window.hwnd, w, h);
        }
        idle_timer::start(window.hwnd, self.effect);
        window.bring_to_front();
        let closed = Arc::clone(&window.closed_flag);
        self.editor = Some(Editor { window });
        Ok(closed)
    }

    fn editor_size(&self) -> Option<(i32, i32)> {
        let mut rect: *mut ERect = std::ptr::null_mut();
        let ptr = &mut rect as *mut *mut ERect as *mut c_void;
        self.dispatch(EFF_EDIT_GET_RECT, 0, 0, ptr, 0.0);
        let rect = unsafe { rect.as_ref()? };
        let (w, h) = ((rect.right - rect.left) as i32, (rect.bottom - rect.top) as i32);
        (w > 0 && h > 0).then_some((w, h))
    }

    pub fn poll_editor_closed(&mut self) {
        if self.editor.as_ref().is_some_and(|ed| ed.window.is_closed()) {
            self.close_editor();
        }
    }

    pub fn set_editor_visible(&mut self, visible: bool) {
        if let Some(ed) = &self.editor {
            ed.window.set_visible(visible);
        }
    }

    pub fn close_editor(&mut self) {
        if let Some(mut window) = self.take_editor_window() {
            window.destroy();
        }
    }

    /// Takes the plugin out of its window and hands the window over, still open.
    pub fn take_editor_window(&mut self) -> Option<EditorWindow> {
        let ed = self.editor.take()?;
        idle_timer::stop(ed.window.hwnd);
        self.dispatch(EFF_EDIT_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        self.host.editor_hwnd.store(0, Ordering::Relaxed);
        Some(ed.window)
    }

    /// The plugin's settings: its own chunk when it has one, else every
    /// parameter, after a marker telling which.
    pub fn save_state_hex(&self) -> Option<String> {
        unsafe {
            let mut bytes = Vec::new();
            if (*self.effect).flags & FLAG_PROGRAM_CHUNKS != 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let ptr = &mut data as *mut *mut u8 as *mut c_void;
                let len = self.dispatch(EFF_GET_CHUNK, 0, 0, ptr, 0.0);
                if len > 0 && !data.is_null() {
                    bytes.extend_from_slice(STATE_CHUNK);
                    bytes.extend_from_slice(std::slice::from_raw_parts(data, len as usize));
                    return Some(to_hex(&bytes));
                }
            }
            bytes.extend_from_slice(STATE_PARAMS);
            let program = self.dispatch(EFF_GET_PROGRAM, 0, 0, std::ptr::null_mut(), 0.0) as i32;
            bytes.extend_from_slice(&program.to_le_bytes());
            for i in 0..(*self.effect).num_params {
                let v = ((*self.effect).get_parameter)(self.effect, i);
                bytes.extend_from_slice(&v.to_le_bytes());
            }
            Some(to_hex(&bytes))
        }
    }

    pub fn load_state_hex(&mut self, hex: &str) {
        let Some(bytes) = from_hex(hex) else {
            return;
        };
        unsafe {
            if let Some(chunk) = bytes.strip_prefix(STATE_CHUNK) {
                let mut chunk = chunk.to_vec();
                let ptr = chunk.as_mut_ptr() as *mut c_void;
                self.dispatch(EFF_SET_CHUNK, 0, chunk.len() as isize, ptr, 0.0);
            } else if let Some(rest) = bytes.strip_prefix(STATE_PARAMS) {
                let Some((program, values)) = rest.split_first_chunk::<4>() else {
                    return;
                };
                let program = i32::from_le_bytes(*program) as isize;
                self.dispatch(EFF_SET_PROGRAM, 0, program, std::ptr::null_mut(), 0.0);
                for (i, v) in values.as_chunks::<4>().0.iter().enumerate() {
                    if i as i32 >= (*self.effect).num_params {
                        break;
                    }
                    let v = f32::from_le_bytes(*v);
                    ((*self.effect).set_parameter)(self.effect, i as i32, v);
                }
            }
        }
    }
}

const STATE_CHUNK: &[u8] = b"LDV2C";
const STATE_PARAMS: &[u8] = b"LDV2P";

/// The plugin's own data in a VST2 preset file that keeps it as a chunk.
pub fn fx_file_chunk(file: &[u8]) -> Option<&[u8]> {
    let int = |at: usize| -> Option<usize> {
        Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    if file.get(0..4)? != b"CcnK" {
        return None;
    }
    let size_at = match file.get(8..12)? {
        // Bank chunk: header, program count, 128 reserved bytes, size, data
        b"FBCh" => 156,
        // Program chunk: header, count, name[28], size, data
        b"FxCh" => 56,
        _ => return None,
    };
    file.get(size_at + 4..size_at + 4 + int(size_at)?)
}

/// A VST2 preset file (`.fxb` bank or `.fxp` program, as other hosts save them)
/// as the settings `load_state_hex` takes: the plugin's chunk, or the
/// parameters of the current program.
pub fn state_from_fx_file(file: &[u8]) -> Option<Vec<u8>> {
    let int = |at: usize| -> Option<usize> {
        Some(u32::from_be_bytes(file.get(at..at + 4)?.try_into().ok()?) as usize)
    };
    let params = |program: usize, from: usize| -> Option<Vec<u8>> {
        // FxCk: magic, size, "FxCk", version, id, fx version, count, name[28], values
        if file.get(from..from + 4)? != b"CcnK" || file.get(from + 8..from + 12)? != b"FxCk" {
            return None;
        }
        let count = int(from + 24)?;
        let values = file.get(from + 56..from + 56 + count.checked_mul(4)?)?;
        let mut out = STATE_PARAMS.to_vec();
        out.extend((program as i32).to_le_bytes());
        for v in values.as_chunks::<4>().0 {
            out.extend(f32::from_be_bytes(*v).to_le_bytes());
        }
        Some(out)
    };
    if file.get(0..4)? != b"CcnK" {
        return None;
    }
    if let Some(chunk) = fx_file_chunk(file) {
        return Some([STATE_CHUNK, chunk].concat());
    }
    match file.get(8..12)? {
        b"FxCk" => params(0, 0),
        // Bank of programs: version 2 names the current one; each is an FxCk
        b"FxBk" => {
            let count = int(24)?;
            let current = if int(12)? >= 2 { int(28)? } else { 0 };
            let current = if current < count { current } else { 0 };
            let mut at: usize = 156;
            for _ in 0..current {
                at = at.checked_add(8 + int(at + 4)?)?;
            }
            params(current, at)
        }
        _ => None,
    }
}

impl Drop for Vst2Instance {
    fn drop(&mut self) {
        self.close_editor();
        self.suspend();
        self.dispatch(EFF_CLOSE, 0, 0, std::ptr::null_mut(), 0.0);
        // `host` and then the library go after the plugin is closed
    }
}

/// VST2 editors expect `effEditIdle` regularly; a window timer sends it.
#[cfg(windows)]
mod idle_timer {
    use super::{dispatch, AEffect, EFF_EDIT_IDLE};
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetPropW, KillTimer, RemovePropW, SetPropW, SetTimer,
    };

    const TIMER_ID: usize = 0x5632;
    const PROP: &[u16] = &[
        b'L' as u16, b'D' as u16, b'A' as u16, b'W' as u16, b'_' as u16, b'V' as u16, b'S' as u16,
        b'T' as u16, b'2' as u16, 0,
    ];

    unsafe extern "system" fn tick(hwnd: HWND, _msg: u32, _id: usize, _time: u32) {
        let effect = GetPropW(hwnd, PROP.as_ptr()) as *mut AEffect;
        if !effect.is_null() {
            dispatch(effect, EFF_EDIT_IDLE, 0, 0, std::ptr::null_mut(), 0.0);
        }
    }

    pub fn start(hwnd: isize, effect: *mut AEffect) {
        unsafe {
            SetPropW(hwnd as HWND, PROP.as_ptr(), effect as _);
            SetTimer(hwnd as HWND, TIMER_ID, 30, Some(tick));
        }
    }

    pub fn stop(hwnd: isize) {
        unsafe {
            KillTimer(hwnd as HWND, TIMER_ID);
            RemovePropW(hwnd as HWND, PROP.as_ptr());
        }
    }
}

#[cfg(not(windows))]
mod idle_timer {
    pub fn start(_hwnd: isize, _effect: *mut super::AEffect) {}
    pub fn stop(_hwnd: isize) {}
}

/// Whether a DLL exports a VST2 entry point, read from its export table
/// without loading it (loading runs code). Only 64-bit DLLs qualify.
pub fn is_vst2_dll(path: &Path) -> bool {
    pe_exports(path)
        .map(|names| names.iter().any(|n| n == "VSTPluginMain" || n == "main"))
        .unwrap_or(false)
}

fn pe_exports(path: &Path) -> Option<Vec<String>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let mut read_at = |pos: u64, len: usize| -> Option<Vec<u8>> {
        let mut buf = vec![0u8; len];
        f.seek(SeekFrom::Start(pos)).ok()?;
        f.read_exact(&mut buf).ok()?;
        Some(buf)
    };
    let u16_at = |b: &[u8], i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);

    let dos = read_at(0, 64)?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let pe = u32_at(&dos, 0x3c) as u64;
    let head = read_at(pe, 24)?;
    if &head[..4] != b"PE\0\0" || u16_at(&head, 4) != 0x8664 {
        return None;
    }
    let sections = u16_at(&head, 6) as usize;
    let opt_size = u16_at(&head, 20) as usize;
    let opt = read_at(pe + 24, opt_size)?;
    if u16_at(&opt, 0) != 0x20b || opt_size < 120 {
        return None;
    }
    let export_rva = u32_at(&opt, 112);
    if export_rva == 0 {
        return Some(Vec::new());
    }
    let table = read_at(pe + 24 + opt_size as u64, sections * 40)?;
    let to_offset = |rva: u32| -> Option<u64> {
        (0..sections).find_map(|s| {
            let sec = &table[s * 40..s * 40 + 40];
            let (vsize, vaddr) = (u32_at(sec, 8), u32_at(sec, 12));
            let (raw_size, raw_ptr) = (u32_at(sec, 16), u32_at(sec, 20));
            let span = vsize.max(raw_size);
            (rva >= vaddr && rva < vaddr + span).then(|| (rva - vaddr + raw_ptr) as u64)
        })
    };
    let dir = read_at(to_offset(export_rva)?, 40)?;
    let count = (u32_at(&dir, 24) as usize).min(65536);
    let names_at = to_offset(u32_at(&dir, 32))?;
    let rvas = read_at(names_at, count * 4)?;
    let mut names = Vec::with_capacity(count);
    for i in 0..count {
        let at = to_offset(u32_at(&rvas, i * 4))?;
        let raw = read_at(at, 64).or_else(|| read_at(at, 16))?;
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        names.push(String::from_utf8_lossy(&raw[..end]).into_owned());
    }
    Some(names)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fx_header(kind: &[u8; 4], version: u32, count: u32) -> Vec<u8> {
        let mut out = b"CcnK".to_vec();
        out.extend(0u32.to_be_bytes());
        out.extend(kind);
        out.extend(version.to_be_bytes());
        out.extend(b"Test");
        out.extend(1u32.to_be_bytes());
        out.extend(count.to_be_bytes());
        out
    }

    fn fx_program(values: &[f32]) -> Vec<u8> {
        let mut out = fx_header(b"FxCk", 1, values.len() as u32);
        out.extend([0u8; 28]);
        for v in values {
            out.extend(v.to_be_bytes());
        }
        let size = (out.len() - 8) as u32;
        out[4..8].copy_from_slice(&size.to_be_bytes());
        out
    }

    #[test]
    fn reads_fx_files() {
        let mut bank = fx_header(b"FBCh", 2, 1);
        bank.extend([0u8; 128]);
        bank.extend(3u32.to_be_bytes());
        bank.extend(b"abc");
        assert_eq!(state_from_fx_file(&bank).unwrap(), b"LDV2Cabc");

        // A bank of programs: the current one (the second) is taken
        let mut bank = fx_header(b"FxBk", 2, 2);
        let mut reserved = [0u8; 128];
        reserved[..4].copy_from_slice(&1u32.to_be_bytes());
        bank.extend(reserved);
        bank.extend(fx_program(&[0.25, 0.5]));
        bank.extend(fx_program(&[1.0, 0.75]));
        let mut want = b"LDV2P".to_vec();
        want.extend(1i32.to_le_bytes());
        want.extend(1.0f32.to_le_bytes());
        want.extend(0.75f32.to_le_bytes());
        assert_eq!(state_from_fx_file(&bank).unwrap(), want);
        assert!(state_from_fx_file(&bank[..bank.len() - 2]).is_none());
        assert!(state_from_fx_file(b"VST3").is_none());
    }

    #[test]
    fn abi_sizes() {
        assert_eq!(std::mem::size_of::<VstMidiEvent>(), 32);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(std::mem::size_of::<AEffect>(), 192);
    }

    /// Real-machine check against the VST2 folder Studio One scans.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn loads_valhalla_plate() {
        let dll = std::path::PathBuf::from(r"C:\Program Files\Vstplugins\ValhallaPlate_x64.dll");
        assert!(is_vst2_dll(&dll));
        let desc = inspect(&dll).unwrap().remove(0);
        eprintln!("{} / {} / {:?}", desc.name, desc.vendor, desc.category);
        let mut inst = Vst2Instance::load(desc, 48000, 512).unwrap();
        let state = inst.save_state_hex().unwrap();
        let mut l = vec![0.0f32; 512];
        let mut r = vec![0.0f32; 512];
        l[0] = 1.0;
        r[0] = 1.0;
        inst.process_stereo(&mut l, &mut r, &[], 120.0, 0, None);
        inst.load_state_hex(&state);
        assert!(!inst.parameters().is_empty());
        assert!(!is_vst2_dll(std::path::Path::new(r"C:\Windows\System32\kernel32.dll")));
    }

    /// Opens a VST2 editor, lets its idle timer run, and closes it.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn opens_vst2_editor() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
        };
        let dll = std::path::PathBuf::from(r"C:\Program Files\Vstplugins\OTT_x64.dll");
        let desc = inspect(&dll).unwrap().remove(0);
        let mut inst = Vst2Instance::load(desc, 48000, 512).unwrap();
        inst.open_editor(&EditorSpec::titled("OTT test")).unwrap();
        let hwnd = inst.editor_window().unwrap();
        let mut rect = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::UI::WindowsAndMessaging::GetClientRect(hwnd as _, &mut rect) };
        eprintln!("client {}x{}", rect.right, rect.bottom);
        let end = std::time::Instant::now() + std::time::Duration::from_millis(800);
        while std::time::Instant::now() < end {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        inst.close_editor();
        assert!(inst.editor_window().is_none());
    }

    /// Switching tabs hands the window from one plugin to the next: the same
    /// window stays open and shows the new plugin.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn tab_switch_keeps_the_window() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindow, IsWindow, IsWindowVisible, GW_CHILD,
        };
        let dll = std::path::PathBuf::from(r"C:\Program Files\Vstplugins\OTT_x64.dll");
        let desc = inspect(&dll).unwrap().remove(0);
        let mut a = Vst2Instance::load(desc.clone(), 48000, 512).unwrap();
        let mut b = Vst2Instance::load(desc, 48000, 512).unwrap();
        let spec = EditorSpec { title: "A", tabs: true, at: Some((200, 200)) };
        let flag = a.open_editor(&spec).unwrap();
        let hwnd = a.editor_window().unwrap();
        crate::vst3_host::editor_window::hold_view(hwnd, true);
        let window = a.take_editor_window().unwrap();
        assert!(a.editor_window().is_none());
        let spec = EditorSpec { title: "B", tabs: true, at: None };
        let flag_b = b.open_editor_in(&spec, window).map_err(|(e, _)| e).unwrap();
        crate::vst3_host::editor_window::hold_view(hwnd, false);
        assert_eq!(b.editor_window(), Some(hwnd));
        assert!(Arc::ptr_eq(&flag, &flag_b));
        unsafe {
            assert!(IsWindow(hwnd as _) != 0 && IsWindowVisible(hwnd as _) != 0);
            let view = GetWindow(hwnd as _, GW_CHILD);
            assert!(IsWindowVisible(view) != 0);
            assert!(!GetWindow(view, GW_CHILD).is_null(), "plugin is in the view");
        }
        b.close_editor();
        unsafe { assert!(IsWindow(hwnd as _) == 0) };
    }

    /// The rack's tabs above a VST2 editor: drawn, clickable, and the plugin
    /// keeps its full size below them.
    #[test]
    #[ignore]
    #[cfg(windows)]
    fn tabs_above_vst2_editor() {
        use crate::vst3_host::editor_window::{set_tabs, take_tab_clicks, Tab, TabClick};
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetClientRect, GetWindow, PeekMessageW, SendMessageW,
            TranslateMessage, GW_CHILD, MSG, PM_REMOVE, WM_LBUTTONDOWN,
        };
        let pump = |ms: u64| {
            let end = std::time::Instant::now() + std::time::Duration::from_millis(ms);
            while std::time::Instant::now() < end {
                unsafe {
                    let mut msg: MSG = std::mem::zeroed();
                    while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        };
        let dll = std::path::PathBuf::from(r"C:\Program Files\Vstplugins\OTT_x64.dll");
        let desc = inspect(&dll).unwrap().remove(0);
        let mut inst = Vst2Instance::load(desc, 48000, 512).unwrap();
        let spec = EditorSpec { title: "OTT — Tabs test", tabs: true, at: Some((200, 200)) };
        inst.open_editor(&spec).unwrap();
        let hwnd = inst.editor_window().unwrap();
        let tab = |id: u64, name: &str, on: bool, loaded: bool| Tab {
            id,
            name: name.to_string(),
            on,
            loaded,
            current: id == 2,
            has_default: false,
        };
        set_tabs(
            hwnd,
            &[
                tab(1, "RX 10 Voice De-noise", true, true),
                tab(2, "OTT", true, true),
                tab(3, "T-De-Esser", false, true),
                tab(4, "ValhallaPlate", true, false),
                tab(5, "Ozone 11 Equalizer", true, true),
            ],
        );
        unsafe {
            use windows_sys::Win32::UI::WindowsAndMessaging::{
                SetWindowPos, HWND_TOPMOST, SWP_NOMOVE, SWP_NOSIZE,
            };
            SetWindowPos(hwnd as _, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
        }
        pump(300);
        let (mut outer, mut view) = unsafe { (std::mem::zeroed::<RECT>(), std::mem::zeroed::<RECT>()) };
        unsafe {
            GetClientRect(hwnd as _, &mut outer);
            GetClientRect(GetWindow(hwnd as _, GW_CHILD), &mut view);
        }
        let (w, h) = inst.editor_size().unwrap();
        eprintln!("outer {}x{}, view {}x{}, plugin {}x{}", outer.right, outer.bottom, view.right, view.bottom, w, h);
        assert_eq!((view.right, view.bottom), (w.max(240), h.max(160)));
        assert!(outer.bottom > view.bottom);
        let strip = outer.bottom - view.bottom;
        // Clicks: the first tab's name, the third tab's dot, the current tab's name
        let at = |x: i32| ((strip / 2) << 16 | x) as isize;
        let first_name = 4 + strip;
        unsafe {
            SendMessageW(hwnd as _, WM_LBUTTONDOWN, 0, at(first_name + 20));
        }
        let clicks: Vec<TabClick> = take_tab_clicks().into_iter().map(|(_, c)| c).collect();
        assert_eq!(clicks, vec![TabClick::Show(1)]);
        let hold = std::env::var("LDAW_HOLD_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
        pump(hold);
        eprintln!("after hold: {:?}", take_tab_clicks());
        inst.close_editor();
    }
}
