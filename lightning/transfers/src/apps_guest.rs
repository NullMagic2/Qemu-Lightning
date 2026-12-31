//! Module: lightning.transfers.apps_guest
//! Purpose: Capture explicitly selected desktop application windows without RDP.
//! Created: 2026-10-08
//! Architecture: Input and enumeration run under the logged-in user. Capture runs
//! in a disposable process supervised by capture_worker with a bounded deadline.
//! Native resources are released after every frame; host input is checked against
//! the current enumerated windows and never interpreted as an executable command.
use super::{
    apps_wire as wire,
    win32::{gdi::DibSurface, process, window, Hwnd},
    Client,
};
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufReader, BufWriter, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

fn describe(hwnd: Hwnd, pid_names: &mut HashMap<u32, Option<String>>) -> Option<wire::AppWindow> {
    if !window::is_window_visible(hwnd)
        || window::is_hung_app_window(hwnd) || Some(hwnd) == window::shell_window()
        || hwnd == window::desktop_window()
    {
        return None;
    }
    let owner = window::owner(hwnd);
    let title = match window::window_text(hwnd) {
        Some(title) => title,
        None if !owner.is_null() && window::window_class_name(hwnd).as_deref() == Some("#32770") =>
            "Dialog".to_owned(),
        None => return None,
    };
    let pid = window::window_thread_process_id(hwnd)?;
    if pid == process::current_process_id() || popup(hwnd, &title) {
        return None;
    }
    let application = pid_names
        .entry(pid)
        .or_insert_with(|| process::query_process_image_name_lossy(pid, 1024))
        .clone()?;
    let minimized = window::is_iconic(hwnd);
    let (x, y, width, height, dpi) = if minimized {
        (0, 0, 0, 0, window::window_dpi(hwnd))
    } else if let Some((_, visible)) = frame_bounds(hwnd) {
        (
            visible.left,
            visible.top,
            (visible.right - visible.left).max(0) as u32,
            (visible.bottom - visible.top).max(0) as u32,
            window::window_dpi(hwnd),
        )
    } else {
        (0, 0, 0, 0, window::window_dpi(hwnd))
    };
    (application.len() <= wire::MAX_TEXT).then_some(wire::AppWindow {
        id: hwnd.as_u64(),
        application,
        title,
        maximized: window::is_zoomed(hwnd),
        owner: owner.as_u64(),
        minimized,
        x,
        y,
        width,
        height,
        dpi,
        direct: false,
    })
}

fn rects_overlap(a: window::Rect, b: window::Rect) -> bool {
    a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
}

/// True when `hwnd`'s visible rectangle lies cleanly inside the primary guest monitor
/// with no unrelated top-level windows above it and no overhanging popups outside it.
fn is_unobstructed(hwnd: Hwnd, visible: window::Rect) -> bool {
    let screen_w = window::system_metrics(window::SM_CXSCREEN);
    let screen_h = window::system_metrics(window::SM_CYSCREEN);
    if visible.left < 0
        || visible.top < 0
        || visible.right > screen_w
        || visible.bottom > screen_h
        || visible.right <= visible.left
        || visible.bottom <= visible.top
    {
        return false;
    }
    let self_pid = process::current_process_id();
    let mut blocked = false;
    window::enum_top_level_windows(|other| {
        if other == hwnd {
            return false;
        }
        if !window::is_window_visible(other)
            || window::is_iconic(other)
            || Some(other) == window::shell_window()
            || other == window::desktop_window()
        {
            return true;
        }
        if window::window_thread_process_id(other) == Some(self_pid) {
            return true;
        }
        let Some((_, rect)) = frame_bounds(other) else {
            return true;
        };
        if belongs_to(hwnd, other) && popup(other, &window::window_text(other).unwrap_or_default()) {
            // An overhanging menu needs PrintWindow compositing; an in-bounds menu is already on screen.
            if rect.left < visible.left
                || rect.top < visible.top
                || rect.right > visible.right
                || rect.bottom > visible.bottom
            {
                blocked = true;
                return false;
            }
            return true;
        }
        // Ignore invisible/empty overlay or tool windows (e.g. IME/invisible hosts).
        if window::is_tool_window(other)
            && window::window_text(other).is_none()
            && (window::window_style(other) & 0x00c0_0000 == 0)
        {
            return true;
        }
        if rects_overlap(visible, rect) {
            blocked = true;
            return false;
        }
        true
    });
    !blocked
}

