//! Synchronize one Windows clipboard ownership change as a bundle of formats.
//! The UI thread owns the helper HWND and executes all brief Win32 clipboard
//! open/read/publish operations via WM_CLIPBOARD_OP. A background worker handles
//! blocking network I/O, file reads, and WIC image conversions.
use super::{
    clipboard_html, clipboard_image,
    virtual_stream::{self, VirtualEntry, VirtualFilesData},
    win32::{
        clipboard::{self, ClipboardSession, CF_DIB, CF_DIBV5, CF_UNICODETEXT},
        com::{self, CoInitGuard, ComPtr, OleInitGuard},
        ffi,
        shell_drop,
        window as w32, GlobalBuffer, Hwnd,
    },
    wire, Client,
};
use std::{
    io::{self, Write},
    path::PathBuf,
    sync::{
        atomic::{AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

#[cfg(test)]
use std::fs;

const POLL_READY: Duration = Duration::from_millis(200);
const POLL_DISABLED: Duration = Duration::from_secs(2);

struct Formats {
    html: u32,
    png: u32,
    shell_id_list: u32,
    photos: Vec<u32>,
}

impl Formats {
    fn new() -> Self {
        let png = clipboard::register_format("PNG");
        let photos = [
            "image/png",
            "JFIF",
            "JPEG",
            "image/jpeg",
            "image/bmp",
            "GIF",
            "image/gif",
            "TIFF",
            "image/tiff",
            "WebP",
            "image/webp",
            "image/heic",
            "image/heif",
            "image/avif",
            "image/jxl",
            "image/jp2",
            "image/jpx",
            "image/j2k",
            "image/x-adobe-dng",
            "image/x-canon-cr2",
            "image/x-nikon-nef",
        ]
        .map(clipboard::register_format);
        Self {
            html: clipboard::register_format("HTML Format"),
            png,
            shell_id_list: shell_drop::register_shell_id_list_format(),
            photos: [png]
                .into_iter()
                .chain(photos)
                .chain([CF_DIBV5, CF_DIB])
                .filter(|id| *id != 0)
                .collect(),
        }
    }
}

fn photo_limit(id: u32) -> usize {
    if id == CF_DIB || id == CF_DIBV5 {
        clipboard_image::MAX_DIB_BYTES
    } else {
        wire::MAX_CLIPBOARD_PNG_BYTES + 16
    }
}

fn windows_text(text: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity((text.len() + 1) * 2);
    let mut previous = 0;
    for word in text.encode_utf16() {
        if word == 10 && previous != 13 {
            bytes.extend_from_slice(&13u16.to_le_bytes());
        }
        bytes.extend_from_slice(&word.to_le_bytes());
        previous = word;
    }
    bytes.extend_from_slice(&[0, 0]);
    bytes
}

fn unicode_text(bytes: &[u8]) -> Option<String> {
    let words: Vec<_> = bytes
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let end = words.iter().position(|w| *w == 0)?;
    String::from_utf16(&words[..end])
        .ok()
        .map(|s| s.replace("\r\n", "\n"))
        .filter(|s| wire::valid_clipboard_text(s))
}

enum Photo {
    Png(Vec<u8>),
    Encoded(Vec<u8>),
}

fn normalize_photo(mut bytes: Vec<u8>) -> io::Result<Photo> {
    if wire::png_dimensions(&bytes).is_some() {
        // GlobalSize can include trailing alignment bytes. Keep precisely the
        // original PNG, including its color profile, through the IEND chunk.
        let Some(end) = wire::png_iend_end(&bytes) else {
            return Err(wire::fail("Incomplete clipboard PNG"));
        };
        bytes.truncate(end);
        clipboard_image::decode(&bytes)?;
        return Ok(Photo::Png(bytes));
    }
    if clipboard_image::dib_signature(&bytes) {
        return clipboard_image::dib_to_png(&bytes).map(Photo::Png);
    }
    if !wire::valid_encoded_photo(&bytes) {
        return Err(wire::fail("Unsupported photo data"));
    }
    match clipboard_image::decode(&bytes).and_then(clipboard_image::Pixels::into_png) {
        Ok(png) => Ok(Photo::Png(png)),
        Err(_) => Ok(Photo::Encoded(bytes)),
    }
}

fn stale() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "Clipboard ownership changed")
}

struct RawSnapshot {
    sequence: u32,
    empty: bool,
    text: Option<String>,
    html: Option<String>,
    drop_paths: Vec<PathBuf>,
    first_photo: Option<(u32, Vec<u8>)>,
    fallback_photos: Vec<u32>,
}

enum PublishOutcome {
    Stale,
    Published(u32),
    PartialFailure(u32),
    OpenFailed,
}

fn capture_raw(window: Hwnd, formats: &Formats, rich: bool) -> io::Result<RawSnapshot> {
    let session = ClipboardSession::open(window)?;
    if session.is_empty()? {
        return Ok(RawSnapshot {
            sequence: clipboard::sequence_number(),
            empty: true,
            text: Some(String::new()),
            html: None,
            drop_paths: Vec::new(),
            first_photo: None,
            fallback_photos: Vec::new(),
        });
    }
    // Explorer may also offer delayed text and thumbnails. A failed render
    // of either must not prevent us from copying its actual file selection.
    if rich {
        if let Some(drop) = session.raw_hdrop() {
            let paths = shell_drop::paths_from_drop(drop, wire::MAX_CLIPBOARD_FILES);
            if !paths.is_empty() {
                return Ok(RawSnapshot {
                    sequence: clipboard::sequence_number(), empty: false,
                    text: None, html: None, drop_paths: paths,
                    first_photo: None, fallback_photos: Vec::new(),
                });
            }
        }
    }
    let mut text = session
        .read_bytes(CF_UNICODETEXT, wire::MAX_CLIPBOARD_BYTES * 4 + 16)?
        .as_deref()
        .and_then(unicode_text);
    let mut html = None;
    let drop_paths = Vec::new();
    let mut first_photo = None;
    let mut fallback_photos = Vec::new();
    if rich {
        html = session
            .read_bytes(formats.html, wire::MAX_CLIPBOARD_HTML_BYTES + 65536)?
            .as_deref()
            .and_then(clipboard_html::fragment)
            .map(str::to_owned);
        if text.is_none() {
            text = html.as_deref().and_then(clipboard_html::plain);
        }
        // Snapshot the highest-priority available photo inside this single
        // OpenClipboard call and record only remaining present fallback IDs.
        for &id in &formats.photos {
            if session.is_available(id) {
                if first_photo.is_none() {
                    if let Some(bytes) = session.read_bytes(id, photo_limit(id))? {
                        first_photo = Some((id, bytes));
                    }
                } else {
                    fallback_photos.push(id);
                }
            }
        }
    }
    Ok(RawSnapshot {
        sequence: clipboard::sequence_number(),
        empty: false,
        text,
        html,
        drop_paths,
        first_photo,
        fallback_photos,
    })
}

fn read_format_if_current(
    window: Hwnd,
    expected: u32,
    format: u32,
    limit: usize,
) -> io::Result<Option<Vec<u8>>> {
    let session = ClipboardSession::open(window)?;
    if clipboard::sequence_number() != expected {
        return Err(stale());
    }
    session.read_bytes(format, limit)
}

fn publish_on_thread(
    window: Hwnd,
    expected: u32,
    items: Vec<(u32, GlobalBuffer)>,
) -> PublishOutcome {
    let Ok(session) = ClipboardSession::open(window) else {
        return PublishOutcome::OpenFailed;
    };
    if clipboard::sequence_number() != expected {
        return PublishOutcome::Stale;
    }
    if session.empty().is_err() {
        return PublishOutcome::OpenFailed;
    }
    for (format, memory) in items {
        if session.set_buffer(format, memory).is_err() {
            // Retry from the host revision; don't echo a partial publication.
            return PublishOutcome::PartialFailure(clipboard::sequence_number());
        }
    }
    PublishOutcome::Published(clipboard::sequence_number())
}

trait ClipboardOps {
    fn capture_raw(&self, formats: &Arc<Formats>, rich: bool) -> io::Result<RawSnapshot>;
    fn read_format(&self, expected: u32, format: u32, limit: usize) -> io::Result<Option<Vec<u8>>>;
    fn publish(&self, expected: u32, items: Vec<(u32, GlobalBuffer)>)
        -> io::Result<PublishOutcome>;
}

enum ClipRequest {
    Capture {
        formats: Arc<Formats>,
        rich: bool,
        reply: mpsc::SyncSender<io::Result<RawSnapshot>>,
    },
    ReadFormat {
        expected: u32,
        format: u32,
        limit: usize,
        reply: mpsc::SyncSender<io::Result<Option<Vec<u8>>>>,
    },
    Publish {
        expected: u32,
        items: Vec<(u32, GlobalBuffer)>,
        reply: mpsc::SyncSender<PublishOutcome>,
    },
}

const WM_OLE_CLIP_CMD: u32 = 0x8010;

enum OleClipCmd {
    Publish {
        expected: u32,
        client: Client,
        entries: Vec<VirtualEntry>,
        extra_formats: Vec<(u16, Vec<u8>)>,
        reply: mpsc::SyncSender<PublishOutcome>,
    },
    IsCurrent {
        reply: mpsc::SyncSender<bool>,
    },
    Shutdown,
}

struct OleClipHandler {
    rx: mpsc::Receiver<OleClipCmd>,
    current: Option<ComPtr>,
}

impl w32::WindowHandler for OleClipHandler {
    fn on_custom_message(
        &mut self,
        window: Hwnd,
        message: u32,
        _wparam: usize,
        _lparam: isize,
    ) -> bool {
        if message != WM_OLE_CLIP_CMD {
            return false;
        }
        while let Ok(cmd) = self.rx.try_recv() {
            match cmd {
                OleClipCmd::Publish {
                    expected,
                    client,
                    entries,
                    extra_formats,
                    reply,
                } => {
                    let still_ours = self
                        .current
                        .as_ref()
                        .is_some_and(com::ole_is_current_clipboard);
                    let outcome = if clipboard::sequence_number() != expected && !still_ours {
                        PublishOutcome::Stale
                    } else {
                        let count = entries.len();
                        let data = com::create_virtual_data_object(VirtualFilesData::new(
                            client,
                            entries,
                            extra_formats,
                            Vec::new(),
                        ));
                        match com::ole_set_clipboard(&data) {
                            Ok(()) => {
                                self.current = Some(data);
                                super::ole_drag::log_drag(&format!(
                                    "clipboard virtual published {count} entry(s)"
                                ));
                                PublishOutcome::Published(clipboard::sequence_number())
                            }
                            Err(err) => {
                                super::ole_drag::log_drag(&format!(
                                    "clipboard virtual publish failed: {err}"
                                ));
                                PublishOutcome::OpenFailed
                            }
                        }
                    };
                    let _ = reply.send(outcome);
                }
                OleClipCmd::IsCurrent { reply } => {
                    let cur = self
                        .current
                        .as_ref()
                        .is_some_and(com::ole_is_current_clipboard);
                    if !cur {
                        self.current = None;
                    }
                    let _ = reply.send(cur);
                }
                OleClipCmd::Shutdown => {
                    self.current = None;
                    let _ = w32::post_message(window, w32::WM_CLOSE, 0, 0);
                    return true;
                }
            }
        }
        true
    }
}

/// Dedicated OLE STA thread for `OleSetClipboard` virtual file streaming so multi-GB
/// `Ctrl+V` pastes in Windows Explorer never block `QemuTransferWindow`.
#[derive(Clone)]
struct OleClipboard {
    hwnd: Hwnd,
    tx: mpsc::Sender<OleClipCmd>,
}

impl OleClipboard {
    fn start() -> Option<Self> {
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        thread::spawn(move || {
            let Ok(_ole) = OleInitGuard::init() else {
                let _ = ready_tx.send(None);
                return;
            };
            const CLASS: &str = "QemuOleClipboardWindow";
            let _ = w32::register_class::<OleClipHandler>(CLASS, false);
            let Ok(hwnd) = w32::create_window(
                0,
                CLASS,
                "",
                0,
                0,
                0,
                0,
                0,
                Hwnd::from_raw(ffi::HWND_MESSAGE),
                0,
            ) else {
                let _ = ready_tx.send(None);
                return;
            };
            w32::attach_handler(
                hwnd,
                Box::new(OleClipHandler {
                    rx,
                    current: None,
                }),
            );
            let _ = ready_tx.send(Some(hwnd));
            w32::run_message_loop();
        });
        let hwnd = ready_rx.recv().ok().flatten()?;
        Some(Self { hwnd, tx })
    }

    fn publish(
        &self,
        expected: u32,
        client: Client,
        entries: Vec<VirtualEntry>,
        extra_formats: Vec<(u16, Vec<u8>)>,
    ) -> io::Result<PublishOutcome> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx
            .send(OleClipCmd::Publish {
                expected,
                client,
                entries,
                extra_formats,
                reply,
            })
            .map_err(|_| wire::fail("OLE clipboard thread closed"))?;
        w32::post_message(self.hwnd, WM_OLE_CLIP_CMD, 0, 0)?;
        rx.recv()
            .map_err(|_| wire::fail("OLE clipboard thread closed"))
    }

    /// Returns `Some(true)` when our virtual `IDataObject` currently owns the clipboard,
    /// `Some(false)` when another app took ownership, or `None` if the OLE STA is actively
    /// busy serving a streaming `IStream::CopyTo` paste to Windows Explorer.
    fn check_current(&self) -> Option<bool> {
        let (reply, rx) = mpsc::sync_channel(1);
        self.tx.send(OleClipCmd::IsCurrent { reply }).ok()?;
        w32::post_message(self.hwnd, WM_OLE_CLIP_CMD, 0, 0).ok()?;
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(cur) => Some(cur),
            Err(mpsc::RecvTimeoutError::Timeout) => None,
            Err(mpsc::RecvTimeoutError::Disconnected) => Some(false),
        }
    }

    fn shutdown(&self) {
        if self.tx.send(OleClipCmd::Shutdown).is_ok() {
            let _ = w32::post_message(self.hwnd, WM_OLE_CLIP_CMD, 0, 0);
        }
    }
}

