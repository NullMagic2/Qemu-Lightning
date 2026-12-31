//! Module: lightning.manager.display.viewer
//! Purpose: Show the frames of QEMU's Lightning display server.
//! Created: 2026-12-25
//! Architecture: Shared-memory frames are read in place. GPU frames arrive as DMA buffers. The
//! window draws them itself when its GPU can; otherwise dmabuf.rs copies them to memory.
use super::{
    direct::{self, Buffers, SharedPixels},
    dmabuf::{Importer, Texture},
    engine::{Button, Change, Cursor, Guest, Input},
    picture::{Area, Order, Source, PIXEL_BYTES},
};
use anyhow::{ensure, Context, Result};
use hextk::DmabufFrame;
use lightning_protocol::viewer_wire as wire;
use lightning_viewer::ipc::{ServerEvent, ViewerClient};
use std::{
    os::fd::{AsRawFd, OwnedFd, RawFd},
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::Arc,
};

const MAX_CURSOR: u32 = 256;
const MAX_SIZE: u32 = 16384;
/// Sent with a size hint so a guest may offer a matching refresh rate.
const REFRESH_MHZ: u32 = 60_000;

/// Local sealed memfd mirror used when QEMU's SHM fd is unsealed or misaligned for `/dev/udmabuf`.
struct Staging {
    pixels: SharedPixels,
    stride: usize,
    frame: DmabufFrame,
    dmabuf: Arc<OwnedFd>,
    synced: bool,
}

impl Staging {
    fn new(width: u32, height: u32) -> Option<Self> {
        let stride = (width as usize * PIXEL_BYTES).div_ceil(256) * 256;
        let pixels = SharedPixels::new(stride.checked_mul(height as usize)?);
        let (frame, dmabuf) = pixels.export_dmabuf(width, height, stride as u32)?;
        Some(Self {
            pixels,
            stride,
            frame,
            dmabuf,
            synced: false,
        })
    }

    fn copy_rect(&mut self, src: &[u8], src_stride: usize, width: u32, height: u32, area: Area) {
        let area = if !self.synced {
            self.synced = true;
            whole((width, height))
        } else {
            area.clipped(width, height)
        };
        if area.is_empty() {
            return;
        }
        let dst = self.pixels.as_mut_slice();
        if area.x == 0 && area.width == width && src_stride == self.stride {
            let start = area.y as usize * src_stride;
            let len = area.height as usize * src_stride;
            dst[start..start + len].copy_from_slice(&src[start..start + len]);
        } else {
            let x_off = area.x as usize * PIXEL_BYTES;
            let row_bytes = area.width as usize * PIXEL_BYTES;
            for row in area.y..area.y + area.height {
                let s = row as usize * src_stride + x_off;
                let d = row as usize * self.stride + x_off;
                dst[d..d + row_bytes].copy_from_slice(&src[s..s + row_bytes]);
            }
        }
        direct::finish_cpu_write(&self.dmabuf);
    }
}

/// A read-only view of memory that QEMU keeps writing.
struct Shared {
    fd: OwnedFd,
    address: NonNull<libc::c_void>,
    length: usize,
    width: u32,
    height: u32,
    stride: usize,
    format: u32,
    direct: Option<(DmabufFrame, Arc<OwnedFd>)>,
    staging: Option<Staging>,
}

