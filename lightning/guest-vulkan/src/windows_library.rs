//! Module: lightning.guest_vulkan.windows_library
//! Purpose: Build native Windows transport and idle mapping coordination policy.
//! Created: 2026-10-09
//! Architecture: Re-exports `#![no_std]` adapter identity and Venus worker-loss probe
//! validators from `lightning_contracts::ffi`; the WDK/Mesa shim owns OS calls only.
#![no_std]
pub mod map_pressure_policy;
pub mod d3d11_commands;
pub mod d3d11_counter_pool;
pub mod d3d11_serialization;
pub mod forced_samples;
pub use lightning_contracts::adapter as graphics_adapter_contract;
pub use lightning_contracts::ffi::{
    qlv_loss_probe_due, qlv_loss_probe_record, qlv_native_identity_matches,
};
pub use lightning_contracts::memory as memory_contract;
pub use lightning_contracts::transport as transport_contract;
pub mod windows_map_pressure;
pub mod windows_platform;
pub mod windows_transport;

extern "system" {
    fn ExitProcess(code: u32) -> !;
}
const INTERNAL_FAILURE: u32 = 0x514c56;
#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    unsafe { ExitProcess(INTERNAL_FAILURE) }
}
#[no_mangle]
pub extern "C" fn rust_eh_personality() -> ! {
    unsafe { ExitProcess(INTERNAL_FAILURE) }
}
