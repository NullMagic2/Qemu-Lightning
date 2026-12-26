//! Module: lightning.manager_core.transfers.fuse_mount
//! Purpose: Lightweight read-only Linux FUSE filesystem for zero-copy Guest -> Host file streaming.
//! Created: 2026-12-26
//! Architecture: Mounts via unprivileged `fusermount3 -o ro` with zero external crates. Guest file
//! manifests appear instantly as real files with exact sizes so Ubuntu / Nautilus shows its native
//! copy progress dialog and streams bytes directly from Windows on demand.

use anyhow::{bail, ensure, Context, Result};
use lightning_protocol::wire::{self, StreamEntry};
use std::{
    collections::{hash_map::DefaultHasher, HashMap, VecDeque},
    fs,
    hash::{Hash, Hasher},
    io::{self, Read, Write},
    mem::size_of,
    net::TcpStream,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::fs::PermissionsExt,
    },
    path::{Path, PathBuf},
    process::{Command, Stdio},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex, RwLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

const FUSE_KERNEL_VERSION: u32 = 7;
const FUSE_KERNEL_MINOR_VERSION: u32 = 31;
const FUSE_ROOT_ID: u64 = 1;
const FUSE_MAX_PAGES_FLAG: u32 = 1 << 22;
const MAX_READ_BYTES: u32 = 512 * 1024;
const MAX_ACTIVE_EXPORTS: usize = 4;

