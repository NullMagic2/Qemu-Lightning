//! Module: lightning.contracts
//! Purpose: Single `#![no_std]` authority for Qemu-Lightning hardware, wire, and driver contracts.
//! Created: 2026-12-24
//! Architecture: Zero heap or OS dependencies so QEMU C device shims, host Rust daemons,
//! and freestanding Windows WDDM/UMD/ICD targets share one audited implementation.
#![crate_name = "lightning_contracts"]
#![cfg_attr(not(test), no_std)]

pub mod adapter;
pub mod allocation;
pub mod device_policy;
pub mod ffi;
pub mod header_emit;
pub mod memory;
pub mod scanout;
pub mod transport;

// Cross-domain BAR0 & BAR4 hardware invariants verified at compile time.
const _: () = assert!(
    scanout::CURSOR_SHAPE_OFFSET as u64 + scanout::CURSOR_SHAPE_BYTES as u64
        == transport::CONTROL_BAR_BYTES
);
const _: () = assert!(transport::MMIO_REG_END <= scanout::BASE as usize);
const _: () = assert!(memory::PAGE_BYTES == 4096);
const _: () = assert!(memory::POST_BYTES + memory::SEGMENT_BYTES == memory::ARENA_BYTES);
