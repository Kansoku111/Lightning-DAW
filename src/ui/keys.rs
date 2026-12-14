//! Key presses, read straight from the Windows key messages.
//!
//! egui cannot tell the numpad from the main row, turns Shift+Ins and Ctrl+Shift+X
//! into clipboard events and has no Caps Lock, but the Studio One key scheme gives
//! all of these their own commands. The message hook keeps every press with its
//! modifiers and hands them to the next frame.

use std::sync::Mutex;

#[cfg(windows)]
use crate::vst3_host::editor_window::PLUGIN_WINDOW_CLASS;

pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
#[cfg(windows)]
const VK_F12: u16 = 0x7B;
#[cfg(windows)]
const VK_PRIOR: u16 = 0x21;
#[cfg(windows)]
const VK_NEXT: u16 = 0x22;
/// The 英数 key of Japanese keyboards sits where Caps Lock is
pub const VK_OEM_ATTN: u16 = 0xF0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    /// Windows virtual key code
    pub vk: u16,
    pub mods: Mods,
    /// false: the key was released
    pub down: bool,
    /// The key is held down and repeating
    pub repeat: bool,
    /// The plugin editor the key was pressed in; 0 for the app's own windows
    pub window: isize,
}

/// Presses since the previous frame.
static QUEUE: Mutex<Vec<KeyPress>> = Mutex::new(Vec::new());

/// Takes the key events gathered since the previous call.
pub fn take() -> Vec<KeyPress> {
    std::mem::take(&mut *QUEUE.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Window message hook (winit `with_msg_hook`): notes the keys pressed in the
/// app's own windows and lets every message through. In plugin editors F12 (hide
/// them), Alt+Page Up / Down (their presets) and the transport keys are taken; the
/// transport keys do not reach the plugin, unless it is taking text.
#[cfg(windows)]
pub fn msg_hook(msg: *const std::ffi::c_void) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MSG, WM_KEYDOWN, WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };
    // SAFETY: winit passes a valid MSG pointer for the duration of the call.
    let msg = unsafe { &*(msg as *const MSG) };
    // Scripted UI checks post mouse messages while the real cursor is elsewhere, and
    // Windows then reports "mouse left" after every move, which would end drags.
    if msg.message == windows_sys::Win32::UI::Controls::WM_MOUSELEAVE && scripted() {
        return true;
    }
    let down = matches!(msg.message, WM_KEYDOWN | WM_SYSKEYDOWN);
    if !down && !matches!(msg.message, WM_KEYUP | WM_SYSKEYUP) {
        return false;
    }
    // SAFETY: GetKeyState has no preconditions.
    let held = |vk: i32| unsafe { GetKeyState(vk) } < 0;
    let (root, class) = root_class(msg.hwnd);
    let ours = class == "Window Class";
    let in_plugin = class == PLUGIN_WINDOW_CLASS;
    if !ours && !in_plugin {
        return false;
    }
    let mut press = KeyPress {
        vk: msg.wParam as u16,
        mods: Mods {
            ctrl: held(0x11),
            shift: held(0x10),
            alt: held(0x12),
        },
        down,
        repeat: down && msg.lParam & (1 << 30) != 0,
        window: 0,
    };
    let mut taken = false;
    if in_plugin {
        let preset_key = matches!(press.vk, VK_PRIOR | VK_NEXT) && press.mods.alt;
        // As in Studio One, play and stop work while a plugin window is in front
        taken = transport_key(&press) && !plugin_takes_text(msg.hwnd);
        if press.vk != VK_F12 && !preset_key && !taken {
            return false;
        }
        press.window = root;
    }
    let mut queue = QUEUE.lock().unwrap_or_else(|e| e.into_inner());
    if queue.len() < 256 {
        queue.push(press);
    }
    taken
}

/// Play / stop keys, which a plugin window passes on to the app.
pub fn transport_key(press: &KeyPress) -> bool {
    use crate::ui::command::{lookup, Cmd};
    matches!(lookup(press), Some(Cmd::TogglePlay | Cmd::Play | Cmd::Stop))
}

/// A text field of the plugin has the keyboard: a caret, or a Windows edit control.
#[cfg(windows)]
fn plugin_takes_text(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetClassNameW, GetGUIThreadInfo, GetWindowThreadProcessId, GUITHREADINFO, GUI_CARETBLINKING,
    };
    // SAFETY: the info struct is sized and zeroed; the buffer length matches the buffer.
    unsafe {
        let mut info: GUITHREADINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        if GetGUIThreadInfo(thread, &mut info) == 0 {
            return false;
        }
        if !info.hwndCaret.is_null() || info.flags & GUI_CARETBLINKING != 0 {
            return true;
        }
        let mut name = [0u16; 64];
        let len = GetClassNameW(info.hwndFocus, name.as_mut_ptr(), name.len() as i32);
        is_edit_class(&String::from_utf16_lossy(&name[..len.max(0) as usize]))
    }
}

