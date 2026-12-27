//! Module: lightning.direct3d12_umd
//! Purpose: Unified Direct3D 12 UMD ownership, shader, command, fence, pool, and query crate.
//! Created: 2026-12-25
//! Architecture: Freestanding `#![no_std]` core policy modules share `lightning-contracts`
//! and export the C ABI consumed by the thin WDK `OpenAdapter12` / Vulkan C shims.
#![cfg_attr(not(feature = "std"), no_std)]

pub use lightning_contracts::adapter as graphics_adapter_contract;
pub use lightning_contracts::memory as pci_contract;

pub mod adapter;
pub mod backend_compute;
pub mod backend_contract;
pub mod backend_query;
pub mod device;
pub mod fence_os_loader;
pub mod fence_schedule;
pub mod fence_worker;
pub mod native_caps;
pub mod native_command_streams;
pub mod native_commands;
pub mod native_descriptors;
pub mod native_fence_queues;
pub mod native_fences;
pub mod native_fixed_states;
pub mod native_images;
pub mod native_objects;
pub mod native_pipelines;
pub mod native_pool;
pub mod native_queries;
pub mod native_residency;
pub mod native_resources;
pub mod native_shaders;
pub mod native_signatures;
pub mod native_transfer;
pub mod queue;
pub mod requirements;
pub mod resources;
pub mod shader;
pub mod shader_contract;
pub mod shader_loader;
pub mod shader_native_contract;
pub mod shader_native_fingerprint;
pub mod transfer;

#[cfg(all(test, feature = "std", not(windows)))]
mod test_host_alloc {
    use core::ffi::c_void;

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn ql_dx12_native_recording_allocate(bytes: usize) -> *mut c_void {
        let Some(total) = bytes.checked_add(16) else {
            return core::ptr::null_mut();
        };
        let Ok(layout) = core::alloc::Layout::from_size_align(total, 16) else {
            return core::ptr::null_mut();
        };
        let raw = unsafe { std::alloc::alloc_zeroed(layout) };
        if raw.is_null() {
            return core::ptr::null_mut();
        }
        unsafe {
            raw.cast::<usize>().write(total);
            raw.add(16).cast()
        }
    }

    #[unsafe(no_mangle)]
    pub unsafe extern "C" fn ql_dx12_native_recording_free(memory: *mut c_void) {
        if memory.is_null() {
            return;
        }
        unsafe {
            let raw = memory.cast::<u8>().sub(16);
            let total = raw.cast::<usize>().read();
            if let Ok(layout) = core::alloc::Layout::from_size_align(total, 16) {
                std::alloc::dealloc(raw, layout);
            }
        }
    }
}
