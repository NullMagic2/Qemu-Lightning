//! Module: lightning.direct3d12_umd.fence_worker
//! Purpose: Pump native queue dependencies without blocking submitting threads.
//! Created: 2026-12-25 (ported from `fence_worker.c`)
//! Architecture: Each worker owns its thread/event/module generation. External
//! last-owner retirement joins it; worker-side retirement cleans up on exit.
use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicI32, Ordering};

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const DXGI_ERROR_WAS_STILL_DRAWING: i32 = 0x887A_000Au32 as i32;

const FENCE_POLL_MILLISECONDS: u32 = 1;
const FENCE_STOP_MILLISECONDS: u32 = 5000;

#[cfg(windows)]
mod os {
    use super::*;
    use core::cell::UnsafeCell;

    pub const WAIT_OBJECT_0: u32 = 0;
    pub const HEAP_ZERO_MEMORY: u32 = 0x0000_0008;
    pub const GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS: u32 = 0x0000_0004;

    #[repr(transparent)]
    pub struct SrwLock(UnsafeCell<usize>);
    unsafe impl Sync for SrwLock {}
    impl SrwLock {
        pub const fn new() -> Self {
            Self(UnsafeCell::new(0))
        }
        pub fn lock_exclusive(&self) {
            unsafe { AcquireSRWLockExclusive(self.0.get()) };
        }
        pub fn unlock_exclusive(&self) {
            unsafe { ReleaseSRWLockExclusive(self.0.get()) };
        }
        pub fn lock_shared(&self) {
            unsafe { AcquireSRWLockShared(self.0.get()) };
        }
        pub fn unlock_shared(&self) {
            unsafe { ReleaseSRWLockShared(self.0.get()) };
        }
    }

    pub unsafe fn heap_alloc_zero(bytes: usize) -> *mut c_void {
        unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, bytes) }
    }
    pub unsafe fn heap_free(ptr: *mut c_void) {
        unsafe {
            HeapFree(GetProcessHeap(), 0, ptr);
        }
    }

    unsafe extern "system" {
        pub fn AcquireSRWLockExclusive(lock: *mut usize);
        pub fn ReleaseSRWLockExclusive(lock: *mut usize);
        pub fn AcquireSRWLockShared(lock: *mut usize);
        pub fn ReleaseSRWLockShared(lock: *mut usize);
        pub fn GetProcessHeap() -> *mut c_void;
        pub fn HeapAlloc(heap: *mut c_void, flags: u32, bytes: usize) -> *mut c_void;
        pub fn HeapFree(heap: *mut c_void, flags: u32, mem: *mut c_void) -> i32;
        pub fn CreateEventW(
            attrs: *mut c_void,
            manual_reset: i32,
            initial_state: i32,
            name: *const u16,
        ) -> *mut c_void;
        pub fn SetEvent(handle: *mut c_void) -> i32;
        pub fn CloseHandle(handle: *mut c_void) -> i32;
        pub fn WaitForSingleObject(handle: *mut c_void, millis: u32) -> u32;
        pub fn GetModuleHandleExW(
            flags: u32,
            name: *const u16,
            out_module: *mut *mut c_void,
        ) -> i32;
        pub fn FreeLibrary(module: *mut c_void) -> i32;
        pub fn FreeLibraryAndExitThread(module: *mut c_void, exit_code: u32) -> !;
        pub fn CreateThread(
            attrs: *mut c_void,
            stack_size: usize,
            start: unsafe extern "system" fn(*mut c_void) -> u32,
            param: *mut c_void,
            flags: u32,
            thread_id: *mut u32,
        ) -> *mut c_void;
        pub fn GetCurrentThreadId() -> u32;
    }
}

#[cfg(windows)]
mod runtime {
    use super::*;
    use core::sync::atomic::AtomicPtr;

    unsafe extern "C" {
        fn ql_dx12_native_fences_pump();
    }

    #[repr(C)]
    struct FenceWorker {
        event: *mut c_void,
        thread: *mut c_void,
        module: *mut c_void,
        id: u32,
        stopping: AtomicI32,
        users: u32,
        self_cleanup: i32,
    }

    static WORKER_LOCK: os::SrwLock = os::SrwLock::new();
    static CURRENT_WORKER: AtomicPtr<FenceWorker> = AtomicPtr::new(ptr::null_mut());

