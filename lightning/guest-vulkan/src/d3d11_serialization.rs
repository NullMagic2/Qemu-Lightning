//! Module: lightning.guest_vulkan.d3d11_serialization
//! Purpose: Serialize native DDI entry while allowing runtime reentry on the owner thread.
//! Created: 2026-11-08
//! Architecture: Rust owns one process-local recursive gate; typed C++ wrappers retain Windows signatures.

use core::sync::atomic::{AtomicU32, Ordering};

#[cfg(windows)]
mod platform {
    use core::cell::UnsafeCell;

    struct WindowsLock(UnsafeCell<usize>);
    // The value is an opaque Windows SRWLOCK, accessed only by its lock functions.
    unsafe impl Sync for WindowsLock {}
    static LOCK: WindowsLock = WindowsLock(UnsafeCell::new(0));

    extern "system" {
        fn AcquireSRWLockExclusive(lock: *mut usize);
        fn ReleaseSRWLockExclusive(lock: *mut usize);
        fn GetCurrentThreadId() -> u32;
        fn ExitProcess(code: u32) -> !;
    }

    pub fn current_thread_id() -> u32 {
        unsafe { GetCurrentThreadId() }
    }

    pub fn acquire() {
        unsafe { AcquireSRWLockExclusive(LOCK.0.get()) };
    }

    pub fn release() {
        unsafe { ReleaseSRWLockExclusive(LOCK.0.get()) };
    }

    pub fn fail(code: u32) -> ! {
        unsafe { ExitProcess(code) }
    }
}

#[cfg(not(windows))]
mod platform {
    use core::sync::atomic::{AtomicBool, Ordering};

    static LOCK: AtomicBool = AtomicBool::new(false);

    pub fn current_thread_id() -> u32 {
        // Non-zero synthetic thread token for non-Windows unit testing and link checks.
        let stack_marker = 0u8;
        let bits = (&stack_marker as *const u8 as usize >> 12) as u32;
        if bits == 0 {
            1
        } else {
            bits
        }
    }

    pub fn acquire() {
        while LOCK
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
    }

    pub fn release() {
        LOCK.store(false, Ordering::Release);
    }

    pub fn fail(_code: u32) -> ! {
        panic!("d3d11_serialization internal failure");
    }
}

static OWNER: AtomicU32 = AtomicU32::new(0);
static DEPTH: AtomicU32 = AtomicU32::new(0);
const INTERNAL_FAILURE: u32 = 0x514c53;

#[no_mangle]
pub extern "C" fn qlg_d3d11_enter() {
    let thread = platform::current_thread_id();
    if OWNER.load(Ordering::Acquire) == thread {
        if DEPTH.fetch_add(1, Ordering::Relaxed) == u32::MAX {
            platform::fail(INTERNAL_FAILURE);
        }
        return;
    }
    platform::acquire();
    DEPTH.store(1, Ordering::Relaxed);
    OWNER.store(thread, Ordering::Release);
}

#[no_mangle]
pub extern "C" fn qlg_d3d11_leave() {
    let thread = platform::current_thread_id();
    if OWNER.load(Ordering::Acquire) != thread || DEPTH.load(Ordering::Relaxed) == 0 {
        platform::fail(INTERNAL_FAILURE);
    }
    if DEPTH.fetch_sub(1, Ordering::Relaxed) == 1 {
        OWNER.store(0, Ordering::Release);
        platform::release();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recursive_entry_and_exit_balance_cleanly() {
        qlg_d3d11_enter();
        qlg_d3d11_enter();
        assert_eq!(DEPTH.load(Ordering::Acquire), 2);
        qlg_d3d11_leave();
        assert_eq!(DEPTH.load(Ordering::Acquire), 1);
        qlg_d3d11_leave();
        assert_eq!(DEPTH.load(Ordering::Acquire), 0);
        assert_eq!(OWNER.load(Ordering::Acquire), 0);
    }
}