impl Shared {
    fn map(
        fd: OwnedFd,
        width: u32,
        height: u32,
        stride: usize,
        format: u32,
        allow_direct: bool,
    ) -> Result<Self> {
        ensure!(
            (1..=MAX_SIZE).contains(&width)
                && (1..=MAX_SIZE).contains(&height)
                && stride >= width as usize * PIXEL_BYTES,
            "Invalid guest frame size"
        );
        let length = stride * height as usize;
        // SAFETY: the structure is plain data that the call fills for an open descriptor.
        let size = unsafe {
            let mut status: libc::stat = std::mem::zeroed();
            ensure!(
                libc::fstat(fd.as_raw_fd(), &mut status) == 0,
                "Unreadable guest frame"
            );
            status.st_size
        };
        ensure!(size as usize >= length, "The guest frame is incomplete");
        // SAFETY: a new read-only mapping of a file that is long enough, checked above.
        let address = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                length,
                libc::PROT_READ,
                libc::MAP_SHARED,
                fd.as_raw_fd(),
                0,
            )
        };
        ensure!(address != libc::MAP_FAILED, "Could not map the guest frame");
        let mut shared = Self {
            fd,
            address: NonNull::new(address).context("Could not map the guest frame")?,
            length,
            width,
            height,
            stride,
            format,
            direct: None,
            staging: None,
        };
        shared.set_direct(allow_direct);
        Ok(shared)
    }

    fn set_direct(&mut self, allow: bool) {
        if allow {
            if self.direct.is_none() && self.staging.is_none() {
                self.direct = direct::export_memfd(
                    &self.fd,
                    self.width,
                    self.height,
                    self.stride as u32,
                    self.format,
                );
                if self.direct.is_none() {
                    self.staging = Staging::new(self.width, self.height);
                }
            }
        } else {
            self.direct = None;
            self.staging = None;
        }
    }

    fn dmabuf(&self) -> Option<DmabufFrame> {
        self.direct
            .as_ref()
            .map(|(frame, _)| frame.clone())
            .or_else(|| self.staging.as_ref().map(|staging| staging.frame.clone()))
    }

    fn sync_direct(&mut self, area: Area) {
        if let Some((_, dmabuf)) = &self.direct {
            direct::finish_cpu_write(dmabuf);
        } else if let Some(mut staging) = self.staging.take() {
            staging.copy_rect(self.bytes(), self.stride, self.width, self.height, area);
            self.staging = Some(staging);
        }
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: the mapping covers this length until drop. QEMU may change bytes meanwhile,
        // which can only tear a frame because every use copies plain bytes.
        unsafe { std::slice::from_raw_parts(self.address.as_ptr().cast(), self.length) }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // SAFETY: this value owns the mapping.
        unsafe { libc::munmap(self.address.as_ptr(), self.length) };
    }
}

/// A frame in GPU memory. The copy exists only while something needs its pixels.
struct GpuFrame {
    meta: wire::ScanoutDmabufPayload,
    fds: Vec<Arc<OwnedFd>>,
    direct: Option<DmabufFrame>,
    copy: Option<Texture>,
}

enum Frame {
    None,
    Shared(Shared),
    Gpu(GpuFrame),
}

pub struct Viewer {
    client: ViewerClient,
    vga_text: Option<bool>,
    frame: Frame,
    importer: Option<Importer>,
    buffers: Buffers,
    /// The window can draw GPU frames itself.
    direct: bool,
    /// The window's GPU supports explicit DRM format modifiers (tiled/DCC buffers).
    modifiers: bool,
    serial: Option<u64>,
    cursor: Option<Cursor>,
    cursor_visible: bool,
}

impl Viewer {
    pub fn connect(path: &Path) -> Result<Self> {
        Ok(Self::from_client(ViewerClient::connect(path)?))
    }

    pub(crate) fn from_client(client: ViewerClient) -> Self {
        Self {
            client,
            vga_text: None,
            frame: Frame::None,
            importer: None,
            buffers: Buffers::default(),
            direct: false,
            modifiers: false,
            serial: None,
            cursor: None,
            cursor_visible: false,
        }
    }

    fn importer(&mut self) -> Result<&Importer> {
        if self.importer.is_none() {
            self.importer = Some(Importer::new()?);
        }
        self.importer.as_ref().context("No GPU importer")
    }

    fn accept(&mut self, meta: wire::ScanoutDmabufPayload, fds: Vec<Arc<OwnedFd>>) -> Result<()> {
        let direct = match self.direct {
            true => self.buffers.frame(&meta, &fds, self.modifiers).ok(),
            false => None,
        };
        let copy = match direct {
            Some(_) => None,
            None => Some(self.importer()?.import(&meta, &fds)?),
        };
        self.frame = Frame::Gpu(GpuFrame {
            meta,
            fds,
            direct,
            copy,
        });
        Ok(())
    }

