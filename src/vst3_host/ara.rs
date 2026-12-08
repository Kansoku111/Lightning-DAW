//! ARA 2 host: the document Melodyne works on. It holds the song's tempo, the
//! audio Melodyne was given and the events that play it; a plugin instance is
//! bound to it to render one of those events and to show the editor.
//!
//! Everything here is called from the UI thread. The plugin calls back from any
//! thread for samples.

use crate::audio::media::AudioData;
use crate::model::plugin::PluginDescriptor;
use crate::vst3_host::ara_api::*;
use crate::vst3_host::instance::Vst3Module;
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::collections::HashMap;
use std::ffi::{c_void, CStr, CString};
use std::mem::size_of;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use vst3::Steinberg::{kResultOk, IPluginFactoryTrait, PClassInfo};

/// Something the plugin asks of the transport. Times are in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AraRequest {
    Start,
    Stop,
    Locate(f64),
    Cycle(f64, f64),
    CycleOn(bool),
}

/// What an event looks like to the plugin. Times are in seconds.
#[derive(Debug, Clone, PartialEq)]
pub struct RegionSpec {
    pub source: u32,
    pub track: u64,
    /// Where the event starts in its audio
    pub offset: f64,
    pub duration: f64,
    /// Where it starts in the song
    pub start: f64,
    pub name: String,
}

/// What the plugin's callbacks reach.
struct Host {
    beat_seconds: AtomicU64,
    archive_id: Text,
    requests: Sender<AraRequest>,
}

struct SourceData {
    audio: Mutex<Arc<AudioData>>,
}

struct Reader {
    audio: Arc<AudioData>,
    channels: usize,
    /// 64-bit samples were asked for
    wide: bool,
}

enum Content {
    Tempo([TempoEntry; 2]),
    Bars([BarSignature; 1]),
}

/// A mono file is given to the plugin as one channel.
fn channel_count(audio: &AudioData) -> usize {
    if audio.left == audio.right {
        1
    } else {
        2
    }
}

unsafe extern "C" fn create_reader(_host: Ref, source: Ref, wide: Bool) -> Ref {
    let source = &*(source as *const SourceData);
    let audio = source.audio.lock().clone();
    let channels = channel_count(&audio);
    Box::into_raw(Box::new(Reader {
        audio,
        channels,
        wide: wide != 0,
    })) as Ref
}

unsafe extern "C" fn read_samples(
    _host: Ref,
    reader: Ref,
    position: i64,
    count: i64,
    buffers: *const *mut c_void,
) -> Bool {
    let reader = &*(reader as *const Reader);
    for channel in 0..reader.channels {
        let from = if channel == 0 {
            &reader.audio.left
        } else {
            &reader.audio.right
        };
        let buffer = *buffers.add(channel);
        for i in 0..count.max(0) {
            let value = usize::try_from(position + i)
                .ok()
                .and_then(|at| from.get(at))
                .copied()
                .unwrap_or(0.0);
            if reader.wide {
                *(buffer as *mut f64).add(i as usize) = value as f64;
            } else {
                *(buffer as *mut f32).add(i as usize) = value;
            }
        }
    }
    1
}

unsafe extern "C" fn destroy_reader(_host: Ref, reader: Ref) {
    drop(Box::from_raw(reader as *mut Reader));
}

unsafe extern "C" fn archive_size(_host: Ref, reader: Ref) -> usize {
    (*(reader as *const Vec<u8>)).len()
}

unsafe extern "C" fn read_archive(
    _host: Ref,
    reader: Ref,
    position: usize,
    length: usize,
    buffer: *mut u8,
) -> Bool {
    let bytes = &*(reader as *const Vec<u8>);
    let end = position.checked_add(length);
    let Some(part) = end.and_then(|end| bytes.get(position..end)) else {
        return 0;
    };
    std::ptr::copy_nonoverlapping(part.as_ptr(), buffer, length);
    1
}

unsafe extern "C" fn write_archive(
    _host: Ref,
    writer: Ref,
    position: usize,
    length: usize,
    data: *const u8,
) -> Bool {
    let bytes = &mut *(writer as *mut Vec<u8>);
    let Some(end) = position.checked_add(length) else {
        return 0;
    };
    if bytes.len() < end {
        bytes.resize(end, 0);
    }
    std::ptr::copy_nonoverlapping(data, bytes[position..end].as_mut_ptr(), length);
    1
}

unsafe extern "C" fn progress(_host: Ref, _value: f32) {}

