//! Module: lightning.manager_core.clipboard
//! Purpose: Pure-Rust host clipboard abstraction, MIME serialization, and Wayland DataControl entry point.
//! Created: 2026-12-24
//! Architecture: Replaces QEMU's in-process C GTK3 clipboard bridge (ui/gtk-clipboard.c and QMP
//! x-lightning-clipboard-*) with direct out-of-process Wayland ext-data-control-v1 /
//! zwlr-data-control-v1 in manager-core, reusing lightning-protocol parsers and formatters.

pub mod wayland;
pub mod wayland_wire;

#[cfg(test)]
mod tests;

use crate::transfers::PhotoDecoder;
use anyhow::Result;
use lightning_protocol::{uri_list, wire};
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

pub const MIME_UTF8_TEXT: &str = "text/plain;charset=utf-8";
pub const MIME_UTF8_STRING: &str = "UTF8_STRING";
pub const MIME_PLAIN_TEXT: &str = "text/plain";
pub const MIME_HTML: &str = "text/html";
pub const MIME_HTML_UTF8: &str = "text/html;charset=utf-8";
pub const MIME_PNG: &str = "image/png";
pub const MIME_URI_LIST: &str = "text/uri-list";
pub const MIME_GNOME_FILES: &str = "x-special/gnome-copied-files";
pub const MIME_OWNER_PREFIX: &str = "application/x-qemu-lightning-owner-";

/// Normalized clipboard representations exchanged between host desktop and guest.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ClipboardContent {
    pub text: Option<String>,
    pub html: Option<String>,
    pub png: Option<Vec<u8>>,
    pub files: Vec<PathBuf>,
}

impl ClipboardContent {
    pub fn is_empty(&self) -> bool {
        self.text.is_none()
            && self.html.is_none()
            && self.png.is_none()
            && self.files.is_empty()
    }
}

/// Observed state of the host desktop clipboard.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HostClipboardSnapshot {
    pub epoch: String,
    pub revision: u64,
    pub waiting: bool,
    /// True when the latest revision originated from a host application rather than the guest.
    pub from_host: bool,
    pub content: ClipboardContent,
}

/// Result of attempting to publish a guest clipboard selection to the host desktop.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PublishOutcome {
    Accepted(u64),
    Stale(HostClipboardSnapshot),
}

/// Toolkit-agnostic host desktop clipboard interface (Wayland DataControl or in-memory test mock).
pub trait HostClipboard: Send + Sync {
    fn snapshot(&self) -> Result<HostClipboardSnapshot>;
    fn publish(
        &self,
        expected_epoch: &str,
        expected_revision: u64,
        content: ClipboardContent,
    ) -> Result<PublishOutcome>;
}

/// Build the standard Wayland MIME list offered for a guest selection plus a private
/// per-session owner marker used to ignore the compositor's own selection echo.
pub fn offered_mimes(content: &ClipboardContent, owner_marker: &str) -> Vec<String> {
    let mut mimes = Vec::new();
    if !content.files.is_empty() {
        mimes.push(MIME_GNOME_FILES.to_owned());
        mimes.push(MIME_URI_LIST.to_owned());
    }
    if content.png.is_some() {
        mimes.push(MIME_PNG.to_owned());
    }
    if content.html.is_some() {
        mimes.push(MIME_HTML.to_owned());
        mimes.push(MIME_HTML_UTF8.to_owned());
    }
    if content.text.is_some() {
        mimes.push(MIME_UTF8_TEXT.to_owned());
        mimes.push(MIME_UTF8_STRING.to_owned());
        mimes.push(MIME_PLAIN_TEXT.to_owned());
    }
    if !mimes.is_empty() {
        mimes.push(owner_marker.to_owned());
    }
    mimes
}

