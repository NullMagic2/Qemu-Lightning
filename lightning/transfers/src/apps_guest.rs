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
    io::{self, BufReader, BufWriter, Write},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

fn windows() -> Vec<wire::AppWindow> {
    let mut list = Vec::new();
    let shell = window::shell_window();
    let desktop = window::desktop_window();
    let self_pid = process::current_process_id();
    window::enum_top_level_windows(|hwnd| {
        if list.len() >= wire::MAX_WINDOWS {
            return false;
        }
        if Some(hwnd) == shell || hwnd == desktop {
            return true;
        }
        if !window::is_window_visible(hwnd)
            || window::is_iconic(hwnd)
            || window::is_hung_app_window(hwnd)
        {
            return true;
        }
        let Some(title) = window::window_text(hwnd) else {
            return true;
        };
        if popup(hwnd, &title) {
            return true;
        }
        let Some(pid) = window::window_thread_process_id(hwnd) else {
            return true;
        };
        if pid == self_pid {
            return true;
        }
        if let Some(application) = process::query_process_image_name_lossy(pid, 1024) {
            if application.len() <= wire::MAX_TEXT {
                list.push(wire::AppWindow {
                    id: hwnd.as_u64(),
                    application,
                    title,
                });
            }
        }
        true
    });
    list
}

fn popup(hwnd: Hwnd, title: &str) -> bool {
    let class = window::window_class_name(hwnd).unwrap_or_default();
    super::app_capture::popup(&class, title, window::window_style(hwnd))
}

fn belongs_to(hwnd: Hwnd, menu: Hwnd) -> bool {
    const GA_ROOTOWNER: u32 = 3;
    let Some(pid) = window::window_thread_process_id(hwnd) else {
        return false;
    };
    if hwnd == menu || window::window_thread_process_id(menu) != Some(pid) {
        return false;
    }
    let owner = window::ancestor(menu, GA_ROOTOWNER);
    owner == hwnd
        || (owner == menu
            && window::foreground_window() == hwnd
            && window::thread_id(hwnd) == window::thread_id(menu))
}

fn content(hwnd: Hwnd) -> Option<window::Rect> {
    let mut rect = window::client_rect(hwnd)?;
    if let (Some(outer), Some(origin)) = (
        window::window_rect(hwnd),
        window::client_to_screen(hwnd, window::Point::default()),
    ) {
        let inset = origin.y - outer.top;
        const WS_CAPTION: u32 = 0x00c0_0000;
        let bottom = if let Some(buttons) = window::caption_bounds(hwnd) {
            buttons.bottom
        } else if window::window_style(hwnd) & WS_CAPTION == WS_CAPTION {
            let (border, caption) = window::caption_metrics(hwnd);
            if inset > border {
                return Some(rect);
            }
            border + caption
        } else {
            return Some(rect);
        };
        rect.top = super::app_capture::caption_overlap(bottom, inset, rect.bottom);
    }
    Some(rect)
}

fn paint(hwnd: Hwnd, width: i32, height: i32) -> Option<DibSurface> {
    if !(1..=wire::MAX_WIDTH as i32).contains(&width)
        || !(1..=wire::MAX_HEIGHT as i32 + 256).contains(&height)
    {
        return None;
    }
    let mut surface = DibSurface::new(hwnd, width, height).ok()?;
    super::app_capture::render(|flags| {
        surface
            .print_window(hwnd, flags)
            .then(|| surface.bgra_pixels().iter().any(|&byte| byte != 0))
    })
    .then_some(surface)
}

/// Enumerate topmost first, paint back to front. Only render menus belonging
/// to this shared client. No screenshot of the desktop or unrelated windows.
fn menus(hwnd: Hwnd, top: i32, frame: &mut wire::Frame) {
    let Some(origin) = window::client_to_screen(hwnd, window::Point::default()) else {
        return;
    };
    let mut overlays = Vec::new();
    window::enum_top_level_windows(|other| {
        if other == hwnd {
            return false;
        }
        if window::is_window_visible(other)
            && !window::is_iconic(other)
            && !window::is_hung_app_window(other)
            && belongs_to(hwnd, other)
            && popup(other, &window::window_text(other).unwrap_or_default())
        {
            overlays.push(other);
        }
        overlays.len() < 12
    });
    for menu in overlays.into_iter().rev() {
        let Some(rect) = window::client_rect(menu) else {
            continue;
        };
        let Some(at) = window::client_to_screen(menu, window::Point::default()) else {
            continue;
        };
        let Some(surface) = paint(menu, rect.right, rect.bottom) else {
            continue;
        };
        if !belongs_to(hwnd, menu) {
            continue;
        }
        super::app_capture::overlay(
            frame,
            surface.bgra_pixels(),
            rect.right as usize,
            at.x - origin.x,
            at.y - origin.y - top,
        );
    }
}

