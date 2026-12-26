//! Module: lightning.viewer.hextk_surface
//! Purpose: HexTk-compatible window/surface state machine for frame clock, pointer lock, and Wayland DnD.
//! Created: 2026-12-24
//! Architecture: Toolkit-clean pure-Rust controllers shared between the standalone Wayland viewer
//! and HexTk embedding.

use lightning_protocol::{uri_list, wire};
use std::collections::HashMap;

pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_GNOME_FILES: &str = "x-special/gnome-copied-files";

#[derive(Clone, Debug)]
pub struct HexTkSurfaceConfig {
    pub title: String,
    pub app_id: String,
    pub width: u32,
    pub height: u32,
}

impl Default for HexTkSurfaceConfig {
    fn default() -> Self {
        Self {
            title: "Qemu-Lightning".into(),
            app_id: "org.qemulightning.Viewer".into(),
            width: 1280,
            height: 720,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HexTkEvent {
    Resize { width: u32, height: u32 },
    FrameDone { serial: u64 },
    Key { linux_keycode: u32, down: bool },
    PointerAbs { x: u32, y: u32 },
    PointerRel { dx: i32, dy: i32 },
    PointerBtn { button: u32, down: bool },
    PointerWheel { axis: u32, delta: i32 },
    DragState {
        armed: bool,
        drop_x: u32,
        drop_y: u32,
        paths: Vec<String>,
    },
    CloseRequested,
}

/// Tracks in-flight `wl_surface.frame` callbacks keyed by Wayland callback object ID.
#[derive(Default)]
pub struct HexTkFrameClock {
    pending: HashMap<u32, u64>,
}

impl HexTkFrameClock {
    pub fn register(&mut self, callback_id: u32, frame_serial: u64) {
        self.pending.insert(callback_id, frame_serial);
    }

    pub fn complete(&mut self, callback_id: u32) -> Option<u64> {
        self.pending.remove(&callback_id)
    }

    pub fn in_flight(&self) -> usize {
        self.pending.len()
    }
}

/// Accumulates sub-pixel Wayland `zwp_relative_pointer_v1` deltas into integer guest steps.
#[derive(Default)]
pub struct HexTkPointerLock {
    pub locked: bool,
    rem_x: f64,
    rem_y: f64,
}

impl HexTkPointerLock {
    pub fn set_locked(&mut self, locked: bool) {
        self.locked = locked;
        if !locked {
            self.rem_x = 0.0;
            self.rem_y = 0.0;
        }
    }

    pub fn accumulate(&mut self, dx: f64, dy: f64) -> Option<(i32, i32)> {
        if !self.locked {
            return None;
        }
        self.rem_x += dx;
        self.rem_y += dy;
        let ix = self.rem_x.trunc() as i32;
        let iy = self.rem_y.trunc() as i32;
        if ix == 0 && iy == 0 {
            return None;
        }
        self.rem_x -= ix as f64;
        self.rem_y -= iy as f64;
        Some((ix, iy))
    }
}

/// Tracks Wayland DnD offer MIME types, normalized drop coordinates, and outgoing drag arming.
#[derive(Default)]
pub struct HexTkDndController {
    pub offers: HashMap<u32, Vec<String>>,
    pub active_offer: Option<u32>,
    pub drop_x: u32,
    pub drop_y: u32,
    pub press_serial: Option<u32>,
    pub active_sources: HashMap<u32, Vec<String>>,
}

impl HexTkDndController {
    pub fn armed(&self) -> bool {
        self.press_serial.is_some() && self.active_sources.is_empty()
    }

    pub fn normalize_coord(pos: f64, extent: u32) -> u32 {
        if extent <= 1 {
            return 0;
        }
        let clamped = pos.clamp(0.0, (extent - 1) as f64);
        ((clamped / (extent - 1) as f64) * 65535.0).round() as u32
    }

    pub fn best_drop_mime(&self, offer_id: u32) -> Option<(&'static str, bool)> {
        let mimes = self.offers.get(&offer_id)?;
        if mimes.iter().any(|m| m == MIME_GNOME_FILES) {
            Some((MIME_GNOME_FILES, true))
        } else if mimes.iter().any(|m| m == MIME_URI_LIST) {
            Some((MIME_URI_LIST, false))
        } else {
            None
        }
    }

    pub fn decode_drop_bytes(raw: &[u8], gnome_files: bool) -> Vec<String> {
        uri_list::parse_clipboard_file_uris(raw, gnome_files, wire::MAX_CLIPBOARD_FILES)
    }

    pub fn format_export_payload(paths: &[String], mime: &str) -> Option<Vec<u8>> {
        let mut nul = Vec::new();
        for p in paths {
            if !p.starts_with('/') || p.contains('\0') {
                return None;
            }
            nul.extend_from_slice(p.as_bytes());
            nul.push(0);
        }
        let gnome = mime == MIME_GNOME_FILES;
        if mime != MIME_URI_LIST && !gnome {
            return None;
        }
        uri_list::format_clipboard_file_uris(&nul, gnome).map(String::into_bytes)
    }
}

/// Map a Linux evdev mouse button code (`BTN_LEFT=0x110`, etc.) to `viewer_wire::BUTTON_*`.
pub fn map_linux_button(code: u32) -> Option<u32> {
    match code {
        0x110 => Some(lightning_protocol::viewer_wire::BUTTON_LEFT),
        0x112 => Some(lightning_protocol::viewer_wire::BUTTON_MIDDLE),
        0x111 => Some(lightning_protocol::viewer_wire::BUTTON_RIGHT),
        0x113 => Some(lightning_protocol::viewer_wire::BUTTON_SIDE),
        0x114 => Some(lightning_protocol::viewer_wire::BUTTON_EXTRA),
        _ => None,
    }
}

/// Map surface-local pointer position to QEMU's `0..=32767` absolute coordinate range.
pub fn normalize_pointer_abs(pos: f64, extent: u32) -> u32 {
    if extent <= 1 {
        return 0;
    }
    let clamped = pos.clamp(0.0, (extent - 1) as f64);
    ((clamped / (extent - 1) as f64) * 32767.0).round() as u32
}
