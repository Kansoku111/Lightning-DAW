use crate::audio::MeterLevels;
use crate::model::mixer::GroupBadge;
use crate::model::plugin::PluginDescriptor;
use crate::model::session::{
    AudioInputRoute, InsertId, Session, Track, TrackId, TrackKind, TrackOutputRoute,
};
use crate::ui::command::{self, Cmd};
use crate::ui::selection::Selection;
use crate::theme::{
    pan_label, s1_db_drag, s1_field, s1_highlight, s1_icon_button, s1_insert_slot, s1_pan_bar,
    s1_send_bar, s1_stereo_meter_with_hold, s1_toggle_button, s1_vertical_fader, text_on, S1Colors,
    S1Icon, FADER_SCALE_W, FADER_W, METER_W, METER_W_WIDE,
};
use crate::ui::{
    add_track_menu, group_menu, insert_context_menu, instrument_slot, plugin_pick_menu,
    rack_header, track_color_swatches, PickKind, UiAction,
};
use egui::{
    Align, Align2, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, Vec2,
};
use std::collections::{HashMap, HashSet};

const STRIP_W: f32 = 92.0;
const NARROW_W: f32 = 54.0;
const MAIN_W: f32 = 104.0;
const NAV_W: f32 = 28.0;
const PAD: f32 = 4.0;
const NAME_H: f32 = 22.0;
const IO_H: f32 = 17.0;
const BTN_H: f32 = 18.0;
const LIST_W: f32 = 130.0;
const LIST_ROW_H: f32 = 18.0;
const INSTRUMENTS_W: f32 = 150.0;
/// Height of everything in the lower strip section except the fader itself.
const BOTTOM_FIXED: f32 = 156.0;

pub struct ConsoleState<'a> {
    pub tracks: &'a Selection<TrackId>,
    pub meters: &'a HashMap<TrackId, MeterLevels>,
    pub peak_holds: &'a HashMap<TrackId, (f32, f32)>,
    pub open_editor_ids: &'a HashSet<InsertId>,
    pub available_plugins: &'a [PluginDescriptor],
    pub dragging_plugin: &'a mut Option<PluginDescriptor>,
    pub renaming_track: &'a mut Option<TrackId>,
    pub narrow_mode: &'a mut bool,
    /// Studio One's channel list and instrument panel, left of the strips
    pub show_channel_list: &'a mut bool,
    pub show_instruments: &'a mut bool,
    /// Channel to scroll into view
    pub reveal: &'a mut Option<TrackId>,
    /// Pages to move the strips by (Next / Previous Bank)
    pub page: &'a mut i32,
    pub allow_drop: bool,
}

struct StripCtx<'a> {
    buses: &'a [(TrackId, String, TrackKind)],
    open_editor_ids: &'a HashSet<InsertId>,
    plugins: &'a [PluginDescriptor],
    allow_drop: bool,
    strip_h: f32,
    narrow: bool,
    badges: HashMap<TrackId, GroupBadge>,
    selection: &'a Selection<TrackId>,
}