// Linux FUSE opcodes (include/uapi/linux/fuse.h)
const FUSE_LOOKUP: u32 = 1;
const FUSE_FORGET: u32 = 2;
const FUSE_GETATTR: u32 = 3;
const FUSE_OPEN: u32 = 14;
const FUSE_READ: u32 = 15;
const FUSE_STATFS: u32 = 17;
const FUSE_RELEASE: u32 = 18;
const FUSE_FLUSH: u32 = 25;
const FUSE_INIT: u32 = 26;
const FUSE_OPENDIR: u32 = 27;
const FUSE_READDIR: u32 = 28;
const FUSE_RELEASEDIR: u32 = 29;
const FUSE_DESTROY: u32 = 38;
const FUSE_BATCH_FORGET: u32 = 42;

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseInHeader {
    len: u32,
    opcode: u32,
    unique: u64,
    nodeid: u64,
    uid: u32,
    gid: u32,
    pid: u32,
    total_extlen: u16,
    padding: u16,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseOutHeader {
    len: u32,
    error: i32,
    unique: u64,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseInitIn {
    major: u32,
    minor: u32,
    max_readahead: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseInitOut {
    major: u32,
    minor: u32,
    max_readahead: u32,
    flags: u32,
    max_background: u16,
    congestion_threshold: u16,
    max_write: u32,
    time_gran: u32,
    max_pages: u16,
    map_alignment: u16,
    flags2: u32,
    max_stack_depth: u32,
    request_timeout: u16,
    unused: [u16; 11],
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseAttr {
    ino: u64,
    size: u64,
    blocks: u64,
    atime: u64,
    mtime: u64,
    ctime: u64,
    atimensec: u32,
    mtimensec: u32,
    ctimensec: u32,
    mode: u32,
    nlink: u32,
    uid: u32,
    gid: u32,
    rdev: u32,
    blksize: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseEntryOut {
    nodeid: u64,
    generation: u64,
    entry_valid: u64,
    attr_valid: u64,
    entry_valid_nsec: u32,
    attr_valid_nsec: u32,
    attr: FuseAttr,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseAttrOut {
    attr_valid: u64,
    attr_valid_nsec: u32,
    dummy: u32,
    attr: FuseAttr,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseOpenOut {
    fh: u64,
    open_flags: u32,
    backing_id: i32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseReadIn {
    fh: u64,
    offset: u64,
    size: u32,
    read_flags: u32,
    lock_owner: u64,
    flags: u32,
    padding: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseKstatfs {
    blocks: u64,
    bfree: u64,
    bavail: u64,
    files: u64,
    ffree: u64,
    bsize: u32,
    namelen: u32,
    frsize: u32,
    padding: u32,
    spare: [u32; 6],
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
struct FuseDirentHeader {
    ino: u64,
    off: u64,
    namelen: u32,
    dtype: u32,
}

fn as_bytes<T>(value: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts((value as *const T).cast::<u8>(), size_of::<T>()) }
}

fn read_struct<T: Default>(bytes: &[u8]) -> Option<T> {
    if bytes.len() < size_of::<T>() {
        return None;
    }
    let mut out = T::default();
    unsafe {
        ptr::copy_nonoverlapping(bytes.as_ptr(), (&mut out as *mut T).cast::<u8>(), size_of::<T>());
    }
    Some(out)
}

/// Active TCP byte-range provider hosted inside the Windows guest helper.
pub trait GuestByteSource: Send + Sync {
    fn read_range(&self, entry_index: u32, offset: u64, len: u32) -> io::Result<Vec<u8>>;
    fn close(&self);
}

enum PeerState {
    Pending,
    Ready(TcpStream),
    Closed,
}

pub struct TcpGuestSource {
    state: Mutex<PeerState>,
    ready: Condvar,
}

impl TcpGuestSource {
    pub fn new(stream: TcpStream) -> Self {
        let src = Self::new_pending();
        src.attach(stream);
        src
    }

    pub fn new_pending() -> Self {
        Self {
            state: Mutex::new(PeerState::Pending),
            ready: Condvar::new(),
        }
    }

    pub fn attach(&self, stream: TcpStream) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(wire::BULK_IDLE_SECONDS)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(wire::BULK_IDLE_SECONDS)));
        let _ = stream.set_nodelay(true);
        if let Ok(mut guard) = self.state.lock() {
            if matches!(*guard, PeerState::Pending) {
                *guard = PeerState::Ready(stream);
                self.ready.notify_all();
            }
        }
    }
}

impl GuestByteSource for TcpGuestSource {
    fn read_range(&self, entry_index: u32, offset: u64, len: u32) -> io::Result<Vec<u8>> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| io::Error::other("Guest stream unavailable"))?;
        while matches!(*guard, PeerState::Pending) {
            let (next, timeout) = self
                .ready
                .wait_timeout(guard, Duration::from_secs(5))
                .map_err(|_| io::Error::other("Guest stream unavailable"))?;
            guard = next;
            if timeout.timed_out() {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "Guest stream pending"));
            }
        }
        let PeerState::Ready(stream) = &mut *guard else {
            return Err(io::Error::new(io::ErrorKind::BrokenPipe, "Guest stream closed"));
        };
        let mut req = [0u8; 16];
        req[0..4].copy_from_slice(&entry_index.to_le_bytes());
        req[4..12].copy_from_slice(&offset.to_le_bytes());
        req[12..16].copy_from_slice(&len.to_le_bytes());
        if let Err(err) = stream.write_all(&req).and_then(|_| stream.flush()) {
            *guard = PeerState::Closed;
            return Err(err);
        }
        let mut hdr = [0u8; 5];
        if let Err(err) = stream.read_exact(&mut hdr) {
            *guard = PeerState::Closed;
            return Err(err);
        }
        if hdr[0] != wire::SUCCESS {
            return Err(io::Error::other("Guest read rejected"));
        }
        let actual = u32::from_le_bytes([hdr[1], hdr[2], hdr[3], hdr[4]]) as usize;
        if actual > len as usize {
            *guard = PeerState::Closed;
            return Err(io::Error::other("Guest returned oversized read"));
        }
        let mut data = vec![0u8; actual];
        if actual > 0 {
            if let Err(err) = stream.read_exact(&mut data) {
                *guard = PeerState::Closed;
                return Err(err);
            }
        }
        Ok(data)
    }

    fn close(&self) {
        if let Ok(mut guard) = self.state.lock() {
            if let PeerState::Ready(mut stream) = std::mem::replace(&mut *guard, PeerState::Closed)
            {
                let mut req = [0u8; 16];
                req[0..4].copy_from_slice(&wire::GUEST_STREAM_CLOSE.to_le_bytes());
                let _ = stream.write_all(&req);
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
            self.ready.notify_all();
        }
    }
}

impl Drop for TcpGuestSource {
    fn drop(&mut self) {
        self.close();
    }
}

struct ExportBatch {
    batch_name: String,
    source: Arc<dyn GuestByteSource>,
    inodes: Vec<u64>,
}

enum NodeKind {
    Dir { children: HashMap<String, u64> },
    File {
        size: u64,
        entry_index: u32,
        source: Arc<dyn GuestByteSource>,
    },
}

struct Node {
    ino: u64,
    kind: NodeKind,
    mtime: u64,
}

struct TreeState {
    uid: u32,
    gid: u32,
    next_ino: u64,
    nodes: HashMap<u64, Node>,
    batches: VecDeque<ExportBatch>,
}

impl TreeState {
    fn new(uid: u32, gid: u32) -> Self {
        let now = now_secs();
        let mut nodes = HashMap::new();
        nodes.insert(
            FUSE_ROOT_ID,
            Node {
                ino: FUSE_ROOT_ID,
                kind: NodeKind::Dir {
                    children: HashMap::new(),
                },
                mtime: now,
            },
        );
        Self {
            uid,
            gid,
            next_ino: FUSE_ROOT_ID + 1,
            nodes,
            batches: VecDeque::new(),
        }
    }

    fn alloc_ino(&mut self) -> u64 {
        let ino = self.next_ino;
        self.next_ino = self.next_ino.saturating_add(1);
        ino
    }

    fn register_batch(
        &mut self,
        mountpoint: &Path,
        entries: &[StreamEntry],
        source: Arc<dyn GuestByteSource>,
    ) -> Result<Vec<PathBuf>> {
        let now = now_secs();
        let batch_name = uuid::Uuid::new_v4().simple().to_string();
        let batch_ino = self.alloc_ino();
        let mut created_inodes = vec![batch_ino];
        self.nodes.insert(
            batch_ino,
            Node {
                ino: batch_ino,
                kind: NodeKind::Dir {
                    children: HashMap::new(),
                },
                mtime: now,
            },
        );
        if let Some(Node {
            kind: NodeKind::Dir { children },
            ..
        }) = self.nodes.get_mut(&FUSE_ROOT_ID)
        {
            children.insert(batch_name.clone(), batch_ino);
        }

        let mut top_names: Vec<String> = Vec::new();
        for (idx, entry) in entries.iter().enumerate() {
            let parts: Vec<&str> = entry.relative_path.split('/').collect();
            ensure!(!parts.is_empty(), "Empty stream entry path");
            if !top_names.iter().any(|n| n.eq_ignore_ascii_case(parts[0])) {
                top_names.push(parts[0].to_owned());
            }
            let mut parent_ino = batch_ino;
            for (depth, segment) in parts.iter().enumerate() {
                let is_last = depth + 1 == parts.len();
                let existing = match self.nodes.get(&parent_ino) {
                    Some(Node {
                        kind: NodeKind::Dir { children },
                        ..
                    }) => children.get(*segment).copied(),
                    _ => None,
                };
                if let Some(child_ino) = existing {
                    parent_ino = child_ino;
                    continue;
                }
                let child_ino = self.alloc_ino();
                created_inodes.push(child_ino);
                let kind = if !is_last || entry.is_dir {
                    NodeKind::Dir {
                        children: HashMap::new(),
                    }
                } else {
                    NodeKind::File {
                        size: entry.size,
                        entry_index: idx as u32,
                        source: Arc::clone(&source),
                    }
                };
                self.nodes.insert(
                    child_ino,
                    Node {
                        ino: child_ino,
                        kind,
                        mtime: now,
                    },
                );
                if let Some(Node {
                    kind: NodeKind::Dir { children },
                    ..
                }) = self.nodes.get_mut(&parent_ino)
                {
                    children.insert((*segment).to_owned(), child_ino);
                }
                parent_ino = child_ino;
            }
        }

        self.batches.push_back(ExportBatch {
            batch_name: batch_name.clone(),
            source,
            inodes: created_inodes,
        });
        while self.batches.len() > MAX_ACTIVE_EXPORTS {
            if let Some(old) = self.batches.pop_front() {
                if let Some(Node {
                    kind: NodeKind::Dir { children },
                    ..
                }) = self.nodes.get_mut(&FUSE_ROOT_ID)
                {
                    children.remove(&old.batch_name);
                }
                for ino in old.inodes {
                    self.nodes.remove(&ino);
                }
                old.source.close();
            }
        }

        let batch_dir = mountpoint.join(&batch_name);
        Ok(top_names.into_iter().map(|n| batch_dir.join(n)).collect())
    }

    fn attr_for(&self, node: &Node) -> FuseAttr {
        let (mode, nlink, size) = match &node.kind {
            NodeKind::Dir { children } => (libc::S_IFDIR | 0o555, 2 + children.len() as u32, 0),
            NodeKind::File { size, .. } => (libc::S_IFREG | 0o444, 1, *size),
        };
        FuseAttr {
            ino: node.ino,
            size,
            blocks: size.div_ceil(512),
            atime: node.mtime,
            mtime: node.mtime,
            ctime: node.mtime,
            mode,
            nlink,
            uid: self.uid,
            gid: self.gid,
            blksize: 65536,
            ..Default::default()
        }
    }
}

/// Active read-only FUSE mount serving guest files to Linux applications on demand.
pub struct FuseMount {
    mountpoint: PathBuf,
    tree: Arc<RwLock<TreeState>>,
    alive: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl FuseMount {
    /// Mount a private read-only FUSE directory for the given bridge root.
    pub fn open(scope: &Path) -> Result<Self> {
        let uid = unsafe { libc::geteuid() };
        let gid = unsafe { libc::getegid() };
        let mountpoint = mountpoint_path(scope, uid);
        let _ = unmount_lazy(&mountpoint);
        fs::create_dir_all(&mountpoint)?;
        let _ = fs::set_permissions(&mountpoint, fs::Permissions::from_mode(0o700));

        let fuse_fd = mount_via_fusermount3(&mountpoint)?;
        let tree = Arc::new(RwLock::new(TreeState::new(uid, gid)));
        let alive = Arc::new(AtomicBool::new(true));
        let worker_tree = Arc::clone(&tree);
        let worker_alive = Arc::clone(&alive);
        let worker = thread::spawn(move || serve_fuse(fuse_fd, worker_tree, worker_alive));

        Ok(Self {
            mountpoint,
            tree,
            alive,
            worker: Some(worker),
        })
    }

    /// Expose `entries` backed by `source` immediately as real host paths under the FUSE mount.
    pub fn register(
        &self,
        entries: &[StreamEntry],
        source: Arc<dyn GuestByteSource>,
    ) -> Result<Vec<PathBuf>> {
        let mut tree = self
            .tree
            .write()
            .map_err(|_| anyhow::anyhow!("FUSE tree lock poisoned"))?;
        tree.register_batch(&self.mountpoint, entries, source)
    }

    pub fn mountpoint(&self) -> &Path {
        &self.mountpoint
    }
}

impl Drop for FuseMount {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Ok(mut tree) = self.tree.write() {
            while let Some(batch) = tree.batches.pop_front() {
                batch.source.close();
            }
        }
        let _ = unmount_lazy(&self.mountpoint);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
        let _ = fs::remove_dir(&self.mountpoint);
    }
}

fn mountpoint_path(scope: &Path, uid: u32) -> PathBuf {
    static INSTANCE: AtomicU64 = AtomicU64::new(1);
    let seq = INSTANCE.fetch_add(1, Ordering::Relaxed);
    let mut hasher = DefaultHasher::new();
    scope.hash(&mut hasher);
    std::process::id().hash(&mut hasher);
    seq.hash(&mut hasher);
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(std::env::temp_dir);
    base.join("qemu-lightning-transfers")
        .join(format!("u{uid}-{:016x}", hasher.finish()))
}

fn unmount_lazy(mountpoint: &Path) -> io::Result<()> {
    let status = Command::new("fusermount3")
        .args(["-u", "-z"])
        .arg(mountpoint)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match status {
        Ok(s) if s.success() => Ok(()),
        _ => {
            let _ = Command::new("fusermount")
                .args(["-u", "-z"])
                .arg(mountpoint)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            Ok(())
        }
    }
}

fn mount_via_fusermount3(mountpoint: &Path) -> Result<OwnedFd> {
    let mut sv = [-1 as RawFd; 2];
    let rc = unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET, 0, sv.as_mut_ptr()) };
    ensure!(rc == 0, "socketpair failed: {}", io::Error::last_os_error());
    let parent_fd = unsafe { OwnedFd::from_raw_fd(sv[0]) };
    let child_fd = unsafe { OwnedFd::from_raw_fd(sv[1]) };
    // Clear CLOEXEC on child_fd so fusermount3 inherits _FUSE_COMMFD.
    let flags = unsafe { libc::fcntl(child_fd.as_raw_fd(), libc::F_GETFD) };
    if flags >= 0 {
        unsafe { libc::fcntl(child_fd.as_raw_fd(), libc::F_SETFD, flags & !libc::FD_CLOEXEC) };
    }

    let child = Command::new("fusermount3")
        .args(["-o", "ro,fsname=qemu-lightning,subtype=qemu-lightning"])
        .arg("--")
        .arg(mountpoint)
        .env("_FUSE_COMMFD", child_fd.as_raw_fd().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .or_else(|_| {
            Command::new("fusermount")
                .args(["-o", "ro,fsname=qemu-lightning,subtype=qemu-lightning"])
                .arg("--")
                .arg(mountpoint)
                .env("_FUSE_COMMFD", child_fd.as_raw_fd().to_string())
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .spawn()
        })
        .context("Could not spawn fusermount3")?;
    drop(child_fd);

    let fuse_fd = recv_fd(parent_fd.as_raw_fd());
    let output = child.wait_with_output()?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!("fusermount3 failed: {}", stderr.trim());
    }
    fuse_fd
}

fn recv_fd(sock: RawFd) -> Result<OwnedFd> {
    let mut buf = [0u8; 16];
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut cmsg_buf = [0u8; 64];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr().cast();
    msg.msg_controllen = cmsg_buf.len();

    let n = unsafe { libc::recvmsg(sock, &mut msg, 0) };
    ensure!(n >= 0, "recvmsg failed: {}", io::Error::last_os_error());

    let cmsg = unsafe { libc::CMSG_FIRSTHDR(&msg) };
    ensure!(!cmsg.is_null(), "fusermount3 did not send /dev/fuse fd");
    unsafe {
        ensure!(
            (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS,
            "Unexpected control message from fusermount3"
        );
        let mut fd: RawFd = -1;
        ptr::copy_nonoverlapping(libc::CMSG_DATA(cmsg), (&mut fd as *mut RawFd).cast::<u8>(), size_of::<RawFd>());
        ensure!(fd >= 0, "Invalid /dev/fuse descriptor");
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

fn serve_fuse(fuse_fd: OwnedFd, tree: Arc<RwLock<TreeState>>, alive: Arc<AtomicBool>) {
    let fd = fuse_fd.as_raw_fd();
    let mut buf = vec![0u8; (MAX_READ_BYTES as usize) + 4096];
    while alive.load(Ordering::Acquire) {
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        if n < 0 {
            let err = io::Error::last_os_error();
            match err.raw_os_error() {
                Some(libc::EINTR | libc::EAGAIN | libc::ENOENT) => continue,
                Some(libc::ENODEV) => break,
                _ => break,
            }
        }
        let n = n as usize;
        if n < size_of::<FuseInHeader>() {
            continue;
        }
        let Some(hdr) = read_struct::<FuseInHeader>(&buf[..n]) else {
            continue;
        };
        let payload = &buf[size_of::<FuseInHeader>()..n];
        match hdr.opcode {
            FUSE_INIT => {
                let req = read_struct::<FuseInitIn>(payload).unwrap_or_default();
                let mut flags = 0u32;
                if req.flags & FUSE_MAX_PAGES_FLAG != 0 {
                    flags |= FUSE_MAX_PAGES_FLAG;
                }
                let out = FuseInitOut {
                    major: FUSE_KERNEL_VERSION,
                    minor: req.minor.min(FUSE_KERNEL_MINOR_VERSION),
                    max_readahead: MAX_READ_BYTES,
                    flags,
                    max_background: 16,
                    congestion_threshold: 12,
                    max_write: 65536,
                    time_gran: 1,
                    max_pages: (MAX_READ_BYTES / 4096) as u16,
                    ..Default::default()
                };
                write_reply(fd, hdr.unique, 0, as_bytes(&out));
            }
            FUSE_DESTROY => {
                write_reply(fd, hdr.unique, 0, &[]);
                break;
            }
            FUSE_FORGET | FUSE_BATCH_FORGET => {}
            FUSE_LOOKUP => {
                let name = cstr_prefix(payload);
                let reply = tree.read().ok().and_then(|guard| {
                    let parent = guard.nodes.get(&hdr.nodeid)?;
                    let NodeKind::Dir { children } = &parent.kind else {
                        return None;
                    };
                    let child_ino = *children.get(name)?;
                    let child = guard.nodes.get(&child_ino)?;
                    Some(FuseEntryOut {
                        nodeid: child.ino,
                        generation: 1,
                        entry_valid: 1,
                        attr_valid: 1,
                        entry_valid_nsec: 0,
                        attr_valid_nsec: 0,
                        attr: guard.attr_for(child),
                    })
                });
                match reply {
                    Some(entry) => write_reply(fd, hdr.unique, 0, as_bytes(&entry)),
                    None => write_reply(fd, hdr.unique, -libc::ENOENT, &[]),
                }
            }
            FUSE_GETATTR => {
                let reply = tree.read().ok().and_then(|guard| {
                    let node = guard.nodes.get(&hdr.nodeid)?;
                    Some(FuseAttrOut {
                        attr_valid: 1,
                        attr_valid_nsec: 0,
                        dummy: 0,
                        attr: guard.attr_for(node),
                    })
                });
                match reply {
                    Some(attr) => write_reply(fd, hdr.unique, 0, as_bytes(&attr)),
                    None => write_reply(fd, hdr.unique, -libc::ENOENT, &[]),
                }
            }
            FUSE_OPENDIR => {
                let is_dir = tree.read().ok().is_some_and(|guard| {
                    matches!(
                        guard.nodes.get(&hdr.nodeid),
                        Some(Node {
                            kind: NodeKind::Dir { .. },
                            ..
                        })
                    )
                });
                if is_dir {
                    let out = FuseOpenOut {
                        fh: hdr.nodeid,
                        open_flags: 0,
                        backing_id: 0,
                    };
                    write_reply(fd, hdr.unique, 0, as_bytes(&out));
                } else {
                    write_reply(fd, hdr.unique, -libc::ENOTDIR, &[]);
                }
            }
            FUSE_READDIR => {
                let Some(req) = read_struct::<FuseReadIn>(payload) else {
                    write_reply(fd, hdr.unique, -libc::EINVAL, &[]);
                    continue;
                };
                let max_bytes = (req.size as usize).min(MAX_READ_BYTES as usize);
                let out_bytes = tree.read().ok().and_then(|guard| {
                    let Node {
                        kind: NodeKind::Dir { children },
                        ..
                    } = guard.nodes.get(&hdr.nodeid)?
                    else {
                        return None;
                    };
                    let mut entries: Vec<(u64, u32, &str)> = Vec::with_capacity(children.len() + 2);
                    entries.push((hdr.nodeid, libc::DT_DIR as u32, "."));
                    entries.push((FUSE_ROOT_ID, libc::DT_DIR as u32, ".."));
                    let mut sorted: Vec<(&String, &u64)> = children.iter().collect();
                    sorted.sort_by(|a, b| a.0.cmp(b.0));
                    for (name, &ino) in sorted {
                        let dtype = match guard.nodes.get(&ino) {
                            Some(Node {
                                kind: NodeKind::Dir { .. },
                                ..
                            }) => libc::DT_DIR as u32,
                            _ => libc::DT_REG as u32,
                        };
                        entries.push((ino, dtype, name.as_str()));
                    }
                    let mut data = Vec::new();
                    for (idx, (ino, dtype, name)) in entries.into_iter().enumerate() {
                        let next_off = (idx + 1) as u64;
                        if (idx as u64) < req.offset {
                            continue;
                        }
                        let raw_len = size_of::<FuseDirentHeader>() + name.len();
                        let padded = (raw_len + 7) & !7;
                        if data.len() + padded > max_bytes {
                            break;
                        }
                        let de = FuseDirentHeader {
                            ino,
                            off: next_off,
                            namelen: name.len() as u32,
                            dtype,
                        };
                        data.extend_from_slice(as_bytes(&de));
                        data.extend_from_slice(name.as_bytes());
                        data.resize(data.len() + (padded - raw_len), 0);
                    }
                    Some(data)
                });
                match out_bytes {
                    Some(data) => write_reply(fd, hdr.unique, 0, &data),
                    None => write_reply(fd, hdr.unique, -libc::ENOTDIR, &[]),
                }
            }
            FUSE_OPEN => {
                let is_file = tree.read().ok().is_some_and(|guard| {
                    matches!(
                        guard.nodes.get(&hdr.nodeid),
                        Some(Node {
                            kind: NodeKind::File { .. },
                            ..
                        })
                    )
                });
                if is_file {
                    let out = FuseOpenOut {
                        fh: hdr.nodeid,
                        open_flags: 0,
                        backing_id: 0,
                    };
                    write_reply(fd, hdr.unique, 0, as_bytes(&out));
                } else {
                    write_reply(fd, hdr.unique, -libc::ENOENT, &[]);
                }
            }
            FUSE_READ => {
                let Some(req) = read_struct::<FuseReadIn>(payload) else {
                    write_reply(fd, hdr.unique, -libc::EINVAL, &[]);
                    continue;
                };
                let target = tree.read().ok().and_then(|guard| {
                    match guard.nodes.get(&hdr.nodeid)? {
                        Node {
                            kind:
                                NodeKind::File {
                                    size,
                                    entry_index,
                                    source,
                                },
                            ..
                        } => Some((*size, *entry_index, Arc::clone(source))),
                        _ => None,
                    }
                });
                let Some((file_size, entry_index, source)) = target else {
                    write_reply(fd, hdr.unique, -libc::ENOENT, &[]);
                    continue;
                };
                if req.offset >= file_size || req.size == 0 {
                    write_reply(fd, hdr.unique, 0, &[]);
                    continue;
                }
                let wanted = (file_size - req.offset)
                    .min(u64::from(req.size))
                    .min(u64::from(MAX_READ_BYTES)) as u32;
                match source.read_range(entry_index, req.offset, wanted) {
                    Ok(bytes) => write_reply(fd, hdr.unique, 0, &bytes),
                    Err(_) => write_reply(fd, hdr.unique, -libc::EIO, &[]),
                }
            }
            FUSE_FLUSH | FUSE_RELEASE | FUSE_RELEASEDIR => {
                write_reply(fd, hdr.unique, 0, &[]);
            }
            FUSE_STATFS => {
                let st = FuseKstatfs {
                    blocks: 1024 * 1024 * 1024,
                    bfree: 0,
                    bavail: 0,
                    files: 1_000_000,
                    ffree: 0,
                    bsize: 65536,
                    namelen: 255,
                    frsize: 65536,
                    ..Default::default()
                };
                write_reply(fd, hdr.unique, 0, as_bytes(&st));
            }
            _ => {
                write_reply(fd, hdr.unique, -libc::ENOSYS, &[]);
            }
        }
    }
}

fn write_reply(fd: RawFd, unique: u64, error: i32, payload: &[u8]) {
    let hdr = FuseOutHeader {
        len: (size_of::<FuseOutHeader>() + payload.len()) as u32,
        error,
        unique,
    };
    let iovs = [
        libc::iovec {
            iov_base: (&hdr as *const FuseOutHeader).cast_mut().cast(),
            iov_len: size_of::<FuseOutHeader>(),
        },
        libc::iovec {
            iov_base: payload.as_ptr().cast_mut().cast(),
            iov_len: payload.len(),
        },
    ];
    let count = if payload.is_empty() { 1 } else { 2 };
    unsafe {
        libc::writev(fd, iovs.as_ptr(), count);
    }
}

fn cstr_prefix(bytes: &[u8]) -> &str {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).unwrap_or("")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MemorySource {
        files: HashMap<u32, Vec<u8>>,
    }

    impl GuestByteSource for MemorySource {
        fn read_range(&self, entry_index: u32, offset: u64, len: u32) -> io::Result<Vec<u8>> {
            let Some(data) = self.files.get(&entry_index) else {
                return Err(io::Error::new(io::ErrorKind::NotFound, "missing"));
            };
            let start = (offset as usize).min(data.len());
            let end = start.saturating_add(len as usize).min(data.len());
            Ok(data[start..end].to_vec())
        }
        fn close(&self) {}
    }

    #[test]
    fn fuse_mount_streams_nested_files_directly_through_linux_vfs() {
        let scope = tempfile::tempdir().unwrap();
        let Ok(mount) = FuseMount::open(scope.path()) else {
            // Environments without /dev/fuse or fusermount3 skip live mount check.
            return;
        };
        let large_chunk: Vec<u8> = (0..(768 * 1024)).map(|i| (i % 251) as u8).collect();
        let entries = vec![
            StreamEntry {
                relative_path: "SharedFolder".into(),
                is_dir: true,
                size: 0,
            },
            StreamEntry {
                relative_path: "SharedFolder/big.bin".into(),
                is_dir: false,
                size: large_chunk.len() as u64,
            },
            StreamEntry {
                relative_path: "note.txt".into(),
                is_dir: false,
                size: 11,
            },
        ];
        let mut files = HashMap::new();
        files.insert(1, large_chunk.clone());
        files.insert(2, b"hello world".to_vec());
        let paths = mount
            .register(&entries, Arc::new(MemorySource { files }))
            .unwrap();
        assert_eq!(paths.len(), 2);
        assert!(paths[0].is_dir());
        let read_big = fs::read(paths[0].join("big.bin")).unwrap();
        assert_eq!(read_big, large_chunk);
        assert_eq!(fs::read(&paths[1]).unwrap(), b"hello world");
    }
}