unsafe extern "C" fn archive_id(host: Ref, _reader: Ref) -> Text {
    (*(host as *const Host)).archive_id
}

unsafe extern "C" fn context_available(_host: Ref, _context: Ref, kind: i32) -> Bool {
    (kind == CONTENT_TEMPO || kind == CONTENT_BAR_SIGNATURES) as Bool
}

unsafe extern "C" fn context_grade(_host: Ref, _context: Ref, _kind: i32) -> i32 {
    GRADE_ADJUSTED
}

/// The song has one tempo and 4/4 throughout.
unsafe extern "C" fn create_context_reader(
    host: Ref,
    _context: Ref,
    kind: i32,
    _range: *const ContentTimeRange,
) -> Ref {
    let host = &*(host as *const Host);
    let beat = f64::from_bits(host.beat_seconds.load(Ordering::Acquire));
    let content = match kind {
        CONTENT_TEMPO => Content::Tempo([
            TempoEntry {
                time: 0.0,
                quarter: 0.0,
            },
            TempoEntry {
                time: beat,
                quarter: 1.0,
            },
        ]),
        CONTENT_BAR_SIGNATURES => Content::Bars([BarSignature {
            numerator: 4,
            denominator: 4,
            position: 0.0,
        }]),
        _ => return std::ptr::null_mut(),
    };
    Box::into_raw(Box::new(content)) as Ref
}

unsafe extern "C" fn source_available(_host: Ref, _source: Ref, _kind: i32) -> Bool {
    0
}

unsafe extern "C" fn source_grade(_host: Ref, _source: Ref, _kind: i32) -> i32 {
    GRADE_INITIAL
}

unsafe extern "C" fn create_source_reader(
    _host: Ref,
    _source: Ref,
    _kind: i32,
    _range: *const ContentTimeRange,
) -> Ref {
    std::ptr::null_mut()
}

unsafe extern "C" fn event_count(_host: Ref, reader: Ref) -> i32 {
    match &*(reader as *const Content) {
        Content::Tempo(entries) => entries.len() as i32,
        Content::Bars(entries) => entries.len() as i32,
    }
}

unsafe extern "C" fn event_data(_host: Ref, reader: Ref, index: i32) -> *const c_void {
    let index = index.max(0) as usize;
    match &*(reader as *const Content) {
        Content::Tempo(e) => e.get(index).map_or(std::ptr::null(), |e| e as *const _ as _),
        Content::Bars(e) => e.get(index).map_or(std::ptr::null(), |e| e as *const _ as _),
    }
}

unsafe extern "C" fn destroy_content_reader(_host: Ref, reader: Ref) {
    drop(Box::from_raw(reader as *mut Content));
}

// The data is read back whole when the song is saved, so reports of what
// changed need no action

unsafe extern "C" fn analysis_progress(_host: Ref, _source: Ref, _state: i32, _value: f32) {}

unsafe extern "C" fn content_changed(
    _host: Ref,
    _object: Ref,
    _range: *const ContentTimeRange,
    _flags: i32,
) {
}

unsafe fn ask(host: Ref, request: AraRequest) {
    let _ = (*(host as *const Host)).requests.try_send(request);
}

unsafe extern "C" fn request_start(host: Ref) {
    ask(host, AraRequest::Start);
}

unsafe extern "C" fn request_stop(host: Ref) {
    ask(host, AraRequest::Stop);
}

unsafe extern "C" fn request_position(host: Ref, time: f64) {
    ask(host, AraRequest::Locate(time));
}

unsafe extern "C" fn request_cycle_range(host: Ref, start: f64, duration: f64) {
    ask(host, AraRequest::Cycle(start, duration));
}

unsafe extern "C" fn request_cycle(host: Ref, enable: Bool) {
    ask(host, AraRequest::CycleOn(enable != 0));
}

static AUDIO_ACCESS: AudioAccessInterface = AudioAccessInterface {
    struct_size: size_of::<AudioAccessInterface>(),
    create_reader,
    read_samples,
    destroy_reader,
};

static ARCHIVING: ArchivingInterface = ArchivingInterface {
    struct_size: size_of::<ArchivingInterface>(),
    get_size: archive_size,
    read: read_archive,
    write: write_archive,
    archiving_progress: progress,
    unarchiving_progress: progress,
    document_archive_id: archive_id,
};

static CONTENT_ACCESS: ContentAccessInterface = ContentAccessInterface {
    struct_size: size_of::<ContentAccessInterface>(),
    context_available,
    context_grade,
    create_context_reader,
    source_available,
    source_grade,
    create_source_reader,
    event_count,
    event_data,
    destroy_reader: destroy_content_reader,
};

