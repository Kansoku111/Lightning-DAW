//! Native Windows host window for plugin editors (VST3 `IPlugView`, VST2).
//!
//! Above the plugin sits a strip of tabs, one per plugin of the rack, as in
//! Studio One: a tab's dot turns its plugin on and off, its name shows that
//! plugin in the window, and a right click opens its menu.

pub const PICKER_SIZE: [f32; 2] = [260.0, 328.0];

/// What the window is opened as.
pub struct EditorSpec<'a> {
    pub title: &'a str,
    /// Room for the rack's tabs above the plugin
    pub tabs: bool,
    /// Top-left corner on screen; None: where Windows puts new windows
    pub at: Option<(i32, i32)>,
}

impl<'a> EditorSpec<'a> {
    pub fn titled(title: &'a str) -> Self {
        Self {
            title,
            tabs: false,
            at: None,
        }
    }
}

/// One plugin of the rack as its tab shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tab {
    pub id: u64,
    pub name: String,
    /// Not bypassed
    pub on: bool,
    /// Not deactivated (unloaded)
    pub loaded: bool,
    /// The plugin this window shows
    pub current: bool,
    /// A default is saved for the plugin (its menu can reset it)
    pub has_default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabClick {
    /// Open the effect picker below the plus button (screen pixels).
    Add { x: i32, y: i32 },
    /// Show this plugin in the window
    Show(u64),
    /// Its on / off dot
    Power(u64),
    // The tab's menu
    SaveDefault(u64),
    ResetDefault(u64),
    Delete(u64),
}