struct BridgeState {
    hwnd: Option<Hwnd>,
    pending: Option<ClipRequest>,
}

#[derive(Clone)]
struct UiBridge(Arc<Mutex<BridgeState>>);

impl UiBridge {
    fn new(hwnd: Hwnd) -> Self {
        Self(Arc::new(Mutex::new(BridgeState {
            hwnd: Some(hwnd),
            pending: None,
        })))
    }

    fn is_open(&self) -> bool {
        self.0.lock().is_ok_and(|state| state.hwnd.is_some())
    }

    fn close(&self) {
        if let Ok(mut state) = self.0.lock() {
            state.hwnd = None;
            state.pending = None;
        }
    }

    fn dispatch<T>(&self, make: impl FnOnce(mpsc::SyncSender<T>) -> ClipRequest) -> io::Result<T> {
        let (tx, rx) = mpsc::sync_channel(1);
        {
            let mut state = self
                .0
                .lock()
                .map_err(|_| wire::fail("Clipboard window unavailable"))?;
            let Some(hwnd) = state.hwnd else {
                return Err(wire::fail("Clipboard window closed"));
            };
            state.pending = Some(make(tx));
            // PostMessageW is non-blocking; the UI thread executes the Win32
            // clipboard operation outside this lock so WM_DESTROY never deadlocks.
            if let Err(error) = w32::post_message(hwnd, super::window::WM_CLIPBOARD_OP, 0, 0) {
                state.pending = None;
                return Err(error);
            }
        }
        rx.recv()
            .map_err(|_| wire::fail("Clipboard window closed"))
    }

