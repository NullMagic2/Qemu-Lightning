//! Module: lightning.manager.transfers.server
//! Purpose: Loopback authenticated TCP server, QMP connection pool, and Bridge facade.
//! Created: 2026-12-24
//! Architecture: Authenticates each guest connection with a constant-time token check and
//! dispatches to Inbox, ClipboardBroker, drag_broker, or apps::serve.

use super::{
    clipboard_broker::ClipboardBroker,
    drag_broker,
    fuse_mount::{FuseMount, GuestByteSource, TcpGuestSource},
    inbox::Inbox,
    stream_store::HostStreamStore,
    NullPhotoDecoder, PhotoDecoder, QmpExecutor,
};
use anyhow::{ensure, Result};
use lightning_protocol::wire;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::fd::AsRawFd,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const MAX_CONNECTIONS: usize = 16;
const ACCEPT_POLL_MS: i32 = 250;
const ACTIVE_SECONDS: u64 = 10;

/// Executes QMP commands on demand without holding QEMU's single-client QMP socket open
/// across polls, so lifecycle actions (status polling, shutdown, power off) are never starved.
#[derive(Default)]
pub struct QmpPool;

impl QmpExecutor for QmpPool {
    fn execute(
        &self,
        socket: &Path,
        command: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value> {
        let mut qmp = crate::qmp::Qmp::connect(socket)?;
        qmp.execute(command, arguments)
    }

    fn reset(&self) {}
}

#[derive(Serialize, Deserialize)]
struct Credentials {
    port: u16,
    token: String,
}

impl Credentials {
    fn load(root: &Path) -> Result<Option<Self>> {
        let config = root.join("connection.json");
        if !config.try_exists()? {
            return Ok(None);
        }
        let saved: Self = serde_json::from_slice(&fs::read(config)?)?;
        ensure!(
            saved.port != 0 && wire::valid_token_id(&saved.token),
            "Invalid saved transfer credentials"
        );
        Ok(Some(saved))
    }

    fn create(root: &Path, listener: &TcpListener) -> Result<Self> {
        let credentials = Self {
            port: listener.local_addr()?.port(),
            token: uuid::Uuid::new_v4().simple().to_string(),
        };
        let mut file = tempfile::NamedTempFile::new_in(root)?;
        serde_json::to_writer(&mut file, &credentials)?;
        file.persist_noclobber(root.join("connection.json"))?;
        Ok(credentials)
    }

    fn configuration(&self) -> String {
        format!("10.0.2.2:{}\n{}\n", self.port, self.token)
    }
}

struct ServerContext {
    inbox: Inbox,
    streams: HostStreamStore,
    fuse: Mutex<Option<Arc<FuseMount>>>,
    token: String,
    seen: Arc<AtomicU64>,
    uploads: Arc<Mutex<()>>,
    applications: Arc<Mutex<crate::apps::State>>,
    drag: Arc<crate::drag::State>,
    clipboard: Arc<ClipboardBroker>,
    qmp: Arc<QmpPool>,
    decoder: Arc<dyn PhotoDecoder>,
}

impl ServerContext {
    fn ensure_fuse(&self) -> Result<Arc<FuseMount>> {
        let mut guard = self
            .fuse
            .lock()
            .map_err(|_| anyhow::anyhow!("FUSE mount state unavailable"))?;
        if let Some(mount) = guard.as_ref() {
            return Ok(Arc::clone(mount));
        }
        let mount = Arc::new(FuseMount::open(self.inbox.root())?);
        *guard = Some(Arc::clone(&mount));
        Ok(mount)
    }
}

pub struct Bridge {
    pub drag: Arc<crate::drag::State>,
    pub applications: Arc<Mutex<crate::apps::State>>,
    inbox: Inbox,
    streams: HostStreamStore,
    clipboard: Arc<ClipboardBroker>,
    qmp: Arc<QmpPool>,
    credentials: Credentials,
    alive: Arc<AtomicBool>,
    listener: Option<thread::JoinHandle<()>>,
    seen: Arc<AtomicU64>,
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        self.drag.set_gesture(false, true);
        self.clipboard.set_enabled(false);
        self.qmp.reset();
        // Return the port before another manager can start the same VM.
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

impl Bridge {
    /// Reuse the VM's saved endpoint even when another manager owns the
    /// listener. For first-time setup reserve a port without starting a server.
    pub(crate) fn setup_configuration(root: &Path) -> Result<String> {
        fs::create_dir_all(root)?;
        let credentials = match Credentials::load(root)? {
            Some(saved) => saved,
            None => Credentials::create(root, &TcpListener::bind(("127.0.0.1", 0))?)?,
        };
        Ok(credentials.configuration())
    }

