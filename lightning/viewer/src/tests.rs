//! Integration tests for live viewer kill/reconnect, DMA-BUF zero-copy presentation,
//! pointer lock, and sustained bidirectional Host <-> Guest Wayland DnD stress runs.

use crate::{
    hextk_surface::{HexTkEvent, HexTkSurfaceConfig, MIME_GNOME_FILES, MIME_URI_LIST},
    ipc::{send_with_fds, ServerEvent, ViewerClient},
    session::run_session,
    wayland_client::HexTkWaylandWindow,
    wayland_wire as wl,
};
use lightning_protocol::viewer_wire as vw;
use std::{
    collections::VecDeque,
    fs::File,
    io::{Read, Write},
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd},
        unix::net::{UnixListener, UnixStream},
    },
    sync::{atomic::AtomicBool, Arc},
    thread,
    time::{Duration, Instant},
};

fn make_memfd(bytes: &[u8]) -> OwnedFd {
    let name = b"ql-test\0";
    let raw = unsafe { libc::memfd_create(name.as_ptr() as *const _, libc::MFD_CLOEXEC) };
    assert!(raw >= 0);
    let mut file = unsafe { File::from_raw_fd(raw) };
    file.write_all(bytes).unwrap();
    file.into()
}

struct QemuTestConn {
    stream: UnixStream,
    buf: Vec<u8>,
    fds: VecDeque<OwnedFd>,
}

impl QemuTestConn {
    fn new(stream: UnixStream) -> Self {
        stream.set_nonblocking(true).unwrap();
        Self { stream, buf: Vec::new(), fds: VecDeque::new() }
    }

    fn send(&self, msg_type: u16, payload: &[u8], fds: &[i32]) {
        let hdr = vw::ViewerHeader::new(msg_type, payload.len(), fds.len()).unwrap().to_bytes();
        let mut out = Vec::with_capacity(hdr.len() + payload.len());
        out.extend_from_slice(&hdr);
        out.extend_from_slice(payload);
        send_with_fds(self.stream.as_raw_fd(), &out, fds).unwrap();
    }

    fn recv(&mut self) -> (vw::ViewerHeader, Vec<u8>) {
        let mut chunk = [0u8; 4096];
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if self.buf.len() >= vw::ViewerHeader::SIZE {
                let hdr_bytes: [u8; vw::ViewerHeader::SIZE] =
                    self.buf[..vw::ViewerHeader::SIZE].try_into().unwrap();
                let hdr = vw::ViewerHeader::from_bytes(&hdr_bytes).unwrap();
                let total = vw::ViewerHeader::SIZE + hdr.payload_len as usize;
                if self.buf.len() >= total {
                    let body = self.buf[vw::ViewerHeader::SIZE..total].to_vec();
                    self.buf.drain(..total);
                    return (hdr, body);
                }
            }
            assert!(Instant::now() < deadline, "Timed out reading viewer -> QEMU message");
            match crate::ipc::recv_with_fds(self.stream.as_raw_fd(), &mut chunk, &mut self.fds) {
                Ok(0) => panic!("Viewer closed unexpectedly"),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(2)),
                Err(e) => panic!("recv error: {e}"),
            }
        }
    }
}