    fn handle_message(&self, window: Hwnd) {
        let request = self
            .0
            .lock()
            .ok()
            .and_then(|mut state| state.pending.take());
        let Some(request) = request else {
            return;
        };
        match request {
            ClipRequest::Capture {
                formats,
                rich,
                reply,
            } => {
                let _ = reply.send(capture_raw(window, &formats, rich));
            }
            ClipRequest::ReadFormat {
                expected,
                format,
                limit,
                reply,
            } => {
                let _ = reply.send(read_format_if_current(window, expected, format, limit));
            }
            ClipRequest::Publish {
                expected,
                items,
                reply,
            } => {
                let _ = reply.send(publish_on_thread(window, expected, items));
            }
        }
    }
}

impl ClipboardOps for UiBridge {
    fn capture_raw(&self, formats: &Arc<Formats>, rich: bool) -> io::Result<RawSnapshot> {
        self.dispatch(|reply| ClipRequest::Capture {
            formats: formats.clone(),
            rich,
            reply,
        })?
    }

    fn read_format(&self, expected: u32, format: u32, limit: usize) -> io::Result<Option<Vec<u8>>> {
        self.dispatch(|reply| ClipRequest::ReadFormat {
            expected,
            format,
            limit,
            reply,
        })?
    }

    fn publish(
        &self,
        expected: u32,
        items: Vec<(u32, GlobalBuffer)>,
    ) -> io::Result<PublishOutcome> {
        self.dispatch(|reply| ClipRequest::Publish {
            expected,
            items,
            reply,
        })
    }
}

