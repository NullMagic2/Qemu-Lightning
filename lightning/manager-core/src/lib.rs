//! Module: lightning.manager_core
//! Purpose: Toolkit-agnostic pure-Rust VM lifecycle, QMP/QGA, storage, apps, and transfer brokers.
//! Created: 2026-12-24
//! Architecture: Compiles completely headless with no toolkit bindings, so the HexTk manager and
//! the SSH agent share one audited Rust backend.

pub const APPLICATION_ID: &str = "org.qemulightning.Manager";

pub mod apps;
pub mod backend;
pub mod clipboard;
mod control_socket;
pub mod disk_lock;
pub mod drag;
pub mod model;
pub mod qga;
pub mod qmp;
pub mod runtime;
pub mod storage;
mod transfer_cd;
pub mod transfers;
pub mod usb;
pub mod worker;

#[cfg(test)]
mod tests;