static MODEL_UPDATE: ModelUpdateInterface = ModelUpdateInterface {
    struct_size: size_of::<ModelUpdateInterface>(),
    analysis_progress,
    source_changed: content_changed,
    modification_changed: content_changed,
    region_changed: content_changed,
};

static PLAYBACK_CONTROL: PlaybackControlInterface = PlaybackControlInterface {
    struct_size: size_of::<PlaybackControlInterface>(),
    start: request_start,
    stop: request_stop,
    set_position: request_position,
    set_cycle_range: request_cycle_range,
    enable_cycle: request_cycle,
};

/// The assert function pointer the plugin gets the address of: none.
static ASSERT_FUNCTION: AtomicUsize = AtomicUsize::new(0);

/// ARA is set up once per plugin and its library then stays loaded.
fn initialize(factory: *const Factory, module: &Arc<Vst3Module>) -> Result<(), String> {
    static DONE: Mutex<Vec<(usize, Arc<Vst3Module>)>> = Mutex::new(Vec::new());
    let mut done = DONE.lock();
    if done.iter().any(|(f, _)| *f == factory as usize) {
        return Ok(());
    }
    unsafe {
        let (lowest, highest) = (
            (*factory).lowest_api_generation,
            (*factory).highest_api_generation,
        );
        if highest < API_2_0_FINAL || lowest > API_2_0_FINAL {
            return Err("対応していないバージョンの ARA です".to_string());
        }
        let config = InterfaceConfiguration {
            struct_size: size_of::<InterfaceConfiguration>(),
            desired_api_generation: API_2_0_FINAL,
            assert_function_address: &ASSERT_FUNCTION as *const _ as *const c_void,
        };
        ((*factory).initialize)(&config);
    }
    done.push((factory as usize, Arc::clone(module)));
    Ok(())
}

/// The object of the plugin's library that hands out its ARA factory.
struct MainFactory(*mut c_void);

impl MainFactory {
    fn find(module: &Vst3Module) -> Result<Self, String> {
        unsafe {
            let factory = module.get_factory()?;
            for index in 0..factory.countClasses() {
                let mut info: PClassInfo = std::mem::zeroed();
                if factory.getClassInfo(index, &mut info) != kResultOk {
                    continue;
                }
                let category = CStr::from_ptr(info.category.as_ptr());
                if category.to_bytes() != MAIN_FACTORY_CATEGORY.as_bytes() {
                    continue;
                }
                let mut object: *mut c_void = std::ptr::null_mut();
                let made = factory.createInstance(
                    info.cid.as_ptr(),
                    IID_MAIN_FACTORY.as_ptr(),
                    &mut object,
                );
                if made == kResultOk && !object.is_null() {
                    return Ok(Self(object));
                }
            }
        }
        Err("ARA に対応していないプラグインです".to_string())
    }

    fn factory(&self) -> *const Factory {
        unsafe {
            let vtbl = *(self.0 as *const *const MainFactoryVtbl);
            ((*vtbl).get_factory)(self.0)
        }
    }
}

impl Drop for MainFactory {
    fn drop(&mut self) {
        unsafe {
            let vtbl = *(self.0 as *const *const MainFactoryVtbl);
            ((*vtbl).base.release)(self.0);
        }
    }
}

/// The ARA side of one bound plugin instance.
#[derive(Clone, Copy)]
pub struct AraExtension {
    renderer: Ref,
    renderer_api: *const PlaybackRendererInterface,
    editor: Ref,
    editor_api: *const EditorRendererInterface,
    view: Ref,
    view_api: *const EditorViewInterface,
}

impl AraExtension {
    /// Gives the instance an event to play. It must not be active.
    pub fn add_region(&self, region: AraRegion) {
        unsafe {
            if !self.renderer_api.is_null() {
                ((*self.renderer_api).add_region)(self.renderer, region.0);
            }
            if !self.editor_api.is_null() {
                ((*self.editor_api).add_region)(self.editor, region.0);
            }
        }
    }

    /// Takes the event away again. The instance must not be active.
    pub fn remove_region(&self, region: AraRegion) {
        unsafe {
            if !self.renderer_api.is_null() {
                ((*self.renderer_api).remove_region)(self.renderer, region.0);
            }
            if !self.editor_api.is_null() {
                ((*self.editor_api).remove_region)(self.editor, region.0);
            }
        }
    }

