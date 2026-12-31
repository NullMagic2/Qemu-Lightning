//! Module: lightning.manager_core.clipboard.wayland
//! Purpose: Pure-Rust Wayland ext-data-control-v1 / zwlr-data-control-v1 clipboard client.
//! Created: 2026-12-24
//! Architecture: Dedicated event thread reads host selections regardless of VM focus and lazily
//! serves guest MIME payloads (text/uri-list, x-special/gnome-copied-files, PNG, HTML, UTF-8).

use super::{
    format_mime_payload, offered_mimes, validate_publish_content, wayland_wire as wl,
    ClipboardContent, HostClipboard, HostClipboardSnapshot, PublishOutcome, MIME_GNOME_FILES,
    MIME_HTML, MIME_HTML_UTF8, MIME_OWNER_PREFIX, MIME_PLAIN_TEXT, MIME_PNG, MIME_URI_LIST,
    MIME_UTF8_STRING, MIME_UTF8_TEXT,
};
use crate::transfers::PhotoDecoder;
use anyhow::{bail, ensure, Context, Result};
use lightning_protocol::{html, media, uri_list, wire};
use std::{
    collections::{HashMap, HashSet},
    env,
    io::{self, Write},
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const POLL_TIMEOUT_MS: i32 = 250;
const RECEIVE_TIMEOUT: Duration = Duration::from_secs(3);
const SEND_TIMEOUT: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);

struct SharedState {
    snapshot: HostClipboardSnapshot,
    pending_publish: Option<ClipboardContent>,
    active_published: Option<ClipboardContent>,
    alive: AtomicBool,
}

