//! Module: lightning.manager.transfers.server
//! Purpose: Loopback authenticated TCP server, QMP connection pool, and Bridge facade.
//! Created: 2026-12-24
//! Architecture: Authenticates each guest connection with a constant-time token check and
//! dispatches to Inbox, ClipboardBroker, drag_broker, or apps::serve.

use super::{
    clipboard_broker::ClipboardBroker, drag_broker, inbox::Inbox, NullPhotoDecoder, PhotoDecoder,
    QmpExecutor,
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

const MAX_CONNECTIONS: usize = 4;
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
    token: String,
    seen: Arc<AtomicU64>,
    uploads: Arc<Mutex<()>>,
    applications: Arc<Mutex<crate::apps::State>>,
    drag: Arc<crate::drag::State>,
    clipboard: Arc<ClipboardBroker>,
    qmp: Arc<QmpPool>,
    decoder: Arc<dyn PhotoDecoder>,
}

pub struct Bridge {
    pub drag: Arc<crate::drag::State>,
    pub applications: Arc<Mutex<crate::apps::State>>,
    inbox: Inbox,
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
        self.drag.set_armed(false);
        self.clipboard.set_enabled(false);
        self.qmp.reset();
        // Return the port before another manager can start the same VM.
        if let Some(listener) = self.listener.take() {
            let _ = listener.join();
        }
    }
}

impl Bridge {
    /// Preparing installation media for a stopped VM must not start a server.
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
        let applications = Arc::new(Mutex::new(crate::apps::State::open(inbox.root())?));
        let drag = Arc::new(crate::drag::State::default());
        let clipboard = Arc::new(ClipboardBroker::new(host_clipboard));
        let qmp = Arc::new(QmpPool::default());

        let context = Arc::new(ServerContext {
            inbox: inbox.clone(),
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

    pub fn queue_drop(&self, paths: &[PathBuf], x: u64, y: u64) -> Result<()> {
        drag_broker::queue_drop(&self.inbox, &self.drag, paths, x, y)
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
    ctx.seen.store(now(), Ordering::Release);
    let bulk = matches!(operation[0], wire::GET_TREE_RANGE | wire::GET_TREE |
        wire::CLIPBOARD_GET_BATCH | wire::DRAG_EXPORT_TREE | wire::CLIPBOARD_PUT_FILES);
    if bulk {
        let idle = Some(Duration::from_secs(wire::BULK_IDLE_SECONDS));
        stream.set_read_timeout(idle)?;
        stream.set_write_timeout(idle)?;
    }
    let decoder = ctx.decoder.as_ref();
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
            wire::CLIPBOARD_GET_BATCH => ctx.clipboard.serve_batch(&mut stream)?,
            wire::CLIPBOARD_GET_FILE => ctx.clipboard.serve_get_file(&mut stream)?,
            wire::CLIPBOARD_SYNC | wire::CLIPBOARD_SYNC_WITH_CLEAR => ctx
                .clipboard
                .serve_text_sync(&mut stream, operation[0] == wire::CLIPBOARD_SYNC_WITH_CLEAR)?,
            crate::apps::wire::OPERATION => crate::apps::serve(&mut stream, &ctx.applications)?,
            wire::DRAG_POLL => {
                drag_broker::serve_poll(&mut stream, &ctx.inbox, &ctx.drag, ctx.qmp.as_ref())?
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
            wire::GET_TREE_RANGE => ctx.inbox.serve_range(&mut stream)?,
            wire::GET_TREE => ctx.inbox.serve_get_tree(&mut stream)?,
            wire::LIST => ctx.inbox.serve_list(&mut stream)?,
            wire::GET => ctx.inbox.serve_get(&mut stream)?,
            wire::ACK => ctx.inbox.serve_ack(&mut stream)?,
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
            if operation[0] == wire::GET_TREE_RANGE {
                lightning_protocol::progress::notice("Waiting for Windows");
            } else {
                lightning_protocol::progress::notice("Transfer interrupted");
            }
        }
        // A status byte inserted into a partially written payload corrupts
        // the resume cursor. EOF is the only safe mid-stream error signal.
        if operation[0] != wire::GET_TREE_RANGE {
            let _ = stream.write_all(&[wire::FAILURE]);
        }
    }
    result
}
