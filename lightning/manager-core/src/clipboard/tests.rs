//! Unit and mock-compositor protocol tests for Wayland DataControl clipboard.

use super::{
    wayland::WaylandClipboard, wayland_wire as wl, ClipboardContent, HostClipboard,
    PublishOutcome, MIME_GNOME_FILES, MIME_HTML, MIME_PNG, MIME_URI_LIST, MIME_UTF8_STRING,
    MIME_UTF8_TEXT,
};
use crate::transfers::NullPhotoDecoder;
use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

fn minimal_valid_png() -> Vec<u8> {
    let mut png = Vec::new();
    png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    // 13-byte IHDR for 1x1 RGB
    png.extend_from_slice(&13u32.to_be_bytes());
    png.extend_from_slice(b"IHDR");
    png.extend_from_slice(&1u32.to_be_bytes());
    png.extend_from_slice(&1u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0]);
    png.extend_from_slice(&[0u8; 4]); // CRC
    // 0-byte IEND
    png.extend_from_slice(&0u32.to_be_bytes());
    png.extend_from_slice(b"IEND");
    png.extend_from_slice(&[0xAE, 0x42, 0x60, 0x82]);
    png
}

fn recv_msg(sock: &mut wl::WaylandSocket) -> wl::WaylandMessage {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        if let Some(msg) = sock.next_message().unwrap() {
            return msg;
        }
        assert!(Instant::now() < deadline, "Timed out waiting for Wayland request");
        let _ = sock.read_available().unwrap();
        thread::sleep(Duration::from_millis(5));
    }
}

fn run_mock_handshake(server: &mut wl::WaylandSocket, mgr_iface: &str) -> (u32, u32) {
    let reg_req = recv_msg(server);
    assert_eq!(reg_req.object_id, wl::WL_DISPLAY_ID);
    assert_eq!(reg_req.opcode, wl::WL_DISPLAY_REQ_GET_REGISTRY);
    let registry_id = wl::MsgReader::new(&reg_req.payload).u32().unwrap();

    let sync_req = recv_msg(server);
    assert_eq!(sync_req.object_id, wl::WL_DISPLAY_ID);
    assert_eq!(sync_req.opcode, wl::WL_DISPLAY_REQ_SYNC);
    let sync_id = wl::MsgReader::new(&sync_req.payload).u32().unwrap();

    // Advertise wl_seat and the requested data-control manager
    let mut g1 = wl::MsgWriter::new(registry_id, wl::WL_REGISTRY_EVT_GLOBAL);
    g1.u32(1).string(wl::WL_SEAT).u32(5);
    server.send(&g1.finish().unwrap(), None).unwrap();

    let mut g2 = wl::MsgWriter::new(registry_id, wl::WL_REGISTRY_EVT_GLOBAL);
    g2.u32(2).string(mgr_iface).u32(1);
    server.send(&g2.finish().unwrap(), None).unwrap();

    let mut done = wl::MsgWriter::new(sync_id, wl::WL_CALLBACK_EVT_DONE);
    done.u32(0);
    server.send(&done.finish().unwrap(), None).unwrap();

    // Expect bind(wl_seat), bind(manager), manager.get_data_device(dev, seat)
    let bind_seat = recv_msg(server);
    assert_eq!(bind_seat.object_id, registry_id);
    assert_eq!(bind_seat.opcode, wl::WL_REGISTRY_REQ_BIND);

    let bind_mgr = recv_msg(server);
    let mut r = wl::MsgReader::new(&bind_mgr.payload);
    let _name = r.u32().unwrap();
    assert_eq!(r.string().unwrap(), mgr_iface);
    let _ver = r.u32().unwrap();
    let mgr_id = r.u32().unwrap();

    let get_dev = recv_msg(server);
    assert_eq!(get_dev.object_id, mgr_id);
    assert_eq!(get_dev.opcode, wl::DATA_CTRL_MGR_REQ_GET_DEVICE);
    let dev_id = wl::MsgReader::new(&get_dev.payload).u32().unwrap();
    (mgr_id, dev_id)
}

