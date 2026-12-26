//! Module: lightning.direct3d12_umd.backend_query
//! Purpose: Real Vulkan query pools; Rust retains exact device/generation ownership.
//! Created: 2026-12-25 (ported from `backend_query.c`)
//! Architecture: Owns VkQueryPool handles and optional persistent cache routing
//! tables with lock-free acquire/release publication of the backing cache owner.
use core::ffi::c_void;
use core::ptr;
use core::sync::atomic::{AtomicUsize, Ordering};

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
const VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO: u32 = 11;
const VK_QUERY_TYPE_OCCLUSION: u32 = 0;
const VK_QUERY_TYPE_PIPELINE_STATISTICS: u32 = 1;
const VK_QUERY_TYPE_TIMESTAMP: u32 = 2;
const VK_QUERY_TYPE_TRANSFORM_FEEDBACK_STREAM_EXT: u32 = 1_000_028_004;
const QLDX12_QUERY_STATISTICS_MASK: u32 = 0x7FF;

pub type VkGetDeviceProcAddr =
    unsafe extern "system" fn(device: usize, name: *const u8) -> *const c_void;
type VkCreateQueryPool = unsafe extern "system" fn(
    device: usize,
    info: *const VkQueryPoolCreateInfo,
    allocator: *const c_void,
    out_pool: *mut u64,
) -> i32;
type VkDestroyQueryPool =
    unsafe extern "system" fn(device: usize, pool: u64, allocator: *const c_void);
pub type QueryCacheCreate = unsafe extern "C" fn(
    context: usize,
    bytes: u64,
    buffer_owner: *mut usize,
    buffer: *mut u64,
) -> i32;

#[repr(C)]
struct VkQueryPoolCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    query_type: u32,
    query_count: u32,
    pipeline_statistics: u32,
}

const _: () = assert!(core::mem::size_of::<VkQueryPoolCreateInfo>() == 32);

#[repr(C)]
struct QueryOwner {
    device: usize,
    pool: u64,
    destroy: VkDestroyQueryPool,
    kind: u32,
    count: u32,
    cache_owner: AtomicUsize,
    cache: u64,
    cache_address: u64,
    cache_routes: *mut u8,
}

#[cfg(windows)]
unsafe extern "C" {
    fn ql_dx12_buffer_destroy(owner: usize);
    fn ql_dx12_buffer_address(
        owner: usize,
        device: usize,
        offset: u64,
        bytes: u64,
        address: *mut u64,
    ) -> i32;
    fn ql_dx12_buffer_memory_allocation(
        owner: usize,
        bytes: *mut u64,
        memory_type: *mut u32,
    ) -> i32;
}

#[cfg(not(windows))]
unsafe fn ql_dx12_buffer_destroy(_owner: usize) {}

#[cfg(not(windows))]
unsafe fn ql_dx12_buffer_address(
    owner: usize,
    _device: usize,
    offset: u64,
    _bytes: u64,
    address: *mut u64,
) -> i32 {
    if owner == 0 || address.is_null() {
        return E_INVALIDARG;
    }
    unsafe { address.write((owner as u64).wrapping_add(offset)) };
    S_OK
}

#[cfg(not(windows))]
unsafe fn ql_dx12_buffer_memory_allocation(
    owner: usize,
    bytes: *mut u64,
    memory_type: *mut u32,
) -> i32 {
    if owner == 0 || bytes.is_null() || memory_type.is_null() {
        return 0;
    }
    unsafe {
        bytes.write(4096);
        memory_type.write(1);
    }
    1
}

#[cfg(windows)]
unsafe fn alloc_zeroed_bytes(bytes: usize) -> *mut u8 {
    const HEAP_ZERO_MEMORY: u32 = 0x0000_0008;
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn HeapAlloc(heap: *mut c_void, flags: u32, bytes: usize) -> *mut c_void;
    }
    unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, bytes).cast() }
}

