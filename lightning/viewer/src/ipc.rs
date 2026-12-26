//! Module: lightning.viewer.ipc
//! Purpose: SCM_RIGHTS UNIX socket client speaking QLVW viewer_wire with QEMU ui/lightning-viewer.c.
//! Created: 2026-12-24
//! Architecture: Non-blocking frame reassembly + zero-copy DMA-BUF/SHM FD transfer.

use anyhow::{bail, ensure, Result};
use lightning_protocol::viewer_wire as vw;
use std::{
    collections::VecDeque,
    io,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    path::Path,
};

#[derive(Debug)]
pub enum ServerEvent {
    Hello(vw::HelloPayload),
    ScanoutDmabuf {
        meta: vw::ScanoutDmabufPayload,
        fds: Vec<OwnedFd>,
    },
    ScanoutShm {
        meta: vw::ScanoutShmPayload,
        fd: OwnedFd,
    },
    ScanoutDisable,
    FrameUpdate(vw::FrameUpdatePayload),
    CursorImage {
        meta: vw::CursorImagePayload,
        fd: Option<OwnedFd>,
    },
    CursorPos(vw::CursorPosPayload),
    DragOffer(Vec<String>),
}

pub struct ViewerClient {
    stream: UnixStream,
    rx_bytes: Vec<u8>,
    rx_fds: VecDeque<OwnedFd>,
}

impl ViewerClient {
    pub fn connect(path: &Path) -> Result<Self> {
        let stream = UnixStream::connect(path)?;
        Self::from_stream(stream)
    }

    pub fn from_stream(stream: UnixStream) -> Result<Self> {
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

    /// Read all available bytes and ancillary FDs. Returns `Ok(false)` on clean EOF.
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

    pub fn next_event(&mut self) -> Result<Option<ServerEvent>> {
        if self.rx_bytes.len() < vw::ViewerHeader::SIZE {
            return Ok(None);
        }
        let hdr_bytes: [u8; vw::ViewerHeader::SIZE] =
            self.rx_bytes[..vw::ViewerHeader::SIZE].try_into().unwrap();
        let hdr = vw::ViewerHeader::from_bytes(&hdr_bytes)?;
        let total = vw::ViewerHeader::SIZE + hdr.payload_len as usize;
        if self.rx_bytes.len() < total || self.rx_fds.len() < hdr.fd_count as usize {
            return Ok(None);
        }
        let payload = self.rx_bytes[vw::ViewerHeader::SIZE..total].to_vec();
        self.rx_bytes.drain(..total);
        let mut fds = Vec::with_capacity(hdr.fd_count as usize);
        for _ in 0..hdr.fd_count {
            if let Some(fd) = self.rx_fds.pop_front() {
                fds.push(fd);
            }
        }
        let event = match hdr.msg_type {
            vw::MSG_HELLO => ServerEvent::Hello(vw::pod_from_bytes(&payload)?),
            vw::MSG_SCANOUT_DMABUF => {
                let meta: vw::ScanoutDmabufPayload = vw::pod_from_bytes(&payload)?;
                ensure!(
                    fds.len() == meta.num_planes as usize && meta.num_planes >= 1,
                    "Mismatched DMA-BUF plane FD count"
                );
                ServerEvent::ScanoutDmabuf { meta, fds }
            }
            vw::MSG_SCANOUT_SHM => {
                let meta: vw::ScanoutShmPayload = vw::pod_from_bytes(&payload)?;
                let fd = fds
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("Missing SHM FD"))?;
                ServerEvent::ScanoutShm { meta, fd }
            }
            vw::MSG_SCANOUT_DISABLE => ServerEvent::ScanoutDisable,
            vw::MSG_FRAME_UPDATE => ServerEvent::FrameUpdate(vw::pod_from_bytes(&payload)?),
            vw::MSG_CURSOR_IMAGE => {
                let meta: vw::CursorImagePayload = vw::pod_from_bytes(&payload)?;
                ServerEvent::CursorImage {
                    meta,
                    fd: fds.into_iter().next(),
                }
            }
            vw::MSG_CURSOR_POS => ServerEvent::CursorPos(vw::pod_from_bytes(&payload)?),
            vw::MSG_DRAG_OFFER => ServerEvent::DragOffer(vw::decode_nul_paths(&payload)),
            other => bail!("Unknown QEMU viewer message type {other}"),
        };
        Ok(Some(event))
    }

