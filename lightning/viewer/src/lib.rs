//! Module: lightning.viewer
//! Purpose: Out-of-process 100% Rust HexTk Wayland DMA-BUF display, input, and DnD viewer.
//! Created: 2026-12-24
//! Architecture: Isolates Wayland presentation, frame clock, pointer constraints, and DnD
//! outside QEMU so killing or restarting the viewer reconnects live with zero VM interruption.

pub mod hextk_surface;
pub mod ipc;
pub mod session;
pub mod wayland_client;
pub mod wayland_wire;

#[cfg(test)]
mod tests;
