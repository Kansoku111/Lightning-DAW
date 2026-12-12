//! The parts of the ARA 2 C interface that the host uses, written down from
//! Celemony's `ARAInterface.h` and `ARAVST3.h` (Apache License 2.0).
//! Copyright (c) 2012-2025, Celemony Software GmbH. Rewritten in Rust from
//! those headers; see `licenses/ARA_API-LICENSE.txt`.
//! On x86_64 every struct of that interface is packed to 1 byte.

use std::ffi::{c_char, c_void};
use vst3::{uid, Steinberg::TUID};

/// Any reference of the interface, whichever side owns what it points at.
pub type Ref = *mut c_void;
pub type Bool = i32;
pub type Text = *const c_char;

pub const API_2_0_FINAL: i32 = 4;
#[cfg(test)]
pub const CONTENT_NOTES: i32 = 10;
pub const CONTENT_TEMPO: i32 = 20;
pub const CONTENT_BAR_SIGNATURES: i32 = 21;
pub const GRADE_INITIAL: i32 = 0;
pub const GRADE_ADJUSTED: i32 = 2;
pub const ROLE_PLAYBACK_RENDERER: i32 = 1 << 0;
pub const ROLE_EDITOR_RENDERER: i32 = 1 << 1;
pub const ROLE_EDITOR_VIEW: i32 = 1 << 2;

/// Class category of the object that hands out the ARA factory.
pub const MAIN_FACTORY_CATEGORY: &str = "ARA Main Factory Class";
pub const IID_MAIN_FACTORY: TUID = uid(0xDB2A1669, 0xFAFD42A5, 0xA82F864F, 0x7B6872EA);
pub const IID_PLUG_IN_ENTRY_POINT_2: TUID = uid(0xCD9A5913, 0xC9EB46D7, 0x96CA53AD, 0xD1DB89F5);