fn windows(previous: &[u64]) -> Vec<wire::AppWindow> {
    let mut list = Vec::new();
    let mut pid_names = HashMap::new();
    window::enum_top_level_windows(|hwnd| {
        if let Some(mut info) = describe(hwnd, &mut pid_names) {
            let shared = previous.contains(&info.id);
            if !info.minimized || shared {
                // Only shared windows are ever DMA-BUF cropped on the host; avoid O(N^2)
                // desktop-wide occlusion checks across unshared windows.
                if shared && !info.minimized && info.width > 0 && info.height > 0 {
                    let visible = window::Rect {
                        left: info.x,
                        top: info.y,
                        right: info.x + info.width as i32,
                        bottom: info.y + info.height as i32,
                    };
                    info.direct = is_unobstructed(hwnd, visible);
                }
                list.push(info);
            }
        }
        list.len() < wire::MAX_WINDOWS
    });
    list
}

fn popup(hwnd: Hwnd, title: &str) -> bool {
    let class = window::window_class_name(hwnd).unwrap_or_default();
    let style = window::window_style(hwnd);
    super::app_capture::popup(&class, title, style)
        || (style & 0x80c0_0000 == 0x8000_0000 && class != "#32770"
            && !window::owner(hwnd).is_null() && window::is_tool_window(hwnd))
}

fn belongs_to(hwnd: Hwnd, menu: Hwnd) -> bool {
    const GA_ROOTOWNER: u32 = 3;
    let Some(pid) = window::window_thread_process_id(hwnd) else {
        return false;
    };
    if hwnd == menu || window::window_thread_process_id(menu) != Some(pid) {
        return false;
    }
    let mut parent = window::owner(menu);
    for _ in 0..12 {
        if parent.is_null() { break; }
        if parent == hwnd { return true; }
        // A menu owned by a dialog belongs to that dialog, not its document.
        if !popup(parent, &window::window_text(parent).unwrap_or_default()) { return false; }
        parent = window::owner(parent);
    }
    let owner = window::ancestor(menu, GA_ROOTOWNER);
    owner == hwnd
        || (owner == menu
            && window::foreground_window() == hwnd
            && window::thread_id(hwnd) == window::thread_id(menu))
}

/// Returns `(outer_window_rect, visible_frame_rect)` in screen coordinates.
/// Keeps the guest's own titlebar and visible 1px borders while stripping Windows 10/11's
/// invisible drop-shadow/resize margins so the host window shows no double borders.
fn frame_bounds(hwnd: Hwnd) -> Option<(window::Rect, window::Rect)> {
    let outer = window::window_rect(hwnd)?;
    let ext = window::extended_frame_bounds(hwnd)
        .map(|r| (r.left, r.top, r.right, r.bottom));
    let (mut l, mut t, mut r, mut b) = super::app_capture::visible_bounds(
        (outer.left, outer.top, outer.right, outer.bottom),
        ext,
    )?;
    // When maximized in Windows 10/11, clamp the visible bounds cleanly to the monitor work area
    // so off-screen invisible borders (-8px) or taskbar overlap never distort the guest area.
    if window::is_zoomed(hwnd) {
        if let Some(work) = window::work_area(hwnd) {
            let cl = l.max(work.left);
            let ct = t.max(work.top);
            let cr = r.min(work.right);
            let cb = b.min(work.bottom);
            if cr > cl && cb > ct {
                (l, t, r, b) = (cl, ct, cr, cb);
            }
        }
    }
    Some((
        outer,
        window::Rect {
            left: l,
            top: t,
            right: r,
            bottom: b,
        },
    ))
}