pub fn draw_console(
    ui: &mut Ui,
    session: &mut Session,
    state: &mut ConsoleState<'_>,
    actions: &mut Vec<UiAction>,
) {
    let buses = session.buses();
    let h = ui.available_height().max(360.0);
    let any_muted = session.tracks.iter().any(|t| t.mute) || session.master.mute;
    let any_soloed = session.tracks.iter().any(|t| t.solo);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(1.0, 0.0);

        draw_nav_column(
            ui,
            h,
            state.narrow_mode,
            state.show_channel_list,
            state.show_instruments,
            any_muted,
            any_soloed,
            actions,
        );
        if *state.show_channel_list {
            draw_channel_list(ui, h, session, state.tracks, actions);
        }
        if *state.show_instruments {
            draw_instrument_panel(
                ui,
                h,
                session,
                state.open_editor_ids,
                state.available_plugins,
                actions,
            );
        }

        let cx = StripCtx {
            buses: &buses,
            open_editor_ids: state.open_editor_ids,
            plugins: state.available_plugins,
            allow_drop: state.allow_drop,
            strip_h: h,
            narrow: *state.narrow_mode,
            badges: session
                .tracks
                .iter()
                .filter_map(|t| Some((t.id, session.group_badge(t.id)?)))
                .collect(),
            selection: state.tracks,
        };
        let selected_tracks = state.tracks;
        let meters = state.meters;
        let holds = state.peak_holds;

        let scroll_w = (ui.available_width() - MAIN_W - 1.0).max(120.0);
        ui.allocate_ui_with_layout(
            Vec2::new(scroll_w, h),
            Layout::top_down(Align::Min),
            |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt("console_tracks_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        // The racks inside the strips are scroll areas too and would
                        // take a scroll request: ask only after drawing them
                        let mut reveal = None;
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(1.0, 0.0);
                            let hidden = session.hidden_tracks.clone();
                            for (idx, track) in session.tracks.iter_mut().enumerate() {
                                if hidden.contains(&track.id) {
                                    continue;
                                }
                                let left = ui.cursor().left();
                                let lv = meters.get(&track.id).copied().unwrap_or_default();
                                let hold = holds.get(&track.id).copied().unwrap_or((0.0, 0.0));
                                draw_channel_strip(
                                    ui,
                                    track,
                                    &format!("{}", idx + 1),
                                    selected_tracks.contains(&track.id),
                                    lv,
                                    hold,
                                    &cx,
                                    state.dragging_plugin,
                                    state.renaming_track,
                                    actions,
                                );
                                if *state.reveal == Some(track.id) {
                                    let strip = Rect::from_min_max(
                                        Pos2::new(left, ui.min_rect().top()),
                                        Pos2::new(ui.cursor().left(), ui.min_rect().bottom()),
                                    );
                                    reveal = Some(strip);
                                    *state.reveal = None;
                                }
                            }
                            draw_empty_area(ui, h, state.dragging_plugin, cx.allow_drop, actions);
                        });
                        if let Some(strip) = reveal {
                            ui.scroll_to_rect(strip, Some(Align::Center));
                        }
                        let page = std::mem::take(state.page);
                        if page != 0 {
                            let width = ui.clip_rect().width();
                            ui.scroll_with_delta(Vec2::new(-(page as f32) * width, 0.0));
                        }
                    });
            },
        );

        // Main output is pinned at the right edge, like the Studio One console.
        let lv = meters.get(&0).copied().unwrap_or_default();
        let hold = holds.get(&0).copied().unwrap_or((0.0, 0.0));
        draw_channel_strip(
            ui,
            &mut session.master,
            "",
            selected_tracks.contains(&0),
            lv,
            hold,
            &cx,
            state.dragging_plugin,
            state.renaming_track,
            actions,
        );
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_nav_column(
    ui: &mut Ui,
    h: f32,
    narrow_mode: &mut bool,
    show_channel_list: &mut bool,
    show_instruments: &mut bool,
    any_muted: bool,
    any_soloed: bool,
    actions: &mut Vec<UiAction>,
) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(NAV_W, h), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, S1Colors::BG_HEADER);
    let mut col = ui.new_child(
        UiBuilder::new()
            .id_salt("console_nav")
            .max_rect(rect.shrink2(Vec2::new(4.0, 6.0)))
            .layout(Layout::top_down(Align::Center)),
    );
    let ui = &mut col;
    ui.spacing_mut().item_spacing.y = 4.0;
    let b = Vec2::new(20.0, 20.0);

    egui::menu::menu_custom_button(
        ui,
        egui::Button::new(RichText::new("+").size(13.0))
            .fill(S1Colors::BG_BUTTON)
            .min_size(b),
        |ui| add_track_menu(ui, actions),
    )
    .response
    .on_hover_text("トラックを追加");

    if s1_toggle_button(ui, "↔", !*narrow_mode, S1Colors::BG_BUTTON_HOVER, b)
        .on_hover_text("Narrow / Normal    Shift+F3")
        .clicked()
    {
        *narrow_mode = !*narrow_mode;
    }
    if s1_toggle_button(ui, "≡", *show_channel_list, S1Colors::ACCENT_BLUE, b)
        .on_hover_text("チャンネル一覧")
        .clicked()
    {
        *show_channel_list = !*show_channel_list;
    }
    if s1_toggle_button(ui, "♪", *show_instruments, S1Colors::ACCENT_BLUE, b)
        .on_hover_text("インストゥルメント")
        .clicked()
    {
        *show_instruments = !*show_instruments;
    }
    if s1_toggle_button(ui, "▣", false, S1Colors::BG_BUTTON_HOVER, b)
        .on_hover_text(command::label("ミキサーシーン", Cmd::Scenes))
        .clicked()
    {
        actions.push(UiAction::Cmd(Cmd::Scenes));
    }

    ui.add_space(6.0);

    if s1_toggle_button(ui, "M", any_muted, S1Colors::MUTE_RED, b)
        .on_hover_text("全 Mute 解除    Ctrl+Shift+M")
        .clicked()
    {
        actions.push(UiAction::ClearAllMutes);
    }
    if s1_toggle_button(ui, "S", any_soloed, S1Colors::SOLO_YELLOW, b)
        .on_hover_text("全 Solo 解除    Ctrl+Shift+S")
        .clicked()
    {
        actions.push(UiAction::ClearAllSolos);
    }
}

