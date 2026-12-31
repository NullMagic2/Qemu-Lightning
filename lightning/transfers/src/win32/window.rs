//! Module: lightning.transfers.win32.window
//! Purpose: Safe Rust wrappers for Win32 HWND, message loop, window queries, and input synthesis.
//! Created: 2026-12-24
//! Architecture: Encapsulates WndProc trampoline, EnumWindows closure bridge, and SendInput ABI.

#![allow(dead_code)]

use super::{ffi, shell::DropGuard, wide, Hwnd};
use std::{io, mem, path::PathBuf, ptr};

pub use ffi::{Point, Rect};

pub const WM_DESTROY: u32 = 2;
pub const WM_CLOSE: u32 = 0x10;
pub const WM_COMMAND: u32 = 0x111;
pub const WM_TIMER: u32 = 0x113;
pub const WM_DROPFILES: u32 = 0x233;
pub const WM_CLIPBOARDUPDATE: u32 = 0x031D;

pub const WS_OVERLAPPEDWINDOW: u32 = 0x00cf_0000;
pub const WS_VISIBLE: u32 = 0x1000_0000;
pub const WS_CHILD: u32 = 0x4000_0000;
pub const WS_POPUP: u32 = 0x8000_0000;
pub const SS_NOTIFY: u32 = 0x0100;

pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
pub const WS_EX_LAYERED: u32 = 0x0008_0000;
pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;

pub const CW_USEDEFAULT: i32 = i32::MIN;
pub const SW_HIDE: i32 = 0;
pub const SW_SHOWNORMAL: i32 = 1;
pub const SW_SHOWNOACTIVATE: i32 = 4;
pub const SW_SHOW: i32 = 5;
pub const COLOR_WINDOW: usize = 5;
pub const IDC_ARROW: usize = 32512;
pub const GA_ROOT: u32 = 2;
pub const LWA_ALPHA: u32 = 2;
pub const SWP_NOACTIVATE: u32 = 0x0010;
pub const GWLP_USERDATA: i32 = -21;

pub const SM_CXSCREEN: i32 = 0;
pub const SM_CYSCREEN: i32 = 1;
pub const VK_LBUTTON: i32 = 1;

pub const MB_OK: u32 = 0;
pub const MB_OKCANCEL: u32 = 1;
pub const MB_ICONERROR: u32 = 0x10;
pub const MB_ICONINFORMATION: u32 = 0x40;
pub const IDOK: i32 = 1;

/// Safe Rust callback trait installed on a managed Win32 window via `GWLP_USERDATA`.
pub trait WindowHandler {
    fn on_drop_files(&mut self, _paths: Vec<PathBuf>) {}
    fn on_clipboard_update(&mut self) {}
    fn on_timer(&mut self, _timer_id: usize) {}
    fn on_command(&mut self, _command_id: usize, _control: Hwnd) {}
    fn on_custom_message(&mut self, _window: Hwnd, _message: u32, _wparam: usize, _lparam: isize) -> bool {
        false
    }
    fn on_destroy(&mut self, _window: Hwnd) {}
}

unsafe extern "system" fn handler_wnd_proc<H: WindowHandler>(
    window: ffi::Handle,
    message: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    let hwnd = Hwnd::from_raw(window);
    let pointer = ffi::GetWindowLongPtrW(window, GWLP_USERDATA) as *mut H;
    match message {
        WM_DROPFILES if !pointer.is_null() => {
            if let Some(guard) = DropGuard::from_raw(wparam as ffi::Handle) {
                let paths = guard.as_ref().collect_paths();
                (*pointer).on_drop_files(paths);
            }
            0
        }
        WM_CLIPBOARDUPDATE if !pointer.is_null() => {
            (*pointer).on_clipboard_update();
            0
        }
        WM_TIMER if !pointer.is_null() => {
            (*pointer).on_timer(wparam);
            0
        }
        WM_COMMAND if !pointer.is_null() => {
            (*pointer).on_command(wparam, Hwnd::from_raw(lparam as ffi::Handle));
            0
        }
        WM_DESTROY => {
            if !pointer.is_null() {
                (*pointer).on_destroy(hwnd);
                ffi::SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                drop(Box::from_raw(pointer));
            }
            ffi::PostQuitMessage(0);
            0
        }
        other if !pointer.is_null() && (*pointer).on_custom_message(hwnd, other, wparam, lparam) => 0,
        _ => ffi::DefWindowProcW(window, message, wparam, lparam),
    }
}

