//! Module: lightning.direct3d12_umd.backend_compute
//! Purpose: Create and clean up genuine Vulkan compute pipelines with exact ownership.
//! Created: 2026-12-25 (ported from `backend_compute.c`)
//! Architecture: Thin official Vulkan 1.0 ABI with compile-time layout assertions
//! verified against `vulkan_core.h`; native Rust owns typed leases, shader admission,
//! and publication. Each baked pipeline retains its immutable driver pipeline cache.
use core::ffi::c_void;
use core::mem::{offset_of, size_of};
use core::ptr;

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const E_OUTOFMEMORY: i32 = 0x8007_000Eu32 as i32;
const E_NOINTERFACE: i32 = 0x8000_4002u32 as i32;
const E_FAIL: i32 = 0x8000_4005u32 as i32;
const DXGI_ERROR_MORE_DATA: i32 = 0x887A_0003u32 as i32;
const DXGI_ERROR_DEVICE_REMOVED: i32 = 0x887A_0005u32 as i32;

const VK_SUCCESS: i32 = 0;
const VK_INCOMPLETE: i32 = 5;
const VK_ERROR_OUT_OF_HOST_MEMORY: i32 = -1;
const VK_ERROR_OUT_OF_DEVICE_MEMORY: i32 = -2;
const VK_ERROR_DEVICE_LOST: i32 = -4;

const VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO: u32 = 17;
const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: u32 = 18;
const VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO: u32 = 29;
const VK_SHADER_STAGE_COMPUTE_BIT: u32 = 0x0000_0020;

pub type VkGetDeviceProcAddr =
    unsafe extern "system" fn(device: usize, name: *const u8) -> *const c_void;
type VkCreatePipelineCache = unsafe extern "system" fn(
    device: usize,
    info: *const VkPipelineCacheCreateInfo,
    allocator: *const c_void,
    out_cache: *mut u64,
) -> i32;
type VkDestroyPipelineCache =
    unsafe extern "system" fn(device: usize, cache: u64, allocator: *const c_void);
type VkGetPipelineCacheData = unsafe extern "system" fn(
    device: usize,
    cache: u64,
    size: *mut usize,
    data: *mut c_void,
) -> i32;
type VkCreateComputePipelines = unsafe extern "system" fn(
    device: usize,
    cache: u64,
    count: u32,
    infos: *const VkComputePipelineCreateInfo,
    allocator: *const c_void,
    out_pipelines: *mut u64,
) -> i32;
type VkDestroyPipeline =
    unsafe extern "system" fn(device: usize, pipeline: u64, allocator: *const c_void);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DescriptorWindow {
    pub first: u16,
    pub count: u16,
    pub bits: [u64; 2],
}
const _: () = assert!(size_of::<DescriptorWindow>() == 24);

#[repr(C)]
struct VkPipelineCacheCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    initial_data_size: usize,
    p_initial_data: *const c_void,
}

#[repr(C)]
struct VkPipelineShaderStageCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: u32,
    module: u64,
    p_name: *const u8,
    p_specialization_info: *const c_void,
}

#[repr(C)]
struct VkComputePipelineCreateInfo {
    s_type: u32,
    p_next: *const c_void,
    flags: u32,
    stage: VkPipelineShaderStageCreateInfo,
    layout: u64,
    base_pipeline_handle: u64,
    base_pipeline_index: i32,
}

const _: () = {
    assert!(size_of::<VkPipelineCacheCreateInfo>() == 40);
    assert!(offset_of!(VkPipelineCacheCreateInfo, initial_data_size) == 24);
    assert!(offset_of!(VkPipelineCacheCreateInfo, p_initial_data) == 32);
    assert!(size_of::<VkPipelineShaderStageCreateInfo>() == 48);
    assert!(offset_of!(VkPipelineShaderStageCreateInfo, stage) == 20);
    assert!(offset_of!(VkPipelineShaderStageCreateInfo, module) == 24);
    assert!(offset_of!(VkPipelineShaderStageCreateInfo, p_name) == 32);
    assert!(size_of::<VkComputePipelineCreateInfo>() == 96);
    assert!(offset_of!(VkComputePipelineCreateInfo, stage) == 24);
    assert!(offset_of!(VkComputePipelineCreateInfo, layout) == 72);
    assert!(offset_of!(VkComputePipelineCreateInfo, base_pipeline_handle) == 80);
    assert!(offset_of!(VkComputePipelineCreateInfo, base_pipeline_index) == 88);
};

#[derive(Clone, Copy)]
struct PipelineCache {
    device: usize,
    value: u64,
    destroy: Option<VkDestroyPipelineCache>,
    data: Option<VkGetPipelineCacheData>,
}

impl Default for PipelineCache {
    fn default() -> Self {
        Self {
            device: 0,
            value: 0,
            destroy: None,
            data: None,
        }
    }
}

