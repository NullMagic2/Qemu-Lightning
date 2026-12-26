//! Module: lightning.manager.display.direct
//! Purpose: Describe the guest's GPU buffers so that the window can draw them without a copy.
//! Created: 2026-12-25
//! Architecture: Runs on the display thread. HexTk imports each buffer once and recognises it by
//! the number given here. The window tries each new buffer before it draws it.
use anyhow::{ensure, Result};
use hextk::{
    dmabuf::{bytes_per_pixel, fourcc_without_alpha, next_dmabuf_buffer_id},
    geometry::PixelRect,
    DmabufFrame, DmabufPlane, DRM_FORMAT_MOD_LINEAR,
};
use lightning_protocol::viewer_wire::ScanoutDmabufPayload;
use std::{
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    ptr::NonNull,
    sync::Arc,
};

const PIXEL_BYTES: u32 = 4;
const DRM_FORMAT_XRGB8888: u32 = 0x3432_5258;
const UDMABUF_FLAGS_CLOEXEC: u32 = 1;
/// `_IOW('u', 0x42, struct udmabuf_create)` (24 bytes).
const UDMABUF_CREATE: libc::c_ulong = 0x4018_7542;
/// `_IOW('b', 0, struct dma_buf_sync)` (8 bytes).
const DMA_BUF_IOCTL_SYNC: libc::c_ulong = 0x4008_6200;
const DMA_BUF_SYNC_END_WRITE: u64 = (1 << 2) | (2 << 0);
/// A guest may turn over a few buffers; HexTk keeps more than this many imports.
const REMEMBERED: usize = 8;
/// Longest wait for the guest's GPU to finish a frame, so a stuck GPU cannot stop input.
const FENCE_MILLISECONDS: i32 = 50;

#[repr(C)]
struct UdmabufCreate {
    memfd: u32,
    flags: u32,
    offset: u64,
    size: u64,
}

/// What makes a buffer the same one when the guest shows it again.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Identity {
    inode: u64,
    layout: ScanoutDmabufPayload,
}

/// The numbers of the buffers that the guest showed last.
#[derive(Default)]
pub struct Buffers(Vec<(Identity, u64)>);

impl Buffers {
    fn number(&mut self, identity: Identity) -> u64 {
        if let Some((_, number)) = self.0.iter().find(|(known, _)| *known == identity) {
            return *number;
        }
        if self.0.len() == REMEMBERED {
            self.0.remove(0);
        }
        let number = next_dmabuf_buffer_id();
        self.0.push((identity, number));
        number
    }

    pub fn frame(
        &mut self,
        meta: &ScanoutDmabufPayload,
        fds: &[Arc<OwnedFd>],
    ) -> Result<DmabufFrame> {
        let first = fds.first();
        ensure!(
            first.is_some() && fds.len() <= meta.offsets.len(),
            "Invalid guest frame"
        );
        let inode = first.map_or(Ok(0), |fd| inode(fd))?;
        let number = self.number(Identity {
            inode,
            layout: *meta,
        });
        describe(meta, fds, number)
    }
}

fn inode(fd: &OwnedFd) -> Result<u64> {
    // SAFETY: the structure is plain data that the call fills for an open descriptor.
    unsafe {
        let mut status: libc::stat = std::mem::zeroed();
        ensure!(
            libc::fstat(fd.as_raw_fd(), &mut status) == 0,
            "Unreadable guest frame"
        );
        Ok(status.st_ino)
    }
}