    pub fn open(root: PathBuf) -> Result<Self> {
        Self::open_with_decoder(root, Arc::new(NullPhotoDecoder))
    }

    pub fn open_with_decoder(root: PathBuf, decoder: Arc<dyn PhotoDecoder>) -> Result<Self> {
        let clipboard = crate::clipboard::connect_system_clipboard(decoder.clone());
        Self::open_with_backends(root, decoder, clipboard)
    }

    pub fn open_with_backends(
        root: PathBuf,
        decoder: Arc<dyn PhotoDecoder>,
        host_clipboard: Arc<dyn crate::clipboard::HostClipboard>,
    ) -> Result<Self> {
        let inbox = Inbox::open(root)?;
        let old = Credentials::load(inbox.root())?;
        let port = old.as_ref().map_or(0, |saved| saved.port);
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let credentials = match old {
            Some(saved) => saved,
            None => Credentials::create(inbox.root(), &listener)?,
        };
        listener.set_nonblocking(true)?;

        let alive = Arc::new(AtomicBool::new(true));
        let seen = Arc::new(AtomicU64::new(0));
        let count = Arc::new(AtomicUsize::new(0));
        let streams = HostStreamStore::default();
        let applications = Arc::new(Mutex::new(crate::apps::State::default()));
        let drag = Arc::new(crate::drag::State::default());
        let clipboard = Arc::new(ClipboardBroker::new(host_clipboard));
        let qmp = Arc::new(QmpPool::default());

        let context = Arc::new(ServerContext {
            inbox: inbox.clone(),
            streams: streams.clone(),
            fuse: Mutex::new(None),
            token: credentials.token.clone(),
            seen: seen.clone(),
            uploads: Arc::new(Mutex::new(())),
            applications: applications.clone(),
            drag: drag.clone(),
            clipboard: clipboard.clone(),
            qmp: qmp.clone(),
            decoder,
        });
        let serving = alive.clone();
        let listener = thread::spawn(move || accept_loop(listener, serving, count, context));

        Ok(Self {
            drag,
            applications,
            inbox,
            streams,
            clipboard,
            qmp,
            credentials,
            alive,
            listener: Some(listener),
            seen,
        })
    }

    pub fn set_clipboard_enabled(&self, enabled: bool) {
        self.clipboard.set_enabled(enabled);
    }

    pub fn queue(&self, path: &Path) -> Result<()> {
        self.inbox.queue_file(path).map(|_| ())
    }

    pub fn queue_window_drop(&self, id: u64, paths: &[PathBuf], x: u64, y: u64) -> Result<()> {
        anyhow::ensure!(x <= wire::COORDINATE_MAX && y <= wire::COORDINATE_MAX
            && !paths.is_empty() && paths.len() <= wire::MAX_QUEUE_FILES as usize, "Invalid window drop");
        let (token, _) = self.streams.register(paths)?;
        let mut apps = self.applications.lock().map_err(|_| anyhow::anyhow!("Sharing state unavailable"))?;
        let result = apps.queue_drop(crate::apps::wire::WindowDrop {
            id, x: x as u32, y: y as u32, token: token.clone(),
        });
        if result.is_err() { self.streams.remove(&token); }
        result
    }

    pub fn queue_drop(&self, paths: &[PathBuf], x: u64, y: u64) -> Result<()> {
        drag_broker::queue_drop(&self.streams, &self.drag, paths, x, y)
    }