#[cfg(test)]
fn snapshot(
    ops: &impl ClipboardOps,
    formats: &Arc<Formats>,
    rich: bool,
) -> io::Result<(u32, Option<wire::ClipboardBundle>)> {
    let (observed, bundle, _) = snapshot_with_files(ops, formats, rich)?;
    Ok((observed, bundle))
}

fn snapshot_with_files(
    ops: &impl ClipboardOps,
    formats: &Arc<Formats>,
    rich: bool,
) -> io::Result<(u32, Option<wire::ClipboardBundle>, Vec<PathBuf>)> {
    let raw = ops.capture_raw(formats, rich)?;
    let observed = raw.sequence;
    if raw.empty {
        let bundle = wire::ClipboardBundle {
            text: raw.text,
            ..Default::default()
        };
        let valid = bundle.validate().is_ok();
        return Ok((observed, valid.then_some(bundle), Vec::new()));
    }
    let mut bundle = wire::ClipboardBundle {
        text: if !raw.drop_paths.is_empty() && raw.html.is_none() {
            None
        } else {
            raw.text
        },
        html: raw.html,
        png: None,
        encoded_photo: None,
        files: Vec::new(),
    };
    if rich {
        let mut apply_photo = |id: u32, bytes: Vec<u8>| {
            let dib = id == CF_DIB || id == CF_DIBV5;
            let photo = if dib {
                clipboard_image::dib_to_png(&bytes).map(Photo::Png)
            } else {
                normalize_photo(bytes)
            };
            match photo {
                Ok(Photo::Png(png)) => {
                    bundle.png = Some(png);
                    bundle.encoded_photo = None;
                    true
                }
                Ok(Photo::Encoded(bytes)) if bundle.encoded_photo.is_none() => {
                    bundle.encoded_photo = Some(bytes);
                    false
                }
                _ => false,
            }
        };
        let mut resolved = false;
        if let Some((id, bytes)) = raw.first_photo {
            resolved = apply_photo(id, bytes);
        }
        if !resolved {
            for id in raw.fallback_photos {
                if let Some(bytes) = ops.read_format(observed, id, photo_limit(id))? {
                    if apply_photo(id, bytes) {
                        break;
                    }
                }
            }
        }
        if bundle.png.is_none() && bundle.encoded_photo.is_none() && raw.drop_paths.len() == 1 {
            match clipboard_image::read_photo_file(&raw.drop_paths[0])
                .and_then(|bytes| normalize_photo(bytes).ok())
            {
                Some(Photo::Png(png)) => bundle.png = Some(png),
                Some(Photo::Encoded(bytes)) => bundle.encoded_photo = Some(bytes),
                None => (),
            }
        }
    }
    if clipboard::sequence_number() != observed {
        return Err(stale());
    }
    let valid = bundle.validate().is_ok();
    Ok((observed, valid.then_some(bundle), raw.drop_paths))
}

