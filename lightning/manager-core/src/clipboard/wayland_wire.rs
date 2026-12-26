//! Module: lightning.manager_core.clipboard.wayland_wire
//! Purpose: Minimal zero-dependency Wayland binary wire protocol codec with SCM_RIGHTS FD passing.
//! Created: 2026-12-24
//! Architecture: Encodes/decodes Wayland messages directly over UnixStream for wl_display,
//! wl_registry, wl_seat, and ext-data-control-v1 / zwlr-data-control-v1 without libwayland C FFI.

use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::VecDeque,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
};

pub const WL_DISPLAY_ID: u32 = 1;
pub const WL_DISPLAY_REQ_SYNC: u16 = 0;
pub const WL_DISPLAY_REQ_GET_REGISTRY: u16 = 1;
pub const WL_DISPLAY_EVT_ERROR: u16 = 0;
pub const WL_DISPLAY_EVT_DELETE_ID: u16 = 1;

pub const WL_REGISTRY_REQ_BIND: u16 = 0;
pub const WL_REGISTRY_EVT_GLOBAL: u16 = 0;
pub const WL_REGISTRY_EVT_GLOBAL_REMOVE: u16 = 1;

pub const WL_CALLBACK_EVT_DONE: u16 = 0;

// ext_data_control_v1 and zwlr_data_control_unstable_v1 share identical request/event opcodes.
pub const DATA_CTRL_MGR_REQ_CREATE_SOURCE: u16 = 0;
pub const DATA_CTRL_MGR_REQ_GET_DEVICE: u16 = 1;
pub const DATA_CTRL_MGR_REQ_DESTROY: u16 = 2;

pub const DATA_CTRL_DEV_REQ_SET_SELECTION: u16 = 0;
pub const DATA_CTRL_DEV_REQ_DESTROY: u16 = 1;
pub const DATA_CTRL_DEV_EVT_DATA_OFFER: u16 = 0;
pub const DATA_CTRL_DEV_EVT_SELECTION: u16 = 1;
pub const DATA_CTRL_DEV_EVT_FINISHED: u16 = 2;
pub const DATA_CTRL_DEV_EVT_PRIMARY_SELECTION: u16 = 3;

pub const DATA_CTRL_SRC_REQ_OFFER: u16 = 0;
pub const DATA_CTRL_SRC_REQ_DESTROY: u16 = 1;
pub const DATA_CTRL_SRC_EVT_SEND: u16 = 0;
pub const DATA_CTRL_SRC_EVT_CANCELLED: u16 = 1;

pub const DATA_CTRL_OFFER_REQ_RECEIVE: u16 = 0;
pub const DATA_CTRL_OFFER_REQ_DESTROY: u16 = 1;
pub const DATA_CTRL_OFFER_EVT_OFFER: u16 = 0;

pub const EXT_DATA_CONTROL_MANAGER: &str = "ext_data_control_manager_v1";
pub const WLR_DATA_CONTROL_MANAGER: &str = "zwlr_data_control_manager_v1";
pub const WL_SEAT: &str = "wl_seat";

const MAX_MESSAGE_BYTES: usize = 65536;
const MAX_CMSG_FDS: usize = 32;

#[derive(Debug)]
pub struct WaylandMessage {
    pub object_id: u32,
    pub opcode: u16,
    pub payload: Vec<u8>,
}

/// Builder for native-endian 4-byte-aligned Wayland wire messages.
pub struct MsgWriter {
    buf: Vec<u8>,
}

impl MsgWriter {
    pub fn new(object_id: u32, opcode: u16) -> Self {
        let mut buf = Vec::with_capacity(32);
        buf.extend_from_slice(&object_id.to_ne_bytes());
        buf.extend_from_slice(&(opcode as u32).to_ne_bytes());
        Self { buf }
    }

    pub fn u32(&mut self, value: u32) -> &mut Self {
        self.buf.extend_from_slice(&value.to_ne_bytes());
        self
    }

    pub fn string(&mut self, text: &str) -> &mut Self {
        let len_with_nul = (text.len() + 1) as u32;
        self.u32(len_with_nul);
        self.buf.extend_from_slice(text.as_bytes());
        self.buf.push(0);
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
        self
    }

    pub fn finish(mut self) -> Result<Vec<u8>> {
        ensure!(
            self.buf.len() <= u16::MAX as usize && self.buf.len() % 4 == 0,
            "Invalid Wayland message length"
        );
        let size = (self.buf.len() as u32) << 16;
        let opcode = u32::from_ne_bytes(self.buf[4..8].try_into().unwrap()) & 0xffff;
        self.buf[4..8].copy_from_slice(&(size | opcode).to_ne_bytes());
        Ok(self.buf)
    }
}

/// Cursor for decoding Wayland message arguments.
pub struct MsgReader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> MsgReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    pub fn u32(&mut self) -> Result<u32> {
        let bytes = self
            .data
            .get(self.offset..self.offset + 4)
            .context("Truncated Wayland u32")?;
        self.offset += 4;
        Ok(u32::from_ne_bytes(bytes.try_into().unwrap()))
    }

    pub fn string(&mut self) -> Result<String> {
        let len = self.u32()? as usize;
        if len == 0 {
            return Ok(String::new());
        }
        let padded = (len + 3) & !3;
        let bytes = self
            .data
            .get(self.offset..self.offset + padded)
            .context("Truncated Wayland string")?;
        self.offset += padded;
        let raw = &bytes[..len - 1];
        Ok(String::from_utf8_lossy(raw).into_owned())
    }
}

/// Buffered Wayland Unix socket carrying messages and `SCM_RIGHTS` file descriptors.
pub struct WaylandSocket {
    stream: UnixStream,
    rx_bytes: Vec<u8>,
    rx_fds: VecDeque<OwnedFd>,
}

