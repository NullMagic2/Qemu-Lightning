// Module: qemu_lightning.opengl.windows.common.runtime_lifecycle
// Purpose: Pure-Rust admission control, generation tracking, and TLS hook registry for WGL lifecycle.
// Created: 2026-12-25
// Architecture: Replaces the 352-line C++ windows_runtime_lifecycle.cpp state machine; Mesa's
// private struct calls live in the minimal plain-C windows_runtime_lifecycle_shim.c.

use crate::win_ffi::{DWORD, ERROR_BUSY, ERROR_INVALID_PARAMETER, ERROR_NOT_ENOUGH_MEMORY, ERROR_SUCCESS, QL_OPENGL_RUNTIME_ABI, QemuLightningOpenGLStatus};
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

pub const CLOSING_BIT: DWORD = 1u32 << 31;
pub const MAXIMUM_THREAD_HOOKS: usize = 4096;

pub struct LifecycleState {
    admissions: AtomicU32,
    generation: AtomicU32,
    control_thread: AtomicU32,
    hooks: Mutex<Vec<usize>>,
}

impl LifecycleState {
    pub const fn new() -> Self {
        Self {
            admissions: AtomicU32::new(0),
            generation: AtomicU32::new(1),
            control_thread: AtomicU32::new(0),
            hooks: Mutex::new(Vec::new()),
        }
    }

    pub fn try_enter(&self) -> bool {
        let mut observed = self.admissions.load(Ordering::Acquire);
        while (observed & CLOSING_BIT) == 0 && observed < CLOSING_BIT - 1 {
            match self.admissions.compare_exchange_weak(
                observed,
                observed + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return true,
                Err(next) => observed = next,
            }
        }
        false
    }

    pub fn leave(&self) {
        self.admissions.fetch_sub(1, Ordering::Release);
    }

    pub fn try_begin_control(&self, thread_id: DWORD) -> Result<(), DWORD> {
        self.admissions
            .compare_exchange(0, CLOSING_BIT, Ordering::AcqRel, Ordering::Acquire)
            .map_err(|_| ERROR_BUSY)?;
        self.control_thread.store(thread_id, Ordering::Release);
        Ok(())
    }

    pub fn end_control(&self, bump_generation: bool) {
        if bump_generation {
            self.generation.fetch_add(1, Ordering::Relaxed);
        }
        self.control_thread.store(0, Ordering::Release);
        self.admissions.store(0, Ordering::Release);
    }

    pub fn allow_tls_create(&self, thread_id: DWORD) -> bool {
        (self.admissions.load(Ordering::Acquire) & CLOSING_BIT) == 0
            || self.control_thread.load(Ordering::Acquire) == thread_id
    }

    pub fn register_hook(&self, thread_id: DWORD, ptr: *mut c_void) -> Result<(), DWORD> {
        let mut guard = self.hooks.lock().expect("hooks mutex poisoned");
        if !self.allow_tls_create(thread_id) {
            return Err(ERROR_BUSY);
        }
        if guard.len() >= MAXIMUM_THREAD_HOOKS {
            return Err(ERROR_NOT_ENOUGH_MEMORY);
        }
        guard.push(ptr as usize);
        Ok(())
    }

    pub fn unregister_hook(&self, ptr: *mut c_void) -> bool {
        let mut guard = self.hooks.lock().expect("hooks mutex poisoned");
        let addr = ptr as usize;
        if let Some(pos) = guard.iter().position(|&v| v == addr) {
            guard.swap_remove(pos);
            true
        } else {
            false
        }
    }

    pub fn pop_hook(&self) -> *mut c_void {
        let mut guard = self.hooks.lock().expect("hooks mutex poisoned");
        guard.pop().map_or(std::ptr::null_mut(), |v| v as *mut c_void)
    }

    pub fn hook_count(&self) -> DWORD {
        self.hooks.lock().expect("hooks mutex poisoned").len() as DWORD
    }

    pub fn generation(&self) -> DWORD {
        self.generation.load(Ordering::Relaxed)
    }
}

static STATE: LifecycleState = LifecycleState::new();

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_enter() -> i32 {
    i32::from(STATE.try_enter())
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_leave() {
    STATE.leave();
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_begin_control(thread_id: DWORD) -> DWORD {
    match STATE.try_begin_control(thread_id) {
        Ok(()) => ERROR_SUCCESS,
        Err(err) => err,
    }
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_end_control(bump_generation: i32) {
    STATE.end_control(bump_generation != 0);
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_allow_tls(thread_id: DWORD) -> i32 {
    i32::from(STATE.allow_tls_create(thread_id))
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_register_hook(thread_id: DWORD, ptr: *mut c_void) -> DWORD {
    match STATE.register_hook(thread_id, ptr) {
        Ok(()) => ERROR_SUCCESS,
        Err(err) => err,
    }
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_unregister_hook(ptr: *mut c_void) -> i32 {
    i32::from(STATE.unregister_hook(ptr))
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_pop_hook() -> *mut c_void {
    STATE.pop_hook()
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_hook_count() -> DWORD {
    STATE.hook_count()
}

#[no_mangle]
pub extern "C" fn ql_rust_lifecycle_generation() -> DWORD {
    STATE.generation()
}

#[no_mangle]
pub unsafe extern "C" fn ql_rust_lifecycle_validate_status_header(
    output: *const QemuLightningOpenGLStatus,
) -> DWORD {
    if output.is_null() {
        return ERROR_INVALID_PARAMETER;
    }
    let st = &*output;
    if st.size != std::mem::size_of::<QemuLightningOpenGLStatus>() as DWORD
        || st.abi != QL_OPENGL_RUNTIME_ABI
    {
        return ERROR_INVALID_PARAMETER;
    }
    ERROR_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn admission_control_and_hook_registry_enforce_exclusivity() {
        let state = LifecycleState::new();
        assert_eq!(state.generation(), 1);
        assert!(state.try_enter());
        // Cannot enter control while an operation is admitted
        assert_eq!(state.try_begin_control(42), Err(ERROR_BUSY));
        state.leave();

        // Control succeeds once idle, blocks new entries & foreign TLS
        assert_eq!(state.try_begin_control(42), Ok(()));
        assert!(!state.try_enter());
        assert!(state.allow_tls_create(42));
        assert!(!state.allow_tls_create(99));

        let fake = 0x1000usize as *mut c_void;
        assert_eq!(state.register_hook(42, fake), Ok(()));
        assert_eq!(state.register_hook(99, fake), Err(ERROR_BUSY));
        assert_eq!(state.hook_count(), 1);
        assert_eq!(state.pop_hook(), fake);
        assert_eq!(state.hook_count(), 0);

        state.end_control(true);
        assert_eq!(state.generation(), 2);
        assert!(state.try_enter());
        state.leave();
    }
}