    unsafe fn dispose_worker(worker: *mut FenceWorker) {
        unsafe {
            os::CloseHandle((*worker).thread);
            os::CloseHandle((*worker).event);
            os::heap_free(worker.cast());
        }
    }

    unsafe extern "system" fn pump_thread(argument: *mut c_void) -> u32 {
        let worker = argument.cast::<FenceWorker>();
        let module = unsafe { (*worker).module };
        while unsafe { (*worker).stopping.load(Ordering::SeqCst) == 0 } {
            unsafe { os::WaitForSingleObject((*worker).event, FENCE_POLL_MILLISECONDS) };
            if unsafe { (*worker).stopping.load(Ordering::SeqCst) == 0 } {
                unsafe { ql_dx12_native_fences_pump() };
            }
        }
        if unsafe { (*worker).self_cleanup != 0 } {
            unsafe { dispose_worker(worker) };
        }
        unsafe { os::FreeLibraryAndExitThread(module, 0) };
    }

    pub fn acquire() -> i32 {
        let mut status = S_OK;
        WORKER_LOCK.lock_exclusive();
        let worker = CURRENT_WORKER.load(Ordering::Relaxed);
        if !worker.is_null() {
            unsafe {
                if (*worker).users == u32::MAX || (*worker).stopping.load(Ordering::SeqCst) != 0 {
                    status = DXGI_ERROR_WAS_STILL_DRAWING;
                } else {
                    (*worker).users += 1;
                }
            }
            WORKER_LOCK.unlock_exclusive();
            return status;
        }
        let worker = unsafe { os::heap_alloc_zero(core::mem::size_of::<FenceWorker>()) }
            .cast::<FenceWorker>();
        if worker.is_null() {
            WORKER_LOCK.unlock_exclusive();
            return E_OUTOFMEMORY;
        }
        let event = unsafe { os::CreateEventW(ptr::null_mut(), 0, 0, ptr::null()) };
        let mut module = ptr::null_mut();
        let got_module = !event.is_null()
            && unsafe {
                os::GetModuleHandleExW(
                    os::GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS,
                    (pump_thread as *const ()).cast::<u16>(),
                    &mut module,
                ) != 0
            };
        if !got_module {
            if !event.is_null() {
                unsafe { os::CloseHandle(event) };
            }
            unsafe { os::heap_free(worker.cast()) };
            WORKER_LOCK.unlock_exclusive();
            return E_OUTOFMEMORY;
        }
        unsafe {
            (*worker).event = event;
            (*worker).module = module;
        }
        let mut tid = 0u32;
        let thread = unsafe {
            os::CreateThread(ptr::null_mut(), 0, pump_thread, worker.cast(), 0, &mut tid)
        };
        if thread.is_null() {
            unsafe {
                os::FreeLibrary(module);
                os::CloseHandle(event);
                os::heap_free(worker.cast());
            }
            status = E_OUTOFMEMORY;
        } else {
            unsafe {
                (*worker).thread = thread;
                (*worker).id = tid;
                (*worker).users = 1;
            }
            CURRENT_WORKER.store(worker, Ordering::Relaxed);
        }
        WORKER_LOCK.unlock_exclusive();
        status
    }

    pub fn release() -> i32 {
        WORKER_LOCK.lock_exclusive();
        let worker = CURRENT_WORKER.load(Ordering::Relaxed);
        if worker.is_null() || unsafe { (*worker).users == 0 } {
            WORKER_LOCK.unlock_exclusive();
            return E_INVALIDARG;
        }
        unsafe {
            if (*worker).users > 1 {
                (*worker).users -= 1;
                WORKER_LOCK.unlock_exclusive();
                return S_OK;
            }
            (*worker).stopping.store(1, Ordering::SeqCst);
            os::SetEvent((*worker).event);
            if os::GetCurrentThreadId() == (*worker).id {
                // Detach this generation; its thread retains its event and module through exit.
                (*worker).users = 0;
                (*worker).self_cleanup = 1;
                CURRENT_WORKER.store(ptr::null_mut(), Ordering::Relaxed);
                WORKER_LOCK.unlock_exclusive();
                return S_OK;
            }
            let thread = (*worker).thread;
            WORKER_LOCK.unlock_exclusive();
            if os::WaitForSingleObject(thread, FENCE_STOP_MILLISECONDS) != os::WAIT_OBJECT_0 {
                return DXGI_ERROR_WAS_STILL_DRAWING;
            }
            WORKER_LOCK.lock_exclusive();
            CURRENT_WORKER.store(ptr::null_mut(), Ordering::Relaxed);
            dispose_worker(worker);
            WORKER_LOCK.unlock_exclusive();
        }
        S_OK
    }

