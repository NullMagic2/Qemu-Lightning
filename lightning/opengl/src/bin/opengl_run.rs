// Module: qemu_lightning.opengl.launcher
// Purpose: Launch an application with the packaged Zink/Venus stack without touching global config.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for launcher.cpp.

use lightning_opengl::runtime::{
    configure_runtime, parse_swap_interval, quote_argument, run_child_process, MAXIMUM_COMMAND_LINE,
};
use lightning_opengl::win_ffi::{sys, to_wide, FALSE};
use std::process::ExitCode;

fn usage() -> ExitCode {
    eprintln!("Usage: QemuLightningOpenGLRun.exe [--maximize] [--vsync 0..4] APPLICATION [ARGUMENTS...]");
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut index = 0usize;
    let mut maximize = false;
    let mut swap_interval: Option<String> = None;

    while index < args.len() {
        match args[index].as_str() {
            "--maximize" => {
                maximize = true;
                index += 1;
            }
            "--vsync" => {
                if index + 1 >= args.len() || parse_swap_interval(&args[index + 1]).is_none() {
                    return usage();
                }
                swap_interval = Some(args[index + 1].clone());
                index += 2;
            }
            _ => break,
        }
    }
    if index >= args.len() || args[index].is_empty() {
        return usage();
    }

    if let Err(err) = configure_runtime() {
        eprintln!("Failed to locate or configure native QemuLightningVulkan.json: error {err}");
        return ExitCode::from(1);
    }
    if let Some(interval) = swap_interval {
        let k = to_wide("WGL_SWAP_INTERVAL");
        let v = to_wide(&interval);
        if unsafe { sys::SetEnvironmentVariableW(k.as_ptr(), v.as_ptr()) } == FALSE {
            eprintln!("Failed to set WGL_SWAP_INTERVAL: error {}", unsafe { sys::GetLastError() });
            return ExitCode::from(1);
        }
    }

    let application = &args[index];
    let mut command_line = quote_argument(application);
    for arg in &args[index + 1..] {
        command_line.push(' ');
        command_line.push_str(&quote_argument(arg));
        if command_line.encode_utf16().count() >= MAXIMUM_COMMAND_LINE {
            eprintln!("Command line exceeds Windows CreateProcess limit.");
            return ExitCode::from(2);
        }
    }

    match run_child_process(application, &command_line, maximize) {
        Ok(code) => ExitCode::from((code & 0xFF) as u8),
        Err(err) => {
            eprintln!("Failed to launch {application}: error {err}");
            ExitCode::from(1)
        }
    }
}