#[test]
fn ext_data_control_host_to_guest_and_lazy_guest_to_host_round_trip() {
    let (client_stream, server_stream) = UnixStream::pair().unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let png = minimal_valid_png();
    let mut padded_png = png.clone();
    padded_png.extend_from_slice(&[0u8; 16]); // trailing padding trimmed to IEND

    let png_for_server = padded_png.clone();
    let server_thread = thread::spawn(move || {
        let mut server = wl::WaylandSocket::new(server_stream).unwrap();
        let (mgr_id, dev_id) = run_mock_handshake(&mut server, wl::EXT_DATA_CONTROL_MANAGER);

        // 1. Host -> Guest: advertise offer 0xff000001 with files, UTF-16 HTML, padded PNG, and UTF-8 text.
        let offer_id = 0xff00_0001u32;
        let mut new_offer = wl::MsgWriter::new(dev_id, wl::DATA_CTRL_DEV_EVT_DATA_OFFER);
        new_offer.u32(offer_id);
        server.send(&new_offer.finish().unwrap(), None).unwrap();

        for mime in [
            MIME_GNOME_FILES,
            MIME_HTML,
            MIME_PNG,
            MIME_UTF8_TEXT,
        ] {
            let mut m = wl::MsgWriter::new(offer_id, wl::DATA_CTRL_OFFER_EVT_OFFER);
            m.string(mime);
            server.send(&m.finish().unwrap(), None).unwrap();
        }
        let mut sel = wl::MsgWriter::new(dev_id, wl::DATA_CTRL_DEV_EVT_SELECTION);
        sel.u32(offer_id);
        server.send(&sel.finish().unwrap(), None).unwrap();

        // Fulfill all 4 offer.receive requests sent by the client.
        let mut html_utf16 = vec![0xffu8, 0xfe];
        for unit in "<b>Olá</b>".encode_utf16() {
            html_utf16.extend_from_slice(&unit.to_le_bytes());
        }
        let payloads: HashMap<&str, Vec<u8>> = HashMap::from([
            (
                MIME_GNOME_FILES,
                b"copy\nfile:///tmp/my%20doc.txt\nfile:///tmp/Folder%201".to_vec(),
            ),
            (MIME_HTML, html_utf16),
            (MIME_PNG, png_for_server),
            (MIME_UTF8_TEXT, "Café 🌈".as_bytes().to_vec()),
        ]);
        for _ in 0..4 {
            let req = recv_msg(&mut server);
            assert_eq!(req.object_id, offer_id);
            assert_eq!(req.opcode, wl::DATA_CTRL_OFFER_REQ_RECEIVE);
            let mime = wl::MsgReader::new(&req.payload).string().unwrap();
            let fd = server.pop_fd().expect("receive must carry write pipe FD");
            let mut file = File::from(fd);
            file.write_all(payloads.get(mime.as_str()).unwrap()).unwrap();
        }

        // 2. Guest -> Host: wait for create_data_source + offers + set_selection.
        let create = recv_msg(&mut server);
        assert_eq!(create.object_id, mgr_id);
        assert_eq!(create.opcode, wl::DATA_CTRL_MGR_REQ_CREATE_SOURCE);
        let src_id = wl::MsgReader::new(&create.payload).u32().unwrap();

        let mut advertised = Vec::new();
        loop {
            let msg = recv_msg(&mut server);
            if msg.object_id == src_id && msg.opcode == wl::DATA_CTRL_SRC_REQ_OFFER {
                advertised.push(wl::MsgReader::new(&msg.payload).string().unwrap());
            } else if msg.object_id == dev_id && msg.opcode == wl::DATA_CTRL_DEV_REQ_SET_SELECTION {
                assert_eq!(wl::MsgReader::new(&msg.payload).u32().unwrap(), src_id);
                break;
            }
        }
        assert!(advertised.iter().any(|m| m == MIME_GNOME_FILES));
        assert!(advertised.iter().any(|m| m == MIME_URI_LIST));
        assert!(advertised.iter().any(|m| m == MIME_UTF8_STRING));
        assert!(advertised.iter().any(|m| m == MIME_PNG));
        let owner_marker = advertised
            .iter()
            .find(|m| m.starts_with(super::MIME_OWNER_PREFIX))
            .cloned()
            .unwrap();

        // Echo our own selection back to verify self-echo suppression!
        let echo_offer = 0xff00_0002u32;
        let mut echo_new = wl::MsgWriter::new(dev_id, wl::DATA_CTRL_DEV_EVT_DATA_OFFER);
        echo_new.u32(echo_offer);
        server.send(&echo_new.finish().unwrap(), None).unwrap();
        let mut echo_mime = wl::MsgWriter::new(echo_offer, wl::DATA_CTRL_OFFER_EVT_OFFER);
        echo_mime.string(&owner_marker);
        server.send(&echo_mime.finish().unwrap(), None).unwrap();
        let mut echo_sel = wl::MsgWriter::new(dev_id, wl::DATA_CTRL_DEV_EVT_SELECTION);
        echo_sel.u32(echo_offer);
        server.send(&echo_sel.finish().unwrap(), None).unwrap();

        // Request lazy formatting for x-special/gnome-copied-files and text/uri-list (Thunar/hex-desktop).
        let mut received = HashMap::new();
        for mime in [MIME_GNOME_FILES, MIME_URI_LIST, MIME_UTF8_STRING] {
            let (read_fd, write_fd) = wl::make_pipe().unwrap();
            let mut send_evt = wl::MsgWriter::new(src_id, wl::DATA_CTRL_SRC_EVT_SEND);
            send_evt.string(mime);
            server
                .send(&send_evt.finish().unwrap(), Some(std::os::fd::AsRawFd::as_raw_fd(&write_fd)))
                .unwrap();
            drop(write_fd);
            let mut reader = File::from(read_fd);
            let mut buf = Vec::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            let mut chunk = [0u8; 4096];
            loop {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => buf.extend_from_slice(&chunk[..n]),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        assert!(Instant::now() < deadline);
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(e) => panic!("pipe read failed: {e}"),
                }
            }
            received.insert(mime.to_owned(), String::from_utf8(buf).unwrap());
        }
        // Keep the mock compositor socket open until client verifies self-echo suppression.
        let _ = done_rx.recv_timeout(Duration::from_secs(3));
        received
    });

    let wl_cb = WaylandClipboard::connect_stream(client_stream, Arc::new(NullPhotoDecoder)).unwrap();

    // Wait for Host -> Guest snapshot to finish loading all 4 MIMEs.
    let deadline = Instant::now() + Duration::from_secs(3);
    let snap = loop {
        let s = wl_cb.snapshot().unwrap();
        if s.revision >= 2 && !s.waiting {
            break s;
        }
        assert!(Instant::now() < deadline, "Timed out waiting for host selection");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(snap.from_host);
    assert_eq!(snap.content.text.as_deref(), Some("Café 🌈"));
    assert_eq!(snap.content.html.as_deref(), Some("<b>Olá</b>"));
    assert_eq!(snap.content.png.as_deref(), Some(png.as_slice()));
    assert_eq!(
        snap.content.files,
        vec![PathBuf::from("/tmp/my doc.txt"), PathBuf::from("/tmp/Folder 1")]
    );

    // Publish Guest -> Host selection with files, PNG, and text.
    let guest_content = ClipboardContent {
        text: Some("From Windows".into()),
        html: None,
        png: Some(png),
        files: vec![
            PathBuf::from("/tmp/staged/report 1.pdf"),
            PathBuf::from("/tmp/staged/Project"),
        ],
    };
    let outcome = wl_cb
        .publish(&snap.epoch, snap.revision, guest_content)
        .unwrap();
    let new_rev = match outcome {
        PublishOutcome::Accepted(rev) => rev,
        PublishOutcome::Stale(_) => panic!("expected guest publish to be accepted"),
    };

    // Give the event loop a moment to process the self-echo selection event before closing.
    thread::sleep(Duration::from_millis(80));
    let after = wl_cb.snapshot().unwrap();
    assert_eq!(after.revision, new_rev);
    assert!(!after.from_host);

    let _ = done_tx.send(());
    let served = server_thread.join().unwrap();
    assert_eq!(
        served[MIME_GNOME_FILES],
        "copy\nfile:///tmp/staged/report%201.pdf\nfile:///tmp/staged/Project"
    );
    assert_eq!(
        served[MIME_URI_LIST],
        "file:///tmp/staged/report%201.pdf\r\nfile:///tmp/staged/Project\r\n"
    );
    assert_eq!(served[MIME_UTF8_STRING], "From Windows");
}

#[test]
fn zwlr_data_control_fallback_connects_cleanly() {
    let (client_stream, server_stream) = UnixStream::pair().unwrap();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let server_thread = thread::spawn(move || {
        let mut server = wl::WaylandSocket::new(server_stream).unwrap();
        let (_mgr_id, dev_id) = run_mock_handshake(&mut server, wl::WLR_DATA_CONTROL_MANAGER);
        let mut clear = wl::MsgWriter::new(dev_id, wl::DATA_CTRL_DEV_EVT_SELECTION);
        clear.u32(0);
        server.send(&clear.finish().unwrap(), None).unwrap();
        let _ = done_rx.recv_timeout(Duration::from_secs(3));
    });
    let wl_cb = WaylandClipboard::connect_stream(client_stream, Arc::new(NullPhotoDecoder)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        let s = wl_cb.snapshot().unwrap();
        if s.revision >= 2 {
            assert!(s.from_host && s.content.is_empty());
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(5));
    }
    let _ = done_tx.send(());
    server_thread.join().unwrap();
}
