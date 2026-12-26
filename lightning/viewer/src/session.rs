//! Module: lightning.viewer.session
//! Purpose: Non-blocking poll loop bridging QEMU ViewerClient <-> HexTkWaylandWindow with live reconnect.
//! Created: 2026-12-24
//! Architecture: Completely decouples Wayland presentation and DnD from QEMU's BQL and aio-context.

use crate::{
    hextk_surface::{HexTkEvent, HexTkSurfaceConfig},
    ipc::{ServerEvent, ViewerClient},
    wayland_client::HexTkWaylandWindow,
};
use anyhow::Result;
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::Duration,
};

const POLL_MS: i32 = 100;
const RECONNECT_DELAY: Duration = Duration::from_millis(250);

/// Run a single connected QEMU <-> Wayland viewer session until either peer closes or `running` flips false.
pub fn run_session(
    client: &mut ViewerClient,
    window: &mut HexTkWaylandWindow,
    running: &AtomicBool,
) -> Result<bool> {
    while running.load(Ordering::Acquire) {
        let mut pfds = vec![
            libc::pollfd { fd: client.raw_fd(), events: libc::POLLIN, revents: 0 },
            libc::pollfd { fd: window.raw_fd(), events: libc::POLLIN, revents: 0 },
        ];
        for drop_fd in window.drop_read_fds() {
            pfds.push(libc::pollfd { fd: drop_fd, events: libc::POLLIN, revents: 0 });
        }
        let _ = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, POLL_MS) };

        if pfds[0].revents != 0 {
            if !client.read_available()? {
                return Ok(true); // QEMU socket disconnected (eligible for reconnect)
            }
            while let Some(ev) = client.next_event()? {
                handle_qemu_event(ev, window)?;
            }
        }
        if pfds[1].revents != 0 && !window.dispatch_wayland()? {
            return Ok(false); // Wayland compositor closed
        }
        window.poll_drop_pipe()?;

        while let Some(ev) = window.pop_event() {
            match ev {
                HexTkEvent::CloseRequested => return Ok(false),
                HexTkEvent::FrameDone { serial } => client.send_frame_done(serial, true)?,
                HexTkEvent::Resize { width, height } => client.send_resize_hint(width, height, 60_000)?,
                HexTkEvent::Key { linux_keycode, down } => client.send_key(linux_keycode, down)?,
                HexTkEvent::PointerAbs { x, y } => client.send_pointer_abs(x, y)?,
                HexTkEvent::PointerRel { dx, dy } => client.send_pointer_rel(dx, dy)?,
                HexTkEvent::PointerBtn { button, down } => client.send_pointer_btn(button, down)?,
                HexTkEvent::PointerWheel { axis, delta } => client.send_pointer_wheel(axis, delta)?,
                HexTkEvent::DragState { armed, drop_x, drop_y, paths } => {
                    client.send_drag_state(armed, drop_x, drop_y, &paths)?;
                }
            }
        }
    }
    Ok(false)
}

fn handle_qemu_event(ev: ServerEvent, window: &mut HexTkWaylandWindow) -> Result<()> {
    match ev {
        ServerEvent::Hello(_) => {}
        ServerEvent::ScanoutDmabuf { meta, fds } => window.attach_dmabuf(&meta, &fds)?,
        ServerEvent::ScanoutShm { meta, fd } => window.attach_shm(&meta, &fd)?,
        ServerEvent::ScanoutDisable => window.disable_scanout()?,
        ServerEvent::FrameUpdate(upd) => window.present_frame(&upd)?,
        ServerEvent::CursorImage { meta, fd } => window.set_cursor_image(&meta, fd.as_ref())?,
        ServerEvent::CursorPos(_) => {}
        ServerEvent::DragOffer(paths) => {
            let _ = window.start_outgoing_drag(paths)?;
        }
    }
    Ok(())
}

/// Connect to the host Wayland compositor and keep connecting/reconnecting to QEMU's viewer socket.
pub fn run_reconnecting(
    socket_path: &Path,
    config: HexTkSurfaceConfig,
    reconnect: bool,
    running: Arc<AtomicBool>,
) -> Result<()> {
    let mut window = HexTkWaylandWindow::connect_env(config)?;
    while running.load(Ordering::Acquire) {
        match ViewerClient::connect(socket_path) {
            Ok(mut client) => {
                let should_retry = run_session(&mut client, &mut window, &running)?;
                if !should_retry || !reconnect {
                    break;
                }
            }
            Err(_) if reconnect => {
                if !window.dispatch_wayland()? {
                    break;
                }
                while let Some(ev) = window.pop_event() {
                    if ev == HexTkEvent::CloseRequested {
                        return Ok(());
                    }
                }
                thread::sleep(RECONNECT_DELAY);
            }
            Err(err) => return Err(err),
        }
    }
    Ok(())
}
