//! Module: lightning.viewer.wayland_client
//! Purpose: Pure-Rust HexTk Wayland window owning wl_surface, DMA-BUF/SHM buffers, frame clock,
//!          pointer lock, cursor plane, and bidirectional Wayland DnD.
//! Created: 2026-12-24
//! Architecture: Runs completely outside QEMU; connects over UnixStream with SCM_RIGHTS FD passing.

use crate::{
    hextk_surface::{
        map_linux_button, normalize_pointer_abs, HexTkDndController, HexTkEvent, HexTkFrameClock,
        HexTkPointerLock, HexTkSurfaceConfig, MIME_GNOME_FILES, MIME_URI_LIST,
    },
    wayland_wire as wl,
};
use anyhow::{bail, ensure, Context, Result};
use lightning_protocol::viewer_wire as vw;
use std::{
    collections::VecDeque,
    env,
    io::{self, Write},
    os::{
        fd::{AsRawFd, OwnedFd, RawFd},
        unix::net::UnixStream,
    },
    path::PathBuf,
    thread,
    time::{Duration, Instant},
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
const DND_READ_LIMIT: usize = 262_144;
const DND_READ_TIMEOUT: Duration = Duration::from_secs(3);

struct PendingDropRead {
    offer_id: u32,
    gnome_files: bool,
    drop_x: u32,
    drop_y: u32,
    fd: OwnedFd,
    buf: Vec<u8>,
    deadline: Instant,
}

pub struct HexTkWaylandWindow {
    sock: wl::WaylandSocket,
    next_id: u32,
    compositor_id: u32,
    shm_id: Option<u32>,
    dmabuf_id: Option<u32>,
    xdg_wm_base_id: u32,
    surface_id: u32,
    cursor_surface_id: u32,
    xdg_surface_id: u32,
    xdg_toplevel_id: u32,
    pointer_id: Option<u32>,
    keyboard_id: Option<u32>,
    data_mgr_id: Option<u32>,
    data_dev_id: Option<u32>,
    ptr_constraints_id: Option<u32>,
    rel_ptr_mgr_id: Option<u32>,
    locked_ptr_id: Option<u32>,
    rel_ptr_id: Option<u32>,
    current_buffer_id: Option<u32>,
    cursor_buffer_id: Option<u32>,
    enter_serial: u32,
    width: u32,
    height: u32,
    frame_clock: HexTkFrameClock,
    pointer_lock: HexTkPointerLock,
    dnd: HexTkDndController,
    pending_drops: Vec<PendingDropRead>,
    events: VecDeque<HexTkEvent>,
}

impl HexTkWaylandWindow {
    pub fn connect_env(config: HexTkSurfaceConfig) -> Result<Self> {
        let display = env::var_os("WAYLAND_DISPLAY").context("WAYLAND_DISPLAY not set")?;
        let path = if PathBuf::from(&display).is_absolute() {
            PathBuf::from(display)
        } else {
            let runtime = env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR not set")?;
            PathBuf::from(runtime).join(display)
        };
        let stream = UnixStream::connect(&path)
            .with_context(|| format!("Could not connect to Wayland socket {}", path.display()))?;
        Self::connect_stream(stream, config)
    }

    pub fn connect_stream(stream: UnixStream, config: HexTkSurfaceConfig) -> Result<Self> {
        let mut sock = wl::WaylandSocket::new(stream)?;
        let mut next_id = 2u32;
        let registry_id = alloc(&mut next_id);
        let sync_id = alloc(&mut next_id);
        let mut reg = wl::MsgWriter::new(wl::WL_DISPLAY_ID, wl::WL_DISPLAY_REQ_GET_REGISTRY);
        reg.u32(registry_id);
        sock.send(&reg.finish()?, &[])?;
        let mut sync = wl::MsgWriter::new(wl::WL_DISPLAY_ID, wl::WL_DISPLAY_REQ_SYNC);
        sync.u32(sync_id);
        sock.send(&sync.finish()?, &[])?;

        let mut compositor = None;
        let mut shm = None;
        let mut xdg_wm = None;
        let mut dmabuf = None;
        let mut seat = None;
        let mut data_mgr = None;
        let mut ptr_constraints = None;
        let mut rel_ptr_mgr = None;

        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        let mut synced = false;
        while !synced {
            ensure!(Instant::now() < deadline, "Wayland viewer handshake timed out");
            poll_readable(sock.raw_fd(), 50);
            ensure!(sock.read_available()?, "Wayland compositor closed during handshake");
            while let Some(msg) = sock.next_message()? {
                if msg.object_id == wl::WL_DISPLAY_ID && msg.opcode == wl::WL_DISPLAY_EVT_ERROR {
                    let mut r = wl::MsgReader::new(&msg.payload);
                    let obj = r.u32().unwrap_or(0);
                    let code = r.u32().unwrap_or(0);
                    let text = r.string().unwrap_or_default();
                    bail!("Wayland error {code} on {obj}: {text}");
                }
                if msg.object_id == registry_id && msg.opcode == wl::WL_REGISTRY_EVT_GLOBAL {
                    let mut r = wl::MsgReader::new(&msg.payload);
                    let name = r.u32()?;
                    let iface = r.string()?;
                    let ver = r.u32()?;
                    match iface.as_str() {
                        wl::IFACE_COMPOSITOR => compositor = Some((name, ver.min(4))),
                        wl::IFACE_SHM => shm = Some((name, ver.min(1))),
                        wl::IFACE_XDG_WM_BASE => xdg_wm = Some((name, ver.min(2))),
                        wl::IFACE_DMABUF => dmabuf = Some((name, ver.min(4))),
                        wl::IFACE_SEAT if seat.is_none() => seat = Some((name, ver.min(5))),
                        wl::IFACE_DATA_MGR => data_mgr = Some((name, ver.min(3))),
                        wl::IFACE_PTR_CONSTRAINTS => ptr_constraints = Some((name, ver.min(1))),
                        wl::IFACE_REL_PTR_MGR => rel_ptr_mgr = Some((name, ver.min(1))),
                        _ => {}
                    }
                } else if msg.object_id == sync_id && msg.opcode == wl::WL_CALLBACK_EVT_DONE {
                    synced = true;
                }
            }
        }

        let (c_name, c_ver) = compositor.context("Missing wl_compositor")?;
        let (x_name, x_ver) = xdg_wm.context("Missing xdg_wm_base")?;
        let compositor_id = alloc(&mut next_id);
        let xdg_wm_base_id = alloc(&mut next_id);
        bind(&sock, registry_id, c_name, wl::IFACE_COMPOSITOR, c_ver, compositor_id)?;
        bind(&sock, registry_id, x_name, wl::IFACE_XDG_WM_BASE, x_ver, xdg_wm_base_id)?;

        let shm_id = if let Some((n, v)) = shm {
            let id = alloc(&mut next_id);
            bind(&sock, registry_id, n, wl::IFACE_SHM, v, id)?;
            Some(id)
        } else {
            None
        };
        let dmabuf_id = if let Some((n, v)) = dmabuf {
            let id = alloc(&mut next_id);
            bind(&sock, registry_id, n, wl::IFACE_DMABUF, v, id)?;
            Some(id)
        } else {
            None
        };
        let ptr_constraints_id = if let Some((n, v)) = ptr_constraints {
            let id = alloc(&mut next_id);
            bind(&sock, registry_id, n, wl::IFACE_PTR_CONSTRAINTS, v, id)?;
            Some(id)
        } else {
            None
        };
        let rel_ptr_mgr_id = if let Some((n, v)) = rel_ptr_mgr {
            let id = alloc(&mut next_id);
            bind(&sock, registry_id, n, wl::IFACE_REL_PTR_MGR, v, id)?;
            Some(id)
        } else {
            None
        };

        let surface_id = alloc(&mut next_id);
        let cursor_surface_id = alloc(&mut next_id);
        let mut cs = wl::MsgWriter::new(compositor_id, wl::WL_COMPOSITOR_REQ_CREATE_SURFACE);
        cs.u32(surface_id);
        sock.send(&cs.finish()?, &[])?;
        let mut ccs = wl::MsgWriter::new(compositor_id, wl::WL_COMPOSITOR_REQ_CREATE_SURFACE);
        ccs.u32(cursor_surface_id);
        sock.send(&ccs.finish()?, &[])?;

        let xdg_surface_id = alloc(&mut next_id);
        let xdg_toplevel_id = alloc(&mut next_id);
        let mut gxs = wl::MsgWriter::new(xdg_wm_base_id, wl::XDG_WM_BASE_REQ_GET_XDG_SURFACE);
        gxs.u32(xdg_surface_id).u32(surface_id);
        sock.send(&gxs.finish()?, &[])?;
        let mut gtl = wl::MsgWriter::new(xdg_surface_id, wl::XDG_SURFACE_REQ_GET_TOPLEVEL);
        gtl.u32(xdg_toplevel_id);
        sock.send(&gtl.finish()?, &[])?;
        let mut title = wl::MsgWriter::new(xdg_toplevel_id, wl::XDG_TOPLEVEL_REQ_SET_TITLE);
        title.string(&config.title);
        sock.send(&title.finish()?, &[])?;
        let mut app_id = wl::MsgWriter::new(xdg_toplevel_id, wl::XDG_TOPLEVEL_REQ_SET_APP_ID);
        app_id.string(&config.app_id);
        sock.send(&app_id.finish()?, &[])?;
        sock.send(&wl::MsgWriter::new(surface_id, wl::WL_SURFACE_REQ_COMMIT).finish()?, &[])?;

        let mut pointer_id = None;
        let mut keyboard_id = None;
        let mut data_mgr_id = None;
        let mut data_dev_id = None;
        if let Some((s_name, s_ver)) = seat {
            let seat_id = alloc(&mut next_id);
            bind(&sock, registry_id, s_name, wl::IFACE_SEAT, s_ver, seat_id)?;
            let pid = alloc(&mut next_id);
            let mut gp = wl::MsgWriter::new(seat_id, wl::WL_SEAT_REQ_GET_POINTER);
            gp.u32(pid);
            sock.send(&gp.finish()?, &[])?;
            pointer_id = Some(pid);

            let kid = alloc(&mut next_id);
            let mut gk = wl::MsgWriter::new(seat_id, wl::WL_SEAT_REQ_GET_KEYBOARD);
            gk.u32(kid);
            sock.send(&gk.finish()?, &[])?;
            keyboard_id = Some(kid);

            if let Some((dm_name, dm_ver)) = data_mgr {
                let dmid = alloc(&mut next_id);
                bind(&sock, registry_id, dm_name, wl::IFACE_DATA_MGR, dm_ver, dmid)?;
                let ddid = alloc(&mut next_id);
                let mut gdd = wl::MsgWriter::new(dmid, wl::WL_DATA_MGR_REQ_GET_DEVICE);
                gdd.u32(ddid).u32(seat_id);
                sock.send(&gdd.finish()?, &[])?;
                data_mgr_id = Some(dmid);
                data_dev_id = Some(ddid);
            }
        }

        Ok(Self {
            sock,
            next_id,
            compositor_id,
            shm_id,
            dmabuf_id,
            xdg_wm_base_id,
            surface_id,
            cursor_surface_id,
            xdg_surface_id,
            xdg_toplevel_id,
            pointer_id,
            keyboard_id,
            data_mgr_id,
            data_dev_id,
            ptr_constraints_id,
            rel_ptr_mgr_id,
            locked_ptr_id: None,
            rel_ptr_id: None,
            current_buffer_id: None,
            cursor_buffer_id: None,
            enter_serial: 0,
            width: config.width,
            height: config.height,
            frame_clock: HexTkFrameClock::default(),
            pointer_lock: HexTkPointerLock::default(),
            dnd: HexTkDndController::default(),
            pending_drops: Vec::new(),
            events: VecDeque::new(),
        })
    }

    pub fn raw_fd(&self) -> RawFd {
        self.sock.raw_fd()
    }

    pub fn drop_read_fds(&self) -> Vec<RawFd> {
        self.pending_drops.iter().map(|d| d.fd.as_raw_fd()).collect()
    }

    pub fn pop_event(&mut self) -> Option<HexTkEvent> {
        self.events.pop_front()
    }

    /// Zero-copy DMA-BUF import via `zwp_linux_dmabuf_v1::create_immed`.
    pub fn attach_dmabuf(&mut self, meta: &vw::ScanoutDmabufPayload, fds: &[OwnedFd]) -> Result<()> {
        let Some(dmabuf_id) = self.dmabuf_id else {
            return Ok(());
        };
        let params_id = alloc(&mut self.next_id);
        let mut cp = wl::MsgWriter::new(dmabuf_id, wl::DMABUF_REQ_CREATE_PARAMS);
        cp.u32(params_id);
        self.sock.send(&cp.finish()?, &[])?;

        let mod_hi = (meta.modifier >> 32) as u32;
        let mod_lo = (meta.modifier & 0xffff_ffff) as u32;
        for (i, fd) in fds.iter().enumerate() {
            let mut add = wl::MsgWriter::new(params_id, wl::DMABUF_PARAMS_REQ_ADD);
            add.u32(i as u32)
                .u32(meta.offsets[i])
                .u32(meta.strides[i])
                .u32(mod_hi)
                .u32(mod_lo);
            self.sock.send(&add.finish()?, &[fd.as_raw_fd()])?;
        }

        let buf_id = alloc(&mut self.next_id);
        let flags = if meta.y0_top == 0 { 1u32 } else { 0u32 }; // ZWP_LINUX_BUFFER_PARAMS_V1_FLAGS_Y_INVERT
        let mut ci = wl::MsgWriter::new(params_id, wl::DMABUF_PARAMS_REQ_CREATE_IMMED);
        ci.u32(buf_id)
            .i32(meta.width as i32)
            .i32(meta.height as i32)
            .u32(meta.fourcc)
            .u32(flags);
        self.sock.send(&ci.finish()?, &[])?;
        self.sock.send(&wl::MsgWriter::new(params_id, wl::DMABUF_PARAMS_REQ_DESTROY).finish()?, &[])?;

        self.replace_scanout_buffer(Some(buf_id), meta.width, meta.height)
    }

    /// Zero-copy `memfd` SHM import via `wl_shm::create_pool`.
    pub fn attach_shm(&mut self, meta: &vw::ScanoutShmPayload, fd: &OwnedFd) -> Result<()> {
        let Some(shm_id) = self.shm_id else {
            return Ok(());
        };
        let pool_id = alloc(&mut self.next_id);
        let mut pool = wl::MsgWriter::new(shm_id, wl::WL_SHM_REQ_CREATE_POOL);
        pool.u32(pool_id).i32(meta.size as i32);
        self.sock.send(&pool.finish()?, &[fd.as_raw_fd()])?;

        let buf_id = alloc(&mut self.next_id);
        let mut cb = wl::MsgWriter::new(pool_id, wl::WL_SHM_POOL_REQ_CREATE_BUFFER);
        cb.u32(buf_id)
            .i32(0)
            .i32(meta.width as i32)
            .i32(meta.height as i32)
            .i32(meta.stride as i32)
            .u32(1); // WL_SHM_FORMAT_XRGB8888
        self.sock.send(&cb.finish()?, &[])?;
        self.sock.send(&wl::MsgWriter::new(pool_id, wl::WL_SHM_POOL_REQ_DESTROY).finish()?, &[])?;

        self.replace_scanout_buffer(Some(buf_id), meta.width, meta.height)
    }

    pub fn disable_scanout(&mut self) -> Result<()> {
        self.replace_scanout_buffer(None, self.width, self.height)
    }

    fn replace_scanout_buffer(&mut self, new_buf: Option<u32>, w: u32, h: u32) -> Result<()> {
        if let Some(old) = self.current_buffer_id.take() {
            let _ = self.sock.send(&wl::MsgWriter::new(old, wl::WL_BUFFER_REQ_DESTROY).finish()?, &[]);
        }
        self.current_buffer_id = new_buf;
        if w > 0 && h > 0 {
            self.width = w;
            self.height = h;
        }
        let mut attach = wl::MsgWriter::new(self.surface_id, wl::WL_SURFACE_REQ_ATTACH);
        attach.u32(new_buf.unwrap_or(0)).i32(0).i32(0);
        self.sock.send(&attach.finish()?, &[])?;
        Ok(())
    }

    /// Commit damage and request a Wayland `wl_surface.frame` callback tied to `serial`.
    pub fn present_frame(&mut self, upd: &vw::FrameUpdatePayload) -> Result<()> {
        let mut dmg = wl::MsgWriter::new(self.surface_id, wl::WL_SURFACE_REQ_DAMAGE_BUFFER);
        dmg.i32(upd.x as i32)
            .i32(upd.y as i32)
            .i32(upd.w.max(1) as i32)
            .i32(upd.h.max(1) as i32);
        self.sock.send(&dmg.finish()?, &[])?;

        let cb_id = alloc(&mut self.next_id);
        let mut frame = wl::MsgWriter::new(self.surface_id, wl::WL_SURFACE_REQ_FRAME);
        frame.u32(cb_id);
        self.sock.send(&frame.finish()?, &[])?;
        self.frame_clock.register(cb_id, upd.serial);

        self.sock.send(&wl::MsgWriter::new(self.surface_id, wl::WL_SURFACE_REQ_COMMIT).finish()?, &[])?;
        Ok(())
    }

    /// Update hardware/ARGB cursor plane attached to `wl_pointer.set_cursor`.
    pub fn set_cursor_image(&mut self, meta: &vw::CursorImagePayload, fd: Option<&OwnedFd>) -> Result<()> {
        let Some(pointer_id) = self.pointer_id else {
            return Ok(());
        };
        if let Some(old) = self.cursor_buffer_id.take() {
            let _ = self.sock.send(&wl::MsgWriter::new(old, wl::WL_BUFFER_REQ_DESTROY).finish()?, &[]);
        }
        if meta.visible == 0 || meta.width == 0 || meta.height == 0 {
            let mut sc = wl::MsgWriter::new(pointer_id, wl::WL_POINTER_REQ_SET_CURSOR);
            sc.u32(self.enter_serial).u32(0).i32(0).i32(0);
            self.sock.send(&sc.finish()?, &[])?;
            return Ok(());
        }
        let Some(fd) = fd else {
            return Ok(());
        };
        let buf_id = if meta.is_dmabuf != 0 {
            let Some(dmabuf_id) = self.dmabuf_id else { return Ok(()) };
            let params_id = alloc(&mut self.next_id);
            let mut cp = wl::MsgWriter::new(dmabuf_id, wl::DMABUF_REQ_CREATE_PARAMS);
            cp.u32(params_id);
            self.sock.send(&cp.finish()?, &[])?;
            let mut add = wl::MsgWriter::new(params_id, wl::DMABUF_PARAMS_REQ_ADD);
            add.u32(0).u32(0).u32(meta.stride)
                .u32((meta.modifier >> 32) as u32)
                .u32((meta.modifier & 0xffff_ffff) as u32);
            self.sock.send(&add.finish()?, &[fd.as_raw_fd()])?;
            let bid = alloc(&mut self.next_id);
            let mut ci = wl::MsgWriter::new(params_id, wl::DMABUF_PARAMS_REQ_CREATE_IMMED);
            ci.u32(bid).i32(meta.width as i32).i32(meta.height as i32).u32(meta.format).u32(0);
            self.sock.send(&ci.finish()?, &[])?;
            self.sock.send(&wl::MsgWriter::new(params_id, wl::DMABUF_PARAMS_REQ_DESTROY).finish()?, &[])?;
            bid
        } else {
            let Some(shm_id) = self.shm_id else { return Ok(()) };
            let pool_id = alloc(&mut self.next_id);
            let size = (meta.stride * meta.height) as i32;
            let mut pool = wl::MsgWriter::new(shm_id, wl::WL_SHM_REQ_CREATE_POOL);
            pool.u32(pool_id).i32(size);
            self.sock.send(&pool.finish()?, &[fd.as_raw_fd()])?;
            let bid = alloc(&mut self.next_id);
            let mut cb = wl::MsgWriter::new(pool_id, wl::WL_SHM_POOL_REQ_CREATE_BUFFER);
            cb.u32(bid).i32(0).i32(meta.width as i32).i32(meta.height as i32).i32(meta.stride as i32).u32(0); // ARGB8888
            self.sock.send(&cb.finish()?, &[])?;
            self.sock.send(&wl::MsgWriter::new(pool_id, wl::WL_SHM_POOL_REQ_DESTROY).finish()?, &[])?;
            bid
        };
        self.cursor_buffer_id = Some(buf_id);
        let mut att = wl::MsgWriter::new(self.cursor_surface_id, wl::WL_SURFACE_REQ_ATTACH);
        att.u32(buf_id).i32(0).i32(0);
        self.sock.send(&att.finish()?, &[])?;
        let mut dmg = wl::MsgWriter::new(self.cursor_surface_id, wl::WL_SURFACE_REQ_DAMAGE);
        dmg.i32(0).i32(0).i32(meta.width as i32).i32(meta.height as i32);
        self.sock.send(&dmg.finish()?, &[])?;
        self.sock.send(&wl::MsgWriter::new(self.cursor_surface_id, wl::WL_SURFACE_REQ_COMMIT).finish()?, &[])?;
        let mut sc = wl::MsgWriter::new(pointer_id, wl::WL_POINTER_REQ_SET_CURSOR);
        sc.u32(self.enter_serial)
            .u32(self.cursor_surface_id)
            .i32(meta.hot_x as i32)
            .i32(meta.hot_y as i32);
        self.sock.send(&sc.finish()?, &[])?;
        Ok(())
    }

    /// Lock pointer via `zwp_pointer_constraints_v1` + `zwp_relative_pointer_manager_v1`.
    pub fn lock_pointer(&mut self) -> Result<bool> {
        let (Some(pc), Some(rm), Some(ptr)) =
            (self.ptr_constraints_id, self.rel_ptr_mgr_id, self.pointer_id)
        else {
            return Ok(false);
        };
        if self.locked_ptr_id.is_some() {
            return Ok(true);
        }
        let lock_id = alloc(&mut self.next_id);
        let mut lp = wl::MsgWriter::new(pc, wl::PTR_CONSTRAINTS_REQ_LOCK_POINTER);
        lp.u32(lock_id).u32(self.surface_id).u32(ptr).u32(0).u32(2); // persistent
        self.sock.send(&lp.finish()?, &[])?;
        let rel_id = alloc(&mut self.next_id);
        let mut rp = wl::MsgWriter::new(rm, wl::REL_PTR_MGR_REQ_GET_RELATIVE);
        rp.u32(rel_id).u32(ptr);
        self.sock.send(&rp.finish()?, &[])?;
        self.locked_ptr_id = Some(lock_id);
        self.rel_ptr_id = Some(rel_id);
        Ok(true)
    }

    pub fn unlock_pointer(&mut self) -> Result<()> {
        if let Some(id) = self.rel_ptr_id.take() {
            self.sock.send(&wl::MsgWriter::new(id, wl::REL_PTR_REQ_DESTROY).finish()?, &[])?;
        }
        if let Some(id) = self.locked_ptr_id.take() {
            self.sock.send(&wl::MsgWriter::new(id, wl::LOCKED_PTR_REQ_DESTROY).finish()?, &[])?;
        }
        self.pointer_lock.set_locked(false);
        Ok(())
    }

    /// Begin an outgoing Guest -> Host Wayland DnD operation for staged local paths.
    pub fn start_outgoing_drag(&mut self, paths: Vec<String>) -> Result<bool> {
        let (Some(dm), Some(dd), Some(serial)) =
            (self.data_mgr_id, self.data_dev_id, self.dnd.press_serial.take())
        else {
            return Ok(false);
        };
        if paths.is_empty() {
            return Ok(false);
        }
        let src_id = alloc(&mut self.next_id);
        let mut cs = wl::MsgWriter::new(dm, wl::WL_DATA_MGR_REQ_CREATE_SOURCE);
        cs.u32(src_id);
        self.sock.send(&cs.finish()?, &[])?;
        for mime in [MIME_GNOME_FILES, MIME_URI_LIST] {
            let mut of = wl::MsgWriter::new(src_id, wl::WL_DATA_SRC_REQ_OFFER);
            of.string(mime);
            self.sock.send(&of.finish()?, &[])?;
        }
        let mut act = wl::MsgWriter::new(src_id, wl::WL_DATA_SRC_REQ_SET_ACTIONS);
        act.u32(wl::DND_ACTION_COPY);
        self.sock.send(&act.finish()?, &[])?;
        let mut sd = wl::MsgWriter::new(dd, wl::WL_DATA_DEV_REQ_START_DRAG);
        sd.u32(src_id).u32(self.surface_id).u32(0).u32(serial);
        self.sock.send(&sd.finish()?, &[])?;
        self.dnd.active_sources.insert(src_id, paths);
        self.events.push_back(HexTkEvent::DragState {
            armed: false,
            drop_x: 0,
            drop_y: 0,
            paths: Vec::new(),
        });
        Ok(true)
    }

    pub fn dispatch_wayland(&mut self) -> Result<bool> {
        if !self.sock.read_available()? {
            return Ok(false);
        }
        while let Some(msg) = self.sock.next_message()? {
            self.handle_msg(msg)?;
        }
        Ok(true)
    }

    pub fn poll_drop_pipe(&mut self) -> Result<()> {
        if self.pending_drops.is_empty() {
            return Ok(());
        }
        let mut tmp = [0u8; 4096];
        let mut i = 0;
        while i < self.pending_drops.len() {
            let mut done = false;
            let mut failed = false;
            {
                let drop_read = &mut self.pending_drops[i];
                loop {
                    let n = unsafe {
                        libc::read(
                            drop_read.fd.as_raw_fd(),
                            tmp.as_mut_ptr() as *mut libc::c_void,
                            tmp.len(),
                        )
                    };
                    if n > 0 {
                        let n = n as usize;
                        if drop_read.buf.len() + n > DND_READ_LIMIT {
                            failed = true;
                            done = true;
                            break;
                        }
                        drop_read.buf.extend_from_slice(&tmp[..n]);
                    } else if n == 0 {
                        done = true;
                        break;
                    } else {
                        let err = io::Error::last_os_error();
                        if err.kind() == io::ErrorKind::WouldBlock {
                            if Instant::now() >= drop_read.deadline {
                                failed = true;
                                done = true;
                            }
                            break;
                        } else if err.kind() != io::ErrorKind::Interrupted {
                            failed = true;
                            done = true;
                            break;
                        }
                    }
                }
            }
            if !done {
                i += 1;
                continue;
            }
            let finished = self.pending_drops.remove(i);
            let paths = if failed {
                Vec::new()
            } else {
                HexTkDndController::decode_drop_bytes(&finished.buf, finished.gnome_files)
            };
            let _ = self.sock.send(
                &wl::MsgWriter::new(finished.offer_id, wl::WL_DATA_OFFER_REQ_FINISH).finish()?,
                &[],
            );
            let _ = self.sock.send(
                &wl::MsgWriter::new(finished.offer_id, wl::WL_DATA_OFFER_REQ_DESTROY).finish()?,
                &[],
            );
            self.dnd.offers.remove(&finished.offer_id);
            if !paths.is_empty() {
                self.events.push_back(HexTkEvent::DragState {
                    armed: self.dnd.armed(),
                    drop_x: finished.drop_x,
                    drop_y: finished.drop_y,
                    paths,
                });
            }
        }
        Ok(())
    }

    fn handle_msg(&mut self, msg: wl::WlMsg) -> Result<()> {
        if msg.object_id == wl::WL_DISPLAY_ID {
            if msg.opcode == wl::WL_DISPLAY_EVT_ERROR {
                bail!("Wayland compositor reported protocol error");
            }
            return Ok(());
        }
        if let Some(serial) = self.frame_clock.complete(msg.object_id) {
            if msg.opcode == wl::WL_CALLBACK_EVT_DONE {
                self.events.push_back(HexTkEvent::FrameDone { serial });
            }
            return Ok(());
        }
        if msg.object_id == self.xdg_wm_base_id && msg.opcode == wl::XDG_WM_BASE_EVT_PING {
            let serial = wl::MsgReader::new(&msg.payload).u32()?;
            let mut pong = wl::MsgWriter::new(self.xdg_wm_base_id, wl::XDG_WM_BASE_REQ_PONG);
            pong.u32(serial);
            self.sock.send(&pong.finish()?, &[])?;
            return Ok(());
        }
        if msg.object_id == self.xdg_surface_id && msg.opcode == wl::XDG_SURFACE_EVT_CONFIGURE {
            let serial = wl::MsgReader::new(&msg.payload).u32()?;
            let mut ack = wl::MsgWriter::new(self.xdg_surface_id, wl::XDG_SURFACE_REQ_ACK_CONFIGURE);
            ack.u32(serial);
            self.sock.send(&ack.finish()?, &[])?;
            return Ok(());
        }
        if msg.object_id == self.xdg_toplevel_id {
            match msg.opcode {
                wl::XDG_TOPLEVEL_EVT_CONFIGURE => {
                    let mut r = wl::MsgReader::new(&msg.payload);
                    let w = r.i32()?.max(0) as u32;
                    let h = r.i32()?.max(0) as u32;
                    if w > 0 && h > 0 && (w != self.width || h != self.height) {
                        self.width = w;
                        self.height = h;
                        self.events.push_back(HexTkEvent::Resize { width: w, height: h });
                    }
                }
                wl::XDG_TOPLEVEL_EVT_CLOSE => self.events.push_back(HexTkEvent::CloseRequested),
                _ => {}
            }
            return Ok(());
        }
        if Some(msg.object_id) == self.pointer_id {
            self.handle_pointer(msg.opcode, &msg.payload)?;
            return Ok(());
        }
        if Some(msg.object_id) == self.keyboard_id && msg.opcode == wl::WL_KEYBOARD_EVT_KEY {
            let mut r = wl::MsgReader::new(&msg.payload);
            let _serial = r.u32()?;
            let _time = r.u32()?;
            let key = r.u32()?;
            let state = r.u32()?;
            self.events.push_back(HexTkEvent::Key { linux_keycode: key, down: state != 0 });
            return Ok(());
        }
        if Some(msg.object_id) == self.locked_ptr_id {
            self.pointer_lock.set_locked(msg.opcode == wl::LOCKED_PTR_EVT_LOCKED);
            return Ok(());
        }
        if Some(msg.object_id) == self.rel_ptr_id && msg.opcode == wl::REL_PTR_EVT_RELATIVE_MOTION {
            let mut r = wl::MsgReader::new(&msg.payload);
            let _hi = r.u32()?;
            let _lo = r.u32()?;
            let dx = r.fixed()?;
            let dy = r.fixed()?;
            if let Some((ix, iy)) = self.pointer_lock.accumulate(dx, dy) {
                self.events.push_back(HexTkEvent::PointerRel { dx: ix, dy: iy });
            }
            return Ok(());
        }
        if Some(msg.object_id) == self.data_dev_id {
            self.handle_data_device(msg.opcode, &msg.payload)?;
            return Ok(());
        }
        if let Some(mimes) = self.dnd.offers.get_mut(&msg.object_id) {
            if msg.opcode == wl::WL_DATA_OFFER_EVT_OFFER {
                mimes.push(wl::MsgReader::new(&msg.payload).string()?);
            }
            return Ok(());
        }
        if self.dnd.active_sources.contains_key(&msg.object_id) {
            match msg.opcode {
                wl::WL_DATA_SRC_EVT_SEND => {
                    let mime = wl::MsgReader::new(&msg.payload).string()?;
                    if let Some(fd) = self.sock.pop_fd() {
                        if let Some(paths) = self.dnd.active_sources.get(&msg.object_id).cloned() {
                            spawn_drag_send(paths, mime, fd);
                        }
                    }
                }
                wl::WL_DATA_SRC_EVT_CANCELLED | wl::WL_DATA_SRC_EVT_DND_FINISHED => {
                    self.dnd.active_sources.remove(&msg.object_id);
                    let _ = self.sock.send(
                        &wl::MsgWriter::new(msg.object_id, wl::WL_DATA_SRC_REQ_DESTROY).finish()?,
                        &[],
                    );
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn handle_pointer(&mut self, opcode: u16, payload: &[u8]) -> Result<()> {
        let mut r = wl::MsgReader::new(payload);
        match opcode {
            wl::WL_POINTER_EVT_ENTER => {
                self.enter_serial = r.u32()?;
                let _surface = r.u32()?;
                let x = r.fixed()?;
                let y = r.fixed()?;
                self.events.push_back(HexTkEvent::PointerAbs {
                    x: normalize_pointer_abs(x, self.width),
                    y: normalize_pointer_abs(y, self.height),
                });
            }
            wl::WL_POINTER_EVT_MOTION => {
                let _time = r.u32()?;
                let x = r.fixed()?;
                let y = r.fixed()?;
                if !self.pointer_lock.locked {
                    self.events.push_back(HexTkEvent::PointerAbs {
                        x: normalize_pointer_abs(x, self.width),
                        y: normalize_pointer_abs(y, self.height),
                    });
                }
            }
            wl::WL_POINTER_EVT_BUTTON => {
                let serial = r.u32()?;
                let _time = r.u32()?;
                let button = r.u32()?;
                let state = r.u32()?;
                let down = state != 0;
                if button == 0x110 {
                    let prev = self.dnd.armed();
                    self.dnd.press_serial = down.then_some(serial);
                    let now = self.dnd.armed();
                    if prev != now {
                        self.events.push_back(HexTkEvent::DragState {
                            armed: now,
                            drop_x: 0,
                            drop_y: 0,
                            paths: Vec::new(),
                        });
                    }
                }
                if let Some(mapped) = map_linux_button(button) {
                    self.events.push_back(HexTkEvent::PointerBtn { button: mapped, down });
                }
            }
            wl::WL_POINTER_EVT_AXIS => {
                let _time = r.u32()?;
                let axis = r.u32()?;
                let val = r.fixed()?;
                let delta = if val > 0.0 { 1 } else if val < 0.0 { -1 } else { 0 };
                if delta != 0 {
                    self.events.push_back(HexTkEvent::PointerWheel { axis, delta });
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_data_device(&mut self, opcode: u16, payload: &[u8]) -> Result<()> {
        let mut r = wl::MsgReader::new(payload);
        match opcode {
            wl::WL_DATA_DEV_EVT_DATA_OFFER => {
                let id = r.u32()?;
                self.dnd.offers.insert(id, Vec::new());
            }
            wl::WL_DATA_DEV_EVT_ENTER => {
                let serial = r.u32()?;
                let _surface = r.u32()?;
                let x = r.fixed()?;
                let y = r.fixed()?;
                let offer_id = r.u32()?;
                self.dnd.active_offer = (offer_id != 0).then_some(offer_id);
                self.dnd.drop_x = HexTkDndController::normalize_coord(x, self.width);
                self.dnd.drop_y = HexTkDndController::normalize_coord(y, self.height);
                if offer_id != 0 {
                    if let Some((mime, _)) = self.dnd.best_drop_mime(offer_id) {
                        let mut acc = wl::MsgWriter::new(offer_id, wl::WL_DATA_OFFER_REQ_ACCEPT);
                        acc.u32(serial).string(mime);
                        self.sock.send(&acc.finish()?, &[])?;
                        let mut act = wl::MsgWriter::new(offer_id, wl::WL_DATA_OFFER_REQ_SET_ACTIONS);
                        act.u32(wl::DND_ACTION_COPY | wl::DND_ACTION_MOVE)
                            .u32(wl::DND_ACTION_COPY);
                        self.sock.send(&act.finish()?, &[])?;
                    }
                }
            }
            wl::WL_DATA_DEV_EVT_MOTION => {
                let _time = r.u32()?;
                let x = r.fixed()?;
                let y = r.fixed()?;
                self.dnd.drop_x = HexTkDndController::normalize_coord(x, self.width);
                self.dnd.drop_y = HexTkDndController::normalize_coord(y, self.height);
            }
            wl::WL_DATA_DEV_EVT_LEAVE => {
                if let Some(offer_id) = self.dnd.active_offer.take() {
                    if !self.pending_drops.iter().any(|p| p.offer_id == offer_id) {
                        self.dnd.offers.remove(&offer_id);
                        let _ = self.sock.send(
                            &wl::MsgWriter::new(offer_id, wl::WL_DATA_OFFER_REQ_DESTROY).finish()?,
                            &[],
                        );
                    }
                }
            }
            wl::WL_DATA_DEV_EVT_DROP => {
                if let Some(offer_id) = self.dnd.active_offer.take() {
                    if let Some((mime, gnome_files)) = self.dnd.best_drop_mime(offer_id) {
                        let (read_fd, write_fd) = wl::make_pipe()?;
                        let mut rx = wl::MsgWriter::new(offer_id, wl::WL_DATA_OFFER_REQ_RECEIVE);
                        rx.string(mime);
                        self.sock.send(&rx.finish()?, &[write_fd.as_raw_fd()])?;
                        drop(write_fd);
                        self.pending_drops.push(PendingDropRead {
                            offer_id,
                            gnome_files,
                            drop_x: self.dnd.drop_x,
                            drop_y: self.dnd.drop_y,
                            fd: read_fd,
                            buf: Vec::new(),
                            deadline: Instant::now() + DND_READ_TIMEOUT,
                        });
                    }
                }
            }
            wl::WL_DATA_DEV_EVT_SELECTION => {
                let offer_id = r.u32()?;
                if offer_id != 0 {
                    // Clipboard is owned by manager-core DataControl; retire unused wl_data_offer.
                    self.dnd.offers.remove(&offer_id);
                    let _ = self.sock.send(
                        &wl::MsgWriter::new(offer_id, wl::WL_DATA_OFFER_REQ_DESTROY).finish()?,
                        &[],
                    );
                }
            }
            _ => {}
        }
        Ok(())
    }
}

fn spawn_drag_send(paths: Vec<String>, mime: String, fd: OwnedFd) {
    thread::spawn(move || {
        let Some(payload) = HexTkDndController::format_export_payload(&paths, &mime) else {
            return;
        };
        let mut file = std::fs::File::from(fd);
        let _ = file.write_all(&payload);
    });
}

fn alloc(next: &mut u32) -> u32 {
    let id = *next;
    *next = next.wrapping_add(1).max(2);
    id
}

fn bind(
    sock: &wl::WaylandSocket,
    reg_id: u32,
    name: u32,
    iface: &str,
    ver: u32,
    new_id: u32,
) -> Result<()> {
    let mut w = wl::MsgWriter::new(reg_id, wl::WL_REGISTRY_REQ_BIND);
    w.u32(name).string(iface).u32(ver).u32(new_id);
    sock.send(&w.finish()?, &[])
}

fn poll_readable(fd: RawFd, timeout_ms: i32) {
    let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
    let _ = unsafe { libc::poll(&mut pfd, 1, timeout_ms) };
}

impl Drop for HexTkWaylandWindow {
    fn drop(&mut self) {
        let _ = self.unlock_pointer();
        if let Some(id) = self.current_buffer_id.take() {
            let _ = self.sock.send(&wl::MsgWriter::new(id, wl::WL_BUFFER_REQ_DESTROY).finish().unwrap_or_default(), &[]);
        }
        if let Some(id) = self.cursor_buffer_id.take() {
            let _ = self.sock.send(&wl::MsgWriter::new(id, wl::WL_BUFFER_REQ_DESTROY).finish().unwrap_or_default(), &[]);
        }
        let _ = self.sock.send(&wl::MsgWriter::new(self.cursor_surface_id, wl::WL_SURFACE_REQ_DESTROY).finish().unwrap_or_default(), &[]);
        let _ = self.sock.send(&wl::MsgWriter::new(self.surface_id, wl::WL_SURFACE_REQ_DESTROY).finish().unwrap_or_default(), &[]);
        let _ = self.compositor_id;
    }
}