fn capture(id: u64) -> io::Result<wire::Frame> {
    let hwnd = Hwnd::from_u64(id);
    let rect = content(hwnd).ok_or_else(wire::invalid)?;
    let width = rect.right as u32;
    let height = (rect.bottom - rect.top) as u32;
    let size = wire::pixel_bytes(width, height)?;
    let surface = paint(hwnd, rect.right, rect.bottom).ok_or_else(wire::invalid)?;
    let pixels = &surface.bgra_pixels()[rect.top as usize * width as usize * 4..];
    let mut rgb = Vec::with_capacity(size);
    for p in pixels.chunks_exact(4) {
        rgb.extend_from_slice(&[p[2], p[1], p[0]]);
    }
    let mut frame = wire::Frame {
        id,
        width,
        height,
        rgb,
    };
    menus(hwnd, rect.top, &mut frame);
    Ok(frame)
}

/// Private pipe entry point. It has no host credentials and accepts only window IDs.
pub fn capture_worker() -> io::Result<()> {
    window::set_thread_dpi_aware_per_monitor_v2();
    let mut input = std::io::stdin().lock();
    let mut output = BufWriter::new(std::io::stdout().lock());

    loop {
        let id = match wire::identity(&mut input) {
            Ok(id) => id,
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(()),
            Err(error) => return Err(error),
        };
        // Revalidate visibility and eligibility after crossing the process boundary.
        let frame = if windows().iter().any(|window| window.id == id) {
            capture(id).ok()
        } else {
            None
        };
        wire::put(&mut output, u32::from(frame.is_some()))?;
        if let Some(frame) = frame {
            wire::write_frame(&mut output, &frame)?;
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

    if input.kind == wire::RESIZE {
        if let (Some(outer), Some(client)) = (window::window_rect(hwnd), content(hwnd)) {
            window::set_window_pos(
                hwnd,
                false,
                0,
                0,
                input.a as i32 + outer.right - outer.left - client.right,
                input.b as i32 + outer.bottom - outer.top - client.bottom + client.top,
                0x16,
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
            if let (Some(rect), Some(origin)) = (
                content(hwnd),
                window::client_to_screen(hwnd, window::Point::default()),
            ) {
                window::set_cursor_pos(
                    origin.x + (input.a as i64 * (rect.right - 1).max(0) as i64 / 65535) as i32,
                    origin.y
                        + rect.top
                        + (input.b as i64 * (rect.bottom - rect.top - 1).max(0) as i64 / 65535)
                            as i32,
                );
            }
        }
        wire::BUTTON_DOWN => {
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
            window::send_mouse(0, 0, 0, flags);
            held.buttons.retain(|b| *b != input.a);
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

fn exchange(
    client: &Client,
    enabled: &AtomicBool,
    capture: &mut super::capture_worker::Capture,
) -> io::Result<bool> {
    let stream = client.connect(wire::OPERATION)?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut writer = BufWriter::new(stream);
    super::wire::check_status(&mut reader)?;
    let current = windows();
    wire::write_windows(&mut writer, &current)?;
    writer.flush()?;
    let mut selected = Vec::new();

    for _ in 0..wire::count(&mut reader, wire::MAX_SHARED)? {
        let id = wire::identity(&mut reader)?;

        if !current.iter().any(|w| w.id == id) {
            return Err(wire::invalid());
        }
        selected.push(id);
    }
    let active = !selected.is_empty();
    if !active {
        capture.stop();
        release_input();
    }
    for event in wire::read_inputs(&mut reader)? {
        if !enabled.load(Ordering::Acquire) {
            release_input();
            return Err(wire::invalid());
        }
        if selected.contains(&event.id) {
            if let Ok(mut held) = HELD.lock() {
                input(&event, &mut held);
            }
        }
    }
    let frames: Vec<_> = selected
        .into_iter()
        .filter_map(|id| {
            if enabled.load(Ordering::Acquire) {
                capture.frame(id, enabled).ok().flatten()
            } else {
                None
            }
        })
        .collect();

    if !enabled.load(Ordering::Acquire) {
        release_input();
        return Err(wire::invalid());
    }
    wire::put(&mut writer, frames.len() as u32)?;
    for frame in frames {
        wire::write_frame(&mut writer, &frame)?;
    }
    writer.flush()?;
    Ok(active)
}

pub fn start(client: Client, enabled: Arc<AtomicBool>) {
    const IDLE_TICK_MS: u64 = 1000;
    thread::spawn(move || {
        window::set_thread_dpi_aware_per_monitor_v2();
        let mut capture = super::capture_worker::Capture::default();

        loop {
            let delay = if enabled.load(Ordering::Acquire) {
                match exchange(&client, &enabled, &mut capture) {
                    Ok(true) => wire::TICK_MS,
                    Ok(false) => IDLE_TICK_MS,
                    Err(_) => {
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
