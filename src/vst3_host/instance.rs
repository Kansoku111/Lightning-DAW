use crate::model::plugin::PluginDescriptor;
use crate::vst3_host::editor_window::{EditorSpec, EditorWindow};
use crate::vst3_host::presets::{same_class, Preset};
use crate::vst3_host::host_app::{
    ParamTouch,
    ComponentHandler, HostApplication, HostEventList, HostParamChanges, MemoryStream, PlugFrame,
};
use crossbeam_channel::{bounded, unbounded, Receiver};
use libloading::Library;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock, Weak};
use vst3::Steinberg::Vst::{
    IUnitInfo, IUnitInfoTrait, ParameterInfo, ParameterInfo_, ProgramListInfo, String128,
    AudioBusBuffers, AudioBusBuffers__type0, BusDirections_, BusInfo, Event, Event__type0,
    Event_::EventFlags_, Event_::EventTypes_, IAudioProcessor, IAudioProcessorTrait, IComponent,
    IComponentHandler, IComponentTrait, IConnectionPoint, IConnectionPointTrait, IEditController,
    IEditControllerTrait, IEventList, IHostApplication, IMidiMapping, IMidiMappingTrait,
    IParameterChanges, MediaTypes_, NoteOffEvent, NoteOnEvent, ParamID, ParamValue, ProcessContext,
    ProcessContext_::StatesAndFlags_, ProcessData, ProcessModes_, ProcessSetup,
    SymbolicSampleSizes_,
};
use vst3::Steinberg::{
    kPlatformTypeHWND, kResultOk, FUnknown, IBStream, IPlugFrame, IPlugView, IPlugViewTrait,
    IPluginBaseTrait, IPluginFactory, IPluginFactoryTrait, ViewRect, TUID,
};
use vst3::{ComPtr, ComWrapper, Interface};

type GetPluginFactoryFn = unsafe extern "system" fn() -> *mut IPluginFactory;
#[cfg(windows)]
type InitDllFn = unsafe extern "system" fn() -> bool;
#[cfg(windows)]
type ExitDllFn = unsafe extern "system" fn() -> bool;

/// Reference-counted VST3 DLL module that guarantees `InitDll` is called once on load
/// and `ExitDll` is called ONLY after ALL COM objects from this DLL have been released.
pub(crate) struct Vst3Module {
    lib: Library,
    #[cfg(windows)]
    did_init_dll: bool,
}

unsafe impl Send for Vst3Module {}
unsafe impl Sync for Vst3Module {}

impl Vst3Module {
    pub(crate) fn load_shared(path: &Path) -> Result<Arc<Self>, String> {
        static CACHE: OnceLock<Mutex<HashMap<PathBuf, Weak<Vst3Module>>>> = OnceLock::new();
        let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
        let mut map = cache.lock();

        if let Some(existing) = map.get(path).and_then(|w| w.upgrade()) {
            return Ok(existing);
        }

        unsafe {
            let lib = super::scanner::load_plugin_library(path)
                .map_err(|e| format!("Failed to load VST3 binary {:?}: {}", path, e))?;

            #[cfg(windows)]
            let mut did_init_dll = false;
            #[cfg(windows)]
            if let Ok(init_fn) = lib.get::<InitDllFn>(b"InitDll\0") {
                did_init_dll = init_fn();
            }

            let module = Arc::new(Self {
                lib,
                #[cfg(windows)]
                did_init_dll,
            });
            map.insert(path.to_path_buf(), Arc::downgrade(&module));
            Ok(module)
        }
    }

    pub(crate) unsafe fn get_factory(&self) -> Result<ComPtr<IPluginFactory>, String> {
        let get_factory = self
            .lib
            .get::<GetPluginFactoryFn>(b"GetPluginFactory\0")
            .map_err(|e| format!("Missing GetPluginFactory: {}", e))?;
        ComPtr::<IPluginFactory>::from_raw(get_factory())
            .ok_or_else(|| "GetPluginFactory returned null".to_string())
    }
}

impl Drop for Vst3Module {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.did_init_dll {
            unsafe {
                if let Ok(exit_fn) = self.lib.get::<ExitDllFn>(b"ExitDll\0") {
                    let _ = exit_fn();
                }
            }
        }
    }
}

/// How plugin data is kept in the song file.
pub fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut hex = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        let _ = write!(&mut hex, "{:02x}", b);
    }
    hex
}

pub fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