struct ComputeOwner {
    cache: PipelineCache,
    shader_comment: usize,
    device: usize,
    pipeline: u64,
    root_layout: u64,
    null_cbv: usize,
    specialized: usize,
    bounds_mask: u64,
    counter_bindings: u64,
    descriptor_counts: [u32; 4],
    storage_image_count: u32,
    texel_count: u32,
    storage_texel_count: u32,
    array_counts: [u32; 64],
    windows: [DescriptorWindow; 256],
    bounds_layout: u64,
    uniform_layout: u64,
    uniform_bindings: u32,
    root_words: u32,
    destroy: VkDestroyPipeline,
}

#[cfg(windows)]
unsafe extern "C" {
    fn ql_dx12_vk_layout_view(owner: usize, expected: usize, layout: *mut u64) -> i32;
    fn ql_dx12_vk_layout_destroy(owner: usize);
    fn ql_dx12_vk_layout_constants(
        owner: usize,
        expected: usize,
        layout: *mut u64,
        words: *mut u32,
    ) -> i32;
    fn ql_dx12_vk_layout_null_cbv(layout: usize, expected: usize, buffer: *mut usize) -> i32;
    fn ql_dx12_vk_layout_uniform_set(
        layout: usize,
        expected: usize,
        out_set: *mut u64,
        bindings: *mut u32,
    ) -> i32;
    fn ql_dx12_vk_layout_resource_counts(layout: usize, expected: usize, counts: *mut u32) -> i32;
    fn ql_dx12_vk_layout_storage_image_count(layout: usize, expected: usize, count: *mut u32)
        -> i32;
    fn ql_dx12_vk_layout_texel_count(layout: usize, expected: usize, count: *mut u32) -> i32;
    fn ql_dx12_vk_layout_storage_texel_count(layout: usize, expected: usize, count: *mut u32)
        -> i32;
    fn ql_dx12_vk_layout_bounds(layout: usize, expected: usize, out_set: *mut u64) -> i32;
    fn ql_dx12_vk_layout_add_compute_windows_counters(
        layout: usize,
        device: usize,
        get: VkGetDeviceProcAddr,
        limits: *const c_void,
        usage: *const u64,
        arrays: *const u32,
        storage_images: u64,
        shadow: u64,
        windows: *const DescriptorWindow,
        counters: u64,
        out_specialized: *mut usize,
    ) -> i32;
    fn ql_dx12_vk_shader_view(owner: usize, expected: usize, module: *mut u64) -> i32;
    fn ql_dx12_vk_shader_destroy(owner: usize);
    fn ql_dx12_vk_shader_counter_bindings(owner: usize, counters: *mut u64) -> i32;
    fn ql_dx12_vk_shader_storage_images(owner: usize, device: usize, images: *mut u64) -> i32;
    fn ql_dx12_vk_shader_compute_bindings(owner: usize, device: usize, usage: *mut u64) -> i32;
    fn ql_dx12_vk_shader_descriptor_arrays(owner: usize, device: usize, arrays: *mut u32) -> i32;
    fn ql_dx12_vk_shader_buffer_namespaces(owner: usize, device: usize, shadow: *mut u64) -> i32;
    fn ql_dx12_vk_shader_descriptor_windows(
        owner: usize,
        device: usize,
        shadow: u64,
        windows: *mut DescriptorWindow,
    ) -> i32;
    fn ql_dx12_vk_shader_with_descriptor_windows(
        owner: usize,
        device: usize,
        get: VkGetDeviceProcAddr,
        shadow: u64,
        windows: *const DescriptorWindow,
        out_view: *mut usize,
    ) -> i32;
    fn ql_dx12_vk_shader_comment_retain(owner: usize, device: usize) -> usize;
    fn ql_dx12_shader_comment_release(comment: usize);
    fn ql_dx12_shader_comments(
        count: u32,
        comments: *const usize,
        buffer: *mut u16,
        characters: *mut usize,
    ) -> i32;
    fn ql_dx12_shader_cache_data(comment: usize, bytes: *mut usize, data: *mut c_void) -> i32;
}