    /// Shows this event in the instance's editor.
    pub fn select(&self, region: AraRegion) {
        if self.view_api.is_null() {
            return;
        }
        let regions = [region.0];
        let selection = ViewSelection {
            struct_size: size_of::<ViewSelection>(),
            regions_count: 1,
            regions: regions.as_ptr(),
            sequences_count: 0,
            sequences: std::ptr::null(),
            time_range: std::ptr::null(),
        };
        unsafe { ((*self.view_api).notify_selection)(self.view, &selection) };
    }
}

/// A playback region of the document.
#[derive(Clone, Copy, PartialEq)]
pub struct AraRegion(Ref);

struct Source {
    source: Ref,
    modification: Ref,
    data: Box<SourceData>,
}

pub struct AraDocument {
    api: *const ControllerInterface,
    controller: Ref,
    factory: *const Factory,
    host: Box<Host>,
    _host_instance: Box<HostInstance>,
    context: Ref,
    /// By track id: (sequence, name, place in the song)
    sequences: HashMap<u64, (Ref, String, i32)>,
    sources: HashMap<u32, Source>,
    /// By event id
    regions: HashMap<u64, (Ref, RegionSpec)>,
    /// Sources made in the running edit; their samples open when it ends
    fresh_sources: Vec<u32>,
    _main_factory: MainFactory,
    _module: Arc<Vst3Module>,
}

fn text(s: &str) -> CString {
    CString::new(s.replace('\0', " ")).unwrap_or_default()
}

impl AraDocument {
    pub fn open(
        plugin: &PluginDescriptor,
        name: &str,
        beat_seconds: f64,
        requests: Sender<AraRequest>,
    ) -> Result<Self, String> {
        let module = Vst3Module::load_shared(&plugin.binary_path)?;
        let main_factory = MainFactory::find(&module)?;
        let factory = main_factory.factory();
        if factory.is_null() {
            return Err("ARA のファクトリがありません".to_string());
        }
        initialize(factory, &module)?;
        let host = Box::new(Host {
            beat_seconds: AtomicU64::new(beat_seconds.to_bits()),
            archive_id: unsafe { (*factory).document_archive_id },
            requests,
        });
        let host_ref = &*host as *const Host as Ref;
        let host_instance = Box::new(HostInstance {
            struct_size: size_of::<HostInstance>(),
            audio_access_ref: host_ref,
            audio_access: &AUDIO_ACCESS,
            archiving_ref: host_ref,
            archiving: &ARCHIVING,
            content_access_ref: host_ref,
            content_access: &CONTENT_ACCESS,
            model_update_ref: host_ref,
            model_update: &MODEL_UPDATE,
            playback_control_ref: host_ref,
            playback_control: &PLAYBACK_CONTROL,
        });
        let name = text(name);
        let properties = DocumentProperties {
            struct_size: size_of::<DocumentProperties>(),
            name: name.as_ptr(),
        };
        let (controller, api) = unsafe {
            let made = ((*factory).create_document_controller)(&*host_instance, &properties);
            if made.is_null() {
                return Err("ARA の文書を作れませんでした".to_string());
            }
            ((*made).controller, (*made).interface)
        };
        let size = unsafe { (*api).struct_size };
        if size < size_of::<ControllerInterface>() {
            return Err("対応していないバージョンの ARA です".to_string());
        }
        let mut document = Self {
            api,
            controller,
            factory,
            host,
            _host_instance: host_instance,
            context: std::ptr::null_mut(),
            sequences: HashMap::new(),
            sources: HashMap::new(),
            regions: HashMap::new(),
            fresh_sources: Vec::new(),
            _main_factory: main_factory,
            _module: module,
        };
        document.edit(|d| {
            let properties = MusicalContextProperties {
                struct_size: size_of::<MusicalContextProperties>(),
                name: std::ptr::null(),
                order_index: 0,
                color: std::ptr::null(),
            };
            d.context = unsafe {
                // Any value but null names the one musical context
                let host_ref = std::ptr::dangling_mut::<c_void>();
                ((*d.api).create_musical_context)(d.controller, host_ref, &properties)
            };
        });
        Ok(document)
    }

    /// Runs `change`, which is one change of the document.
    pub fn edit<R>(&mut self, change: impl FnOnce(&mut Self) -> R) -> R {
        unsafe { ((*self.api).begin_editing)(self.controller) };
        let result = change(self);
        unsafe { ((*self.api).end_editing)(self.controller) };
        for id in std::mem::take(&mut self.fresh_sources) {
            self.open_samples(id);
        }
        result
    }

