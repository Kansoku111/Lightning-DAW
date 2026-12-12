pub mod app;
pub mod arrange;
pub mod automation_lane;
pub mod browser;
pub mod command;
pub mod console;
pub mod control_lane;
pub mod event_fx;
pub mod export;
pub mod finder;
pub mod keys;
pub mod mixer_windows;
pub mod pad_tabs;
pub mod pattern_editor;
pub mod piano_roll;
pub mod prompt;
pub mod qwerty;
pub mod record_panel;
pub mod selection;
pub mod settings_modal;
#[cfg(test)]
mod snapshots;
pub mod song_windows;
pub mod top_bar;
pub mod updates;
pub mod zoom;

use crate::model::mixer::GroupBadge;
use crate::model::plugin::{PluginCategory, PluginDescriptor};
use crate::model::session::{ClipId, InsertId, InsertSlot, TrackId, TrackKind, BEATS_PER_BAR};
use std::collections::HashSet;
use std::path::PathBuf;

/// What the lower zone shows: the console (F3) or the editor (F2), like Studio One.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LowerView {
    Console,
    Editor,
}

/// The mouse tool, the same in every view.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Tool {
    /// Select tool (Q): selects and moves, never draws
    #[default]
    Arrow,
    /// Pen tool (B): draws notes, clips and points
    Pen,
    /// Split tool (X)
    Split,
    Eraser,
    /// Places and drags bend markers
    Bend,
    /// Plays a track from where it is held
    Listen,
}

/// Where Cut / Copy / Paste / Delete go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditArea {
    Arrange,
    Editor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCmd {
    Cut,
    Copy,
    Paste,
    Duplicate,
    Delete,
    SelectAll,
    DeselectAll,
    Split,
    /// Move the selection by one grid step (`bar`: one bar), back or forward
    Nudge { forward: bool, bar: bool },
    DuplicateShared,
    /// Move the selection to the song cursor
    MoveToCursor,
    /// Nudge up / down (editor: a semitone)
    NudgeVertical { up: bool },
    /// Move the selected notes by semitones
    Transpose(i8),
    /// Quantize halfway to the grid
    QuantizeHalf,
    /// Arrow keys among the notes
    Navigate(command::Dir, command::NavMode),
    InvertSelection,
    /// Put a dragged selection back (Esc)
    CancelDrag,
    /// Cut at both ends of the loop range
    SplitLoop,
    /// Duplicate, pushing what follows to the right
    DuplicateInsert,
    /// Paste where it was copied from in time
    PasteOriginal,
    /// Make one of the selection
    Merge,
    /// Stop sharing notes with the other copies
    SeparateShared,
    /// Back to the timing before quantizing
    RestoreTiming,
    /// Fine nudge up / down (editor: velocity)
    NudgeFine { up: bool },
}

/// Batch edits of the piano roll's notes (Domino); some ask for values first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteOp {
    Batch,
    Compress,
    StrumUp,
    StrumDown,
    Humanize,
    FixOverlaps,
    Reverse,
    Swing,
    /// Narrow the selection
    ChordTop,
    ChordBottom,
    OnBeat,
    OffBeat,
    LengthRange,
}