/// Fixed-width panel beside the strips with a title row.
fn side_panel(ui: &mut Ui, h: f32, w: f32, salt: &str) -> (Ui, Rect) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    ui.painter()
        .rect_filled(rect, CornerRadius::ZERO, S1Colors::BG_PANEL);
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect.shrink2(Vec2::new(4.0, 4.0)))
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
    (child, rect)
}

fn panel_title(ui: &mut Ui, title: &str) {
    ui.add_space(2.0);
    ui.label(
        RichText::new(title)
            .size(10.0)
            .color(S1Colors::TEXT_SECONDARY),
    );
    ui.add_space(2.0);
}

/// Studio One's channel list: number, color and name of every channel; click selects.
fn draw_channel_list(
    ui: &mut Ui,
    h: f32,
    session: &Session,
    selected: &Selection<TrackId>,
    actions: &mut Vec<UiAction>,
) {
    let (mut panel, _) = side_panel(ui, h, LIST_W, "console_channel_list");
    let ui = &mut panel;
    panel_title(ui, "Channels");
    egui::ScrollArea::vertical()
        .id_salt("console_channel_list_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let rows = session
                .tracks
                .iter()
                .enumerate()
                .map(|(i, t)| (format!("{}", i + 1), t))
                .chain(std::iter::once((String::new(), &session.master)));
            for (number, t) in rows {
                let (r, resp) = ui.allocate_exact_size(
                    Vec2::new(ui.available_width(), LIST_ROW_H),
                    Sense::click(),
                );
                if resp.clicked() {
                    actions.push(UiAction::ClickTrack(t.id));
                }
                // Dot at the right: show / hide the channel
                let hidden = session.is_hidden(t.id);
                let dot = Rect::from_min_max(Pos2::new(r.right() - 16.0, r.top()), r.max);
                let dot_resp = (t.id != 0).then(|| {
                    ui.interact(dot, ui.id().with(("visible", t.id)), Sense::click())
                });
                if dot_resp.as_ref().is_some_and(|d| d.clicked()) {
                    actions.push(UiAction::ToggleTrackHidden(t.id));
                }
                if !ui.is_rect_visible(r) {
                    continue;
                }
                let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
                if selected.contains(&t.id) {
                    p.rect_filled(r, CornerRadius::same(2), S1Colors::BG_STRIP_SELECTED);
                } else if resp.hovered() {
                    p.rect_filled(r, CornerRadius::same(2), S1Colors::BG_SLOT_HOVER);
                }
                p.text(
                    Pos2::new(r.left() + 18.0, r.center().y),
                    Align2::RIGHT_CENTER,
                    number,
                    FontId::proportional(9.5),
                    S1Colors::TEXT_MUTED,
                );
                let color = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
                p.rect_filled(
                    Rect::from_min_size(
                        Pos2::new(r.left() + 23.0, r.top() + 3.0),
                        Vec2::new(3.0, r.height() - 6.0),
                    ),
                    CornerRadius::ZERO,
                    color,
                );
                p.with_clip_rect(Rect::from_min_max(r.min, Pos2::new(dot.left(), r.bottom())))
                    .text(
                        Pos2::new(r.left() + 31.0, r.center().y),
                        Align2::LEFT_CENTER,
                        &t.name,
                        FontId::proportional(10.5),
                        if hidden {
                            S1Colors::TEXT_MUTED
                        } else {
                            S1Colors::TEXT_PRIMARY
                        },
                    );
                if t.id != 0 {
                    if hidden {
                        p.circle_stroke(dot.center(), 3.0, Stroke::new(1.0_f32, S1Colors::TEXT_MUTED));
                    } else {
                        p.circle_filled(dot.center(), 3.0, S1Colors::TEXT_SECONDARY);
                    }
                }
            }
        });
}

