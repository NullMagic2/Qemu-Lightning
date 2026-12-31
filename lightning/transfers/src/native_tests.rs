//! Module: lightning.transfers.native_tests
//! Purpose: Exercise real Win32 image capture, cancellation and worker restart.
//! Created: 2026-10-08
//! Architecture: Runs in a disposable Windows test guest using the built helper.

use super::{
    win32::{window as w32, Hwnd},
    *,
};
use std::{
    sync::{atomic::AtomicBool, mpsc},
    time::Duration,
};

const FIXTURE_WIDTH: i32 = 1480;
const FIXTURE_HEIGHT: i32 = 860;
const CAPTURE_DEADLINE: Duration = Duration::from_secs(2);

#[test]
#[ignore = "Requires an interactive Windows desktop; session zero cannot capture windows"]
fn native_capture_roundtrip_and_worker_restart() {
    assert!(
        std::env::var_os("QEMU_CAPTURE_TEST_HELPER").is_some(),
        "Set QEMU_CAPTURE_TEST_HELPER to the built helper"
    );
    let (send, recv) = mpsc::channel();
    let ui = thread::spawn(move || {
        let name = "Qemu capture validation";
        w32::register_class::<w32::EmptyHandler>(name, false).unwrap();
        let hwnd = w32::create_window(
            0,
            name,
            name,
            w32::WS_OVERLAPPEDWINDOW | w32::WS_VISIBLE,
            0,
            0,
            FIXTURE_WIDTH,
            FIXTURE_HEIGHT,
            Hwnd::NULL,
            0,
        )
        .unwrap();
        let child = w32::create_window(
            0,
            "STATIC",
            name,
            w32::WS_CHILD | w32::WS_VISIBLE,
            8,
            8,
            120,
            40,
            hwnd,
            0,
        )
        .unwrap();
        w32::update_window(hwnd);
        w32::update_window(child);

        let at = w32::client_to_screen(hwnd, w32::Point::default()).unwrap();
        const SS_GRAYRECT: u32 = 5;
        let popup = w32::create_window(
            w32::WS_EX_NOACTIVATE,
            "STATIC",
            "PopupHost",
            w32::WS_POPUP | w32::WS_VISIBLE | SS_GRAYRECT,
            at.x + 32,
            at.y + 80,
            100,
            60,
            hwnd,
            0,
        )
        .unwrap();
        w32::update_window(popup);
        send.send((hwnd.as_u64(), popup.as_u64())).unwrap();
        w32::run_message_loop();
    });
    let (id, popup) = recv.recv_timeout(CAPTURE_DEADLINE).unwrap();
    let enabled = AtomicBool::new(true);
    let mut capture = capture_worker::Capture::default();
    let first = capture.frame(id, &enabled, true).unwrap().unwrap();
    eprintln!("Captured {} x {} client", first.width, first.height);
    assert!(first.width > 1280 && first.height > 720);
    let rect = w32::client_rect(Hwnd::from_u64(id)).unwrap();
    assert_eq!(
        (first.width, first.height),
        (rect.right as u32, rect.bottom as u32)
    );
    assert!(capture.frame(popup, &enabled, true).unwrap().is_none());
    let norm = |v: u32, size: u32| (v * 65535).div_ceil(size - 1);
    apps_guest::point_at(id, norm(58, first.width), norm(100, first.height));
    let cursor = w32::cursor_pos().unwrap();
    let menu_origin = w32::client_to_screen(Hwnd::from_u64(popup), w32::Point::default()).unwrap();
    assert_eq!(
        (cursor.x - menu_origin.x, cursor.y - menu_origin.y),
        (26, 20)
    );
    w32::show_window(Hwnd::from_u64(popup), w32::SW_HIDE);
    assert_eq!(
        first.rgb.len(),
        first.width as usize * first.height as usize * 3
    );
    let next = capture.frame(id, &enabled, true).unwrap().unwrap();
    assert_eq!((next.width, next.height), (first.width, first.height));
    let i = (100 * first.width as usize + 58) * 3;
    assert_ne!(
        &first.rgb[i..i + 3],
        &next.rgb[i..i + 3],
        "owned popup was not composited"
    );
    assert_eq!(&first.rgb[i + 600..i + 603], &next.rgb[i + 600..i + 603]);
    enabled.store(false, std::sync::atomic::Ordering::Release);
    assert!(capture.frame(id, &enabled, true).unwrap().is_none());
    enabled.store(true, std::sync::atomic::Ordering::Release);
    let recovered = capture.frame(id, &enabled, true).unwrap().unwrap();
    assert_eq!(
        (recovered.width, recovered.height),
        (first.width, first.height)
    );
    capture.stop();
    let _ = w32::post_message(Hwnd::from_u64(id), w32::WM_CLOSE, 0, 0);
    ui.join().unwrap();
}
