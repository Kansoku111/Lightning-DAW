//! Native Windows host window for plugin editors (VST3 `IPlugView`, VST2).
//!
//! Above the plugin sits a strip of tabs, one per plugin of the rack, as in
//! Studio One: a tab's dot turns its plugin on and off, its name shows that
//! plugin in the window, and a right click opens its menu. Each visited tab
//! keeps its own child window until its editor or the rack is closed.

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
    /// Check for a saved default only when the menu actually opens.
    pub default_path: Option<std::path::PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabClick {
    /// Open the effect picker below the plus button (screen pixels).
    Add { x: i32, y: i32 },
    /// Show this plugin in the window
    Show(u64),
    /// Move to the position occupied by `target` within this rack.
    Move { id: u64, target: u64 },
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
    use std::sync::{Arc, Once};
    use windows_sys::Win32::Foundation::{
        COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        BeginPaint, BitBlt, ClientToScreen, CreateCompatibleBitmap, CreateCompatibleDC,
        CreateFontW, CreateSolidBrush, DeleteDC, DeleteObject, DrawTextW, Ellipse, EndPaint, FillRect,
        GetStockObject, GetTextExtentPoint32W, InvalidateRect, RedrawWindow, SelectObject, SetBkMode,
        SetDCBrushColor, SetDCPenColor, SetTextColor, CLEARTYPE_QUALITY, CLIP_DEFAULT_PRECIS,
        DC_BRUSH, DC_PEN, DEFAULT_CHARSET, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE,
        DT_VCENTER, FW_NORMAL, HBRUSH, HFONT, OUT_DEFAULT_PRECIS, PAINTSTRUCT,
        RDW_ALLCHILDREN, RDW_INVALIDATE, SRCCOPY, TRANSPARENT,
    };
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
    use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetCapture, GetFocus, ReleaseCapture, SetCapture, SetFocus, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AdjustWindowRectEx, AppendMenuW, BringWindowToTop, CreatePopupMenu, CreateWindowExW,
        DefWindowProcW, DestroyMenu, DestroyWindow, TrackPopupMenu, MF_GRAYED, MF_SEPARATOR,
        MF_STRING, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, WM_RBUTTONUP,
        GetClientRect, GetParent, GetWindowLongPtrW, IsIconic, LoadCursorW, RegisterClassExW,
        IsChild, SetForegroundWindow, SetWindowLongPtrW, SetWindowPos, SetWindowTextW,
        ShowWindow, CS_HREDRAW, CS_VREDRAW, CW_USEDEFAULT, GWLP_USERDATA, IDC_ARROW,
        SIZE_MINIMIZED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOZORDER, SW_HIDE, SW_RESTORE, SW_SHOW,
        WM_CANCELMODE, WM_CAPTURECHANGED, WM_LBUTTONUP,
        SW_SHOWNA, WM_CLOSE, WM_ERASEBKGND, WM_LBUTTONDOWN, WM_MOUSEMOVE, WM_NCDESTROY, WM_PAINT,
        SWP_NOSIZE, SWP_SHOWWINDOW, WM_SIZE, WNDCLASSEXW, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_EX_APPWINDOW, WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU,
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

    struct TabPress {
        from: usize,
        start_x: i32,
        start_y: i32,
        dragging: bool,
        gap: Option<usize>,
    }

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
        press: Option<TabPress>,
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

    // Match the mixer: the pointer crosses tab centres to choose an
    // insertion gap. The source itself is removed before insertion.
    fn move_press(st: &mut State, lparam: LPARAM) -> bool {
        let Some(p) = &mut st.press else { return false };
        let x = lparam as i16 as i32;
        let y = (lparam >> 16) as i16 as i32;
        let threshold = (4.0 * st.scale).round() as i32;
        let old = (p.dragging, p.gap);
        p.dragging |= (x - p.start_x).abs().max((y - p.start_y).abs()) >= threshold;
        p.gap = None;
        if p.dragging && y >= -threshold && y < st.strip_h + threshold {
            let gap = st.hits.partition_point(|(r, _)| r.left + r.right < 2 * x);
            if gap != p.from && gap != p.from + 1 {
                p.gap = Some(gap);
            }
        }
        old != (p.dragging, p.gap)
    }

    unsafe fn cancel_press(hwnd: HWND, st: &mut State) {
        if st.press.take().is_some() {
            invalidate_strip(hwnd, st);
            // ReleaseCapture can synchronously send WM_CAPTURECHANGED.
            if GetCapture() == hwnd {
                ReleaseCapture();
            }
        }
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
            if let Some(p) = st.press.as_ref().filter(|p| p.dragging) {
                let d = s(2.0).max(1);
                if let Some((r, _)) = st.hits.get(p.from) {
                    fill(&RECT { left: r.left, top: h - d, right: r.right, bottom: h }, ACCENT);
                }
                if let Some(gap) = p.gap {
                    let x = st.hits.get(gap).map_or(st.add.left, |(r, _)| r.left);
                    fill(&RECT { left: x - d, top: s(2.0), right: x, bottom: h }, ACCENT);
                }
            }
            BitBlt(screen, 0, 0, w, h, hdc, 0, 0, SRCCOPY);
            SelectObject(hdc, old_font);
            SelectObject(hdc, old_bmp);
            DeleteObject(bmp);
            DeleteDC(hdc);
        }
        EndPaint(hwnd, &ps);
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
                cancel_press(hwnd, st);
                ShowWindow(hwnd, SW_HIDE);
                0
            }
            WM_SIZE => {
                if wparam as u32 != SIZE_MINIMIZED && !st.view.is_null() {
                    let (w, h) = ((lparam & 0xFFFF) as i32, ((lparam >> 16) & 0xFFFF) as i32);
                    invalidate_strip(hwnd, st);
                    SetWindowPos(
                        st.view,
                        std::ptr::null_mut(),
                        0,
                        st.strip_h,
                        w,
                        (h - st.strip_h).max(0),
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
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
                let moved = move_press(st, lparam);
                let dragging = st.press.as_ref().is_some_and(|p| p.dragging);
                let hover = if dragging { None } else { hit(st, lparam) };
                let add_hover = !dragging && over_add(st, lparam);
                if moved || hover != st.hover || add_hover != st.add_hover {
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
                    super::queue_click(hwnd as isize, TabClick::Add { x: at.x, y: at.y });
                } else if let Some((i, on_dot)) = hit(st, lparam) {
                    if on_dot {
                        super::queue_click(hwnd as isize, TabClick::Power(st.tabs[i].id));
                    } else {
                        // Wait for release so moving an inactive tab never opens it.
                        st.press = Some(TabPress {
                            from: i,
                            start_x: lparam as i16 as i32,
                            start_y: (lparam >> 16) as i16 as i32,
                            dragging: false,
                            gap: None,
                        });
                        SetCapture(hwnd);
                    }
                }
                0
            }
            WM_LBUTTONUP => {
                move_press(st, lparam);
                let Some(p) = st.press.take() else { return 0 };
                let tab = &st.tabs[p.from];
                let click = if let Some(gap) = p.gap {
                    let to = if gap > p.from { gap - 1 } else { gap };
                    Some(TabClick::Move { id: tab.id, target: st.tabs[to].id })
                } else if !p.dragging && tab.loaded && hit(st, lparam) == Some((p.from, false)) {
                    Some(TabClick::Show(tab.id))
                } else {
                    None
                };
                st.hover = hit(st, lparam);
                invalidate_strip(hwnd, st);
                if GetCapture() == hwnd {
                    ReleaseCapture();
                }
                if let Some(click) = click {
                    super::queue_click(hwnd as isize, click);
                }
                0
            }
            WM_CANCELMODE | WM_CAPTURECHANGED | WM_RBUTTONUP if st.press.is_some() => {
                cancel_press(hwnd, st);
                0
            }
            WM_RBUTTONUP => {
                let tab = hit(st, lparam).map(|(i, _)| {
                    let tab = &st.tabs[i];
                    (tab.id, tab.default_path.as_ref().is_some_and(|path| path.is_file()))
                });
                // `st` is not used past here (see `tab_menu`)
                if let Some((id, has_default)) = tab {
                    if let Some(click) = tab_menu(hwnd, id, has_default, lparam) {
                        super::queue_click(hwnd as isize, click);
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
            if let Some(st) = state(top).filter(|s| s.view == hwnd && IsIconic(top) == 0) {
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

    /// Shared only by the child windows of a single rack. Destroy the outer
    /// window last, after every plugin has detached from its own child.
    struct Frame {
        hwnd: isize,
        strip_h: i32,
        closed: Arc<AtomicBool>,
    }

    impl Drop for Frame {
        fn drop(&mut self) {
            unsafe { DestroyWindow(self.hwnd as HWND) };
        }
    }

    pub struct EditorWindow {
        frame: Arc<Frame>,
        pub view: isize,
    }

    impl EditorWindow {
        pub fn create(
            spec: &EditorSpec,
            client_w: i32,
            client_h: i32,
            sibling: Option<&Self>,
        ) -> Result<Arc<Self>, String> {
            let frame = match sibling {
                Some(other) => Arc::clone(&other.frame),
                None => Self::create_frame(spec)?,
            };
            let hwnd = frame.hwnd as HWND;
            let view_class = to_wide(VIEW_CLASS);
            let (w, h) = (client_w.max(MIN_EDITOR_W), client_h.max(MIN_EDITOR_H));
            unsafe {
                // Prepare a new tab hidden. Leave the old view and the frame's
                // size alone until the plugin has attached successfully.
                let view = CreateWindowExW(
                    0,
                    view_class.as_ptr(),
                    std::ptr::null(),
                    WS_CHILD | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                    0,
                    frame.strip_h,
                    w,
                    h,
                    hwnd,
                    std::ptr::null_mut(),
                    GetModuleHandleW(std::ptr::null()),
                    std::ptr::null(),
                );
                if view.is_null() {
                    return Err("CreateWindowExW failed for plugin view".to_string());
                }
                if sibling.is_none() {
                    if let Some(st) = state(hwnd) {
                        st.view = view;
                    }
                    fit_outer(hwnd, w, h + frame.strip_h);
                    ShowWindow(view, SW_SHOWNA);
                    ShowWindow(hwnd, SW_SHOW);
                }
                Ok(Arc::new(Self { frame, view: view as isize }))
            }
        }

        fn create_frame(spec: &EditorSpec) -> Result<Arc<Frame>, String> {
            ensure_class_registered();
            let class_name = to_wide(PLUGIN_WINDOW_CLASS);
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
                    press: None,
                    tracking: false,
                    add: std::mem::zeroed(),
                    add_hover: false,
                });
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(st) as isize);

                Ok(Arc::new(Frame { hwnd: hwnd as isize, strip_h, closed: closed_flag }))
            }
        }

        pub fn hwnd(&self) -> isize {
            self.frame.hwnd
        }

        pub fn has_tabs(&self) -> bool {
            self.frame.strip_h > 0
        }

        pub fn is_closed(&self) -> bool {
            self.frame.closed.load(Ordering::SeqCst)
        }

        pub fn bring_to_front(&self) {
            unsafe {
                let hwnd = self.hwnd() as HWND;
                let cmd = if IsIconic(hwnd) != 0 { SW_RESTORE } else { SW_SHOW };
                ShowWindow(hwnd, cmd);
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);
            }
        }

        /// Swap only the children. A hidden view retains its own size even
        /// when the plugin resizes it while a different tab is selected.
        pub fn show_tab(&self, title: &str) {
            let hwnd = self.hwnd() as HWND;
            let view = self.view as HWND;
            unsafe {
                let Some(st) = state(hwnd) else { return };
                let old = std::mem::replace(&mut st.view, view);
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(view, &mut r);
                let focus = GetFocus();
                if !old.is_null() && (focus == old || IsChild(old, focus) != 0) {
                    SetFocus(hwnd);
                }
                SetWindowTextW(hwnd, to_wide(title).as_ptr());
                fit_outer(hwnd, r.right, r.bottom + self.frame.strip_h);
                SetWindowPos(
                    view, std::ptr::null_mut(), 0, 0, 0, 0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                );
                if !old.is_null() && old != view {
                    ShowWindow(old, SW_HIDE);
                }
                // Don't wait for the plugin's next animation timer for the first paint.
                RedrawWindow(
                    view, std::ptr::null(), std::ptr::null_mut(),
                    RDW_INVALIDATE | RDW_ALLCHILDREN,
                );
            }
        }

        /// Hides or shows the window without taking the focus (F12).
        pub fn set_visible(&self, visible: bool) {
            unsafe {
                ShowWindow(self.hwnd() as HWND, if visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
    }

    impl Drop for EditorWindow {
        fn drop(&mut self) {
            unsafe {
                if let Some(st) = state(self.hwnd() as HWND) {
                    if st.view == self.view as HWND {
                        st.view = std::ptr::null_mut();
                    }
                }
                DestroyWindow(self.view as HWND);
            }
        }
    }

    /// Resize only the requesting child. Its WM_SIZE fits the outer frame
    /// if and only if this is the active tab.
    pub fn resize_editor_view(view: isize, client_w: i32, client_h: i32) -> (i32, i32) {
        let w = client_w.max(MIN_EDITOR_W);
        let h = client_h.max(MIN_EDITOR_H);
        unsafe {
            SetWindowPos(
                view as HWND, std::ptr::null_mut(), 0, 0, w, h,
                SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
            );
        }
        (w, h)
    }

    /// Most frames have no rack changes. Only allocate tab names and paths
    /// when there are changes; compare against the tabs already being shown.
    pub fn update_tabs(hwnd: isize, update: impl FnOnce(&[Tab]) -> Option<Vec<Tab>>) {
        unsafe {
            let Some(st) = state(hwnd as HWND) else {
                return;
            };
            let Some(tabs) = update(&st.tabs) else { return };
            // Keep the last painted hit targets between rapid switches, but
            // never interpret them as a different plugin after a rack edit.
            let reordered = !st.tabs.iter().map(|t| t.id).eq(tabs.iter().map(|t| t.id));
            if reordered {
                st.hits.clear();
                st.hover = None;
            }
            st.tabs = tabs;
            invalidate_strip(hwnd as HWND, st);
            if reordered {
                cancel_press(hwnd as HWND, st);
            }
        }
    }
}

#[cfg(not(windows))]
mod win {
    use super::{EditorSpec, Tab};
    use std::sync::Arc;
    pub struct EditorWindow {
        pub view: isize,
    }
    impl EditorWindow {
        pub fn create(
            _spec: &EditorSpec, _w: i32, _h: i32, _sibling: Option<&Self>,
        ) -> Result<Arc<Self>, String> {
            Err("Native plugin editor window is currently supported on Windows".to_string())
        }
        pub fn hwnd(&self) -> isize { 0 }
        pub fn has_tabs(&self) -> bool { false }
        pub fn bring_to_front(&self) {}
        pub fn show_tab(&self, _title: &str) {}
        pub fn set_visible(&self, _visible: bool) {}
        pub fn is_closed(&self) -> bool { true }
    }
    pub fn resize_editor_view(_view: isize, w: i32, h: i32) -> (i32, i32) {
        (w, h)
    }
    pub fn update_tabs(_hwnd: isize, _update: impl FnOnce(&[Tab]) -> Option<Vec<Tab>>) {}
}

// The native windows and the app run on the same UI thread. Wake the root
// viewport for a click, rather than waiting for its periodic transport repaint.
thread_local! {
    static CLICKS: std::cell::RefCell<Vec<(isize, TabClick)>> = const { std::cell::RefCell::new(Vec::new()) };
    static WAKE: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
}

pub fn set_tab_waker(wake: impl Fn() + 'static) {
    WAKE.set(Some(Box::new(wake)));
}

#[cfg(windows)]
fn queue_click(hwnd: isize, click: TabClick) {
    CLICKS.with_borrow_mut(|clicks| {
        if clicks.len() < 64 {
            clicks.push((hwnd, click));
        }
    });
    WAKE.with_borrow(|wake| {
        if let Some(wake) = wake {
            wake();
        }
    });
}

pub fn take_tab_clicks() -> Vec<(isize, TabClick)> {
    CLICKS.take()
}

pub use win::{resize_editor_view, update_tabs, EditorWindow};
#[cfg(windows)]
pub use win::PLUGIN_WINDOW_CLASS;
