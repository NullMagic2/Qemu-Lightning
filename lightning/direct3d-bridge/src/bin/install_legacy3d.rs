//! Module: lightning.direct3d_bridge.install_legacy3d
//! Purpose: Pure-Rust executable replacing `Install-Legacy3D.ps1`.
//! Created: 2026-12-25
//! Architecture: Thin CLI entrypoint invoking `lightning_direct3d_bridge::installer`.

use std::{env, path::PathBuf, process::ExitCode};

use lightning_direct3d_bridge::installer::{execute, parse_args};

fn main() -> ExitCode {
    let default_root = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("."));
    let args: Vec<String> = env::args().skip(1).collect();
    let config = match parse_args(&args, default_root) {
        Ok(c) => c,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    match execute(&config) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("Install-Legacy3D failed: {err}");
            ExitCode::FAILURE
        }
    }
}