#[repr(C)]
pub struct UnknownVtbl {
    pub query_interface:
        unsafe extern "system" fn(*mut c_void, *const TUID, *mut *mut c_void) -> i32,
    pub add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    pub release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
pub struct MainFactoryVtbl {
    pub base: UnknownVtbl,
    pub get_factory: unsafe extern "system" fn(*mut c_void) -> *const Factory,
}

#[repr(C)]
pub struct EntryPoint2Vtbl {
    pub base: UnknownVtbl,
    pub bind_with_roles:
        unsafe extern "system" fn(*mut c_void, Ref, i32, i32) -> *const ExtensionInstance,
}

#[repr(C, packed)]
pub struct Factory {
    pub struct_size: usize,
    pub lowest_api_generation: i32,
    pub highest_api_generation: i32,
    pub factory_id: Text,
    pub initialize: unsafe extern "C" fn(*const InterfaceConfiguration),
    pub uninitialize: unsafe extern "C" fn(),
    pub plug_in_name: Text,
    pub manufacturer_name: Text,
    pub information_url: Text,
    pub version: Text,
    pub create_document_controller: unsafe extern "C" fn(
        *const HostInstance,
        *const DocumentProperties,
    ) -> *const ControllerInstance,
    pub document_archive_id: Text,
    pub compatible_archive_ids_count: usize,
    pub compatible_archive_ids: *const Text,
    pub analyzeable_types_count: usize,
    pub analyzeable_types: *const i32,
    pub playback_transformation_flags: i32,
}

#[repr(C, packed)]
pub struct InterfaceConfiguration {
    pub struct_size: usize,
    pub desired_api_generation: i32,
    /// Address of a function pointer, which may be null
    pub assert_function_address: *const c_void,
}

#[repr(C, packed)]
pub struct DocumentProperties {
    pub struct_size: usize,
    pub name: Text,
}

#[repr(C, packed)]
pub struct MusicalContextProperties {
    pub struct_size: usize,
    pub name: Text,
    pub order_index: i32,
    pub color: *const c_void,
}

#[repr(C, packed)]
pub struct RegionSequenceProperties {
    pub struct_size: usize,
    pub name: Text,
    pub order_index: i32,
    pub musical_context: Ref,
    pub color: *const c_void,
}

#[repr(C, packed)]
pub struct AudioSourceProperties {
    pub struct_size: usize,
    pub name: Text,
    pub persistent_id: Text,
    pub sample_count: i64,
    pub sample_rate: f64,
    pub channel_count: i32,
    pub merits_64_bit_samples: Bool,
    pub channel_arrangement_type: i32,
    pub channel_arrangement: *const c_void,
}

#[repr(C, packed)]
pub struct AudioModificationProperties {
    pub struct_size: usize,
    pub name: Text,
    pub persistent_id: Text,
}

#[repr(C, packed)]
pub struct PlaybackRegionProperties {
    pub struct_size: usize,
    pub transformation_flags: i32,
    pub start_in_modification: f64,
    pub duration_in_modification: f64,
    pub start_in_playback: f64,
    pub duration_in_playback: f64,
    pub musical_context: Ref,
    pub region_sequence: Ref,
    pub name: Text,
    pub color: *const c_void,
}

#[repr(C, packed)]
pub struct ContentTimeRange {
    pub start: f64,
    pub duration: f64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct TempoEntry {
    pub time: f64,
    pub quarter: f64,
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
pub struct BarSignature {
    pub numerator: i32,
    pub denominator: i32,
    pub position: f64,
}

#[repr(C, packed)]
pub struct ViewSelection {
    pub struct_size: usize,
    pub regions_count: usize,
    pub regions: *const Ref,
    pub sequences_count: usize,
    pub sequences: *const Ref,
    pub time_range: *const ContentTimeRange,
}

// What the plug-in calls in the host

#[repr(C, packed)]
pub struct AudioAccessInterface {
    pub struct_size: usize,
    pub create_reader: unsafe extern "C" fn(Ref, Ref, Bool) -> Ref,
    pub read_samples: unsafe extern "C" fn(Ref, Ref, i64, i64, *const *mut c_void) -> Bool,
    pub destroy_reader: unsafe extern "C" fn(Ref, Ref),
}

#[repr(C, packed)]
pub struct ArchivingInterface {
    pub struct_size: usize,
    pub get_size: unsafe extern "C" fn(Ref, Ref) -> usize,
    pub read: unsafe extern "C" fn(Ref, Ref, usize, usize, *mut u8) -> Bool,
    pub write: unsafe extern "C" fn(Ref, Ref, usize, usize, *const u8) -> Bool,
    pub archiving_progress: unsafe extern "C" fn(Ref, f32),
    pub unarchiving_progress: unsafe extern "C" fn(Ref, f32),
    pub document_archive_id: unsafe extern "C" fn(Ref, Ref) -> Text,
}

#[repr(C, packed)]
pub struct ContentAccessInterface {
    pub struct_size: usize,
    pub context_available: unsafe extern "C" fn(Ref, Ref, i32) -> Bool,
    pub context_grade: unsafe extern "C" fn(Ref, Ref, i32) -> i32,
    pub create_context_reader:
        unsafe extern "C" fn(Ref, Ref, i32, *const ContentTimeRange) -> Ref,
    pub source_available: unsafe extern "C" fn(Ref, Ref, i32) -> Bool,
    pub source_grade: unsafe extern "C" fn(Ref, Ref, i32) -> i32,
    pub create_source_reader:
        unsafe extern "C" fn(Ref, Ref, i32, *const ContentTimeRange) -> Ref,
    pub event_count: unsafe extern "C" fn(Ref, Ref) -> i32,
    pub event_data: unsafe extern "C" fn(Ref, Ref, i32) -> *const c_void,
    pub destroy_reader: unsafe extern "C" fn(Ref, Ref),
}

#[repr(C, packed)]
pub struct ModelUpdateInterface {
    pub struct_size: usize,
    pub analysis_progress: unsafe extern "C" fn(Ref, Ref, i32, f32),
    pub source_changed: unsafe extern "C" fn(Ref, Ref, *const ContentTimeRange, i32),
    pub modification_changed: unsafe extern "C" fn(Ref, Ref, *const ContentTimeRange, i32),
    pub region_changed: unsafe extern "C" fn(Ref, Ref, *const ContentTimeRange, i32),
}

#[repr(C, packed)]
pub struct PlaybackControlInterface {
    pub struct_size: usize,
    pub start: unsafe extern "C" fn(Ref),
    pub stop: unsafe extern "C" fn(Ref),
    pub set_position: unsafe extern "C" fn(Ref, f64),
    pub set_cycle_range: unsafe extern "C" fn(Ref, f64, f64),
    pub enable_cycle: unsafe extern "C" fn(Ref, Bool),
}

#[repr(C, packed)]
pub struct HostInstance {
    pub struct_size: usize,
    pub audio_access_ref: Ref,
    pub audio_access: *const AudioAccessInterface,
    pub archiving_ref: Ref,
    pub archiving: *const ArchivingInterface,
    pub content_access_ref: Ref,
    pub content_access: *const ContentAccessInterface,
    pub model_update_ref: Ref,
    pub model_update: *const ModelUpdateInterface,
    pub playback_control_ref: Ref,
    pub playback_control: *const PlaybackControlInterface,
}

// What the host calls in the plug-in

#[repr(C, packed)]
pub struct ControllerInstance {
    pub struct_size: usize,
    pub controller: Ref,
    pub interface: *const ControllerInterface,
}

type Properties<T> = unsafe extern "C" fn(Ref, Ref, *const T);
type Destroy = unsafe extern "C" fn(Ref, Ref);
/// A function the host never calls; only its place in the table matters.
type Unused = *const c_void;

#[repr(C, packed)]
pub struct ControllerInterface {
    pub struct_size: usize,
    pub destroy: unsafe extern "C" fn(Ref),
    pub get_factory: Unused,
    pub begin_editing: unsafe extern "C" fn(Ref),
    pub end_editing: unsafe extern "C" fn(Ref),
    pub notify_model_updates: unsafe extern "C" fn(Ref),
    pub begin_restoring: Unused,
    pub end_restoring: Unused,
    pub store_document: Unused,
    pub update_document_properties: Unused,
    pub create_musical_context:
        unsafe extern "C" fn(Ref, Ref, *const MusicalContextProperties) -> Ref,
    pub update_musical_context_properties: Unused,
    pub update_musical_context_content:
        unsafe extern "C" fn(Ref, Ref, *const ContentTimeRange, i32),
    pub destroy_musical_context: Destroy,
    pub create_audio_source: unsafe extern "C" fn(Ref, Ref, *const AudioSourceProperties) -> Ref,
    pub update_audio_source_properties: Properties<AudioSourceProperties>,
    pub update_audio_source_content: unsafe extern "C" fn(Ref, Ref, *const ContentTimeRange, i32),
    pub enable_samples_access: unsafe extern "C" fn(Ref, Ref, Bool),
    pub deactivate_audio_source: Unused,
    pub destroy_audio_source: Destroy,
    pub create_modification:
        unsafe extern "C" fn(Ref, Ref, Ref, *const AudioModificationProperties) -> Ref,
    pub clone_modification: Unused,
    pub update_modification_properties: Unused,
    pub deactivate_modification: Unused,
    pub destroy_modification: Destroy,
    pub create_region:
        unsafe extern "C" fn(Ref, Ref, Ref, *const PlaybackRegionProperties) -> Ref,
    pub update_region_properties: Properties<PlaybackRegionProperties>,
    pub destroy_region: Destroy,
    pub source_content_available: unsafe extern "C" fn(Ref, Ref, i32) -> Bool,
    pub source_analysis_incomplete: unsafe extern "C" fn(Ref, Ref, i32) -> Bool,
    pub request_analysis: unsafe extern "C" fn(Ref, Ref, usize, *const i32),
    pub source_content_grade: Unused,
    pub create_source_content_reader:
        unsafe extern "C" fn(Ref, Ref, i32, *const ContentTimeRange) -> Ref,
    pub modification_content_available: Unused,
    pub modification_content_grade: Unused,
    pub create_modification_content_reader: Unused,
    pub region_content_available: Unused,
    pub region_content_grade: Unused,
    pub create_region_content_reader: Unused,
    pub reader_event_count: unsafe extern "C" fn(Ref, Ref) -> i32,
    pub reader_event_data: Unused,
    pub destroy_content_reader: Destroy,
    pub create_region_sequence:
        unsafe extern "C" fn(Ref, Ref, *const RegionSequenceProperties) -> Ref,
    pub update_region_sequence: Properties<RegionSequenceProperties>,
    pub destroy_region_sequence: Destroy,
    pub region_head_and_tail: Unused,
    pub restore_objects: unsafe extern "C" fn(Ref, Ref, *const c_void) -> Bool,
    pub store_objects: unsafe extern "C" fn(Ref, Ref, *const c_void) -> Bool,
}

#[repr(C, packed)]
pub struct PlaybackRendererInterface {
    pub struct_size: usize,
    pub add_region: unsafe extern "C" fn(Ref, Ref),
    pub remove_region: unsafe extern "C" fn(Ref, Ref),
}

#[repr(C, packed)]
pub struct EditorRendererInterface {
    pub struct_size: usize,
    pub add_region: unsafe extern "C" fn(Ref, Ref),
    pub remove_region: unsafe extern "C" fn(Ref, Ref),
    pub add_sequence: Unused,
    pub remove_sequence: Unused,
}

#[repr(C, packed)]
pub struct EditorViewInterface {
    pub struct_size: usize,
    pub notify_selection: unsafe extern "C" fn(Ref, *const ViewSelection),
    pub notify_hidden_sequences: Unused,
}

#[repr(C, packed)]
pub struct ExtensionInstance {
    pub struct_size: usize,
    pub deprecated_ref: Ref,
    pub deprecated_interface: *const c_void,
    pub playback_renderer: Ref,
    pub playback_renderer_interface: *const PlaybackRendererInterface,
    pub editor_renderer: Ref,
    pub editor_renderer_interface: *const EditorRendererInterface,
    pub editor_view: Ref,
    pub editor_view_interface: *const EditorViewInterface,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    /// The sizes the C header gives on 64-bit Windows.
    #[test]
    fn structs_are_packed_like_the_header() {
        assert_eq!(size_of::<Factory>(), 8 + 4 + 4 + 9 * 8 + 8 + 8 + 8 + 8 + 4);
        assert_eq!(size_of::<AudioSourceProperties>(), 8 * 4 + 8 + 4 + 4 + 4 + 8);
        assert_eq!(size_of::<PlaybackRegionProperties>(), 8 + 4 + 8 * 8);
        assert_eq!(size_of::<ControllerInterface>(), 8 + 47 * 8);
        assert_eq!(size_of::<HostInstance>(), 11 * 8);
    }
}
