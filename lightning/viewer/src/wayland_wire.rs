//! Module: lightning.viewer.wayland_wire
//! Purpose: Pure-Rust Wayland binary wire codec and exact protocol opcodes for the HexTk viewer.
//! Created: 2026-12-24
//! Architecture: Zero libwayland C FFI; encodes/decodes wl_compositor, wl_surface, wl_shm,
//! xdg_wm_base, zwp_linux_dmabuf_v1, wl_seat, wl_data_device, pointer-constraints, and relative-pointer.

use crate::ipc::{recv_with_fds, send_with_fds};
use anyhow::{ensure, Context, Result};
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

pub const WL_REGISTRY_REQ_BIND: u16 = 0;
pub const WL_REGISTRY_EVT_GLOBAL: u16 = 0;
pub const WL_CALLBACK_EVT_DONE: u16 = 0;

pub const WL_COMPOSITOR_REQ_CREATE_SURFACE: u16 = 0;

pub const WL_SURFACE_REQ_DESTROY: u16 = 0;
pub const WL_SURFACE_REQ_ATTACH: u16 = 1;
pub const WL_SURFACE_REQ_DAMAGE: u16 = 2;
pub const WL_SURFACE_REQ_FRAME: u16 = 3;
pub const WL_SURFACE_REQ_COMMIT: u16 = 6;
pub const WL_SURFACE_REQ_DAMAGE_BUFFER: u16 = 9;

pub const WL_SHM_REQ_CREATE_POOL: u16 = 0;
pub const WL_SHM_POOL_REQ_CREATE_BUFFER: u16 = 0;
pub const WL_SHM_POOL_REQ_DESTROY: u16 = 1;
pub const WL_BUFFER_REQ_DESTROY: u16 = 0;
pub const WL_BUFFER_EVT_RELEASE: u16 = 0;

pub const XDG_WM_BASE_REQ_GET_XDG_SURFACE: u16 = 2;
pub const XDG_WM_BASE_REQ_PONG: u16 = 3;
pub const XDG_WM_BASE_EVT_PING: u16 = 0;
pub const XDG_SURFACE_REQ_GET_TOPLEVEL: u16 = 1;
pub const XDG_SURFACE_REQ_ACK_CONFIGURE: u16 = 4;
pub const XDG_SURFACE_EVT_CONFIGURE: u16 = 0;
pub const XDG_TOPLEVEL_REQ_SET_TITLE: u16 = 2;
pub const XDG_TOPLEVEL_REQ_SET_APP_ID: u16 = 3;
pub const XDG_TOPLEVEL_EVT_CONFIGURE: u16 = 0;
pub const XDG_TOPLEVEL_EVT_CLOSE: u16 = 1;

pub const DMABUF_REQ_CREATE_PARAMS: u16 = 1;
pub const DMABUF_PARAMS_REQ_DESTROY: u16 = 0;
pub const DMABUF_PARAMS_REQ_ADD: u16 = 1;
pub const DMABUF_PARAMS_REQ_CREATE_IMMED: u16 = 3;

pub const WL_SEAT_REQ_GET_POINTER: u16 = 0;
pub const WL_SEAT_REQ_GET_KEYBOARD: u16 = 1;

pub const WL_POINTER_REQ_SET_CURSOR: u16 = 0;
pub const WL_POINTER_EVT_ENTER: u16 = 0;
pub const WL_POINTER_EVT_LEAVE: u16 = 1;
pub const WL_POINTER_EVT_MOTION: u16 = 2;
pub const WL_POINTER_EVT_BUTTON: u16 = 3;
pub const WL_POINTER_EVT_AXIS: u16 = 4;

pub const WL_KEYBOARD_EVT_KEY: u16 = 3;

pub const WL_DATA_MGR_REQ_CREATE_SOURCE: u16 = 0;
pub const WL_DATA_MGR_REQ_GET_DEVICE: u16 = 1;
pub const WL_DATA_DEV_REQ_START_DRAG: u16 = 0;
pub const WL_DATA_DEV_EVT_DATA_OFFER: u16 = 0;
pub const WL_DATA_DEV_EVT_ENTER: u16 = 1;
pub const WL_DATA_DEV_EVT_LEAVE: u16 = 2;
pub const WL_DATA_DEV_EVT_MOTION: u16 = 3;
pub const WL_DATA_DEV_EVT_DROP: u16 = 4;
pub const WL_DATA_DEV_EVT_SELECTION: u16 = 5;

pub const WL_DATA_OFFER_REQ_ACCEPT: u16 = 0;
pub const WL_DATA_OFFER_REQ_RECEIVE: u16 = 1;
pub const WL_DATA_OFFER_REQ_DESTROY: u16 = 2;
pub const WL_DATA_OFFER_REQ_FINISH: u16 = 3;
pub const WL_DATA_OFFER_REQ_SET_ACTIONS: u16 = 4;
pub const WL_DATA_OFFER_EVT_OFFER: u16 = 0;

