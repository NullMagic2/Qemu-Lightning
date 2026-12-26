//! Module: lightning.guest_vulkan
//! Purpose: Unified pure-Rust crate for Venus host services, Windows transport/platform ABI,
//! D3D11/forced-samples/kernel policies, Mesa staging helpers, and guest acceptance probes.
//! Created: 2026-12-25
//! Architecture: Policy and Windows ABI modules remain `#![no_std]`-clean so standalone
//! `src/windows_library.rs` and `src/kernel_policy_abi_library.rs` cross-compile cleanly
//! for `x86_64-pc-windows-gnu` and `i686-pc-windows-gnu`.

#![cfg_attr(not(feature = "std"), no_std)]

pub use lightning_contracts::adapter as graphics_adapter_contract;
pub use lightning_contracts::ffi::{
    qlv_loss_probe_due, qlv_loss_probe_record, qlv_native_identity_matches,
};
pub use lightning_contracts::memory as memory_contract;
pub use lightning_contracts::scanout as scanout_contract;
pub use lightning_contracts::transport as transport_contract;

// Core `#![no_std]` policy and Windows ABI modules
pub mod d3d11_commands;
pub mod d3d11_counter_pool;
pub mod d3d11_serialization;
pub mod forced_samples;
pub mod kernel_policy;
pub mod map_pressure_policy;
pub mod windows_map_pressure;
pub mod windows_platform;
pub mod windows_transport;

// Host Venus service & POSIX IPC modules
#[cfg(all(feature = "std", unix))]
pub mod aperture;
#[cfg(all(feature = "std", unix))]
pub mod sync_publish;
#[cfg(all(feature = "std", unix))]
pub mod sync_watch;
#[cfg(all(feature = "std", unix))]
pub mod venus_backend;
#[cfg(all(feature = "std", unix))]
pub mod venus_host_abi;
#[cfg(all(feature = "std", unix))]
pub mod venus_service;
#[cfg(all(feature = "std", unix))]
pub mod wire_service;

#[cfg(all(feature = "std", unix))]
pub use venus_service::{ExportedBlob, HostOptions, HostService, SyncEvents, BLOB_BUDGET_BYTES};

// Build staging & shared acceptance harness helpers
#[cfg(feature = "std")]
pub mod acceptance_common;
#[cfg(feature = "std")]
pub mod forced_samples_protocol;
#[cfg(feature = "std")]
pub mod windows_gpu_wsi;