impl NoteOp {
    pub const EDITS: [NoteOp; 8] = [
        NoteOp::Batch,
        NoteOp::Compress,
        NoteOp::StrumUp,
        NoteOp::StrumDown,
        NoteOp::Humanize,
        NoteOp::FixOverlaps,
        NoteOp::Reverse,
        NoteOp::Swing,
    ];
    pub const FILTERS: [NoteOp; 5] = [
        NoteOp::ChordTop,
        NoteOp::ChordBottom,
        NoteOp::OnBeat,
        NoteOp::OffBeat,
        NoteOp::LengthRange,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            NoteOp::Batch => "一括変更",
            NoteOp::Compress => "ベロシティ コンプレッサ",
            NoteOp::StrumUp => "ストローク ↑",
            NoteOp::StrumDown => "ストローク ↓",
            NoteOp::Humanize => "ヒューマナイズ",
            NoteOp::FixOverlaps => "重なりを切る",
            NoteOp::Reverse => "左右反転",
            NoteOp::Swing => "スウィング クオンタイズ",
            NoteOp::ChordTop => "和音の一番上を選ぶ",
            NoteOp::ChordBottom => "和音の一番下を選ぶ",
            NoteOp::OnBeat => "拍の頭を選ぶ",
            NoteOp::OffBeat => "拍の裏を選ぶ",
            NoteOp::LengthRange => "長さで選ぶ",
        }
    }

    /// The values asked for: (label, default)
    pub fn fields(self) -> &'static [(&'static str, &'static str)] {
        match self {
            NoteOp::Batch => &[("位置", ""), ("長さ", ""), ("ベロシティ", "")],
            NoteOp::Compress => &[("%", "50")],
            NoteOp::StrumUp | NoteOp::StrumDown => &[("Tick", "15")],
            NoteOp::Humanize => &[("Tick", "10"), ("ベロシティ", "8")],
            NoteOp::Swing => &[("%", "60")],
            NoteOp::LengthRange => &[("最短", "0"), ("最長", "480")],
            _ => &[],
        }
    }
}