pub fn describe(
    meta: &ScanoutDmabufPayload,
    fds: &[Arc<OwnedFd>],
    number: u64,
) -> Result<DmabufFrame> {
    // The fourth byte of a screen carries no transparency.
    let format = fourcc_without_alpha(meta.fourcc);
    ensure!(
        bytes_per_pixel(format) == Some(PIXEL_BYTES),
        "Unknown guest pixel format"
    );
    // Lightning always sends plain rows. HexTk does not notice a tiled layout of another GPU model
    // and would show it scrambled, so other layouts are copied.
    ensure!(
        meta.modifier == DRM_FORMAT_MOD_LINEAR,
        "The guest frame is not stored in plain rows"
    );
    let planes: Vec<_> = fds
        .iter()
        .enumerate()
        .map(|(plane, fd)| {
            DmabufPlane::from_shared_fd(fd.clone(), meta.offsets[plane], meta.strides[plane])
        })
        .collect();
    let width = meta.backing_width.max(meta.width);
    let height = meta.backing_height.max(meta.height);
    let flipped = meta.y0_top == 0;
    let bottom = meta.y.saturating_add(meta.height);
    // HexTk counts the shown part from the picture's top, the guest from the first row in memory.
    let top = if flipped {
        height.saturating_sub(bottom)
    } else {
        meta.y
    };
    let shown = PixelRect::new(meta.x.into(), top.into(), meta.width, meta.height)?;
    let frame = DmabufFrame::new(width, height, format, meta.modifier, planes)?;
    Ok(frame
        .with_buffer_id(number)
        .with_y_inverted(flipped)
        .with_require_zero_copy(true)
        .with_crop(Some(shown)))
}

/// Wait until the guest's GPU has finished writing. The kernel signals this on the buffer itself.
pub fn wait_until_drawn(fds: &[Arc<OwnedFd>]) {
    let Some(fd) = fds.first() else {
        return;
    };
    let mut file = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: one entry that outlives the call. After a failure the frame is shown as it is.
    unsafe { libc::poll(&mut file, 1, FENCE_MILLISECONDS) };
}

/// Export a sealed page-aligned `memfd` as a zero-copy linear DMA-BUF through `/dev/udmabuf`.
pub fn export_memfd(
    memfd: &OwnedFd,
    width: u32,
    height: u32,
    stride: u32,
    format: u32,
) -> Option<(DmabufFrame, Arc<OwnedFd>)> {
    if width == 0
        || height == 0
        || stride < width.checked_mul(PIXEL_BYTES)?
        || stride % 256 != 0
    {
        return None;
    }
    let format = if format == 0 {
        DRM_FORMAT_XRGB8888
    } else {
        fourcc_without_alpha(format)
    };
    if bytes_per_pixel(format) != Some(PIXEL_BYTES) {
        return None;
    }
    let length = usize::try_from(stride)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?;
    let page_size = os_page_size();
    let min_aligned = align_up(length, page_size)?;
    // SAFETY: `fstat` fills plain data for a valid descriptor.
    let file_size = unsafe {
        let mut status: libc::stat = std::mem::zeroed();
        if libc::fstat(memfd.as_raw_fd(), &mut status) != 0 || status.st_size < 0 {
            return None;
        }
        status.st_size as usize
    };
    if file_size < min_aligned {
        return None;
    }
    // Export the full page-aligned memfd backing so GPUs with 64 KiB image alignment accept it.
    let aligned = file_size & !(page_size - 1);
    // SAFETY: valid C path string and flags; closed immediately via `OwnedFd`.
    let dev = unsafe {
        let fd = libc::open(c"/dev/udmabuf".as_ptr(), libc::O_RDWR | libc::O_CLOEXEC);
        if fd < 0 {
            return None;
        }
        OwnedFd::from_raw_fd(fd)
    };
    let req = UdmabufCreate {
        memfd: memfd.as_raw_fd() as u32,
        flags: UDMABUF_FLAGS_CLOEXEC,
        offset: 0,
        size: aligned as u64,
    };
    // SAFETY: `dev` is `/dev/udmabuf` and `req` matches `struct udmabuf_create`.
    let dmabuf_fd = unsafe {
        let fd = libc::ioctl(dev.as_raw_fd(), UDMABUF_CREATE, &req);
        if fd < 0 {
            return None;
        }
        Arc::new(OwnedFd::from_raw_fd(fd))
    };
    let plane = DmabufPlane::from_shared_fd(dmabuf_fd.clone(), 0, stride);
    let frame = DmabufFrame::new(width, height, format, DRM_FORMAT_MOD_LINEAR, vec![plane])
        .ok()?
        .with_buffer_id(next_dmabuf_buffer_id())
        .with_require_zero_copy(true);
    Some((frame, dmabuf_fd))
}

/// Flush CPU writes on a udmabuf-backed frame so the GPU sees updated pixels.
pub fn finish_cpu_write(dmabuf: &OwnedFd) {
    let sync = DMA_BUF_SYNC_END_WRITE;
    // SAFETY: `DMA_BUF_IOCTL_SYNC` takes a pointer to a `u64` flags word.
    unsafe {
        libc::ioctl(dmabuf.as_raw_fd(), DMA_BUF_IOCTL_SYNC, &sync);
    }
}