#[cfg(windows)]
mod win {
    use super::{EditorSpec, Tab, TabClick};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex, Once};
    use windows_sys::Win32::Foundation::{
        COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
        CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
        GetStockObject, GetTextExtentPoint32W, InvalidateRect, RedrawWindow, SelectObject, SetBkMode,
        SetDCBrushColor, SetDCPenColor, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        DC_BRUSH, DC_PEN, DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
        DT_VCENTER, FW_NORMAL, HBRUSH, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT, RDW_ALLCHILDREN,
        RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, SRCCOPY, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRectEx, AppendMenuW, BringWindowToTop, CreatePopupMenu, CreateWindowExW,
        DefWindowProcW, DestroyMenu, DestroyWindow, TrackPopupMenu, MF_GRAYED, MF_SEPARATOR,
        MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_RBUTTONUP,
        GetClientRect, GetParent, GetWindowLongPtrW, IsIconic, LoadCursorW, RegisterClassExW,
        SendMessageW, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
        ShowWindow, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, IDC_ARROW,
        SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
        SW_SHOWNA, WM_CLOSE, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
        WM_SETREDRAW, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, WS_VISIBLE,
    };

    static REGISTER_ONCE: Once = Once::new();
    pub const PLUGIN_WINDOW_CLASS: &str = "LightningDAW_VST3_PluginWindow";
    /// The child the plugin's own window goes in, below the tabs
    const VIEW_CLASS: &str = "LightningDAW_PluginView";
    pub const MIN_EDITOR_W: i32 = 240;
    pub const MIN_EDITOR_H: i32 = 160;
    const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
    const EX_STYLE: u32 = WS_EX_APPWINDOW;

    /// Tab strip height at 100 % scaling
    const STRIP_H: f32 = 26.0;

    const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
        r as u32 | (g as u32) << 8 | (b as u32) << 16
    }
    const STRIP_BG: COLORREF = rgb(35, 38, 44);
    const TAB_BG: COLORREF = rgb(43, 47, 54);
    const TAB_HOVER: COLORREF = rgb(52, 57, 65);
    const TAB_CURRENT: COLORREF = rgb(64, 70, 80);
    const TEXT: COLORREF = rgb(226, 230, 236);
    const TEXT_DIM: COLORREF = rgb(168, 176, 188);
    const TEXT_MUTED: COLORREF = rgb(118, 126, 139);
    const ACCENT: COLORREF = rgb(72, 160, 228);

    /// Clicks on tabs since the app last looked: (window, click)
    static CLICKS: Mutex<Vec<(isize, TabClick)>> = Mutex::new(Vec::new());

    struct State {
        closed: Arc<AtomicBool>,
        view: HWND,
        strip_h: i32,
        scale: f32,
        font: HFONT,
        tabs: Vec<Tab>,
        /// Where each tab and its dot were painted
        hits: Vec<(RECT, RECT)>,
        /// Tab under the mouse, and whether on its dot
        hover: Option<(usize, bool)>,
        tracking: bool,
        add: RECT,
        add_hover: bool,
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    unsafe fn state<'a>(hwnd: HWND) -> Option<&'a mut State> {
        (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State).as_mut()
    }

    fn contains(r: &RECT, x: i32, y: i32) -> bool {
        x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }

    fn over_add(st: &State, lparam: LPARAM) -> bool {
        contains(&st.add, lparam as i16 as i32, (lparam >> 16) as i16 as i32)
    }

    fn hit(st: &State, lparam: LPARAM) -> Option<(usize, bool)> {
        let x = (lparam & 0xFFFF) as i16 as i32;
        let y = ((lparam >> 16) & 0xFFFF) as i16 as i32;
        st.hits
            .iter()
            .position(|(tab, _)| contains(tab, x, y))
            .map(|i| (i, contains(&st.hits[i].1, x, y)))
    }

    unsafe fn invalidate_strip(hwnd: HWND, st: &State) {
        if st.strip_h > 0 {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            r.bottom = st.strip_h;
            InvalidateRect(hwnd, &r, 0);
        }
    }

    /// Tab rectangles for a strip this wide: names at their own width up to a
    /// cap, all narrower together when they do not fit.
    unsafe fn layout(st: &State, hdc: windows_sys::Win32::Graphics::Gdi::HDC, width: i32) -> Vec<(RECT, RECT)> {
        let s = |v: f32| (v * st.scale).round() as i32;
        let (margin, gap, pad_l, dot, dot_gap, pad_r) = (s(4.0), s(2.0), s(7.0), s(8.0), s(6.0), s(10.0));
        let max_w = s(180.0);
        let chrome = pad_l + dot + dot_gap + pad_r;
        let mut widths: Vec<i32> = st
            .tabs
            .iter()
            .map(|t| {
                let text: Vec<u16> = t.name.encode_utf16().collect();
                let mut size = SIZE { cx: 0, cy: 0 };
                GetTextExtentPoint32W(hdc, text.as_ptr(), text.len() as i32, &mut size);
                (size.cx + chrome).min(max_w)
            })
            .collect();
        let room = width - 2 * margin - gap * (widths.len() as i32 - 1).max(0);
        let total: i32 = widths.iter().sum();
        if total > room && !widths.is_empty() {
            // The shown plugin keeps its name; the others share what is left
            let n = widths.len() as i32;
            let min_w = (room / n).clamp(s(30.0), s(44.0));
            let current = st.tabs.iter().position(|t| t.current);
            let (mut rest, mut others) = (room, n);
            if let Some(c) = current {
                widths[c] = widths[c].min(room - (n - 1) * min_w).max(min_w);
                rest -= widths[c];
                others -= 1;
            }
            let each = (rest / others.max(1)).max(min_w);
            for (i, w) in widths.iter_mut().enumerate() {
                if Some(i) != current {
                    *w = (*w).min(each);
                }
            }
        }
        let (top, bottom) = (s(3.0), st.strip_h);
        let mut x = margin;
        widths
            .into_iter()
            .map(|w| {
                let tab = RECT { left: x, top, right: x + w, bottom };
                let power = RECT { left: x, top, right: x + pad_l + dot + dot_gap / 2, bottom };
                x += w + gap;
                (tab, power)
            })
            .collect()
    }

    unsafe fn paint(hwnd: HWND, st: &mut State) {
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let screen = BeginPaint(hwnd, &mut ps);
        let mut client: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut client);
        let (w, h) = (client.right.max(1), st.strip_h);
        if h > 0 {
            let hdc = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old_bmp = SelectObject(hdc, bmp);
            let old_font = SelectObject(hdc, st.font);
            SelectObject(hdc, GetStockObject(DC_BRUSH));
            SelectObject(hdc, GetStockObject(DC_PEN));
            SetBkMode(hdc, TRANSPARENT as i32);
            let fill = |r: &RECT, c: COLORREF| {
                SetDCBrushColor(hdc, c);
                FillRect(hdc, r, GetStockObject(DC_BRUSH) as HBRUSH);
            };
            fill(&RECT { left: 0, top: 0, right: w, bottom: h }, STRIP_BG);
            let s = |v: f32| (v * st.scale).round() as i32;
            let limit = w - s(28.0) - s(2.0);
            st.hits = layout(st, hdc, limit);
            // Keep + reachable even when the minimum tab widths overflow.
            st.hits.retain(|(r, _)| r.right <= limit);
            st.add = std::mem::zeroed();
            if !st.tabs.is_empty() {
                let left = st.hits.last().map_or(s(4.0), |(r, _)| r.right + s(2.0));
                st.add = RECT { left, top: s(3.0), right: left + s(28.0), bottom: h };
                fill(&st.add, if st.add_hover { TAB_HOVER } else { TAB_BG });
                let x = left + s(14.0);
                let y = (st.add.top + h) / 2;
                let (r, d) = (s(5.0), s(1.0));
                let color = if st.add_hover { ACCENT } else { TEXT_DIM };
                fill(&RECT { left: x - r, top: y - d, right: x + r, bottom: y + d }, color);
                fill(&RECT { left: x - d, top: y - r, right: x + d, bottom: y + r }, color);
            }
            for (i, (t, (tab, _))) in st.tabs.iter().zip(&st.hits).enumerate() {
                let hover = st.hover.map(|(at, _)| at) == Some(i);
                let on_dot = st.hover == Some((i, true));
                fill(
                    tab,
                    if t.current {
                        TAB_CURRENT
                    } else if hover && t.loaded {
                        TAB_HOVER
                    } else {
                        TAB_BG
                    },
                );
                // The dot: filled while the plugin plays, a ring when it is off
                let (d, r) = (s(8.0), s(4.0));
                let cx = tab.left + s(7.0) + r;
                let cy = (tab.top + tab.bottom) / 2;
                let lit = t.on && t.loaded;
                SetDCPenColor(hdc, if lit { ACCENT } else if on_dot { TEXT } else { TEXT_MUTED });
                SetDCBrushColor(hdc, if lit { ACCENT } else if t.current { TAB_CURRENT } else { TAB_BG });
                Ellipse(hdc, cx - r, cy - r, cx - r + d, cy - r + d);
                SetTextColor(
                    hdc,
                    if !lit {
                        TEXT_MUTED
                    } else if t.current {
                        TEXT
                    } else {
                        TEXT_DIM
                    },
                );
                let mut text_r = RECT {
                    left: cx + r + s(6.0),
                    top: tab.top,
                    right: tab.right - s(6.0),
                    bottom: tab.bottom,
                };
                let mut text: Vec<u16> = t.name.encode_utf16().collect();
                DrawTextW(
                    hdc,
                    text.as_mut_ptr(),
                    text.len() as i32,
                    &mut text_r,
                    DT_LEFT | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            BitBlt(screen, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
            SelectObject(hdc, old_font);
            SelectObject(hdc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(hdc);
        }
        EndPaint(hwnd, &ps);
    }

    fn push_click(hwnd: HWND, click: TabClick) {
        let mut clicks = CLICKS.lock().unwrap_or_else(|e| e.into_inner());
        if clicks.len() < 64 {
            clicks.push((hwnd as isize, click));
        }
    }

    /// The menu of plugin `id`'s tab, at a point of the window. It runs its own
    /// message loop, which calls back into this window: hold no `State` here.
    unsafe fn tab_menu(
        hwnd: HWND,
        id: u64,
        has_default: bool,
        lparam: LPARAM,
    ) -> Option<TabClick> {
        const SAVE: usize = 1;
        const RESET: usize = 2;
        const DELETE: usize = 3;
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        let item = |flags: u32, command: usize, label: &str| {
            AppendMenuW(menu, flags, command, to_wide(label).as_ptr());
        };
        item(MF_STRING, SAVE, "デフォルトとして保存");
        let reset = if has_default { MF_STRING } else { MF_STRING | MF_GRAYED };
        item(reset, RESET, "デフォルトをリセット");
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        item(MF_STRING, DELETE, "削除");
        let mut at = POINT {
            x: (lparam & 0xFFFF) as i16 as i32,
            y: ((lparam >> 16) & 0xFFFF) as i16 as i32,
        };
        ClientToScreen(hwnd, &mut at);
        SetForegroundWindow(hwnd);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let picked = TrackPopupMenu(menu, flags, at.x, at.y, 0, hwnd, std::ptr::null());
        DestroyMenu(menu);
        match picked as usize {
            SAVE => Some(TabClick::SaveDefault(id)),
            RESET => Some(TabClick::ResetDefault(id)),
            DELETE => Some(TabClick::Delete(id)),
            _ => None,
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let Some(st) = state(hwnd) else {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        };
        match msg {
            WM_CLOSE => {
                // Do NOT destroy the HWND yet! Hide it and flag the host so
                // `IPlugView::removed()` runs before `DestroyWindow`.
                st.closed.store(true, Ordering::SeqCst);
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_SIZE => {
                if wparam as u32 != SIZE_MINIMIZED && !st.view.is_null() {
                    let (w, h) = ((lparam & 0xFFFF) as i32, ((lparam >> 16) & 0xFFFF) as i32);
                    SetWindowPos(
                        st.view,
                        std::ptr::null_mut(),
                        0,
                        st.strip_h,
                        w,
                        (h - st.strip_h).max(0),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                    invalidate_strip(hwnd, st);
                }
                0
            }
            WM_ERASEBKGND => 1,
            WM_PAINT => {
                paint(hwnd, st);
                0
            }
            WM_MOUSEMOVE => {
                if !st.tracking {
                    let mut tme = TRACKMOUSEEVENT {
                        cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    st.tracking = TrackMouseEvent(&mut tme) != 0;
                }
                let hover = hit(st, lparam);
                let add_hover = over_add(st, lparam);
                if hover != st.hover || add_hover != st.add_hover {
                    st.add_hover = add_hover;
                    st.hover = hover;
                    invalidate_strip(hwnd, st);
                }
                0
            }
            WM_MOUSELEAVE => {
                st.tracking = false;
                if st.hover.take().is_some() || st.add_hover {
                    st.add_hover = false;
                    invalidate_strip(hwnd, st);
                }
                0
            }
            WM_LBUTTONDOWN => {
                if over_add(st, lparam) {
                    let mut at = POINT { x: st.add.left, y: st.add.bottom };
                    ClientToScreen(hwnd, &mut at);
                    // The picker has no title bar to drag back on screen.
                    use windows_sys::Win32::Graphics::Gdi::{
                        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
                    };
                    let monitor = MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST);
                    let mut info: MONITORINFO = std::mem::zeroed();
                    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(monitor, &mut info) != 0 {
                        let work = info.rcWork;
                        let [w, h] = super::PICKER_SIZE.map(|v| (v * st.scale).ceil() as i32);
                        at.x = at.x.min(work.right - w).max(work.left);
                        at.y = at.y.min(work.bottom - h).max(work.top);
                    }
                    push_click(hwnd, TabClick::Add { x: at.x, y: at.y });
                } else if let Some((i, on_dot)) = hit(st, lparam) {
                    let tab = &st.tabs[i];
                    let click = if on_dot {
                        Some(TabClick::Power(tab.id))
                    } else if !tab.current && tab.loaded {
                        Some(TabClick::Show(tab.id))
                    } else {
                        None
                    };
                    if let Some(click) = click {
                        push_click(hwnd, click);
                    }
                }
                0
            }
            WM_RBUTTONUP => {
                let tab = hit(st, lparam).map(|(i, _)| (st.tabs[i].id, st.tabs[i].has_default));
                // `st` is not used past here (see `tab_menu`)
                if let Some((id, has_default)) = tab {
                    if let Some(click) = tab_menu(hwnd, id, has_default, lparam) {
                        push_click(hwnd, click);
                    }
                }
                0
            }
            WM_NCDESTROY => {
                let raw = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                let st = Box::from_raw(raw);
                st.closed.store(true, Ordering::SeqCst);
                DeleteObject(st.font);
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    /// The plugin's parent: when a plugin resizes it on its own, the window follows.
    unsafe extern "system" fn view_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_SIZE {
            let top = GetParent(hwnd);
            if let Some(st) = state(top).filter(|_| IsIconic(top) == 0) {
                let (w, h) = ((lparam & 0xFFFF) as i32, ((lparam >> 16) & 0xFFFF) as i32);
                let mut client: RECT = std::mem::zeroed();
                GetClientRect(top, &mut client);
                if client.right != w || client.bottom != h + st.strip_h {
                    fit_outer(top, w, h + st.strip_h);
                }
            }
        }
        DefWindowProcW(hwnd, msg, wparam, lparam)
    }

    fn ensure_class_registered() {
        REGISTER_ONCE.call_once(|| unsafe {
            let hinstance = GetModuleHandleW(std::ptr::null());
            let bg_brush: HBRUSH = CreateSolidBrush(0x0020_1B18);
            for (name, proc_) in [
                (PLUGIN_WINDOW_CLASS, wnd_proc as _),
                (VIEW_CLASS, view_proc as _),
            ] {
                let class_name = to_wide(name);
                let wc = WNDCLASSEXW {
                    cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                    style: CS_HREDRAW | CS_VREDRAW,
                    lpfnWndProc: Some(proc_),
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
            }
        });
    }

    /// Sizes the window so its client area is `w` x `h`.
    unsafe fn fit_outer(hwnd: HWND, w: i32, h: i32) {
        let mut rect = RECT { left: 0, top: 0, right: w, bottom: h };
        AdjustWindowRectEx(&mut rect, STYLE, 0, EX_STYLE);
        SetWindowPos(
            hwnd,
            std::ptr::null_mut(),
            0,
            0,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }

    pub struct EditorWindow {
        pub hwnd: isize,
        /// Where the plugin attaches its own window
        pub view: isize,
        pub closed_flag: Arc<AtomicBool>,
        destroyed: bool,
    }

    impl EditorWindow {
        pub fn create(spec: &EditorSpec, client_w: i32, client_h: i32) -> Result<Self, String> {
            ensure_class_registered();
            let class_name = to_wide(PLUGIN_WINDOW_CLASS);
            let view_class = to_wide(VIEW_CLASS);
            let title_w = to_wide(spec.title);
            let (x, y) = spec.at.unwrap_or((CW_USEDEFAULT, CW_USEDEFAULT));
            unsafe {
                let hinstance = GetModuleHandleW(std::ptr::null());
                let hwnd = CreateWindowExW(
                    EX_STYLE,
                    class_name.as_ptr(),
                    title_w.as_ptr(),
                    STYLE,
                    x,
                    y,
                    MIN_EDITOR_W,
                    MIN_EDITOR_H,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    hinstance,
                    std::ptr::null(),
                );
                if hwnd.is_null() {
                    return Err("CreateWindowExW failed for plugin editor".to_string());
                }
                let scale = GetDpiForWindow(hwnd).max(96) as f32 / 96.0;
                let strip_h = if spec.tabs { (STRIP_H * scale).round() as i32 } else { 0 };
                let face = to_wide("Segoe UI");
                let font = CreateFontW(
                    -(12.0 * scale).round() as i32,
                    0,
                    0,
                    0,
                    FW_NORMAL as i32,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET as u32,
                    OUT_DEFAULT_PRECIS as u32,
                    CLIP_DEFAULT_PRECIS as u32,
                    CLEARTYPE_QUALITY as u32,
                    0,
                    face.as_ptr(),
                );
                let closed_flag = Arc::new(AtomicBool::new(false));
                let st = Box::new(State {
                    closed: Arc::clone(&closed_flag),
                    view: std::ptr::null_mut(),
                    strip_h,
                    scale,
                    font,
                    tabs: Vec::new(),
                    hits: Vec::new(),
                    hover: None,
                    tracking: false,
                    add: std::mem::zeroed(),
                    add_hover: false,
                });
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);

                let (w, h) = (client_w.max(MIN_EDITOR_W), client_h.max(MIN_EDITOR_H));
                let view = CreateWindowExW(
                    0,
                    view_class.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    strip_h,
                    w,
                    h,
                    hwnd,
                    std::ptr::null_mut(),
                    hinstance,
                    std::ptr::null(),
                );
                if view.is_null() {
                    DestroyWindow(hwnd);
                    return Err("CreateWindowExW failed for plugin view".to_string());
                }
                if let Some(st) = state(hwnd) {
                    st.view = view;
                }
                fit_outer(hwnd, w, h + strip_h);
                ShowWindow(hwnd, SW_SHOW);
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);

                Ok(Self {
                    hwnd: hwnd as isize,
                    view: view as isize,
                    closed_flag,
                    destroyed: false,
                })
            }
        }

        pub fn bring_to_front(&self) {
            if self.hwnd != 0 && !self.destroyed {
                unsafe {
                    let hwnd = self.hwnd as HWND;
                    let cmd = if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW };
                    ShowWindow(hwnd, cmd);
                    BringWindowToTop(hwnd);
                    SetForegroundWindow(hwnd);
                }
            }
        }

        pub fn is_closed(&self) -> bool {
            self.closed_flag.load(Ordering::SeqCst)
        }

        /// Takes over the window for another plugin of the rack: its title, and
        /// room for a view of `client_w` x `client_h`.
        pub fn show_as(&self, title: &str, client_w: i32, client_h: i32) {
            if self.hwnd == 0 || self.destroyed {
                return;
            }
            let title_w = to_wide(title);
            unsafe {
                SetWindowTextW(self.hwnd as HWND, title_w.as_ptr());
            }
            resize_editor_hwnd(self.hwnd, client_w, client_h);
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
            self.view = 0;
        }
    }

    impl Drop for EditorWindow {
        fn drop(&mut self) {
            self.destroy();
        }
    }

    /// Makes room for a plugin view of `client_w` x `client_h` (below the tabs).
    pub fn resize_editor_hwnd(hwnd: isize, client_w: i32, client_h: i32) -> (i32, i32) {
        let w = client_w.max(MIN_EDITOR_W);
        let h = client_h.max(MIN_EDITOR_H);
        if hwnd == 0 {
            return (w, h);
        }
        unsafe {
            let strip_h = state(hwnd as HWND).map_or(0, |st| st.strip_h);
            fit_outer(hwnd as HWND, w, h + strip_h);
        }
        (w, h)
    }

    /// Keeps the plugin area's last picture on screen while one plugin is
    /// swapped for another (held), then paints what is there now (released).
    pub fn hold_view(hwnd: isize, held: bool) {
        unsafe {
            let Some(st) = state(hwnd as HWND) else {
                return;
            };
            if st.view.is_null() {
                return;
            }
            SendMessageW(st.view, WM_SETREDRAW, (!held) as usize, 0);
            if !held {
                RedrawWindow(
                    st.view,
                    std::ptr::null(),
                    std::ptr::null_mut(),
                    RDW_ERASE | RDW_FRAME | RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
            }
        }
    }

    /// Shows these tabs in the window; repaints only when they changed.
    pub fn set_tabs(hwnd: isize, tabs: &[Tab]) {
        unsafe {
            let Some(st) = state(hwnd as HWND) else {
                return;
            };
            if st.strip_h == 0 || st.tabs == tabs {
                return;
            }
            st.tabs = tabs.to_vec();
            st.hits.clear();
            if st.hover.is_some_and(|(i, _)| i >= tabs.len()) {
                st.hover = None;
            }
            invalidate_strip(hwnd as HWND, st);
        }
    }

    pub fn take_tab_clicks() -> Vec<(isize, TabClick)> {
        std::mem::take(&mut *CLICKS.lock().unwrap_or_else(|e| e.into_inner()))
    }

}

#[cfg(not(windows))]
mod win {
    use super::{EditorSpec, Tab, TabClick};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    pub struct EditorWindow {
        pub hwnd: isize,
        pub view: isize,
        pub closed_flag: Arc<AtomicBool>,
    }
    impl EditorWindow {
        pub fn create(_spec: &EditorSpec, _w: i32, _h: i32) -> Result<Self, String> {
            Err("Native plugin editor window is currently supported on Windows".to_string())
        }
        pub fn bring_to_front(&self) {}
        pub fn show_as(&self, _title: &str, _w: i32, _h: i32) {}
        pub fn set_visible(&self, _visible: bool) {}
        pub fn is_closed(&self) -> bool {
            true
        }
        pub fn destroy(&mut self) {}
    }
    pub fn resize_editor_hwnd(_hwnd: isize, w: i32, h: i32) -> (i32, i32) {
        (w, h)
    }
    pub fn hold_view(_hwnd: isize, _held: bool) {}
    pub fn set_tabs(_hwnd: isize, _tabs: &[Tab]) {}
    pub fn take_tab_clicks() -> Vec<(isize, TabClick)> {
        Vec::new()
    }
}

pub use win::{hold_view, resize_editor_hwnd, set_tabs, take_tab_clicks, EditorWindow};
#[cfg(windows)]
pub use win::PLUGIN_WINDOW_CLASS;