fn prepare(
    formats: &Formats,
    mut bundle: wire::ClipboardBundle,
    staged_files: &[PathBuf],
) -> io::Result<Vec<(u32, GlobalBuffer)>> {
    let mut items = Vec::with_capacity(6);
    if !staged_files.is_empty() {
        items.extend(shell_drop::build_clipboard_drop_items(
            staged_files,
            formats.shell_id_list,
        )?);
    }
    if let Some(png) = bundle.png.take() {
        let dib = clipboard_image::decode(&png)?.into_dib();
        items.push((formats.png, GlobalBuffer::from_bytes(&png)?));
        items.push((CF_DIBV5, GlobalBuffer::from_bytes(&dib)?));
    }
    if let Some(html) = bundle.html {
        if bundle.text.is_none() {
            bundle.text = clipboard_html::plain(&html);
        }
        items.push((
            formats.html,
            GlobalBuffer::from_bytes(&clipboard_html::envelope(&html))?,
        ));
    }
    if let Some(text) = bundle.text {
        items.push((CF_UNICODETEXT, GlobalBuffer::from_bytes(&windows_text(&text))?));
    }
    if items.is_empty() || items.iter().any(|(id, _)| *id == 0) {
        return Err(wire::fail("No usable clipboard representation"));
    }
    Ok(items)
}

fn is_rich_op(op: u8) -> bool {
    op == wire::CLIPBOARD_SYNC_FILES || op == wire::CLIPBOARD_SYNC_FORMATS
}

fn synchronize(
    client: &Client,
    version: &wire::ClipboardVersion,
    bundle: Option<&wire::ClipboardBundle>,
    op: u8,
) -> io::Result<wire::ClipboardBundleReply> {
    let timeout = if is_rich_op(op) {
        Duration::from_secs(wire::IO_SECONDS)
    } else {
        POLL_DISABLED
    };
    let mut stream = client.connect_with_timeout(op, timeout)?;
    version.write(&mut stream)?;
    if is_rich_op(op) {
        wire::clipboard_bundle_write(&mut stream, bundle)?;
        wire::check_status(&mut stream)?;
        return wire::ClipboardBundleReply::read(&mut stream);
    }
    let text = bundle
        .and_then(|b| b.text.as_deref())
        .filter(|s| op != wire::CLIPBOARD_SYNC || !s.is_empty());
    wire::clipboard_write(&mut stream, text)?;
    wire::check_status(&mut stream)?;
    let reply = wire::ClipboardReply::read(&mut stream)?;
    let ignored = bundle.is_some() && text.is_none() && !reply.waiting && reply.text.is_none();
    Ok(wire::ClipboardBundleReply {
        version: reply.version,
        waiting: reply.waiting,
        accepted: reply.accepted || ignored,
        bundle: reply.text.map(|text| wire::ClipboardBundle {
            text: Some(text),
            ..Default::default()
        }),
    })
}

fn synchronize_guest_files(
    client: &Client,
    version: &wire::ClipboardVersion,
    bundle: Option<&wire::ClipboardBundle>,
    entries: &[wire::LocalTreeEntry],
) -> io::Result<wire::ClipboardBundleReply> {
    let manifest: Vec<wire::StreamEntry> = entries
        .iter()
        .map(|e| wire::StreamEntry {
            relative_path: e.relative_path.clone(),
            is_dir: e.source.is_none(),
            size: e.size,
        })
        .collect();
    // Prefer zero-copy FUSE streaming so Ctrl+C on multi-GB Windows files publishes in < 5ms
    // and Ubuntu / Nautilus shows its native copy progress dialog on Ctrl+V.
    if let Ok(mut stream) = client.connect(wire::GUEST_STREAM_EXPORT) {
        let sent = stream
            .write_all(&[wire::GUEST_EXPORT_CLIPBOARD])
            .and_then(|_| version.write(&mut stream))
            .and_then(|_| wire::clipboard_bundle_write(&mut stream, bundle))
            .and_then(|_| wire::write_stream_manifest(&mut stream, &manifest))
            .and_then(|_| stream.flush())
            .and_then(|_| wire::check_status(&mut stream))
            .and_then(|_| wire::ClipboardBundleReply::read(&mut stream));
        if let Ok(reply) = sent {
            if reply.accepted {
                let sources: Vec<Option<PathBuf>> =
                    entries.iter().map(|e| e.source.clone()).collect();
                thread::spawn(move || {
                    virtual_stream::serve_guest_stream_reads(stream, sources);
                });
            }
            return Ok(reply);
        }
    }
    let timeout = Duration::from_secs(wire::IO_SECONDS);
    let mut stream = client.connect_with_timeout(wire::CLIPBOARD_PUT_FILES, timeout)?;
    version.write(&mut stream)?;
    wire::clipboard_bundle_write(&mut stream, bundle)?;
    wire::write_collected_tree(&mut stream, entries, wire::MAX_CLIPBOARD_TOTAL_BYTES)?;
    wire::check_status(&mut stream)?;
    wire::ClipboardBundleReply::read(&mut stream)
}

