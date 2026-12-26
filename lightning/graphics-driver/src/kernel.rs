//! Module: lightning.graphics_driver.kernel
//! Purpose: Build the `#![no_std]` graphics lifetime and contract policy for Windows KMD.
//! Created: 2026-10-09
//! Architecture: Reuses `lightning_contracts` for allocation, private-query, and diagnostics
//! FFI boundaries; the C WDK adapter owns execution context and never unwinds.
#![no_std]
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
#[path = "../../guest-vulkan/src/kernel_policy.rs"]
pub mod venus_kernel_policy;
extern "C" {
    fn QlgPanic() -> !;
}
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { QlgPanic() }
}

#[no_mangle]
pub extern "C" fn rust_eh_personality() -> ! {
    unsafe { QlgPanic() }
}