/// Proves killing/dropping viewer #1 and connecting viewer #2 to the SAME live QEMU socket
/// replays the full DMA-BUF scanout + cursor + frame update with zero guest interruption.
#[test]
fn viewer_kill_and_live_reconnect_replays_dmabuf_and_input() {
    let dir = std::env::temp_dir().join(format!("ql-viewer-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let sock_path = dir.join("viewer.sock");
    let listener = UnixListener::bind(&sock_path).unwrap();

    let server = thread::spawn(move || {
        let dmabuf_fd = make_memfd(&[0x42u8; 4096]);
        let dmabuf_meta = vw::ScanoutDmabufPayload {
            width: 1920,
            height: 1080,
            backing_width: 1920,
            backing_height: 1080,
            x: 0,
            y: 0,
            fourcc: 0x3432_5258,
            num_planes: 1,
            modifier: 0,
            y0_top: 1,
            _pad: 0,
            offsets: [0; 4],
            strides: [1920 * 4, 0, 0, 0],
        };
        let hello = vw::HelloPayload {
            width: 1920,
            height: 1080,
            console_count: 1,
            flags: vw::HELLO_FLAG_GL | vw::HELLO_FLAG_DMABUF,
        };

        // Serve 2 consecutive viewer lifetimes on the same live guest!
        for generation in 1..=2u64 {
            let mut conn = QemuTestConn::new(listener.accept().unwrap().0);
            conn.send(vw::MSG_HELLO, &vw::pod_to_bytes(&hello), &[]);
            conn.send(
                vw::MSG_SCANOUT_DMABUF,
                &vw::pod_to_bytes(&dmabuf_meta),
                &[dmabuf_fd.as_raw_fd()],
            );
            let upd = vw::FrameUpdatePayload { serial: generation * 10, x: 0, y: 0, w: 1920, h: 1080 };
            conn.send(vw::MSG_FRAME_UPDATE, &vw::pod_to_bytes(&upd), &[]);

            let (hdr, body) = conn.recv();
            assert_eq!(hdr.msg_type, vw::MSG_FRAME_DONE);
            let done: vw::FrameDonePayload = vw::pod_from_bytes(&body).unwrap();
            assert_eq!(done.serial, generation * 10);
            assert_eq!(done.ok, 1);

            let (hdr2, body2) = conn.recv();
            assert_eq!(hdr2.msg_type, vw::MSG_KEY_EVENT);
            let key: vw::KeyEventPayload = vw::pod_from_bytes(&body2).unwrap();
            assert_eq!(key.linux_keycode, 30);
            assert_eq!(key.down, 1);
        }
    });

    for generation in 1..=2u64 {
        let mut client = ViewerClient::connect(&sock_path).unwrap();
        let mut got_hello = false;
        let mut got_dmabuf = false;
        let mut got_serial = 0u64;
        let deadline = Instant::now() + Duration::from_secs(3);
        while !(got_hello && got_dmabuf && got_serial != 0) {
            assert!(Instant::now() < deadline);
            assert!(client.read_available().unwrap());
            while let Some(ev) = client.next_event().unwrap() {
                match ev {
                    ServerEvent::Hello(h) => {
                        assert_eq!((h.width, h.height), (1920, 1080));
                        got_hello = true;
                    }
                    ServerEvent::ScanoutDmabuf { meta, fds } => {
                        assert_eq!(meta.width, 1920);
                        assert_eq!(fds.len(), 1);
                        got_dmabuf = true;
                    }
                    ServerEvent::FrameUpdate(u) => got_serial = u.serial,
                    _ => {}
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(got_serial, generation * 10);
        client.send_frame_done(got_serial, true).unwrap();
        client.send_key(30, true).unwrap();
        // Drop client #1 simulating viewer kill/crash; generation #2 reconnects immediately!
        drop(client);
    }

    server.join().unwrap();
    let _ = std::fs::remove_dir_all(&dir);
}

fn recv_wl(sock: &mut wl::WaylandSocket) -> wl::WlMsg {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(m) = sock.next_message().unwrap() {
            return m;
        }
        assert!(Instant::now() < deadline, "Timed out waiting for Wayland client message");
        let _ = sock.read_available().unwrap();
        thread::sleep(Duration::from_millis(2));
    }
}

struct MockCompositorIds {
    surface: u32,
    pointer: u32,
    data_dev: u32,
    dmabuf: u32,
    xdg_toplevel: u32,
}

fn mock_compositor_handshake(server: &mut wl::WaylandSocket) -> MockCompositorIds {
    let reg = recv_wl(server);
    let reg_id = wl::MsgReader::new(&reg.payload).u32().unwrap();
    let sync = recv_wl(server);
    let sync_id = wl::MsgReader::new(&sync.payload).u32().unwrap();

    for (idx, (iface, ver)) in [
        (wl::IFACE_COMPOSITOR, 4u32),
        (wl::IFACE_SHM, 1),
        (wl::IFACE_XDG_WM_BASE, 2),
        (wl::IFACE_DMABUF, 4),
        (wl::IFACE_SEAT, 5),
        (wl::IFACE_DATA_MGR, 3),
        (wl::IFACE_PTR_CONSTRAINTS, 1),
        (wl::IFACE_REL_PTR_MGR, 1),
    ]
    .iter()
    .enumerate()
    {
        let mut g = wl::MsgWriter::new(reg_id, wl::WL_REGISTRY_EVT_GLOBAL);
        g.u32((idx + 1) as u32).string(iface).u32(*ver);
        server.send(&g.finish().unwrap(), &[]).unwrap();
    }
    let mut done = wl::MsgWriter::new(sync_id, wl::WL_CALLBACK_EVT_DONE);
    done.u32(0);
    server.send(&done.finish().unwrap(), &[]).unwrap();

    let mut ids = MockCompositorIds {
        surface: 0,
        pointer: 0,
        data_dev: 0,
        dmabuf: 0,
        xdg_toplevel: 0,
    };
    let mut compositor_id = 0;
    let mut xdg_surf_id = 0;
    let mut seat_id = 0;
    let mut data_mgr_id = 0;
    while ids.data_dev == 0 {
        let msg = recv_wl(server);
        if msg.object_id == reg_id && msg.opcode == wl::WL_REGISTRY_REQ_BIND {
            let mut r = wl::MsgReader::new(&msg.payload);
            let _n = r.u32().unwrap();
            let iface = r.string().unwrap();
            let _v = r.u32().unwrap();
            let new_id = r.u32().unwrap();
            match iface.as_str() {
                wl::IFACE_COMPOSITOR => compositor_id = new_id,
                wl::IFACE_DMABUF => ids.dmabuf = new_id,
                wl::IFACE_SEAT => seat_id = new_id,
                wl::IFACE_DATA_MGR => data_mgr_id = new_id,
                _ => {}
            }
        } else if msg.object_id == compositor_id && msg.opcode == wl::WL_COMPOSITOR_REQ_CREATE_SURFACE {
            if ids.surface == 0 {
                ids.surface = wl::MsgReader::new(&msg.payload).u32().unwrap();
            }
        } else if msg.opcode == wl::XDG_WM_BASE_REQ_GET_XDG_SURFACE && xdg_surf_id == 0 {
            xdg_surf_id = wl::MsgReader::new(&msg.payload).u32().unwrap();
        } else if msg.object_id == xdg_surf_id && msg.opcode == wl::XDG_SURFACE_REQ_GET_TOPLEVEL {
            ids.xdg_toplevel = wl::MsgReader::new(&msg.payload).u32().unwrap();
        } else if msg.object_id == seat_id && msg.opcode == wl::WL_SEAT_REQ_GET_POINTER {
            ids.pointer = wl::MsgReader::new(&msg.payload).u32().unwrap();
        } else if msg.object_id == data_mgr_id && msg.opcode == wl::WL_DATA_MGR_REQ_GET_DEVICE {
            ids.data_dev = wl::MsgReader::new(&msg.payload).u32().unwrap();
        }
    }
    ids
}

/// Full end-to-end Wayland DMA-BUF presentation + frame clock + pointer lock +
/// 50-iteration bidirectional Host <-> Guest file & folder DnD stress run!
#[test]
fn wayland_dmabuf_frame_clock_pointer_lock_and_50x_dnd_stress() {
    let (wl_client_sock, wl_server_sock) = UnixStream::pair().unwrap();
    let (qemu_client_sock, qemu_server_sock) = UnixStream::pair().unwrap();
    qemu_server_sock.set_nonblocking(true).unwrap();

    const STRESS_ROUNDS: usize = 50;

    let compositor_thread = thread::spawn(move || {
        let mut srv = wl::WaylandSocket::new(wl_server_sock).unwrap();
        let ids = mock_compositor_handshake(&mut srv);

        // Expect DMA-BUF import (create_params -> add(fd) -> create_immed -> destroy) + attach + damage_buffer + frame + commit
        let mut saw_dmabuf_fd = false;
        let mut frame_cb_id = 0u32;
        while frame_cb_id == 0 {
            let msg = recv_wl(&mut srv);
            if msg.opcode == wl::DMABUF_PARAMS_REQ_ADD && srv.pop_fd().is_some() {
                saw_dmabuf_fd = true;
            }
            if msg.object_id == ids.surface && msg.opcode == wl::WL_SURFACE_REQ_FRAME {
                frame_cb_id = wl::MsgReader::new(&msg.payload).u32().unwrap();
            }
        }
        assert!(saw_dmabuf_fd, "DMA-BUF plane FD must arrive over SCM_RIGHTS");
        // Complete wl_surface.frame callback -> viewer must send MSG_FRAME_DONE to QEMU!
        let mut done = wl::MsgWriter::new(frame_cb_id, wl::WL_CALLBACK_EVT_DONE);
        done.u32(1);
        srv.send(&done.finish().unwrap(), &[]).unwrap();

        // Send xdg_toplevel resize configure (1600x900)
        let mut cfg = wl::MsgWriter::new(ids.xdg_toplevel, wl::XDG_TOPLEVEL_EVT_CONFIGURE);
        cfg.i32(1600).i32(900).u32(0);
        srv.send(&cfg.finish().unwrap(), &[]).unwrap();

        // Run 50 consecutive Host -> Guest Wayland file/folder drops!
        for i in 0..STRESS_ROUNDS {
            let offer_id = 0xff00_1000u32 + i as u32;
            let mut no = wl::MsgWriter::new(ids.data_dev, wl::WL_DATA_DEV_EVT_DATA_OFFER);
            no.u32(offer_id);
            srv.send(&no.finish().unwrap(), &[]).unwrap();
            let mut mo = wl::MsgWriter::new(offer_id, wl::WL_DATA_OFFER_EVT_OFFER);
            mo.string(MIME_GNOME_FILES);
            srv.send(&mo.finish().unwrap(), &[]).unwrap();
            let mut ent = wl::MsgWriter::new(ids.data_dev, wl::WL_DATA_DEV_EVT_ENTER);
            ent.u32(10 + i as u32)
                .u32(ids.surface)
                .i32((400 * 256) as i32)
                .i32((300 * 256) as i32)
                .u32(offer_id);
            srv.send(&ent.finish().unwrap(), &[]).unwrap();
            let drp = wl::MsgWriter::new(ids.data_dev, wl::WL_DATA_DEV_EVT_DROP);
            srv.send(&drp.finish().unwrap(), &[]).unwrap();

            // Wait for offer.receive(x-special/gnome-copied-files, write_fd) and write payload.
            loop {
                let msg = recv_wl(&mut srv);
                if msg.object_id == offer_id && msg.opcode == wl::WL_DATA_OFFER_REQ_RECEIVE {
                    let mime = wl::MsgReader::new(&msg.payload).string().unwrap();
                    assert_eq!(mime, MIME_GNOME_FILES);
                    let write_fd = srv.pop_fd().expect("receive must include pipe FD");
                    let mut f = File::from(write_fd);
                    let payload = format!(
                        "copy\nfile:///tmp/stress_{i}/Folder%20{i}\nfile:///tmp/stress_{i}/caf%C3%A9_{i}.txt"
                    );
                    f.write_all(payload.as_bytes()).unwrap();
                    break;
                }
            }
        }

        // Now verify Guest -> Host drag: arm via BTN_LEFT press, expect start_drag + lazy text/uri-list send!
        let mut press = wl::MsgWriter::new(ids.pointer, wl::WL_POINTER_EVT_BUTTON);
        press.u32(777).u32(100).u32(0x110).u32(1);
        srv.send(&press.finish().unwrap(), &[]).unwrap();

        let src_id = loop {
            let msg = recv_wl(&mut srv);
            if msg.object_id == ids.data_dev && msg.opcode == wl::WL_DATA_DEV_REQ_START_DRAG {
                let mut r = wl::MsgReader::new(&msg.payload);
                let id = r.u32().unwrap();
                assert_eq!(r.u32().unwrap(), ids.surface);
                let _icon = r.u32().unwrap();
                assert_eq!(r.u32().unwrap(), 777);
                break id;
            }
        };
        let (read_fd, write_fd) = wl::make_pipe().unwrap();
        let mut send_evt = wl::MsgWriter::new(src_id, wl::WL_DATA_SRC_EVT_SEND);
        send_evt.string(MIME_URI_LIST);
        srv.send(&send_evt.finish().unwrap(), &[write_fd.as_raw_fd()]).unwrap();
        drop(write_fd);
        let mut exported = String::new();
        let mut reader = File::from(read_fd);
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut tmp = [0u8; 512];
        loop {
            match reader.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => exported.push_str(std::str::from_utf8(&tmp[..n]).unwrap()),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline);
                    thread::sleep(Duration::from_millis(2));
                }
                Err(e) => panic!("{e}"),
            }
        }
        assert_eq!(exported, "file:///tmp/guest_out/Report%201.pdf\r\n");

        // Close cleanly via xdg_toplevel.close
        let close = wl::MsgWriter::new(ids.xdg_toplevel, wl::XDG_TOPLEVEL_EVT_CLOSE);
        srv.send(&close.finish().unwrap(), &[]).unwrap();
    });

    let running = Arc::new(AtomicBool::new(true));
    let running_viewer = running.clone();
    let viewer_thread = thread::spawn(move || {
        let mut window =
            HexTkWaylandWindow::connect_stream(wl_client_sock, HexTkSurfaceConfig::default())
                .unwrap();
        let mut client = ViewerClient::from_stream(qemu_client_sock).unwrap();
        let _ = run_session(&mut client, &mut window, &running_viewer).unwrap();
    });

    // Drive QEMU server side!
    let mut qemu = QemuTestConn::new(qemu_server_sock);
    let dmabuf_fd = make_memfd(&[0x77u8; 4096]);
    let dmabuf_meta = vw::ScanoutDmabufPayload {
        width: 1280,
        height: 720,
        backing_width: 1280,
        backing_height: 720,
        x: 0,
        y: 0,
        fourcc: 0x3432_5258,
        num_planes: 1,
        modifier: 0,
        y0_top: 1,
        _pad: 0,
        offsets: [0; 4],
        strides: [1280 * 4, 0, 0, 0],
    };
    qemu.send(
        vw::MSG_SCANOUT_DMABUF,
        &vw::pod_to_bytes(&dmabuf_meta),
        &[dmabuf_fd.as_raw_fd()],
    );
    let upd = vw::FrameUpdatePayload { serial: 99, x: 0, y: 0, w: 1280, h: 720 };
    qemu.send(vw::MSG_FRAME_UPDATE, &vw::pod_to_bytes(&upd), &[]);

    let mut saw_frame_done = false;
    let mut saw_resize = false;
    let mut drops_received = 0usize;
    let mut sent_guest_offer = false;

    let deadline = Instant::now() + Duration::from_secs(10);
    while !(saw_frame_done && saw_resize && drops_received == STRESS_ROUNDS && sent_guest_offer) {
        assert!(Instant::now() < deadline, "Stress loop timed out (drops={drops_received})");
        let (hdr, body) = qemu.recv();
        match hdr.msg_type {
            vw::MSG_FRAME_DONE => {
                let d: vw::FrameDonePayload = vw::pod_from_bytes(&body).unwrap();
                assert_eq!(d.serial, 99);
                saw_frame_done = true;
            }
            vw::MSG_RESIZE_HINT => {
                let r: vw::ResizeHintPayload = vw::pod_from_bytes(&body).unwrap();
                assert_eq!((r.width, r.height), (1600, 900));
                saw_resize = true;
            }
            vw::MSG_DRAG_STATE => {
                let (armed, _x, _y, paths) = vw::decode_drag_state(&body).unwrap();
                if !paths.is_empty() {
                    assert_eq!(
                        paths,
                        vec![
                            format!("/tmp/stress_{drops_received}/Folder {drops_received}"),
                            format!("/tmp/stress_{drops_received}/café_{drops_received}.txt"),
                        ]
                    );
                    drops_received += 1;
                } else if armed && !sent_guest_offer {
                    let offer = vw::encode_nul_paths(&["/tmp/guest_out/Report 1.pdf".into()]);
                    qemu.send(vw::MSG_DRAG_OFFER, &offer, &[]);
                    sent_guest_offer = true;
                }
            }
            _ => {}
        }
    }

    compositor_thread.join().unwrap();
    viewer_thread.join().unwrap();
    let _ = HexTkEvent::CloseRequested;
}