struct Worker {
    client: Client,
    bridge: UiBridge,
    ole_clipboard: Option<OleClipboard>,
    formats: Arc<Formats>,
    version: wire::ClipboardVersion,
    acknowledged: Arc<AtomicU32>,
    operation: u8,
    rich_confirmed: bool,
}

impl Worker {
    fn poll(&mut self) -> Duration {
        let mut observed = clipboard::sequence_number();
        let mut bundle = None;
        let mut drop_paths = Vec::new();
        let mut changed = false;
        if self.version.epoch.is_empty() {
            self.acknowledged.store(observed, Ordering::Release);
        } else if observed != self.acknowledged.load(Ordering::Acquire) {
            if let Some(ole) = &self.ole_clipboard {
                match ole.check_current() {
                    Some(true) => {
                        // Windows incremented the sequence number while lazily rendering one of
                        // our own `OleSetClipboard` formats (`WM_RENDERFORMAT`); keep ownership.
                        self.acknowledged.store(observed, Ordering::Release);
                    }
                    None if virtual_stream::active_transfer_count() > 0 => {
                        // An active `Ctrl+V` paste is currently streaming on the OLE STA thread;
                        // avoid contending on `OpenClipboard` mid-stream.
                        return POLL_READY;
                    }
                    Some(false) | None => {
                        let Ok(snapshot) = snapshot_with_files(
                            &self.bridge,
                            &self.formats,
                            is_rich_op(self.operation),
                        ) else {
                            return POLL_READY;
                        };
                        (observed, bundle, drop_paths) = snapshot;
                        changed = true;
                    }
                }
            } else {
                let Ok(snapshot) = snapshot_with_files(
                    &self.bridge,
                    &self.formats,
                    is_rich_op(self.operation),
                ) else {
                    return POLL_READY;
                };
                (observed, bundle, drop_paths) = snapshot;
                changed = true;
            }
        }
        let mut uploaded_files = false;
        let mut result = if self.operation == wire::CLIPBOARD_SYNC_FILES
            && !self.version.epoch.is_empty()
            && !drop_paths.is_empty()
        {
            match wire::collect_local_tree(
                &drop_paths,
                wire::MAX_CLIPBOARD_FILES,
                wire::MAX_CLIPBOARD_TOTAL_BYTES,
            ) {
                Ok((entries, _)) => {
                    uploaded_files = true;
                    let put = synchronize_guest_files(
                        &self.client,
                        &self.version,
                        bundle.as_ref(),
                        &entries,
                    );
                    if put.is_err() && bundle.is_some() {
                        uploaded_files = false;
                        synchronize(&self.client, &self.version, bundle.as_ref(), self.operation)
                    } else {
                        put
                    }
                }
                Err(_) => synchronize(&self.client, &self.version, bundle.as_ref(), self.operation),
            }
        } else {
            synchronize(&self.client, &self.version, bundle.as_ref(), self.operation)
        };
        if self.version.epoch.is_empty()
            && self.operation == wire::CLIPBOARD_SYNC_FILES
            && !self.rich_confirmed
            && result.is_err()
        {
            // Probe older managers only when beginning a session. A rejected
            // rich update must never be retried as a text-only overwrite.
            for legacy in [
                wire::CLIPBOARD_SYNC_FORMATS,
                wire::CLIPBOARD_SYNC_WITH_CLEAR,
                wire::CLIPBOARD_SYNC,
            ] {
                result = synchronize(&self.client, &self.version, None, legacy);
                if result.is_ok() {
                    self.operation = legacy;
                    break;
                }
            }
        }
        let reply = match result {
            Ok(reply) => {
                self.rich_confirmed |= is_rich_op(self.operation);
                reply
            }
            Err(error) => {
                if error.kind() == io::ErrorKind::Other && !(changed && self.rich_confirmed) {
                    self.operation = wire::CLIPBOARD_SYNC_FILES;
                    self.version = Default::default();
                    self.acknowledged
                        .store(clipboard::sequence_number(), Ordering::Release);
                }
                return POLL_DISABLED;
            }
        };
        if reply.waiting {
            return POLL_READY;
        }
        if let Some(mut incoming) = reply.bundle {
            if clipboard::sequence_number() == observed {
                let outcome = if !incoming.files.is_empty() {
                    // Expose host files virtually via OleSetClipboard (CFSTR_FILEDESCRIPTORW +
                    // CFSTR_FILECONTENTS IStream) so Ctrl+V in Windows immediately shows the
                    // native Windows copy progress dialog with zero pre-download staging.
                    let entries: Vec<VirtualEntry> = incoming
                        .files
                        .drain(..)
                        .map(|f| VirtualEntry {
                            stream_id: f.id,
                            entry_index: 0,
                            relative_path: f.relative_path,
                            is_dir: f.is_dir,
                            size: f.size,
                        })
                        .collect();
                    let extra_formats = prepare_raw_formats(&self.formats, incoming);
                    match &self.ole_clipboard {
                        Some(ole) => ole.publish(
                            observed,
                            self.client.clone(),
                            entries,
                            extra_formats,
                        ),
                        None => Ok(PublishOutcome::OpenFailed),
                    }
                } else {
                    let Ok(items) = prepare(&self.formats, incoming, &[]) else {
                        return POLL_DISABLED;
                    };
                    self.bridge.publish(observed, items)
                };
                match outcome {
                    Ok(PublishOutcome::Published(seq)) => {
                        self.acknowledged.store(seq, Ordering::Release);
                    }
                    Ok(PublishOutcome::Stale) => (),
                    Ok(PublishOutcome::PartialFailure(seq)) => {
                        self.acknowledged.store(seq, Ordering::Release);
                        return POLL_READY;
                    }
                    Ok(PublishOutcome::OpenFailed) | Err(_) => return POLL_READY,
                }
            }
        } else if changed
            && ((!uploaded_files && bundle.is_none())
                || reply.accepted
                || reply.version == self.version)
        {
            self.acknowledged.store(observed, Ordering::Release);
        }
        self.version = reply.version;
        POLL_READY
    }
}