fn paint_into<'a>(
    slot: &'a mut Option<DibSurface>,
    hwnd: Hwnd,
    width: i32,
    height: i32,
) -> Option<&'a DibSurface> {
    if !(1..=wire::MAX_WIDTH as i32).contains(&width)
        || !(1..=wire::MAX_HEIGHT as i32 + 256).contains(&height)
    {
        return None;
    }
    let reuse = slot
        .as_ref()
        .is_some_and(|s| s.width() == width && s.height() == height);
    if !reuse {
        *slot = DibSurface::new(hwnd, width, height).ok();
    }
    let surface = slot.as_mut()?;
    super::app_capture::render(|flags| {
        surface
            .print_window(hwnd, flags)
            .then(|| surface.bgra_pixels().iter().any(|&byte| byte != 0))
    })
    .then_some(&*surface)
}

fn paint(hwnd: Hwnd, width: i32, height: i32) -> Option<DibSurface> {
    let mut slot = None;
    paint_into(&mut slot, hwnd, width, height)?;
    slot
}

/// Collect only the current app's menus, front to back. Modal dialogs are
/// independent owned windows. The same placement drives paint and hit testing.
fn menus(hwnd: Hwnd, client: window::Rect) -> Vec<(Hwnd, window::Rect, window::Rect, super::app_capture::Menu)> {
    let mut result = Vec::new();
    window::enum_top_level_windows(|other| {
        if other == hwnd { return false; }
        if window::is_window_visible(other) && !window::is_iconic(other)
            && !window::is_hung_app_window(other) && belongs_to(hwnd, other)
            && popup(other, &window::window_text(other).unwrap_or_default())
        {
            if let Some((outer, visible)) = frame_bounds(other) {
                let layout = super::app_capture::Menu::new(
                    (client.right - client.left, client.bottom - client.top),
                    (visible.left - client.left, visible.top - client.top),
                    (visible.right - visible.left, visible.bottom - visible.top),
                );
                result.push((other, outer, visible, layout));
            }
        }
        result.len() < 12
    });
    result
}

fn guest_point(hwnd: Hwnd, a: u32, b: u32) -> Option<window::Point> {
    let (_, visible) = frame_bounds(hwnd)?;
    let along = |n: u32, extent: i32| (i64::from(n) * i64::from(extent - 1) / 65535) as i32;
    let x = along(a, visible.right - visible.left);
    let y = along(b, visible.bottom - visible.top);
    for (_, _, rect, layout) in menus(hwnd, visible) {
        if let Some((dx, dy)) = layout.hit(x, y) {
            return Some(window::Point { x: rect.left + dx, y: rect.top + dy });
        }
    }
    Some(window::Point { x: visible.left + x, y: visible.top + y })
}

/// Resolve at delivery time, after any manifest I/O. Never send a stale
/// window drop to the Windows desktop or an unrelated foreground window.
pub(super) fn drop_point(id: u64, app: &str, x: u32, y: u32) -> Option<window::Point> {
    let hwnd = Hwnd::from_u64(id);
    let mut pid_names = HashMap::new();
    let current = describe(hwnd, &mut pid_names)?;
    if current.minimized || current.application != app { return None; }
    if window::foreground_window() != hwnd { window::set_foreground_window(hwnd); }
    let point = guest_point(hwnd, x, y)?;
    let hit = window::ancestor(window::window_from_point(point)?, window::GA_ROOT);
    (hit == hwnd).then_some(point)
}

