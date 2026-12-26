//! Module: lightning.venus_device.socket
//! Purpose: Pure-Rust Linux POSIX AF_UNIX socket, nonblocking probe, and SCM_RIGHTS FD passing.
//! Created: 2026-12-24
//! Architecture: Direct libc syscalls with zero external crates and zero C glue.

use core::ffi::{c_int, c_void};

pub const MAX_UNIX_PATH_BYTES: usize = 108;

const AF_UNIX: u16 = 1;
const SOCK_STREAM: c_int = 1;
const SOCK_NONBLOCK: c_int = 0o4000;
const SOCK_CLOEXEC: c_int = 0o2000000;
const SOL_SOCKET: c_int = 1;
const SCM_RIGHTS: c_int = 1;
const MSG_PEEK: c_int = 0x0002;
const MSG_TRUNC: c_int = 0x0020;
const MSG_DONTWAIT: c_int = 0x0040;
const MSG_CTRUNC: c_int = 0x0008;
const MSG_NOSIGNAL: c_int = 0x4000;
const MSG_CMSG_CLOEXEC: c_int = 0x4000_0000;
const SEEK_CUR: c_int = 1;
const SEEK_END: c_int = 2;
const SEEK_SET: c_int = 0;

const EINTR: c_int = 4;
const EAGAIN: c_int = 11;

#[repr(C)]
struct SockAddrUn {
    sun_family: u16,
    sun_path: [u8; MAX_UNIX_PATH_BYTES],
}

#[repr(C)]
struct IoVec {
    iov_base: *mut c_void,
    iov_len: usize,
}

#[repr(C)]
struct MsgHdr {
    msg_name: *mut c_void,
    msg_namelen: u32,
    msg_iov: *mut IoVec,
    msg_iovlen: usize,
    msg_control: *mut c_void,
    msg_controllen: usize,
    msg_flags: c_int,
}

#[repr(C)]
struct CmsgHdr {
    cmsg_len: usize,
    cmsg_level: c_int,
    cmsg_type: c_int,
}

const CMSG_ALIGN: usize = core::mem::size_of::<usize>();
const CMSG_HDR_LEN: usize = align_up(core::mem::size_of::<CmsgHdr>(), CMSG_ALIGN);

const fn align_up(n: usize, align: usize) -> usize {
    (n + align - 1) & !(align - 1)
}

unsafe extern "C" {
    fn __errno_location() -> *mut c_int;
    fn socket(domain: c_int, ty: c_int, protocol: c_int) -> c_int;
    fn connect(sockfd: c_int, addr: *const c_void, addrlen: u32) -> c_int;
    fn recv(sockfd: c_int, buf: *mut c_void, len: usize, flags: c_int) -> isize;
    fn recvmsg(sockfd: c_int, msg: *mut MsgHdr, flags: c_int) -> isize;
    fn send(sockfd: c_int, buf: *const c_void, len: usize, flags: c_int) -> isize;
    fn lseek(fd: c_int, offset: i64, whence: c_int) -> i64;
    fn close(fd: c_int) -> c_int;
}

fn last_errno() -> c_int {
    unsafe { *__errno_location() }
}

pub fn close_fd(fd: c_int) {
    if fd >= 0 {
        unsafe {
            close(fd);
        }
    }
}

/// Nonblocking AF_UNIX stream connect; returns `Ok(fd)` or `Err(errno)`.
pub fn open_unix_nonblocking(endpoint: &[u8]) -> Result<c_int, c_int> {
    if endpoint.is_empty() || endpoint.len() >= MAX_UNIX_PATH_BYTES {
        return Err(22); // EINVAL
    }
    let mut addr = SockAddrUn {
        sun_family: AF_UNIX,
        sun_path: [0u8; MAX_UNIX_PATH_BYTES],
    };
    addr.sun_path[..endpoint.len()].copy_from_slice(endpoint);
    let fd = unsafe { socket(AF_UNIX as c_int, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0) };
    if fd < 0 {
        return Err(last_errno());
    }
    let rc = unsafe {
        connect(
            fd,
            (&addr as *const SockAddrUn).cast(),
            core::mem::size_of::<SockAddrUn>() as u32,
        )
    };
    if rc != 0 {
        let err = last_errno();
        close_fd(fd);
        return Err(err);
    }
    Ok(fd)
}

/// Standby connection is alive while it has sent nothing and is not at EOF.
pub fn standby_is_alive(fd: c_int) -> bool {
    if fd < 0 {
        return false;
    }
    let mut byte = 0u8;
    let count = unsafe {
        recv(
            fd,
            (&mut byte as *mut u8).cast(),
            1,
            MSG_PEEK | MSG_DONTWAIT,
        )
    };
    count < 0 && matches!(last_errno(), EAGAIN | EINTR)
}

