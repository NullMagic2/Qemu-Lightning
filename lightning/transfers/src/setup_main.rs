//! Module: lightning.transfers.setup_main
//! Purpose: Standalone per-user installer and uninstaller for Qemu Guest Tools.
//! Created: 2026-11-30
//! Architecture: Isolated from runtime helper capabilities (clipboard, drag,
//! window capture, networking) so setup carries only installation and registry logic.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

#[cfg(any(windows, test))]
mod packages;
#[cfg(windows)]
mod setup;
mod win32;
#[cfg(windows)]
use lightning_protocol::wire;

#[cfg(windows)]
fn message_box(text: &str, flags: u32) -> i32 {
    win32::window::message_box("Qemu Guest Tools", text, flags)
}

#[cfg(all(windows, not(test)))]
fn confirm_update(removing: bool) -> bool {
    message_box(
        if removing {
            "Stop and uninstall Guest Tools? Received files will be kept."
        } else {
            "Setup will restart Guest Tools. Let file transfers finish before clicking OK."
        },
        win32::window::MB_OKCANCEL | win32::window::MB_ICONINFORMATION,
    ) == win32::window::IDOK
}

fn main() {
    #[cfg(windows)]
    {
        let argument = std::env::args().nth(1);
        if argument.as_deref() == Some("--activate-driver") {
            std::process::exit(setup::activate_driver_cli());
        }
        match setup::dispatch(argument.as_deref()) {
            Ok(Some(message)) => {
                message_box(&message, win32::window::MB_OK | win32::window::MB_ICONINFORMATION);
            }
            Ok(None) => {}
            Err(error) => {
                message_box(&error.to_string(), win32::window::MB_ICONERROR);
                std::process::exit(1);
            }
        }
    }
    #[cfg(not(windows))]
    {
        eprintln!("This setup utility runs in the Windows guest.");
    }
}

#[cfg(test)]
#[test]
fn per_user_setup_and_helper_run_at_explorer_integrity() {
    // The helper inherits setup's token on the first launch. The optional
    // graphics installer requests its own elevation separately.
    for manifest in [
        include_str!("../resources/setup.manifest"),
        include_str!("../resources/transfers.manifest"),
    ] {
        assert!(manifest.contains(r#"<requestedExecutionLevel level="asInvoker" uiAccess="false""#));
    }
}
