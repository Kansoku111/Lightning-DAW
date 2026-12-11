#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod model;
mod theme;
mod ui;
mod vst3_host;

use crate::ui::app::LightningDawApp;

#[cfg(windows)]
struct ComGuard(bool);

#[cfg(windows)]
impl ComGuard {
    fn init_sta() -> Self {
        unsafe {
            use windows_sys::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
            let hr = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32);
            Self(hr >= 0)
        }
    }
}

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                windows_sys::Win32::System::Com::CoUninitialize();
            }
        }
    }
}

fn main() -> eframe::Result<()> {
    if std::env::args().nth(1).as_deref() == Some(vst3_host::scanner::SCAN_CHILD_FLAG) {
        vst3_host::scanner::run_scan_child();
        return Ok(());
    }
    #[cfg(windows)]
    let _com_guard = ComGuard::init_sta();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Lightning DAW")
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([1024.0, 620.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    // Scripted UI checks stay off the user's screen and never take the focus
    if crate::ui::keys::scripted() {
        viewport = viewport.with_active(false).with_position([-5000.0, 100.0]);
    }
    let native_options = eframe::NativeOptions {
        viewport,
        #[cfg(windows)]
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::windows::EventLoopBuilderExtWindows;
            builder.with_msg_hook(crate::ui::keys::msg_hook);
        })),
        ..Default::default()
    };

    eframe::run_native(
        "Lightning DAW",
        native_options,
        Box::new(|cc| {
            Ok(Box::new(LightningDawApp::new(cc)))
        }),
    )
}