#[derive(Debug, Clone, Copy)]
pub enum MidiEvent {
    NoteOn {
        channel: u8,
        note: u8,
        velocity: f32,
    },
    NoteOff {
        channel: u8,
        note: u8,
        velocity: f32,
    },
    ControlChange {
        channel: u8,
        cc: u8,
        value: f32, // 0.0..=1.0
    },
    PitchBend {
        channel: u8,
        value: f32, // 0.0..=1.0 (0.5 = center)
    },
}

impl MidiEvent {
    pub fn channel(&self) -> u8 {
        match *self {
            MidiEvent::NoteOn { channel, .. }
            | MidiEvent::NoteOff { channel, .. }
            | MidiEvent::ControlChange { channel, .. }
            | MidiEvent::PitchBend { channel, .. } => channel,
        }
    }
}

struct OpenEditor {
    view: ComPtr<IPlugView>,
    _frame: ComWrapper<PlugFrame>,
    window: EditorWindow,
}

/// A live instantiated VST3 plugin capable of real-time stereo processing and native Win32 GUI hosting.
pub struct Vst3Instance {
    pub descriptor: PluginDescriptor,
    _host_app: ComWrapper<HostApplication>,
    _handler: ComWrapper<ComponentHandler>,
    param_rx: Receiver<(ParamID, ParamValue)>,
    touch_rx: Receiver<ParamTouch>,
    /// Automated values for the next block
    automated: Vec<(ParamID, ParamValue)>,
    event_list: ComWrapper<HostEventList>,
    param_changes: ComWrapper<HostParamChanges>,
    // Wrapped in Option so Drop can deterministically release COM objects BEFORE `_module` drops!
    component: Option<ComPtr<IComponent>>,
    processor: Option<ComPtr<IAudioProcessor>>,
    controller: Option<ComPtr<IEditController>>,
    midi_mapping: Option<ComPtr<IMidiMapping>>,
    separate_controller: bool,
    connected_points: bool,
    in_channels: i32,
    out_channels: i32,
    sample_rate: f64,
    max_block_size: usize,
    scratch_in_l: Vec<f32>,
    scratch_in_r: Vec<f32>,
    scratch_out_l: Vec<f32>,
    scratch_out_r: Vec<f32>,
    editor: Option<OpenEditor>,
    latency_samples: u32,
    latency_changed: Arc<AtomicBool>,
    /// False once the instance has been taken out of use (`deactivate`)
    active: bool,
    /// The next block is processed with the transport standing still
    stopped: bool,
    // Dropped LAST after all COM pointers are released!
    _module: Arc<Vst3Module>,
}

// SAFETY: Access to Vst3Instance is synchronized via Mutex; audio callback uses try_lock().
// Destruction is guaranteed to happen on the UI thread via App's pending_drops queue.
unsafe impl Send for Vst3Instance {}

impl Vst3Instance {
    pub fn load(
        descriptor: PluginDescriptor,
        sample_rate: u32,
        max_block_size: usize,
    ) -> Result<Self, String> {
        Self::load_with(descriptor, sample_rate, max_block_size, |_| Ok(()))
    }

