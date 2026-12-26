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

const FIXTURE_WIDTH: i32 = 160;
const FIXTURE_HEIGHT: i32 = 100;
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

        send.send(hwnd.as_u64()).unwrap();
        w32::run_message_loop();
    });
    let id = recv.recv_timeout(CAPTURE_DEADLINE).unwrap();
    let enabled = AtomicBool::new(true);
    let mut capture = capture_worker::Capture::default();
    let first = capture.frame(id, &enabled).unwrap().unwrap();
    assert!(first.width > 0 && first.height > 0);
    assert_eq!(
        first.rgb.len(),
        first.width as usize * first.height as usize * 3
    );
    let next = capture.frame(id, &enabled).unwrap().unwrap();
    assert_eq!((next.width, next.height), (first.width, first.height));
    enabled.store(false, std::sync::atomic::Ordering::Release);
    assert!(capture.frame(id, &enabled).unwrap().is_none());
    enabled.store(true, std::sync::atomic::Ordering::Release);
    let recovered = capture.frame(id, &enabled).unwrap().unwrap();
    assert_eq!(
        (recovered.width, recovered.height),
        (first.width, first.height)
    );
    capture.stop();
    let _ = w32::post_message(Hwnd::from_u64(id), w32::WM_CLOSE, 0, 0);
    ui.join().unwrap();
}