#[cfg(not(windows))]
mod host_stubs {
    use super::*;
    pub unsafe fn ql_dx12_vk_layout_view(owner: usize, _expected: usize, layout: *mut u64) -> i32 {
        if owner == 0 {
            return E_INVALIDARG;
        }
        unsafe { layout.write(owner as u64) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_destroy(_owner: usize) {}
    pub unsafe fn ql_dx12_vk_layout_constants(
        owner: usize,
        _expected: usize,
        layout: *mut u64,
        words: *mut u32,
    ) -> i32 {
        unsafe {
            layout.write(owner as u64);
            words.write(4);
        }
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_null_cbv(
        _layout: usize,
        _expected: usize,
        buffer: *mut usize,
    ) -> i32 {
        unsafe { buffer.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_uniform_set(
        _layout: usize,
        _expected: usize,
        out_set: *mut u64,
        bindings: *mut u32,
    ) -> i32 {
        unsafe {
            out_set.write(0);
            bindings.write(0);
        }
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_resource_counts(
        _layout: usize,
        _expected: usize,
        counts: *mut u32,
    ) -> i32 {
        unsafe { ptr::write_bytes(counts, 0, 4) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_storage_image_count(
        _layout: usize,
        _expected: usize,
        count: *mut u32,
    ) -> i32 {
        unsafe { count.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_texel_count(
        _layout: usize,
        _expected: usize,
        count: *mut u32,
    ) -> i32 {
        unsafe { count.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_storage_texel_count(
        _layout: usize,
        _expected: usize,
        count: *mut u32,
    ) -> i32 {
        unsafe { count.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_layout_bounds(
        _layout: usize,
        _expected: usize,
        out_set: *mut u64,
    ) -> i32 {
        unsafe { out_set.write(0) };
        S_OK
    }
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn ql_dx12_vk_layout_add_compute_windows_counters(
        _layout: usize,
        _device: usize,
        _get: VkGetDeviceProcAddr,
        _limits: *const c_void,
        _usage: *const u64,
        _arrays: *const u32,
        _storage_images: u64,
        _shadow: u64,
        _windows: *const DescriptorWindow,
        _counters: u64,
        out_specialized: *mut usize,
    ) -> i32 {
        unsafe { out_specialized.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_view(owner: usize, _expected: usize, module: *mut u64) -> i32 {
        if owner == 0 {
            return E_INVALIDARG;
        }
        unsafe { module.write(owner as u64) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_destroy(_owner: usize) {}
    pub unsafe fn ql_dx12_vk_shader_counter_bindings(_owner: usize, counters: *mut u64) -> i32 {
        unsafe { counters.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_storage_images(
        _owner: usize,
        _device: usize,
        images: *mut u64,
    ) -> i32 {
        unsafe { images.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_compute_bindings(
        _owner: usize,
        _device: usize,
        usage: *mut u64,
    ) -> i32 {
        unsafe { ptr::write_bytes(usage, 0, 6) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_descriptor_arrays(
        _owner: usize,
        _device: usize,
        arrays: *mut u32,
    ) -> i32 {
        unsafe { ptr::write_bytes(arrays, 0, 64) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_buffer_namespaces(
        _owner: usize,
        _device: usize,
        shadow: *mut u64,
    ) -> i32 {
        unsafe { shadow.write(0) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_descriptor_windows(
        _owner: usize,
        _device: usize,
        _shadow: u64,
        windows: *mut DescriptorWindow,
    ) -> i32 {
        unsafe { ptr::write_bytes(windows, 0, 256) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_with_descriptor_windows(
        owner: usize,
        _device: usize,
        _get: VkGetDeviceProcAddr,
        _shadow: u64,
        _windows: *const DescriptorWindow,
        out_view: *mut usize,
    ) -> i32 {
        unsafe { out_view.write(owner) };
        S_OK
    }
    pub unsafe fn ql_dx12_vk_shader_comment_retain(owner: usize, _device: usize) -> usize {
        owner
    }
    pub unsafe fn ql_dx12_shader_comment_release(_comment: usize) {}
    pub unsafe fn ql_dx12_shader_comments(
        _count: u32,
        _comments: *const usize,
        _buffer: *mut u16,
        characters: *mut usize,
    ) -> i32 {
        if !characters.is_null() {
            unsafe { characters.write(0) };
        }
        S_OK
    }
    pub unsafe fn ql_dx12_shader_cache_data(
        _comment: usize,
        bytes: *mut usize,
        _data: *mut c_void,
    ) -> i32 {
        if !bytes.is_null() {
            unsafe { bytes.write(0) };
        }
        S_OK
    }
}
#[cfg(not(windows))]
use host_stubs::*;

#[cfg(windows)]
unsafe fn alloc_owner() -> *mut ComputeOwner {
    const HEAP_ZERO_MEMORY: u32 = 0x0000_0008;
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn HeapAlloc(heap: *mut c_void, flags: u32, bytes: usize) -> *mut c_void;
    }
    unsafe { HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, size_of::<ComputeOwner>()).cast() }
}

#[cfg(windows)]
unsafe fn free_owner(ptr: *mut ComputeOwner) {
    unsafe extern "system" {
        fn GetProcessHeap() -> *mut c_void;
        fn HeapFree(heap: *mut c_void, flags: u32, mem: *mut c_void) -> i32;
    }
    unsafe {
        HeapFree(GetProcessHeap(), 0, ptr.cast());
    }
}

#[cfg(all(not(windows), feature = "std"))]
unsafe fn alloc_owner() -> *mut ComputeOwner {
    let layout = core::alloc::Layout::new::<ComputeOwner>();
    unsafe { std::alloc::alloc_zeroed(layout).cast() }
}

#[cfg(all(not(windows), feature = "std"))]
unsafe fn free_owner(ptr: *mut ComputeOwner) {
    let layout = core::alloc::Layout::new::<ComputeOwner>();
    unsafe { std::alloc::dealloc(ptr.cast(), layout) };
}

#[cfg(all(not(windows), not(feature = "std")))]
unsafe fn alloc_owner() -> *mut ComputeOwner {
    ptr::null_mut()
}

#[cfg(all(not(windows), not(feature = "std")))]
unsafe fn free_owner(_ptr: *mut ComputeOwner) {}

fn pipeline_result(status: i32) -> i32 {
    match status {
        VK_ERROR_DEVICE_LOST => DXGI_ERROR_DEVICE_REMOVED,
        VK_ERROR_OUT_OF_HOST_MEMORY | VK_ERROR_OUT_OF_DEVICE_MEMORY => E_OUTOFMEMORY,
        _ => E_FAIL,
    }
}

unsafe fn cache_prepare(
    device: usize,
    get: Option<VkGetDeviceProcAddr>,
    initial: *const c_void,
    bytes: usize,
    output: &mut PipelineCache,
) -> i32 {
    let Some(get) = get else {
        return E_INVALIDARG;
    };
    if device == 0 || (bytes != 0 && initial.is_null()) {
        return E_INVALIDARG;
    }
    let create_p = unsafe { get(device, b"vkCreatePipelineCache\0".as_ptr()) };
    let destroy_p = unsafe { get(device, b"vkDestroyPipelineCache\0".as_ptr()) };
    let data_p = unsafe { get(device, b"vkGetPipelineCacheData\0".as_ptr()) };
    if create_p.is_null() || destroy_p.is_null() || data_p.is_null() {
        return E_NOINTERFACE;
    }
    let create: VkCreatePipelineCache = unsafe { core::mem::transmute(create_p) };
    let destroy: VkDestroyPipelineCache = unsafe { core::mem::transmute(destroy_p) };
    let data: VkGetPipelineCacheData = unsafe { core::mem::transmute(data_p) };

    let info = VkPipelineCacheCreateInfo {
        s_type: VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        initial_data_size: bytes,
        p_initial_data: initial,
    };
    let mut cache = 0u64;
    let status = unsafe { create(device, &info, ptr::null(), &mut cache) };
    if status != VK_SUCCESS {
        return pipeline_result(status);
    }
    if cache == 0 {
        return E_FAIL;
    }
    *output = PipelineCache {
        device,
        value: cache,
        destroy: Some(destroy),
        data: Some(data),
    };
    S_OK
}

unsafe fn cache_destroy(owner: &mut PipelineCache) {
    if owner.value != 0 {
        if let Some(destroy) = owner.destroy {
            unsafe { destroy(owner.device, owner.value, ptr::null()) };
        }
        owner.value = 0;
    }
}

unsafe fn cache_data(owner: &PipelineCache, bytes: *mut usize, data: *mut c_void) -> i32 {
    if owner.value == 0 || bytes.is_null() {
        return E_INVALIDARG;
    }
    let Some(get_data) = owner.data else {
        return E_INVALIDARG;
    };
    let mut required = 0usize;
    let status = unsafe { get_data(owner.device, owner.value, &mut required, ptr::null_mut()) };
    if status != VK_SUCCESS {
        return pipeline_result(status);
    }
    if data.is_null() {
        unsafe { bytes.write(required) };
        return S_OK;
    }
    let capacity = unsafe { bytes.read() };
    if capacity < required {
        unsafe { bytes.write(required) };
        return DXGI_ERROR_MORE_DATA;
    }
    let mut actual = capacity;
    let status = unsafe { get_data(owner.device, owner.value, &mut actual, data) };
    if status != VK_SUCCESS {
        return if status == VK_INCOMPLETE {
            DXGI_ERROR_MORE_DATA
        } else {
            pipeline_result(status)
        };
    }
    unsafe { bytes.write(actual) };
    S_OK
}

unsafe fn compute_pipeline_create(
    device: usize,
    cache: u64,
    get: Option<VkGetDeviceProcAddr>,
    mut layout_handle: usize,
    module_handle: usize,
    limits: *const c_void,
    output: *mut usize,
) -> i32 {
    let Some(get) = get else {
        return E_INVALIDARG;
    };
    if device == 0 || output.is_null() {
        return E_INVALIDARG;
    }
    let mut vk_layout = 0u64;
    let mut checked = unsafe { ql_dx12_vk_layout_view(layout_handle, device, &mut vk_layout) };
    if checked < 0 {
        return checked;
    }
    let mut vk_module = 0u64;
    checked = unsafe { ql_dx12_vk_shader_view(module_handle, device, &mut vk_module) };
    if checked < 0 {
        return checked;
    }

    let create_p = unsafe { get(device, b"vkCreateComputePipelines\0".as_ptr()) };
    let destroy_p = unsafe { get(device, b"vkDestroyPipeline\0".as_ptr()) };
    if create_p.is_null() || destroy_p.is_null() {
        return E_NOINTERFACE;
    }
    let create: VkCreateComputePipelines = unsafe { core::mem::transmute(create_p) };
    let destroy: VkDestroyPipeline = unsafe { core::mem::transmute(destroy_p) };

    let owner = unsafe { alloc_owner() };
    if owner.is_null() {
        return E_OUTOFMEMORY;
    }
    let o = unsafe { &mut *owner };
    o.destroy = destroy;

    let mut counters = 0u64;
    let mut status = unsafe { ql_dx12_vk_shader_counter_bindings(module_handle, &mut counters) };
    if status < 0 {
        unsafe { free_owner(owner) };
        return status;
    }
    let mut storage_images = 0u64;
    status = unsafe { ql_dx12_vk_shader_storage_images(module_handle, device, &mut storage_images) };
    if status < 0 {
        unsafe { free_owner(owner) };
        return status;
    }
    let mut usage = [0u64; 6];
    checked =
        unsafe { ql_dx12_vk_shader_compute_bindings(module_handle, device, usage.as_mut_ptr()) };
    if checked >= 0 {
        checked = unsafe {
            ql_dx12_vk_shader_descriptor_arrays(module_handle, device, o.array_counts.as_mut_ptr())
        };
    }
    if checked >= 0 && (usage[0] | usage[1] | usage[2] | usage[3] | usage[4] | storage_images) != 0
    {
        let mut shadow = 0u64;
        checked = unsafe { ql_dx12_vk_shader_buffer_namespaces(module_handle, device, &mut shadow) };
        if checked >= 0 {
            checked = unsafe {
                ql_dx12_vk_shader_descriptor_windows(
                    module_handle,
                    device,
                    shadow,
                    o.windows.as_mut_ptr(),
                )
            };
        }
        if checked >= 0 {
            checked = unsafe {
                ql_dx12_vk_layout_add_compute_windows_counters(
                    layout_handle,
                    device,
                    get,
                    limits,
                    usage.as_ptr(),
                    o.array_counts.as_ptr(),
                    storage_images,
                    shadow,
                    o.windows.as_ptr(),
                    counters,
                    &mut o.specialized,
                )
            };
        }
        if checked >= 0 {
            layout_handle = o.specialized;
            checked = unsafe { ql_dx12_vk_layout_view(layout_handle, device, &mut vk_layout) };
        }
    }
    if checked < 0 {
        if o.specialized != 0 {
            unsafe { ql_dx12_vk_layout_destroy(o.specialized) };
        }
        unsafe { free_owner(owner) };
        return checked;
    }

    o.bounds_mask = usage[5];
    o.counter_bindings = counters;

    let mut shadow = 0u64;
    let mut view = 0usize;
    checked = unsafe { ql_dx12_vk_shader_buffer_namespaces(module_handle, device, &mut shadow) };
    if checked >= 0 {
        checked = unsafe {
            ql_dx12_vk_shader_with_descriptor_windows(
                module_handle,
                device,
                get,
                shadow,
                o.windows.as_ptr(),
                &mut view,
            )
        };
    }
    if checked >= 0 {
        checked = unsafe { ql_dx12_vk_shader_view(view, device, &mut vk_module) };
    }

    let info = VkComputePipelineCreateInfo {
        s_type: VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        stage: VkPipelineShaderStageCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            stage: VK_SHADER_STAGE_COMPUTE_BIT,
            module: vk_module,
            p_name: b"main\0".as_ptr(),
            p_specialization_info: ptr::null(),
        },
        layout: vk_layout,
        base_pipeline_handle: 0,
        base_pipeline_index: -1,
    };
    let mut pipeline = 0u64;
    let vk_status = if checked >= 0 {
        unsafe { create(device, cache, 1, &info, ptr::null(), &mut pipeline) }
    } else {
        VK_SUCCESS
    };
    if view != 0 {
        unsafe { ql_dx12_vk_shader_destroy(view) };
    }
    if checked < 0 {
        if o.specialized != 0 {
            unsafe { ql_dx12_vk_layout_destroy(o.specialized) };
        }
        unsafe { free_owner(owner) };
        return checked;
    }

    // Vulkan pipeline creation permits nonnull partial outputs on failure; always destroy them.
    if vk_status != VK_SUCCESS {
        if pipeline != 0 {
            unsafe { destroy(device, pipeline, ptr::null()) };
        }
        if o.specialized != 0 {
            unsafe { ql_dx12_vk_layout_destroy(o.specialized) };
        }
        unsafe { free_owner(owner) };
        return pipeline_result(vk_status);
    }
    if pipeline == 0 {
        if o.specialized != 0 {
            unsafe { ql_dx12_vk_layout_destroy(o.specialized) };
        }
        unsafe { free_owner(owner) };
        return E_FAIL;
    }

    checked = unsafe {
        ql_dx12_vk_layout_constants(layout_handle, device, &mut o.root_layout, &mut o.root_words)
    };
    if checked >= 0 {
        checked = unsafe { ql_dx12_vk_layout_null_cbv(layout_handle, device, &mut o.null_cbv) };
    }
    if checked >= 0 {
        checked = unsafe {
            ql_dx12_vk_layout_uniform_set(
                layout_handle,
                device,
                &mut o.uniform_layout,
                &mut o.uniform_bindings,
            )
        };
    }
    if checked >= 0 {
        checked = unsafe {
            ql_dx12_vk_layout_resource_counts(
                layout_handle,
                device,
                o.descriptor_counts.as_mut_ptr(),
            )
        };
    }
    if checked >= 0 {
        checked = unsafe {
            ql_dx12_vk_layout_storage_image_count(
                layout_handle,
                device,
                &mut o.storage_image_count,
            )
        };
    }
    if checked >= 0 {
        checked = unsafe { ql_dx12_vk_layout_texel_count(layout_handle, device, &mut o.texel_count) };
    }
    if checked >= 0 {
        checked = unsafe {
            ql_dx12_vk_layout_storage_texel_count(
                layout_handle,
                device,
                &mut o.storage_texel_count,
            )
        };
    }
    if checked >= 0 {
        checked =
            unsafe { ql_dx12_vk_layout_bounds(layout_handle, device, &mut o.bounds_layout) };
    }
    if checked < 0 {
        if o.specialized != 0 {
            unsafe { ql_dx12_vk_layout_destroy(o.specialized) };
        }
        unsafe { destroy(device, pipeline, ptr::null()) };
        unsafe { free_owner(owner) };
        return checked;
    }

    o.device = device;
    o.pipeline = pipeline;
    o.shader_comment = unsafe { ql_dx12_vk_shader_comment_retain(module_handle, device) };
    unsafe { output.write(owner as usize) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_pipeline_create_cached(
    device: usize,
    get: Option<VkGetDeviceProcAddr>,
    layout: usize,
    module: usize,
    limits: *const c_void,
    initial: *const c_void,
    bytes: usize,
    output: *mut usize,
) -> i32 {
    if output.is_null() {
        return E_INVALIDARG;
    }
    let mut cache = PipelineCache::default();
    let status = unsafe { cache_prepare(device, get, initial, bytes, &mut cache) };
    if status < 0 {
        return status;
    }
    let status =
        unsafe { compute_pipeline_create(device, cache.value, get, layout, module, limits, output) };
    if status >= 0 {
        let owner = unsafe { &mut *(output.read() as *mut ComputeOwner) };
        owner.cache = cache;
    } else {
        unsafe { cache_destroy(&mut cache) };
    }
    status
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_pipeline_create(
    device: usize,
    get: Option<VkGetDeviceProcAddr>,
    layout: usize,
    module: usize,
    limits: *const c_void,
    output: *mut usize,
) -> i32 {
    unsafe {
        ql_dx12_vk_compute_pipeline_create_cached(
            device,
            get,
            layout,
            module,
            limits,
            ptr::null(),
            0,
            output,
        )
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_pipeline_destroy(handle: usize) {
    let owner = handle as *mut ComputeOwner;
    if !owner.is_null() {
        unsafe {
            cache_destroy(&mut (*owner).cache);
            ql_dx12_shader_comment_release((*owner).shader_comment);
            ((*owner).destroy)((*owner).device, (*owner).pipeline, ptr::null());
            if (*owner).specialized != 0 {
                ql_dx12_vk_layout_destroy((*owner).specialized);
            }
            free_owner(owner);
        }
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_pipeline_view(
    handle: usize,
    expected: usize,
    output: *mut u64,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || output.is_null() || expected == 0 || unsafe { (*owner).device != expected }
    {
        return E_INVALIDARG;
    }
    unsafe { output.write((*owner).pipeline) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_root_view(
    handle: usize,
    expected: usize,
    layout: *mut u64,
    words: *mut u32,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null()
        || layout.is_null()
        || words.is_null()
        || unsafe { (*owner).device != expected }
    {
        return E_INVALIDARG;
    }
    unsafe {
        layout.write((*owner).root_layout);
        words.write((*owner).root_words);
    }
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_null_cbv(
    handle: usize,
    expected: usize,
    buffer: *mut usize,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || buffer.is_null() || unsafe { (*owner).device != expected } {
        return E_INVALIDARG;
    }
    unsafe { buffer.write((*owner).null_cbv) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_uniform_layout(
    handle: usize,
    expected: usize,
    output: *mut u64,
    bindings: *mut u32,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null()
        || output.is_null()
        || bindings.is_null()
        || unsafe { (*owner).device != expected }
    {
        return E_INVALIDARG;
    }
    unsafe {
        output.write((*owner).uniform_layout);
        bindings.write((*owner).uniform_bindings);
    }
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_resources(
    handle: usize,
    device: usize,
    counts: *mut u32,
    bounds: *mut u64,
    mask: *mut u64,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null()
        || counts.is_null()
        || bounds.is_null()
        || mask.is_null()
        || unsafe { (*owner).device != device }
    {
        return E_INVALIDARG;
    }
    unsafe {
        ptr::copy_nonoverlapping((*owner).descriptor_counts.as_ptr(), counts, 4);
        bounds.write((*owner).bounds_layout);
        mask.write((*owner).bounds_mask);
    }
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_descriptor_arrays(
    handle: usize,
    device: usize,
    counts: *mut u32,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || counts.is_null() || unsafe { (*owner).device != device } {
        return E_INVALIDARG;
    }
    unsafe { ptr::copy_nonoverlapping((*owner).array_counts.as_ptr(), counts, 64) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_storage_image_count(
    handle: usize,
    device: usize,
    count: *mut u32,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || count.is_null() || unsafe { (*owner).device != device } {
        return E_INVALIDARG;
    }
    unsafe { count.write((*owner).storage_image_count) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_descriptor_windows(
    handle: usize,
    device: usize,
    output: *mut DescriptorWindow,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || output.is_null() || unsafe { (*owner).device != device } {
        return E_INVALIDARG;
    }
    unsafe { ptr::copy_nonoverlapping((*owner).windows.as_ptr(), output, 256) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_pipeline_comment(
    handle: usize,
    buffer: *mut u16,
    characters: *mut usize,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() {
        return E_INVALIDARG;
    }
    unsafe { ql_dx12_shader_comments(1, &(*owner).shader_comment, buffer, characters) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_pipeline_cache_data(
    handle: usize,
    bytes: *mut usize,
    data: *mut c_void,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() {
        return E_INVALIDARG;
    }
    unsafe { cache_data(&(*owner).cache, bytes, data) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_shader_data(
    handle: usize,
    bytes: *mut usize,
    data: *mut c_void,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() {
        return E_INVALIDARG;
    }
    unsafe { ql_dx12_shader_cache_data((*owner).shader_comment, bytes, data) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_counters(
    handle: usize,
    device: usize,
    mask: *mut u64,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || mask.is_null() || unsafe { (*owner).device != device } {
        return E_INVALIDARG;
    }
    unsafe { mask.write((*owner).counter_bindings) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_texel_count(
    handle: usize,
    device: usize,
    count: *mut u32,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || count.is_null() || unsafe { (*owner).device != device } {
        return E_INVALIDARG;
    }
    unsafe { count.write((*owner).texel_count) };
    S_OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_dx12_vk_compute_storage_texel_count(
    handle: usize,
    device: usize,
    count: *mut u32,
) -> i32 {
    let owner = handle as *const ComputeOwner;
    if owner.is_null() || count.is_null() || unsafe { (*owner).device != device } {
        return E_INVALIDARG;
    }
    unsafe { count.write((*owner).storage_texel_count) };
    S_OK
}

#[cfg(all(test, feature = "std"))]
mod tests {
    use super::*;
    use core::sync::atomic::{AtomicU32, Ordering};

    const FAIL_DEVICE: usize = 0xDEAD;
    static PIPELINE_DESTROYS: AtomicU32 = AtomicU32::new(0);
    static CACHE_DESTROYS: AtomicU32 = AtomicU32::new(0);
    static FAIL_PIPELINE_DESTROYS: AtomicU32 = AtomicU32::new(0);
    static FAIL_CACHE_DESTROYS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "system" fn mock_create_cache(
        _dev: usize,
        info: *const VkPipelineCacheCreateInfo,
        _alloc: *const c_void,
        out: *mut u64,
    ) -> i32 {
        unsafe {
            assert_eq!((*info).s_type, VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO);
            out.write(0xC001);
        }
        VK_SUCCESS
    }

    unsafe extern "system" fn mock_destroy_cache(dev: usize, cache: u64, _alloc: *const c_void) {
        assert_eq!(cache, 0xC001);
        if dev == FAIL_DEVICE {
            FAIL_CACHE_DESTROYS.fetch_add(1, Ordering::SeqCst);
        } else {
            CACHE_DESTROYS.fetch_add(1, Ordering::SeqCst);
        }
    }

    unsafe extern "system" fn mock_get_cache_data(
        _dev: usize,
        cache: u64,
        size: *mut usize,
        data: *mut c_void,
    ) -> i32 {
        assert_eq!(cache, 0xC001);
        const PAYLOAD: [u8; 8] = *b"QLCACHE1";
        unsafe {
            if data.is_null() {
                size.write(PAYLOAD.len());
                return VK_SUCCESS;
            }
            let cap = size.read();
            let n = cap.min(PAYLOAD.len());
            ptr::copy_nonoverlapping(PAYLOAD.as_ptr(), data.cast(), n);
            size.write(n);
            if cap < PAYLOAD.len() {
                VK_INCOMPLETE
            } else {
                VK_SUCCESS
            }
        }
    }

    unsafe extern "system" fn mock_create_compute(
        dev: usize,
        cache: u64,
        count: u32,
        infos: *const VkComputePipelineCreateInfo,
        _alloc: *const c_void,
        out: *mut u64,
    ) -> i32 {
        assert_eq!(cache, 0xC001);
        assert_eq!(count, 1);
        unsafe {
            assert_eq!((*infos).s_type, VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO);
            assert_eq!((*infos).stage.stage, VK_SHADER_STAGE_COMPUTE_BIT);
            assert_eq!((*infos).base_pipeline_index, -1);
            out.write(0x7001);
        }
        if dev == FAIL_DEVICE {
            VK_ERROR_DEVICE_LOST
        } else {
            VK_SUCCESS
        }
    }

    unsafe extern "system" fn mock_destroy_pipeline(
        dev: usize,
        pipe: u64,
        _alloc: *const c_void,
    ) {
        assert_eq!(pipe, 0x7001);
        if dev == FAIL_DEVICE {
            FAIL_PIPELINE_DESTROYS.fetch_add(1, Ordering::SeqCst);
        } else {
            PIPELINE_DESTROYS.fetch_add(1, Ordering::SeqCst);
        }
    }

    unsafe extern "system" fn mock_get(_dev: usize, name: *const u8) -> *const c_void {
        match unsafe { core::ffi::CStr::from_ptr(name.cast()) }.to_bytes() {
            b"vkCreatePipelineCache" => mock_create_cache as *const c_void,
            b"vkDestroyPipelineCache" => mock_destroy_cache as *const c_void,
            b"vkGetPipelineCacheData" => mock_get_cache_data as *const c_void,
            b"vkCreateComputePipelines" => mock_create_compute as *const c_void,
            b"vkDestroyPipeline" => mock_destroy_pipeline as *const c_void,
            _ => ptr::null(),
        }
    }

    #[test]
    fn compute_pipeline_partial_failure_cleans_pipeline_and_cache() {
        let p0 = FAIL_PIPELINE_DESTROYS.load(Ordering::SeqCst);
        let c0 = FAIL_CACHE_DESTROYS.load(Ordering::SeqCst);
        let mut handle = 0usize;
        let status = unsafe {
            ql_dx12_vk_compute_pipeline_create(
                FAIL_DEVICE,
                Some(mock_get),
                0x20,
                0x30,
                ptr::null(),
                &mut handle,
            )
        };
        assert_eq!(status, DXGI_ERROR_DEVICE_REMOVED);
        assert_eq!(handle, 0);
        assert_eq!(FAIL_PIPELINE_DESTROYS.load(Ordering::SeqCst), p0 + 1);
        assert_eq!(FAIL_CACHE_DESTROYS.load(Ordering::SeqCst), c0 + 1);
    }

    #[test]
    fn compute_pipeline_create_cache_query_and_destroy_work() {
        let mut handle = 0usize;
        let status = unsafe {
            ql_dx12_vk_compute_pipeline_create(0x10, Some(mock_get), 0x20, 0x30, ptr::null(), &mut handle)
        };
        assert_eq!(status, S_OK);
        assert_ne!(handle, 0);

        let mut vk_pipe = 0u64;
        assert_eq!(unsafe { ql_dx12_vk_compute_pipeline_view(handle, 0x99, &mut vk_pipe) }, E_INVALIDARG);
        assert_eq!(unsafe { ql_dx12_vk_compute_pipeline_view(handle, 0x10, &mut vk_pipe) }, S_OK);
        assert_eq!(vk_pipe, 0x7001);

        let mut bytes = 0usize;
        assert_eq!(
            unsafe { ql_dx12_vk_compute_pipeline_cache_data(handle, &mut bytes, ptr::null_mut()) },
            S_OK
        );
        assert_eq!(bytes, 8);

        let mut short_buf = [0u8; 4];
        let mut short_len = 4usize;
        assert_eq!(
            unsafe {
                ql_dx12_vk_compute_pipeline_cache_data(
                    handle,
                    &mut short_len,
                    short_buf.as_mut_ptr().cast(),
                )
            },
            DXGI_ERROR_MORE_DATA
        );
        assert_eq!(short_len, 8);

        let mut full_buf = [0u8; 8];
        let mut full_len = 8usize;
        assert_eq!(
            unsafe {
                ql_dx12_vk_compute_pipeline_cache_data(
                    handle,
                    &mut full_len,
                    full_buf.as_mut_ptr().cast(),
                )
            },
            S_OK
        );
        assert_eq!(&full_buf, b"QLCACHE1");

        let p0 = PIPELINE_DESTROYS.load(Ordering::SeqCst);
        let c0 = CACHE_DESTROYS.load(Ordering::SeqCst);
        unsafe { ql_dx12_vk_compute_pipeline_destroy(handle) };
        assert_eq!(PIPELINE_DESTROYS.load(Ordering::SeqCst), p0 + 1);
        assert_eq!(CACHE_DESTROYS.load(Ordering::SeqCst), c0 + 1);
    }
}