    /// Lets the plugin read the audio and analyse it.
    fn open_samples(&self, id: u32) {
        let Some(source) = self.sources.get(&id) else {
            return;
        };
        unsafe {
            ((*self.api).enable_samples_access)(self.controller, source.source, 1);
            let count = (*self.factory).analyzeable_types_count;
            if count > 0 {
                let kinds = (*self.factory).analyzeable_types;
                ((*self.api).request_analysis)(self.controller, source.source, count, kinds);
            }
        }
    }

    pub fn set_tempo(&mut self, beat_seconds: f64) {
        let bits = beat_seconds.to_bits();
        if self.host.beat_seconds.swap(bits, Ordering::AcqRel) == bits {
            return;
        }
        self.edit(|d| unsafe {
            // 0: everything changed
            ((*d.api).update_musical_context_content)(d.controller, d.context, std::ptr::null(), 0);
        });
    }

    fn source_properties(audio: &AudioData, name: &CStr, id: &CStr) -> AudioSourceProperties {
        AudioSourceProperties {
            struct_size: size_of::<AudioSourceProperties>(),
            name: name.as_ptr(),
            persistent_id: id.as_ptr(),
            sample_count: audio.frames() as i64,
            sample_rate: audio.sample_rate as f64,
            channel_count: channel_count(audio) as i32,
            merits_64_bit_samples: 0,
            channel_arrangement_type: 0,
            channel_arrangement: std::ptr::null(),
        }
    }

    /// True while the track is known to the plugin as it is.
    pub fn has_sequence(&self, track: u64, name: &str, order: i32) -> bool {
        let current = self.sequences.get(&track);
        current.is_some_and(|(_, n, o)| n == name && *o == order)
    }