/// Simple window class with default processing and `WM_DESTROY -> PostQuitMessage(0)`.
pub struct EmptyHandler;
impl WindowHandler for EmptyHandler {}

/// RAII wrapper for a Win32 `HWND` destroyed via `DestroyWindow` on Drop.
pub struct OwnedWindow {
    hwnd: Hwnd,
}

impl OwnedWindow {
    pub fn create_popup(
        ex_style: u32,
        class: &str,
        title: &str,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
    ) -> io::Result<Self> {
        let class_w = wide(class);
        let title_w = wide(title);
        let raw = unsafe {
            ffi::CreateWindowExW(
                ex_style,
                class_w.as_ptr(),
                title_w.as_ptr(),
                style,
                x,
                y,
                width,
                height,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            hwnd: Hwnd::from_raw(raw),
        })
    }

    pub fn create_message_only(class: &str) -> io::Result<Self> {
        let class_w = wide(class);
        let raw = unsafe {
            ffi::CreateWindowExW(
                0,
                class_w.as_ptr(),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                ffi::HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            hwnd: Hwnd::from_raw(raw),
        })
    }

    pub fn hwnd(&self) -> Hwnd {
        self.hwnd
    }
}

impl Drop for OwnedWindow {
    fn drop(&mut self) {
        if !self.hwnd.is_null() {
            unsafe {
                ffi::DestroyWindow(self.hwnd.as_raw());
            }
        }
    }
}