fn prepare_raw_formats(formats: &Formats, mut bundle: wire::ClipboardBundle) -> Vec<(u16, Vec<u8>)> {
    let mut out = Vec::new();
    if let Some(png) = bundle.png.take() {
        if let Ok(decoded) = clipboard_image::decode(&png) {
            if formats.png != 0 {
                out.push((formats.png as u16, png));
            }
            out.push((CF_DIBV5 as u16, decoded.into_dib()));
        }
    }
    if let Some(html) = bundle.html {
        if bundle.text.is_none() {
            bundle.text = clipboard_html::plain(&html);
        }
        if formats.html != 0 {
            out.push((formats.html as u16, clipboard_html::envelope(&html)));
        }
    }
    if let Some(text) = bundle.text {
        out.push((CF_UNICODETEXT as u16, windows_text(&text)));
    }
    out
}

pub(super) struct Sync {
    bridge: UiBridge,
    ole_clipboard: Option<OleClipboard>,
    acknowledged: Arc<AtomicU32>,
    worker: thread::JoinHandle<()>,
}

impl Sync {
    pub(super) fn start(client: Client, hwnd: Hwnd) -> Self {
        let bridge = UiBridge::new(hwnd);
        let ole_clipboard = OleClipboard::start();
        let worker_ole = ole_clipboard.clone();
        let worker_bridge = bridge.clone();
        let acknowledged = Arc::new(AtomicU32::new(clipboard::sequence_number()));
        let worker_acknowledged = acknowledged.clone();
        let worker = thread::spawn(move || {
            let Ok(_co) = CoInitGuard::init_multithreaded() else {
                return;
            };
            let mut state = Worker {
                client,
                bridge: worker_bridge,
                ole_clipboard: worker_ole,
                formats: Arc::new(Formats::new()),
                version: Default::default(),
                acknowledged: worker_acknowledged,
                operation: wire::CLIPBOARD_SYNC_FILES,
                rich_confirmed: false,
            };
            while state.bridge.is_open() {
                thread::park_timeout(state.poll());
            }
        });
        Self {
            bridge,
            ole_clipboard,
            acknowledged,
            worker,
        }
    }

    pub(super) fn handle_message(&mut self, window: Hwnd) {
        self.bridge.handle_message(window);
    }

    pub(super) fn notify_change(&self) {
        if clipboard::sequence_number() != self.acknowledged.load(Ordering::Acquire) {
            self.worker.thread().unpark();
        }
    }
}