/// Track color swatches (shared by the console and arrange menus).
/// Returns true when a color was picked.
pub fn track_color_swatches(ui: &mut Ui, color: &mut [u8; 3]) -> bool {
    let mut picked = false;
    ui.horizontal_wrapped(|ui| {
        ui.set_max_width(126.0);
        ui.spacing_mut().item_spacing = egui::Vec2::new(3.0, 3.0);
        for swatch in crate::theme::S1_TRACK_PALETTE {
            let c = egui::Color32::from_rgb(swatch[0], swatch[1], swatch[2]);
            let (r, resp) = ui.allocate_exact_size(egui::Vec2::new(18.0, 18.0), egui::Sense::click());
            ui.painter().rect_filled(r, crate::theme::rad(2), c);
            if *color == swatch {
                ui.painter().rect_stroke(
                    r,
                    crate::theme::rad(2),
                    egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
            }
            if resp.clicked() {
                *color = swatch;
                picked = true;
            }
        }
    });
    picked
}

/// Song position as bars.beats.16ths (1-based).
pub fn format_bbt(beats: f64) -> String {
    let b = beats.max(0.0);
    let bar = (b / BEATS_PER_BAR).floor() as i64 + 1;
    let beat = (b % BEATS_PER_BAR).floor() as i64 + 1;
    let six = ((b.fract()) * 4.0).floor() as i64 + 1;
    format!("{}.{}.{}", bar, beat, six)
}
use crate::theme::{flat_widgets, S1Colors};
use egui::{RichText, Ui};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserTab {
    Instruments,
    Effects,
    Favorites,
    Pool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BrowserSort {
    Flat,
    Vendor,
    Type,
}

pub struct BrowserState {
    pub tab: BrowserTab,
    pub sort: BrowserSort,
    pub search: String,
    /// Put the cursor into the search box on the next frame (Ctrl+F)
    pub focus_search: bool,
}

impl BrowserState {
    pub fn show(&mut self, tab: BrowserTab) {
        self.tab = tab;
    }
}

impl Default for BrowserState {
    fn default() -> Self {
        Self {
            tab: BrowserTab::Instruments,
            sort: BrowserSort::Flat,
            search: String::new(),
            focus_search: false,
        }
    }
}

#[derive(Debug, Clone)]
pub enum UiAction {
    /// Change the look of the whole app
    SetSkin(crate::theme::Skin),
    /// Make this the current track (keeps a multi-selection it belongs to)
    SelectTrack(TrackId),
    /// A click on a track: Ctrl adds / removes it, Shift selects a range
    ClickTrack(TrackId),
    AddTrack(TrackKind),
    DeleteTrack(TrackId),
    ClearAllMutes,
    ClearAllSolos,
    InsertPlugin {
        track_id: TrackId,
        plugin: PluginDescriptor,
    },
    /// Plugin dropped on the empty console area: new channel with that plugin.
    InsertPluginOnNewTrack(PluginDescriptor),
    // The inserts of channels and of events, by id
    ToggleInsertBypass {
        insert_id: InsertId,
    },
    RemoveInsert {
        insert_id: InsertId,
    },
    /// Keep the plugin's settings as what it starts with when added again
    SavePluginDefault {
        insert_id: InsertId,
    },
    ResetPluginDefault {
        insert_id: InsertId,
    },
    /// Up or down within its rack
    MoveInsert {
        insert_id: InsertId,
        delta: isize,
    },
    OpenPluginEditor {
        insert_id: InsertId,
    },
    /// Deactivate (unload, keeping the settings) or activate again
    ToggleInsertActive {
        insert_id: InsertId,
    },
    InsertEventFx {
        clip: ClipId,
        plugin: PluginDescriptor,
    },
    AddSend {
        track_id: TrackId,
        target_bus_id: TrackId,
    },
    RemoveSend {
        track_id: TrackId,
        send_index: usize,
    },
    NewSong,
    SaveSession,
    SaveSessionAs,
    OpenSession,
    /// A song picked from the songs folder list
    OpenSongFile(std::path::PathBuf),
    RescanPlugins,
    ToggleAudioEngine,
    ApplyAudioMidiSettings,
    /// The ASIO driver's own settings window
    AsioControlPanel,
    SendTestMidiNote,
    /// File dialog, then audio events on the selected audio track (or new tracks)
    ImportAudioDialog,
    ImportAudioFiles {
        paths: Vec<PathBuf>,
        track_id: Option<TrackId>,
        beat: f64,
    },
    CreateMidiClip {
        track_id: TrackId,
        beat: f64,
    },
    /// A MIDI clip drawn with the pen over this stretch
    DrawMidiClip {
        track_id: TrackId,
        start: f64,
        length: f64,
    },
    OpenClipEditor(ClipId),
    Locate(f64),
    /// Ask for a marker's new name
    RenameMarker(u32),
    Undo,
    Redo,
    /// None = the area that was used last
    Edit(EditCmd, Option<EditArea>),
    ToggleRecord,
    /// A command picked from a menu or button
    Cmd(command::Cmd),
    /// Listen tool: play this track from here while the button is held
    Listen(TrackId, f64),
    DeleteEvents(Vec<crate::model::session::ClipId>),
    /// Select the events that play this audio file
    SelectFileEvents(PathBuf),
    /// Show a plugin parameter's automation on a track
    AddAutomation {
        track: TrackId,
        insert: InsertId,
        param: u32,
    },
    /// Hide a track; on a selected track the whole selection
    HideTracks(TrackId),
    ToggleTrackHidden(TrackId),
    Scene(SceneAction),
    /// Ask for a group's new name
    RenameGroup(u32),
    CloseSong,
    /// An empty pattern event
    CreatePattern { track_id: TrackId, beat: f64 },
    PatternToPart(ClipId),
    /// Type words at a place of the lyrics track
    NewLyric(f64),
    EditLyric(u32),
    /// Paste lines of text from a place on
    PasteLyrics(f64),
    ToggleLyrics,
    /// Put a scratch pad (None: the song) on the timeline
    ShowPad(Option<u32>),
    RenamePad(u32),
    DeletePad(u32),
    /// File dialog, then the window that picks what to bring in
    ImportSongData,
}

#[derive(Debug, Clone, Copy)]
pub enum SceneAction {
    Recall(usize),
    /// Keep the mixer as it is now
    Add,
    /// Overwrite with the mixer as it is now
    Update(usize),
    Rename(usize),
    Delete(usize),
}

pub fn add_track_menu(ui: &mut Ui, actions: &mut Vec<UiAction>) {
    let several = command::label("トラックを追加…", command::Cmd::AddTracks);
    if ui.button(several).clicked() {
        actions.push(UiAction::Cmd(command::Cmd::AddTracks));
        ui.close_menu();
    }
    ui.separator();
    for (label, kind) in [
        ("Audio トラック", TrackKind::Audio),
        ("Instrument トラック", TrackKind::Instrument),
        ("FX チャンネル", TrackKind::FxBus),
    ] {
        if ui.button(label).clicked() {
            actions.push(UiAction::AddTrack(kind));
            ui.close_menu();
        }
    }
}

/// Which plugins a picker offers: effects for insert racks, instruments for the instrument slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKind {
    Effects,
    Instruments,
}

impl PickKind {
    fn accepts(self, p: &PluginDescriptor) -> bool {
        (p.category == PluginCategory::Instrument) == (self == PickKind::Instruments)
    }
}

/// Searchable plugin list used by the "+" of every insert rack and the instrument slot.
pub fn plugin_pick_menu(
    ui: &mut Ui,
    plugins: &[PluginDescriptor],
    kind: PickKind,
) -> Option<PluginDescriptor> {
    ui.set_min_width(210.0);
    if !plugins.iter().any(|p| kind.accepts(p)) {
        ui.label(RichText::new("プラグインなし").color(S1Colors::TEXT_MUTED()));
        return None;
    }
    let id = egui::Id::new("plugin_pick_query");
    let mut query: String = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let search = ui.add(
        egui::TextEdit::singleline(&mut query)
            .hint_text("🔍")
            .desired_width(f32::INFINITY),
    );
    if !ui.memory(|m| m.areas().visible_last_frame(&ui.layer_id())) {
        search.request_focus();
        prompt::select_all(ui.ctx(), search.id, query.chars().count());
    }
    let needle = query.trim().to_lowercase();
    let mut picked = None;
    egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
        for p in plugins.iter().filter(|p| kind.accepts(p)) {
            if !needle.is_empty()
                && !p.name.to_lowercase().contains(&needle)
                && !p.vendor.to_lowercase().contains(&needle)
            {
                continue;
            }
            if ui.button(&p.name).clicked() {
                picked = Some(p.clone());
            }
        }
    });
    ui.data_mut(|d| d.insert_temp(id, query));
    picked
}