    pub fn wake() {
        WORKER_LOCK.lock_shared();
        let worker = CURRENT_WORKER.load(Ordering::Relaxed);
        if !worker.is_null() {
            unsafe { os::SetEvent((*worker).event) };
        }
        WORKER_LOCK.unlock_shared();
    }
}

/// Pure state-machine transition helper shared with host unit tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReleaseAction {
    Invalid,
    Decremented,
    SelfCleanupDetach,
    ExternalJoin,
}

#[derive(Debug)]
pub struct WorkerGeneration {
    pub id: u32,
    pub users: u32,
    pub stopping: AtomicI32,
    pub self_cleanup: bool,
}

impl WorkerGeneration {
    pub fn new(id: u32) -> Self {
        Self {
            id,
            users: 1,
            stopping: AtomicI32::new(0),
            self_cleanup: false,
        }
    }

    pub fn try_add_user(&mut self) -> i32 {
        if self.users == u32::MAX || self.stopping.load(Ordering::SeqCst) != 0 {
            DXGI_ERROR_WAS_STILL_DRAWING
        } else {
            self.users += 1;
            S_OK
        }
    }

    pub fn begin_release(&mut self, caller_thread_id: u32) -> ReleaseAction {
        if self.users == 0 {
            return ReleaseAction::Invalid;
        }
        if self.users > 1 {
            self.users -= 1;
            return ReleaseAction::Decremented;
        }
        self.stopping.store(1, Ordering::SeqCst);
        if caller_thread_id == self.id {
            self.users = 0;
            self.self_cleanup = true;
            ReleaseAction::SelfCleanupDetach
        } else {
            ReleaseAction::ExternalJoin
        }
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_fence_worker_acquire() -> i32 {
    #[cfg(windows)]
    {
        runtime::acquire()
    }
    #[cfg(not(windows))]
    {
        let _ = (
            FENCE_POLL_MILLISECONDS,
            FENCE_STOP_MILLISECONDS,
            E_OUTOFMEMORY,
            ptr::null::<c_void>(),
        );
        S_OK
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_fence_worker_release() -> i32 {
    #[cfg(windows)]
    {
        runtime::release()
    }
    #[cfg(not(windows))]
    {
        E_INVALIDARG
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn ql_dx12_fence_worker_wake() {
    #[cfg(windows)]
    {
        runtime::wake();
    }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;

    #[test]
    fn refcount_and_stopping_guard_behave_like_win32_worker() {
        let mut worker = WorkerGeneration::new(42);
        assert_eq!(worker.try_add_user(), S_OK);
        assert_eq!(worker.users, 2);
        assert_eq!(worker.begin_release(7), ReleaseAction::Decremented);
        assert_eq!(worker.users, 1);

        // External thread initiates join; stopping flag blocks new acquires while join is pending.
        assert_eq!(worker.begin_release(7), ReleaseAction::ExternalJoin);
        assert_eq!(worker.stopping.load(Ordering::SeqCst), 1);
        assert_eq!(worker.try_add_user(), DXGI_ERROR_WAS_STILL_DRAWING);
    }

    #[test]
    fn worker_thread_release_detaches_for_self_cleanup() {
        let mut worker = WorkerGeneration::new(99);
        assert_eq!(worker.begin_release(99), ReleaseAction::SelfCleanupDetach);
        assert!(worker.self_cleanup);
        assert_eq!(worker.users, 0);
        assert_eq!(worker.begin_release(99), ReleaseAction::Invalid);
    }

    #[test]
    fn saturating_user_limit_returns_still_drawing() {
        let mut worker = WorkerGeneration::new(1);
        worker.users = u32::MAX;
        assert_eq!(worker.try_add_user(), DXGI_ERROR_WAS_STILL_DRAWING);
    }
}