/// Windows' own text boxes. Plugin views are often named "...Editor", which is not one.
pub fn is_edit_class(class: &str) -> bool {
    let class = class.to_ascii_lowercase();
    class == "edit" || class.starts_with("richedit")
}

/// `LIGHTNING_DAW_UI_ONLY=script`: mouse input comes from a test script.
#[cfg(windows)]
pub fn scripted() -> bool {
    static SCRIPTED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *SCRIPTED.get_or_init(|| {
        std::env::var("LIGHTNING_DAW_UI_ONLY").is_ok_and(|v| v.contains("script"))
    })
}

#[cfg(not(windows))]
pub fn scripted() -> bool {
    false
}

/// Class of the top window: egui windows come from winit, plugin editors do not.
#[cfg(windows)]
fn root_class(hwnd: windows_sys::Win32::Foundation::HWND) -> (isize, String) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetAncestor, GetClassNameW, GA_ROOT};
    let mut name = [0u16; 64];
    // SAFETY: the buffer length passed matches the buffer.
    let (root, len) = unsafe {
        let root = GetAncestor(hwnd, GA_ROOT);
        let len = GetClassNameW(root, name.as_mut_ptr(), name.len() as i32);
        (root as isize, len)
    };
    (root, String::from_utf16_lossy(&name[..len.max(0) as usize]))
}

/// The key that types `c` on the current keyboard layout, and whether it needs Shift.
#[cfg(windows)]
fn key_for_char(c: char) -> Option<(u16, bool)> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW;
    let mut buf = [0u16; 2];
    let unit = c.encode_utf16(&mut buf)[0];
    // SAFETY: VkKeyScanW has no preconditions.
    let r = unsafe { VkKeyScanW(unit) };
    (r != -1).then_some(((r & 0xFF) as u16, r & 0x100 != 0))
}

/// US layout, for builds without the Windows API.
#[cfg(not(windows))]
fn key_for_char(c: char) -> Option<(u16, bool)> {
    Some(match c {
        ',' => (0xBC, false),
        '.' => (0xBE, false),
        '/' => (0xBF, false),
        '+' => (0xBB, true),
        '-' => (0xBD, false),
        '[' => (0xDB, false),
        ']' => (0xDD, false),
        '{' => (0xDB, true),
        '}' => (0xDD, true),
        '#' => (0x33, true),
        _ => return None,
    })
}

/// A key written the way the Studio One key scheme writes it: "Ctrl+Shift+Left Arrow".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Chord {
    pub mods: Mods,
    pub key: ChordKey,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChordKey {
    Vk(u16),
    /// Punctuation: the key it sits on depends on the keyboard layout
    Char(char),
}