/// "Inserts  +" / "Sends  +" rack header.
pub fn rack_header(ui: &mut Ui, title: &str, add_menu: impl FnOnce(&mut Ui)) {
    ui.horizontal(|ui| {
        ui.add_space(3.0);
        ui.label(
            RichText::new(title)
                .size(9.5)
                .color(S1Colors::TEXT_SECONDARY()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            flat_widgets(ui);
            ui.spacing_mut().button_padding = egui::vec2(4.0, 0.0);
            ui.menu_button(RichText::new("+").size(12.0), add_menu);
        });
    });
}

pub fn insert_context_menu(
    resp: &egui::Response,
    ins: &InsertSlot,
    index: usize,
    len: usize,
    actions: &mut Vec<UiAction>,
) {
    let insert_id = ins.id;
    let (enabled, deactivated) = (ins.enabled, ins.deactivated);
    resp.context_menu(|ui| {
        if ui.add_enabled(!deactivated, egui::Button::new("編集...")).clicked() {
            actions.push(UiAction::OpenPluginEditor { insert_id });
            ui.close_menu();
        }
        if ui
            .add_enabled(
                !deactivated,
                egui::Button::new(if enabled { "バイパス" } else { "バイパス解除" }),
            )
            .clicked()
        {
            actions.push(UiAction::ToggleInsertBypass { insert_id });
            ui.close_menu();
        }
        if index > 0 && ui.button("上へ移動").clicked() {
            actions.push(UiAction::MoveInsert {
                insert_id,
                delta: -1,
            });
            ui.close_menu();
        }
        if index + 1 < len && ui.button("下へ移動").clicked() {
            actions.push(UiAction::MoveInsert {
                insert_id,
                delta: 1,
            });
            ui.close_menu();
        }
        ui.separator();
        if ui
            .button(if deactivated { "有効化" } else { "無効化" })
            .clicked()
        {
            actions.push(UiAction::ToggleInsertActive { insert_id });
            ui.close_menu();
        }
        if ui.button("削除").clicked() {
            actions.push(UiAction::RemoveInsert { insert_id });
            ui.close_menu();
        }
    });
}