impl WaylandSocket {
    pub fn new(stream: UnixStream) -> Result<Self> {
        stream.set_nonblocking(true)?;
        Ok(Self {
            stream,
            rx_bytes: Vec::with_capacity(4096),
            rx_fds: VecDeque::new(),
        })
    }

    pub fn raw_fd(&self) -> RawFd {
        self.stream.as_raw_fd()
    }

    pub fn send(&self, bytes: &[u8], fd: Option<RawFd>) -> Result<()> {
        let mut sent = 0usize;
        let mut pending_fd = fd;
        while sent < bytes.len() {
            let chunk = &bytes[sent..];
            let n = send_with_optional_fd(self.stream.as_raw_fd(), chunk, pending_fd)?;
            if n == 0 {
                bail!("Wayland compositor closed connection while sending");
            }
            sent += n;
            pending_fd = None;
        }
        Ok(())
    }

    /// Read all currently available bytes and ancillary FDs from the non-blocking socket.
    /// Returns `Ok(false)` on clean EOF.
    pub fn read_available(&mut self) -> Result<bool> {
        let mut buf = [0u8; 4096];
        loop {
            match recv_with_fds(self.stream.as_raw_fd(), &mut buf, &mut self.rx_fds) {
                Ok(0) => return Ok(false),
                Ok(n) => self.rx_bytes.extend_from_slice(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(true),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    pub fn next_message(&mut self) -> Result<Option<WaylandMessage>> {
        if self.rx_bytes.len() < 8 {
            return Ok(None);
        }
        let object_id = u32::from_ne_bytes(self.rx_bytes[0..4].try_into().unwrap());
        let header = u32::from_ne_bytes(self.rx_bytes[4..8].try_into().unwrap());
        let opcode = (header & 0xffff) as u16;
        let size = (header >> 16) as usize;
        ensure!(
            (8..=MAX_MESSAGE_BYTES).contains(&size) && size % 4 == 0,
            "Invalid Wayland event size {size}"
        );
        if self.rx_bytes.len() < size {
            return Ok(None);
        }
        let payload = self.rx_bytes[8..size].to_vec();
        self.rx_bytes.drain(..size);
        Ok(Some(WaylandMessage {
            object_id,
            opcode,
            payload,
        }))
    }

    pub fn pop_fd(&mut self) -> Option<OwnedFd> {
        self.rx_fds.pop_front()
    }
}

fn send_with_optional_fd(sock: RawFd, data: &[u8], fd: Option<RawFd>) -> io::Result<usize> {
    let mut iov = libc::iovec {
        iov_base: data.as_ptr() as *mut libc::c_void,
        iov_len: data.len(),
    };
    let mut cmsg_buf = [0u8; 64];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;

    if let Some(raw_fd) = fd {
        let space = unsafe { libc::CMSG_SPACE(std::mem::size_of::<RawFd>() as u32) as usize };
        msg.msg_control = cmsg_buf.as_mut_ptr() as *mut libc::c_void;
        msg.msg_controllen = space as _;
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&msg);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(std::mem::size_of::<RawFd>() as u32) as _;
            std::ptr::copy_nonoverlapping(
                &raw_fd as *const RawFd as *const u8,
                libc::CMSG_DATA(cmsg),
                std::mem::size_of::<RawFd>(),
            );
        }
    }

    loop {
        let rc = unsafe { libc::sendmsg(sock, &msg, libc::MSG_NOSIGNAL) };
        if rc >= 0 {
            return Ok(rc as usize);
        }
        let err = io::Error::last_os_error();
        if err.kind() == io::ErrorKind::WouldBlock || err.kind() == io::ErrorKind::Interrupted {
            let mut pfd = libc::pollfd {
                fd: sock,
                events: libc::POLLOUT,
                revents: 0,
            };
            let _ = unsafe { libc::poll(&mut pfd, 1, 200) };
            continue;
        }
        return Err(err);
    }
}

fn recv_with_fds(
    sock: RawFd,
    buf: &mut [u8],
    out_fds: &mut VecDeque<OwnedFd>,
) -> io::Result<usize> {
    let mut iov = libc::iovec {
        iov_base: buf.as_mut_ptr() as *mut libc::c_void,
        iov_len: buf.len(),
    };
    let mut cmsg_buf = [0u8; 256];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = cmsg_buf.as_mut_ptr() as *mut libc::c_void;
    msg.msg_controllen = cmsg_buf.len() as _;

    let rc = unsafe { libc::recvmsg(sock, &mut msg, libc::MSG_CMSG_CLOEXEC) };
    if rc < 0 {
        return Err(io::Error::last_os_error());
    }
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            if (*cmsg).cmsg_level == libc::SOL_SOCKET && (*cmsg).cmsg_type == libc::SCM_RIGHTS {
                let data_len = (*cmsg).cmsg_len as usize - libc::CMSG_LEN(0) as usize;
                let count = (data_len / std::mem::size_of::<RawFd>()).min(MAX_CMSG_FDS);
                let data_ptr = libc::CMSG_DATA(cmsg);
                for i in 0..count {
                    let mut raw: RawFd = -1;
                    std::ptr::copy_nonoverlapping(
                        data_ptr.add(i * std::mem::size_of::<RawFd>()),
                        &mut raw as *mut RawFd as *mut u8,
                        std::mem::size_of::<RawFd>(),
                    );
                    if raw >= 0 {
                        out_fds.push_back(OwnedFd::from_raw_fd(raw));
                    }
                }
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    Ok(rc as usize)
}

/// Create a non-blocking CLOEXEC pipe pair `(read_end, write_end)`.
pub fn make_pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1 as RawFd; 2];
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
    ensure!(rc == 0, "pipe2 failed: {}", io::Error::last_os_error());
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}
