//! Plugins end to end in a real app (no audio device): the tabs' menu and saved
//! defaults, and unsaved settings surviving undo and redo.

use super::*;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_UP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsWindow, PeekMessageW, PostMessageW, SendMessageW, TranslateMessage, MSG,
    PM_REMOVE, WM_CANCELMODE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_RBUTTONUP,
};

const SAVE: &[u16] = &[VK_DOWN, VK_RETURN];
const RESET: &[u16] = &[VK_DOWN, VK_DOWN, VK_RETURN];
const DELETE: &[u16] = &[VK_UP, VK_RETURN];

fn pump() {
    for _ in 0..20 {
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn point(x: i32) -> isize {
    // Inside the tab strip at any scaling
    ((12 << 16) | x) as isize
}

fn click(hwnd: isize, x: i32) {
    unsafe {
        SendMessageW(hwnd as HWND, WM_LBUTTONDOWN, 1, point(x));
        SendMessageW(hwnd as HWND, WM_LBUTTONUP, 0, point(x));
    }
}

#[test]
#[ignore = "needs VocalSilk and Velis EQ; opens their window"]
fn tab_drag_reorders_without_switching_editor() {
    let mut app = start_app();
    let t = fresh(&mut app, TrackKind::Audio);
    let mut ids = Vec::new();
    for name in ["Rust VocalSilk De-Esser", "Rust Velis EQ 16"] {
        let desc = app.plugin_cache.plugins.iter().find(|p| p.name == name).unwrap().clone();
        ids.push(app.insert_plugin_on_track(t, desc).unwrap());
    }
    let (a, b) = (ids[0], ids[1]);
    app.reset_history();
    app.open_plugin_editor(a);
    app.sync_editor_tabs();
    pump();
    let hwnd = app.open_editors[&a].hwnd();
    let view = app.open_editors[&a].view;
    let drag = |app: &mut LightningDawApp, id, dest, cancel| {
        let start = (0..650).step_by(5).find(|&x| {
            click(hwnd, x);
            editor_window::take_tab_clicks() == [(hwnd, TabClick::Show(id))]
        }).unwrap();
        unsafe {
            SendMessageW(hwnd as HWND, WM_LBUTTONDOWN, 1, point(start));
            SendMessageW(hwnd as HWND, WM_MOUSEMOVE, 1, point(dest));
            windows_sys::Win32::Graphics::Gdi::UpdateWindow(hwnd as HWND);
            if cancel {
                SendMessageW(hwnd as HWND, WM_CANCELMODE, 0, 0);
            }
            SendMessageW(hwnd as HWND, WM_LBUTTONUP, 0, point(dest));
        }
        let mut actions = Vec::new();
        app.take_tab_clicks(&mut actions);
        assert_eq!(actions.len(), usize::from(!cancel));
        app.handle_actions(actions);
        step(app);
        app.sync_editor_tabs();
        pump();
    };
    drag(&mut app, b, 5, false);
    assert_eq!(rack(&app, t), [b, a]);
    assert_eq!(app.open_editors[&a].view, view);
    assert!(app.parked_editors.is_empty());
    drag(&mut app, b, 550, true);
    assert_eq!(rack(&app, t), [b, a]);
    drag(&mut app, b, 550, false);
    assert_eq!(rack(&app, t), [a, b]);
    assert_eq!(app.open_editors[&a].view, view);
    undo(&mut app);
    assert_eq!(rack(&app, t), [b, a]);
    redo(&mut app);
    assert_eq!(rack(&app, t), [a, b]);
    app.retire_all_plugins();
}

/// Right-clicks the tab of `id`, picks from its menu with `keys`, and lets the
/// app act on it as a frame would.
fn pick(app: &mut LightningDawApp, hwnd: isize, id: InsertId, keys: &[u16]) {
    app.sync_editor_tabs();
    pump();
    editor_window::take_tab_clicks();
    // The tab's dot is where a left click reports its plugin
    let x = (0..2000)
        .step_by(3)
        .find(|&x| {
            click(hwnd, x);
            editor_window::take_tab_clicks()
                .iter()
                .any(|&(_, c)| c == TabClick::Power(id))
        })
        .expect("the plugin has a tab");
    for &key in keys {
        unsafe { PostMessageW(hwnd as HWND, WM_KEYDOWN, key as usize, 0) };
    }
    // Never leave a menu open if the keys miss it
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(5));
        unsafe { PostMessageW(hwnd as HWND, WM_CANCELMODE, 0, 0) };
    });
    unsafe { SendMessageW(hwnd as HWND, WM_RBUTTONUP, 0, point(x + 12)) };
    let mut actions = Vec::new();
    app.take_tab_clicks(&mut actions);
    app.handle_actions(actions);
    app.history_dirty = true;
    app.commit_history();
    app.sync_editor_tabs();
    pump();
}