/// Studio One's instrument panel: every instrument in the song (power = activate,
/// click = editor, right-click = menu); "+" adds an instrument on a new track.
fn draw_instrument_panel(
    ui: &mut Ui,
    h: f32,
    session: &Session,
    open_editor_ids: &HashSet<InsertId>,
    plugins: &[PluginDescriptor],
    actions: &mut Vec<UiAction>,
) {
    let (mut panel, _) = side_panel(ui, h, INSTRUMENTS_W, "console_instruments");
    let ui = &mut panel;
    rack_header(ui, "Instruments", |ui| {
        if let Some(plugin) = plugin_pick_menu(ui, plugins, PickKind::Instruments) {
            actions.push(UiAction::InsertPluginOnNewTrack(plugin));
            ui.close_menu();
        }
    });
    ui.add_space(2.0);
    egui::ScrollArea::vertical()
        .id_salt("console_instruments_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
            for t in &session.tracks {
                if let Some(ins) = &t.instrument {
                    instrument_slot(
                        ui,
                        t.id,
                        Some(ins),
                        open_editor_ids.contains(&ins.id),
                        plugins,
                        actions,
                    );
                }
            }
        });
}

fn pointer_in(ui: &Ui, rect: Rect) -> bool {
    let visible = rect.intersect(ui.clip_rect());
    ui.ctx()
        .pointer_interact_pos()
        .is_some_and(|p| visible.contains(p))
}

fn take_drop(
    ui: &Ui,
    rect: Rect,
    dragging: &mut Option<PluginDescriptor>,
    allow: bool,
) -> Option<PluginDescriptor> {
    if allow
        && dragging.is_some()
        && pointer_in(ui, rect)
        && ui.input(|i| i.pointer.any_released())
    {
        dragging.take()
    } else {
        None
    }
}

