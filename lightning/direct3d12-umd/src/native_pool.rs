//! Module: lightning.direct3d12_umd.native_pool
//! Purpose: Create, reset and retire a real selected-device native allocator pool.
//! Created: 2026-12-25 (ported from `native_pool.c`)
//! Architecture: Rust retains the device parent and excludes concurrent allocator
//! use. Native copy lists borrow this actual pool; Rust list/queue leases block
//! reset/destruction while command buffers or recorded references remain live.
use core::ffi::c_void;
use core::ptr;

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;

const VK_SUCCESS: i32 = 0;
const VK_ERROR_OUT_OF_HOST_MEMORY: i32 = -1;
const VK_ERROR_OUT_OF_DEVICE_MEMORY: i32 = -2;
const VK_ERROR_DEVICE_LOST: i32 = -4;
const VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO: u32 = 39;

pub type VkGetDeviceProcAddr =
    unsafe extern "system" fn(device: usize, name: *const u8) -> *const c_void;
type VkCreateCommandPool = unsafe extern "system" fn(
    device: usize,
    info: *const VkCommandPoolCreateInfo,
    allocator: *const c_void,
    out_pool: *mut u64,
) -> i32;
type VkResetCommandPool =
    unsafe extern "system" fn(device: usize, pool: u64, flags: u32) -> i32;
type VkDestroyCommandPool =
    unsafe extern "system" fn(device: usize, pool: u64, allocator: *const c_void);

#[repr(C)]
struct VkCommandPoolCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    queue_family_index: u32,
}

const _: () = assert!(core::mem::size_of::<VkCommandPoolCreateInfo>() == 24);

#[repr(C)]
struct NativePoolOwner {
    device: usize,
    pool: u64,
    reset: VkResetCommandPool,
    destroy: VkDestroyCommandPool,
}

pub(crate) const fn vk_result_to_hresult(result: i32) -> i32 {
    match result {
        VK_SUCCESS => S_OK,
        VK_ERROR_OUT_OF_HOST_MEMORY | VK_ERROR_OUT_OF_DEVICE_MEMORY => E_OUTOFMEMORY,
        VK_ERROR_DEVICE_LOST => DXGI_ERROR_DEVICE_REMOVED,
        _ => E_FAIL,
    }
}

#[cfg(windows)]
pub(crate) unsafe fn alloc_zeroed_bytes(bytes: usize) -> *mut u8 {
    const HEAP_ZERO_MEMORY: u32 = 0x0000_0008;
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn HeapAlloc(heap: *mut c_void, flags: u32, bytes: usize) -> *mut c_void;
    }
    unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, bytes).cast() }
}

#[cfg(windows)]
pub(crate) unsafe fn free_bytes(ptr: *mut u8, _bytes: usize) {
    if ptr.is_null() {
        return;
    }
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn HeapFree(heap: *mut c_void, flags: u32, mem: *mut c_void) -> i32;
    }
    unsafe {
        HeapFree(GetProcessHeap(), 0, ptr.cast());
    }
}

#[cfg(all(not(windows), feature = "std"))]
pub(crate) unsafe fn alloc_zeroed_bytes(bytes: usize) -> *mut u8 {
    let Ok(layout) = core::alloc::Layout::from_size_align(bytes.max(1), 8) else {
        return ptr::null_mut();
    };
    unsafe { std::alloc::alloc_zeroed(layout) }
}

#[cfg(all(not(windows), feature = "std"))]
pub(crate) unsafe fn free_bytes(ptr: *mut u8, bytes: usize) {
    if ptr.is_null() {
        return;
    }
    if let Ok(layout) = core::alloc::Layout::from_size_align(bytes.max(1), 8) {
        unsafe { std::alloc::dealloc(ptr, layout) };
    }
}

#[cfg(all(not(windows), not(feature = "std")))]
pub(crate) unsafe fn alloc_zeroed_bytes(_bytes: usize) -> *mut u8 {
    ptr::null_mut()
}

#[cfg(all(not(windows), not(feature = "std")))]
pub(crate) unsafe fn free_bytes(_ptr: *mut u8, _bytes: usize) {}

#[cfg(windows)]
pub(crate) unsafe fn alloc_zeroed<T>() -> *mut T {
    unsafe { alloc_zeroed_bytes(core::mem::size_of::<T>()).cast() }
}

#[cfg(windows)]
pub(crate) unsafe fn free_mem<T>(ptr: *mut T) {
    unsafe { free_bytes(ptr.cast(), core::mem::size_of::<T>()) };
}

#[cfg(all(not(windows), feature = "std"))]
pub(crate) unsafe fn alloc_zeroed<T>() -> *mut T {
    let layout = core::alloc::Layout::new::<T>();
    unsafe { std::alloc::alloc_zeroed(layout).cast() }
}

#[cfg(all(not(windows), feature = "std"))]
pub(crate) unsafe fn free_mem<T>(ptr: *mut T) {
    if ptr.is_null() {
        return;
    }
    let layout = core::alloc::Layout::new::<T>();
    unsafe { std::alloc::dealloc(ptr.cast(), layout) };
}

#[cfg(all(not(windows), not(feature = "std")))]
pub(crate) unsafe fn alloc_zeroed<T>() -> *mut T {
    ptr::null_mut()
}

