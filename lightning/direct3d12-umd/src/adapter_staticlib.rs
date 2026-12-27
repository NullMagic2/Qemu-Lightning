//! Module: lightning.direct3d12_umd.adapter_staticlib
//! Purpose: Freestanding `#![no_std]` Windows staticlib entrypoint for `QemuLightningD3D12Bootstrap.dll`.
//! Created: 2026-12-25
//! Architecture: Re-exports the exact crate module graph with abort-only panic handling
//! and zero CRT/std dependency.
#![no_std]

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

/// The Windows GNU core library may reference this personality in metadata even
/// with panic=abort. No unwinding is supported across the official C ABI.
#[unsafe(no_mangle)]
pub extern "C" fn rust_eh_personality() -> ! {
    abort_process()
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    // Keep a failed native invariant diagnosable without allocating in panic.
    struct Line {
        data: [u8; 512],
        used: usize,
    }
    impl core::fmt::Write for Line {
        fn write_str(&mut self, text: &str) -> core::fmt::Result {
            let count = text.len().min(self.data.len() - self.used);
            self.data[self.used..self.used + count].copy_from_slice(&text.as_bytes()[..count]);
            self.used += count;
            Ok(())
        }
    }
    let mut line = Line {
        data: [0; 512],
        used: 0,
    };
    let _ = core::fmt::write(
        &mut line,
        format_args!("Qemu-Lightning native D3D12: {info}\n"),
    );
    unsafe extern "system" {
        fn GetStdHandle(kind: u32) -> usize;
        fn WriteFile(
            handle: usize,
            bytes: *const u8,
            count: u32,
            written: *mut u32,
            overlapped: usize,
        ) -> i32;
    }
    let mut written = 0;
    unsafe {
        WriteFile(
            GetStdHandle((-12i32) as u32),
            line.data.as_ptr(),
            line.used as u32,
            &mut written,
            0,
        );
    }
    abort_process()
}

fn abort_process() -> ! {
    // Exported functions have no allocation or fallible indexing. Retain an
    // aborting policy if a compiler-inserted invariant check ever fails.
    unsafe extern "system" {
        fn TerminateProcess(process: *mut core::ffi::c_void, code: u32) -> i32;
        fn GetCurrentProcess() -> *mut core::ffi::c_void;
    }

    const INTERNAL_ERROR_EXIT: u32 = 0xC000_0001;

    // The Win32 pseudo handle is valid for the current process.
    unsafe {
        TerminateProcess(GetCurrentProcess(), INTERNAL_ERROR_EXIT);
    }

    loop {
        core::hint::spin_loop();
    }
}
