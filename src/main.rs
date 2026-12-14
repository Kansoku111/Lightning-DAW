#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod audio;
mod export;
mod model;
mod theme;
mod ui;
mod update;
mod version;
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

/// Render through DX12 / Vulkan only (on Windows wgpu 24 builds Vulkan in; its DX12 backend is
/// not enabled because wgpu-hal 24 does not compile against the current `windows` crates). The default also allows the GL backend, which would
/// bring back the shared OpenGL driver state that OpenGL plug-ins corrupt.
/// `WGPU_BACKEND` can still override this for debugging.
fn wgpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::wgpu::Backends;
    let mut options = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(create_new) = &mut options.wgpu_setup {
        create_new.instance_descriptor.backends =
            Backends::from_env().unwrap_or(Backends::DX12 | Backends::VULKAN);
    }
    options
}

/// Main window settings. A normal launch ends up maximized (title bar and taskbar stay visible;
/// the app sends the maximize command on its first frame);
/// the inner/min sizes are the size the window returns to when un-maximized.
/// Scripted UI checks stay off the user's screen, never take the focus and are not maximized.
fn main_viewport(scripted: bool) -> egui::ViewportBuilder {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Lightning DAW")
        .with_inner_size([1360.0, 820.0])
        .with_min_inner_size([1024.0, 620.0]);
    if scripted {
        viewport.with_active(false).with_position([-5000.0, 100.0])
    } else {
        // Not `with_maximized`: winit applies that to the still hidden window and Windows then
        // keeps the normal size while reporting it as zoomed. The app maximizes on its first frame.
        viewport
    }
}

fn main() -> eframe::Result<()> {
    if std::env::args().nth(1).as_deref() == Some(vst3_host::scanner::SCAN_CHILD_FLAG) {
        vst3_host::scanner::run_scan_child();
        return Ok(());
    }
    #[cfg(windows)]
    let _com_guard = ComGuard::init_sta();

    let mut viewport = main_viewport(crate::ui::keys::scripted());
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    let native_options = eframe::NativeOptions {
        viewport,
        #[cfg(windows)]
        event_loop_builder: Some(Box::new(|builder| {
            use winit::platform::windows::EventLoopBuilderExtWindows;
            builder.with_msg_hook(crate::ui::keys::msg_hook);
        })),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_options(),
        ..Default::default()
    };

    let (send_update, receive_update) = crossbeam_channel::bounded(1);
    eframe::run_native(
        "Lightning DAW",
        native_options,
        Box::new(move |cc| Ok(Box::new(LightningDawApp::new(cc, send_update)))),
    )?;
    if let Ok(staged) = receive_update.try_recv() {
        let result = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|exe| update::install(&exe, staged));
        if let Err(message) = result {
            rfd::MessageDialog::new()
                .set_title("Lightning DAW のアップデート")
                .set_level(rfd::MessageLevel::Error)
                .set_description(message)
                .show();
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::main_viewport;

    #[test]
    fn normal_launch_is_on_screen_and_maximized_by_the_app() {
        // Maximizing is done by the first frame (see LightningDawApp::update), not the builder
        let vp = main_viewport(false);
        assert_ne!(vp.maximized, Some(true));
        assert!(vp.position.is_none());
        assert!(vp.inner_size.is_some());
        assert!(vp.min_inner_size.is_some());
    }

    #[test]
    fn scripted_launch_is_off_screen_and_not_maximized() {
        let vp = main_viewport(true);
        assert_ne!(vp.maximized, Some(true));
        assert_eq!(vp.active, Some(false));
        assert!(vp.position.is_some());
    }
}