/// Ordinary-memory pixel buffer backed by a sealed `memfd` when possible so `/dev/udmabuf`
/// can hand it straight to the GPU without an extra copy.
pub enum SharedPixels {
    Mapped {
        memfd: OwnedFd,
        address: NonNull<libc::c_void>,
        length: usize,
        alloc_size: usize,
    },
    Heap(Vec<u8>),
}

// SAFETY: `SharedPixels` exclusively owns its mapping and is moved only with the display worker.
unsafe impl Send for SharedPixels {}

impl Default for SharedPixels {
    fn default() -> Self {
        Self::Heap(Vec::new())
    }
}

impl SharedPixels {
    pub fn new(length: usize) -> Self {
        if length == 0 {
            return Self::Heap(Vec::new());
        }
        Self::try_mapped(length).unwrap_or_else(|| Self::Heap(vec![0; length]))
    }

    fn try_mapped(length: usize) -> Option<Self> {
        let alloc_size = gpu_align(length)?;
        // SAFETY: valid name and flags; wrapped in `OwnedFd` immediately.
        let memfd = unsafe {
            let fd = libc::memfd_create(
                c"ql-pixels".as_ptr(),
                libc::MFD_CLOEXEC | libc::MFD_ALLOW_SEALING,
            );
            if fd < 0 {
                return None;
            }
            OwnedFd::from_raw_fd(fd)
        };
        // SAFETY: `memfd` is a fresh anonymous descriptor owned here.
        unsafe {
            if libc::ftruncate(memfd.as_raw_fd(), alloc_size as libc::off_t) != 0 {
                return None;
            }
            if libc::fcntl(memfd.as_raw_fd(), libc::F_ADD_SEALS, libc::F_SEAL_SHRINK) != 0 {
                return None;
            }
            let address = libc::mmap(
                std::ptr::null_mut(),
                alloc_size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                memfd.as_raw_fd(),
                0,
            );
            if address == libc::MAP_FAILED {
                return None;
            }
            Some(Self::Mapped {
                memfd,
                address: NonNull::new(address)?,
                length,
                alloc_size,
            })
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        match self {
            Self::Mapped {
                address, length, ..
            } => {
                // SAFETY: mapping is valid for `alloc_size >= length` until drop.
                unsafe { std::slice::from_raw_parts(address.as_ptr().cast(), *length) }
            }
            Self::Heap(bytes) => bytes,
        }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        match self {
            Self::Mapped {
                address, length, ..
            } => {
                // SAFETY: exclusive `&mut self` owns the writable mapping for `length` bytes.
                unsafe { std::slice::from_raw_parts_mut(address.as_ptr().cast(), *length) }
            }
            Self::Heap(bytes) => bytes,
        }
    }

    pub fn export_dmabuf(
        &self,
        width: u32,
        height: u32,
        stride: u32,
    ) -> Option<(DmabufFrame, Arc<OwnedFd>)> {
        match self {
            Self::Mapped { memfd, .. } => {
                export_memfd(memfd, width, height, stride, DRM_FORMAT_XRGB8888)
            }
            Self::Heap(_) => None,
        }
    }
}

impl Drop for SharedPixels {
    fn drop(&mut self) {
        if let Self::Mapped {
            address,
            alloc_size,
            ..
        } = self
        {
            // SAFETY: this value owns the mapping.
            unsafe { libc::munmap(address.as_ptr(), *alloc_size) };
        }
    }
}

fn os_page_size() -> usize {
    // SAFETY: `sysconf(_SC_PAGESIZE)` has no preconditions.
    let ps = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    if ps > 0 { ps as usize } else { 4096 }
}

fn align_up(length: usize, align: usize) -> Option<usize> {
    let aligned = length.checked_add(align - 1)? & !(align - 1);
    (aligned > 0).then_some(aligned)
}

/// Align ordinary-memory backing to at least 64 KiB (and OS page size) for AMD/Intel DMA-BUF import.
fn gpu_align(length: usize) -> Option<usize> {
    align_up(length, os_page_size().max(65_536))
}