/// Out-of-process Wayland DataControl clipboard client (`ext-data-control-v1` or `zwlr-data-control-v1`).
pub struct WaylandClipboard {
    shared: Arc<Mutex<SharedState>>,
    wake_write: OwnedFd,
    alive: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for WaylandClipboard {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        let _ = write_wake(&self.wake_write);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl WaylandClipboard {
    /// Connect to the Wayland compositor advertised by `$WAYLAND_DISPLAY` / `$XDG_RUNTIME_DIR`.
    pub fn connect_env(decoder: Arc<dyn PhotoDecoder>) -> Result<Self> {
        let display = env::var_os("WAYLAND_DISPLAY").context("WAYLAND_DISPLAY not set")?;
        let path = if PathBuf::from(&display).is_absolute() {
            PathBuf::from(display)
        } else {
            let runtime = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR not set")?;
            PathBuf::from(runtime).join(display)
        };
        let stream = UnixStream::connect(&path)
            .with_context(|| format!("Could not connect to Wayland socket {}", path.display()))?;
        Self::connect_stream(stream, decoder)
    }

    /// Connect over an arbitrary Wayland UnixStream (used directly in unit tests with a mock compositor).
    pub fn connect_stream(stream: UnixStream, decoder: Arc<dyn PhotoDecoder>) -> Result<Self> {
        let mut sock = wl::WaylandSocket::new(stream)?;
        let mut next_id = 2u32;
        let registry_id = alloc_id(&mut next_id);
        let sync_id = alloc_id(&mut next_id);
        let mut req = wl::MsgWriter::new(wl::WL_DISPLAY_ID, wl::WL_DISPLAY_REQ_GET_REGISTRY);
        req.u32(registry_id);
        sock.send(&req.finish()?, None)?;
        let mut sync = wl::MsgWriter::new(wl::WL_DISPLAY_ID, wl::WL_DISPLAY_REQ_SYNC);
        sync.u32(sync_id);
        sock.send(&sync.finish()?, None)?;

        let mut seat: Option<(u32, u32)> = None;
        let mut ext_mgr: Option<(u32, u32)> = None;
        let mut wlr_mgr: Option<(u32, u32)> = None;
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        let mut synced = false;
        while !synced {
            ensure!(Instant::now() < deadline, "Wayland registry handshake timed out");
            poll_fd(sock.raw_fd(), 50);
            ensure!(sock.read_available()?, "Wayland compositor disconnected during handshake");
            while let Some(msg) = sock.next_message()? {
                if msg.object_id == wl::WL_DISPLAY_ID && msg.opcode == wl::WL_DISPLAY_EVT_ERROR {
                    let mut r = wl::MsgReader::new(&msg.payload);
                    let obj = r.u32().unwrap_or(0);
                    let code = r.u32().unwrap_or(0);
                    let text = r.string().unwrap_or_default();
                    bail!("Wayland protocol error {code} on object {obj}: {text}");
                }
                if msg.object_id == registry_id && msg.opcode == wl::WL_REGISTRY_EVT_GLOBAL {
                    let mut r = wl::MsgReader::new(&msg.payload);
                    let name = r.u32()?;
                    let iface = r.string()?;
                    let version = r.u32()?;
                    match iface.as_str() {
                        wl::WL_SEAT if seat.is_none() => seat = Some((name, version.min(1))),
                        wl::EXT_DATA_CONTROL_MANAGER => ext_mgr = Some((name, version.min(1))),
                        wl::WLR_DATA_CONTROL_MANAGER => wlr_mgr = Some((name, version.min(2))),
                        _ => {}
                    }
                } else if msg.object_id == sync_id && msg.opcode == wl::WL_CALLBACK_EVT_DONE {
                    synced = true;
                }
            }
        }

        let (seat_name, seat_ver) = seat.context("Wayland compositor has no wl_seat")?;
        let (mgr_iface, mgr_name, mgr_ver) = if let Some((n, v)) = ext_mgr {
            (wl::EXT_DATA_CONTROL_MANAGER, n, v)
        } else if let Some((n, v)) = wlr_mgr {
            (wl::WLR_DATA_CONTROL_MANAGER, n, v)
        } else {
            bail!("Wayland compositor supports neither ext-data-control-v1 nor zwlr-data-control-v1");
        };

        let seat_id = alloc_id(&mut next_id);
        let mgr_id = alloc_id(&mut next_id);
        let dev_id = alloc_id(&mut next_id);
        bind_global(&sock, registry_id, seat_name, wl::WL_SEAT, seat_ver, seat_id)?;
        bind_global(&sock, registry_id, mgr_name, mgr_iface, mgr_ver, mgr_id)?;
        let mut get_dev = wl::MsgWriter::new(mgr_id, wl::DATA_CTRL_MGR_REQ_GET_DEVICE);
        get_dev.u32(dev_id).u32(seat_id);
        sock.send(&get_dev.finish()?, None)?;

        let epoch = uuid::Uuid::new_v4().to_string();
        let owner_marker = format!("{MIME_OWNER_PREFIX}{epoch}");
        let (wake_read, wake_write) = wl::make_pipe()?;
        let alive = Arc::new(AtomicBool::new(true));
        let shared = Arc::new(Mutex::new(SharedState {
            snapshot: HostClipboardSnapshot {
                epoch,
                revision: 1,
                waiting: false,
                from_host: false,
                content: ClipboardContent::default(),
            },
            pending_publish: None,
            active_published: None,
            alive: AtomicBool::new(true),
        }));

        let runner_shared = shared.clone();
        let runner_alive = alive.clone();
        let worker = thread::spawn(move || {
            let mut client = ClientLoop {
                sock,
                wake_read,
                mgr_id,
                dev_id,
                next_id,
                owner_marker,
                shared: runner_shared,
                alive: runner_alive,
                decoder,
                offers: HashMap::new(),
                current_offer: None,
                active_sources: HashMap::new(),
                pending_reads: Vec::new(),
                loading_offer: None,
            };
            client.run();
        });

        Ok(Self {
            shared,
            wake_write,
            alive,
            worker: Some(worker),
        })
    }
}

impl HostClipboard for WaylandClipboard {
    fn snapshot(&self) -> Result<HostClipboardSnapshot> {
        let guard = self
            .shared
            .lock()
            .map_err(|_| anyhow::anyhow!("Wayland clipboard unavailable"))?;
        ensure!(guard.alive.load(Ordering::Acquire), "Wayland clipboard disconnected");
        Ok(guard.snapshot.clone())
    }

    fn publish(
        &self,
        expected_epoch: &str,
        expected_revision: u64,
        content: ClipboardContent,
    ) -> Result<PublishOutcome> {
        validate_publish_content(&content)?;
        let outcome = {
            let mut guard = self
                .shared
                .lock()
                .map_err(|_| anyhow::anyhow!("Wayland clipboard unavailable"))?;
            ensure!(guard.alive.load(Ordering::Acquire), "Wayland clipboard disconnected");
            if guard.snapshot.waiting
                || guard.snapshot.epoch != expected_epoch
                || guard.snapshot.revision != expected_revision
            {
                return Ok(PublishOutcome::Stale(guard.snapshot.clone()));
            }
            guard.snapshot.revision += 1;
            guard.snapshot.from_host = false;
            guard.snapshot.content = content.clone();
            guard.active_published = Some(content.clone());
            guard.pending_publish = Some(content);
            PublishOutcome::Accepted(guard.snapshot.revision)
        };
        let _ = write_wake(&self.wake_write);
        Ok(outcome)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ReadKind {
    Files { gnome: bool },
    Html,
    Photo { png: bool },
    Text,
}

struct PendingRead {
    kind: ReadKind,
    fd: OwnedFd,
    limit: usize,
    buf: Vec<u8>,
    deadline: Instant,
    done: bool,
    failed: bool,
}

struct ClientLoop {
    sock: wl::WaylandSocket,
    wake_read: OwnedFd,
    mgr_id: u32,
    dev_id: u32,
    next_id: u32,
    owner_marker: String,
    shared: Arc<Mutex<SharedState>>,
    alive: Arc<AtomicBool>,
    decoder: Arc<dyn PhotoDecoder>,
    offers: HashMap<u32, Vec<String>>,
    current_offer: Option<u32>,
    active_sources: HashMap<u32, ClipboardContent>,
    pending_reads: Vec<PendingRead>,
    loading_offer: Option<u32>,
}

impl ClientLoop {
    fn run(&mut self) {
        while self.alive.load(Ordering::Acquire) {
            if let Err(error) = self.flush_pending_publish() {
                eprintln!("Wayland clipboard publish failed: {error}");
                break;
            }
            let mut pfds = Vec::with_capacity(2 + self.pending_reads.len());
            pfds.push(libc::pollfd { fd: self.sock.raw_fd(), events: libc::POLLIN, revents: 0 });
            pfds.push(libc::pollfd { fd: self.wake_read.as_raw_fd(), events: libc::POLLIN, revents: 0 });
            for read in &self.pending_reads {
                if !read.done {
                    pfds.push(libc::pollfd { fd: read.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 });
                }
            }
            let _ = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, POLL_TIMEOUT_MS) };
            if pfds[1].revents != 0 {
                drain_wake(&self.wake_read);
            }
            if pfds[0].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                // Drain any final messages before exiting.
                let _ = self.process_socket();
                break;
            }
            if pfds[0].revents & libc::POLLIN != 0 {
                if let Err(error) = self.process_socket() {
                    eprintln!("Wayland clipboard receive failed: {error}");
                    break;
                }
            }
            self.poll_pending_reads();
        }
        if let Ok(guard) = self.shared.lock() {
            guard.alive.store(false, Ordering::Release);
        }
    }

    fn process_socket(&mut self) -> Result<()> {
        if !self.sock.read_available()? {
            bail!("Wayland socket closed");
        }
        while let Some(msg) = self.sock.next_message()? {
            self.handle_message(msg)?;
        }
        Ok(())
    }

    fn handle_message(&mut self, msg: wl::WaylandMessage) -> Result<()> {
        if msg.object_id == wl::WL_DISPLAY_ID {
            if msg.opcode == wl::WL_DISPLAY_EVT_ERROR {
                bail!("Wayland display error");
            }
            return Ok(());
        }
        if msg.object_id == self.dev_id {
            match msg.opcode {
                wl::DATA_CTRL_DEV_EVT_DATA_OFFER => {
                    let offer_id = wl::MsgReader::new(&msg.payload).u32()?;
                    self.offers.insert(offer_id, Vec::new());
                }
                wl::DATA_CTRL_DEV_EVT_SELECTION => {
                    let offer_id = wl::MsgReader::new(&msg.payload).u32()?;
                    self.on_selection(offer_id)?;
                }
                wl::DATA_CTRL_DEV_EVT_PRIMARY_SELECTION => {
                    let offer_id = wl::MsgReader::new(&msg.payload).u32()?;
                    if offer_id != 0 {
                        self.offers.remove(&offer_id);
                        let _ = destroy_object(&self.sock, offer_id, wl::DATA_CTRL_OFFER_REQ_DESTROY);
                    }
                }
                wl::DATA_CTRL_DEV_EVT_FINISHED => bail!("Data control device finished"),
                _ => {}
            }
            return Ok(());
        }
        if let Some(mimes) = self.offers.get_mut(&msg.object_id) {
            if msg.opcode == wl::DATA_CTRL_OFFER_EVT_OFFER {
                let mime = wl::MsgReader::new(&msg.payload).string()?;
                mimes.push(mime);
            }
            return Ok(());
        }
        if self.active_sources.contains_key(&msg.object_id) {
            match msg.opcode {
                wl::DATA_CTRL_SRC_EVT_SEND => {
                    let mime = wl::MsgReader::new(&msg.payload).string()?;
                    if let Some(fd) = self.sock.pop_fd() {
                        if let Some(content) = self.active_sources.get(&msg.object_id).cloned() {
                            spawn_lazy_send(content, mime, fd);
                        }
                    }
                }
                wl::DATA_CTRL_SRC_EVT_CANCELLED => {
                    self.active_sources.remove(&msg.object_id);
                    let _ = destroy_object(&self.sock, msg.object_id, wl::DATA_CTRL_SRC_REQ_DESTROY);
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn on_selection(&mut self, offer_id: u32) -> Result<()> {
        if let Some(prev) = self.current_offer.take() {
            if prev != offer_id {
                self.offers.remove(&prev);
                let _ = destroy_object(&self.sock, prev, wl::DATA_CTRL_OFFER_REQ_DESTROY);
            }
        }
        self.pending_reads.clear();
        self.loading_offer = None;

        if offer_id == 0 {
            if let Ok(mut guard) = self.shared.lock() {
                guard.snapshot.waiting = false;
                guard.snapshot.from_host = true;
                guard.snapshot.content = ClipboardContent::default();
                guard.snapshot.revision += 1;
            }
            return Ok(());
        }

        let mimes = self.offers.get(&offer_id).cloned().unwrap_or_default();
        self.current_offer = Some(offer_id);
        if mimes.iter().any(|m| m == &self.owner_marker) {
            // Self-echo from our own guest-to-host set_selection; keep our current state untouched.
            return Ok(());
        }

        let targets = select_receive_targets(&mimes);
        if targets.is_empty() {
            if let Ok(mut guard) = self.shared.lock() {
                guard.snapshot.waiting = false;
                guard.snapshot.from_host = true;
                guard.snapshot.content = ClipboardContent::default();
                guard.snapshot.revision += 1;
            }
            return Ok(());
        }

        if let Ok(mut guard) = self.shared.lock() {
            guard.snapshot.waiting = true;
        }
        self.loading_offer = Some(offer_id);
        let deadline = Instant::now() + RECEIVE_TIMEOUT;
        for (kind, mime, limit) in targets {
            let (read_fd, write_fd) = wl::make_pipe()?;
            let mut req = wl::MsgWriter::new(offer_id, wl::DATA_CTRL_OFFER_REQ_RECEIVE);
            req.string(&mime);
            self.sock.send(&req.finish()?, Some(write_fd.as_raw_fd()))?;
            drop(write_fd);
            self.pending_reads.push(PendingRead {
                kind,
                fd: read_fd,
                limit,
                buf: Vec::new(),
                deadline,
                done: false,
                failed: false,
            });
        }
        Ok(())
    }

    fn poll_pending_reads(&mut self) {
        if self.pending_reads.is_empty() {
            return;
        }
        let now = Instant::now();
        let mut all_done = true;
        let mut tmp = [0u8; 8192];
        for item in &mut self.pending_reads {
            if item.done {
                continue;
            }
            loop {
                let n = unsafe {
                    libc::read(
                        item.fd.as_raw_fd(),
                        tmp.as_mut_ptr() as *mut libc::c_void,
                        tmp.len(),
                    )
                };
                if n > 0 {
                    let n = n as usize;
                    if item.buf.len() + n > item.limit {
                        item.failed = true;
                        item.done = true;
                        break;
                    }
                    item.buf.extend_from_slice(&tmp[..n]);
                } else if n == 0 {
                    item.done = true;
                    break;
                } else {
                    let err = io::Error::last_os_error();
                    if err.kind() == io::ErrorKind::WouldBlock {
                        if now >= item.deadline {
                            item.failed = true;
                            item.done = true;
                        }
                        break;
                    } else if err.kind() != io::ErrorKind::Interrupted {
                        item.failed = true;
                        item.done = true;
                        break;
                    }
                }
            }
            if !item.done {
                all_done = false;
            }
        }
        if !all_done {
            return;
        }
        let completed = std::mem::take(&mut self.pending_reads);
        self.loading_offer = None;
        let content = decode_received_reads(&completed, self.decoder.as_ref());
        if let Ok(mut guard) = self.shared.lock() {
            guard.snapshot.waiting = false;
            guard.snapshot.from_host = true;
            if !content.files.is_empty() {
                eprintln!("Qemu clipboard: received {} host files", content.files.len());
            }
            guard.snapshot.content = content;
            guard.snapshot.revision += 1;
        }
    }

    fn flush_pending_publish(&mut self) -> Result<()> {
        let content = {
            let Ok(mut guard) = self.shared.lock() else {
                return Ok(());
            };
            guard.pending_publish.take()
        };
        let Some(content) = content else {
            return Ok(());
        };
        if !content.files.is_empty() {
            eprintln!("Qemu clipboard: publishing {} guest files", content.files.len());
        }
        let mimes = offered_mimes(&content, &self.owner_marker);
        if mimes.is_empty() {
            let mut clear = wl::MsgWriter::new(self.dev_id, wl::DATA_CTRL_DEV_REQ_SET_SELECTION);
            clear.u32(0);
            self.sock.send(&clear.finish()?, None)?;
            return Ok(());
        }
        let src_id = alloc_id(&mut self.next_id);
        let mut create = wl::MsgWriter::new(self.mgr_id, wl::DATA_CTRL_MGR_REQ_CREATE_SOURCE);
        create.u32(src_id);
        self.sock.send(&create.finish()?, None)?;
        for mime in &mimes {
            let mut offer = wl::MsgWriter::new(src_id, wl::DATA_CTRL_SRC_REQ_OFFER);
            offer.string(mime);
            self.sock.send(&offer.finish()?, None)?;
        }
        let mut set = wl::MsgWriter::new(self.dev_id, wl::DATA_CTRL_DEV_REQ_SET_SELECTION);
        set.u32(src_id);
        self.sock.send(&set.finish()?, None)?;
        self.active_sources.insert(src_id, content);
        Ok(())
    }
}

fn select_receive_targets(mimes: &[String]) -> Vec<(ReadKind, String, usize)> {
    let set: HashSet<&str> = mimes.iter().map(String::as_str).collect();
    let mut targets = Vec::new();
    if set.contains(MIME_GNOME_FILES) {
        targets.push((ReadKind::Files { gnome: true }, MIME_GNOME_FILES.into(), uri_list::MAX_URI_LIST_BYTES));
    } else if set.contains(MIME_URI_LIST) {
        targets.push((ReadKind::Files { gnome: false }, MIME_URI_LIST.into(), uri_list::MAX_URI_LIST_BYTES));
    }
    if let Some(m) = [MIME_HTML_UTF8, MIME_HTML, "text/html;charset=utf-16"]
        .into_iter()
        .find(|m| set.contains(m))
    {
        targets.push((ReadKind::Html, m.into(), wire::MAX_CLIPBOARD_HTML_BYTES * 2));
    }
    if set.contains(MIME_PNG) {
        targets.push((ReadKind::Photo { png: true }, MIME_PNG.into(), wire::MAX_CLIPBOARD_PNG_BYTES));
    } else if let Some(m) = ["image/jpeg", "image/webp", "image/bmp", "image/tiff", "image/avif", "image/heif", "image/heic"]
        .into_iter()
        .find(|m| set.contains(m))
    {
        targets.push((ReadKind::Photo { png: false }, m.into(), wire::MAX_CLIPBOARD_PNG_BYTES));
    }
    if let Some(m) = [MIME_UTF8_TEXT, MIME_UTF8_STRING, MIME_PLAIN_TEXT]
        .into_iter()
        .find(|m| set.contains(m))
    {
        targets.push((ReadKind::Text, m.into(), wire::MAX_CLIPBOARD_BYTES));
    }
    targets
}

fn decode_received_reads(reads: &[PendingRead], decoder: &dyn PhotoDecoder) -> ClipboardContent {
    let mut content = ClipboardContent::default();
    for item in reads {
        if item.failed || item.buf.is_empty() {
            continue;
        }
        match item.kind {
            ReadKind::Files { gnome } => {
                let paths = uri_list::parse_clipboard_file_uris(
                    &item.buf,
                    gnome,
                    wire::MAX_CLIPBOARD_FILES,
                );
                content.files = paths.into_iter().map(PathBuf::from).collect();
            }
            ReadKind::Html => {
                content.html = html::decode_clipboard_html(&item.buf);
            }
            ReadKind::Photo { png: true } => {
                if let Some(trimmed) = media::trim_png_to_iend(&item.buf) {
                    content.png = Some(trimmed.to_vec());
                }
            }
            ReadKind::Photo { png: false } => {
                if media::valid_encoded_photo(&item.buf) {
                    if let Ok(decoded) = decoder.decode_to_png(&item.buf) {
                        if let Some(trimmed) = media::trim_png_to_iend(&decoded) {
                            content.png = Some(trimmed.to_vec());
                        }
                    }
                }
            }
            ReadKind::Text => {
                if let Ok(text) = std::str::from_utf8(&item.buf) {
                    if text.len() <= wire::MAX_CLIPBOARD_BYTES {
                        content.text = Some(text.to_owned());
                    }
                }
            }
        }
    }
    content
}

fn spawn_lazy_send(content: ClipboardContent, mime: String, fd: OwnedFd) {
    thread::spawn(move || {
        let Some(payload) = format_mime_payload(&content, &mime) else {
            return;
        };
        let mut file = std::fs::File::from(fd);
        let deadline = Instant::now() + SEND_TIMEOUT;
        let mut written = 0usize;
        while written < payload.len() && Instant::now() < deadline {
            match file.write(&payload[written..]) {
                Ok(0) => break,
                Ok(n) => written += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    let mut pfd = libc::pollfd {
                        fd: file.as_raw_fd(),
                        events: libc::POLLOUT,
                        revents: 0,
                    };
                    let _ = unsafe { libc::poll(&mut pfd, 1, 50) };
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
    });
}

fn alloc_id(next: &mut u32) -> u32 {
    let id = *next;
    *next = next.wrapping_add(1).max(2);
    id
}

fn bind_global(
    sock: &wl::WaylandSocket,
    registry_id: u32,
    name: u32,
    iface: &str,
    version: u32,
    new_id: u32,
) -> Result<()> {
    let mut w = wl::MsgWriter::new(registry_id, wl::WL_REGISTRY_REQ_BIND);
    w.u32(name).string(iface).u32(version).u32(new_id);
    sock.send(&w.finish()?, None)
}

fn destroy_object(sock: &wl::WaylandSocket, id: u32, opcode: u16) -> Result<()> {
    sock.send(&wl::MsgWriter::new(id, opcode).finish()?, None)
}

fn poll_fd(fd: i32, timeout_ms: i32) {
    let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let _ = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
}

fn write_wake(fd: &OwnedFd) -> io::Result<()> {
    let byte = [1u8];
    let rc = unsafe { libc::write(fd.as_raw_fd(), byte.as_ptr() as *const _, 1) };
    if rc < 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn drain_wake(fd: &OwnedFd) {
    let mut sink = [0u8; 64];
    loop {
        let rc = unsafe { libc::read(fd.as_raw_fd(), sink.as_mut_ptr() as *mut _, sink.len()) };
        if rc <= 0 {
            break;
        }
    }
}