/// Empty console area: right-click adds channels, dropping a plugin creates a channel for it.
fn draw_empty_area(
    ui: &mut Ui,
    h: f32,
    dragging: &mut Option<PluginDescriptor>,
    allow_drop: bool,
    actions: &mut Vec<UiAction>,
) {
    let w = ui.available_width().max(56.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    resp.context_menu(|ui| add_track_menu(ui, actions));

    if let Some(plugin) = take_drop(ui, rect, dragging, allow_drop) {
        actions.push(UiAction::InsertPluginOnNewTrack(plugin));
    } else if allow_drop && dragging.is_some() && pointer_in(ui, rect) {
        let target = Rect::from_min_size(rect.min, Vec2::new(STRIP_W.min(w), h)).shrink(2.0);
        s1_highlight(ui.painter(), target);
        ui.painter().text(
            target.center(),
            Align2::CENTER_CENTER,
            "+",
            FontId::proportional(22.0),
            S1Colors::ACCENT_BLUE,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_channel_strip(
    ui: &mut Ui,
    track: &mut Track,
    number: &str,
    selected: bool,
    meter: MeterLevels,
    peak_hold: (f32, f32),
    cx: &StripCtx<'_>,
    dragging_plugin: &mut Option<PluginDescriptor>,
    renaming_track: &mut Option<TrackId>,
    actions: &mut Vec<UiAction>,
) {
    let is_master = track.kind == TrackKind::Master;
    let has_sends = matches!(track.kind, TrackKind::Audio | TrackKind::Instrument);
    let track_id = track.id;
    let narrow = cx.narrow && !is_master;

    let strip_w = if is_master {
        MAIN_W
    } else if narrow {
        NARROW_W
    } else {
        STRIP_W
    };

    // The strip background is allocated first, so every control drawn on top of it wins the click.
    let (rect, bg_resp) = ui.allocate_exact_size(Vec2::new(strip_w, cx.strip_h), Sense::click());
    if bg_resp.clicked() {
        actions.push(UiAction::ClickTrack(track_id));
    }
    let drop_hover = cx.allow_drop && dragging_plugin.is_some() && pointer_in(ui, rect);
    if let Some(plugin) = take_drop(ui, rect, dragging_plugin, cx.allow_drop) {
        actions.push(UiAction::InsertPlugin { track_id, plugin });
    }
    if !ui.is_rect_visible(rect) {
        return;
    }

    ui.painter().rect_filled(
        rect,
        CornerRadius::ZERO,
        if selected {
            S1Colors::BG_STRIP_SELECTED
        } else {
            S1Colors::BG_STRIP
        },
    );

    let inner = rect.shrink(PAD);
    let fader_h = (inner.height() * 0.36).clamp(96.0, 230.0);
    let bottom_h = BOTTOM_FIXED + fader_h;
    let bottom = Rect::from_min_max(
        Pos2::new(inner.left(), inner.bottom() - bottom_h),
        inner.max,
    );
    let racks = Rect::from_min_max(inner.min, Pos2::new(inner.right(), bottom.top() - 4.0));

    // ---- Racks (Inserts / Sends) ----
    if !narrow && racks.height() > 44.0 {
        let ins_rect = if has_sends {
            Rect::from_min_max(
                racks.min,
                Pos2::new(racks.right(), racks.top() + (racks.height() * 0.58).floor()),
            )
        } else {
            racks
        };

        let mut rack = rack_ui(ui, ins_rect, ("ins_rack", track_id), drop_hover);
        rack_header(&mut rack, "Inserts", |ui| {
            if let Some(plugin) = plugin_pick_menu(ui, cx.plugins, PickKind::Effects) {
                actions.push(UiAction::InsertPlugin { track_id, plugin });
                ui.close_menu();
            }
        });
        egui::ScrollArea::vertical()
            .id_salt(("ins_scroll", track_id))
            .auto_shrink([false, false])
            .show(&mut rack, |ui| {
                let len = track.inserts.len();
                for (idx, ins) in track.inserts.iter().enumerate() {
                    let accent = S1Colors::ACCENT_BLUE;
                    let slot = s1_insert_slot(
                        ui,
                        &ins.plugin.name,
                        ins.enabled,
                        !ins.deactivated,
                        cx.open_editor_ids.contains(&ins.id),
                        accent,
                    );
                    if slot.power_clicked {
                        // A deactivated plugin comes back with the power button
                        actions.push(if ins.deactivated {
                            UiAction::ToggleInsertActive { insert_id: ins.id }
                        } else {
                            UiAction::ToggleInsertBypass { insert_id: ins.id }
                        });
                    }
                    let body = slot.body.on_hover_text(&ins.plugin.name);
                    if body.clicked() {
                        actions.push(UiAction::SelectTrack(track_id));
                        actions.push(UiAction::OpenPluginEditor { insert_id: ins.id });
                    }
                    insert_context_menu(&body, ins, idx, len, actions);
                }
            });

        if has_sends {
            let sends_rect = Rect::from_min_max(
                Pos2::new(racks.left(), ins_rect.bottom() + 2.0),
                racks.max,
            );
            let mut rack = rack_ui(ui, sends_rect, ("sends_rack", track_id), false);
            rack_header(&mut rack, "Sends", |ui| {
                if cx.buses.is_empty() {
                    ui.label(RichText::new("バスなし").color(S1Colors::TEXT_MUTED));
                }
                for (bid, bname, _) in cx.buses {
                    if ui.button(bname).clicked() {
                        actions.push(UiAction::AddSend {
                            track_id,
                            target_bus_id: *bid,
                        });
                        ui.close_menu();
                    }
                }
            });
            egui::ScrollArea::vertical()
                .id_salt(("sends_scroll", track_id))
                .auto_shrink([false, false])
                .show(&mut rack, |ui| {
                    for (s_idx, send) in track.sends.iter_mut().enumerate() {
                        let bname = cx
                            .buses
                            .iter()
                            .find(|(id, _, _)| *id == send.target_bus_id)
                            .map(|(_, n, _)| n.as_str())
                            .unwrap_or("Bus");
                        let r = s1_send_bar(
                            ui,
                            bname,
                            &mut send.level_db,
                            send.enabled,
                            send.pre_fader,
                        );
                        if r.toggle_enabled {
                            send.enabled = !send.enabled;
                        }
                        if r.toggle_pre {
                            send.pre_fader = !send.pre_fader;
                        }
                        if r.remove {
                            actions.push(UiAction::RemoveSend {
                                track_id,
                                send_index: s_idx,
                            });
                        }
                    }
                });
        }
    }

    // ---- Nameplate (anchored to the bottom edge) ----
    let name_rect = Rect::from_min_max(
        Pos2::new(bottom.left(), bottom.bottom() - NAME_H),
        bottom.max,
    );
    draw_nameplate(ui, name_rect, track, selected, cx, renaming_track, actions);

    // ---- I/O, pan, buttons, fader ----
    let flow = Rect::from_min_max(bottom.min, Pos2::new(bottom.right(), name_rect.top() - 2.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(("strip_bottom", track_id))
            .max_rect(flow)
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(flow.expand(1.0).intersect(ui.clip_rect()));
    let ui = &mut child;
    ui.spacing_mut().item_spacing = Vec2::new(2.0, 2.0);
    ui.spacing_mut().interact_size.y = 14.0;
    let w = flow.width();

    draw_io(ui, track, cx, w, actions);

    // Volume (left) and pan (right) readouts
    ui.horizontal(|ui| {
        if s1_db_drag(ui, &mut track.volume_db, -60.0, 10.0, 10.0).changed() {
            actions.push(UiAction::SelectTrack(track_id));
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            ui.label(
                RichText::new(pan_label(track.pan))
                    .size(9.5)
                    .color(S1Colors::TEXT_SECONDARY),
            );
        });
    });

    if s1_pan_bar(ui, &mut track.pan, Vec2::new(w, 10.0)).changed() {
        actions.push(UiAction::SelectTrack(track_id));
    }
    ui.add_space(2.0);

    let bw = ((w - 2.0) * 0.5).floor();
    let b = Vec2::new(bw, BTN_H);
    ui.horizontal(|ui| {
        if s1_toggle_button(ui, "M", track.mute, S1Colors::MUTE_RED, b).clicked() {
            track.mute = !track.mute;
            actions.push(UiAction::SelectTrack(track_id));
        }
        if !is_master && s1_toggle_button(ui, "S", track.solo, S1Colors::SOLO_YELLOW, b).clicked() {
            track.solo = !track.solo;
            actions.push(UiAction::SelectTrack(track_id));
        }
    });
    ui.horizontal(|ui| {
        if has_sends {
            if s1_icon_button(ui, S1Icon::Record, track.arm, S1Colors::ARM_RED, b)
                .on_hover_text("Record")
                .clicked()
            {
                track.arm = !track.arm;
                actions.push(UiAction::SelectTrack(track_id));
            }
            if s1_icon_button(ui, S1Icon::Monitor, track.monitor, S1Colors::MONITOR_BLUE, b)
                .on_hover_text("Monitor (U)")
                .clicked()
            {
                track.monitor = !track.monitor;
                actions.push(UiAction::SelectTrack(track_id));
            }
        } else {
            ui.allocate_space(b);
        }
    });
    ui.add_space(4.0);

    // Fader + meter, centered in the strip
    let show_scale = !narrow;
    let meter_w = if is_master { METER_W_WIDE } else { METER_W };
    let group_w = FADER_W + if show_scale { FADER_SCALE_W } else { 0.0 } + 3.0 + meter_w;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        ui.add_space(((w - group_w) * 0.5).max(0.0).floor());
        let fader = s1_vertical_fader(ui, &mut track.volume_db, fader_h, show_scale);
        if fader.drag_started() || fader.clicked() {
            actions.push(UiAction::SelectTrack(track_id));
        }
        ui.add_space(3.0);
        s1_stereo_meter_with_hold(
            ui,
            meter.peak_l,
            meter.peak_r,
            peak_hold.0,
            peak_hold.1,
            fader_h,
            is_master,
        );
    });

    // Channel number (left) and peak-hold readout (right)
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(number)
                .size(9.0)
                .color(S1Colors::TEXT_MUTED),
        );
        if let Some(badge) = cx.badges.get(&track_id) {
            ui.label(RichText::new(&badge.text).size(9.0).color(if badge.active {
                S1Colors::ACCENT_BLUE
            } else {
                S1Colors::TEXT_MUTED
            }))
            .on_hover_text(&badge.name);
        }
        let peak = peak_hold.0.max(peak_hold.1);
        if peak > 1e-3 {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{:.1}", 20.0 * peak.log10()))
                        .size(9.0)
                        .color(if peak >= 0.98 {
                            S1Colors::METER_RED
                        } else {
                            S1Colors::TEXT_MUTED
                        }),
                );
            });
        }
    });
}