pub enum RecvOutcome {
    WouldBlock,
    Invalid,
    Bytes(usize),
}

/// Read into `buf` and capture at most one `SCM_RIGHTS` FD into `descriptor`.
/// Any malformed control message, truncation, or extra descriptor closes extras and yields `Invalid`.
pub fn recv_frame_and_fd(fd: c_int, buf: &mut [u8], descriptor: &mut c_int) -> RecvOutcome {
    #[repr(C, align(8))]
    struct ControlStorage([u8; align_up(CMSG_HDR_LEN + core::mem::size_of::<c_int>() * 2, CMSG_ALIGN)]);

    let mut control = ControlStorage([0u8; _]);
    let mut iov = IoVec {
        iov_base: buf.as_mut_ptr().cast(),
        iov_len: buf.len(),
    };
    let mut msg = MsgHdr {
        msg_name: core::ptr::null_mut(),
        msg_namelen: 0,
        msg_iov: &mut iov,
        msg_iovlen: 1,
        msg_control: control.0.as_mut_ptr().cast(),
        msg_controllen: control.0.len(),
        msg_flags: 0,
    };
    let count = unsafe { recvmsg(fd, &mut msg, MSG_CMSG_CLOEXEC) };
    if count < 0 {
        let err = last_errno();
        if err == EAGAIN || err == EINTR {
            return RecvOutcome::WouldBlock;
        }
        return RecvOutcome::Invalid;
    }
    let mut invalid = count == 0 || (msg.msg_flags & (MSG_TRUNC | MSG_CTRUNC)) != 0;
    let ctrl_len = msg.msg_controllen.min(control.0.len());
    let mut pos = 0usize;
    while pos + core::mem::size_of::<CmsgHdr>() <= ctrl_len {
        let hdr = unsafe { core::ptr::read_unaligned(control.0.as_ptr().add(pos).cast::<CmsgHdr>()) };
        if hdr.cmsg_len < CMSG_HDR_LEN || pos + hdr.cmsg_len > ctrl_len {
            invalid = true;
            break;
        }
        if hdr.cmsg_level != SOL_SOCKET || hdr.cmsg_type != SCM_RIGHTS {
            invalid = true;
        } else {
            let data_len = hdr.cmsg_len - CMSG_HDR_LEN;
            let fd_count = data_len / core::mem::size_of::<c_int>();
            let data_ptr = unsafe { control.0.as_ptr().add(pos + CMSG_HDR_LEN) };
            for i in 0..fd_count {
                let received_fd = unsafe {
                    core::ptr::read_unaligned(data_ptr.add(i * core::mem::size_of::<c_int>()).cast::<c_int>())
                };
                if *descriptor >= 0 {
                    close_fd(received_fd);
                    invalid = true;
                } else {
                    *descriptor = received_fd;
                }
            }
        }
        let step = align_up(hdr.cmsg_len, CMSG_ALIGN);
        if step == 0 {
            break;
        }
        pos += step;
    }
    if invalid {
        RecvOutcome::Invalid
    } else {
        RecvOutcome::Bytes(count as usize)
    }
}

pub enum SendOutcome {
    Sent(usize),
    WouldBlock,
    Failed,
}

pub fn send_chunk(fd: c_int, data: &[u8]) -> SendOutcome {
    loop {
        let count = unsafe { send(fd, data.as_ptr().cast(), data.len(), MSG_NOSIGNAL) };
        if count < 0 {
            let err = last_errno();
            if err == EINTR {
                continue;
            }
            if err == EAGAIN {
                return SendOutcome::WouldBlock;
            }
            return SendOutcome::Failed;
        }
        if count == 0 {
            return SendOutcome::Failed;
        }
        return SendOutcome::Sent(count as usize);
    }
}

/// Query exact byte length of a seekable exported memory descriptor (`memfd`, `shm`, `dma-buf`)
/// while preserving its current file offset.
pub fn fd_byte_len(fd: c_int) -> Option<u64> {
    if fd < 0 {
        return None;
    }
    let saved = unsafe { lseek(fd, 0, SEEK_CUR) };
    let end = unsafe { lseek(fd, 0, SEEK_END) };
    if saved >= 0 {
        let _ = unsafe { lseek(fd, saved, SEEK_SET) };
    }
    if end < 0 {
        None
    } else {
        Some(end as u64)
    }
}