    /// `load`, with `connect` run on the new component before it is activated
    /// (binding it to an ARA document has to happen then).
    pub fn load_with(
        descriptor: PluginDescriptor,
        sample_rate: u32,
        max_block_size: usize,
        connect: impl FnOnce(*mut c_void) -> Result<(), String>,
    ) -> Result<Self, String> {
        let cid_u8 = descriptor
            .cid_bytes()
            .ok_or_else(|| format!("Invalid CID for {}", descriptor.name))?;
        let mut cid: TUID = [0; 16];
        for i in 0..16 {
            cid[i] = cid_u8[i] as i8;
        }

        let module = Vst3Module::load_shared(&descriptor.binary_path)?;

        unsafe {
            let factory = module.get_factory()?;

            let mut raw_comp: *mut c_void = std::ptr::null_mut();
            let res = factory.createInstance(
                cid.as_ptr(),
                IComponent::IID.as_ptr() as *const i8,
                &mut raw_comp,
            );
            if res != kResultOk || raw_comp.is_null() {
                return Err(format!("createInstance(IComponent) failed: {}", res));
            }
            let component = ComPtr::<IComponent>::from_raw(raw_comp as *mut IComponent)
                .ok_or_else(|| "Null IComponent".to_string())?;

            let host_app = ComWrapper::new(HostApplication);
            let host_unknown = host_app
                .as_com_ref::<IHostApplication>()
                .unwrap()
                .as_ptr() as *mut FUnknown;

            let init_res = component.initialize(host_unknown);
            if init_res != kResultOk {
                return Err(format!("IComponent::initialize failed: {}", init_res));
            }

            let Some(processor) = component.cast::<IAudioProcessor>() else {
                let _ = component.terminate();
                return Err("Plugin does not implement IAudioProcessor".to_string());
            };

            let (param_tx, param_rx) = unbounded();
            // Bounded: nothing may pile up when nobody listens
            let (touch_tx, touch_rx) = bounded(1024);
            let latency_changed = Arc::new(AtomicBool::new(false));
            let handler = ComWrapper::new(ComponentHandler {
                param_tx,
                touch_tx,
                latency_changed: Arc::clone(&latency_changed),
            });

            // Try single-component IEditController first; otherwise instantiate separate controller
            let mut separate_controller = false;
            let mut connected_points = false;
            let controller = if let Some(ctrl) = component.cast::<IEditController>() {
                let handler_ptr = handler.as_com_ref::<IComponentHandler>().unwrap().as_ptr();
                let _ = ctrl.setComponentHandler(handler_ptr);
                Some(ctrl)
            } else {
                let mut ctrl_cid: TUID = [0; 16];
                if component.getControllerClassId(&mut ctrl_cid) == kResultOk {
                    let mut raw_ctrl: *mut c_void = std::ptr::null_mut();
                    if factory.createInstance(
                        ctrl_cid.as_ptr(),
                        IEditController::IID.as_ptr() as *const i8,
                        &mut raw_ctrl,
                    ) == kResultOk
                        && !raw_ctrl.is_null()
                    {
                        if let Some(ctrl) =
                            ComPtr::<IEditController>::from_raw(raw_ctrl as *mut IEditController)
                        {
                            if ctrl.initialize(host_unknown) == kResultOk {
                                separate_controller = true;
                                let handler_ptr =
                                    handler.as_com_ref::<IComponentHandler>().unwrap().as_ptr();
                                let _ = ctrl.setComponentHandler(handler_ptr);

                                if let (Some(cp_comp), Some(cp_ctrl)) = (
                                    component.cast::<IConnectionPoint>(),
                                    ctrl.cast::<IConnectionPoint>(),
                                ) {
                                    let _ = cp_comp.connect(cp_ctrl.as_ptr());
                                    let _ = cp_ctrl.connect(cp_comp.as_ptr());
                                    connected_points = true;
                                }
                                Some(ctrl)
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                }
            };

            let midi_mapping = controller.as_ref().and_then(|c| c.cast::<IMidiMapping>());

            // Query audio bus channel counts & deactivate auxiliary buses
            let audio_in_count =
                component.getBusCount(MediaTypes_::kAudio, BusDirections_::kInput);
            let audio_out_count =
                component.getBusCount(MediaTypes_::kAudio, BusDirections_::kOutput);
            let event_in_count =
                component.getBusCount(MediaTypes_::kEvent, BusDirections_::kInput);

            let mut in_channels = 0;
            for i in 0..audio_in_count {
                let active = if i == 0 { 1 } else { 0 };
                let _ = component.activateBus(
                    MediaTypes_::kAudio,
                    BusDirections_::kInput,
                    i,
                    active,
                );
                if i == 0 {
                    let mut info: BusInfo = std::mem::zeroed();
                    if component.getBusInfo(
                        MediaTypes_::kAudio,
                        BusDirections_::kInput,
                        0,
                        &mut info,
                    ) == kResultOk
                    {
                        in_channels = info.channelCount.clamp(1, 2);
                    } else {
                        in_channels = 2;
                    }
                }
            }

            let mut out_channels = 0;
            for i in 0..audio_out_count {
                let active = if i == 0 { 1 } else { 0 };
                let _ = component.activateBus(
                    MediaTypes_::kAudio,
                    BusDirections_::kOutput,
                    i,
                    active,
                );
                if i == 0 {
                    let mut info: BusInfo = std::mem::zeroed();
                    if component.getBusInfo(
                        MediaTypes_::kAudio,
                        BusDirections_::kOutput,
                        0,
                        &mut info,
                    ) == kResultOk
                    {
                        out_channels = info.channelCount.clamp(1, 2);
                    } else {
                        out_channels = 2;
                    }
                }
            }

            if event_in_count > 0 {
                let _ = component.activateBus(
                    MediaTypes_::kEvent,
                    BusDirections_::kInput,
                    0,
                    1,
                );
            }

            // Use a generous maxSamplesPerBlock (at least 2048) to handle WASAPI shared buffers without chunking
            let block_cap = max_block_size.max(2048);
            let mut instance = Self {
                descriptor,
                _host_app: host_app,
                _handler: handler,
                param_rx,
                touch_rx,
                automated: Vec::with_capacity(64),
                event_list: ComWrapper::new(HostEventList::new()),
                param_changes: ComWrapper::new(HostParamChanges::new()),
                component: Some(component),
                processor: Some(processor),
                controller,
                midi_mapping,
                separate_controller,
                connected_points,
                in_channels,
                out_channels,
                sample_rate: sample_rate as f64,
                max_block_size: block_cap,
                scratch_in_l: vec![0.0; block_cap],
                scratch_in_r: vec![0.0; block_cap],
                scratch_out_l: vec![0.0; block_cap],
                scratch_out_r: vec![0.0; block_cap],
                editor: None,
                latency_samples: 0,
                latency_changed,
                active: false,
                stopped: false,
                _module: module,
            };
            instance.activate(connect)?;
            Ok(instance)
        }
    }

    unsafe fn activate(
        &mut self,
        connect: impl FnOnce(*mut c_void) -> Result<(), String>,
    ) -> Result<(), String> {
        let (Some(component), Some(processor)) = (&self.component, &self.processor) else {
            return Ok(());
        };
        connect(component.as_ptr() as *mut c_void)?;
        let mut setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32,
            maxSamplesPerBlock: self.max_block_size as i32,
            sampleRate: self.sample_rate,
        };
        let _ = processor.setupProcessing(&mut setup);
        let _ = component.setActive(1);
        let _ = processor.setProcessing(1);
        self.latency_samples = processor.getLatencySamples();
        self.active = true;

        if let Some(ctrl) = self.controller.as_ref().filter(|_| self.separate_controller) {
            let stream = ComWrapper::new(MemoryStream::new(Vec::new()));
            let stream_ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
            if component.getState(stream_ptr) == kResultOk {
                let data = stream.to_bytes();
                let read_stream = ComWrapper::new(MemoryStream::new(data));
                let _ =
                    ctrl.setComponentState(read_stream.as_com_ref::<IBStream>().unwrap().as_ptr());
            }
        }
        Ok(())
    }

    /// Stops processing for good; the instance only waits to be dropped.
    pub fn deactivate(&mut self) {
        if !std::mem::take(&mut self.active) {
            return;
        }
        unsafe {
            if let Some(ref proc_) = self.processor {
                let _ = proc_.setProcessing(0);
            }
            if let Some(ref comp) = self.component {
                let _ = comp.setActive(0);
            }
        }
    }

    /// A block of an ARA event: the plugin renders it from the song position,
    /// which counts while the transport stands still too.
    pub fn process_ara(
        &mut self,
        buf_l: &mut [f32],
        buf_r: &mut [f32],
        bpm: f64,
        sample_pos: i64,
        ppq: f64,
        playing: bool,
    ) {
        self.stopped = !playing;
        self.process_stereo(buf_l, buf_r, &[], bpm, sample_pos, Some(ppq));
        self.stopped = false;
    }

    /// Reconfigure sample rate / max block size when the user switches audio device.
    pub fn reconfigure(&mut self, sample_rate: u32, max_block_size: usize) {
        let block_cap = max_block_size.max(2048);
        self.sample_rate = sample_rate as f64;
        if block_cap > self.max_block_size {
            self.max_block_size = block_cap;
            self.scratch_in_l.resize(block_cap, 0.0);
            self.scratch_in_r.resize(block_cap, 0.0);
            self.scratch_out_l.resize(block_cap, 0.0);
            self.scratch_out_r.resize(block_cap, 0.0);
        }
        if !self.active {
            return;
        }
        if let (Some(ref comp), Some(ref proc_)) = (&self.component, &self.processor) {
            unsafe {
                let _ = proc_.setProcessing(0);
                let _ = comp.setActive(0);
                let mut setup = ProcessSetup {
                    processMode: ProcessModes_::kRealtime,
                    symbolicSampleSize: SymbolicSampleSizes_::kSample32,
                    maxSamplesPerBlock: self.max_block_size as i32,
                    sampleRate: self.sample_rate,
                };
                let _ = proc_.setupProcessing(&mut setup);
                let _ = comp.setActive(1);
                let _ = proc_.setProcessing(1);
                self.latency_samples = proc_.getLatencySamples();
            }
        }
    }

    /// Processing delay the plugin adds, in samples.
    pub fn latency_samples(&self) -> u32 {
        self.latency_samples
    }

    /// The flag a plugin raises when its latency changes (checked lock-free by the UI).
    pub fn latency_changed_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.latency_changed)
    }