fn rack_ui(ui: &mut Ui, rect: Rect, salt: (&'static str, TrackId), highlight: bool) -> Ui {
    ui.painter()
        .rect_filled(rect, CornerRadius::same(2), S1Colors::BG_DEEP);
    if highlight {
        s1_highlight(ui.painter(), rect);
    }
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(salt)
            .max_rect(rect.shrink(2.0))
            .layout(Layout::top_down(Align::Min)),
    );
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    child.spacing_mut().item_spacing = Vec2::new(0.0, 1.0);
    child.spacing_mut().interact_size.y = 16.0;
    child
}

fn io_menu(ui: &mut Ui, w: f32, label: &str, add_contents: impl FnOnce(&mut Ui)) {
    egui::menu::menu_custom_button(
        ui,
        egui::Button::new(
            RichText::new(label)
                .size(9.5)
                .color(S1Colors::TEXT_PRIMARY),
        )
        .fill(S1Colors::BG_LCD)
        .truncate()
        .min_size(Vec2::new(w, IO_H)),
        add_contents,
    );
}

/// Input selector on top, output selector below (Studio One channel I/O).
/// An instrument channel's input is its instrument.
fn draw_io(ui: &mut Ui, track: &mut Track, cx: &StripCtx<'_>, w: f32, actions: &mut Vec<UiAction>) {
    let track_id = track.id;
    let buses = cx.buses;
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = Vec2::new(2.0, 0.0);

        match track.kind {
            TrackKind::Audio => {
                let label = track.input.label();
                io_menu(ui, w, &label, |ui| {
                    for route in [
                        AudioInputRoute::None,
                        AudioInputRoute::Mono(0),
                        AudioInputRoute::Mono(1),
                        AudioInputRoute::StereoPair(0),
                    ] {
                        if ui.button(route.label()).clicked() {
                            track.input = route;
                            ui.close_menu();
                        }
                    }
                });
            }
            TrackKind::Instrument => {
                ui.allocate_ui(Vec2::new(w, IO_H), |ui| {
                    ui.spacing_mut().interact_size.y = IO_H;
                    let open = track
                        .instrument
                        .as_ref()
                        .is_some_and(|i| cx.open_editor_ids.contains(&i.id));
                    instrument_slot(
                        ui,
                        track_id,
                        track.instrument.as_ref(),
                        open,
                        cx.plugins,
                        actions,
                    );
                });
            }
            _ => {
                ui.allocate_space(Vec2::new(w, IO_H));
            }
        }

        if track.kind == TrackKind::Master {
            s1_field(ui, "Out 1/2", S1Colors::TEXT_SECONDARY, Vec2::new(w, IO_H));
        } else {
            let label = match &track.output {
                TrackOutputRoute::Master => "Main".to_string(),
                TrackOutputRoute::Bus(bid) => buses
                    .iter()
                    .find(|(id, _, _)| id == bid)
                    .map(|(_, n, _)| n.clone())
                    .unwrap_or_else(|| "?".to_string()),
                TrackOutputRoute::None => "None".to_string(),
            };
            io_menu(ui, w, &label, |ui| {
                if ui.button("Main").clicked() {
                    track.output = TrackOutputRoute::Master;
                    ui.close_menu();
                }
                for (bid, bname, _) in buses {
                    if *bid != track_id && ui.button(bname).clicked() {
                        track.output = TrackOutputRoute::Bus(*bid);
                        ui.close_menu();
                    }
                }
                if ui.button("None").clicked() {
                    track.output = TrackOutputRoute::None;
                    ui.close_menu();
                }
            });
        }
    });
}

