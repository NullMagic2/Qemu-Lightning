//! Synchronize one Windows clipboard ownership change as a bundle of formats.
//! The UI thread owns the helper HWND and executes all brief Win32 clipboard
//! open/read/publish operations via WM_CLIPBOARD_OP. A background worker handles
//! blocking network I/O, file reads, and WIC image conversions.
use super::{clipboard_html, clipboard_image, clipboard_photo_file, wire, Client};
use std::{
    ffi::c_void,
    fs::{self, File},
    io,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr,
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
type Handle = *mut c_void;
const CF_UNICODETEXT: u32 = 13;
const CF_HDROP: u32 = 15;
const CF_DIB: u32 = 8;
const CF_DIBV5: u32 = 17;
const POLL_READY: Duration = Duration::from_millis(250);
const POLL_DISABLED: Duration = Duration::from_secs(2);

#[link(name = "user32")]
extern "system" {
    fn GetClipboardSequenceNumber() -> u32;
    fn OpenClipboard(window: Handle) -> i32;
    fn CloseClipboard() -> i32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardData(format: u32) -> Handle;
    fn EnumClipboardFormats(format: u32) -> u32;
    fn EmptyClipboard() -> i32;
    fn SetClipboardData(format: u32, data: Handle) -> Handle;
    fn RegisterClipboardFormatW(name: *const u16) -> u32;
    fn PostMessageW(window: Handle, message: u32, wparam: usize, lparam: isize) -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn SetLastError(code: u32);
    fn GlobalAlloc(flags: u32, bytes: usize) -> Handle;
    fn GlobalSize(memory: Handle) -> usize;
    fn GlobalLock(memory: Handle) -> Handle;
    fn GlobalUnlock(memory: Handle) -> i32;
    fn GlobalFree(memory: Handle) -> Handle;
}
#[link(name = "ole32")]
extern "system" {
    fn CoInitializeEx(reserved: Handle, mode: u32) -> i32;
    fn CoUninitialize();
}
fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}
struct OpenClip;
impl OpenClip {
    fn begin(window: Handle) -> io::Result<Self> {
        if unsafe { OpenClipboard(window) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self)
    }
}
impl Drop for OpenClip {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

struct GlobalLockGuard(Handle);
impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.0) };
    }
}
struct Memory(Handle);
// Unlocked GMEM_MOVEABLE HGLOBAL handles are process-wide in Win32 and can be
// prepared on the worker thread before being published on the UI thread.
unsafe impl Send for Memory {}
impl Drop for Memory {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { GlobalFree(self.0) };
        }
    }
}
impl Memory {
    fn new(bytes: &[u8]) -> io::Result<Self> {
        let memory = Self(unsafe { GlobalAlloc(2, bytes.len()) });
        if memory.0.is_null() {
            return Err(io::Error::last_os_error());
        }
        let pointer = unsafe { GlobalLock(memory.0) }.cast::<u8>();
        if pointer.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _lock = GlobalLockGuard(memory.0);
        unsafe { ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
        Ok(memory)
    }
    fn publish(mut self, format: u32) -> io::Result<()> {
        if unsafe { SetClipboardData(format, self.0) }.is_null() {
            return Err(io::Error::last_os_error());
        }
        self.0 = ptr::null_mut();
        Ok(())
    }
}
fn format(name: &str) -> u32 {
    let wide: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
}
struct Formats {
    html: u32,
    png: u32,
    photos: Vec<u32>,
}
impl Formats {
    fn new() -> Self {
        let png = format("PNG");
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
        .map(format);
        Self {
            html: format("HTML Format"),
            png,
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
fn read_bytes(format: u32, limit: usize) -> io::Result<Option<Vec<u8>>> {
    unsafe {
        if format == 0 || IsClipboardFormatAvailable(format) == 0 {
            return Ok(None);
        }
        let data = GetClipboardData(format);
        if data.is_null() {
            return Err(io::Error::last_os_error());
        }
        let size = GlobalSize(data);
        if size == 0 || size > limit {
            return Ok(None);
        }
        let pointer = GlobalLock(data).cast::<u8>();
        if pointer.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _lock = GlobalLockGuard(data);
        Ok(Some(std::slice::from_raw_parts(pointer, size).to_vec()))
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
        let mut at = 8;
        while at + 12 <= bytes.len() {
            let len = u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            let end = at + 12 + len;
            if end > bytes.len() {
                break;
            }
            if &bytes[at + 4..at + 8] == b"IEND" && len == 0 {
                bytes.truncate(end);
                clipboard_image::decode(&bytes)?;
                return Ok(Photo::Png(bytes));
            }
            at = end;
        }
        return Err(wire::fail("Incomplete clipboard PNG"));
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
    drop_path: Option<PathBuf>,
    first_photo: Option<(u32, Vec<u8>)>,
    fallback_photos: Vec<u32>,
}

enum PublishOutcome {
    Stale,
    Published(u32),
    PartialFailure(u32),
    OpenFailed,
}

fn capture_raw(window: Handle, formats: &Formats, rich: bool) -> io::Result<RawSnapshot> {
    let _open = OpenClip::begin(window)?;
    unsafe {
        SetLastError(0);
    }
    if unsafe { EnumClipboardFormats(0) } == 0 {
        let error = io::Error::last_os_error();
        if error.raw_os_error() != Some(0) {
            return Err(error);
        }
        return Ok(RawSnapshot {
            sequence: sequence(),
            empty: true,
            text: Some(String::new()),
            html: None,
            drop_path: None,
            first_photo: None,
            fallback_photos: Vec::new(),
        });
    }
    let mut text = read_bytes(CF_UNICODETEXT, wire::MAX_CLIPBOARD_BYTES * 4 + 16)?
        .as_deref()
        .and_then(unicode_text);
    let mut html = None;
    let mut drop_path = None;
    let mut first_photo = None;
    let mut fallback_photos = Vec::new();
    if rich {
        html = read_bytes(formats.html, wire::MAX_CLIPBOARD_HTML_BYTES + 65536)?
            .as_deref()
            .and_then(clipboard_html::fragment)
            .map(str::to_owned);
        if text.is_none() {
            text = html.as_deref().and_then(clipboard_html::plain);
        }
        if unsafe { IsClipboardFormatAvailable(CF_HDROP) } != 0 {
            drop_path = clipboard_photo_file::from_drop(unsafe { GetClipboardData(CF_HDROP) });
        }
        // Snapshot the highest-priority available photo inside this single
        // OpenClipboard call and record only remaining present fallback IDs.
        for &id in &formats.photos {
            if id != 0 && unsafe { IsClipboardFormatAvailable(id) } != 0 {
                if first_photo.is_none() {
                    if let Some(bytes) = read_bytes(id, photo_limit(id))? {
                        first_photo = Some((id, bytes));
                    }
                } else {
                    fallback_photos.push(id);
                }
            }
        }
    }
    Ok(RawSnapshot {
        sequence: sequence(),
        empty: false,
        text,
        html,
        drop_path,
        first_photo,
        fallback_photos,
    })
}

fn read_format_if_current(
    window: Handle,
    expected: u32,
    format: u32,
    limit: usize,
) -> io::Result<Option<Vec<u8>>> {
    let _open = OpenClip::begin(window)?;
    if sequence() != expected {
        return Err(stale());
    }
    read_bytes(format, limit)
}

fn publish_on_thread(window: Handle, expected: u32, items: Vec<(u32, Memory)>) -> PublishOutcome {
    let Ok(_open) = OpenClip::begin(window) else {
        return PublishOutcome::OpenFailed;
    };
    if sequence() != expected {
        return PublishOutcome::Stale;
    }
    if unsafe { EmptyClipboard() } == 0 {
        return PublishOutcome::OpenFailed;
    }
    for (format, memory) in items {
        if memory.publish(format).is_err() {
            // Retry from the host revision; don't echo a partial publication.
            return PublishOutcome::PartialFailure(sequence());
        }
    }
    PublishOutcome::Published(sequence())
}

trait ClipboardOps {
    fn capture_raw(&self, formats: &Arc<Formats>, rich: bool) -> io::Result<RawSnapshot>;
    fn read_format(&self, expected: u32, format: u32, limit: usize) -> io::Result<Option<Vec<u8>>>;
    fn publish(&self, expected: u32, items: Vec<(u32, Memory)>) -> io::Result<PublishOutcome>;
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
        items: Vec<(u32, Memory)>,
        reply: mpsc::SyncSender<PublishOutcome>,
    },
}

struct BridgeState {
    hwnd: Option<usize>,
    pending: Option<ClipRequest>,
}

#[derive(Clone)]
struct UiBridge(Arc<Mutex<BridgeState>>);

impl UiBridge {
    fn new(hwnd: Handle) -> Self {
        Self(Arc::new(Mutex::new(BridgeState {
            hwnd: Some(hwnd as usize),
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
            if unsafe { PostMessageW(hwnd as Handle, super::window::WM_CLIPBOARD_OP, 0, 0) } == 0 {
                state.pending = None;
                return Err(io::Error::last_os_error());
            }
        }
        rx.recv()
            .map_err(|_| wire::fail("Clipboard window closed"))
    }

    fn handle_message(&self, window: Handle) {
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

    fn publish(&self, expected: u32, items: Vec<(u32, Memory)>) -> io::Result<PublishOutcome> {
        self.dispatch(|reply| ClipRequest::Publish {
            expected,
            items,
            reply,
        })
    }
}

fn snapshot(
    ops: &impl ClipboardOps,
    formats: &Arc<Formats>,
    rich: bool,
) -> io::Result<(u32, Option<wire::ClipboardBundle>)> {
    let raw = ops.capture_raw(formats, rich)?;
    let observed = raw.sequence;
    if raw.empty {
        let bundle = wire::ClipboardBundle {
            text: raw.text,
            ..Default::default()
        };
        let valid = bundle.validate().is_ok();
        return Ok((observed, valid.then_some(bundle)));
    }
    let mut bundle = wire::ClipboardBundle {
        text: raw.text,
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
        if bundle.png.is_none() && bundle.encoded_photo.is_none() {
            match raw
                .drop_path
                .as_deref()
                .and_then(clipboard_photo_file::read)
                .and_then(|bytes| normalize_photo(bytes).ok())
            {
                Some(Photo::Png(png)) => bundle.png = Some(png),
                Some(Photo::Encoded(bytes)) => bundle.encoded_photo = Some(bytes),
                None => (),
            }
        }
    }
    if sequence() != observed {
        return Err(stale());
    }
    let valid = bundle.validate().is_ok();
    Ok((observed, valid.then_some(bundle)))
}

fn drop_files_memory(paths: &[PathBuf]) -> io::Result<Memory> {
    let mut data = vec![0u8; 20];
    data[0] = 20; // DROPFILES.pFiles
    data[16] = 1; // DROPFILES.fWide = TRUE
    for path in paths {
        for unit in path.as_os_str().encode_wide().chain(Some(0)) {
            data.extend_from_slice(&unit.to_le_bytes());
        }
    }
    data.extend_from_slice(&[0, 0]);
    Memory::new(&data)
}

fn prune_clipboard_batches(root: &Path) {
    let Ok(read_dir) = fs::read_dir(root) else {
        return;
    };
    let mut batches: Vec<PathBuf> = read_dir
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.is_dir())
        .collect();
    batches.sort();
    while batches.len() > 2 {
        let oldest = batches.remove(0);
        let _ = fs::remove_dir_all(oldest);
    }
}

fn stage_clipboard_files(client: &Client, entries: &[wire::ClipboardFile]) -> io::Result<Vec<PathBuf>> {
    if entries.is_empty() {
        return Ok(Vec::new());
    }
    let root = client.downloads.join("Clipboard");
    fs::create_dir_all(&root)?;
    prune_clipboard_batches(&root);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let batch = root.join(format!("{stamp}"));
    fs::create_dir_all(&batch)?;
    let mut top_names: Vec<String> = Vec::new();
    let mut top_paths: Vec<PathBuf> = Vec::new();
    let result = (|| -> io::Result<Vec<PathBuf>> {
        for entry in entries {
            wire::relative_path(&entry.relative_path)?;
            let mut target = batch.clone();
            let mut first_segment: Option<&str> = None;
            for segment in entry.relative_path.split('/') {
                if first_segment.is_none() {
                    first_segment = Some(segment);
                }
                target.push(segment);
            }
            if let Some(root_name) = first_segment {
                if !top_names.iter().any(|n| n.eq_ignore_ascii_case(root_name)) {
                    top_names.push(root_name.to_owned());
                    top_paths.push(batch.join(root_name));
                }
            }
            if entry.is_dir {
                fs::create_dir_all(&target)?;
            } else {
                if let Some(parent) = target.parent() {
                    fs::create_dir_all(parent)?;
                }
                let mut stream = client.connect(wire::CLIPBOARD_GET_FILE)?;
                wire::text_write(&mut stream, &entry.id)?;
                wire::check_status(&mut stream)?;
                let declared = wire::u64_read(&mut stream)?;
                if declared > wire::MAX_CLIPBOARD_TOTAL_BYTES {
                    return Err(wire::fail("Clipboard file exceeds size limit"));
                }
                let mut file = File::create(&target)?;
                wire::receive_file(&mut stream, &mut file, declared)?;
                file.sync_all()?;
            }
        }
        Ok(top_paths)
    })();
    if result.is_err() {
        let _ = fs::remove_dir_all(&batch);
    }
    result
}

fn prepare(
    formats: &Formats,
    mut bundle: wire::ClipboardBundle,
    staged_files: &[PathBuf],
) -> io::Result<Vec<(u32, Memory)>> {
    let mut items = Vec::with_capacity(5);
    if !staged_files.is_empty() {
        items.push((CF_HDROP, drop_files_memory(staged_files)?));
    }
    if let Some(png) = bundle.png.take() {
        let dib = clipboard_image::decode(&png)?.into_dib();
        items.push((formats.png, Memory::new(&png)?));
        items.push((CF_DIBV5, Memory::new(&dib)?));
    }
    if let Some(html) = bundle.html {
        if bundle.text.is_none() {
            bundle.text = clipboard_html::plain(&html);
        }
        items.push((formats.html, Memory::new(&clipboard_html::envelope(&html))?));
    }
    if let Some(text) = bundle.text {
        items.push((CF_UNICODETEXT, Memory::new(&windows_text(&text))?));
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

struct Worker {
    client: Client,
    bridge: UiBridge,
    formats: Arc<Formats>,
    version: wire::ClipboardVersion,
    acknowledged: u32,
    operation: u8,
    rich_confirmed: bool,
}
impl Worker {
    fn poll(&mut self) -> Duration {
        let mut observed = sequence();
        let mut bundle = None;
        let mut changed = false;
        if self.version.epoch.is_empty() {
            self.acknowledged = observed;
        } else if observed != self.acknowledged {
            let Ok(snapshot) = snapshot(
                &self.bridge,
                &self.formats,
                is_rich_op(self.operation),
            ) else {
                return POLL_READY;
            };
            (observed, bundle) = snapshot;
            changed = true;
        }
        let mut result = synchronize(&self.client, &self.version, bundle.as_ref(), self.operation);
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
                    self.acknowledged = sequence();
                }
                return POLL_DISABLED;
            }
        };
        if reply.waiting {
            return POLL_READY;
        }
        if let Some(incoming) = reply.bundle {
            if sequence() == observed {
                // Download any copied host files/directories and prepare all
                // clipboard representations before replacing the clipboard.
                let Ok(staged_files) = stage_clipboard_files(&self.client, &incoming.files) else {
                    return POLL_DISABLED;
                };
                if sequence() != observed {
                    self.version = reply.version;
                    return POLL_READY;
                }
                let Ok(items) = prepare(&self.formats, incoming, &staged_files) else {
                    return POLL_DISABLED;
                };
                match self.bridge.publish(observed, items) {
                    Ok(PublishOutcome::Published(seq)) => self.acknowledged = seq,
                    Ok(PublishOutcome::Stale) => (),
                    Ok(PublishOutcome::PartialFailure(seq)) => {
                        self.acknowledged = seq;
                        return POLL_READY;
                    }
                    Ok(PublishOutcome::OpenFailed) | Err(_) => return POLL_READY,
                }
            }
        } else if changed && (bundle.is_none() || reply.accepted || reply.version == self.version) {
            self.acknowledged = observed;
        }
        self.version = reply.version;
        POLL_READY
    }
}

pub(super) struct Sync {
    bridge: UiBridge,
    worker: thread::JoinHandle<()>,
}
impl Sync {
    pub(super) fn start(client: Client, hwnd: Handle) -> Self {
        let bridge = UiBridge::new(hwnd);
        let worker_bridge = bridge.clone();
        let worker = thread::spawn(move || {
            if unsafe { CoInitializeEx(ptr::null_mut(), 0) } < 0 {
                return;
            }
            let mut state = Worker {
                client,
                bridge: worker_bridge,
                formats: Arc::new(Formats::new()),
                version: Default::default(),
                acknowledged: sequence(),
                operation: wire::CLIPBOARD_SYNC_FILES,
                rich_confirmed: false,
            };
            while state.bridge.is_open() {
                thread::park_timeout(state.poll());
            }
            unsafe { CoUninitialize() };
        });
        Self { bridge, worker }
    }

    pub(super) fn handle_message(&mut self, window: Handle) {
        self.bridge.handle_message(window);
    }
}
impl Drop for Sync {
    fn drop(&mut self) {
        self.bridge.close();
        self.worker.thread().unpark();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[link(name = "user32")]
    extern "system" {
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: Handle,
        ) -> Handle;
        fn DestroyWindow(window: Handle) -> i32;
    }

    struct DirectClip(Handle);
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

        fn publish(&self, expected: u32, items: Vec<(u32, Memory)>) -> io::Result<PublishOutcome> {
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
        unsafe {
            assert!(CoInitializeEx(ptr::null_mut(), 0) >= 0);
        }
        let class: Vec<_> = "STATIC".encode_utf16().chain(Some(0)).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                ptr::null(),
                0,
                0,
                0,
                0,
                0,
                (-3isize) as Handle,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
            )
        };
        assert!(!hwnd.is_null());
        let clip = DirectClip(hwnd);
        let formats = Arc::new(Formats::new());
        let publish = |items: Vec<(u32, Memory)>| {
            assert!(matches!(
                publish_on_thread(hwnd, sequence(), items),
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
        assert_ne!(unsafe { IsClipboardFormatAvailable(CF_DIB) }, 0);
        let alpha = fs::read(directory.join("alpha.png")).unwrap();
        let pixels = clipboard_image::decode(&alpha).unwrap().into_dib();
        assert_eq!(&pixels[124..132], &[11, 22, 33, 96, 66, 55, 44, 224]);
        clipboard_image::dib_to_png(&pixels).expect("alpha DIBV5 encoder");
        publish(vec![(CF_DIBV5, Memory::new(&pixels).unwrap())]);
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
        publish(vec![(CF_DIB, Memory::new(&bitmap[14..]).unwrap())]);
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
            publish(vec![(format(format_name), Memory::new(&bytes).unwrap())]);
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
            let mut data = vec![0; 20];
            data[0] = 20;
            data[16] = 1;
            for path in paths {
                for unit in path.encode_wide().chain(Some(0)) {
                    data.extend_from_slice(&unit.to_le_bytes());
                }
            }
            data.extend_from_slice(&[0, 0]);
            vec![(CF_HDROP, Memory::new(&data).unwrap())]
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
        unsafe {
            DestroyWindow(hwnd);
            CoUninitialize();
        }
    }
}