    /// Forward a drop from a secondary manager window (e.g. after `Reconnect display`)
    /// to the VM-owning `Bridge` listening on `connection.json`.
    pub fn forward_drop(root: &Path, paths: &[PathBuf], x: u64, y: u64) -> Result<()> {
        ensure!(
            !paths.is_empty() && paths.len() <= wire::MAX_QUEUE_FILES as usize,
            "Invalid drop file count"
        );
        let credentials = Credentials::load(root)?
            .ok_or_else(|| anyhow::anyhow!("Windows guest tools are not connected."))?;
        let timeout = Duration::from_secs(wire::IO_SECONDS);
        let addr = std::net::SocketAddr::from(([127, 0, 0, 1], credentials.port));
        let mut stream = TcpStream::connect_timeout(&addr, timeout)
            .map_err(|_| anyhow::anyhow!("Windows guest tools are not connected."))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;
        wire::authenticate(&mut stream, &credentials.token, wire::HOST_FORWARD_DROP)?;
        wire::u64_write(&mut stream, x)?;
        wire::u64_write(&mut stream, y)?;
        wire::u64_write(&mut stream, paths.len() as u64)?;
        for path in paths {
            let text = path
                .to_str()
                .ok_or_else(|| anyhow::anyhow!("Dropped file path must be valid UTF-8"))?;
            ensure!(
                !text.is_empty() && text.len() <= wire::MAX_FORWARD_PATH_BYTES,
                "Dropped file path is invalid"
            );
            wire::u64_write(&mut stream, text.len() as u64)?;
            stream.write_all(text.as_bytes())?;
        }
        stream.flush()?;
        wire::check_status(&mut stream)
            .map_err(|_| anyhow::anyhow!("Windows guest tools are not connected."))?;
        Ok(())
    }

    pub fn status(&self) -> Result<(bool, Vec<PathBuf>, usize)> {
        let active = now().saturating_sub(self.seen.load(Ordering::Acquire)) < ACTIVE_SECONDS;
        Ok((
            active,
            self.inbox.list_received()?,
            self.inbox.pending_count()?,
        ))
    }

    pub fn configuration(&self) -> String {
        self.credentials.configuration()
    }

    #[cfg(test)]
    pub(super) fn port(&self) -> u16 {
        self.credentials.port
    }

    #[cfg(test)]
    pub(super) fn token(&self) -> &str {
        &self.credentials.token
    }

