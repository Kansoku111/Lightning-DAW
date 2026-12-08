//! Native Windows HWND host window for embedding VST3 `IPlugView` plugin UIs.

#[cfg(windows)]
mod win {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Once};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{CreateSolidBrush, HBRUSH};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRectEx, CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW,
        LoadCursorW, RegisterClassExW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, IDC_ARROW, SWP_NOMOVE,
        SWP_NOZORDER, SW_HIDE, SW_SHOW, SW_SHOWNA, WM_CLOSE, WM_NCDESTROY, WNDCLASSEXW, WS_CAPTION,
        WS_CLIPCHILDREN, WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
    };

    static REGISTER_ONCE: Once = Once::new();
    pub const PLUGIN_WINDOW_CLASS: &str = "LightningDAW_VST3_PluginWindow";
    pub const MIN_EDITOR_W: i32 = 240;
    pub const MIN_EDITOR_H: i32 = 160;

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_CLOSE => {
                // Do NOT destroy the HWND yet! Hide it and flag the host so
                // `IPlugView::removed()` runs before `DestroyWindow`.
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const AtomicBool;
                if !ptr.is_null() {
                    (*ptr).store(true, Ordering::SeqCst);
                }
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_NCDESTROY => {
                let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const AtomicBool;
                if !ptr.is_null() {
                    (*ptr).store(true, Ordering::SeqCst);
                    let _ = Arc::from_raw(ptr);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    fn ensure_class_registered() {
        REGISTER_ONCE.call_once(|| unsafe {
            let class_name = to_wide(PLUGIN_WINDOW_CLASS);
            let hinstance = GetModuleHandleW(std::ptr::null());
            let bg_brush: HBRUSH = CreateSolidBrush(0x0020_1B18);
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinstance,
                hIcon: std::ptr::null_mut(),
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: bg_brush,
                lpszMenuName: std::ptr::null(),
                lpszClassName: class_name.as_ptr(),
                hIconSm: std::ptr::null_mut(),
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    pub struct EditorWindow {
        pub hwnd: isize,
        pub closed_flag: Arc<AtomicBool>,
        destroyed: bool,
    }

    impl EditorWindow {
        pub fn create(title: &str, client_w: i32, client_h: i32) -> Result<Self, String> {
            ensure_class_registered();
            let class_name = to_wide(PLUGIN_WINDOW_CLASS);
            let title_w = to_wide(title);

            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let ex_style = WS_EX_APPWINDOW;

            let mut rect = RECT {
                left: 0,
                top: 0,
                right: client_w.max(MIN_EDITOR_W),
                bottom: client_h.max(MIN_EDITOR_H),
            };
            unsafe {
                AdjustWindowRectEx(&mut rect, style, 0, ex_style);
                let hinstance = GetModuleHandleW(std::ptr::null());
                let hwnd = CreateWindowExW(
                    ex_style,
                    class_name.as_ptr(),
                    title_w.as_ptr(),
                    style,
                    CW_USEDEFAULT,
                    CW_USEDEFAULT,
                    rect.right - rect.left,
                    rect.bottom - rect.top,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinstance,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    return Err("CreateWindowExW failed for VST3 editor".to_string());
                }

                let closed_flag = Arc::new(AtomicBool::new(false));
                let raw_flag = Arc::into_raw(Arc::clone(&closed_flag)) as isize;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, raw_flag);
                ShowWindow(hwnd, SW_SHOW);

                Ok(Self {
                    hwnd: hwnd as isize,
                    closed_flag,
                    destroyed: false,
                })
            }
        }

        pub fn bring_to_front(&self) {
            if self.hwnd != 0 && !self.destroyed {
                unsafe {
                    ShowWindow(self.hwnd as HWND, SW_SHOW);
                    SetForegroundWindow(self.hwnd as HWND);
                }
            }
        }

        pub fn is_closed(&self) -> bool {
            self.closed_flag.load(Ordering::SeqCst)
        }

        /// Hides or shows the window without taking the focus (F12).
        pub fn set_visible(&self, visible: bool) {
            if self.hwnd != 0 && !self.destroyed {
                unsafe {
                    ShowWindow(self.hwnd as HWND, if visible { SW_SHOWNA } else { SW_HIDE });
                }
            }
        }

        pub fn destroy(&mut self) {
            if self.hwnd != 0 && !self.destroyed {
                self.destroyed = true;
                unsafe {
                    DestroyWindow(self.hwnd as HWND);
                }
            }
            self.hwnd = 0;
        }
    }

    impl Drop for EditorWindow {
        fn drop(&mut self) {
            self.destroy();
        }
    }

    pub fn resize_editor_hwnd(hwnd: isize, client_w: i32, client_h: i32) -> (i32, i32) {
        let w = client_w.max(MIN_EDITOR_W);
        let h = client_h.max(MIN_EDITOR_H);
        if hwnd == 0 {
            return (w, h);
        }
        let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
        let ex_style = WS_EX_APPWINDOW;
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        unsafe {
            AdjustWindowRectEx(&mut rect, style, 0, ex_style);
            SetWindowPos(
                hwnd as HWND,
                std::ptr::null_mut(),
                0,
                0,
                rect.right - rect.left,
                rect.bottom - rect.top,
                SWP_NOMOVE | SWP_NOZORDER,
            );
        }
        (w, h)
    }
}

#[cfg(not(windows))]
mod win {
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    pub struct EditorWindow {
        pub hwnd: isize,
        pub closed_flag: Arc<AtomicBool>,
    }
    impl EditorWindow {
        pub fn create(_title: &str, _w: i32, _h: i32) -> Result<Self, String> {
            Err("Native VST3 editor window is currently supported on Windows".to_string())
        }
        pub fn bring_to_front(&self) {}
        pub fn set_visible(&self, _visible: bool) {}
        pub fn is_closed(&self) -> bool {
            true
        }
        pub fn destroy(&mut self) {}
    }
    pub fn resize_editor_hwnd(_hwnd: isize, w: i32, h: i32) -> (i32, i32) {
        (w, h)
    }
}

pub use win::{resize_editor_hwnd, EditorWindow};
#[cfg(windows)]
pub use win::PLUGIN_WINDOW_CLASS;