impl Drop for Sync {
    fn drop(&mut self) {
        self.bridge.close();
        if let Some(ole) = &self.ole_clipboard {
            ole.shutdown();
        }
        self.worker.thread().unpark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win32::window::OwnedWindow;

    struct DirectClip(Hwnd);
    impl ClipboardOps for DirectClip {
        fn capture_raw(&self, formats: &Arc<Formats>, rich: bool) -> io::Result<RawSnapshot> {
            capture_raw(self.0, formats, rich)
        }

        fn read_format(
            &self,
            expected: u32,
            format: u32,
            limit: usize,
        ) -> io::Result<Option<Vec<u8>>> {
            read_format_if_current(self.0, expected, format, limit)
        }

        fn publish(
            &self,
            expected: u32,
            items: Vec<(u32, GlobalBuffer)>,
        ) -> io::Result<PublishOutcome> {
            Ok(publish_on_thread(self.0, expected, items))
        }
    }

    // Run only in an isolated Win32 session. The explicit fixture directory
    // contains a PNG, an alpha PNG, and samples for the requested WIC codecs.
    #[test]
    #[ignore = "Uses an isolated Windows clipboard and LIGHTNING_CLIPBOARD_IMAGE_FIXTURES"]
    fn windows_clipboard_format_round_trips() {
        let directory =
            PathBuf::from(std::env::var_os("LIGHTNING_CLIPBOARD_IMAGE_FIXTURES").unwrap());
        let _co = CoInitGuard::init_multithreaded().unwrap();
        let window = OwnedWindow::create_message_only("STATIC").unwrap();
        let hwnd = window.hwnd();
        let clip = DirectClip(hwnd);
        let formats = Arc::new(Formats::new());
        let publish = |items: Vec<(u32, GlobalBuffer)>| {
            assert!(matches!(
                publish_on_thread(hwnd, clipboard::sequence_number(), items),
                PublishOutcome::Published(_)
            ));
        };
        let capture = || snapshot(&clip, &formats, true).unwrap().1;
        let png = fs::read(directory.join("original.png")).unwrap();
        let text = "Clipboard 🌈\n第二行\n";
        let html = "<p><strong>Clipboard 🌈</strong><br>第二行</p>";
        publish(
            prepare(
                &formats,
                wire::ClipboardBundle {
                    text: Some(text.into()),
                    html: Some(html.into()),
                    png: Some(png.clone()),
                    encoded_photo: None,
                    files: Vec::new(),
                },
                &[],
            )
            .unwrap(),
        );
        let capture_rich = capture().unwrap();
        assert_eq!(capture_rich.text.as_deref(), Some(text));
        assert_eq!(capture_rich.html.as_deref(), Some(html));
        assert_eq!(capture_rich.png.as_deref(), Some(png.as_slice()));
        assert!(clipboard::is_format_available(CF_DIB));
        let alpha = fs::read(directory.join("alpha.png")).unwrap();
        let pixels = clipboard_image::decode(&alpha).unwrap().into_dib();
        assert_eq!(&pixels[124..132], &[11, 22, 33, 96, 66, 55, 44, 224]);
        clipboard_image::dib_to_png(&pixels).expect("alpha DIBV5 encoder");
        publish(vec![(CF_DIBV5, GlobalBuffer::from_bytes(&pixels).unwrap())]);
        let copied = clipboard_image::decode(&capture().unwrap().png.unwrap())
            .unwrap()
            .into_dib();
        assert_eq!(&pixels[124..], &copied[124..]);
        for name in ["rotated.jpg", "rotated.tiff"] {
            let photo = normalize_photo(fs::read(directory.join(name)).unwrap()).unwrap();
            let Photo::Png(png) = photo else {
                panic!("Expected WIC decoder for {name}");
            };
            assert_eq!(
                wire::png_dimensions(&png),
                Some((7, 9)),
                "{name} EXIF orientation"
            );
        }
        let bitmap = fs::read(directory.join("sample.bmp")).unwrap();
        publish(vec![(
            CF_DIB,
            GlobalBuffer::from_bytes(&bitmap[14..]).unwrap(),
        )]);
        let dib = capture().unwrap().png.unwrap();
        assert_eq!(
            clipboard_image::decode(&dib).unwrap().into_dib()[124..],
            clipboard_image::decode(&bitmap).unwrap().into_dib()[124..]
        );
        for (name, format_name) in [
            ("sample.jpg", "JFIF"),
            ("sample.tiff", "image/tiff"),
            ("sample.gif", "GIF"),
            ("sample.webp", "image/webp"),
            ("sample.jp2", "image/jp2"),
        ] {
            let bytes = fs::read(directory.join(name)).unwrap();
            publish(vec![(
                clipboard::register_format(format_name),
                GlobalBuffer::from_bytes(&bytes).unwrap(),
            )]);
            if matches!(name, "sample.webp" | "sample.jp2")
                && clipboard_image::decode(&bytes).is_err()
            {
                assert_eq!(
                    capture().unwrap().encoded_photo.as_deref(),
                    Some(bytes.as_slice())
                );
                println!("PASS {name} forwarded byte-for-byte for host decode");
                continue;
            }
            let copied = capture().unwrap().png.unwrap();
            assert_eq!(wire::png_dimensions(&copied), Some((9, 7)));
            println!("PASS {name} via {format_name}");
        }
        let path =
            std::env::temp_dir().join(format!("clipboard-photo-{}.unusual", std::process::id()));
        fs::write(&path, &png).unwrap();
        let drop_files = |paths: &[&std::ffi::OsStr]| {
            let owned: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            shell_drop::build_clipboard_drop_items(&owned, formats.shell_id_list).unwrap()
        };
        publish(drop_files(&[path.as_os_str()]));
        assert_eq!(capture().unwrap().png.as_deref(), Some(png.as_slice()));
        publish(drop_files(&[path.as_os_str(), path.as_os_str()]));
        assert!(capture().is_none());
        publish(drop_files(&[std::ffi::OsStr::new(
            r"\\unavailable.example\share\photo.png",
        )]));
        assert!(capture().is_none());
        fs::remove_file(path).unwrap();
        publish(vec![]);
        assert_eq!(capture().unwrap().text.as_deref(), Some(""));
    }
}