fn capture(id: u64, mut rgb: Vec<u8>, dib: &mut Option<DibSurface>) -> io::Result<wire::Frame> {
    let hwnd = Hwnd::from_u64(id);
    let (outer, visible) = frame_bounds(hwnd).ok_or_else(wire::invalid)?;
    let outer_w = outer.right - outer.left;
    let outer_h = outer.bottom - outer.top;
    let width = (visible.right - visible.left) as u32;
    let height = (visible.bottom - visible.top) as u32;
    let size = wire::pixel_bytes(width, height)?;
    let surface = paint_into(dib, hwnd, outer_w, outer_h).ok_or_else(wire::invalid)?;
    let src = surface.bgra_pixels();
    let stride = outer_w as usize * 4;
    let crop_x = (visible.left - outer.left).max(0) as usize;
    let crop_y = (visible.top - outer.top).max(0) as usize;
    rgb.clear();
    rgb.reserve(size);
    for row in crop_y..crop_y + height as usize {
        let row_start = row * stride + crop_x * 4;
        let slice = &src[row_start..row_start + width as usize * 4];
        for p in slice.chunks_exact(4) {
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
    }
    let mut frame = wire::Frame {
        dpi: window::window_dpi(hwnd),
        id,
        width,
        height,
        rgb,
    };
    for (menu, bounds, rect, layout) in menus(hwnd, visible).into_iter().rev() {
        let stride = bounds.right - bounds.left;
        let Some(popup) = paint(menu, stride, bounds.bottom - bounds.top) else { continue };
        if belongs_to(hwnd, menu) {
            layout.paint(&mut frame, popup.bgra_pixels(), stride as usize,
                ((rect.left - bounds.left) as usize, (rect.top - bounds.top) as usize));
        }
    }
    Ok(frame)
}

/// Private pipe entry point. It has no host credentials and accepts only window IDs.
pub fn capture_worker() -> io::Result<()> {
    window::set_thread_dpi_aware_per_monitor_v2();
    let mut input = std::io::stdin().lock();
    let mut output = BufWriter::new(std::io::stdout().lock());
    let mut cache = super::app_capture::FrameCache::default();
    let mut dib: Option<DibSurface> = None;
    let mut pid_names: HashMap<u32, Option<String>> = HashMap::new();

    loop {
        let id = match wire::identity(&mut input) {
            Ok(id) => id,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        };
        let force = wire::number(&mut input)? != 0;
        if pid_names.len() > 256 {
            pid_names.clear();
        }
        // Check only the requested HWND. Suppress duplicates before the private pipe.
        let frame = describe(Hwnd::from_u64(id), &mut pid_names)
            .and_then(|_| capture(id, cache.buffer(), &mut dib).ok())
            .and_then(|frame| cache.update(frame, force));
        wire::put(&mut output, u32::from(frame.is_some()))?;
        if let Some(frame) = frame {
            wire::write_rgb(&mut output, frame)?;
        }
        output.flush()?;
    }
}

#[derive(Default)]
struct Held {
    keys: Vec<u16>,
    buttons: Vec<u32>,
}

static HELD: std::sync::Mutex<Held> = std::sync::Mutex::new(Held {
    keys: Vec::new(),
    buttons: Vec::new(),
});

pub fn release_input() {
    if let Ok(mut held) = HELD.lock() {
        held.release();
    }
}

/// Shared Win32 INPUT ABI for an explicit absolute desktop drag gesture.
pub fn drag_pointer(x: u64, y: u64, buttons: u32) -> bool {
    window::send_mouse(x as i32, y as i32, 0, 0x8001 | buttons)
}

impl Held {
    fn release(&mut self) {
        for k in self.keys.drain(..) {
            window::send_key(k, 0, 2);
        }
        for b in self.buttons.drain(..) {
            window::send_mouse(
                0,
                0,
                0,
                match b {
                    1 => 4,
                    2 => 64,
                    _ => 16,
                },
            );
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.release();
    }
}

#[cfg(test)]
pub(super) fn point_at(id: u64, a: u32, b: u32) {
    input(
        &wire::Input {
            id,
            kind: wire::POINTER,
            a,
            b,
        },
        &mut Held::default(),
    );
}

fn input(input: &wire::Input, held: &mut Held) {
    if input.kind == wire::RELEASE {
        held.release();
        return;
    }
    let hwnd = Hwnd::from_u64(input.id);

    if input.kind == wire::RESTORE_WINDOW {
        if window::is_iconic(hwnd) || window::is_zoomed(hwnd) {
            let _ = window::post_message(hwnd, 0x0112, 0xf120, 0); // WM_SYSCOMMAND, SC_RESTORE
        }
        return;
    }
    if input.kind == wire::MAXIMIZE_WINDOW {
        if !window::is_zoomed(hwnd) {
            let _ = window::post_message(hwnd, 0x0112, 0xf030, 0); // WM_SYSCOMMAND, SC_MAXIMIZE
        }
        return;
    }
    if input.kind == wire::DRAG_EDGE {
        // Move the Windows cursor onto the top-left armed OLE edge catcher so an active
        // file drag from a shared window immediately exports to the host.
        window::set_cursor_pos(1, 1);
        drag_pointer(1, 1, 0);
        return;
    }
    if input.kind == wire::CLOSE_WINDOW {
        held.release();
        // Let Windows handle save prompts and cancellation for this HWND.
        let _ = window::post_message(hwnd, window::WM_CLOSE, 0, 0);
        return;
    }
    if input.kind == wire::SCALE {
        // Older hosts sent a monitor scale. Never change desktop-wide DPI.
        return;
    }

    if input.kind == wire::RESIZE {
        if window::is_zoomed(hwnd) || window::is_hung_app_window(hwnd) {
            return;
        }
        if let Some((outer, visible)) = frame_bounds(hwnd) {
            let Some(work) = window::work_area(hwnd) else { return };
            let size = super::app_capture::guest_pixel_size(input.a, input.b, window::window_dpi(hwnd));
            let (x, y, w, h) = super::app_capture::fit_work_area(
                (visible.left, visible.top),
                size,
                (work.left, work.top, work.right, work.bottom),
            );
            let cur_w = visible.right - visible.left;
            let cur_h = visible.bottom - visible.top;
            if (x - visible.left).abs() <= 1
                && (y - visible.top).abs() <= 1
                && (w - cur_w).abs() <= 1
                && (h - cur_h).abs() <= 1
            {
                return;
            }
            let max_pad = window::caption_metrics(hwnd).0.max(8) + 8;
            let pad_l = (visible.left - outer.left).clamp(0, max_pad);
            let pad_t = (visible.top - outer.top).clamp(0, max_pad);
            let pad_r = (outer.right - visible.right).clamp(0, max_pad);
            let pad_b = (outer.bottom - visible.bottom).clamp(0, max_pad);
            window::set_window_pos(
                hwnd,
                false,
                x - pad_l,
                y - pad_t,
                w + pad_l + pad_r,
                h + pad_t + pad_b,
                0x0014, // SWP_NOACTIVATE | SWP_NOZORDER
            );
        }
        return;
    }
    let foreground = window::foreground_window();
    if foreground != hwnd
        && !(belongs_to(hwnd, foreground)
            && popup(
                foreground,
                &window::window_text(foreground).unwrap_or_default(),
            ))
    {
        held.release();
        window::set_foreground_window(hwnd);
        if window::foreground_window() != hwnd {
            return;
        }
    }
    match input.kind {
        wire::WHEEL => {
            let amount = if input.a == 0 {
                input.b as i32 * 120
            } else {
                -(input.b as i32) * 120
            };
            window::send_mouse(0, 0, amount as u32, 0x800);
        }
        wire::POINTER => {
            if let Some(point) = guest_point(hwnd, input.a, input.b) {
                window::set_cursor_pos(point.x, point.y);
            }
        }
        wire::BUTTON_DOWN => {
            // A resize, taskbar or another topmost window can obscure this point.
            let Some(hit) = window::cursor_pos().and_then(window::window_from_point) else { return };
            let root = window::ancestor(hit, window::GA_ROOT);
            if root != hwnd && !belongs_to(hwnd, root) {
                return;
            }
            let flags = match input.a {
                1 => 2,
                2 => 32,
                _ => 8,
            };
            if window::send_mouse(0, 0, 0, flags) && !held.buttons.contains(&input.a) {
                held.buttons.push(input.a);
            }
        }
        wire::BUTTON_UP => {
            let flags = match input.a {
                1 => 4,
                2 => 64,
                _ => 16,
            };
            if held.buttons.contains(&input.a) {
                window::send_mouse(0, 0, 0, flags);
                held.buttons.retain(|b| *b != input.a);
            }
        }
        wire::KEY_DOWN => {
            if window::send_key(input.a as u16, 0, 0) && !held.keys.contains(&(input.a as u16)) {
                held.keys.push(input.a as u16);
            }
        }
        wire::KEY_UP => {
            window::send_key(input.a as u16, 0, 2);
            held.keys.retain(|k| *k != input.a as u16);
        }
        wire::TEXT => {
            if let Some(character) = char::from_u32(input.a) {
                for unit in character.encode_utf16(&mut [0; 2]).iter() {
                    window::send_key(0, *unit, 4);
                    window::send_key(0, *unit, 6);
                }
            }
        }
        _ => {}
    }
}

fn dirty_rows(prev: &wire::Frame, next: &wire::Frame) -> Option<(u32, u32)> {
    if prev.width != next.width || prev.height != next.height || prev.width == 0 || prev.height == 0
    {
        return None;
    }
    let row_bytes = next.width as usize * 3;
    let mut first: Option<u32> = None;
    let mut last: u32 = 0;
    for y in 0..next.height {
        let start = y as usize * row_bytes;
        let end = start + row_bytes;
        if prev.rgb[start..end] != next.rgb[start..end] {
            if first.is_none() {
                first = Some(y);
            }
            last = y;
        }
    }
    let y0 = first?;
    let rows = last - y0 + 1;
    // Use strip encoding when strictly less than 75% of rows changed.
    (rows * 4 < next.height * 3).then_some((y0, rows))
}

fn exchange(
    client: &Client,
    enabled: &AtomicBool,
    capture: &mut super::capture_worker::Capture,
    operation: &mut u8,
    imports: &super::ole_drag::Imports,
) -> io::Result<bool> {
    let op = *operation;
    let v2 = op == wire::APP_STREAM_V2;
    let desktop = op == wire::APP_STREAM || v2;
    let streaming = op != wire::OPERATION;
    let mut stream = client.connect_with_timeout(op, Duration::from_secs(3))?;
    if let Err(error) = super::wire::check_status(&mut stream) {
        *operation = match op {
            wire::APP_STREAM_V2 => wire::APP_STREAM,
            wire::APP_STREAM => wire::WINDOW_STREAM,
            wire::WINDOW_STREAM => wire::STREAM,
            _ => wire::OPERATION,
        };
        return Err(error);
    }
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = BufWriter::with_capacity(64 * 1024, stream);
    let mut previous = Vec::new();
    let mut captured_prev = Vec::new();
    let mut sent_icons: HashSet<String> = HashSet::new();
    let mut last_sent: HashMap<u64, wire::Frame> = HashMap::new();
    let mut idle = 0u32;
    while enabled.load(Ordering::Acquire) {
        let start = Instant::now();
        let current = windows(if desktop { &previous } else { &[] });
        wire::write_windows(&mut writer, &current)?;
        if desktop {
            wire::write_desktop(&mut writer, &current)?;
        } else if op == wire::WINDOW_STREAM {
            wire::write_states(&mut writer, &current)?;
        }
        if v2 {
            wire::write_geometry(&mut writer, &current)?;
            let mut icons = Vec::new();
            for w in &current {
                if !sent_icons.contains(&w.application) {
                    sent_icons.insert(w.application.clone());
                    if let Some(rgba) = window::extract_icon_rgba(Hwnd::from_u64(w.id), &w.application, 48) {
                        icons.push(wire::AppIcon {
                            application: w.application.clone(),
                            width: 48,
                            height: 48,
                            rgba,
                        });
                    }
                }
            }
            wire::write_icons(&mut writer, &icons)?;
        }
        writer.flush()?;
        let mut selected = Vec::new();
        for _ in 0..wire::count(&mut reader, wire::MAX_SHARED)? {
            let id = wire::identity(&mut reader)?;
            if selected.contains(&id) || !current.iter().any(|w| w.id == id) {
                return Err(wire::invalid());
            }
            selected.push(id);
        }
        let need_pixels_mask = if v2 {
            wire::number(&mut reader)?
        } else {
            u32::MAX
        };
        let inputs = wire::read_inputs(&mut reader)?;
        if desktop {
            if let Some(drop) = wire::read_drop(&mut reader)? {
                let target = current.iter().find(|w| w.id == drop.id && !w.minimized
                    && selected.contains(&w.id)).ok_or_else(wire::invalid)?;
                if enabled.load(Ordering::Acquire) {
                    imports.submit(drop, target.application.clone())?;
                }
            }
        }
        if !inputs.is_empty() {
            idle = 0;
            for event in inputs {
                if !enabled.load(Ordering::Acquire) {
                    return Err(wire::invalid());
                }
                if selected.contains(&event.id) {
                    if matches!(
                        event.kind,
                        wire::CLOSE_WINDOW | wire::RESTORE_WINDOW | wire::MAXIMIZE_WINDOW
                    ) {
                        // Recheck ownership after the network round trip.
                        let hwnd = Hwnd::from_u64(event.id);
                        let owner = window::window_thread_process_id(hwnd)
                            .and_then(|pid| process::query_process_image_name_lossy(pid, 1024));
                        if !current.iter().any(|w| w.id == event.id && Some(&w.application) == owner.as_ref()) {
                            continue;
                        }
                    }
                    if let Ok(mut held) = HELD.lock() {
                        input(&event, &mut held);
                    }
                }
            }
        }
        if selected.is_empty() {
            wire::put(&mut writer, 0)?;
            writer.flush()?;
            return Ok(false);
        }
        let mut changed = Vec::new();
        let mut captured_now = Vec::new();
        for (idx, &id) in selected.iter().enumerate() {
            if current.iter().any(|w| w.id == id && w.minimized) {
                continue;
            }
            if (need_pixels_mask & (1u32 << idx)) == 0 {
                // Host is cropping this unobstructed window straight from its zero-copy GPU DMA-BUF.
                last_sent.remove(&id);
                continue;
            }
            captured_now.push(id);
            let force = !captured_prev.contains(&id);
            if let Ok(Some(frame)) = capture.frame(id, enabled, force) {
                changed.push(frame);
            }
        }
        previous = selected;
        captured_prev = captured_now;
        last_sent.retain(|id, _| previous.contains(id));
        if !enabled.load(Ordering::Acquire) {
            break;
        }
        let any_frame = !changed.is_empty();
        wire::put(&mut writer, changed.len() as u32)?;
        for frame in changed {
            if v2 {
                if let Some((y, rows)) = last_sent
                    .get(&frame.id)
                    .and_then(|prev| dirty_rows(prev, &frame))
                {
                    wire::write_strip_update(&mut writer, &frame, y, rows)?;
                } else {
                    wire::write_update(&mut writer, &frame)?;
                }
                last_sent.insert(frame.id, frame);
            } else if streaming {
                wire::write_update(&mut writer, &frame)?;
            } else {
                wire::write_frame(&mut writer, &frame)?;
            }
        }
        writer.flush()?;
        if !streaming {
            return Ok(true);
        }
        let has_capture_work = need_pixels_mask != 0;
        idle = if any_frame { 0 } else { idle.saturating_add(1) };
        let interval = if has_capture_work && idle >= 8 {
            33
        } else {
            wire::TICK_MS
        };
        thread::sleep(Duration::from_millis(interval).saturating_sub(start.elapsed()));
    }
    Ok(false)
}

pub fn start(client: Client, enabled: Arc<AtomicBool>, imports: super::ole_drag::Imports) {
    const IDLE_TICK_MS: u64 = 1000;
    thread::spawn(move || {
        window::set_thread_dpi_aware_per_monitor_v2();
        let mut capture = super::capture_worker::Capture::default();
        let mut operation = wire::APP_STREAM_V2;

        loop {
            let delay = if enabled.load(Ordering::Acquire) {
                match exchange(&client, &enabled, &mut capture, &mut operation, &imports) {
                    Ok(true) => wire::TICK_MS,
                    Ok(false) | Err(_) => {
                        capture.stop();
                        release_input();
                        IDLE_TICK_MS
                    }
                }
            } else {
                capture.stop();
                release_input();
                IDLE_TICK_MS
            };
            thread::sleep(Duration::from_millis(delay));
        }
    });
}