#[test]
#[ignore = "needs ValhallaPlate installed; opens its window"]
fn tab_round_trip_keeps_both_views_until_the_rack_closes() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindow, IsWindowVisible, GW_CHILD, WM_CLOSE,
    };
    let (mut app, desc) = start();
    let mut track = app.session.create_track("t", TrackKind::Audio);
    track.inserts.clear();
    let t = track.id;
    app.session.tracks.push(track);
    let a = app.insert_plugin_on_track(t, desc.clone()).unwrap();
    let b = app.insert_plugin_on_track(t, desc).unwrap();
    app.open_plugin_editor(a);
    app.sync_editor_tabs();
    pump();
    let hwnd = app.open_editors[&a].hwnd();
    let view_a = unsafe { GetWindow(hwnd as HWND, GW_CHILD) };
    assert!(unsafe { IsWindowVisible(view_a) } != 0);
    assert!(app.switch_plugin_editor(a, b, hwnd));
    pump();
    assert!(unsafe { IsWindow(view_a) } != 0);
    assert_eq!(unsafe { IsWindowVisible(view_a) }, 0, "first view must be parked");
    let view_b = unsafe { GetWindow(hwnd as HWND, GW_CHILD) };
    assert_ne!(view_a, view_b);
    assert!(unsafe { IsWindowVisible(view_b) } != 0);
    // A resize from a hidden view must not change the other tab's window.
    let size = || unsafe {
        let mut rect = std::mem::zeroed();
        GetClientRect(hwnd as HWND, &mut rect);
        (rect.right, rect.bottom)
    };
    let before = size();
    editor_window::resize_editor_view(view_a as isize, 310, 240);
    assert_eq!(size(), before);
    assert!(app.switch_plugin_editor(b, a, hwnd));
    assert_eq!(size().0, 310);
    pump();
    assert!(unsafe { IsWindowVisible(view_a) } != 0);
    assert_eq!(unsafe { IsWindowVisible(view_b) }, 0);
    app.set_floating_hidden(true);
    assert_eq!(unsafe { IsWindowVisible(view_a) }, 0);
    app.set_floating_hidden(false);
    assert!(unsafe { IsWindowVisible(view_a) } != 0);
    assert_eq!(unsafe { IsWindowVisible(view_b) }, 0);
    // A fast return click can arrive before the first request is drained.
    let tab_x = |id| {
        (0..310).step_by(3).find(|&x| {
            click(hwnd, x);
            editor_window::take_tab_clicks() == [(hwnd, TabClick::Show(id))]
        }).expect("tab name")
    };
    let (x_a, x_b) = (tab_x(a), tab_x(b));
    for _ in 0..4 {
        for x in [x_b, x_a] {
            click(hwnd, x);
        }
    }
    let mut actions = Vec::new();
    app.take_tab_clicks(&mut actions);
    assert!(actions.is_empty());
    assert_eq!(app.open_editors[&a].view, view_a as isize);
    assert_eq!(app.parked_editors[&b].view, view_b as isize);
    unsafe { SendMessageW(hwnd as HWND, WM_CLOSE, 0, 0) };
    app.sync_editor_tabs();
    assert!(app.parked_editors.is_empty() && app.open_editors.is_empty());
    for window in [view_a, view_b, hwnd as HWND] {
        assert_eq!(unsafe { IsWindow(window) }, 0);
    }
}