    /// Reads the latency again after the plugin reported a change (UI thread).
    pub fn refresh_latency(&mut self) {
        self.latency_changed.store(false, Ordering::Release);
        if let Some(ref proc_) = self.processor {
            self.latency_samples = unsafe { proc_.getLatencySamples() };
        }
    }

    /// Edits made in the plugin's window.
    pub fn touches(&self) -> Receiver<ParamTouch> {
        self.touch_rx.clone()
    }

    /// Sets a parameter (0..1) with the next block that is processed.
    pub fn queue_param(&mut self, id: u32, value: f32) {
        if self.automated.len() < 256 {
            self.automated.push((id, value as f64));
        }
    }

    /// The parameters that can be automated: (id, name).
    pub fn parameters(&self) -> Vec<(u32, String)> {
        let Some(ref ctrl) = self.controller else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for index in 0..unsafe { ctrl.getParameterCount() } {
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            if unsafe { ctrl.getParameterInfo(index, &mut info) } != kResultOk {
                continue;
            }
            let flags = info.flags as i64;
            let can = flags & ParameterInfo_::ParameterFlags_::kCanAutomate as i64 != 0;
            let hidden = flags & ParameterInfo_::ParameterFlags_::kIsHidden as i64 != 0;
            if !can || hidden {
                continue;
            }
            let length = info.title.iter().position(|&c| c == 0).unwrap_or(info.title.len());
            let title: Vec<u16> = info.title[..length].iter().map(|&c| c as u16).collect();
            out.push((info.id, String::from_utf16_lossy(&title)));
        }
        out
    }

