//! Module: lightning.transfers.setup_main
//! Purpose: Standalone per-user installer and uninstaller for Qemu Guest Tools.
//! Created: 2026-11-30
//! Architecture: Isolated from runtime helper capabilities (clipboard, drag,
//! window capture, networking) so setup carries only installation and registry logic.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(windows)]
mod setup;
#[cfg(windows)]
#[allow(dead_code)]
mod windows_support;
#[allow(dead_code)]
mod wire;

#[cfg(windows)]
fn notify(text: &str) {
    use std::{ffi::c_void, ptr};
    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(
            window: *mut c_void,
            text: *const u16,
            title: *const u16,
            flags: u32,
        ) -> i32;
    }
    let text: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "Qemu Guest Tools".encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(ptr::null_mut(), text.as_ptr(), title.as_ptr(), 0);
    }
}

fn main() {
    #[cfg(windows)]
    match setup::dispatch(std::env::args().nth(1).as_deref()) {
        Ok(Some(message)) => notify(&message),
        Ok(None) => {}
        Err(error) => {
            notify(&error.to_string());
            std::process::exit(1);
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("This setup utility runs in the Windows guest.");
    }
}
