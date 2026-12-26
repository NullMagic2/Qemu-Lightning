//! Module: lightning.manager_core.transfers
//! Purpose: Modular host-side file transfer, clipboard, and drag-and-drop bridge.
//! Created: 2026-10-08
//! Architecture: Splits storage quotas/staging (inbox), clipboard brokerage, drag brokerage,
//! and TCP transport/auth (server) behind pure-Rust QMP and photo-decoder traits.

pub use lightning_protocol::wire;

pub mod clipboard_broker;
pub mod drag_broker;
pub mod fuse_mount;
pub mod inbox;
pub mod server;
pub mod stream_store;

pub use server::Bridge;

use anyhow::Result;
use std::path::Path;

/// Pure-Rust QMP command execution boundary for clipboard and drag brokers.
pub trait QmpExecutor: Send + Sync {
    fn execute(
        &self,
        socket: &Path,
        command: &str,
        arguments: serde_json::Value,
    ) -> Result<serde_json::Value>;

    fn reset(&self) {}
}

/// Image codec boundary for decoding non-PNG clipboard photos into PNG bytes.
pub trait PhotoDecoder: Send + Sync {
    fn decode_to_png(&self, bytes: &[u8]) -> Result<Vec<u8>>;
}

/// Headless fallback decoder for pure-Rust environments without a desktop image codec.
/// Already-encoded PNGs bypass this trait; frontends inject their own codec.
pub struct NullPhotoDecoder;

impl PhotoDecoder for NullPhotoDecoder {
    fn decode_to_png(&self, _bytes: &[u8]) -> Result<Vec<u8>> {
        anyhow::bail!("No desktop photo decoder configured for non-PNG clipboard payload")
    }
}

#[cfg(test)]
mod tests;
