//! Module: lightning.manager.clipboard
//! Purpose: Bridge GNOME/Mutter Wayland (wl_data_device) and X11 clipboards via HexTk into manager-core.
//! Created: 2026-12-26
//! Architecture: Prefers direct out-of-process Wayland DataControl when the compositor supports it;
//! on compositors like GNOME Mutter that only expose wl_data_device_manager v3, delegates reads and
//! writes to HexTk's focused-window Clipboard on the UI thread with zero idle timers.
use anyhow::Result;
use hextk::{
    application::ApplicationRuntime,
    clipboard::{Clipboard, ClipboardError, ClipboardRuntime, ClipboardStreamOpen},
    context::MainLoopHandle,
    gdk_desktop::GdkNativeDisplay,
    gdk_event::{GdkEventPayload, GdkEventType},
    selection_data::{SelectionTarget, SelectionTargetEntry, SelectionTargetFlags},
    Window,
};
use lightning_manager_core::{
    clipboard::{
        format_mime_payload, offered_mimes, validate_publish_content, wayland::WaylandClipboard,
        ClipboardContent, HostClipboard, HostClipboardSnapshot, InMemoryClipboard, PublishOutcome,
        MIME_GNOME_FILES, MIME_HTML, MIME_HTML_UTF8, MIME_OWNER_PREFIX, MIME_PLAIN_TEXT, MIME_PNG,
        MIME_URI_LIST, MIME_UTF8_STRING, MIME_UTF8_TEXT,
    },
    transfers::PhotoDecoder,
};
use lightning_protocol::{html, media, uri_list, wire};
use std::{
    io::{Cursor, Read},
    path::PathBuf,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

/// Minimum interval between opportunistic snapshot-triggered refreshes while focused.
const FOCUS_POLL_INTERVAL: Duration = Duration::from_millis(750);

struct SharedState {
    snapshot: HostClipboardSnapshot,
    pending_publish: Option<(u64, ClipboardContent)>,
    publish_gen: u64,
    completed_publish_gen: u64,
    last_refresh: Option<Instant>,
}

impl SharedState {
    fn publish_active(&self) -> bool {
        self.pending_publish.is_some() || self.publish_gen > self.completed_publish_gen
    }

    fn commit_host_refresh(
        &mut self,
        start_rev: u64,
        start_publish_gen: u64,
        content: ClipboardContent,
    ) -> bool {
        self.last_refresh = Some(Instant::now());
        if self.snapshot.revision != start_rev
            || self.publish_gen != start_publish_gen
            || self.publish_active()
        {
            return false;
        }
        // Never clobber an active guest clipboard selection with an empty host read.
        if !self.snapshot.from_host && !self.snapshot.content.is_empty() && content.is_empty() {
            return false;
        }
        if self.snapshot.content != content || !self.snapshot.from_host {
            self.snapshot.content = content;
            self.snapshot.from_host = true;
            self.snapshot.waiting = false;
            self.snapshot.revision += 1;
            return true;
        }
        false
    }
}

/// Host clipboard backed by HexTk's `Clipboard` (Wayland `wl_data_device` or X11 selection).
pub struct ToolkitClipboard {
    shared: Arc<Mutex<SharedState>>,
    focused: Arc<AtomicBool>,
    refreshing: Arc<AtomicBool>,
    trigger_refresh: Arc<dyn Fn() + Send + Sync>,
    trigger_publish: Arc<dyn Fn() + Send + Sync>,
}

/// Connect to the best available host clipboard backend for this desktop session.
pub fn connect(
    runtime: &ApplicationRuntime,
    desktop: &GdkNativeDisplay,
    window: &Window,
    decoder: Arc<dyn PhotoDecoder>,
) -> Arc<dyn HostClipboard> {
    if let Ok(wl) = WaylandClipboard::connect_env(decoder.clone()) {
        return Arc::new(wl);
    }
    match ToolkitClipboard::open(runtime, desktop, window, decoder) {
        Ok(cb) => Arc::new(cb),
        Err(error) => {
            eprintln!("Qemu clipboard: falling back to in-memory clipboard: {error}");
            Arc::new(InMemoryClipboard::new())
        }
    }
}

impl ToolkitClipboard {
    fn open(
        runtime: &ApplicationRuntime,
        desktop: &GdkNativeDisplay,
        window: &Window,
        decoder: Arc<dyn PhotoDecoder>,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let gdk_display = desktop.get_default_screen().get_display();
        let cb_runtime = ClipboardRuntime::native(runtime.context(), Rc::new(|| 0));
        let clipboard = cb_runtime.get_default(&gdk_display)?;

        let epoch = uuid::Uuid::new_v4().to_string();
        let owner_marker = format!("{MIME_OWNER_PREFIX}{epoch}");
        let shared = Arc::new(Mutex::new(SharedState {
            snapshot: HostClipboardSnapshot {
                epoch,
                revision: 1,
                waiting: false,
                from_host: false,
                content: ClipboardContent::default(),
            },
            pending_publish: None,
            publish_gen: 0,
            completed_publish_gen: 0,
            last_refresh: None,
        }));
        let focused = Arc::new(AtomicBool::new(true));
        let refreshing = Arc::new(AtomicBool::new(false));

        // Keep the HexTk Clipboard handle on the UI thread via a thread-local slot.
        thread_local! {
            static UI_CLIPBOARD: std::cell::RefCell<Option<(Clipboard, String, Arc<dyn PhotoDecoder>)>> =
                const { std::cell::RefCell::new(None) };
        }
        UI_CLIPBOARD.replace(Some((clipboard.clone(), owner_marker, decoder)));

        let loop_handle: MainLoopHandle = runtime.main_loop().handle();

        let refresh_shared = Arc::clone(&shared);
        let refresh_busy = Arc::clone(&refreshing);
        let refresh_loop = loop_handle.clone();
        let trigger_refresh: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            if refresh_busy.swap(true, Ordering::AcqRel) {
                return;
            }
            let shared = Arc::clone(&refresh_shared);
            let busy = Arc::clone(&refresh_busy);
            if refresh_loop
                .post(move || {
                    UI_CLIPBOARD.with_borrow(|slot| {
                        let Some((cb, marker, decoder)) = slot.as_ref() else {
                            busy.store(false, Ordering::Release);
                            return;
                        };
                        let cb = cb.clone();
                        let marker = marker.clone();
                        let decoder = Arc::clone(decoder);
                        let shared = Arc::clone(&shared);
                        let task_busy = Arc::clone(&busy);
                        if !spawn_on_ui(async move {
                            refresh_from_toolkit(&cb, &marker, decoder.as_ref(), &shared).await;
                            task_busy.store(false, Ordering::Release);
                        }) {
                            busy.store(false, Ordering::Release);
                        }
                    });
                })
                .is_err()
            {
                refresh_busy.store(false, Ordering::Release);
            }
        });

        let pub_shared = Arc::clone(&shared);
        let pub_loop = loop_handle.clone();
        let trigger_publish: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
            let shared = Arc::clone(&pub_shared);
            let _ = pub_loop.post(move || {
                let pending = shared
                    .lock()
                    .ok()
                    .and_then(|mut g| g.pending_publish.take());
                let Some((publish_gen, content)) = pending else {
                    return;
                };
                UI_CLIPBOARD.with_borrow(|slot| {
                    let Some((cb, marker, _)) = slot.as_ref() else {
                        if let Ok(mut g) = shared.lock() {
                            g.completed_publish_gen = g.completed_publish_gen.max(publish_gen);
                        }
                        return;
                    };
                    let cb = cb.clone();
                    let marker = marker.clone();
                    let task_shared = Arc::clone(&shared);
                    if !spawn_on_ui(async move {
                        publish_to_toolkit(&cb, &marker, publish_gen, content, &task_shared).await;
                    }) {
                        if let Ok(mut g) = shared.lock() {
                            g.completed_publish_gen = g.completed_publish_gen.max(publish_gen);
                        }
                    }
                });
            });
        });

        // Refresh immediately whenever the manager window gains focus or user pointer/click enters
        // (user switched from a host app after pressing Ctrl+C).
        const GDK_WINDOW_STATE_FOCUSED: u32 = 1 << 7;
        let focus_flag = Arc::clone(&focused);
        let focus_refresh = Arc::clone(&trigger_refresh);
        window.widget().connect_event(move |event| {
            match event.event.payload() {
                GdkEventPayload::Focus { in_ } => {
                    focus_flag.store(*in_, Ordering::Release);
                    if *in_ {
                        focus_refresh();
                    }
                }
                GdkEventPayload::WindowState {
                    changed_mask,
                    new_window_state,
                } if *changed_mask & GDK_WINDOW_STATE_FOCUSED != 0 => {
                    let is_focused = *new_window_state & GDK_WINDOW_STATE_FOCUSED != 0;
                    focus_flag.store(is_focused, Ordering::Release);
                    if is_focused {
                        focus_refresh();
                    }
                }
                GdkEventPayload::Crossing { .. }
                    if event.event.get_event_type() == GdkEventType::EnterNotify =>
                {
                    focus_flag.store(true, Ordering::Release);
                    focus_refresh();
                }
                GdkEventPayload::Button { .. }
                    if event.event.get_event_type() == GdkEventType::ButtonPress =>
                {
                    focus_flag.store(true, Ordering::Release);
                    focus_refresh();
                }
                _ => {}
            }
            false
        })?;
        (trigger_refresh)();

        Ok(Self {
            shared,
            focused,
            refreshing,
            trigger_refresh,
            trigger_publish,
        })
    }
}