#[cfg(windows)]
unsafe fn free_bytes(ptr: *mut u8, _bytes: usize) {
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
unsafe fn alloc_zeroed_bytes(bytes: usize) -> *mut u8 {
    let Ok(layout) = core::alloc::Layout::from_size_align(bytes.max(1), 8) else {
        return ptr::null_mut();
    };
    unsafe { std::alloc::alloc_zeroed(layout) }
}

#[cfg(all(not(windows), feature = "std"))]
unsafe fn free_bytes(ptr: *mut u8, bytes: usize) {
    if ptr.is_null() {
        return;
    }
    if let Ok(layout) = core::alloc::Layout::from_size_align(bytes.max(1), 8) {
        unsafe { std::alloc::dealloc(ptr, layout) };
    }
}

#[cfg(all(not(windows), not(feature = "std")))]
unsafe fn alloc_zeroed_bytes(_bytes: usize) -> *mut u8 {
    ptr::null_mut()
}

#[cfg(all(not(windows), not(feature = "std")))]
unsafe fn free_bytes(_ptr: *mut u8, _bytes: usize) {}

pub const fn query_stride(kind: u32) -> u32 {
    match kind {
        2 => 88,
        3 => 16,
        _ => 8,
    }
}

fn query_status(status: i32) -> i32 {
    match status {
        VK_SUCCESS => S_OK,
        VK_ERROR_DEVICE_LOST => DXGI_ERROR_DEVICE_REMOVED,
        VK_ERROR_OUT_OF_HOST_MEMORY | VK_ERROR_OUT_OF_DEVICE_MEMORY => E_OUTOFMEMORY,
        _ => E_FAIL,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_heap_create(
    device: usize,
    get: Option<VkGetDeviceProcAddr>,
    kind: u32,
    count: u32,
    output: *mut usize,
) -> i32 {
    let Some(get) = get else {
        return E_INVALIDARG;
    };
    if device == 0 || output.is_null() || kind > 3 || count == 0 {
        return E_INVALIDARG;
    }
    let create_ptr = unsafe { get(device, b"vkCreateQueryPool\0".as_ptr()) };
    let destroy_ptr = unsafe { get(device, b"vkDestroyQueryPool\0".as_ptr()) };
    if create_ptr.is_null() || destroy_ptr.is_null() {
        return E_NOINTERFACE;
    }
    let create: VkCreateQueryPool = unsafe { core::mem::transmute(create_ptr) };
    let destroy: VkDestroyQueryPool = unsafe { core::mem::transmute(destroy_ptr) };

    let owner = unsafe { alloc_zeroed_bytes(core::mem::size_of::<QueryOwner>()) }.cast::<QueryOwner>();
    if owner.is_null() {
        return E_OUTOFMEMORY;
    }

    let query_type = match kind {
        0 => VK_QUERY_TYPE_OCCLUSION,
        1 => VK_QUERY_TYPE_TIMESTAMP,
        2 => VK_QUERY_TYPE_PIPELINE_STATISTICS,
        _ => VK_QUERY_TYPE_TRANSFORM_FEEDBACK_STREAM_EXT,
    };
    let info = VkQueryPoolCreateInfo {
        s_type: VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        query_type,
        query_count: count,
        pipeline_statistics: if kind == 2 {
            QLDX12_QUERY_STATISTICS_MASK
        } else {
            0
        },
    };
    let mut pool = 0u64;
    let status = unsafe { create(device, &info, ptr::null(), &mut pool) };
    if status != VK_SUCCESS {
        unsafe { free_bytes(owner.cast(), core::mem::size_of::<QueryOwner>()) };
        return query_status(status);
    }
    if pool == 0 {
        unsafe { free_bytes(owner.cast(), core::mem::size_of::<QueryOwner>()) };
        return E_FAIL;
    }

    unsafe {
        owner.write(QueryOwner {
            device,
            pool,
            destroy,
            kind,
            count,
            cache_owner: AtomicUsize::new(0),
            cache: 0,
            cache_address: 0,
            cache_routes: ptr::null_mut(),
        });
        output.write(owner as usize);
    }
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_heap_destroy(handle: usize) {
    let owner = handle as *mut QueryOwner;
    if !owner.is_null() {
        unsafe {
            ((*owner).destroy)((*owner).device, (*owner).pool, ptr::null());
            let cache = (*owner).cache_owner.load(Ordering::Acquire);
            if cache != 0 {
                ql_dx12_buffer_destroy(cache);
            }
            free_bytes((*owner).cache_routes, (*owner).count as usize);
            free_bytes(owner.cast(), core::mem::size_of::<QueryOwner>());
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_pool(
    handle: usize,
    device: usize,
    kind: u32,
    count: u32,
) -> u64 {
    let owner = handle as *const QueryOwner;
    if owner.is_null() {
        return 0;
    }
    let owner = unsafe { &*owner };
    if owner.device == device && owner.kind == kind && owner.count == count {
        owner.pool
    } else {
        0
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_enable_cache(
    handle: usize,
    device: usize,
    context: usize,
    create: Option<QueryCacheCreate>,
) -> i32 {
    let owner = handle as *mut QueryOwner;
    let Some(create) = create else {
        return E_INVALIDARG;
    };
    if owner.is_null() {
        return E_INVALIDARG;
    }
    let owner = unsafe { &mut *owner };
    if owner.device != device || !matches!(owner.kind, 0 | 2 | 3) {
        return E_INVALIDARG;
    }
    if owner.cache_owner.load(Ordering::Acquire) != 0 {
        return S_OK;
    }
    let routes = unsafe { alloc_zeroed_bytes(owner.count as usize) };
    if routes.is_null() {
        return E_OUTOFMEMORY;
    }
    let mut buffer_owner = 0usize;
    let mut buffer = 0u64;
    let mut address = 0u64;
    let bytes = u64::from(owner.count) * u64::from(query_stride(owner.kind));
    let mut status = unsafe { create(context, bytes, &mut buffer_owner, &mut buffer) };
    if status >= 0 {
        status = unsafe { ql_dx12_buffer_address(buffer_owner, device, 0, bytes, &mut address) };
    }
    if status < 0 {
        if buffer_owner != 0 {
            unsafe { ql_dx12_buffer_destroy(buffer_owner) };
        }
        unsafe { free_bytes(routes, owner.count as usize) };
        return status;
    }
    owner.cache = buffer;
    owner.cache_address = address;
    owner.cache_routes = routes;
    owner.cache_owner.store(buffer_owner, Ordering::Release);
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_cache_view(
    handle: usize,
    device: usize,
    buffer: *mut u64,
    address: *mut u64,
) -> i32 {
    let owner = handle as *const QueryOwner;
    if owner.is_null() || buffer.is_null() || address.is_null() {
        return 0;
    }
    let owner = unsafe { &*owner };
    if owner.device != device || owner.cache_owner.load(Ordering::Acquire) == 0 {
        return 0;
    }
    unsafe {
        buffer.write(owner.cache);
        address.write(owner.cache_address);
    }
    1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_cache_route(handle: usize, index: u32) -> i32 {
    let owner = handle as *const QueryOwner;
    if owner.is_null() {
        return 0;
    }
    let owner = unsafe { &*owner };
    if owner.cache_routes.is_null() || index >= owner.count {
        return 0;
    }
    i32::from(unsafe { *owner.cache_routes.add(index as usize) != 0 })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_cache_submit(handle: usize, index: u32) {
    let owner = handle as *mut QueryOwner;
    if owner.is_null() {
        return;
    }
    let owner = unsafe { &*owner };
    if !owner.cache_routes.is_null() && index < owner.count {
        unsafe { *owner.cache_routes.add(index as usize) = 1 };
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_query_cache_allocation(
    handle: usize,
    bytes: *mut u64,
    memory_type: *mut u32,
) -> i32 {
    let owner = handle as *const QueryOwner;
    if owner.is_null() {
        return 0;
    }
    let cache = unsafe { (*owner).cache_owner.load(Ordering::Acquire) };
    if cache == 0 {
        return 0;
    }
    unsafe { ql_dx12_buffer_memory_allocation(cache, bytes, memory_type) }
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};

    static CREATED_TYPE: AtomicU32 = AtomicU32::new(0);
    static CREATED_STATS: AtomicU32 = AtomicU32::new(0);
    static DESTROYED: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn mock_create(
        _device: usize,
        info: *const VkQueryPoolCreateInfo,
        _alloc: *const c_void,
        out: *mut u64,
    ) -> i32 {
        unsafe {
            assert_eq!((*info).s_type, VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO);
            CREATED_TYPE.store((*info).query_type, Ordering::SeqCst);
            CREATED_STATS.store((*info).pipeline_statistics, Ordering::SeqCst);
            out.write(0x9001);
        }
        VK_SUCCESS
    }

    unsafe extern "system" fn mock_destroy(_device: usize, pool: u64, _alloc: *const c_void) {
        assert_eq!(pool, 0x9001);
        DESTROYED.fetch_add(1, Ordering::SeqCst);
    }

    unsafe extern "system" fn mock_get(_device: usize, name: *const u8) -> *const c_void {
        let s = unsafe { core::ffi::CStr::from_ptr(name.cast()) }.to_bytes();
        match s {
            b"vkCreateQueryPool" => mock_create as *const c_void,
            b"vkDestroyQueryPool" => mock_destroy as *const c_void,
            _ => ptr::null(),
        }
    }

    unsafe extern "C" fn mock_cache_create(
        _ctx: usize,
        bytes: u64,
        owner: *mut usize,
        buffer: *mut u64,
    ) -> i32 {
        assert_eq!(bytes, 4 * 88);
        unsafe {
            owner.write(0xCAFE_0000);
            buffer.write(0xBEEF);
        }
        S_OK
    }

    #[test]
    fn query_heap_and_cache_routing_lifecycle() {
        let mut handle = 0usize;
        assert_eq!(
            unsafe { ql_dx12_vk_query_heap_create(0x100, Some(mock_get), 4, 4, &mut handle) },
            E_INVALIDARG
        );
        assert_eq!(
            unsafe { ql_dx12_vk_query_heap_create(0x100, Some(mock_get), 2, 4, &mut handle) },
            S_OK
        );
        assert_eq!(CREATED_TYPE.load(Ordering::SeqCst), VK_QUERY_TYPE_PIPELINE_STATISTICS);
        assert_eq!(CREATED_STATS.load(Ordering::SeqCst), QLDX12_QUERY_STATISTICS_MASK);
        assert_eq!(unsafe { ql_dx12_vk_query_pool(handle, 0x100, 2, 4) }, 0x9001);
        assert_eq!(unsafe { ql_dx12_vk_query_pool(handle, 0x100, 1, 4) }, 0);

        assert_eq!(
            unsafe { ql_dx12_vk_query_enable_cache(handle, 0x100, 0, Some(mock_cache_create)) },
            S_OK
        );
        let (mut buf, mut addr) = (0u64, 0u64);
        assert_eq!(unsafe { ql_dx12_vk_query_cache_view(handle, 0x100, &mut buf, &mut addr) }, 1);
        assert_eq!(buf, 0xBEEF);
        assert_eq!(addr, 0xCAFE_0000);

        assert_eq!(unsafe { ql_dx12_vk_query_cache_route(handle, 2) }, 0);
        unsafe { ql_dx12_vk_query_cache_submit(handle, 2) };
        assert_eq!(unsafe { ql_dx12_vk_query_cache_route(handle, 2) }, 1);
        assert_eq!(unsafe { ql_dx12_vk_query_cache_route(handle, 4) }, 0);

        let (mut alloc_bytes, mut mem_type) = (0u64, 0u32);
        assert_eq!(
            unsafe { ql_dx12_vk_query_cache_allocation(handle, &mut alloc_bytes, &mut mem_type) },
            1
        );
        assert_eq!((alloc_bytes, mem_type), (4096, 1));

        let before = DESTROYED.load(Ordering::SeqCst);
        unsafe { ql_dx12_vk_query_heap_destroy(handle) };
        assert_eq!(DESTROYED.load(Ordering::SeqCst), before + 1);
    }
}
