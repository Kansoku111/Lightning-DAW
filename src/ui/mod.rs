pub mod app;
pub mod browser;
pub mod console;
pub mod inspector;
pub mod settings_modal;
pub mod top_bar;

use crate::model::plugin::PluginDescriptor;
use crate::model::session::{InsertId, TrackId, TrackKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserTab {
    All,
    Syncroom,
    Instruments,
    Effects,
}

#[derive(Debug, Clone)]
pub enum UiAction {
    SelectTrack(TrackId),
    AddTrack(TrackKind),
    DeleteTrack(TrackId),
    ClearAllMutes,
    ClearAllSolos,
    InsertPlugin {
        track_id: TrackId,
        plugin: PluginDescriptor,
    },
    ToggleInsertBypass {
        track_id: TrackId,
        insert_id: InsertId,
    },
    RemoveInsert {
        track_id: TrackId,
        insert_id: InsertId,
    },
    MoveInsert {
        track_id: TrackId,
        index: usize,
        delta: isize,
    },
    OpenPluginEditor {
        track_id: TrackId,
        insert_id: InsertId,
    },
    AddSend {
        track_id: TrackId,
        target_bus_id: TrackId,
    },
    RemoveSend {
        track_id: TrackId,
        send_index: usize,
    },
    QuickSyncroomBridge,
    NewSyncroomTemplate,
    SaveSession,
    SaveSessionAs,
    OpenSession,
    RescanPlugins,
    ToggleAudioEngine,
    ApplyAudioMidiSettings,
    SendTestMidiNote,
}