    #[cfg(test)]
    pub(super) fn root(&self) -> &Path {
        self.inbox.root()
    }
}

fn accept_loop(
    listener: TcpListener,
    serving: Arc<AtomicBool>,
    count: Arc<AtomicUsize>,
    context: Arc<ServerContext>,
) {
    let mut pfd = libc::pollfd {
        fd: listener.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    while serving.load(Ordering::Acquire) {
        pfd.revents = 0;
        let ready = unsafe { libc::poll(&mut pfd, 1, ACCEPT_POLL_MS) };
        if ready <= 0 {
            continue;
        }
        while serving.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((stream, _)) => {
                    if count.load(Ordering::Acquire) >= MAX_CONNECTIONS {
                        continue;
                    }
                    count.fetch_add(1, Ordering::AcqRel);
                    let count = count.clone();
                    let ctx = context.clone();
                    thread::spawn(move || {
                        let _ = serve(stream, &ctx);
                        count.fetch_sub(1, Ordering::AcqRel);
                    });
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(_) => return,
            }
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn serve(mut stream: TcpStream, ctx: &ServerContext) -> Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(wire::IO_SECONDS)))?;
    stream.set_write_timeout(Some(Duration::from_secs(wire::IO_SECONDS)))?;
    let mut magic = [0; wire::MAGIC.len()];
    stream.read_exact(&mut magic)?;
    ensure!(magic == wire::MAGIC, "Invalid transfer framing");
    let mut supplied = [0; wire::TOKEN_BYTES];
    stream.read_exact(&mut supplied)?;
    ensure!(
        supplied
            .iter()
            .zip(ctx.token.as_bytes())
            .fold(0u8, |difference, (a, b)| difference | (a ^ b))
            == 0,
        "Invalid transfer token"
    );
    let mut operation = [0];
    stream.read_exact(&mut operation)?;
    if operation[0] != wire::HOST_FORWARD_DROP {
        ctx.seen.store(now(), Ordering::Release);
    }
    let bulk = matches!(
        operation[0],
        wire::HOST_STREAM_READ
            | wire::GUEST_STREAM_EXPORT
            | wire::GET_TREE
            | wire::DRAG_EXPORT_TREE
            | wire::CLIPBOARD_PUT_FILES
    );
    if bulk {
        let idle = Some(Duration::from_secs(wire::BULK_IDLE_SECONDS));
        stream.set_read_timeout(idle)?;
        stream.set_write_timeout(idle)?;
    }
    let decoder = ctx.decoder.as_ref();
    if operation[0] == wire::GUEST_STREAM_EXPORT {
        return serve_guest_stream_export(stream, ctx, decoder);
    }
    let result = (|| -> Result<()> {
        match operation[0] {
            wire::CLIPBOARD_SYNC_FILES => {
                ctx.clipboard.serve_formats(&mut stream, decoder, true)?
            }
            wire::CLIPBOARD_PUT_FILES => {
                let _upload = ctx
                    .uploads
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Upload state unavailable"))?;
                ctx.clipboard
                    .serve_guest_files(&mut stream, &ctx.inbox, decoder)?
            }
            wire::CLIPBOARD_SYNC_FORMATS => {
                ctx.clipboard.serve_formats(&mut stream, decoder, false)?
            }
            wire::CLIPBOARD_GET_FILE => ctx.clipboard.serve_get_file(&mut stream)?,
            wire::CLIPBOARD_SYNC | wire::CLIPBOARD_SYNC_WITH_CLEAR => ctx
                .clipboard
                .serve_text_sync(&mut stream, operation[0] == wire::CLIPBOARD_SYNC_WITH_CLEAR)?,
            op @ (crate::apps::wire::STREAM
                | crate::apps::wire::WINDOW_STREAM
                | crate::apps::wire::APP_STREAM
                | crate::apps::wire::APP_STREAM_V2) => {
                crate::apps::serve_connection(&mut stream, &ctx.applications, op)?
            }
            crate::apps::wire::OPERATION => crate::apps::serve(&mut stream, &ctx.applications)?,
            wire::DRAG_POLL => {
                drag_broker::serve_poll(&mut stream, &ctx.streams, &ctx.drag, ctx.qmp.as_ref())?
            }
            wire::DRAG_EXPORT => {
                let _upload = ctx
                    .uploads
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Upload state unavailable"))?;
                drag_broker::serve_export(&mut stream, &ctx.inbox, &ctx.drag)?
            }
            wire::DRAG_EXPORT_TREE => {
                let _upload = ctx
                    .uploads
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Upload state unavailable"))?;
                drag_broker::serve_export_tree(&mut stream, &ctx.inbox, &ctx.drag)?
            }
            wire::HOST_STREAM_MANIFEST => ctx.streams.serve_manifest(&mut stream)?,
            wire::HOST_STREAM_READ => ctx.streams.serve_read(&ctx.clipboard, &mut stream)?,
            wire::HOST_STREAM_DONE => ctx.streams.serve_done(&mut stream)?,
            wire::HOST_FORWARD_DROP => {
                ensure!(
                    now().saturating_sub(ctx.seen.load(Ordering::Acquire)) < ACTIVE_SECONDS,
                    "Windows guest tools are not connected."
                );
                let x = wire::u64_read(&mut stream)?;
                let y = wire::u64_read(&mut stream)?;
                let count = wire::u64_read(&mut stream)?;
                ensure!(
                    count > 0 && count <= wire::MAX_QUEUE_FILES,
                    "Invalid forwarded drop count"
                );
                let mut paths = Vec::with_capacity(count as usize);
                for _ in 0..count {
                    let len = wire::u64_read(&mut stream)?;
                    ensure!(
                        len > 0 && len <= wire::MAX_FORWARD_PATH_BYTES as u64,
                        "Invalid forwarded drop path"
                    );
                    let mut raw = vec![0u8; len as usize];
                    stream.read_exact(&mut raw)?;
                    paths.push(PathBuf::from(String::from_utf8(raw)?));
                }
                drag_broker::queue_drop(&ctx.streams, &ctx.drag, &paths, x, y)?;
                stream.write_all(&[wire::SUCCESS])?;
            }
            wire::GET_TREE => {
                let id = wire::text_read(&mut stream)?;
                ensure!(wire::valid_token_id(&id), "Invalid transfer identity");
                if !ctx.streams.serve_get_tree(&id, &mut stream)? {
                    let directory = ctx.inbox.pending_dir().join(&id);
                    let mut roots = Vec::new();
                    for entry in fs::read_dir(&directory)? {
                        roots.push(entry?.path());
                    }
                    let (entries, _) = wire::collect_local_tree(
                        &roots,
                        wire::MAX_CLIPBOARD_FILES,
                        wire::MAX_FILE_BYTES,
                    )?;
                    stream.write_all(&[wire::SUCCESS])?;
                    wire::write_collected_tree(&mut stream, &entries, wire::MAX_FILE_BYTES)?;
                }
            }
            wire::LIST => ctx.inbox.serve_list(&mut stream)?,
            wire::GET => ctx.inbox.serve_get(&mut stream)?,
            wire::ACK => {
                let id = wire::text_read(&mut stream)?;
                ensure!(wire::valid_token_id(&id), "Invalid transfer identity");
                ctx.streams.remove(&id);
                let directory = ctx.inbox.pending_dir().join(&id);
                if directory.exists() {
                    fs::remove_dir_all(directory)?;
                }
                stream.write_all(&[wire::SUCCESS])?;
            }
            wire::PUT => {
                let _upload = ctx
                    .uploads
                    .lock()
                    .map_err(|_| anyhow::anyhow!("Upload worker unavailable"))?;
                ctx.inbox.serve_put(&mut stream)?
            }
            _ => anyhow::bail!("Unknown transfer operation"),
        };
        Ok(())
    })();

    if let Err(error) = &result {
        if bulk {
            eprintln!("File transfer {}: {error:#}", operation[0]);
        }
        let _ = stream.write_all(&[wire::FAILURE]);
    }
    result
}

/// Expose a guest drag or clipboard selection immediately through the read-only FUSE mount
/// and retain `stream` as the on-demand byte reader for Ubuntu / Nautilus.
fn serve_guest_stream_export(
    stream: TcpStream,
    ctx: &ServerContext,
    decoder: &dyn PhotoDecoder,
) -> Result<()> {
    let mut slot = Some(stream);
    let result = (|| -> Result<()> {
        let mut kind = [0u8; 1];
        slot.as_mut().unwrap().read_exact(&mut kind)?;
        match kind[0] {
            wire::GUEST_EXPORT_DRAG => {
                ensure!(
                    ctx.drag.armed.load(Ordering::Acquire),
                    "No display drag gesture active"
                );
                let entries = wire::read_stream_manifest(slot.as_mut().unwrap())?;
                let fuse = ctx.ensure_fuse()?;
                let peer = Arc::new(TcpGuestSource::new_pending());
                let paths = fuse.register(&entries, peer.clone())?;
                {
                    let s = slot.as_mut().unwrap();
                    s.write_all(&[wire::SUCCESS])?;
                    s.flush()?;
                }
                peer.attach(slot.take().unwrap());
                ctx.drag
                    .publish_outgoing(paths)
                    .map_err(anyhow::Error::msg)?;
                Ok(())
            }
            wire::GUEST_EXPORT_CLIPBOARD => {
                let version = wire::ClipboardVersion::read(slot.as_mut().unwrap())?;
                let bundle = wire::clipboard_bundle_read(slot.as_mut().unwrap())?;
                let entries = wire::read_stream_manifest(slot.as_mut().unwrap())?;
                let fuse = ctx.ensure_fuse()?;
                let peer = Arc::new(TcpGuestSource::new_pending());
                let paths = fuse.register(&entries, peer.clone())?;
                let accepted = {
                    let s = slot.as_mut().unwrap();
                    let ok = ctx.clipboard.publish_guest_stream_files(
                        s,
                        decoder,
                        version,
                        bundle,
                        &paths,
                    )?;
                    s.flush()?;
                    ok
                };
                if accepted {
                    peer.attach(slot.take().unwrap());
                } else {
                    peer.close();
                }
                Ok(())
            }
            _ => anyhow::bail!("Unknown guest stream export kind"),
        }
    })();
    if let Err(error) = &result {
        eprintln!("Guest stream export failed: {error:#}");
        if let Some(mut s) = slot {
            let _ = s.write_all(&[wire::FAILURE]);
        }
    }
    result
}