/// Channel label filled with the channel color. Double-click renames, right-click for color / delete.
fn draw_nameplate(
    ui: &mut Ui,
    rect: Rect,
    track: &mut Track,
    selected: bool,
    cx: &StripCtx<'_>,
    renaming_track: &mut Option<TrackId>,
    actions: &mut Vec<UiAction>,
) {
    let track_id = track.id;
    let is_master = track.kind == TrackKind::Master;
    let color = Color32::from_rgb(track.color[0], track.color[1], track.color[2]);

    if *renaming_track == Some(track_id) {
        let mut child = ui.new_child(
            UiBuilder::new()
                .id_salt(("rename", track_id))
                .max_rect(rect)
                .layout(Layout::top_down(Align::Min)),
        );
        let resp = child.add(
            egui::TextEdit::singleline(&mut track.name)
                .desired_width(rect.width())
                .font(FontId::proportional(10.5)),
        );
        if resp.lost_focus() {
            *renaming_track = None;
        } else if !resp.has_focus() {
            resp.request_focus();
        }
        return;
    }

    let resp = ui.interact(rect, ui.id().with(("nameplate", track_id)), Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter().with_clip_rect(rect.intersect(ui.clip_rect()));
        let fill = if selected {
            color
        } else {
            color.gamma_multiply(0.78)
        };
        p.rect_filled(rect, CornerRadius::same(2), fill);
        if selected {
            p.rect_stroke(
                rect,
                CornerRadius::same(2),
                Stroke::new(1.0_f32, Color32::WHITE),
                StrokeKind::Inside,
            );
        }
        // Centered when it fits, otherwise left-aligned so the start of the name stays readable.
        let fg = text_on(color);
        let galley = p.layout_no_wrap(track.name.clone(), FontId::proportional(10.5), fg);
        let size = galley.size();
        let x = if size.x > rect.width() - 6.0 {
            rect.left() + 3.0
        } else {
            rect.center().x - size.x * 0.5
        };
        p.galley(Pos2::new(x, rect.center().y - size.y * 0.5), galley, fg);
    }

    if resp.double_clicked() && !is_master {
        *renaming_track = Some(track_id);
        actions.push(UiAction::SelectTrack(track_id));
    } else if resp.clicked() {
        actions.push(UiAction::ClickTrack(track_id));
    }

    if resp.secondary_clicked() {
        actions.push(UiAction::SelectTrack(track_id));
    }
    if !is_master {
        let badge = cx.badges.get(&track_id);
        let can_group = cx.selection.items().len() > 1 && cx.selection.contains(&track_id);
        resp.context_menu(|ui| {
            if ui.button("名前を変更").clicked() {
                *renaming_track = Some(track_id);
                ui.close_menu();
            }
            ui.separator();
            if track_color_swatches(ui, &mut track.color) {
                ui.close_menu();
            }
            ui.separator();
            group_menu(ui, badge, can_group, actions);
            if ui.button("非表示").clicked() {
                actions.push(UiAction::HideTracks(track_id));
                ui.close_menu();
            }
            if ui.button("トラックを削除").clicked() {
                actions.push(UiAction::DeleteTrack(track_id));
                ui.close_menu();
            }
        });
    }
}