fn spawn_on_ui(future: impl std::future::Future<Output = ()> + 'static) -> bool {
    // HexTk's MainLoopHandle::post always executes on the MainContext thread; drive the
    // clipboard future on that same context via `spawn_local`.
    UI_CONTEXT.with_borrow(|slot| {
        if let Some(ctx) = slot.as_ref() {
            ctx.spawn_local(future);
            true
        } else {
            false
        }
    })
}

thread_local! {
    static UI_CONTEXT: std::cell::RefCell<Option<hextk::context::MainContext>> =
        const { std::cell::RefCell::new(None) };
}

pub fn init_context(runtime: &ApplicationRuntime) {
    UI_CONTEXT.replace(Some(runtime.context()));
}

async fn refresh_from_toolkit(
    clipboard: &Clipboard,
    owner_marker: &str,
    decoder: &dyn PhotoDecoder,
    shared: &Arc<Mutex<SharedState>>,
) {
    let (start_rev, start_publish_gen) = match shared.lock() {
        Ok(guard) => {
            if guard.publish_active() {
                return;
            }
            (guard.snapshot.revision, guard.publish_gen)
        }
        Err(_) => return,
    };
    let Ok(targets) = clipboard.request_targets().await else {
        if let Ok(mut guard) = shared.lock() {
            guard.last_refresh = Some(Instant::now());
        }
        return;
    };
    let names: Vec<String> = targets.iter().map(|t| t.name().to_owned()).collect();
    if names.iter().any(|name| name == owner_marker) {
        if let Ok(mut guard) = shared.lock() {
            guard.last_refresh = Some(Instant::now());
        }
        return;
    }

    let mut content = ClipboardContent::default();

    // Files (prefer x-special/gnome-copied-files, then text/uri-list).
    if let Some((mime, is_gnome)) = pick_file_mime(&names) {
        if let Ok(target) = SelectionTarget::new(mime) {
            if let Ok(data) = clipboard.request_contents(target).await {
                if let Some(bytes) = data.data() {
                    let paths = uri_list::parse_clipboard_file_uris(
                        bytes,
                        is_gnome,
                        wire::MAX_CLIPBOARD_FILES,
                    );
                    content.files = paths.into_iter().map(PathBuf::from).collect();
                }
            }
        }
    }

    // HTML.
    if let Some(mime) = pick_html_mime(&names) {
        if let Ok(target) = SelectionTarget::new(mime) {
            if let Ok(data) = clipboard.request_contents(target).await {
                if let Some(bytes) = data.data() {
                    if bytes.len() <= wire::MAX_CLIPBOARD_HTML_BYTES {
                        content.html = html::decode_clipboard_html(bytes);
                    }
                }
            }
        }
    }

    // Image (PNG directly, or other common photo formats transcoded to PNG).
    if let Some((mime, is_png)) = pick_photo_mime(&names) {
        if let Ok(target) = SelectionTarget::new(mime) {
            if let Ok(data) = clipboard.request_contents(target).await {
                if let Some(bytes) = data.data() {
                    if bytes.len() <= wire::MAX_CLIPBOARD_PNG_BYTES {
                        if is_png {
                            if let Some(trimmed) = media::trim_png_to_iend(bytes) {
                                content.png = Some(trimmed.to_vec());
                            }
                        } else if media::valid_encoded_photo(bytes) {
                            if let Ok(decoded) = decoder.decode_to_png(bytes) {
                                if let Some(trimmed) = media::trim_png_to_iend(&decoded) {
                                    content.png = Some(trimmed.to_vec());
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Plain UTF-8 text.
    if let Some(mime) = pick_text_mime(&names) {
        if let Ok(target) = SelectionTarget::new(mime) {
            if let Ok(data) = clipboard.request_contents(target).await {
                if let Some(bytes) = data.data() {
                    if let Ok(text) = std::str::from_utf8(bytes) {
                        if text.len() <= wire::MAX_CLIPBOARD_BYTES {
                            content.text = Some(text.to_owned());
                        }
                    }
                }
            }
        }
    }

    if let Ok(mut guard) = shared.lock() {
        guard.commit_host_refresh(start_rev, start_publish_gen, content);
    }
}

async fn publish_to_toolkit(
    clipboard: &Clipboard,
    owner_marker: &str,
    publish_gen: u64,
    content: ClipboardContent,
    shared: &Arc<Mutex<SharedState>>,
) {
    let mimes = offered_mimes(&content, owner_marker);
    if mimes.is_empty() {
        let _ = clipboard.clear().await;
        if let Ok(mut guard) = shared.lock() {
            guard.completed_publish_gen = guard.completed_publish_gen.max(publish_gen);
            guard.last_refresh = Some(Instant::now());
        }
        return;
    }
    let entries: Vec<SelectionTargetEntry> = mimes
        .iter()
        .filter_map(|mime| {
            SelectionTargetEntry::new(mime, SelectionTargetFlags::from_bits_retain(0), 0).ok()
        })
        .collect();
    if entries.is_empty() {
        if let Ok(mut guard) = shared.lock() {
            guard.completed_publish_gen = guard.completed_publish_gen.max(publish_gen);
        }
        return;
    }
    let marker: Arc<str> = Arc::from(owner_marker);
    let payload = Arc::new(content);
    let stream_open: ClipboardStreamOpen = Arc::new(move |target: &SelectionTarget| {
        let bytes = if target.name() == marker.as_ref() {
            b"1".to_vec()
        } else {
            format_mime_payload(&payload, target.name()).ok_or_else(|| {
                ClipboardError::new(
                    hextk::error::ErrorDomain::Io,
                    hextk::error::ErrorKind::Unavailable,
                    "clipboard: unsupported target",
                )
            })?
        };
        if target.name() != marker.as_ref() {
            eprintln!(
                "Qemu clipboard: serving {} ({} bytes) to host",
                target.name(),
                bytes.len()
            );
        }
        Ok(Box::new(Cursor::new(bytes)) as Box<dyn Read + Send>)
    });
    // Use `set_with_stream` so HexTk's Wayland thread serves WL_DATA_SOURCE_EVENT_SEND
    // directly via its pipe scheduler even while Qemu-Lightning is unfocused.
    let claimed = clipboard.set_with_stream(entries, stream_open, None).await;
    eprintln!(
        "Qemu clipboard: published gen={publish_gen} mimes={:?} claimed={claimed:?}",
        mimes
            .iter()
            .filter(|m| m.as_str() != owner_marker)
            .collect::<Vec<_>>()
    );
    if let Ok(mut guard) = shared.lock() {
        guard.completed_publish_gen = guard.completed_publish_gen.max(publish_gen);
        guard.last_refresh = Some(Instant::now());
    }
}

fn has_mime(names: &[String], want: &str) -> bool {
    names.iter().any(|m| m.eq_ignore_ascii_case(want))
}

fn pick_file_mime(names: &[String]) -> Option<(&'static str, bool)> {
    if has_mime(names, MIME_GNOME_FILES) {
        Some((MIME_GNOME_FILES, true))
    } else if has_mime(names, MIME_URI_LIST) {
        Some((MIME_URI_LIST, false))
    } else {
        None
    }
}

fn pick_html_mime(names: &[String]) -> Option<&'static str> {
    [MIME_HTML, MIME_HTML_UTF8]
        .into_iter()
        .find(|m| has_mime(names, m))
}

fn pick_photo_mime(names: &[String]) -> Option<(&'static str, bool)> {
    if has_mime(names, MIME_PNG) {
        return Some((MIME_PNG, true));
    }
    [
        "image/jpeg",
        "image/webp",
        "image/bmp",
        "image/tiff",
        "image/avif",
        "image/heif",
        "image/heic",
    ]
    .into_iter()
    .find(|m| has_mime(names, m))
    .map(|m| (m, false))
}

fn pick_text_mime(names: &[String]) -> Option<&'static str> {
    [MIME_UTF8_TEXT, MIME_UTF8_STRING, MIME_PLAIN_TEXT]
        .into_iter()
        .find(|m| has_mime(names, m))
}

impl HostClipboard for ToolkitClipboard {
    fn snapshot(&self) -> Result<HostClipboardSnapshot> {
        let (snap, should_refresh) = {
            let guard = self
                .shared
                .lock()
                .map_err(|_| anyhow::anyhow!("Clipboard state unavailable"))?;
            let due = guard
                .last_refresh
                .is_none_or(|when| when.elapsed() >= FOCUS_POLL_INTERVAL);
            let should = self.focused.load(Ordering::Acquire)
                && !guard.publish_active()
                && due
                && !self.refreshing.load(Ordering::Acquire);
            (guard.snapshot.clone(), should)
        };
        if should_refresh {
            (self.trigger_refresh)();
        }
        Ok(snap)
    }

    fn publish(
        &self,
        expected_epoch: &str,
        expected_revision: u64,
        content: ClipboardContent,
    ) -> Result<PublishOutcome> {
        validate_publish_content(&content)?;
        let (revision, publish_gen) = {
            let mut guard = self
                .shared
                .lock()
                .map_err(|_| anyhow::anyhow!("Clipboard state unavailable"))?;
            if guard.snapshot.waiting
                || guard.snapshot.epoch != expected_epoch
                || guard.snapshot.revision != expected_revision
            {
                return Ok(PublishOutcome::Stale(guard.snapshot.clone()));
            }
            guard.snapshot.revision += 1;
            guard.snapshot.from_host = false;
            guard.snapshot.content = content.clone();
            guard.publish_gen = guard.publish_gen.saturating_add(1);
            guard.pending_publish = Some((guard.publish_gen, content.clone()));
            guard.last_refresh = Some(Instant::now());
            (guard.snapshot.revision, guard.publish_gen)
        };
        eprintln!(
            "Qemu clipboard: guest publish accepted rev={revision} gen={publish_gen} text={} html={} png={} files={}",
            content.text.as_ref().map_or(0, String::len),
            content.html.as_ref().map_or(0, String::len),
            content.png.as_ref().map_or(0, Vec::len),
            content.files.len(),
        );
        (self.trigger_publish)();
        Ok(PublishOutcome::Accepted(revision))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_expected_clipboard_mimes_for_files_text_html_and_photos() {
        let nautilus_copy = vec![
            "x-special/gnome-copied-files".to_owned(),
            "text/uri-list".to_owned(),
            "text/plain;charset=utf-8".to_owned(),
        ];
        assert_eq!(
            pick_file_mime(&nautilus_copy),
            Some((MIME_GNOME_FILES, true))
        );
        assert_eq!(pick_text_mime(&nautilus_copy), Some(MIME_UTF8_TEXT));
        assert_eq!(pick_photo_mime(&nautilus_copy), None);

        let uri_only = vec!["text/uri-list".to_owned()];
        assert_eq!(pick_file_mime(&uri_only), Some((MIME_URI_LIST, false)));

        let rich = vec![
            "text/html".to_owned(),
            "image/jpeg".to_owned(),
            "UTF8_STRING".to_owned(),
        ];
        assert_eq!(pick_html_mime(&rich), Some(MIME_HTML));
        assert_eq!(pick_photo_mime(&rich), Some(("image/jpeg", false)));
        assert_eq!(pick_text_mime(&rich), Some(MIME_UTF8_STRING));
    }

    #[test]
    fn stale_host_refresh_never_clobbers_newer_guest_publish() {
        let mut state = SharedState {
            snapshot: HostClipboardSnapshot {
                epoch: "epoch-1".to_owned(),
                revision: 2,
                waiting: false,
                from_host: true,
                content: ClipboardContent {
                    text: Some("old host".to_owned()),
                    ..Default::default()
                },
            },
            pending_publish: None,
            publish_gen: 0,
            completed_publish_gen: 0,
            last_refresh: None,
        };
        let start_rev = state.snapshot.revision;
        let start_pub = state.publish_gen;

        // Guest publishes while the host refresh was in flight.
        state.snapshot.revision += 1;
        state.snapshot.from_host = false;
        state.snapshot.content = ClipboardContent {
            text: Some("from guest".to_owned()),
            ..Default::default()
        };
        state.publish_gen = 1;
        state.pending_publish = Some((1, state.snapshot.content.clone()));

        assert!(!state.commit_host_refresh(
            start_rev,
            start_pub,
            ClipboardContent {
                text: Some("old host".to_owned()),
                ..Default::default()
            }
        ));
        assert_eq!(state.snapshot.revision, 3);
        assert!(!state.snapshot.from_host);
        assert_eq!(state.snapshot.content.text.as_deref(), Some("from guest"));

        // Even after publish completes, an empty host read must not wipe the guest clipboard.
        state.pending_publish = None;
        state.completed_publish_gen = 1;
        assert!(!state.commit_host_refresh(3, 1, ClipboardContent::default()));
        assert_eq!(state.snapshot.content.text.as_deref(), Some("from guest"));

        // A genuinely new non-empty host selection does replace the guest clipboard.
        assert!(state.commit_host_refresh(
            3,
            1,
            ClipboardContent {
                text: Some("new host".to_owned()),
                ..Default::default()
            }
        ));
        assert_eq!(state.snapshot.revision, 4);
        assert!(state.snapshot.from_host);
        assert_eq!(state.snapshot.content.text.as_deref(), Some("new host"));
    }
}
