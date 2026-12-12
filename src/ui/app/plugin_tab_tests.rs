//! The plugin tabs' menu and saved defaults, end to end: a real app (no audio
//! device), a real plugin window, the native menu driven by the keyboard.

use super::*;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{VK_DOWN, VK_RETURN, VK_UP};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, IsWindow, PeekMessageW, PostMessageW, SendMessageW, TranslateMessage, MSG,
    PM_REMOVE, WM_CANCELMODE, WM_KEYDOWN, WM_LBUTTONDOWN, WM_RBUTTONUP,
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
            unsafe { SendMessageW(hwnd as HWND, WM_LBUTTONDOWN, 0, point(x)) };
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

#[test]
#[ignore = "needs ValhallaPlate installed; opens its window"]
fn tab_menu_saves_the_default_and_deletes() {
    if std::env::var_os("LIGHTNING_DAW_UI_ONLY").is_none() {
        std::env::set_var("LIGHTNING_DAW_UI_ONLY", "1");
    }
    let dir = std::env::temp_dir().join(format!("ldaw-tab-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cc = eframe::CreationContext::_new_kittest(egui::Context::default());
    let mut app = LightningDawApp::new(&cc);
    app.defaults = PluginDefaults::new(Some(dir.clone()));
    // Plugins load as in the app; the audio engine stays unstarted
    app.ui_only = false;
    let desc = app
        .plugin_cache
        .plugins
        .iter()
        .find(|p| p.name == "ValhallaPlate")
        .cloned()
        .expect("ValhallaPlate in the plugin cache");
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
    let hwnd = app.editor_tabs[&a];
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
    assert_eq!(app.editor_tabs.get(&b), Some(&hwnd));

    // Deleting the shown tab hands the window to its neighbour
    set_mix(&app, b, param, 0.8);
    pick(&mut app, hwnd, b, DELETE);
    assert_eq!(rack(&app, track_id), vec![a]);
    assert!(!app.engine.plugins.lock().contains_key(&b));
    assert!(app.open_editors.contains_key(&a));
    assert_eq!(app.editor_tabs.get(&a), Some(&hwnd));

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
    let hwnd = app.editor_tabs[&a];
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
    assert!(app.editor_tabs.is_empty() && app.open_editors.is_empty());
    assert_eq!(unsafe { IsWindow(hwnd as HWND) }, 0);

    app.retire_all_plugins();
    let _ = std::fs::remove_dir_all(&dir);
}