pub const WL_DATA_SRC_REQ_OFFER: u16 = 0;
pub const WL_DATA_SRC_REQ_DESTROY: u16 = 1;
pub const WL_DATA_SRC_REQ_SET_ACTIONS: u16 = 2;
pub const WL_DATA_SRC_EVT_SEND: u16 = 1;
pub const WL_DATA_SRC_EVT_CANCELLED: u16 = 2;
pub const WL_DATA_SRC_EVT_DND_FINISHED: u16 = 4;

pub const DND_ACTION_COPY: u32 = 1;
pub const DND_ACTION_MOVE: u32 = 2;

pub const PTR_CONSTRAINTS_REQ_LOCK_POINTER: u16 = 1;
pub const LOCKED_PTR_REQ_DESTROY: u16 = 0;
pub const LOCKED_PTR_EVT_LOCKED: u16 = 0;
pub const LOCKED_PTR_EVT_UNLOCKED: u16 = 1;

pub const REL_PTR_MGR_REQ_GET_RELATIVE: u16 = 1;
pub const REL_PTR_REQ_DESTROY: u16 = 0;
pub const REL_PTR_EVT_RELATIVE_MOTION: u16 = 0;

pub const IFACE_COMPOSITOR: &str = "wl_compositor";
pub const IFACE_SHM: &str = "wl_shm";
pub const IFACE_XDG_WM_BASE: &str = "xdg_wm_base";
pub const IFACE_DMABUF: &str = "zwp_linux_dmabuf_v1";
pub const IFACE_SEAT: &str = "wl_seat";
pub const IFACE_DATA_MGR: &str = "wl_data_device_manager";
pub const IFACE_PTR_CONSTRAINTS: &str = "zwp_pointer_constraints_v1";
pub const IFACE_REL_PTR_MGR: &str = "zwp_relative_pointer_manager_v1";

#[derive(Debug)]
pub struct WlMsg {
    pub object_id: u32,
    pub opcode: u16,
    pub payload: Vec<u8>,
}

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

    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_ne_bytes());
        self
    }

    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_ne_bytes());
        self
    }

    pub fn string(&mut self, text: &str) -> &mut Self {
        self.u32((text.len() + 1) as u32);
        self.buf.extend_from_slice(text.as_bytes());
        self.buf.push(0);
        while self.buf.len() % 4 != 0 {
            self.buf.push(0);
        }
        self
    }

    pub fn finish(mut self) -> Result<Vec<u8>> {
        ensure!(self.buf.len() <= u16::MAX as usize && self.buf.len() % 4 == 0);
        let size = (self.buf.len() as u32) << 16;
        let op = u32::from_ne_bytes(self.buf[4..8].try_into().unwrap()) & 0xffff;
        self.buf[4..8].copy_from_slice(&(size | op).to_ne_bytes());
        Ok(self.buf)
    }
}

pub struct MsgReader<'a> {
    data: &'a [u8],
    off: usize,
}

impl<'a> MsgReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, off: 0 }
    }

    pub fn u32(&mut self) -> Result<u32> {
        let b = self.data.get(self.off..self.off + 4).context("Truncated u32")?;
        self.off += 4;
        Ok(u32::from_ne_bytes(b.try_into().unwrap()))
    }

    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }

    pub fn fixed(&mut self) -> Result<f64> {
        Ok(self.i32()? as f64 / 256.0)
    }

    pub fn string(&mut self) -> Result<String> {
        let len = self.u32()? as usize;
        if len == 0 {
            return Ok(String::new());
        }
        let padded = (len + 3) & !3;
        let b = self.data.get(self.off..self.off + padded).context("Truncated string")?;
        self.off += padded;
        Ok(String::from_utf8_lossy(&b[..len - 1]).into_owned())
    }
}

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

    pub fn send(&self, bytes: &[u8], fds: &[RawFd]) -> Result<()> {
        send_with_fds(self.stream.as_raw_fd(), bytes, fds)
    }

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

    pub fn next_message(&mut self) -> Result<Option<WlMsg>> {
        if self.rx_bytes.len() < 8 {
            return Ok(None);
        }
        let object_id = u32::from_ne_bytes(self.rx_bytes[0..4].try_into().unwrap());
        let hdr = u32::from_ne_bytes(self.rx_bytes[4..8].try_into().unwrap());
        let opcode = (hdr & 0xffff) as u16;
        let size = (hdr >> 16) as usize;
        ensure!((8..=65536).contains(&size) && size % 4 == 0, "Invalid Wayland frame size");
        if self.rx_bytes.len() < size {
            return Ok(None);
        }
        let payload = self.rx_bytes[8..size].to_vec();
        self.rx_bytes.drain(..size);
        Ok(Some(WlMsg { object_id, opcode, payload }))
    }

    pub fn pop_fd(&mut self) -> Option<OwnedFd> {
        self.rx_fds.pop_front()
    }
}

pub fn make_pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [-1 as RawFd; 2];
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
    ensure!(rc == 0, "pipe2 failed: {}", io::Error::last_os_error());
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}