impl Chord {
    pub fn parse(text: &str) -> Option<Chord> {
        let mut mods = Mods::default();
        let mut rest = text;
        loop {
            if let Some(r) = rest.strip_prefix("Ctrl+") {
                mods.ctrl = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Shift+") {
                mods.shift = true;
                rest = r;
            } else if let Some(r) = rest.strip_prefix("Alt+") {
                mods.alt = true;
                rest = r;
            } else {
                break;
            }
        }
        let key = match rest {
            "Left Arrow" => ChordKey::Vk(0x25),
            "Up Arrow" => ChordKey::Vk(0x26),
            "Right Arrow" => ChordKey::Vk(0x27),
            "Down Arrow" => ChordKey::Vk(0x28),
            "Page Up" => ChordKey::Vk(0x21),
            "Page Down" => ChordKey::Vk(0x22),
            "End" => ChordKey::Vk(0x23),
            "Home" => ChordKey::Vk(0x24),
            "Ins" => ChordKey::Vk(0x2D),
            "Del" => ChordKey::Vk(0x2E),
            "Backspace" => ChordKey::Vk(VK_BACK),
            "Tab" => ChordKey::Vk(VK_TAB),
            "Enter" | "Return" => ChordKey::Vk(VK_RETURN),
            "Esc" => ChordKey::Vk(VK_ESCAPE),
            "Space" => ChordKey::Vk(0x20),
            "Caps Lock" => ChordKey::Vk(VK_CAPITAL),
            "NumPad*" => ChordKey::Vk(0x6A),
            "NumPad+" => ChordKey::Vk(0x6B),
            "NumPad-" => ChordKey::Vk(0x6D),
            "NumPad." => ChordKey::Vk(0x6E),
            "NumPad/" => ChordKey::Vk(0x6F),
            "Forward" => ChordKey::Vk(0xB0),
            "Rewind" => ChordKey::Vk(0xB1),
            "Stop" => ChordKey::Vk(0xB2),
            "Play Pause" => ChordKey::Vk(0xB3),
            _ => {
                if let Some(n) = rest.strip_prefix("NumPad") {
                    let d: u16 = n.parse().ok().filter(|d| *d <= 9)?;
                    ChordKey::Vk(0x60 + d)
                } else if let Some(n) = rest
                    .strip_prefix('F')
                    .and_then(|n| n.parse::<u16>().ok())
                    .filter(|n| (1..=24).contains(n))
                {
                    ChordKey::Vk(0x6F + n)
                } else {
                    let mut chars = rest.chars();
                    let c = chars.next()?;
                    if chars.next().is_some() {
                        return None;
                    }
                    if c.is_ascii_uppercase() || c.is_ascii_digit() {
                        ChordKey::Vk(c as u16)
                    } else {
                        ChordKey::Char(c)
                    }
                }
            }
        };
        Some(Chord { mods, key })
    }

    pub fn matches(&self, press: &KeyPress) -> bool {
        let m = press.mods;
        if m.ctrl != self.mods.ctrl || m.alt != self.mods.alt {
            return false;
        }
        match self.key {
            ChordKey::Vk(vk) => {
                let same = press.vk == vk || (vk == VK_CAPITAL && press.vk == VK_OEM_ATTN);
                same && m.shift == self.mods.shift
            }
            ChordKey::Char(c) => {
                // "+" also on the key that types it without Shift on US keyboards
                if c == '+' && press.vk == 0xBB && !m.shift && !self.mods.shift {
                    return true;
                }
                key_for_char(c)
                    .is_some_and(|(vk, shift)| press.vk == vk && m.shift == (shift || self.mods.shift))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(vk: u16, ctrl: bool, shift: bool, alt: bool) -> KeyPress {
        KeyPress {
            vk,
            mods: Mods { ctrl, shift, alt },
            down: true,
            repeat: false,
            window: 0,
        }
    }

    #[test]
    fn chords_use_key_scheme_names() {
        let c = Chord::parse("Ctrl+Shift+Left Arrow").unwrap();
        assert!(c.matches(&press(0x25, true, true, false)));
        assert!(!c.matches(&press(0x25, true, false, false)));
        // The numpad and the main row are different keys
        let pad = Chord::parse("NumPad3").unwrap();
        let main = Chord::parse("3").unwrap();
        assert!(pad.matches(&press(0x63, false, false, false)));
        assert!(!main.matches(&press(0x63, false, false, false)));
        assert!(main.matches(&press(0x33, false, false, false)));
        assert!(Chord::parse("Ctrl+NumPad.").unwrap().matches(&press(0x6E, true, false, false)));
        assert!(Chord::parse("F12").unwrap().matches(&press(0x7B, false, false, false)));
        assert!(Chord::parse("Caps Lock").unwrap().matches(&press(VK_OEM_ATTN, false, false, false)));
        assert!(Chord::parse("Ctrl++").is_some());
        assert!(Chord::parse("Nonsense").is_none());
    }

    #[test]
    fn plugin_windows_pass_on_only_play_and_stop() {
        let key = |vk| transport_key(&press(vk, false, false, false));
        // Space, Enter, NumPad0 and the media keys
        for vk in [0x20, VK_RETURN, 0x60, 0xB2, 0xB3] {
            assert!(key(vk), "{vk:#x}");
        }
        // Letters, arrows and F12 stay with the plugin (F12 is taken on its own)
        for vk in [0x52, 0x41, 0x25, 0x7B, VK_TAB] {
            assert!(!key(vk), "{vk:#x}");
        }
        assert!(!transport_key(&press(0x20, true, false, false)));
    }

    #[test]
    fn plugin_views_named_editor_are_not_text_boxes() {
        assert!(is_edit_class("Edit"));
        assert!(is_edit_class("RICHEDIT50W"));
        assert!(!is_edit_class("Velis EQEditor_7ff985ba0cd0"));
        assert!(!is_edit_class("VSTGUI Editor"));
    }
}
