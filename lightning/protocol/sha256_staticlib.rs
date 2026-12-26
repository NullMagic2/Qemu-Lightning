//! Module: lightning.protocol.sha256_staticlib
//! Purpose: Freestanding `#![no_std]` staticlib entry for linking pure-Rust SHA-256
//! into both i386 (NT5/ReactOS) and amd64 Windows `GuestPackageSetup` binaries.
//! Created: 2026-12-24
#![no_std]

#[path = "src/sha256_core.rs"]
pub mod sha256_core;

pub use sha256_core::{
    ql_protocol_sha256_finish_hex, ql_protocol_sha256_init, ql_protocol_sha256_update,
};

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