    /// Bring the changed part of a frame to where it is drawn from.
    fn refresh(&mut self, area: Area) -> Result<()> {
        match &mut self.frame {
            Frame::Shared(shared) => shared.sync_direct(area),
            Frame::Gpu(frame) => {
                if frame.direct.is_none() {
                    if let (Some(copy), Some(importer)) = (&mut frame.copy, &self.importer) {
                        importer.read(copy, area)?;
                    }
                }
            }
            Frame::None => {}
        }
        Ok(())
    }

    /// Copy the whole current frame for a reader that needs pixels.
    fn copy_whole(&mut self) -> Result<()> {
        let Frame::Gpu(frame) = &self.frame else {
            return Ok(());
        };
        let (meta, fds) = (frame.meta, frame.fds.clone());
        let importer = self.importer()?;
        let mut copy = importer.import(&meta, &fds)?;
        importer.read(&mut copy, whole((meta.width, meta.height)))?;

        if let Frame::Gpu(frame) = &mut self.frame {
            frame.copy = Some(copy);
        }
        Ok(())
    }

    fn event(&mut self, event: ServerEvent, changes: &mut Vec<Change>) -> Result<()> {
        match event {
            ServerEvent::Hello(hello) => {
                let mode = (hello.flags & wire::HELLO_FLAG_MODE_KNOWN != 0)
                    .then_some(hello.flags & wire::HELLO_FLAG_VGA_TEXT != 0);
                if mode != self.vga_text {
                    self.vga_text = mode;
                    if let Some(size) = self.size() {
                        // A mode change can reuse the same framebuffer dimensions.
                        changes.push(Change::Resized);
                        changes.push(Change::Damage(whole(size)));
                    }
                }
            }
            ServerEvent::ScanoutShm { meta, fd } => {
                let stride = meta.stride as usize;
                self.frame = Frame::Shared(Shared::map(
                    fd,
                    meta.width,
                    meta.height,
                    stride,
                    meta.format,
                    self.direct,
                )?);
                changes.push(Change::Resized);
            }
            ServerEvent::ScanoutDmabuf { meta, fds } => {
                let changed = !matches!(
                    &self.frame,
                    Frame::Gpu(prev) if (prev.meta.width, prev.meta.height) == (meta.width, meta.height)
                );
                let size = (meta.width, meta.height);
                self.accept(meta, fds.into_iter().map(Arc::new).collect())?;
                if changed {
                    changes.push(Change::Resized);
                }
                if size.0 > 0 && size.1 > 0 {
                    changes.push(Change::Damage(whole(size)));
                }
            }
            ServerEvent::ScanoutDisable => {
                self.frame = Frame::None;
                changes.push(Change::Blank);
            }
            ServerEvent::FrameUpdate(update) => {
                // A newer frame before the last answer includes the older one.
                if let Some(serial) = self.serial.replace(update.serial) {
                    self.client.send_frame_done(serial, true)?;
                }
                let area = Area {
                    x: update.x,
                    y: update.y,
                    width: update.w,
                    height: update.h,
                };

                if let Some((width, height)) = self.size() {
                    changes.push(Change::Damage(area.clipped(width, height)));
                }
                changes.push(Change::Frame);
            }
            ServerEvent::CursorImage { meta, fd } => {
                if meta.visible == 0 {
                    if self.cursor.is_some() && self.cursor_visible {
                        self.cursor_visible = false;
                        changes.push(Change::Cursor(None));
                    }
                } else if let Some(fd) = fd {
                    if let Ok(next) = self.decode_cursor(&meta, fd) {
                        if next.pixels.iter().any(|p| p[3] != 0) {
                            let changed =
                                self.cursor.as_ref() != Some(&next) || !self.cursor_visible;
                            self.cursor = Some(next);
                            self.cursor_visible = true;
                            if changed {
                                changes.push(Change::Cursor(self.cursor.clone()));
                            }
                        }
                    }
                }
            }
            ServerEvent::CursorPos(position) => {
                let visible = position.visible != 0;
                if self.cursor_visible != visible {
                    self.cursor_visible = visible;
                    if visible {
                        if let Some(shape) = self.cursor.clone() {
                            changes.push(Change::Cursor(Some(shape)));
                        }
                    } else if self.cursor.is_some() {
                        changes.push(Change::Cursor(None));
                    }
                }
            }
            ServerEvent::DragOffer(paths) => {
                changes.push(Change::Files(
                    paths.into_iter().map(PathBuf::from).collect(),
                ));
            }
        }
        Ok(())
    }