#[cfg(all(not(windows), not(feature = "std")))]
pub(crate) unsafe fn free_mem<T>(_ptr: *mut T) {}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pool_construct(
    device: usize,
    family: u32,
    get: Option<VkGetDeviceProcAddr>,
    output: *mut usize,
) -> i32 {
    let Some(get) = get else {
        return E_INVALIDARG;
    };
    if device == 0 || output.is_null() {
        return E_INVALIDARG;
    }
    let owner = unsafe { alloc_zeroed::<NativePoolOwner>() };
    if owner.is_null() {
        return E_OUTOFMEMORY;
    }

    // Resolve the destructor before creation so no failure path can strand a pool.
    let create_ptr = unsafe { get(device, b"vkCreateCommandPool\0".as_ptr()) };
    let reset_ptr = unsafe { get(device, b"vkResetCommandPool\0".as_ptr()) };
    let destroy_ptr = unsafe { get(device, b"vkDestroyCommandPool\0".as_ptr()) };
    if create_ptr.is_null() || reset_ptr.is_null() || destroy_ptr.is_null() {
        unsafe { free_mem(owner) };
        return E_NOINTERFACE;
    }

    let create: VkCreateCommandPool = unsafe { core::mem::transmute(create_ptr) };
    let reset: VkResetCommandPool = unsafe { core::mem::transmute(reset_ptr) };
    let destroy: VkDestroyCommandPool = unsafe { core::mem::transmute(destroy_ptr) };

    let info = VkCommandPoolCreateInfo {
        s_type: VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        queue_family_index: family,
    };
    let mut pool = 0u64;
    let result = unsafe { create(device, &info, ptr::null(), &mut pool) };
    if result != VK_SUCCESS || pool == 0 {
        unsafe { free_mem(owner) };
        return if result == VK_SUCCESS {
            E_FAIL
        } else {
            vk_result_to_hresult(result)
        };
    }

    unsafe {
        owner.write(NativePoolOwner {
            device,
            pool,
            reset,
            destroy,
        });
        output.write(owner as usize);
    }
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pool_reset(opaque: usize) -> i32 {
    let owner = opaque as *mut NativePoolOwner;
    if owner.is_null() {
        return E_INVALIDARG;
    }
    let owner = unsafe { &*owner };
    vk_result_to_hresult(unsafe { (owner.reset)(owner.device, owner.pool, 0) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pool_destroy(opaque: usize) {
    let owner = opaque as *mut NativePoolOwner;
    if !owner.is_null() {
        unsafe {
            ((*owner).destroy)((*owner).device, (*owner).pool, ptr::null());
            free_mem(owner);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_native_pool_view(
    opaque: usize,
    expected: usize,
    pool: *mut u64,
) -> i32 {
    let owner = opaque as *const NativePoolOwner;
    if owner.is_null() || pool.is_null() {
        return 0;
    }
    let owner = unsafe { &*owner };
    if owner.device != expected || owner.pool == 0 {
        return 0;
    }
    unsafe { pool.write(owner.pool) };
    1
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};

    static RESETS: AtomicU32 = AtomicU32::new(0);
    static DESTROYS: AtomicU32 = AtomicU32::new(0);
    static LAST_FAMILY: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn mock_create(
        _device: usize,
        info: *const VkCommandPoolCreateInfo,
        _alloc: *const c_void,
        out: *mut u64,
    ) -> i32 {
        unsafe {
            assert_eq!((*info).s_type, VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO);
            LAST_FAMILY.store((*info).queue_family_index, Ordering::SeqCst);
            if (*info).queue_family_index == 99 {
                out.write(0xDEAD);
                return VK_ERROR_DEVICE_LOST;
            }
            out.write(0x5001);
        }
        VK_SUCCESS
    }

    unsafe extern "system" fn mock_reset(_device: usize, pool: u64, flags: u32) -> i32 {
        assert_eq!(pool, 0x5001);
        assert_eq!(flags, 0);
        RESETS.fetch_add(1, Ordering::SeqCst);
        VK_SUCCESS
    }

    unsafe extern "system" fn mock_destroy(_device: usize, pool: u64, _alloc: *const c_void) {
        assert_eq!(pool, 0x5001);
        DESTROYS.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "system" fn mock_get(_device: usize, name: *const u8) -> *const c_void {
        let s = unsafe { core::ffi::CStr::from_ptr(name.cast()) }.to_bytes();
        match s {
            b"vkCreateCommandPool" => mock_create as *const c_void,
            b"vkResetCommandPool" => mock_reset as *const c_void,
            b"vkDestroyCommandPool" => mock_destroy as *const c_void,
            _ => ptr::null(),
        }
    }

    #[test]
    fn construct_view_reset_and_destroy_pool_cleanly() {
        let mut handle = 0usize;
        assert_eq!(
            unsafe { ql_dx12_native_pool_construct(0, 0, Some(mock_get), &mut handle) },
            E_INVALIDARG
        );
        assert_eq!(
            unsafe { ql_dx12_native_pool_construct(0x1234, 99, Some(mock_get), &mut handle) },
            DXGI_ERROR_DEVICE_REMOVED
        );
        assert_eq!(handle, 0);

        let before_reset = RESETS.load(Ordering::SeqCst);
        let before_destroy = DESTROYS.load(Ordering::SeqCst);
        assert_eq!(
            unsafe { ql_dx12_native_pool_construct(0x1234, 3, Some(mock_get), &mut handle) },
            S_OK
        );
        assert_ne!(handle, 0);
        assert_eq!(LAST_FAMILY.load(Ordering::SeqCst), 3);

        let mut pool = 0u64;
        assert_eq!(unsafe { ql_dx12_native_pool_view(handle, 0x9999, &mut pool) }, 0);
        assert_eq!(unsafe { ql_dx12_native_pool_view(handle, 0x1234, &mut pool) }, 1);
        assert_eq!(pool, 0x5001);

        assert_eq!(unsafe { ql_dx12_native_pool_reset(handle) }, S_OK);
        assert_eq!(RESETS.load(Ordering::SeqCst), before_reset + 1);

        unsafe { ql_dx12_native_pool_destroy(handle) };
        assert_eq!(DESTROYS.load(Ordering::SeqCst), before_destroy + 1);
    }
}
