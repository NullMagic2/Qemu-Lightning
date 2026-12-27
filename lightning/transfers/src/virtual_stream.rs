//! Module: lightning.transfers.virtual_stream
//! Purpose: Direct on-demand streaming between Ubuntu and Windows for both drag-and-drop and clipboard.
//! Created: 2026-12-26
//! Architecture:
//!   - Host -> Guest: COM `VirtualFilesData` (`CFSTR_FILEDESCRIPTORW` + `CFSTR_FILECONTENTS` IStream
//!     + `IDataObjectAsyncCapability`) streams directly from host via `HOST_STREAM_READ` while
//!     driving Windows' native `IOperationsProgressDialog` (`CLSID_ProgressDialog`) on every chunk,
//!     so even multi-GB single-file copies display real-time byte/speed progress, Pause, and Cancel.
//!   - Guest -> Host: `serve_guest_stream_reads` serves byte-range reads from Windows files directly
//!     to the host's read-only FUSE mount so Ubuntu / Nautilus shows its native copy progress dialog.

use super::{
    win32::{
        clipboard,
        com::{
            self, ComPtr, OleInitGuard, OperationsProgressDialog, StreamReader,
            VirtualDataProvider, DROPEFFECT_COPY, PDOPS_CANCELLED, PDOPS_PAUSED,
        },
        ffi, shell_drop, window as w32,
    },
    wire, Client,
};
use std::{
    fs::File,
    io::{self, Read, Seek, SeekFrom, Write},
    net::TcpStream,
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

/// Show the native Windows copy progress dialog immediately for multi-item/folder transfers
/// or single files >= 1 MiB, or after 250 ms if a smaller single-file stream is still active.
const IMMEDIATE_PROGRESS_BYTES: u64 = 1024 * 1024;
const DELAYED_PROGRESS_MS: u64 = 250;
const PROGRESS_IDLE_CLOSE_MS: u64 = 1500;
const BATCH_RESET_IDLE_MS: u64 = 2000;
const PROGRESS_TICK_MS: u64 = 40;

static ACTIVE_TRANSFERS: AtomicUsize = AtomicUsize::new(0);

pub fn active_transfer_count() -> usize {
    ACTIVE_TRANSFERS.load(Ordering::Acquire)
}

struct ActiveTransferGuard;

impl ActiveTransferGuard {
    fn acquire() -> Self {
        ACTIVE_TRANSFERS.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for ActiveTransferGuard {
    fn drop(&mut self) {
        ACTIVE_TRANSFERS.fetch_sub(1, Ordering::AcqRel);
    }
}

struct ProgressState {
    total_files: u64,
    total_bytes: u64,
    has_dirs: bool,
    target_dir: Option<PathBuf>,
    active_streams: usize,
    in_async_op: bool,
    started_at: Option<Instant>,
    last_activity: Instant,
    bytes_done: u64,
    files_done: u64,
    current_name: String,
    paused: bool,
    cancelled: bool,
    finished: bool,
    worker_running: bool,
}

impl ProgressState {
    fn should_show_immediately(&self) -> bool {
        self.total_files > 0
            && (self.has_dirs || self.total_files > 1 || self.total_bytes >= IMMEDIATE_PROGRESS_BYTES)
    }

    fn reset_if_new_batch(&mut self, now: Instant) {
        if self.active_streams == 0
            && !self.worker_running
            && (self.finished
                || self.started_at.is_none()
                || (self.total_files > 0 && self.files_done >= self.total_files)
                || now.saturating_duration_since(self.last_activity)
                    >= Duration::from_millis(BATCH_RESET_IDLE_MS))
        {
            self.bytes_done = 0;
            self.files_done = 0;
            self.paused = false;
            self.cancelled = false;
            self.finished = false;
            self.started_at = None;
        }
    }
}

struct TransferProgress {
    state: Mutex<ProgressState>,
}

impl TransferProgress {
    fn new(entries: &[VirtualEntry], target_dir: Option<PathBuf>) -> Arc<Self> {
        let mut total_files = 0u64;
        let mut total_bytes = 0u64;
        let mut has_dirs = false;
        for entry in entries {
            if entry.is_dir {
                has_dirs = true;
            } else {
                total_files += 1;
                total_bytes = total_bytes.saturating_add(entry.size);
            }
        }
        Arc::new(Self {
            state: Mutex::new(ProgressState {
                total_files,
                total_bytes,
                has_dirs,
                target_dir,
                active_streams: 0,
                in_async_op: false,
                started_at: None,
                last_activity: Instant::now(),
                bytes_done: 0,
                files_done: 0,
                current_name: String::new(),
                paused: false,
                cancelled: false,
                finished: false,
                worker_running: false,
            }),
        })
    }

    fn begin_async_op(self: &Arc<Self>) {
        let mut spawn_worker = false;
        if let Ok(mut st) = self.state.lock() {
            let now = Instant::now();
            st.reset_if_new_batch(now);
            if st.started_at.is_none() {
                st.started_at = Some(now);
            }
            st.in_async_op = true;
            st.last_activity = now;
            if !st.worker_running && st.should_show_immediately() {
                st.worker_running = true;
                spawn_worker = true;
            }
        }
        if spawn_worker {
            Self::spawn_dialog_thread(Arc::clone(self));
        }
    }

    fn end_op(&self) {
        if let Ok(mut st) = self.state.lock() {
            st.in_async_op = false;
            st.paused = false;
            if st.active_streams == 0 && (st.files_done > 0 || st.cancelled) {
                st.finished = true;
            }
        }
    }

    fn begin_stream(self: &Arc<Self>, relative_path: &str) {
        let mut spawn_worker = false;
        if let Ok(mut st) = self.state.lock() {
            let now = Instant::now();
            st.reset_if_new_batch(now);
            if st.started_at.is_none() {
                st.started_at = Some(now);
            }
            st.active_streams += 1;
            st.last_activity = now;
            st.current_name = relative_path.replace('/', "\\");
            if !st.worker_running
                && (st.should_show_immediately()
                    || st
                        .started_at
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(DELAYED_PROGRESS_MS)))
            {
                st.worker_running = true;
                spawn_worker = true;
            }
        }
        if spawn_worker {
            Self::spawn_dialog_thread(Arc::clone(self));
        }
    }

    fn wait_or_cancel(self: &Arc<Self>, socket: &mut Option<TcpStream>) -> io::Result<()> {
        loop {
            let (paused, cancelled, spawn_worker) = {
                let Ok(mut st) = self.state.lock() else {
                    return Ok(());
                };
                let mut spawn = false;
                if !st.worker_running
                    && !st.cancelled
                    && st
                        .started_at
                        .is_some_and(|t| t.elapsed() >= Duration::from_millis(DELAYED_PROGRESS_MS))
                {
                    st.worker_running = true;
                    spawn = true;
                }
                (st.paused, st.cancelled, spawn)
            };
            if spawn_worker {
                Self::spawn_dialog_thread(Arc::clone(self));
            }
            if cancelled {
                *socket = None;
                return Err(io::Error::from_raw_os_error(ffi::HRESULT_ERROR_CANCELLED));
            }
            if !paused {
                return Ok(());
            }
            // Drop any idle TCP socket while paused so long user pauses never time out;
            // `HostFileStream` reconnects seamlessly at `self.pos` upon resume.
            *socket = None;
            thread::sleep(Duration::from_millis(PROGRESS_TICK_MS));
        }
    }

    fn record_bytes(self: &Arc<Self>, count: u64) {
        let mut spawn_worker = false;
        if let Ok(mut st) = self.state.lock() {
            st.bytes_done = st.bytes_done.saturating_add(count);
            st.last_activity = Instant::now();
            if !st.worker_running
                && !st.cancelled
                && st
                    .started_at
                    .is_some_and(|t| t.elapsed() >= Duration::from_millis(DELAYED_PROGRESS_MS))
            {
                st.worker_running = true;
                spawn_worker = true;
            }
        }
        if spawn_worker {
            Self::spawn_dialog_thread(Arc::clone(self));
        }
    }

    fn finish_stream(&self, completed_file: bool) {
        if let Ok(mut st) = self.state.lock() {
            st.active_streams = st.active_streams.saturating_sub(1);
            if completed_file {
                st.files_done = st.files_done.saturating_add(1);
            }
            st.last_activity = Instant::now();
            if st.active_streams == 0 && (st.files_done >= st.total_files || st.cancelled) {
                st.finished = true;
                st.paused = false;
            }
        }
    }

    fn spawn_dialog_thread(progress: Arc<Self>) {
        thread::spawn(move || {
            w32::set_thread_dpi_aware_per_monitor_v2();
            let Ok(_ole) = OleInitGuard::init() else {
                if let Ok(mut st) = progress.state.lock() {
                    st.worker_running = false;
                }
                return;
            };
            let target_dir = progress
                .state
                .lock()
                .ok()
                .and_then(|st| st.target_dir.clone());
            let Ok(dialog) = OperationsProgressDialog::start_copy(target_dir.is_some()) else {
                super::ole_drag::log_drag("progress dialog failed to start");
                if let Ok(mut st) = progress.state.lock() {
                    st.worker_running = false;
                }
                return;
            };
            super::ole_drag::log_drag("progress dialog started");
            let base_dir = target_dir
                .clone()
                .unwrap_or_else(|| PathBuf::from(r"C:\"));
            let mut shown_name = String::new();

            loop {
                w32::pump_pending_messages();
                let dialog_status = dialog.status();
                let snapshot = {
                    let Ok(mut st) = progress.state.lock() else {
                        break;
                    };
                    if dialog_status == PDOPS_CANCELLED {
                        st.cancelled = true;
                        st.paused = false;
                        st.finished = true;
                    } else {
                        st.paused = dialog_status == PDOPS_PAUSED;
                    }
                    let idle_done = !st.in_async_op
                        && st.active_streams == 0
                        && !st.paused
                        && st.last_activity.elapsed()
                            >= Duration::from_millis(PROGRESS_IDLE_CLOSE_MS);
                    if st.finished || idle_done {
                        super::ole_drag::log_drag(&format!(
                            "progress dialog closing files={}/{} bytes={}/{}",
                            st.files_done, st.total_files, st.bytes_done, st.total_bytes
                        ));
                        st.worker_running = false;
                        st.paused = false;
                        st.finished = false;
                        st.started_at = None;
                        break;
                    }
                    (
                        st.bytes_done,
                        st.total_bytes,
                        st.files_done,
                        st.total_files,
                        st.current_name.clone(),
                    )
                };
                let (bytes_done, total_bytes, files_done, total_files, current_name) = snapshot;
                if !current_name.is_empty() && current_name != shown_name {
                    shown_name = current_name;
                    let leaf = shown_name
                        .rsplit('\\')
                        .next()
                        .unwrap_or(&shown_name);
                    dialog.set_locations(target_dir.as_deref(), &base_dir.join(leaf));
                }
                dialog.update(bytes_done, total_bytes, files_done, total_files);
                w32::pump_pending_messages();
                thread::sleep(Duration::from_millis(PROGRESS_TICK_MS));
            }
            drop(dialog);
            w32::pump_pending_messages();
        });
    }
}

/// One virtual file or directory offered by the host for on-demand streaming into Windows.
#[derive(Clone)]
pub struct VirtualEntry {
    pub stream_id: String,
    pub entry_index: u32,
    pub relative_path: String,
    pub is_dir: bool,
    pub size: u64,
}

/// On-demand TCP-backed COM `IStream` reader for a single host file.
struct HostFileStream {
    client: Client,
    stream_id: String,
    entry_index: u32,
    size: u64,
    pos: u64,
    max_pos: u64,
    socket: Option<TcpStream>,
    progress: Arc<TransferProgress>,
    _keepalive: Arc<()>,
    _active: ActiveTransferGuard,
}

impl HostFileStream {
    fn open_socket(&mut self) -> io::Result<()> {
        let remaining = self.size.saturating_sub(self.pos);
        let mut socket = self.client.connect(wire::HOST_STREAM_READ)?;
        wire::text_write(&mut socket, &self.stream_id)?;
        wire::u64_write(&mut socket, u64::from(self.entry_index))?;
        wire::u64_write(&mut socket, self.pos)?;
        wire::u64_write(&mut socket, remaining)?;
        socket.flush()?;
        wire::check_status(&mut socket)?;
        let declared = wire::u64_read(&mut socket)?;
        if declared != remaining {
            return Err(wire::fail("Host file size changed during transfer"));
        }
        self.socket = Some(socket);
        Ok(())
    }
}

impl Drop for HostFileStream {
    fn drop(&mut self) {
        self.progress.finish_stream(self.max_pos >= self.size);
    }
}

impl StreamReader for HostFileStream {
    fn size(&self) -> u64 {
        self.size
    }

    fn position(&self) -> u64 {
        self.pos
    }

    fn read_bytes(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.progress.wait_or_cancel(&mut self.socket)?;
        if self.pos >= self.size || buf.is_empty() {
            return Ok(0);
        }
        if self.socket.is_none() {
            self.open_socket()?;
        }
        let max_read = (self.size - self.pos).min(buf.len() as u64) as usize;
        let sock = self.socket.as_mut().unwrap();
        loop {
            match sock.read(&mut buf[..max_read]) {
                Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                Ok(0) => {
                    self.socket = None;
                    return Ok(0);
                }
                Ok(n) => {
                    self.pos += n as u64;
                    if self.pos > self.max_pos {
                        let newly_read = self.pos - self.max_pos;
                        self.max_pos = self.pos;
                        self.progress.record_bytes(newly_read);
                    }
                    if self.pos >= self.size {
                        self.socket = None;
                    }
                    return Ok(n);
                }
                Err(err) => {
                    self.socket = None;
                    return Err(err);
                }
            }
        }
    }

    fn seek_to(&mut self, pos: u64) -> io::Result<u64> {
        let clamped = pos.min(self.size);
        if clamped != self.pos {
            self.socket = None;
            self.pos = clamped;
        }
        Ok(self.pos)
    }
}

/// COM `IDataObject` + `IDataObjectAsyncCapability` provider backed by host `HOST_STREAM_READ`.
pub struct VirtualFilesData {
    client: Client,
    entries: Vec<VirtualEntry>,
    extra_formats: Vec<(u16, Vec<u8>)>,
    done_ids: Vec<String>,
    done_sent: AtomicBool,
    progress: Arc<TransferProgress>,
    keepalive: Arc<()>,
    cf_descriptor: u16,
    cf_contents: u16,
    cf_drop_effect: u16,
}

impl VirtualFilesData {
    pub fn new(
        client: Client,
        entries: Vec<VirtualEntry>,
        extra_formats: Vec<(u16, Vec<u8>)>,
        done_ids: Vec<String>,
    ) -> Self {
        Self::with_target_dir(client, entries, extra_formats, done_ids, None)
    }

    pub fn with_target_dir(
        client: Client,
        entries: Vec<VirtualEntry>,
        extra_formats: Vec<(u16, Vec<u8>)>,
        done_ids: Vec<String>,
        target_dir: Option<PathBuf>,
    ) -> Self {
        let progress = TransferProgress::new(&entries, target_dir);
        Self {
            client,
            entries,
            extra_formats,
            done_ids,
            done_sent: AtomicBool::new(false),
            progress,
            keepalive: Arc::new(()),
            cf_descriptor: clipboard::register_format(shell_drop::FILE_GROUP_DESCRIPTOR_W_NAME)
                as u16,
            cf_contents: clipboard::register_format(shell_drop::FILE_CONTENTS_NAME) as u16,
            cf_drop_effect: clipboard::register_format(shell_drop::PREFERRED_DROP_EFFECT_NAME)
                as u16,
        }
    }

    pub fn keepalive(&self) -> Arc<()> {
        Arc::clone(&self.keepalive)
    }

    fn notify_done(&self) {
        self.progress.end_op();
        if self.done_ids.is_empty() || self.done_sent.swap(true, Ordering::AcqRel) {
            return;
        }
        for id in &self.done_ids {
            if let Ok(mut sock) = self.client.connect(wire::HOST_STREAM_DONE) {
                let _ = wire::text_write(&mut sock, id);
                let _ = sock.flush();
                let _ = wire::check_status(&mut sock);
            }
        }
    }
}

impl Drop for VirtualFilesData {
    fn drop(&mut self) {
        self.notify_done();
    }
}

impl VirtualDataProvider for VirtualFilesData {
    fn file_contents_format(&self) -> u16 {
        self.cf_contents
    }

    fn entry_count(&self) -> usize {
        self.entries.len()
    }

    fn hglobal_formats(&self) -> Vec<u16> {
        let mut formats = Vec::with_capacity(2 + self.extra_formats.len());
        if self.cf_descriptor != 0 {
            formats.push(self.cf_descriptor);
        }
        if self.cf_drop_effect != 0 {
            formats.push(self.cf_drop_effect);
        }
        for &(fmt, _) in &self.extra_formats {
            if fmt != 0 && !formats.contains(&fmt) {
                formats.push(fmt);
            }
        }
        formats
    }

    fn render_hglobal(&self, format: u16) -> Option<Vec<u8>> {
        if format == self.cf_descriptor {
            let descriptor = shell_drop::encode_file_group_descriptor_w(
                self.entries
                    .iter()
                    .map(|e| (e.relative_path.as_str(), e.is_dir, e.size)),
            );
            return Some(descriptor);
        }
        if format == self.cf_drop_effect {
            return Some(DROPEFFECT_COPY.to_le_bytes().to_vec());
        }
        self.extra_formats
            .iter()
            .find(|(fmt, _)| *fmt == format)
            .map(|(_, bytes)| bytes.clone())
    }

    fn open_file_stream(&self, index: usize) -> Option<ComPtr> {
        let entry = self.entries.get(index)?;
        if entry.is_dir {
            return None;
        }
        self.progress.begin_stream(&entry.relative_path);
        Some(com::create_istream(HostFileStream {
            client: self.client.clone(),
            stream_id: entry.stream_id.clone(),
            entry_index: entry.entry_index,
            size: entry.size,
            pos: 0,
            max_pos: 0,
            socket: None,
            progress: Arc::clone(&self.progress),
            _keepalive: Arc::clone(&self.keepalive),
            _active: ActiveTransferGuard::acquire(),
        }))
    }

    fn on_start_operation(&self) {
        self.progress.begin_async_op();
    }

    fn on_end_operation(&self) {
        self.notify_done();
    }
}

/// Fetch a host drop manifest without downloading any file bytes.
pub fn fetch_host_manifest(client: &Client, ids: &[String]) -> io::Result<Vec<VirtualEntry>> {
    let mut all = Vec::new();
    for id in ids {
        let mut stream = client.connect(wire::HOST_STREAM_MANIFEST)?;
        wire::text_write(&mut stream, id)?;
        stream.flush()?;
        wire::check_status(&mut stream)?;
        let entries = wire::read_stream_manifest(&mut stream)?;
        for (idx, entry) in entries.into_iter().enumerate() {
            all.push(VirtualEntry {
                stream_id: id.clone(),
                entry_index: idx as u32,
                relative_path: entry.relative_path,
                is_dir: entry.is_dir,
                size: entry.size,
            });
        }
    }
    if all.is_empty() {
        return Err(wire::fail("Empty host stream manifest"));
    }
    Ok(all)
}

/// Serve byte-range requests from the host's read-only FUSE mount directly out of local Windows files.
pub fn serve_guest_stream_reads(mut stream: TcpStream, sources: Vec<Option<PathBuf>>) {
    let _active = ActiveTransferGuard::acquire();
    let mut cached: Option<(u32, File, u64)> = None;
    let mut buf = vec![0u8; 512 * 1024];
    loop {
        let mut req = [0u8; 16];
        if stream.read_exact(&mut req).is_err() {
            return;
        }
        let entry_index = u32::from_le_bytes([req[0], req[1], req[2], req[3]]);
        if entry_index == wire::GUEST_STREAM_CLOSE {
            return;
        }
        let offset = u64::from_le_bytes([
            req[4], req[5], req[6], req[7], req[8], req[9], req[10], req[11],
        ]);
        let len = u32::from_le_bytes([req[12], req[13], req[14], req[15]]) as usize;
        let read_result = (|| -> io::Result<usize> {
            let Some(Some(path)) = sources.get(entry_index as usize) else {
                return Err(wire::fail("Invalid guest stream entry"));
            };
            let need_open = cached
                .as_ref()
                .is_none_or(|(idx, _, _)| *idx != entry_index);
            if need_open {
                let file = wire::open_safe_local_file(path)?;
                cached = Some((entry_index, file, 0));
            }
            let (_, file, cur_pos) = cached.as_mut().unwrap();
            if *cur_pos != offset {
                file.seek(SeekFrom::Start(offset))?;
                *cur_pos = offset;
            }
            let want = len.min(buf.len());
            let mut got = 0usize;
            while got < want {
                match file.read(&mut buf[got..want]) {
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(err) => return Err(err),
                }
            }
            *cur_pos += got as u64;
            Ok(got)
        })();
        match read_result {
            Ok(n) => {
                let mut hdr = [0u8; 5];
                hdr[0] = wire::SUCCESS;
                hdr[1..5].copy_from_slice(&(n as u32).to_le_bytes());
                if stream.write_all(&hdr).is_err()
                    || (n > 0 && stream.write_all(&buf[..n]).is_err())
                    || stream.flush().is_err()
                {
                    return;
                }
            }
            Err(_) => {
                cached = None;
                let hdr = [wire::FAILURE, 0, 0, 0, 0];
                if stream.write_all(&hdr).is_err() || stream.flush().is_err() {
                    return;
                }
            }
        }
    }
}