    fn decode_cursor(&mut self, meta: &wire::CursorImagePayload, fd: OwnedFd) -> Result<Cursor> {
        ensure!(
            (1..=MAX_CURSOR).contains(&meta.width) && (1..=MAX_CURSOR).contains(&meta.height),
            "Invalid cursor size"
        );
        if meta.is_dmabuf != 0 {
            let fd = Arc::new(fd);
            let scanout = wire::ScanoutDmabufPayload {
                width: meta.width,
                height: meta.height,
                backing_width: meta.width,
                backing_height: meta.height,
                x: 0,
                y: 0,
                fourcc: meta.format,
                num_planes: 1,
                modifier: meta.modifier,
                y0_top: 1,
                _pad: 0,
                offsets: [0; wire::VIEWER_MAX_PLANES],
                strides: [meta.stride, 0, 0, 0],
            };
            if let Ok(mut tex) = self
                .importer()
                .and_then(|imp| imp.import(&scanout, std::slice::from_ref(&fd)))
            {
                let area = whole((meta.width, meta.height));
                if self
                    .importer
                    .as_ref()
                    .is_some_and(|imp| imp.read(&mut tex, area).is_ok())
                {
                    let src = tex.source();
                    let pixels: Vec<[u8; 4]> = src
                        .bytes
                        .chunks_exact(PIXEL_BYTES)
                        .map(|p| [p[0], p[1], p[2], p[3]])
                        .collect();
                    if pixels.len() == (meta.width * meta.height) as usize {
                        return Ok(Cursor {
                            width: meta.width,
                            height: meta.height,
                            hot: (
                                meta.hot_x.min(meta.width - 1),
                                meta.hot_y.min(meta.height - 1),
                            ),
                            pixels,
                        });
                    }
                }
            }
            if let Ok(fd) = Arc::try_unwrap(fd) {
                return cursor(meta, fd);
            }
            anyhow::bail!("Could not read GPU cursor buffer");
        }
        cursor(meta, fd)
    }
}

fn whole((width, height): (u32, u32)) -> Area {
    Area {
        x: 0,
        y: 0,
        width,
        height,
    }
}

fn cursor(meta: &wire::CursorImagePayload, fd: OwnedFd) -> Result<Cursor> {
    ensure!(
        meta.width <= MAX_CURSOR && meta.height <= MAX_CURSOR,
        "Invalid cursor size"
    );
    let shared = Shared::map(fd, meta.width, meta.height, meta.stride as usize, 0, false)?;
    let pixels = shared
        .bytes()
        .chunks(shared.stride)
        .flat_map(|row| row[..meta.width as usize * PIXEL_BYTES].chunks_exact(PIXEL_BYTES))
        .map(|pixel| [pixel[2], pixel[1], pixel[0], pixel[3]])
        .collect();
    Ok(Cursor {
        width: meta.width,
        height: meta.height,
        hot: (
            meta.hot_x.min(meta.width - 1),
            meta.hot_y.min(meta.height - 1),
        ),
        pixels,
    })
}

impl Guest for Viewer {
    fn fd(&self) -> RawFd {
        self.client.raw_fd()
    }