/// The group entries of a track's context menu. `can_group`: the track is one of
/// several selected ones.
pub fn group_menu(
    ui: &mut Ui,
    badge: Option<&GroupBadge>,
    can_group: bool,
    actions: &mut Vec<UiAction>,
) {
    use command::{label, Cmd};
    if can_group
        && ui
            .button(label("グループにする", Cmd::GroupTracks))
            .clicked()
    {
        actions.push(UiAction::Cmd(Cmd::GroupTracks));
        ui.close_menu();
    }
    let Some(badge) = badge else {
        return;
    };
    if ui.button("グループ名を変更").clicked() {
        actions.push(UiAction::RenameGroup(badge.id));
        ui.close_menu();
    }
    if ui
        .button(label("グループを解散", Cmd::DissolveGroup))
        .clicked()
    {
        actions.push(UiAction::Cmd(Cmd::DissolveGroup));
        ui.close_menu();
    }
}

/// The insert slots of a rack, outside the console strips.
pub fn insert_rack(
    ui: &mut Ui,
    inserts: &[InsertSlot],
    open_editor_ids: &HashSet<InsertId>,
    select: Option<TrackId>,
    actions: &mut Vec<UiAction>,
) {
    let mut rects = Vec::with_capacity(inserts.len());
    let mut dragged = None;
    for (index, ins) in inserts.iter().enumerate() {
        let slot = crate::theme::s1_insert_slot(
            ui,
            &ins.plugin.name,
            ins.enabled,
            !ins.deactivated,
            open_editor_ids.contains(&ins.id),
            S1Colors::ACCENT(),
        );
        let insert_id = ins.id;
        if slot.power_clicked {
            // A deactivated plugin comes back with the power button
            actions.push(if ins.deactivated {
                UiAction::ToggleInsertActive { insert_id }
            } else {
                UiAction::ToggleInsertBypass { insert_id }
            });
        }
        let body = slot.body.on_hover_text(&ins.plugin.name);
        if body.clicked() {
            if let Some(track_id) = select {
                actions.push(UiAction::SelectTrack(track_id));
            }
            actions.push(UiAction::OpenPluginEditor { insert_id });
        }
        if body.dragged() || body.drag_stopped() {
            dragged = Some((index, insert_id, body.drag_stopped()));
        }
        rects.push(body.rect);
        insert_context_menu(&body, ins, index, inserts.len(), actions);
    }
    let Some((from, insert_id, dropped)) = dragged else {
        return;
    };
    let Some(pointer) = ui.ctx().pointer_latest_pos() else {
        return;
    };
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    // The gap the pointer is in, and where the slot lands once taken out
    let gap = rects.iter().filter(|r| r.center().y < pointer.y).count();
    let to = if gap > from { gap - 1 } else { gap };
    if dropped {
        if to != from {
            actions.push(UiAction::MoveInsert {
                insert_id,
                delta: to as isize - from as isize,
            });
        }
        return;
    }
    // The slot leaves a faded gap and follows the pointer up and down
    let home = rects[from];
    ui.painter()
        .rect_filled(home, 2.0, S1Colors::BG_PANEL().gamma_multiply(0.7));
    let origin = ui.input(|i| i.pointer.press_origin()).unwrap_or(pointer);
    let top = rects[0].top();
    let bottom = rects[rects.len() - 1].bottom() - home.height();
    let shift = (home.top() + pointer.y - origin.y).clamp(top, bottom) - home.top();
    let ghost = home.translate(egui::vec2(0.0, shift));
    let layer = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        ui.id().with("insert_drag"),
    ));
    if to != from {
        let y = match gap {
            0 => rects[0].top(),
            g if g == rects.len() => rects[g - 1].bottom(),
            g => (rects[g - 1].bottom() + rects[g].top()) * 0.5,
        };
        layer.hline(home.x_range(), y, egui::Stroke::new(2.0_f32, S1Colors::ACCENT()));
    }
    layer.rect(
        ghost,
        2.0,
        S1Colors::BG_SLOT_HOVER(),
        egui::Stroke::new(1.0_f32, S1Colors::ACCENT()),
        egui::StrokeKind::Inside,
    );
    layer.text(
        egui::pos2(ghost.left() + 1.0, ghost.center().y),
        egui::Align2::LEFT_CENTER,
        &inserts[from].plugin.name,
        egui::FontId::proportional(10.0),
        S1Colors::TEXT_PRIMARY(),
    );
}