    pub fn send_frame_done(&self, serial: u64, ok: bool) -> Result<()> {
        let p = vw::FrameDonePayload {
            serial,
            ok: u32::from(ok),
            _pad: 0,
        };
        self.send_raw(vw::MSG_FRAME_DONE, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_key(&self, linux_keycode: u32, down: bool) -> Result<()> {
        let p = vw::KeyEventPayload {
            linux_keycode,
            down: u32::from(down),
        };
        self.send_raw(vw::MSG_KEY_EVENT, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_pointer_abs(&self, x: u32, y: u32) -> Result<()> {
        let p = vw::PointerAbsPayload { x, y };
        self.send_raw(vw::MSG_POINTER_ABS, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_pointer_rel(&self, dx: i32, dy: i32) -> Result<()> {
        let p = vw::PointerRelPayload { dx, dy };
        self.send_raw(vw::MSG_POINTER_REL, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_pointer_btn(&self, button: u32, down: bool) -> Result<()> {
        let p = vw::PointerBtnPayload {
            button,
            down: u32::from(down),
        };
        self.send_raw(vw::MSG_POINTER_BTN, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_pointer_wheel(&self, axis: u32, delta: i32) -> Result<()> {
        let p = vw::PointerWheelPayload { axis, delta };
        self.send_raw(vw::MSG_POINTER_WHEEL, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_resize_hint(&self, width: u32, height: u32, refresh_mhz: u32) -> Result<()> {
        let p = vw::ResizeHintPayload {
            width,
            height,
            refresh_mhz,
            _pad: 0,
        };
        self.send_raw(vw::MSG_RESIZE_HINT, &vw::pod_to_bytes(&p), &[])
    }

    pub fn send_drag_state(
        &self,
        armed: bool,
        drop_x: u32,
        drop_y: u32,
        paths: &[String],
    ) -> Result<()> {
        let body = vw::encode_drag_state(armed, drop_x, drop_y, paths);
        self.send_raw(vw::MSG_DRAG_STATE, &body, &[])
    }

    pub fn send_raw(&self, msg_type: u16, payload: &[u8], fds: &[RawFd]) -> Result<()> {
        let hdr = vw::ViewerHeader::new(msg_type, payload.len(), fds.len())?.to_bytes();
        let mut frame = Vec::with_capacity(hdr.len() + payload.len());
        frame.extend_from_slice(&hdr);
        frame.extend_from_slice(payload);
        send_with_fds(self.stream.as_raw_fd(), &frame, fds)?;
        Ok(())
    }
}

pub fn send_with_fds(sock: RawFd, data: &[u8], fds: &[RawFd]) -> Result<()> {
    let mut sent = 0usize;
    let mut send_fds = fds;
    while sent < data.len() {
        let chunk = &data[sent..];
        let mut iov = libc::iovec {
            iov_base: chunk.as_ptr() as *mut libc::c_void,
            iov_len: chunk.len(),
        };
        let mut cmsg_buf = [0u8; 64];
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        if !send_fds.is_empty() {
            let bytes = std::mem::size_of_val(send_fds);
            let space = unsafe { libc::CMSG_SPACE(bytes as u32) as usize };
            msg.msg_control = cmsg_buf.as_mut_ptr() as *mut libc::c_void;
            msg.msg_controllen = space as _;
            unsafe {
                let cmsg = libc::CMSG_FIRSTHDR(&msg);
                (*cmsg).cmsg_level = libc::SOL_SOCKET;
                (*cmsg).cmsg_type = libc::SCM_RIGHTS;
                (*cmsg).cmsg_len = libc::CMSG_LEN(bytes as u32) as _;
                std::ptr::copy_nonoverlapping(
                    send_fds.as_ptr() as *const u8,
                    libc::CMSG_DATA(cmsg),
                    bytes,
                );
            }
        }
        let rc = unsafe { libc::sendmsg(sock, &msg, libc::MSG_NOSIGNAL) };
        if rc > 0 {
            sent += rc as usize;
            send_fds = &[];
        } else if rc == 0 {
            bail!("Viewer IPC peer closed connection");
        } else {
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
            return Err(err.into());
        }
    }
    Ok(())
}

pub fn recv_with_fds(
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
                let count = (data_len / std::mem::size_of::<RawFd>()).min(16);
                let ptr = libc::CMSG_DATA(cmsg);
                for i in 0..count {
                    let mut raw: RawFd = -1;
                    std::ptr::copy_nonoverlapping(
                        ptr.add(i * std::mem::size_of::<RawFd>()),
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