    fn read(&mut self, changes: &mut Vec<Change>) -> Result<bool> {
        let open = self.client.read_available()?;

        while let Some(event) = self.client.next_event()? {
            self.event(event, changes)?;
        }
        // Pointer motion repeats the same shape; only the last one is worth a new cursor.
        let last = changes
            .iter()
            .rposition(|change| matches!(change, Change::Cursor(_)));
        let mut index = 0;
        changes.retain(|change| {
            index += 1;
            !matches!(change, Change::Cursor(_)) || Some(index - 1) == last
        });
        Ok(open)
    }

    fn source(&mut self) -> Option<Source<'_>> {
        match &self.frame {
            Frame::None => None,
            Frame::Shared(shared) => Some(Source {
                width: shared.width,
                height: shared.height,
                stride: shared.stride,
                order: Order::Blue,
                flipped: false,
                bytes: shared.bytes(),
            }),
            Frame::Gpu(frame) => frame.copy.as_ref().map(Texture::source),
        }
    }

    fn text_mode(&self) -> bool {
        matches!(self.frame, Frame::Shared(_))
            && (self.vga_text == Some(true) || super::engine::legacy_text_size(self.size()))
    }

    fn size(&self) -> Option<(u32, u32)> {
        match &self.frame {
            Frame::None => None,
            Frame::Shared(shared) => Some((shared.width, shared.height)),
            Frame::Gpu(frame) => Some((frame.meta.width, frame.meta.height)),
        }
    }

    fn direct(&self) -> Option<DmabufFrame> {
        match &self.frame {
            Frame::Shared(shared) => shared.dmabuf(),
            Frame::Gpu(frame) => frame.direct.clone(),
            Frame::None => None,
        }
    }

    fn set_direct(&mut self, direct: bool, modifiers: bool) -> Result<()> {
        self.direct = direct;
        self.modifiers = modifiers;

        match &mut self.frame {
            Frame::Shared(shared) => shared.set_direct(direct),
            Frame::Gpu(frame) => {
                let (meta, fds) = (frame.meta, frame.fds.clone());
                self.accept(meta, fds)?;
                self.refresh(whole((meta.width, meta.height)))?;
            }
            Frame::None => {}
        }
        Ok(())
    }

    fn prepare(&mut self, area: Area) -> Result<()> {
        self.refresh(area)
    }

    fn still(&mut self) -> Result<()> {
        if matches!(&self.frame, Frame::Gpu(frame) if frame.direct.is_some()) {
            self.copy_whole()?;
        }
        Ok(())
    }

    fn still_done(&mut self) {
        if let Frame::Gpu(frame) = &mut self.frame {
            if frame.direct.is_some() {
                frame.copy = None;
            }
        }
    }

    fn shown(&mut self) -> Result<()> {
        match self.serial.take() {
            Some(serial) => self.client.send_frame_done(serial, true),
            None => Ok(()),
        }
    }

    fn input(&mut self, input: &Input) -> Result<()> {
        match input {
            Input::Key(key) => self.client.send_key(key.evdev, key.down),
            Input::Pointer { x, y } => self.client.send_pointer_abs(*x, *y),
            Input::Button { button, down } => {
                let button = match button {
                    Button::Left => wire::BUTTON_LEFT,
                    Button::Middle => wire::BUTTON_MIDDLE,
                    Button::Right => wire::BUTTON_RIGHT,
                    Button::Side => wire::BUTTON_SIDE,
                    Button::Extra => wire::BUTTON_EXTRA,
                };
                self.client.send_pointer_btn(button, *down)
            }
            Input::Wheel { horizontal, steps } => {
                if *steps != 0 {
                    self.client
                        .send_pointer_wheel(u32::from(*horizontal), *steps)?;
                }
                Ok(())
            }
            Input::Armed(armed) => self.client.send_drag_state(*armed, 0, 0, &[]),
        }
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        if width == 0 || height == 0 {
            return Ok(());
        }
        self.client.send_resize_hint(width, height, REFRESH_MHZ)
    }
}