    /// The events that have a region.
    pub fn region_events(&self) -> impl Iterator<Item = u64> + '_ {
        self.regions.keys().copied()
    }

    /// The audio the plugin has for source `id`.
    pub fn source_audio(&self, id: u32) -> Option<Arc<AudioData>> {
        self.sources.get(&id).map(|s| s.data.audio.lock().clone())
    }

    /// Audio the plugin is to work on. Call inside `edit`.
    pub fn add_source(&mut self, id: u32, name: &str, audio: Arc<AudioData>) {
        if self.sources.contains_key(&id) {
            return;
        }
        let name = text(name);
        let source_id = text(&format!("lightning-source-{id}"));
        let modification_id = text(&format!("lightning-modification-{id}"));
        let properties = Self::source_properties(&audio, &name, &source_id);
        let data = Box::new(SourceData {
            audio: Mutex::new(audio),
        });
        let modification_properties = AudioModificationProperties {
            struct_size: size_of::<AudioModificationProperties>(),
            name: name.as_ptr(),
            persistent_id: modification_id.as_ptr(),
        };
        let (source, modification) = unsafe {
            let host_ref = &*data as *const SourceData as Ref;
            let source =
                ((*self.api).create_audio_source)(self.controller, host_ref, &properties);
            let modification = ((*self.api).create_modification)(
                self.controller,
                source,
                host_ref,
                &modification_properties,
            );
            (source, modification)
        };
        self.sources.insert(
            id,
            Source {
                source,
                modification,
                data,
            },
        );
        self.fresh_sources.push(id);
    }

    /// The audio of a source changed (its bend markers moved).
    pub fn replace_audio(&mut self, id: u32, name: &str, audio: Arc<AudioData>) {
        let Some(source) = self.sources.get(&id) else {
            return;
        };
        let reference = source.source;
        unsafe { ((*self.api).enable_samples_access)(self.controller, reference, 0) };
        *source.data.audio.lock() = Arc::clone(&audio);
        let name = text(name);
        let source_id = text(&format!("lightning-source-{id}"));
        let properties = Self::source_properties(&audio, &name, &source_id);
        self.edit(|d| unsafe {
            ((*d.api).update_audio_source_properties)(d.controller, reference, &properties);
            ((*d.api).update_audio_source_content)(d.controller, reference, std::ptr::null(), 0);
        });
        self.open_samples(id);
    }

    /// The track an event sits on. Call inside `edit`.
    pub fn set_sequence(&mut self, track: u64, name: &str, order: i32) {
        if self.has_sequence(track, name, order) {
            return;
        }
        let current = self.sequences.get(&track);
        let c_name = text(name);
        let properties = RegionSequenceProperties {
            struct_size: size_of::<RegionSequenceProperties>(),
            name: c_name.as_ptr(),
            order_index: order,
            musical_context: self.context,
            color: std::ptr::null(),
        };
        let reference = match current {
            Some((reference, ..)) => {
                unsafe {
                    ((*self.api).update_region_sequence)(self.controller, *reference, &properties)
                };
                *reference
            }
            None => unsafe {
                let host_ref = std::ptr::without_provenance_mut(track as usize + 1);
                ((*self.api).create_region_sequence)(self.controller, host_ref, &properties)
            },
        };
        self.sequences
            .insert(track, (reference, name.to_string(), order));
    }

    pub fn region(&self, event: u64) -> Option<(AraRegion, &RegionSpec)> {
        self.regions.get(&event).map(|(r, s)| (AraRegion(*r), s))
    }

    /// Creates or moves the playback region of an event. Call inside `edit`.
    pub fn set_region(&mut self, event: u64, spec: RegionSpec) -> Option<AraRegion> {
        let modification = self.sources.get(&spec.source)?.modification;
        let sequence = self.sequences.get(&spec.track)?.0;
        // A region cannot change what it plays: make another
        let current = self.regions.get(&event).map(|(r, s)| (*r, s.source));
        if current.is_some_and(|(_, source)| source != spec.source) {
            return None;
        }
        let name = text(&spec.name);
        let properties = PlaybackRegionProperties {
            struct_size: size_of::<PlaybackRegionProperties>(),
            transformation_flags: 0,
            start_in_modification: spec.offset,
            duration_in_modification: spec.duration,
            start_in_playback: spec.start,
            duration_in_playback: spec.duration,
            musical_context: self.context,
            region_sequence: sequence,
            name: name.as_ptr(),
            color: std::ptr::null(),
        };
        let reference = match current {
            Some((reference, _)) => {
                unsafe {
                    ((*self.api).update_region_properties)(self.controller, reference, &properties)
                };
                reference
            }
            None => unsafe {
                let host_ref = std::ptr::without_provenance_mut(event as usize + 1);
                ((*self.api).create_region)(self.controller, modification, host_ref, &properties)
            },
        };
        self.regions.insert(event, (reference, spec));
        Some(AraRegion(reference))
    }

    /// Call inside `edit`, after every instance has let the region go.
    pub fn remove_region(&mut self, event: u64) {
        if let Some((reference, _)) = self.regions.remove(&event) {
            unsafe { ((*self.api).destroy_region)(self.controller, reference) };
        }
    }

    /// Takes back the plugin's data for the sources that exist. Call inside `edit`.
    pub fn restore(&mut self, bytes: &[u8]) -> bool {
        let bytes = bytes.to_vec();
        unsafe {
            let reader = &bytes as *const Vec<u8> as Ref;
            ((*self.api).restore_objects)(self.controller, reader, std::ptr::null()) != 0
        }
    }

    /// The plugin's data: its analysis and every edit.
    pub fn store(&mut self) -> Option<Vec<u8>> {
        self.notify();
        let mut bytes: Vec<u8> = Vec::new();
        let ok = unsafe {
            let writer = &mut bytes as *mut Vec<u8> as Ref;
            ((*self.api).store_objects)(self.controller, writer, std::ptr::null()) != 0
        };
        ok.then_some(bytes)
    }

    /// Lets the plugin report what changed; to be called regularly.
    pub fn notify(&mut self) {
        unsafe { ((*self.api).notify_model_updates)(self.controller) };
    }

    /// Number of notes the analysis of a source found, once it is done.
    #[cfg(test)]
    pub fn analysed_notes(&mut self, id: u32) -> Option<i32> {
        self.notify();
        let source = self.sources.get(&id)?.source;
        unsafe {
            let api = self.api;
            if ((*api).source_analysis_incomplete)(self.controller, source, CONTENT_NOTES) != 0
                || ((*api).source_content_available)(self.controller, source, CONTENT_NOTES) == 0
            {
                return None;
            }
            let reader = ((*api).create_source_content_reader)(
                self.controller,
                source,
                CONTENT_NOTES,
                std::ptr::null(),
            );
            let count = ((*api).reader_event_count)(self.controller, reader);
            ((*api).destroy_content_reader)(self.controller, reader);
            Some(count)
        }
    }

    /// Turns a new, not yet active plugin instance into one of this document.
    pub fn bind(&self, component: *mut c_void) -> Result<AraExtension, String> {
        let roles = ROLE_PLAYBACK_RENDERER | ROLE_EDITOR_RENDERER | ROLE_EDITOR_VIEW;
        unsafe {
            let vtbl = *(component as *const *const UnknownVtbl);
            let mut entry: *mut c_void = std::ptr::null_mut();
            let found = ((*vtbl).query_interface)(component, &IID_PLUG_IN_ENTRY_POINT_2, &mut entry);
            if found != kResultOk || entry.is_null() {
                return Err("ARA に対応していないプラグインです".to_string());
            }
            let entry_vtbl = *(entry as *const *const EntryPoint2Vtbl);
            let bound = ((*entry_vtbl).bind_with_roles)(entry, self.controller, roles, roles);
            ((*entry_vtbl).base.release)(entry);
            if bound.is_null() {
                return Err("ARA に接続できませんでした".to_string());
            }
            Ok(AraExtension {
                renderer: (*bound).playback_renderer,
                renderer_api: (*bound).playback_renderer_interface,
                editor: (*bound).editor_renderer,
                editor_api: (*bound).editor_renderer_interface,
                view: (*bound).editor_view,
                view_api: (*bound).editor_view_interface,
            })
        }
    }
}