    /// The plugin's own programs: (the parameter that picks one, their names).
    pub fn programs(&self) -> Option<(u32, Vec<String>)> {
        let ctrl = self.controller.as_ref()?;
        let program_change = ParameterInfo_::ParameterFlags_::kIsProgramChange as i64;
        let (param, count) = (0..unsafe { ctrl.getParameterCount() }).find_map(|index| {
            let mut info: ParameterInfo = unsafe { std::mem::zeroed() };
            let ok = unsafe { ctrl.getParameterInfo(index, &mut info) } == kResultOk;
            (ok && info.flags as i64 & program_change != 0 && info.stepCount > 0)
                .then_some((info.id, info.stepCount as usize + 1))
        })?;
        let units = ctrl.cast::<IUnitInfo>();
        let list = units.as_ref().and_then(|u| {
            let mut info: ProgramListInfo = unsafe { std::mem::zeroed() };
            (unsafe { u.getProgramListCount() > 0 && u.getProgramListInfo(0, &mut info) == kResultOk })
                .then_some(info.id)
        });
        let names = (0..count)
            .map(|i| {
                units
                    .as_ref()
                    .zip(list)
                    .and_then(|(u, list)| {
                        let mut name: String128 = unsafe { std::mem::zeroed() };
                        let ok = unsafe { u.getProgramName(list, i as i32, &mut name) };
                        (ok == kResultOk).then(|| {
                            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
                            let wide: Vec<u16> = name[..end].iter().map(|&c| c as u16).collect();
                            String::from_utf16_lossy(&wide)
                        })
                    })
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| format!("Program {}", i + 1))
            })
            .collect();
        Some((param, names))
    }

    /// Loads a preset file's settings. False when it is another plugin's.
    pub fn apply_preset(&mut self, preset: &Preset) -> bool {
        if !same_class(&preset.class_id, &self.descriptor.cid_hex) {
            return false;
        }
        let Some(ref comp) = self.component else {
            return false;
        };
        let stream = |bytes: &[u8]| ComWrapper::new(MemoryStream::new(bytes.to_vec()));
        let state = stream(&preset.component);
        let ok = unsafe {
            comp.setState(state.as_com_ref::<IBStream>().unwrap().as_ptr()) == kResultOk
        };
        if let Some(ref ctrl) = self.controller {
            unsafe {
                let state = stream(&preset.component);
                let _ = ctrl.setComponentState(state.as_com_ref::<IBStream>().unwrap().as_ptr());
                if let Some(bytes) = &preset.controller {
                    let own = stream(bytes);
                    let _ = ctrl.setState(own.as_com_ref::<IBStream>().unwrap().as_ptr());
                }
            }
        }
        ok
    }

    /// The editor window, to know which plugin a key press was meant for.
    pub fn editor_window(&self) -> Option<isize> {
        self.editor.as_ref().map(|ed| ed.window.hwnd as isize)
    }

    /// Current value (0..1) of a parameter as the plugin's window has it.
    pub fn param_value(&self, id: u32) -> Option<f32> {
        let ctrl = self.controller.as_ref()?;
        Some(unsafe { ctrl.getParamNormalized(id) } as f32)
    }

    /// Moves the control in the plugin's window (UI thread).
    pub fn show_param(&mut self, id: u32, value: f32) {
        if let Some(ref ctrl) = self.controller {
            let _ = unsafe { ctrl.setParamNormalized(id, value as f64) };
        }
    }

    /// Process a stereo f32 block in-place (`buf_l`, `buf_r`) with optional MIDI events.
    /// Automatically chunks if `frames > max_block_size` without allocating on the RT thread.
    pub fn process_stereo(
        &mut self,
        buf_l: &mut [f32],
        buf_r: &mut [f32],
        midi_events: &[(u32, MidiEvent)],
        bpm: f64,
        sample_pos: i64,
        ppq: Option<f64>,
    ) {
        let total_frames = buf_l.len().min(buf_r.len());
        if total_frames == 0 || self.out_channels == 0 || !self.active {
            return;
        }
        let Some(ref processor) = self.processor else {
            return;
        };

        let mut offset = 0usize;
        let mut first_chunk = true;
        while offset < total_frames {
            let frames = (total_frames - offset).min(self.max_block_size);

            self.scratch_in_l[..frames].copy_from_slice(&buf_l[offset..offset + frames]);
            self.scratch_in_r[..frames].copy_from_slice(&buf_r[offset..offset + frames]);
            self.scratch_out_l[..frames].fill(0.0);
            self.scratch_out_r[..frames].fill(0.0);

            self.param_changes.clear();
            self.event_list.clear();

            if first_chunk {
                first_chunk = false;
                for (id, val) in self.automated.drain(..) {
                    self.param_changes.push_change(id, val);
                }
                while let Ok((id, val)) = self.param_rx.try_recv() {
                    self.param_changes.push_change(id, val);
                }
            }
            let last_chunk = offset + frames >= total_frames;
            {
                for &(ev_offset, ev) in midi_events {
                    let ev_offset = ev_offset as usize;
                    if ev_offset < offset || (!last_chunk && ev_offset >= offset + frames) {
                        continue;
                    }
                    let sample_offset = (ev_offset - offset).min(frames - 1) as i32;
                    match ev {
                        MidiEvent::NoteOn {
                            channel,
                            note,
                            velocity,
                        } => {
                            self.event_list.push(Event {
                                busIndex: 0,
                                sampleOffset: sample_offset,
                                ppqPosition: 0.0,
                                flags: EventFlags_::kIsLive as u16,
                                r#type: EventTypes_::kNoteOnEvent as u16,
                                __field0: Event__type0 {
                                    noteOn: NoteOnEvent {
                                        channel: channel as i16,
                                        pitch: note as i16,
                                        tuning: 0.0,
                                        velocity,
                                        length: 0,
                                        noteId: -1,
                                    },
                                },
                            });
                        }
                        MidiEvent::NoteOff {
                            channel,
                            note,
                            velocity,
                        } => {
                            self.event_list.push(Event {
                                busIndex: 0,
                                sampleOffset: sample_offset,
                                ppqPosition: 0.0,
                                flags: EventFlags_::kIsLive as u16,
                                r#type: EventTypes_::kNoteOffEvent as u16,
                                __field0: Event__type0 {
                                    noteOff: NoteOffEvent {
                                        channel: channel as i16,
                                        pitch: note as i16,
                                        velocity,
                                        noteId: -1,
                                        tuning: 0.0,
                                    },
                                },
                            });
                        }
                        MidiEvent::ControlChange { channel, cc, value } => {
                            if let Some(ref map) = self.midi_mapping {
                                let mut param_id: ParamID = 0;
                                unsafe {
                                    if map.getMidiControllerAssignment(
                                        0,
                                        channel as i16,
                                        cc as i16,
                                        &mut param_id,
                                    ) == kResultOk
                                    {
                                        self.param_changes.push_change(param_id, value as f64);
                                    }
                                }
                            }
                        }
                        MidiEvent::PitchBend { channel, value } => {
                            if let Some(ref map) = self.midi_mapping {
                                let mut param_id: ParamID = 0;
                                // VST3 kPitchBend = 129
                                unsafe {
                                    if map.getMidiControllerAssignment(
                                        0,
                                        channel as i16,
                                        129,
                                        &mut param_id,
                                    ) == kResultOk
                                    {
                                        self.param_changes.push_change(param_id, value as f64);
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let mut in_ptrs = [self.scratch_in_l.as_mut_ptr(), self.scratch_in_r.as_mut_ptr()];
            let mut out_ptrs = [
                self.scratch_out_l.as_mut_ptr(),
                self.scratch_out_r.as_mut_ptr(),
            ];

            let mut in_bus = AudioBusBuffers {
                numChannels: self.in_channels,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: in_ptrs.as_mut_ptr(),
                },
            };
            let mut out_bus = AudioBusBuffers {
                numChannels: self.out_channels,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: out_ptrs.as_mut_ptr(),
                },
            };

            let mut ctx: ProcessContext = unsafe { std::mem::zeroed() };
            ctx.state = (StatesAndFlags_::kTempoValid | StatesAndFlags_::kTimeSigValid) as u32;
            if !self.stopped {
                ctx.state |= StatesAndFlags_::kPlaying as u32;
            }
            ctx.sampleRate = self.sample_rate;
            ctx.projectTimeSamples = sample_pos + offset as i64;
            ctx.tempo = bpm;
            if let Some(ppq) = ppq {
                ctx.projectTimeMusic = ppq + offset as f64 * bpm / 60.0 / self.sample_rate;
                ctx.state |= StatesAndFlags_::kProjectTimeMusicValid as u32;
            }
            ctx.timeSigNumerator = 4;
            ctx.timeSigDenominator = 4;

            let mut data = ProcessData {
                processMode: ProcessModes_::kRealtime,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32,
                numSamples: frames as i32,
                numInputs: if self.in_channels > 0 { 1 } else { 0 },
                numOutputs: 1,
                inputs: if self.in_channels > 0 {
                    &mut in_bus
                } else {
                    std::ptr::null_mut()
                },
                outputs: &mut out_bus,
                inputParameterChanges: self
                    .param_changes
                    .as_com_ref::<IParameterChanges>()
                    .unwrap()
                    .as_ptr(),
                outputParameterChanges: std::ptr::null_mut(),
                inputEvents: self
                    .event_list
                    .as_com_ref::<IEventList>()
                    .unwrap()
                    .as_ptr(),
                outputEvents: std::ptr::null_mut(),
                processContext: &mut ctx,
            };

            unsafe {
                let _ = processor.process(&mut data);
            }

            if self.out_channels == 1 {
                buf_l[offset..offset + frames].copy_from_slice(&self.scratch_out_l[..frames]);
                buf_r[offset..offset + frames].copy_from_slice(&self.scratch_out_l[..frames]);
            } else {
                buf_l[offset..offset + frames].copy_from_slice(&self.scratch_out_l[..frames]);
                buf_r[offset..offset + frames].copy_from_slice(&self.scratch_out_r[..frames]);
            }

            offset += frames;
        }
    }

    /// Open native Win32 editor window for this VST3 plugin (or bring to front if already open).
    /// Returns the window's `closed_flag` Arc so the UI thread can poll close state lock-free.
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
        let Some(ref ctrl) = self.controller else {
            return Err((format!("{} has no IEditController UI", self.descriptor.name), reuse));
        };

        unsafe {
            let raw_view = ctrl.createView(c"editor".as_ptr());
            let Some(view) = ComPtr::<IPlugView>::from_raw(raw_view) else {
                return Err((format!("{} returned null editor view", self.descriptor.name), reuse));
            };

            if view.isPlatformTypeSupported(kPlatformTypeHWND) != kResultOk {
                return Err((
                    format!("{} does not support Win32 HWND UI", self.descriptor.name),
                    reuse,
                ));
            }

            let mut rect = ViewRect {
                left: 0,
                top: 0,
                right: 800,
                bottom: 500,
            };
            let _ = view.getSize(&mut rect);
            let w = (rect.right - rect.left).max(240);
            let h = (rect.bottom - rect.top).max(160);

            let window = match reuse {
                Some(window) => {
                    window.show_as(spec.title, w, h);
                    window
                }
                None => EditorWindow::create(spec, w, h).map_err(|e| (e, None))?,
            };
            let closed_flag = Arc::clone(&window.closed_flag);
            let frame = ComWrapper::new(PlugFrame::new(window.hwnd));
            let _ = view.setFrame(frame.as_com_ref::<IPlugFrame>().unwrap().as_ptr());

            let attach_res = view.attached(window.view as *mut c_void, kPlatformTypeHWND);
            if attach_res != kResultOk {
                let _ = view.setFrame(std::ptr::null_mut());
                return Err((format!("IPlugView::attached failed: {}", attach_res), Some(window)));
            }

            window.bring_to_front();
            self.editor = Some(OpenEditor {
                view,
                _frame: frame,
                window,
            });
            Ok(closed_flag)
        }
    }

    pub fn poll_editor_closed(&mut self) {
        let should_cleanup = self
            .editor
            .as_ref()
            .map(|ed| ed.window.is_closed())
            .unwrap_or(false);
        if should_cleanup {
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
        let OpenEditor {
            view,
            _frame,
            window,
        } = self.editor.take()?;
        // Strict VST3 teardown order: setFrame(null) -> removed() -> drop(view/frame) -> DestroyWindow
        unsafe {
            let _ = view.setFrame(std::ptr::null_mut());
            let _ = view.removed();
        }
        drop(view);
        drop(_frame);
        Some(window)
    }

    /// The plugin's settings: its component state, and the controller's own
    /// state when it keeps one (see `pack_state`).
    pub fn save_state_hex(&self) -> Option<String> {
        let comp = self.component.as_ref()?;
        let stream = ComWrapper::new(MemoryStream::new(Vec::new()));
        let stream_ptr = stream.as_com_ref::<IBStream>().unwrap().as_ptr();
        if unsafe { comp.getState(stream_ptr) } != kResultOk {
            return None;
        }
        let component = stream.to_bytes();
        let controller = self.controller.as_ref().and_then(|ctrl| {
            let stream = ComWrapper::new(MemoryStream::new(Vec::new()));
            let ok = unsafe {
                ctrl.getState(stream.as_com_ref::<IBStream>().unwrap().as_ptr()) == kResultOk
            };
            Some(stream.to_bytes()).filter(|b| ok && !b.is_empty())
        });
        Some(to_hex(&pack_state(&component, controller.as_deref())))
    }

    pub fn load_state_hex(&mut self, hex: &str) {
        let Some(bytes) = from_hex(hex) else {
            return;
        };
        let (component, controller) = unpack_state(&bytes);
        let Some(ref comp) = self.component else {
            return;
        };
        let stream = |bytes: &[u8]| ComWrapper::new(MemoryStream::new(bytes.to_vec()));
        unsafe {
            let state = stream(component);
            let _ = comp.setState(state.as_com_ref::<IBStream>().unwrap().as_ptr());
            if let Some(ref ctrl) = self.controller {
                let state = stream(component);
                let _ = ctrl.setComponentState(state.as_com_ref::<IBStream>().unwrap().as_ptr());
                if let Some(own) = controller {
                    let own = stream(own);
                    let _ = ctrl.setState(own.as_com_ref::<IBStream>().unwrap().as_ptr());
                }
            }
        }
    }
}

/// Marks a saved state that carries the controller's state too.
const STATE_WITH_CONTROLLER: &[u8] = b"LDV3";

/// The component state alone, or, when the controller keeps its own state (the
/// editor's view and such), both: the marker, the component's length, the
/// component, the controller.
pub fn pack_state(component: &[u8], controller: Option<&[u8]>) -> Vec<u8> {
    let Some(controller) = controller.filter(|c| !c.is_empty()) else {
        return component.to_vec();
    };
    let mut out = STATE_WITH_CONTROLLER.to_vec();
    out.extend((component.len() as u32).to_le_bytes());
    out.extend_from_slice(component);
    out.extend_from_slice(controller);
    out
}

/// Inverse of `pack_state`; states saved before it are the component's alone.
pub fn unpack_state(bytes: &[u8]) -> (&[u8], Option<&[u8]>) {
    let split = bytes.strip_prefix(STATE_WITH_CONTROLLER).and_then(|rest| {
        let (len, rest) = rest.split_first_chunk::<4>()?;
        let len = u32::from_le_bytes(*len) as usize;
        (len <= rest.len()).then(|| rest.split_at(len))
    });
    match split {
        Some((component, controller)) => (component, Some(controller).filter(|c| !c.is_empty())),
        None => (bytes, None),
    }
}

impl Drop for Vst3Instance {
    fn drop(&mut self) {
        self.close_editor();
        self.deactivate();
        unsafe {
            if self.connected_points {
                if let (Some(ref comp), Some(ref ctrl)) = (&self.component, &self.controller) {
                    if let (Some(cp_comp), Some(cp_ctrl)) = (
                        comp.cast::<IConnectionPoint>(),
                        ctrl.cast::<IConnectionPoint>(),
                    ) {
                        let _ = cp_comp.disconnect(cp_ctrl.as_ptr());
                        let _ = cp_ctrl.disconnect(cp_comp.as_ptr());
                    }
                }
            }
            if let Some(ref ctrl) = self.controller {
                let _ = ctrl.setComponentHandler(std::ptr::null_mut());
                if self.separate_controller {
                    let _ = ctrl.terminate();
                }
            }
            if let Some(ref comp) = self.component {
                let _ = comp.terminate();
            }
        }
        // Release ALL COM pointers explicitly BEFORE `_module` drops (which calls ExitDll + FreeLibrary)
        self.midi_mapping = None;
        self.controller = None;
        self.processor = None;
        self.component = None;
    }
}
