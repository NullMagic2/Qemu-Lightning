//! Module: lightning.guest_packages.guest_package_setup
//! Purpose: Pure-Rust `GuestPackageSetup.exe` Windows/ReactOS entrypoint replacing `guest/setup.cpp`.
//! Created: 2026-12-25
//! Architecture: Thin GUI/CLI wrapper delegating all bundle verification, preflight,
//! transactional recovery, driver binding, and reboot resume to `lightning_guest_packages::guest_setup`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::{env, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let code = lightning_guest_packages::guest_setup::run_setup(&args);
    if code == 0 {
        ExitCode::SUCCESS
    } else if code == lightning_guest_packages::guest_setup::REBOOT_EXIT {
        // ExitProcess preserves full 3010 (ERROR_SUCCESS_REBOOT_REQUIRED) on Windows.
        std::process::exit(code);
    } else {
        ExitCode::from(code.clamp(1, 255) as u8)
    }
}