pub fn register_class<H: WindowHandler>(class_name: &str, with_arrow_cursor: bool) -> io::Result<()> {
    let instance = unsafe { ffi::GetModuleHandleW(ptr::null()) };
    let name_w = wide(class_name);
    let cursor = if with_arrow_cursor {
        unsafe { ffi::LoadCursorW(ptr::null_mut(), IDC_ARROW as *const u16) }
    } else {
        ptr::null_mut()
    };
    let class = ffi::WindowClassW {
        style: 0,
        procedure: Some(handler_wnd_proc::<H>),
        class_extra: 0,
        window_extra: 0,
        instance,
        icon: ptr::null_mut(),
        cursor,
        background: (COLOR_WINDOW + 1) as ffi::Handle,
        menu: ptr::null(),
        name: name_w.as_ptr(),
    };
    if unsafe { ffi::RegisterClassW(&class) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub fn create_window(
    ex_style: u32,
    class_name: &str,
    title: &str,
    style: u32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: Hwnd,
    menu_id: usize,
) -> io::Result<Hwnd> {
    let instance = unsafe { ffi::GetModuleHandleW(ptr::null()) };
    let class_w = wide(class_name);
    let title_w = wide(title);
    let raw = unsafe {
        ffi::CreateWindowExW(
            ex_style,
            class_w.as_ptr(),
            title_w.as_ptr(),
            style,
            x,
            y,
            width,
            height,
            parent.as_raw(),
            menu_id as ffi::Handle,
            instance,
            ptr::null_mut(),
        )
    };
    if raw.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(Hwnd::from_raw(raw))
}

/// Install a boxed `WindowHandler` into `window`'s `GWLP_USERDATA` slot.
/// Ownership transfers to `handler_wnd_proc::<H>`, which drops it on `WM_DESTROY`.
pub fn attach_handler<H: WindowHandler>(window: Hwnd, handler: Box<H>) {
    unsafe {
        ffi::SetWindowLongPtrW(window.as_raw(), GWLP_USERDATA, Box::into_raw(handler) as isize);
    }
}

pub fn run_message_loop() {
    let mut message: ffi::Msg = unsafe { mem::zeroed() };
    loop {
        let result = unsafe { ffi::GetMessageW(&mut message, ptr::null_mut(), 0, 0) };
        if result <= 0 {
            break;
        }
        unsafe {
            ffi::TranslateMessage(&message);
            ffi::DispatchMessageW(&message);
        }
    }
}

pub fn pump_pending_messages() -> bool {
    let mut message: ffi::Msg = unsafe { mem::zeroed() };
    let mut pumped = false;
    while unsafe { ffi::PeekMessageW(&mut message, ptr::null_mut(), 0, 0, 1) } != 0 {
        pumped = true;
        unsafe {
            ffi::TranslateMessage(&message);
            ffi::DispatchMessageW(&message);
        }
    }
    pumped
}

pub fn message_box(title: &str, text: &str, flags: u32) -> i32 {
    let title_w = wide(title);
    let text_w = wide(text);
    unsafe { ffi::MessageBoxW(ptr::null_mut(), text_w.as_ptr(), title_w.as_ptr(), flags) }
}

pub fn set_window_text(window: Hwnd, text: &str) {
    let text_w = wide(text);
    unsafe {
        ffi::SetWindowTextW(window.as_raw(), text_w.as_ptr());
    }
}

pub fn post_message(window: Hwnd, message: u32, wparam: usize, lparam: isize) -> io::Result<()> {
    if unsafe { ffi::PostMessageW(window.as_raw(), message, wparam, lparam) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn show_window(window: Hwnd, command: i32) {
    unsafe {
        ffi::ShowWindow(window.as_raw(), command);
    }
}

pub fn update_window(window: Hwnd) {
    unsafe {
        ffi::UpdateWindow(window.as_raw());
    }
}

pub fn set_timer(window: Hwnd, id: usize, milliseconds: u32) -> io::Result<()> {
    if unsafe { ffi::SetTimer(window.as_raw(), id, milliseconds, ptr::null_mut()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn add_clipboard_format_listener(window: Hwnd) -> io::Result<()> {
    if unsafe { ffi::AddClipboardFormatListener(window.as_raw()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

pub fn remove_clipboard_format_listener(window: Hwnd) {
    unsafe {
        ffi::RemoveClipboardFormatListener(window.as_raw());
    }
}

pub fn set_layered_alpha(window: Hwnd, alpha: u8) {
    unsafe {
        ffi::SetLayeredWindowAttributes(window.as_raw(), 0, alpha, LWA_ALPHA);
    }
}

pub fn set_window_pos(
    window: Hwnd,
    topmost: bool,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    flags: u32,
) {
    let after = if topmost {
        ffi::HWND_TOPMOST
    } else {
        ptr::null_mut()
    };
    unsafe {
        ffi::SetWindowPos(window.as_raw(), after, x, y, width, height, flags);
    }
}

pub fn find_window(class: &str) -> Option<Hwnd> {
    let class_w = wide(class);
    let raw = unsafe { ffi::FindWindowW(class_w.as_ptr(), ptr::null()) };
    (!raw.is_null()).then(|| Hwnd::from_raw(raw))
}

pub fn find_window_ex(parent: Hwnd, class: &str) -> Option<Hwnd> {
    let class_w = wide(class);
    let raw = unsafe {
        ffi::FindWindowExW(parent.as_raw(), ptr::null_mut(), class_w.as_ptr(), ptr::null())
    };
    (!raw.is_null()).then(|| Hwnd::from_raw(raw))
}

pub fn is_tool_window(window: Hwnd) -> bool {
    unsafe { ffi::GetWindowLongPtrW(window.as_raw(), -20) as u32 & 0x80 != 0 }
}

pub fn window_style(window: Hwnd) -> u32 {
    unsafe { ffi::GetWindowLongPtrW(window.as_raw(), -16) as u32 }
}

pub fn thread_id(window: Hwnd) -> u32 {
    unsafe { ffi::GetWindowThreadProcessId(window.as_raw(), ptr::null_mut()) }
}

/// DWM reports the visible window bounds (excluding invisible Windows 10/11 drop-shadow margins).
pub fn extended_frame_bounds(window: Hwnd) -> Option<Rect> {
    const DWMWA_EXTENDED_FRAME_BOUNDS: u32 = 9;
    let mut bounds = Rect::default();
    let hr = unsafe {
        ffi::DwmGetWindowAttribute(
            window.as_raw(),
            DWMWA_EXTENDED_FRAME_BOUNDS,
            ptr::addr_of_mut!(bounds).cast(),
            mem::size_of::<Rect>() as u32,
        )
    };
    (hr >= 0 && bounds.right > bounds.left && bounds.bottom > bounds.top).then_some(bounds)
}

pub fn window_dpi(window: Hwnd) -> u32 {
    let dpi = unsafe { ffi::GetDpiForWindow(window.as_raw()) };
    if dpi >= 96 { dpi } else { 96 }
}

/// DWM reports the caption buttons in window-relative coordinates. A WinUI
/// client can extend under these even when PW_CLIENTONLY was requested.
pub fn caption_bounds(window: Hwnd) -> Option<Rect> {
    const DWMWA_CAPTION_BUTTON_BOUNDS: u32 = 5;
    let mut bounds = Rect::default();
    let hr = unsafe { ffi::DwmGetWindowAttribute(window.as_raw(), DWMWA_CAPTION_BUTTON_BOUNDS,
        ptr::addr_of_mut!(bounds).cast(), mem::size_of::<Rect>() as u32) };
    (hr >= 0 && bounds.right > bounds.left && bounds.bottom > bounds.top).then_some(bounds)
}

/// An extended client can cover the caption even when DWM has no bounds.
pub fn caption_metrics(window: Hwnd) -> (i32, i32) {
    const SM_CYCAPTION: i32 = 4;
    const SM_CYSIZEFRAME: i32 = 33;
    const SM_CXPADDEDBORDER: i32 = 92;
    let dpi = unsafe { ffi::GetDpiForWindow(window.as_raw()) };
    let metric = |index| unsafe { ffi::GetSystemMetricsForDpi(index, dpi) };
    (metric(SM_CYSIZEFRAME) + metric(SM_CXPADDEDBORDER), metric(SM_CYCAPTION))
}

pub fn window_thread_process_id(window: Hwnd) -> Option<u32> {
    let mut pid = 0u32;
    if unsafe { ffi::GetWindowThreadProcessId(window.as_raw(), &mut pid) } == 0 {
        None
    } else {
        Some(pid)
    }
}

pub fn window_text(window: Hwnd) -> Option<String> {
    let mut buf = [0u16; 256];
    let len = unsafe { ffi::GetWindowTextW(window.as_raw(), buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        None
    } else {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

pub fn window_class_name(window: Hwnd) -> Option<String> {
    let mut buf = [0u16; 64];
    let len = unsafe { ffi::GetClassNameW(window.as_raw(), buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        None
    } else {
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

pub fn window_rect(window: Hwnd) -> Option<Rect> {
    let mut rect = Rect::default();
    if unsafe { ffi::GetWindowRect(window.as_raw(), &mut rect) } != 0 {
        Some(rect)
    } else {
        None
    }
}

pub fn client_rect(window: Hwnd) -> Option<Rect> {
    let mut rect = Rect::default();
    if unsafe { ffi::GetClientRect(window.as_raw(), &mut rect) } != 0 {
        Some(rect)
    } else {
        None
    }
}

pub fn client_to_screen(window: Hwnd, mut point: Point) -> Option<Point> {
    if unsafe { ffi::ClientToScreen(window.as_raw(), &mut point) } != 0 {
        Some(point)
    } else {
        None
    }
}

pub fn shell_window() -> Option<Hwnd> {
    let raw = unsafe { ffi::GetShellWindow() };
    (!raw.is_null()).then(|| Hwnd::from_raw(raw))
}

pub fn desktop_window() -> Hwnd {
    Hwnd::from_raw(unsafe { ffi::GetDesktopWindow() })
}

pub fn foreground_window() -> Hwnd {
    Hwnd::from_raw(unsafe { ffi::GetForegroundWindow() })
}

pub fn set_foreground_window(window: Hwnd) {
    unsafe {
        ffi::SetForegroundWindow(window.as_raw());
    }
}

pub fn owner(window: Hwnd) -> Hwnd {
    const GW_OWNER: u32 = 4;
    Hwnd::from_raw(unsafe { ffi::GetWindow(window.as_raw(), GW_OWNER) })
}

pub fn ancestor(window: Hwnd, flag: u32) -> Hwnd {
    Hwnd::from_raw(unsafe { ffi::GetAncestor(window.as_raw(), flag) })
}

pub fn is_child(parent: Hwnd, child: Hwnd) -> bool {
    unsafe { ffi::IsChild(parent.as_raw(), child.as_raw()) != 0 }
}

pub fn is_window_visible(window: Hwnd) -> bool {
    unsafe { ffi::IsWindowVisible(window.as_raw()) != 0 }
}

pub fn is_zoomed(window: Hwnd) -> bool {
    unsafe { ffi::IsZoomed(window.as_raw()) != 0 }
}

pub fn is_iconic(window: Hwnd) -> bool {
    unsafe { ffi::IsIconic(window.as_raw()) != 0 }
}

pub fn is_hung_app_window(window: Hwnd) -> bool {
    unsafe { ffi::IsHungAppWindow(window.as_raw()) != 0 }
}

pub fn work_area(window: Hwnd) -> Option<Rect> {
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    let monitor = unsafe { ffi::MonitorFromWindow(window.as_raw(), MONITOR_DEFAULTTONEAREST) };
    let mut info = ffi::MonitorInfo {
        size: mem::size_of::<ffi::MonitorInfo>() as u32,
        ..Default::default()
    };
    (unsafe { ffi::GetMonitorInfoW(monitor, &mut info) } != 0).then_some(info.work)
}

pub fn window_from_point(point: Point) -> Option<Hwnd> {
    let raw = unsafe { ffi::WindowFromPoint(point) };
    (!raw.is_null()).then(|| Hwnd::from_raw(raw))
}

pub fn cursor_pos() -> Option<Point> {
    let mut point = Point::default();
    if unsafe { ffi::GetCursorPos(&mut point) } != 0 {
        Some(point)
    } else {
        None
    }
}

pub fn set_cursor_pos(x: i32, y: i32) {
    unsafe {
        ffi::SetCursorPos(x, y);
    }
}

pub fn system_metrics(index: i32) -> i32 {
    unsafe { ffi::GetSystemMetrics(index) }
}

pub fn is_key_down(virtual_key: i32) -> bool {
    unsafe { ffi::GetAsyncKeyState(virtual_key) < 0 }
}

pub fn set_thread_dpi_aware_per_monitor_v2() {
    unsafe {
        ffi::SetThreadDpiAwarenessContext(ffi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

/// Enumerate top-level windows with a safe Rust closure returning `true` to continue.
pub fn enum_top_level_windows<F: FnMut(Hwnd) -> bool>(mut callback: F) {
    unsafe extern "system" fn trampoline<F: FnMut(Hwnd) -> bool>(
        window: ffi::Handle,
        data: isize,
    ) -> i32 {
        let cb = &mut *(data as *mut F);
        i32::from(cb(Hwnd::from_raw(window)))
    }
    unsafe {
        ffi::EnumWindows(trampoline::<F>, &mut callback as *mut F as isize);
    }
}

pub fn send_key(vk: u16, scan: u16, flags: u32) -> bool {
    let event = ffi::InputEvent {
        kind: 1,
        data: ffi::InputData {
            key: ffi::KeyboardInput {
                key: vk,
                scan,
                flags,
                time: 0,
                extra: 0,
            },
        },
    };
    unsafe { ffi::SendInput(1, &event, mem::size_of::<ffi::InputEvent>() as i32) == 1 }
}

/// Extract the window's or executable's icon as straight `edge x edge` RGBA bytes.
pub fn extract_icon_rgba(hwnd: Hwnd, application: &str, edge: i32) -> Option<Vec<u8>> {
    const WM_GETICON: u32 = 0x007F;
    const ICON_SMALL: usize = 0;
    const ICON_BIG: usize = 1;
    const ICON_SMALL2: usize = 2;
    const SMTO_ABORTIFHUNG: u32 = 0x0002;
    const GCLP_HICON: i32 = -14;
    const GCLP_HICONSM: i32 = -34;

    if edge <= 0 || edge > 64 {
        return None;
    }
    let mut owned_icon: ffi::Handle = ptr::null_mut();
    let mut icon: ffi::Handle = ptr::null_mut();
    for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
        let mut res = 0usize;
        if unsafe {
            ffi::SendMessageTimeoutW(
                hwnd.as_raw(),
                WM_GETICON,
                kind,
                0,
                SMTO_ABORTIFHUNG,
                100,
                &mut res,
            )
        } != 0
            && res != 0
        {
            icon = res as ffi::Handle;
            break;
        }
    }
    if icon.is_null() {
        for idx in [GCLP_HICON, GCLP_HICONSM] {
            let res = unsafe { ffi::GetClassLongPtrW(hwnd.as_raw(), idx) };
            if res != 0 {
                icon = res as ffi::Handle;
                break;
            }
        }
    }
    if icon.is_null() && !application.is_empty() {
        let path_w = wide(application);
        let mut large: ffi::Handle = ptr::null_mut();
        let mut small: ffi::Handle = ptr::null_mut();
        let count = unsafe { ffi::ExtractIconExW(path_w.as_ptr(), 0, &mut large, &mut small, 1) };
        if count > 0 {
            if !large.is_null() {
                owned_icon = large;
                icon = large;
                if !small.is_null() {
                    unsafe { ffi::DestroyIcon(small) };
                }
            } else if !small.is_null() {
                owned_icon = small;
                icon = small;
            }
        }
    }
    if icon.is_null() {
        return None;
    }
    let mut surface = super::gdi::DibSurface::new(Hwnd::NULL, edge, edge).ok();
    let ok = surface.as_mut().is_some_and(|s| {
        s.clear();
        s.draw_icon(icon)
    });
    if !owned_icon.is_null() {
        unsafe { ffi::DestroyIcon(owned_icon) };
    }
    if !ok {
        return None;
    }
    let surface = surface?;
    let bgra = surface.bgra_pixels();
    let has_alpha = bgra.chunks_exact(4).any(|p| p[3] != 0);
    let has_color = bgra.chunks_exact(4).any(|p| p[0] != 0 || p[1] != 0 || p[2] != 0);
    if !has_alpha && !has_color {
        return None;
    }
    let mut rgba = Vec::with_capacity(bgra.len());
    for p in bgra.chunks_exact(4) {
        let a = if has_alpha {
            p[3]
        } else if p[0] != 0 || p[1] != 0 || p[2] != 0 {
            255
        } else {
            0
        };
        rgba.extend_from_slice(&[p[2], p[1], p[0], a]);
    }
    Some(rgba)
}

pub fn send_mouse(x: i32, y: i32, data: u32, flags: u32) -> bool {
    let event = ffi::InputEvent {
        kind: 0,
        data: ffi::InputData {
            mouse: ffi::MouseInput {
                x,
                y,
                data,
                flags,
                time: 0,
                extra: 0,
            },
        },
    };
    unsafe { ffi::SendInput(1, &event, mem::size_of::<ffi::InputEvent>() as i32) == 1 }
}

/// Detach an orphan `ROOT\BASICDISPLAY` firmware placeholder when one active Qemu-Lightning
/// display output (`PCI\VEN_1234&DEV_11F1`) owns the desktop. All other topologies are preserved.
pub fn retire_firmware_basic_display() -> Result<(), &'static str> {
    const MAX_ADAPTERS: u32 = 32;
    const CURRENT_SETTINGS: u32 = u32::MAX;
    const ATTACHED: u32 = 1;
    const PRIMARY: u32 = 4;
    const MIRROR: u32 = 8;
    const UPDATE_REGISTRY: u32 = 1;
    const SET_PRIMARY: u32 = 0x10;
    const NO_RESET: u32 = 0x1000_0000;
    const POSITION: u32 = 0x20;
    const PIXEL_WIDTH: u32 = 0x80000;
    const PIXEL_HEIGHT: u32 = 0x100000;
    const NATIVE_ID: &str = "PCI\\VEN_1234&DEV_11F1";
    const FIRMWARE_ID: &str = "ROOT\\BASICDISPLAY";

    struct ActiveAdapter {
        name: Vec<u16>,
        id: String,
        flags: u32,
        mode: ffi::DevModeW,
    }

    fn query_active() -> Result<Vec<ActiveAdapter>, &'static str> {
        let mut out = Vec::new();
        for index in 0..MAX_ADAPTERS {
            let mut info: ffi::DisplayDeviceW = unsafe { mem::zeroed() };
            info.size = mem::size_of::<ffi::DisplayDeviceW>() as u32;
            if unsafe { ffi::EnumDisplayDevicesW(ptr::null(), index, &mut info, 0) } == 0 {
                return Ok(out);
            }
            if info.flags & ATTACHED == 0 || info.flags & MIRROR != 0 {
                continue;
            }
            let name_str = super::from_wide_nul(&info.name);
            let name = wide(&name_str);
            let mut mode: ffi::DevModeW = unsafe { mem::zeroed() };
            mode.size = mem::size_of::<ffi::DevModeW>() as u16;
            if unsafe { ffi::EnumDisplaySettingsExW(name.as_ptr(), CURRENT_SETTINGS, &mut mode, 0) }
                == 0
                || mode.extra != 0
            {
                return Err("unavailable display mode");
            }
            out.push(ActiveAdapter {
                name,
                id: super::from_wide_nul(&info.id).to_ascii_uppercase(),
                flags: info.flags,
                mode,
            });
        }
        Err("adapter limit exceeded")
    }

    fn apply_change(adapter: &ActiveAdapter, mode: &ffi::DevModeW, primary: bool) -> i32 {
        unsafe {
            ffi::ChangeDisplaySettingsExW(
                adapter.name.as_ptr(),
                mode,
                ptr::null_mut(),
                UPDATE_REGISTRY | NO_RESET | if primary { SET_PRIMARY } else { 0 },
                ptr::null_mut(),
            )
        }
    }

    fn commit_display() -> i32 {
        unsafe {
            ffi::ChangeDisplaySettingsExW(
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                0,
                ptr::null_mut(),
            )
        }
    }

    let original = query_active()?;
    let native_count = original.iter().filter(|a| a.id.starts_with(NATIVE_ID)).count();
    if native_count != 1
        || original.len() <= 1
        || original
            .iter()
            .any(|a| !a.id.starts_with(NATIVE_ID) && !a.id.starts_with(FIRMWARE_ID))
    {
        return Ok(());
    }
    let primary_native = original
        .iter()
        .find(|a| a.id.starts_with(NATIVE_ID))
        .unwrap();
    let mut mode = primary_native.mode;
    mode.position.x = 0;
    mode.position.y = 0;
    mode.fields |= POSITION;
    let mut status = apply_change(primary_native, &mode, true);
    if status == 0 {
        for old in original.iter().filter(|a| a.id.starts_with(FIRMWARE_ID)) {
            let mut detached = old.mode;
            detached.width = 0;
            detached.height = 0;
            detached.position.x = 0;
            detached.position.y = 0;
            detached.fields = POSITION | PIXEL_WIDTH | PIXEL_HEIGHT;
            status = apply_change(old, &detached, false);
            if status != 0 {
                break;
            }
        }
    }
    if status == 0 {
        status = commit_display();
    }
    if status != 0
        || !query_active()
            .is_ok_and(|cur| cur.len() == 1 && cur[0].id.starts_with(NATIVE_ID))
    {
        for a in &original {
            let _ = apply_change(a, &a.mode, a.flags & PRIMARY != 0);
        }
        let _ = commit_display();
        return Err("display change rolled back");
    }
    Ok(())
}
