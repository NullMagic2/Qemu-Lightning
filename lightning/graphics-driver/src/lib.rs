//! Module: lightning.graphics_driver
//! Purpose: Unified WDDM miniport policy, fence proxy, and Windows driver installer crate.
//! Created: 2026-12-25
//! Architecture: Freestanding `#![no_std]` core policy modules (`state`, `edid`, `cursor`,
//! `memory`, `engine`, `miniport_policy`, `fence_proxy`) share `lightning-contracts`, while
//! `std`-gated host/user-mode modules provide the native 64-bit Windows driver installer.
#![cfg_attr(not(feature = "std"), no_std)]

pub use lightning_contracts::allocation as contract;
pub use lightning_contracts::ffi::{
    qlg_build_standard_allocation, qlga_classify_private_query, qlga_stamp_blob_budget,
    qlga_write_adapter_identity, qlga_write_adapter_info, qlga_write_startup_diagnostics,
};

pub mod cursor;
pub mod edid;
pub mod engine;
pub mod fence_proxy;
pub mod memory;
pub mod miniport_policy;
pub mod state;

#[cfg(feature = "std")]
pub mod installer;

#[cfg(all(test, feature = "std"))]
mod engine_tests;
#[cfg(all(test, feature = "std"))]
mod memory_tests;
#[cfg(all(test, feature = "std"))]
mod state_tests;
