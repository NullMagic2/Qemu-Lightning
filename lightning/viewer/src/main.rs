//! Module: lightning.viewer.main
//! Purpose: CLI entrypoint for the out-of-process Rust HexTk Wayland DMA-BUF viewer.
//! Created: 2026-12-24
//! Architecture: Connects to QEMU's `-display lightning,socket=...` UNIX socket and renders
//! scanouts on a native Wayland surface with automatic live reconnect.

use anyhow::{bail, Result};
use lightning_viewer::{hextk_surface::HexTkSurfaceConfig, session};
use std::{
    env,
    path::PathBuf,
    sync::{atomic::AtomicBool, Arc},
};

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let mut socket: Option<PathBuf> = None;
    let mut config = HexTkSurfaceConfig::default();
    let mut reconnect = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--socket" => {
                socket = Some(PathBuf::from(
                    args.next().ok_or_else(|| anyhow::anyhow!("--socket requires a path"))?,
                ));
            }
            "--title" => {
                config.title = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--title requires a value"))?;
            }
            "--app-id" => {
                config.app_id = args
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("--app-id requires a value"))?;
            }
            "--reconnect" => reconnect = true,
            other => bail!("Unknown argument: {other}"),
        }
    }

    let socket = socket.ok_or_else(|| anyhow::anyhow!("Missing required --socket <path>"))?;
    let running = Arc::new(AtomicBool::new(true));
    session::run_reconnecting(&socket, config, reconnect, running)
}
