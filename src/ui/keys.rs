//! egui reports numpad keys as the main-row keys ("0" and NumPad0 are both `Num0`),
//! but the Studio One key scheme gives them different commands. The numpad presses
//! are read from the Windows key messages and handed to the next frame.

use std::sync::atomic::{AtomicU32, Ordering};

/// Numpad keys pressed since the last frame, one bit per key (VK_NUMPAD0 = bit 0).
static PRESSED: AtomicU32 = AtomicU32::new(0);

pub const PAD_ADD: u32 = 11;
pub const PAD_SUBTRACT: u32 = 13;
pub const PAD_DECIMAL: u32 = 14;
pub const PAD_DIVIDE: u32 = 15;

/// Window message hook (winit `with_msg_hook`): notes numpad key presses and lets
/// every message through.
#[cfg(windows)]
pub fn msg_hook(msg: *const std::ffi::c_void) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, WM_KEYDOWN, WM_SYSKEYDOWN};
    // SAFETY: winit passes a valid MSG pointer for the duration of the call.
    let msg = unsafe { &*(msg as *const MSG) };
    if msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN {
        let vk = msg.wParam as u32;
        if (0x60..=0x6F).contains(&vk) {
            PRESSED.fetch_or(1 << (vk - 0x60), Ordering::AcqRel);
        }
    }
    false
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Numpad(u32);

impl Numpad {
    /// Takes the numpad presses gathered since the previous call.
    pub fn take() -> Self {
        Self(PRESSED.swap(0, Ordering::AcqRel))
    }

    /// `key`: a digit 0-9 or one of the `PAD_*` constants.
    pub fn pressed(self, key: u32) -> bool {
        self.0 & (1 << key) != 0
    }
}