#[test]
#[ignore = "needs ValhallaPlate and OTT installed; opens their windows"]
fn mixed_event_fx_tabs_and_separate_windows_release_the_right_views() {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    let (mut app, desc) = start();
    let dll = std::path::Path::new(r"C:\Program Files\Vstplugins\OTT_x64.dll");
    let ott = crate::vst3_host::vst2::inspect(dll).unwrap().remove(0);
    let t = fresh(&mut app, TrackKind::Audio);
    let (clip, a) = add_event_fx(&mut app, t, &desc);
    let first = app.open_editors[&a].hwnd();
    act(&mut app, UiAction::InsertEventFx { clip, plugin: ott });
    let b = app.session.find_clip(clip).unwrap().1.fx[1].id;
    assert_eq!(app.open_editors[&b].hwnd(), first);
    let (va, vb) = (app.parked_editors[&a].view, app.open_editors[&b].view);
    for _ in 0..4 {
        for (from, to, view) in [(b, a, va), (a, b, vb)] {
            assert!(app.switch_plugin_editor(from, to, first));
            assert_eq!(app.open_editors[&to].view, view);
            assert_ne!(unsafe { IsWindowVisible(view as HWND) }, 0);
        }
    }
    app.open_plugin_editor(a);
    let second = app.open_editors[&a].hwnd();
    assert_ne!(first, second);
    assert!(app.switch_plugin_editor(b, a, first));
    assert_eq!(unsafe { IsWindow(first as HWND) }, 0);
    assert_ne!(unsafe { IsWindowVisible(second as HWND) }, 0);
    assert!(app.switch_plugin_editor(a, b, second));
    app.retire_all_plugins();
    assert_eq!(unsafe { IsWindow(second as HWND) }, 0);
    assert!(app.open_editors.is_empty() && app.parked_editors.is_empty());
}

#[test]
#[ignore = "needs ValhallaPlate installed; opens its window"]
fn tab_plus_opens_picker_for_its_rack() {
    let (mut app, desc) = start();
    let mut track = app.session.create_track("t", TrackKind::Audio);
    track.inserts.clear();
    let track_id = track.id;
    app.session.tracks.push(track);
    app.handle_actions(vec![UiAction::InsertPlugin { track_id, plugin: desc.clone() }]);
    app.sync_editor_tabs();
    pump();
    let first = rack(&app, track_id)[0];
    let hwnd = app.open_editors[&first].hwnd();
    editor_window::take_tab_clicks();
    let mut actions = Vec::new();
    for x in (0..600).rev().step_by(4) {
        click(hwnd, x);
        app.take_tab_clicks(&mut actions);
        if app.effect_picker.is_some() || !actions.is_empty() {
            break;
        }
    }
    let from = app.effect_picker.take().expect("add button after the last tab").from;
    assert_eq!(from, first);
    actions.push(app.add_to_rack(from, desc).unwrap());
    app.handle_actions(actions);
    app.sync_editor_tabs();
    pump();
    let ids = rack(&app, track_id);
    assert_eq!(ids.len(), 2);
    assert_eq!(app.open_editors[&ids[1]].hwnd(), hwnd);
}

fn plugin(app: &LightningDawApp, id: InsertId) -> Arc<Mutex<PluginInstance>> {
    app.engine.plugins.lock().get(&id).cloned().expect("loaded")
}

fn set_mix(app: &LightningDawApp, id: InsertId, param: u32, value: f32) {
    let inst = plugin(app, id);
    let mut inst = inst.lock();
    inst.queue_param(param, value);
    inst.show_param(param, value);
    // A block carries the change to the processor, whose state is what is saved
    let (mut l, mut r) = ([0.0_f32; 512], [0.0_f32; 512]);
    inst.process_stereo(&mut l, &mut r, &[], 120.0, 0, None);
}

fn mix(app: &LightningDawApp, id: InsertId, param: u32) -> f32 {
    plugin(app, id).lock().param_value(param).unwrap()
}

fn rack(app: &LightningDawApp, track: TrackId) -> Vec<InsertId> {
    app.session.find_track(track).unwrap().inserts.iter().map(|s| s.id).collect()
}