impl Drop for AraDocument {
    fn drop(&mut self) {
        // The owner has taken the regions out of the instances
        self.edit(|d| unsafe {
            let (api, controller) = (d.api, d.controller);
            for (region, _) in d.regions.values() {
                ((*api).destroy_region)(controller, *region);
            }
            for source in d.sources.values() {
                ((*api).destroy_modification)(controller, source.modification);
                ((*api).destroy_audio_source)(controller, source.source);
            }
            for (sequence, ..) in d.sequences.values() {
                ((*api).destroy_region_sequence)(controller, *sequence);
            }
            ((*api).destroy_musical_context)(controller, d.context);
        });
        unsafe { ((*self.api).destroy)(self.controller) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vst3_host::{scan_vst3_paths, Vst3Instance};
    use crossbeam_channel::bounded;
    use std::time::{Duration, Instant};
    use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE,
    };

    const RATE: u32 = 48000;
    const BLOCK: usize = 512;

    fn pump() {
        unsafe {
            let mut message: MSG = std::mem::zeroed();
            while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }

    /// Two sung-like notes of a second each, A3 and E4.
    fn melody() -> Arc<AudioData> {
        let note = |hz: f32| {
            (0..RATE).map(move |i| {
                let t = i as f32 / RATE as f32;
                let edge = (t / 0.02).min((0.9 - t) / 0.02).clamp(0.0, 1.0);
                let wave = |n: f32| (std::f32::consts::TAU * hz * n * t).sin() / n;
                edge * 0.3 * (wave(1.0) + wave(2.0) + wave(3.0))
            })
        };
        let mono: Vec<f32> = note(220.0).chain(note(329.63)).collect();
        Arc::new(AudioData::from_channels(RATE, mono.clone(), mono))
    }

    struct Bound {
        instance: Vst3Instance,
        extension: AraExtension,
        region: AraRegion,
    }

    fn bind(document: &AraDocument, plugin: &PluginDescriptor, event: u64) -> Bound {
        let region = document.region(event).unwrap().0;
        let mut extension = None;
        let instance = Vst3Instance::load_with(plugin.clone(), RATE, BLOCK, |component| {
            let bound = document.bind(component)?;
            bound.add_region(region);
            extension = Some(bound);
            Ok(())
        })
        .unwrap();
        Bound {
            instance,
            extension: extension.unwrap(),
            region,
        }
    }

    fn release(mut bound: Bound) {
        bound.instance.deactivate();
        bound.extension.remove_region(bound.region);
    }

    /// The song from 0 to `seconds`, as the instance plays it.
    fn play(bound: &mut Bound, seconds: f64) -> Vec<f32> {
        let total = (seconds * RATE as f64) as usize;
        let mut out = Vec::with_capacity(total);
        let mut at = 0;
        while at < total {
            let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
            let beat = at as f64 / RATE as f64 * 2.0;
            bound
                .instance
                .process_ara(&mut l, &mut r, 120.0, at as i64, beat, true);
            out.extend_from_slice(&l);
            at += BLOCK;
            pump();
        }
        out
    }

    fn rms(samples: &[f32], from: f64, to: f64) -> f32 {
        let part = &samples[(from * RATE as f64) as usize..(to * RATE as f64) as usize];
        (part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32).sqrt()
    }

    fn spec(source: u32) -> RegionSpec {
        RegionSpec {
            source,
            track: 1,
            offset: 0.0,
            duration: 2.0,
            start: 1.0,
            name: "event".into(),
        }
    }

    #[test]
    #[ignore = "needs Melodyne installed"]
    fn melodyne_analyses_plays_and_restores_an_event() {
        unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        let folder = std::path::PathBuf::from(r"C:\Program Files\Common Files\VST3\Celemony");
        let plugin = scan_vst3_paths(&[folder])
            .into_iter()
            .find(|p| p.name == "Melodyne")
            .expect("Melodyne");
        let (requests, _kept) = bounded(16);

        let mut document = AraDocument::open(&plugin, "test", 0.5, requests.clone()).unwrap();
        document.edit(|d| {
            d.add_source(1, "melody", melody());
            d.set_sequence(1, "Vocal", 0);
            d.set_region(10, spec(1)).unwrap();
        });
        let mut bound = bind(&document, &plugin, 10);
        println!("bound; waiting for the analysis");
        let started = Instant::now();
        let notes = loop {
            pump();
            if let Some(notes) = document.analysed_notes(1) {
                break notes;
            }
            assert!(started.elapsed() < Duration::from_secs(90), "no analysis");
            std::thread::sleep(Duration::from_millis(50));
        };
        println!("analysed {notes} notes in {:?}", started.elapsed());
        assert!(notes >= 2);

        // The event starts one second into the song
        let heard = play(&mut bound, 3.0);
        println!(
            "level before {} / first note {} / second {}",
            rms(&heard, 0.2, 0.9),
            rms(&heard, 1.2, 1.7),
            rms(&heard, 2.2, 2.7)
        );
        assert!(rms(&heard, 0.2, 0.9) < 1e-3);
        assert!(rms(&heard, 1.2, 1.7) > 0.05);

        // Moving the event moves what is heard
        document.edit(|d| {
            d.set_region(10, RegionSpec { start: 3.0, ..spec(1) }).unwrap();
        });
        document.notify();
        let moved = play(&mut bound, 5.0);
        println!("after moving: {} / {}", rms(&moved, 1.2, 1.7), rms(&moved, 3.2, 3.7));
        assert!(rms(&moved, 1.2, 1.7) < 1e-3);
        assert!(rms(&moved, 3.2, 3.7) > 0.05);

        document.set_tempo(0.6);
        let data = document.store().unwrap();
        println!("archive: {} bytes", data.len());
        assert!(!data.is_empty());
        // Unchanged data is written the same, so a song is not seen as changed
        play(&mut bound, 1.0);
        assert!(document.store().unwrap() == data);
        release(bound);
        document.edit(|d| d.remove_region(10));
        drop(document);

        // Opened again, the analysis comes back from the archive
        let mut again = AraDocument::open(&plugin, "test", 0.5, requests).unwrap();
        again.edit(|d| {
            d.add_source(1, "melody", melody());
            assert!(d.restore(&data));
            d.set_sequence(1, "Vocal", 0);
            d.set_region(10, spec(1)).unwrap();
        });
        let mut bound = bind(&again, &plugin, 10);
        let started = Instant::now();
        let restored = loop {
            pump();
            if let Some(notes) = again.analysed_notes(1) {
                break notes;
            }
            assert!(started.elapsed() < Duration::from_secs(90), "no data");
            std::thread::sleep(Duration::from_millis(50));
        };
        println!("restored {restored} notes after {:?}", started.elapsed());
        assert_eq!(restored, notes);
        let reopened = again.store().unwrap();
        let heard = play(&mut bound, 3.0);
        for _ in 0..100 {
            pump();
            again.notify();
            std::thread::sleep(Duration::from_millis(20));
        }
        // Read back, the data is written a little differently once and then stays,
        // which is why the app compares against what it wrote after opening
        println!("reopened {} bytes, original {} bytes", reopened.len(), data.len());
        assert!(again.store().unwrap() == reopened);
        // Standing still inside the event is silent
        let mut still = Vec::new();
        for _ in 0..40 {
            let (mut l, mut r) = (vec![0.0; BLOCK], vec![0.0; BLOCK]);
            bound
                .instance
                .process_ara(&mut l, &mut r, 120.0, (RATE * 3 / 2) as i64, 3.0, false);
            still.extend_from_slice(&l);
            pump();
        }
        assert!(rms(&still, 0.1, 0.4) < 1e-3);
        assert!(rms(&heard, 1.2, 1.7) > 0.05);
        release(bound);
    }
}