/// Instrument slot of an instrument track: the instrument (click for its editor),
/// or "+" to pick one.
pub fn instrument_slot(
    ui: &mut Ui,
    track_id: TrackId,
    instrument: Option<&InsertSlot>,
    editor_open: bool,
    plugins: &[PluginDescriptor],
    actions: &mut Vec<UiAction>,
) {
    let Some(ins) = instrument else {
        egui::menu::menu_custom_button(
            ui,
            egui::Button::new(RichText::new("+").size(12.0).color(S1Colors::TEXT_MUTED()))
                .fill(S1Colors::BG_SLOT())
                .min_size(egui::Vec2::new(ui.available_width(), 18.0)),
            |ui| {
                if let Some(plugin) = plugin_pick_menu(ui, plugins, PickKind::Instruments) {
                    actions.push(UiAction::InsertPlugin { track_id, plugin });
                    ui.close_menu();
                }
            },
        );
        return;
    };
    let slot = crate::theme::s1_insert_slot(
        ui,
        &ins.plugin.name,
        ins.enabled,
        !ins.deactivated,
        editor_open,
        S1Colors::INSTRUMENT_VIOLET(),
    );
    // Like Studio One's instrument rack, the power button activates / deactivates.
    // (A bypass from older songs is cleared first.)
    if slot.power_clicked {
        actions.push(if !ins.deactivated && !ins.enabled {
            UiAction::ToggleInsertBypass { insert_id: ins.id }
        } else {
            UiAction::ToggleInsertActive { insert_id: ins.id }
        });
    }
    let body = slot.body.on_hover_text(&ins.plugin.name);
    if body.clicked() {
        actions.push(UiAction::SelectTrack(track_id));
        actions.push(UiAction::OpenPluginEditor { insert_id: ins.id });
    }
    let (insert_id, deactivated) = (ins.id, ins.deactivated);
    body.context_menu(|ui| {
        if ui.add_enabled(!deactivated, egui::Button::new("編集...")).clicked() {
            actions.push(UiAction::OpenPluginEditor { insert_id });
            ui.close_menu();
        }
        ui.menu_button("音源を変更", |ui| {
            if let Some(plugin) = plugin_pick_menu(ui, plugins, PickKind::Instruments) {
                actions.push(UiAction::InsertPlugin { track_id, plugin });
                ui.close_menu();
            }
        });
        // An instrument's window has no tabs, so its default is set here
        ui.separator();
        if ui.button("デフォルトとして保存").clicked() {
            actions.push(UiAction::SavePluginDefault { insert_id });
            ui.close_menu();
        }
        if ui.button("デフォルトをリセット").clicked() {
            actions.push(UiAction::ResetPluginDefault { insert_id });
            ui.close_menu();
        }
        ui.separator();
        if ui
            .button(if deactivated { "有効化" } else { "無効化" })
            .clicked()
        {
            actions.push(UiAction::ToggleInsertActive { insert_id });
            ui.close_menu();
        }
        if ui.button("削除").clicked() {
            actions.push(UiAction::RemoveInsert { insert_id });
            ui.close_menu();
        }
    });
}

#[test]
fn insert_plus_accepts_typing_on_open_and_reopen() {
    use egui_kittest::{kittest::Queryable, Harness};

    let plugins = ["Reverb", "Delay"].map(|name| PluginDescriptor {
        name: name.into(),
        vendor: String::new(),
        category: PluginCategory::Effect,
        subcategories: String::new(),
        cid_hex: String::new(),
        path: PathBuf::new(),
        binary_path: PathBuf::new(),
        format: Default::default(),
    });
    let mut h = Harness::new_ui(|ui| {
        rack_header(ui, "Inserts", |ui| {
            if plugin_pick_menu(ui, &plugins, PickKind::Effects).is_some() {
                ui.close_menu();
            }
        });
    });

    for (key, shown, hidden) in [("v", "Reverb", "Delay"), ("d", "Delay", "Reverb")] {
        h.get_by_label("+").click();
        h.step();
        h.input_mut().events.push(egui::Event::Text(key.into()));
        h.run_steps(3);
        assert!(h.query_by_label(hidden).is_none());
        h.get_by_label(shown).click();
        h.run_steps(3);
        assert!(h.query_by_label(shown).is_none());
    }
}