/// The app as it starts, loading plugins but never starting the audio engine,
/// and the plugin the tests put in it.
fn start_app() -> LightningDawApp {
    if std::env::var_os("LIGHTNING_DAW_UI_ONLY").is_none() {
        std::env::set_var("LIGHTNING_DAW_UI_ONLY", "1");
    }
    let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    let mut app = LightningDawApp::new(&cc, bounded(1).0);
    // The user's own defaults stay out of it
    app.defaults = PluginDefaults::new(None);
    app.ui_only = false;
    app
}

fn start() -> (LightningDawApp, PluginDescriptor) {
    let app = start_app();
    let desc = app
        .plugin_cache
        .plugins
        .iter()
        .find(|p| p.name == "ValhallaPlate")
        .cloned()
        .expect("ValhallaPlate in the plugin cache");
    (app, desc)
}

#[test]
#[ignore = "needs ValhallaPlate installed; opens its window"]
fn tab_menu_saves_the_default_and_deletes() {
    let dir = std::env::temp_dir().join(format!("ldaw-tab-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let (mut app, desc) = start();
    app.defaults = PluginDefaults::new(Some(dir.clone()));
    let mut track = app.session.create_track("t", TrackKind::Audio);
    track.inserts.clear();
    let track_id = track.id;
    app.session.tracks.push(track);
    app.reset_history();
    let add = |app: &mut LightningDawApp| {
        app.handle_actions(vec![UiAction::InsertPlugin { track_id, plugin: desc.clone() }]);
        app.history_dirty = true;
        app.commit_history();
        app.sync_editor_tabs();
        pump();
        *rack(app, track_id).last().unwrap()
    };

    let a = add(&mut app);
    let hwnd = app.open_editors[&a].hwnd();
    let param = plugin(&app, a)
        .lock()
        .parameters()
        .into_iter()
        .find(|(_, name)| name == "Mix")
        .expect("a Mix parameter")
        .0;
    let factory = mix(&app, a, param);
    set_mix(&app, a, param, 0.25);
    pick(&mut app, hwnd, a, SAVE);
    assert!(app.defaults.has(&desc), "{}", app.status_message);

    // A newly added one starts from the default, in the plugin and in the song
    let b = add(&mut app);
    assert!((mix(&app, b, param) - 0.25).abs() < 1e-3, "{}", mix(&app, b, param));
    assert!(app.session.all_slots().find(|s| s.id == b).unwrap().state_hex.is_some());
    assert_eq!(app.open_editors[&b].hwnd(), hwnd);

    // Deleting the shown tab hands the window to its neighbour
    set_mix(&app, b, param, 0.8);
    pick(&mut app, hwnd, b, DELETE);
    assert_eq!(rack(&app, track_id), vec![a]);
    assert!(!app.engine.plugins.lock().contains_key(&b));
    assert!(app.open_editors.contains_key(&a));
    assert_eq!(app.open_editors[&a].hwnd(), hwnd);

    // Undo brings it back as it was, not as the default
    app.undo();
    assert!(app.wait_retired_released());
    app.instantiate_all_session_plugins();
    assert_eq!(rack(&app, track_id), vec![a, b]);
    assert!((mix(&app, b, param) - 0.8).abs() < 1e-3, "{}", mix(&app, b, param));

    // Loading a song's plugins uses what the song holds
    app.capture_all_plugin_states();
    app.retire_all_plugins();
    assert!(app.wait_retired_released());
    app.instantiate_all_session_plugins();
    assert!((mix(&app, b, param) - 0.8).abs() < 1e-3, "{}", mix(&app, b, param));

    app.open_plugin_editor(a);
    let hwnd = app.open_editors[&a].hwnd();
    pick(&mut app, hwnd, a, RESET);
    assert!(!app.defaults.has(&desc), "{}", app.status_message);
    let c = add(&mut app);
    assert!((mix(&app, c, param) - factory).abs() < 1e-3);

    // A tab not shown goes without moving the window; the last one closes it
    pick(&mut app, hwnd, a, DELETE);
    assert_eq!(rack(&app, track_id), vec![b, c]);
    assert!(app.open_editors.contains_key(&c));
    pick(&mut app, hwnd, b, DELETE);
    assert_eq!(rack(&app, track_id), vec![c]);
    pick(&mut app, hwnd, c, DELETE);
    assert!(rack(&app, track_id).is_empty());
    assert!(app.parked_editors.is_empty() && app.open_editors.is_empty());
    assert_eq!(unsafe { IsWindow(hwnd as HWND) }, 0);

    app.retire_all_plugins();
    let _ = std::fs::remove_dir_all(&dir);
}

fn settle(app: &mut LightningDawApp) {
    assert!(app.wait_retired_released());
    if app.instantiate_pending {
        app.instantiate_all_session_plugins();
    }
}

/// What a frame does after an edit.
fn step(app: &mut LightningDawApp) {
    app.adopt_event_fx();
    app.engine.sync_session(&app.session);
    app.history_dirty = true;
    app.commit_history();
    settle(app);
}

fn act(app: &mut LightningDawApp, action: UiAction) {
    app.handle_actions(vec![action]);
    step(app);
}

fn undo(app: &mut LightningDawApp) {
    app.undo();
    settle(app);
}

fn redo(app: &mut LightningDawApp) {
    app.redo();
    settle(app);
}

/// An empty song with one track of `kind`.
fn fresh(app: &mut LightningDawApp, kind: TrackKind) -> TrackId {
    app.retire_all_plugins();
    settle(app);
    app.session = Session::new_song();
    let track = app.session.create_track("t", kind);
    let id = track.id;
    app.session.tracks.push(track);
    app.event_fx_ids.clear();
    app.engine.sync_session(&app.session);
    app.reset_history();
    id
}

/// An event on the track with one Event FX.
fn add_event_fx(app: &mut LightningDawApp, track: TrackId, desc: &PluginDescriptor) -> (ClipId, InsertId) {
    let clip = app.session.alloc_clip_id();
    let mut event = Clip::new(clip, "e", ClipContent::Midi { notes: Vec::new() });
    event.length = 4.0;
    app.session.find_track_mut(track).unwrap().clips.push(event);
    act(app, UiAction::InsertEventFx { clip, plugin: desc.clone() });
    let fx = app.session.find_clip(clip).unwrap().1.fx[0].id;
    (clip, fx)
}

fn add_insert(app: &mut LightningDawApp, track: TrackId, desc: &PluginDescriptor) -> InsertId {
    act(app, UiAction::InsertPlugin { track_id: track, plugin: desc.clone() });
    app.session.find_track(track).unwrap().inserts.last().unwrap().id
}

fn instrument_of(app: &LightningDawApp, track: TrackId) -> InsertId {
    app.session.find_track(track).unwrap().instrument.as_ref().unwrap().id
}

/// Notes `what` when the plugin does not have the setting it should.
fn check(failed: &mut Vec<String>, app: &LightningDawApp, what: &str, id: InsertId, param: u32, want: f32) {
    let got = app
        .engine
        .plugins
        .lock()
        .get(&id)
        .cloned()
        .and_then(|i| i.lock().param_value(param));
    if !got.is_some_and(|v| (v - want).abs() < 1e-3) {
        failed.push(format!("{what}: {got:?}, not {want}"));
    }
}

#[test]
#[ignore = "needs ValhallaPlate installed"]
fn unsaved_plugin_settings_survive_undo_and_redo() {
    let (mut app, desc) = start();
    // The same plugin stands in for an instrument: the slot is what matters here
    let synth = PluginDescriptor { category: PluginCategory::Instrument, ..desc.clone() };
    let mut failed = Vec::new();

    let t = fresh(&mut app, TrackKind::Instrument);
    let i = add_insert(&mut app, t, &desc);
    act(&mut app, UiAction::InsertPlugin { track_id: t, plugin: synth.clone() });
    let s = instrument_of(&app, t);
    let (_, e) = add_event_fx(&mut app, t, &desc);
    let param = plugin(&app, i)
        .lock()
        .parameters()
        .into_iter()
        .find(|(_, name)| name == "Mix")
        .expect("a Mix parameter")
        .0;
    set_mix(&app, i, param, 0.2);
    set_mix(&app, s, param, 0.3);
    set_mix(&app, e, param, 0.4);
    act(&mut app, UiAction::DeleteTrack(t));
    assert!(app.session.tracks.is_empty() && app.engine.plugins.lock().is_empty());
    undo(&mut app);
    check(&mut failed, &app, "delete track, undo: insert", i, param, 0.2);
    check(&mut failed, &app, "delete track, undo: instrument", s, param, 0.3);
    check(&mut failed, &app, "delete track, undo: event FX", e, param, 0.4);

    let t = fresh(&mut app, TrackKind::Instrument);
    act(&mut app, UiAction::InsertPlugin { track_id: t, plugin: synth.clone() });
    let old = instrument_of(&app, t);
    set_mix(&app, old, param, 0.3);
    act(&mut app, UiAction::InsertPlugin { track_id: t, plugin: synth.clone() });
    let new = instrument_of(&app, t);
    set_mix(&app, new, param, 0.6);
    undo(&mut app);
    check(&mut failed, &app, "change instrument, undo", old, param, 0.3);
    redo(&mut app);
    check(&mut failed, &app, "change instrument, redo", new, param, 0.6);

    let t = fresh(&mut app, TrackKind::Audio);
    let i = add_insert(&mut app, t, &desc);
    set_mix(&app, i, param, 0.7);
    undo(&mut app);
    redo(&mut app);
    check(&mut failed, &app, "add insert, undo, redo", i, param, 0.7);

    let t = fresh(&mut app, TrackKind::Audio);
    let (clip, e) = add_event_fx(&mut app, t, &desc);
    set_mix(&app, e, param, 0.4);
    app.session.take_clip(clip);
    step(&mut app);
    act(&mut app, UiAction::AddTrack(TrackKind::Audio));
    undo(&mut app);
    undo(&mut app);
    check(&mut failed, &app, "delete event, other edit, undo twice", e, param, 0.4);

    let t = fresh(&mut app, TrackKind::Audio);
    let i = add_insert(&mut app, t, &desc);
    act(&mut app, UiAction::ToggleInsertActive { insert_id: i });
    act(&mut app, UiAction::ToggleInsertActive { insert_id: i });
    set_mix(&app, i, param, 0.9);
    undo(&mut app);
    redo(&mut app);
    check(&mut failed, &app, "activate, undo, redo", i, param, 0.9);

    let t = fresh(&mut app, TrackKind::Audio);
    let (_, e) = add_event_fx(&mut app, t, &desc);
    set_mix(&app, e, param, 0.5);
    app.session.scratch_pads.push(crate::model::scratch::ScratchPad {
        id: 1,
        name: "pad".into(),
        parked: Vec::new(),
    });
    app.show_pad(Some(1));
    settle(&mut app);
    app.show_pad(None);
    settle(&mut app);
    check(&mut failed, &app, "scratch pad and back", e, param, 0.5);

    let t = fresh(&mut app, TrackKind::Audio);
    app.session.scene_recall.inserts = true;
    app.scene_action(crate::ui::SceneAction::Add);
    step(&mut app);
    let i = add_insert(&mut app, t, &desc);
    set_mix(&app, i, param, 0.5);
    app.scene_action(crate::ui::SceneAction::Recall(0));
    step(&mut app);
    assert!(app.session.find_track(t).unwrap().inserts.is_empty());
    undo(&mut app);
    check(&mut failed, &app, "scene recall removes an insert, undo", i, param, 0.5);

    // The deleted event's plugin is still loaded, until the recall unloads it
    let t = fresh(&mut app, TrackKind::Audio);
    let (clip, e) = add_event_fx(&mut app, t, &desc);
    app.scene_action(crate::ui::SceneAction::Add);
    step(&mut app);
    set_mix(&app, e, param, 0.4);
    app.session.take_clip(clip);
    step(&mut app);
    app.scene_action(crate::ui::SceneAction::Recall(0));
    step(&mut app);
    undo(&mut app);
    undo(&mut app);
    check(&mut failed, &app, "delete event, scene recall, undo", e, param, 0.4);

    app.retire_all_plugins();
    assert!(failed.is_empty(), "{failed:#?}");
}