/// Lazily serialize a clipboard representation for a Wayland `source.send(mime, fd)` request.
pub fn format_mime_payload(content: &ClipboardContent, mime: &str) -> Option<Vec<u8>> {
    match mime {
        MIME_GNOME_FILES | MIME_URI_LIST => {
            if content.files.is_empty() {
                return None;
            }
            let mut nul_paths = Vec::new();
            for path in &content.files {
                let s = path.to_str()?;
                if !s.starts_with('/') || s.contains('\0') {
                    return None;
                }
                nul_paths.extend_from_slice(s.as_bytes());
                nul_paths.push(0);
            }
            let formatted =
                uri_list::format_clipboard_file_uris(&nul_paths, mime == MIME_GNOME_FILES)?;
            Some(formatted.into_bytes())
        }
        MIME_PNG => content.png.clone(),
        MIME_HTML | MIME_HTML_UTF8 => content.html.as_ref().map(|h| h.as_bytes().to_vec()),
        MIME_UTF8_TEXT | MIME_UTF8_STRING | MIME_PLAIN_TEXT => {
            content.text.as_ref().map(|t| t.as_bytes().to_vec())
        }
        _ => None,
    }
}

/// Connect to the host Wayland compositor via `ext-data-control-v1` / `zwlr-data-control-v1`,
/// falling back to a local in-memory clipboard when running headless without Wayland.
pub fn connect_system_clipboard(decoder: Arc<dyn PhotoDecoder>) -> Arc<dyn HostClipboard> {
    match wayland::WaylandClipboard::connect_env(decoder) {
        Ok(wl) => Arc::new(wl),
        Err(_) => Arc::new(InMemoryClipboard::new()),
    }
}

/// Thread-safe in-memory host clipboard used in headless environments and deterministic tests.
pub struct InMemoryClipboard {
    state: Mutex<HostClipboardSnapshot>,
}

impl Default for InMemoryClipboard {
    fn default() -> Self {
        Self::new()
    }
}

impl InMemoryClipboard {
    pub fn new() -> Self {
        Self::with_epoch(uuid::Uuid::new_v4().to_string())
    }

    pub fn with_epoch(epoch: impl Into<String>) -> Self {
        Self {
            state: Mutex::new(HostClipboardSnapshot {
                epoch: epoch.into(),
                revision: 1,
                waiting: false,
                from_host: false,
                content: ClipboardContent::default(),
            }),
        }
    }

    /// Simulate a host desktop application copying new content onto the clipboard.
    pub fn set_host_content(&self, content: ClipboardContent) -> u64 {
        let mut guard = self.state.lock().unwrap();
        guard.revision += 1;
        guard.waiting = false;
        guard.from_host = true;
        guard.content = content;
        guard.revision
    }

    /// Return the latest published content regardless of origin.
    pub fn current_content(&self) -> ClipboardContent {
        self.state.lock().unwrap().content.clone()
    }
}

impl HostClipboard for InMemoryClipboard {
    fn snapshot(&self) -> Result<HostClipboardSnapshot> {
        let guard = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("Clipboard state unavailable"))?;
        Ok(guard.clone())
    }

    fn publish(
        &self,
        expected_epoch: &str,
        expected_revision: u64,
        content: ClipboardContent,
    ) -> Result<PublishOutcome> {
        validate_publish_content(&content)?;
        let mut guard = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("Clipboard state unavailable"))?;
        if guard.waiting || guard.epoch != expected_epoch || guard.revision != expected_revision {
            return Ok(PublishOutcome::Stale(guard.clone()));
        }
        guard.revision += 1;
        guard.from_host = false;
        guard.content = content;
        Ok(PublishOutcome::Accepted(guard.revision))
    }
}

pub fn validate_publish_content(content: &ClipboardContent) -> Result<()> {
    if let Some(text) = &content.text {
        anyhow::ensure!(
            text.len() <= wire::MAX_CLIPBOARD_BYTES,
            "Clipboard text exceeds transfer limit"
        );
    }
    if let Some(html) = &content.html {
        anyhow::ensure!(
            !html.is_empty() && html.len() <= wire::MAX_CLIPBOARD_HTML_BYTES,
            "Clipboard HTML exceeds transfer limit"
        );
    }
    if let Some(png) = &content.png {
        anyhow::ensure!(
            lightning_protocol::media::png_dimensions(png).is_some(),
            "Invalid clipboard PNG"
        );
    }
    anyhow::ensure!(
        content.files.len() <= wire::MAX_CLIPBOARD_FILES,
        "Too many clipboard files"
    );
    Ok(())
}
