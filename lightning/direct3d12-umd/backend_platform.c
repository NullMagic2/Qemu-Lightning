#include <string.h>
#include "backend_query.h"
/*
 * Module: lightning.direct3d12_umd.backend_platform
 * Purpose: Query the runtime-selected Lightning identity and exact Venus backend.
 * Created: 2026-10-24
 * Architecture: Thin WDK/Win32/Vulkan ABI boundary. Rust owns adapter states,
 * selection policy and capability publication. No global registry/environment
 * changes or system driver enumeration occur here. Real device objects and
 * queue operations remain private and never imply a native D3D12 device.
 */
#include "backend_image.h"
#include "backend_present.h"
#include <vulkan/vulkan_win32.h>
#include "backend_platform.h"
#include "backend_native_shader.h"
#include "backend_compute.h"
#include "backend_graphics.h"
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "backend_queue.h"
#include "backend_buffer.h"
#include "native_pool.h"
#include "../guest-vulkan/native_context.h"
#include "native_submit.h"
typedef VkResult (VKAPI_PTR *PFN_QLV_QUEUE_BINDING)(VkQueue,uint32_t,QLV_NATIVE_CONTEXT*);

_Static_assert(VK_MAX_EXTENSION_NAME_SIZE == QLDX12_EXTENSION_NAME_BYTES, "official extension name bound");
_Static_assert(VK_MAX_MEMORY_TYPES == QLDX12_HEAP_TYPE_CAPACITY, "complete Vulkan memory types");
_Static_assert(VK_MAX_MEMORY_HEAPS == QLDX12_HEAP_BUDGET_CAPACITY, "complete Vulkan memory heaps");
_Static_assert(VK_HEADER_VERSION == 335, "pinned Vulkan-Headers v1.4.335");
_Static_assert(sizeof(QLGA_ADAPTER_IDENTITY) == QLGA_IDENTITY_BYTES, "shared identity schema");
_Static_assert(sizeof(QLDX12_BACKEND_SNAPSHOT) == QLDX12_SNAPSHOT_BYTES, "generated scalar bridge schema");
_Static_assert(offsetof(QLDX12_BACKEND_SNAPSHOT, device_local_heap_bytes) ==
    offsetof(QLDX12_BACKEND_SNAPSHOT, reserved0) + sizeof(uint32_t), "explicit alignment field");
_Static_assert(sizeof(QLDX12_BACKEND_SNAPSHOT) ==
    offsetof(QLDX12_BACKEND_SNAPSHOT, device_local_heap_bytes) + sizeof(uint64_t), "no trailing padding");

static SRWLOCK policy_lock = SRWLOCK_INIT;
_Static_assert(QLDX12_NI_IMAGE_DIMENSION_LIMIT <= QLGA_MAXIMUM_DIMENSION, "native image bounds fit the guest contract");
static const char DEVICE_PREFIX[] = "QEMU Lightning";
static const WCHAR LOADER_SUFFIX[] = L"vulkan-1.dll";
static const WCHAR ICD_SUFFIX[] = L"QemuLightningVulkan.dll";

struct runtime_context {
    HANDLE adapter;
    PFND3DDDI_QUERYADAPTERINFOCB query;
};
struct backend_context {
    BOOL sparse_buffers,sparse_images2d,sparse_images3d;VkDeviceSize sparse_address_space;
    HMODULE loader;
    HMODULE icd;
    VkInstance instance;
    VkPhysicalDevice physical;
    PFN_vkDestroyInstance destroy;
    VkExtensionProperties *extensions;
    UINT extension_count;
    BOOL wsi_enabled;
    PFN_vkGetInstanceProcAddr get;
    VkQueueFamilyProperties families[QLDX12_QUEUE_CAPACITY];
    UINT family_count;
    VkPhysicalDeviceMemoryProperties memory;
    UINT maximum_allocations;
    VkDeviceSize max_addressable_buffer;
    VkPhysicalDeviceType physical_device_type;
    VkExtent2D framebuffer_limit;
    uint32_t compute_group_count[3], compute_group_size[3], compute_group_invocations;
    uint32_t framebuffer_layers;
    VkSampleCountFlags framebuffer_samples;
    VkSampleCountFlags no_attachment_samples;
    BOOL standard_sample_locations;
    VkSampleCountFlags depth_samples;
    VkSampleCountFlags stencil_samples;
    BOOL conditional_rendering;
    BOOL layer_output,geometry_shader,tessellation_shader,transform_feedback,geometry_streams,multi_viewport;
    uint32_t viewport_count_limit,viewport_dimensions[2];
    float viewport_bounds[2];
    BOOL full_draw_index_uint32;
    uint32_t vertex_stride_limit;
    uint32_t uniform_range,storage_range;
    VkDeviceSize uniform_alignment,storage_alignment;
    uint32_t sampler_limit;
    float sampler_lod_bias, sampler_max_anisotropy;
    BOOL sampler_anisotropy;
    BOOL gather_extended,dual_source_blend,sample_rate_shading,independent_blend,vertex_stores,fragment_stores,sampled_array_indexing,sampled_array_nonuniform,uniform_array_indexing,uniform_array_nonuniform,storage_array_indexing,storage_array_nonuniform,texel_array_indexing,texel_array_nonuniform,storage_texel_array_indexing,storage_texel_array_nonuniform,storage_image_array_indexing,storage_image_array_nonuniform,sampled_ms_array,sampled_cube_array,storage_read_without_format,storage_write_without_format,storage_extended_formats;
    BOOL fill_mode_non_solid;
    BOOL depth_clamp,clip_distance,cull_distance;
    BOOL depth_bias_clamp,depth_bias_float,depth_clip_enable;
    BOOL pipeline_statistics,occlusion_precise,texture_compression_bc;
    BOOL indirect_first_instance,multi_draw_indirect,maintenance5,maintenance8;
    QLDX12_VERTEX_DIVISOR_CAPS vertex_divisors;
    BOOL sliced_storage_views;
    BOOL border_color_swizzle;
    BOOL custom_border_color;uint32_t custom_border_limit;
    BOOL image_view_min_lod;
    BOOL unused_attachments;
    BOOL depth_range_unrestricted,native_input_coverage;
    BOOL shader_float64,shader_float16,shader_int16,shader_stencil_export,fragment_shader_interlock;
    BOOL mesh_shader,raytracing_tier_1_0,ray_query,vrs_tier_1,vrs_tier_2;
    uint32_t indirect_limit;
    uint32_t color_attachment_limit;
};

/* Serialize synchronous backend operations outside the Rust registry lock.
 * Native helpers can nest on their owning thread. Diagnostic entries retain
 * their nonblocking BUSY contract; waiting never holds the policy lock. */
static SRWLOCK backend_operation_lock = SRWLOCK_INIT;
static CONDITION_VARIABLE backend_operation_changed = CONDITION_VARIABLE_INIT;
static DWORD backend_operation_thread;
static UINT backend_operation_depth;
HRESULT ql_dx12_backend_operation_enter(UINT wait)
{
    DWORD thread = GetCurrentThreadId();
    AcquireSRWLockExclusive(&backend_operation_lock);
    while(backend_operation_depth && backend_operation_thread != thread) {
        if(!wait) {
            ReleaseSRWLockExclusive(&backend_operation_lock);
            return DXGI_ERROR_WAS_STILL_DRAWING;
        }
        if(!SleepConditionVariableSRW(&backend_operation_changed,
                                     &backend_operation_lock,INFINITE,0)) {
            HRESULT status = HRESULT_FROM_WIN32(GetLastError());
            ReleaseSRWLockExclusive(&backend_operation_lock);
            return status;
        }
    }
    backend_operation_thread = thread;
    ++backend_operation_depth;
    ReleaseSRWLockExclusive(&backend_operation_lock);
    return S_OK;
}
void ql_dx12_backend_operation_leave(void)
{
    AcquireSRWLockExclusive(&backend_operation_lock);
    if(!--backend_operation_depth) {
        backend_operation_thread = 0;
        WakeAllConditionVariable(&backend_operation_changed);
    }
    ReleaseSRWLockExclusive(&backend_operation_lock);
}

void ql_dx12_policy_lock(void) {
    AcquireSRWLockExclusive(&policy_lock);
}
void ql_dx12_policy_unlock(void) {
    ReleaseSRWLockExclusive(&policy_lock);
}

HRESULT ql_dx12_runtime_blob_budget(uintptr_t handle, QLGA_BLOB_BUDGET *budget)
{
    const struct runtime_context *runtime = (const void *)handle;
    D3DDDICB_QUERYADAPTERINFO query = { budget, sizeof(*budget) };

    return runtime->query(runtime->adapter, &query);
}

uintptr_t ql_dx12_runtime_create(HANDLE adapter, PFND3DDDI_QUERYADAPTERINFOCB callback)
{
    struct runtime_context *runtime;

    if (callback == NULL) {
        return 0;
    }

    runtime = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*runtime));

    if (runtime == NULL) {
        return 0;
    }

    runtime->adapter = adapter;
    runtime->query = callback;
    return (uintptr_t)runtime;
}

void ql_dx12_runtime_destroy(uintptr_t runtime)
{
    if (runtime != 0) {
        HeapFree(GetProcessHeap(), 0, (void *)runtime);
    }
}

void ql_dx12_backend_destroy(uintptr_t handle)
{
    struct backend_context *backend = (void *)handle;

    if (backend == NULL) {
        return;
    }

    if (backend->extensions != NULL) {
        HeapFree(GetProcessHeap(), 0, backend->extensions);
    }
    if (backend->instance != VK_NULL_HANDLE && backend->destroy != NULL) {
        backend->destroy(backend->instance, NULL);
    }
    if (backend->icd != NULL) {
        FreeLibrary(backend->icd);
    }
    if (backend->loader != NULL) {
        FreeLibrary(backend->loader);
    }
    HeapFree(GetProcessHeap(), 0, backend);
}

static BOOL sibling_path(const WCHAR *name, UINT name_characters, WCHAR path[MAX_PATH])
{
    HMODULE owner;
    DWORD length;

    if (!GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS |
        GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        (const WCHAR *)(uintptr_t)&ql_dx12_backend_create, &owner)) {
        return FALSE;
    }

    length = GetModuleFileNameW(owner, path, MAX_PATH);

    if (length == 0 || length >= MAX_PATH) {
        return FALSE;
    }

    while (length != 0 && path[length - 1] != L'\\') {
        --length;
    }

    if (length == 0 || length + name_characters > MAX_PATH) {
        return FALSE;
    }

    for (UINT index = 0; index < name_characters; ++index) {
        path[length + index] = name[index];
    }
    return TRUE;
}

static HMODULE load_exact(const WCHAR *path)
{
    WCHAR actual[MAX_PATH];
    HMODULE module = LoadLibraryExW(path, NULL,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    DWORD length;

    if (module == NULL) {
        return NULL;
    }

    length = GetModuleFileNameW(module, actual, MAX_PATH);

    if (length == 0 || length >= MAX_PATH || lstrcmpiW(actual, path) != 0) {
        FreeLibrary(module);
        return NULL;
    }
    return module;
}

static HRESULT selected_identity(const struct runtime_context *runtime,
    QLGA_ADAPTER_IDENTITY *identity, uint32_t *guest_dimension)
{
    QLGA_ADAPTER_INFO information = {0};
    D3DDDICB_QUERYADAPTERINFO query = { &information, sizeof(information) };
    HRESULT status = runtime->query(runtime->adapter, &query);

    if (FAILED(status)) {
        return status;
    }
    if (!ql_dx12_validate_guest(&information, NULL)) {
        return E_NOINTERFACE;
    }

    query.pPrivateDriverData = identity;
    query.PrivateDriverDataSize = sizeof(*identity);
    status = runtime->query(runtime->adapter, &query);

    if (FAILED(status)) {
        return status;
    }
    if (!ql_dx12_validate_guest(&information, identity)) {
        return E_NOINTERFACE;
    }

    *guest_dimension = information.maximum_dimension;
    return S_OK;
}

/* Exact selected guest identity, while the caller pins its runtime/adapter. */
HRESULT ql_dx12_runtime_guest_luid(uintptr_t handle, LUID *luid)
{
    struct runtime_context *runtime = (void *)handle;
    QLGA_ADAPTER_IDENTITY identity = {0};
    uint32_t dimension;
    HRESULT status;

    if (!runtime || !luid)
        return E_INVALIDARG;
    status = selected_identity(runtime, &identity, &dimension);
    if (SUCCEEDED(status)) {
        luid->LowPart = identity.luid_low;
        luid->HighPart = identity.luid_high;
    }
    return status;
}


static BOOL prefix_matches(const char name[VK_MAX_PHYSICAL_DEVICE_NAME_SIZE])
{
    for (UINT index = 0; index < sizeof(DEVICE_PREFIX) - 1; ++index) {
        if (name[index] != DEVICE_PREFIX[index]) {
            return FALSE;
        }
    }
    return TRUE;
}

unsigned char ql_dx12_backend_extension_read(uintptr_t handle, uint32_t index,
    uint8_t name[QLDX12_EXTENSION_NAME_BYTES], uint32_t *spec_version)
{
    const struct backend_context *backend = (const void *)handle;

    if (!backend || index >= backend->extension_count) {
        return 0;
    }

    CopyMemory(name, backend->extensions[index].extensionName, QLDX12_EXTENSION_NAME_BYTES);
    *spec_version = backend->extensions[index].specVersion;
    return 1;
}

static BOOL extension_present(const struct backend_context *backend, const char *name)
{
    UINT length = (UINT)lstrlenA(name);

    if (length >= VK_MAX_EXTENSION_NAME_SIZE) {
        return FALSE;
    }

    for (UINT index = 0; index < backend->extension_count; ++index) {
        BOOL equal = backend->extensions[index].extensionName[length] == '\0';

        for (UINT byte = 0; byte < length; ++byte) {
            equal = equal && backend->extensions[index].extensionName[byte] == name[byte];
        }
        if (equal) {
            return TRUE;
        }
    }
    return FALSE;
}

struct physical_scratch {
    VkPhysicalDeviceProperties selected;
    VkPhysicalDeviceProperties2 value;
    VkQueueFamilyProperties families[QLDX12_QUEUE_CAPACITY];
};

static BOOL physical_snapshot_inner(struct backend_context *backend,
    PFN_vkGetInstanceProcAddr get, const QLGA_ADAPTER_IDENTITY *expected,
    QLDX12_BACKEND_SNAPSHOT *snapshot, QLDX12_EVIDENCE *evidence, struct physical_scratch *scratch)
{
    PFN_vkEnumeratePhysicalDevices enumerate = (PFN_vkEnumeratePhysicalDevices)(uintptr_t)
        get(backend->instance, "vkEnumeratePhysicalDevices");
    PFN_vkGetPhysicalDeviceProperties2 properties = (PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)
        get(backend->instance, "vkGetPhysicalDeviceProperties2");
    PFN_vkGetPhysicalDeviceFeatures2 features = (PFN_vkGetPhysicalDeviceFeatures2)(uintptr_t)
        get(backend->instance, "vkGetPhysicalDeviceFeatures2");
    PFN_vkGetPhysicalDeviceQueueFamilyProperties queues = (PFN_vkGetPhysicalDeviceQueueFamilyProperties)(uintptr_t)
        get(backend->instance, "vkGetPhysicalDeviceQueueFamilyProperties");
    PFN_vkEnumerateDeviceExtensionProperties extensions = (PFN_vkEnumerateDeviceExtensionProperties)(uintptr_t)
        get(backend->instance, "vkEnumerateDeviceExtensionProperties");
    PFN_vkGetPhysicalDeviceMemoryProperties memory = (PFN_vkGetPhysicalDeviceMemoryProperties)(uintptr_t)
        get(backend->instance, "vkGetPhysicalDeviceMemoryProperties");
    VkPhysicalDevice devices[QLDX12_DEVICE_CAPACITY];
    VkPhysicalDeviceProperties *selected = &scratch->selected;
    VkPhysicalDeviceFeatures2 core = {0};
    VkPhysicalDeviceVulkan11Features vk11 = {0};
    VkPhysicalDeviceVulkan12Features vk12 = {0};
    VkPhysicalDeviceVulkan13Features vk13 = {0};
    VkPhysicalDeviceRobustness2FeaturesEXT robustness2 = {0};
    VkPhysicalDeviceMaintenance5FeaturesKHR maintenance5={0};
    VkPhysicalDeviceMaintenance8FeaturesKHR maintenance8={0};
    VkPhysicalDeviceConditionalRenderingFeaturesEXT conditional={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_CONDITIONAL_RENDERING_FEATURES_EXT};
    VkPhysicalDeviceTransformFeedbackFeaturesEXT transform_feedback={0};
    VkPhysicalDeviceVertexAttributeDivisorFeaturesKHR vertex_divisor={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_KHR};
    VkPhysicalDeviceImageSlicedViewOf3DFeaturesEXT sliced_views={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_SLICED_VIEW_OF_3D_FEATURES_EXT};
    VkPhysicalDeviceDepthBiasControlFeaturesEXT depth_bias={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEPTH_BIAS_CONTROL_FEATURES_EXT};
    VkPhysicalDeviceDepthClipEnableFeaturesEXT depth_clip={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEPTH_CLIP_ENABLE_FEATURES_EXT};
    VkPhysicalDeviceBorderColorSwizzleFeaturesEXT border_swizzle={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_BORDER_COLOR_SWIZZLE_FEATURES_EXT};
    VkPhysicalDeviceCustomBorderColorFeaturesEXT custom_border={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_CUSTOM_BORDER_COLOR_FEATURES_EXT};
    VkPhysicalDeviceImageViewMinLodFeaturesEXT view_min_lod={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_VIEW_MIN_LOD_FEATURES_EXT};
    VkPhysicalDeviceDynamicRenderingUnusedAttachmentsFeaturesEXT unused={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_UNUSED_ATTACHMENTS_FEATURES_EXT};
    VkPhysicalDeviceFragmentShaderInterlockFeaturesEXT fragment_interlock={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADER_INTERLOCK_FEATURES_EXT};
    VkPhysicalDeviceMeshShaderFeaturesEXT mesh_shader={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_FEATURES_EXT};
    VkPhysicalDeviceAccelerationStructureFeaturesKHR accel_struct={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_FEATURES_KHR};
    VkPhysicalDeviceRayTracingPipelineFeaturesKHR rt_pipeline={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_PIPELINE_FEATURES_KHR};
    VkPhysicalDeviceRayQueryFeaturesKHR ray_query={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_QUERY_FEATURES_KHR};
    VkPhysicalDeviceFragmentShadingRateFeaturesKHR frag_shading_rate={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADING_RATE_FEATURES_KHR};
    VkPhysicalDeviceDescriptorBufferFeaturesEXT descriptor_buffer = {0};
    VkPhysicalDeviceMaintenance4Properties buffer_limits = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_4_PROPERTIES,
    };
    VkPhysicalDeviceMaintenance3Properties allocation_limits = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_3_PROPERTIES,
        .pNext = &buffer_limits,
    };
    VkPhysicalDeviceVulkan12Properties properties12 = {.pNext = &allocation_limits};
    VkPhysicalDeviceProperties2 properties2 = {0};
    VkQueueFamilyProperties *families = scratch->families;
    VkPhysicalDeviceMemoryProperties heaps = {0};
    VkExtensionProperties *names;
    UINT count = 0;
    UINT matches = 0;

    if (!enumerate || !properties || !features || !queues || !extensions || !memory ||
        enumerate(backend->instance, &count, NULL) != VK_SUCCESS ||
        count == 0 || count > QLDX12_DEVICE_CAPACITY) {
        return FALSE;
    }

    count = QLDX12_DEVICE_CAPACITY;

    if (enumerate(backend->instance, &count, devices) != VK_SUCCESS || count > QLDX12_DEVICE_CAPACITY) {
        return FALSE;
    }

    for (UINT index = 0; index < count; ++index) {
        VkPhysicalDeviceIDProperties identity = {0};
        VkPhysicalDeviceProperties2 *value = &scratch->value;
        SecureZeroMemory(value, sizeof(*value));
        uint32_t low = 0, high = 0;
        identity.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES;
        value->sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        value->pNext = &identity;
        properties(devices[index], value);
        CopyMemory(&low, identity.deviceLUID, sizeof(low));
        CopyMemory(&high, identity.deviceLUID + sizeof(low), sizeof(high));

        if (ql_dx12_candidate_matches(expected->luid_low, (uint32_t)expected->luid_high,
            expected->node_mask, low, high, identity.deviceNodeMask,
            identity.deviceLUIDValid != VK_FALSE,
            value->properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU,
            prefix_matches(value->properties.deviceName))) {
            ++matches;
            backend->physical = devices[index];
            *selected = value->properties;
        }
    }

    if (matches != 1 || selected->apiVersion < QLDX12_REQUIRED_VULKAN_API) {
        return FALSE;
    }

    snapshot->luid_low = expected->luid_low;
    snapshot->luid_high = (uint32_t)expected->luid_high;
    snapshot->node_mask = expected->node_mask;
    snapshot->api_version = selected->apiVersion;
    snapshot->driver_version = selected->driverVersion;
    snapshot->vendor_id = selected->vendorID;
    snapshot->device_id = selected->deviceID;
    snapshot->physical_device_type = selected->deviceType;
    snapshot->maximum_dimension_2d = selected->limits.maxImageDimension2D;
    snapshot->maximum_push_constant_bytes = selected->limits.maxPushConstantsSize;
    snapshot->maximum_bound_descriptor_sets = selected->limits.maxBoundDescriptorSets;

    count = 0;
    queues(backend->physical, &count, NULL);

    if (count == 0 || count > QLDX12_QUEUE_CAPACITY) {
        return FALSE;
    }

    count = QLDX12_QUEUE_CAPACITY;
    queues(backend->physical, &count, families);

    if (count == 0 || count > QLDX12_QUEUE_CAPACITY) {
        return FALSE;
    }

    snapshot->queue_family_count = count;
    backend->family_count = count;
    CopyMemory(backend->families, families, sizeof(*families) * count);

    for (UINT index = 0; index < count; ++index) {
        if (families[index].queueCount != 0) {
            snapshot->graphics_queue_families += (families[index].queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0;
            snapshot->compute_queue_families += (families[index].queueFlags & VK_QUEUE_COMPUTE_BIT) != 0;
            snapshot->transfer_queue_families += (families[index].queueFlags & VK_QUEUE_TRANSFER_BIT) != 0;
        }
    }

    memory(backend->physical, &heaps);

    if (heaps.memoryHeapCount == 0 || heaps.memoryHeapCount > VK_MAX_MEMORY_HEAPS ||
        heaps.memoryTypeCount == 0 || heaps.memoryTypeCount > VK_MAX_MEMORY_TYPES) {
        return FALSE;
    }

    backend->memory = heaps;
    backend->maximum_allocations = selected->limits.maxMemoryAllocationCount;
    CopyMemory(backend->compute_group_count, selected->limits.maxComputeWorkGroupCount, sizeof(backend->compute_group_count));
    CopyMemory(backend->compute_group_size, selected->limits.maxComputeWorkGroupSize, sizeof(backend->compute_group_size));
    backend->compute_group_invocations = selected->limits.maxComputeWorkGroupInvocations;
    backend->physical_device_type = selected->deviceType;
    backend->framebuffer_limit = (VkExtent2D){
        .width = selected->limits.maxFramebufferWidth,
        .height = selected->limits.maxFramebufferHeight,
    };
    backend->viewport_count_limit=selected->limits.maxViewports;
    CopyMemory(backend->viewport_dimensions,selected->limits.maxViewportDimensions,sizeof(backend->viewport_dimensions));
    CopyMemory(backend->viewport_bounds,selected->limits.viewportBoundsRange,sizeof(backend->viewport_bounds));
    backend->vertex_stride_limit=selected->limits.maxVertexInputBindingStride;
    backend->indirect_limit=selected->limits.maxDrawIndirectCount;
    backend->uniform_range=selected->limits.maxUniformBufferRange;backend->uniform_alignment=selected->limits.minUniformBufferOffsetAlignment;
    backend->storage_range=selected->limits.maxStorageBufferRange;backend->storage_alignment=selected->limits.minStorageBufferOffsetAlignment;
    backend->sampler_limit=selected->limits.maxSamplerAllocationCount;
    backend->sampler_lod_bias=selected->limits.maxSamplerLodBias;
    backend->sampler_max_anisotropy=selected->limits.maxSamplerAnisotropy;
    backend->framebuffer_layers = selected->limits.maxFramebufferLayers;
    backend->framebuffer_samples = selected->limits.framebufferColorSampleCounts;
    backend->no_attachment_samples = selected->limits.framebufferNoAttachmentsSampleCounts;
    backend->standard_sample_locations = selected->limits.standardSampleLocations;
    backend->color_attachment_limit=selected->limits.maxColorAttachments;
    backend->depth_samples = selected->limits.framebufferDepthSampleCounts;
    backend->stencil_samples = selected->limits.framebufferStencilSampleCounts;
    snapshot->memory_heap_count = heaps.memoryHeapCount;
    snapshot->memory_type_count = heaps.memoryTypeCount;

    for (UINT index = 0; index < heaps.memoryHeapCount; ++index) {
        if (heaps.memoryHeaps[index].flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT) {
            if (UINT64_MAX - snapshot->device_local_heap_bytes < heaps.memoryHeaps[index].size) {
                return FALSE;
            }
            snapshot->device_local_heap_bytes += heaps.memoryHeaps[index].size;
        }
    }

    count = 0;

    if (extensions(backend->physical, NULL, &count, NULL) != VK_SUCCESS || count > QLDX12_EXTENSION_CAPACITY) {
        return FALSE;
    }

    names = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*names) * QLDX12_EXTENSION_CAPACITY);

    if (names == NULL) {
        return FALSE;
    }

    count = QLDX12_EXTENSION_CAPACITY;
    VkResult result = extensions(backend->physical, NULL, &count, names);
    backend->extensions = names;

    if (result != VK_SUCCESS || count > QLDX12_EXTENSION_CAPACITY) {
        return FALSE;
    }

    snapshot->device_extension_count = count;
    backend->extension_count = count;
    properties12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_PROPERTIES;
    properties2.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
    properties2.pNext = &properties12;
    properties(backend->physical, &properties2);
    core.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    vk11.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
    vk12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    vk13.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES;
    core.pNext = &vk11;
    vk11.pNext = &vk12;
    vk12.pNext = &vk13;
    void **tail = &vk13.pNext;

    if (extension_present(backend, VK_EXT_ROBUSTNESS_2_EXTENSION_NAME)) {
        robustness2.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT;
        *tail = &robustness2;
        tail = &robustness2.pNext;
    }
    if(extension_present(backend,VK_KHR_MAINTENANCE_5_EXTENSION_NAME)){
        maintenance5.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_5_FEATURES_KHR;*tail=&maintenance5;tail=&maintenance5.pNext;
    }
    if(extension_present(backend,VK_KHR_MAINTENANCE_8_EXTENSION_NAME)){maintenance8.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_8_FEATURES_KHR;*tail=&maintenance8;tail=&maintenance8.pNext;}
    if(extension_present(backend,VK_EXT_TRANSFORM_FEEDBACK_EXTENSION_NAME)){transform_feedback.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TRANSFORM_FEEDBACK_FEATURES_EXT;*tail=&transform_feedback;tail=&transform_feedback.pNext;}
    if (extension_present(backend, VK_EXT_DESCRIPTOR_BUFFER_EXTENSION_NAME)) {
        descriptor_buffer.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DESCRIPTOR_BUFFER_FEATURES_EXT;
        *tail = &descriptor_buffer;
        tail = &descriptor_buffer.pNext;
    }
    if(extension_present(backend,VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME)){
        *tail=&vertex_divisor;
        tail=&vertex_divisor.pNext;
        VkPhysicalDeviceVertexAttributeDivisorPropertiesKHR limits={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_PROPERTIES_KHR};
        VkPhysicalDeviceProperties2 observed={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,.pNext=&limits};properties(backend->physical,&observed);
        backend->vertex_divisors.maximum=limits.maxVertexAttribDivisor;backend->vertex_divisors.nonzero_first_instance=limits.supportsNonZeroFirstInstance;
    }
    if(extension_present(backend,VK_EXT_IMAGE_SLICED_VIEW_OF_3D_EXTENSION_NAME)){*tail=&sliced_views;tail=&sliced_views.pNext;}
    if(extension_present(backend,VK_EXT_DEPTH_BIAS_CONTROL_EXTENSION_NAME)){*tail=&depth_bias;tail=&depth_bias.pNext;}
    if(extension_present(backend,VK_EXT_DEPTH_CLIP_ENABLE_EXTENSION_NAME)){*tail=&depth_clip;tail=&depth_clip.pNext;}
    if(extension_present(backend,VK_EXT_BORDER_COLOR_SWIZZLE_EXTENSION_NAME)){*tail=&border_swizzle;tail=&border_swizzle.pNext;}
    if(extension_present(backend,VK_EXT_CUSTOM_BORDER_COLOR_EXTENSION_NAME)){
        *tail=&custom_border;tail=&custom_border.pNext;
        VkPhysicalDeviceCustomBorderColorPropertiesEXT limits={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_CUSTOM_BORDER_COLOR_PROPERTIES_EXT};
        VkPhysicalDeviceProperties2 observed={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,.pNext=&limits};properties(backend->physical,&observed);
        backend->custom_border_limit=limits.maxCustomBorderColorSamplers;
    }
    if(extension_present(backend,VK_EXT_IMAGE_VIEW_MIN_LOD_EXTENSION_NAME)){*tail=&view_min_lod;tail=&view_min_lod.pNext;}
    if(extension_present(backend,VK_EXT_DYNAMIC_RENDERING_UNUSED_ATTACHMENTS_EXTENSION_NAME)){*tail=&unused;tail=&unused.pNext;}
    if(extension_present(backend,VK_EXT_CONDITIONAL_RENDERING_EXTENSION_NAME)){*tail=&conditional;tail=&conditional.pNext;}
    if(extension_present(backend,VK_EXT_FRAGMENT_SHADER_INTERLOCK_EXTENSION_NAME)){*tail=&fragment_interlock;tail=&fragment_interlock.pNext;}
    if(extension_present(backend,VK_EXT_MESH_SHADER_EXTENSION_NAME)){*tail=&mesh_shader;tail=&mesh_shader.pNext;}
    if(extension_present(backend,VK_KHR_ACCELERATION_STRUCTURE_EXTENSION_NAME)){*tail=&accel_struct;tail=&accel_struct.pNext;}
    if(extension_present(backend,VK_KHR_RAY_TRACING_PIPELINE_EXTENSION_NAME)){*tail=&rt_pipeline;tail=&rt_pipeline.pNext;}
    if(extension_present(backend,VK_KHR_RAY_QUERY_EXTENSION_NAME)){*tail=&ray_query;tail=&ray_query.pNext;}
    if(extension_present(backend,VK_KHR_FRAGMENT_SHADING_RATE_EXTENSION_NAME)){*tail=&frag_shading_rate;tail=&frag_shading_rate.pNext;}
    features(backend->physical, &core);
    backend->shader_float64=core.features.shaderFloat64!=VK_FALSE;
    backend->shader_float16=vk12.shaderFloat16!=VK_FALSE;
    backend->shader_int16=core.features.shaderInt16!=VK_FALSE;
    backend->shader_stencil_export=extension_present(backend,VK_EXT_SHADER_STENCIL_EXPORT_EXTENSION_NAME);
    backend->fragment_shader_interlock=extension_present(backend,VK_EXT_FRAGMENT_SHADER_INTERLOCK_EXTENSION_NAME) &&
        fragment_interlock.fragmentShaderPixelInterlock!=VK_FALSE &&
        fragment_interlock.fragmentShaderSampleInterlock!=VK_FALSE;
    backend->mesh_shader=extension_present(backend,VK_EXT_MESH_SHADER_EXTENSION_NAME) &&
        mesh_shader.meshShader!=VK_FALSE && mesh_shader.taskShader!=VK_FALSE;
    backend->raytracing_tier_1_0=extension_present(backend,VK_KHR_ACCELERATION_STRUCTURE_EXTENSION_NAME) &&
        extension_present(backend,VK_KHR_RAY_TRACING_PIPELINE_EXTENSION_NAME) &&
        extension_present(backend,VK_KHR_DEFERRED_HOST_OPERATIONS_EXTENSION_NAME) &&
        accel_struct.accelerationStructure!=VK_FALSE &&
        rt_pipeline.rayTracingPipeline!=VK_FALSE;
    backend->ray_query=backend->raytracing_tier_1_0 &&
        extension_present(backend,VK_KHR_RAY_QUERY_EXTENSION_NAME) &&
        ray_query.rayQuery!=VK_FALSE;
    backend->vrs_tier_1=extension_present(backend,VK_KHR_FRAGMENT_SHADING_RATE_EXTENSION_NAME) &&
        frag_shading_rate.pipelineFragmentShadingRate!=VK_FALSE;
    backend->vrs_tier_2=backend->vrs_tier_1 &&
        frag_shading_rate.attachmentFragmentShadingRate!=VK_FALSE &&
        frag_shading_rate.primitiveFragmentShadingRate!=VK_FALSE;
    backend->conditional_rendering=conditional.conditionalRendering;
    backend->border_color_swizzle=border_swizzle.borderColorSwizzle && border_swizzle.borderColorSwizzleFromImage;
    backend->custom_border_color=custom_border.customBorderColors && custom_border.customBorderColorWithoutFormat && backend->custom_border_limit;
    backend->image_view_min_lod=view_min_lod.minLod;
    backend->unused_attachments=unused.dynamicRenderingUnusedAttachments;
    backend->depth_range_unrestricted=extension_present(backend,VK_EXT_DEPTH_RANGE_UNRESTRICTED_EXTENSION_NAME);
    backend->native_input_coverage=extension_present(backend,"VK_QEMU_native_input_coverage");
    backend->sliced_storage_views=sliced_views.imageSlicedViewOf3D;
    backend->vertex_divisors.supported=vertex_divisor.vertexAttributeInstanceRateDivisor;
    backend->vertex_divisors.zero=vertex_divisor.vertexAttributeInstanceRateZeroDivisor;
    if (vk12.bufferDeviceAddress) {
        backend->max_addressable_buffer = min(buffer_limits.maxBufferSize, allocation_limits.maxMemoryAllocationSize);
    }
    /* The pinned compiler emits Geometry and vertex Layer capabilities. */
    backend->transform_feedback=transform_feedback.transformFeedback!=VK_FALSE;backend->geometry_streams=transform_feedback.geometryStreams && core.features.geometryShader;
    backend->geometry_shader=core.features.geometryShader!=VK_FALSE;
    backend->multi_viewport=core.features.multiViewport!=VK_FALSE;
    backend->tessellation_shader=core.features.tessellationShader!=VK_FALSE;
    backend->layer_output = core.features.geometryShader && vk12.shaderOutputLayer;
    backend->full_draw_index_uint32=core.features.fullDrawIndexUint32;
    backend->sparse_buffers=core.features.sparseBinding&&core.features.sparseResidencyBuffer&&core.features.sparseResidencyAliased;
    backend->sparse_images2d=core.features.sparseBinding&&core.features.sparseResidencyImage2D&&core.features.sparseResidencyAliased;
    backend->sparse_images3d=core.features.sparseBinding&&core.features.sparseResidencyImage3D&&core.features.sparseResidencyAliased;
    backend->sparse_address_space=selected->limits.sparseAddressSpaceSize;
    backend->sampler_anisotropy=core.features.samplerAnisotropy!=VK_FALSE;
    backend->gather_extended=core.features.shaderImageGatherExtended && selected->limits.minTexelGatherOffset<=-32 && selected->limits.maxTexelGatherOffset>=31;
    backend->dual_source_blend=core.features.dualSrcBlend!=VK_FALSE;backend->sample_rate_shading=core.features.sampleRateShading!=VK_FALSE;backend->independent_blend=core.features.independentBlend!=VK_FALSE;backend->vertex_stores=core.features.vertexPipelineStoresAndAtomics!=VK_FALSE;backend->fragment_stores=core.features.fragmentStoresAndAtomics!=VK_FALSE;backend->sampled_array_indexing=core.features.shaderSampledImageArrayDynamicIndexing!=VK_FALSE;backend->sampled_array_nonuniform=vk12.shaderSampledImageArrayNonUniformIndexing!=VK_FALSE;backend->uniform_array_indexing=core.features.shaderUniformBufferArrayDynamicIndexing!=VK_FALSE;backend->uniform_array_nonuniform=vk12.shaderUniformBufferArrayNonUniformIndexing!=VK_FALSE;backend->storage_array_indexing=core.features.shaderStorageBufferArrayDynamicIndexing!=VK_FALSE;backend->storage_array_nonuniform=vk12.shaderStorageBufferArrayNonUniformIndexing!=VK_FALSE;backend->texel_array_indexing=vk12.shaderUniformTexelBufferArrayDynamicIndexing!=VK_FALSE;backend->texel_array_nonuniform=vk12.shaderUniformTexelBufferArrayNonUniformIndexing!=VK_FALSE;backend->storage_texel_array_indexing=vk12.shaderStorageTexelBufferArrayDynamicIndexing!=VK_FALSE;backend->storage_texel_array_nonuniform=vk12.shaderStorageTexelBufferArrayNonUniformIndexing!=VK_FALSE;backend->storage_image_array_indexing=core.features.shaderStorageImageArrayDynamicIndexing!=VK_FALSE;backend->storage_image_array_nonuniform=vk12.shaderStorageImageArrayNonUniformIndexing!=VK_FALSE;backend->sampled_ms_array=core.features.shaderStorageImageMultisample!=VK_FALSE;backend->sampled_cube_array=core.features.imageCubeArray!=VK_FALSE;backend->storage_read_without_format=core.features.shaderStorageImageReadWithoutFormat!=VK_FALSE;backend->storage_write_without_format=core.features.shaderStorageImageWriteWithoutFormat!=VK_FALSE;backend->storage_extended_formats=core.features.shaderStorageImageExtendedFormats!=VK_FALSE;
    backend->fill_mode_non_solid=core.features.fillModeNonSolid!=VK_FALSE;
    backend->clip_distance=core.features.shaderClipDistance && selected->limits.maxClipDistances>=8 && (!core.features.shaderCullDistance || selected->limits.maxCombinedClipAndCullDistances>=8);
    backend->cull_distance=core.features.shaderCullDistance && selected->limits.maxCullDistances>=8 && selected->limits.maxCombinedClipAndCullDistances>=8;
    backend->depth_clamp=core.features.depthClamp!=VK_FALSE;backend->depth_clip_enable=depth_clip.depthClipEnable!=VK_FALSE;
    backend->depth_bias_clamp=core.features.depthBiasClamp!=VK_FALSE;backend->depth_bias_float=depth_bias.depthBiasControl && depth_bias.floatRepresentation;
    backend->texture_compression_bc=core.features.textureCompressionBC!=VK_FALSE;
    backend->pipeline_statistics=core.features.pipelineStatisticsQuery!=VK_FALSE;
    backend->occlusion_precise=core.features.occlusionQueryPrecise!=VK_FALSE;
    backend->indirect_first_instance=core.features.drawIndirectFirstInstance!=VK_FALSE;
    backend->multi_draw_indirect=core.features.multiDrawIndirect!=VK_FALSE;
    backend->maintenance5=maintenance5.maintenance5!=VK_FALSE;backend->maintenance8=maintenance8.maintenance8!=VK_FALSE;
#define QLDX12_BOOL(field, value) snapshot->field = ((value) != VK_FALSE)
    QLDX12_BOOL(robust_buffer_access, core.features.robustBufferAccess);
    QLDX12_BOOL(full_draw_index_uint32, core.features.fullDrawIndexUint32);
    QLDX12_BOOL(shader_int64, core.features.shaderInt64);
    QLDX12_BOOL(shader_float64, core.features.shaderFloat64);
    QLDX12_BOOL(shader_draw_parameters, vk11.shaderDrawParameters);
    QLDX12_BOOL(timeline_semaphore, vk12.timelineSemaphore);
    QLDX12_BOOL(buffer_device_address, vk12.bufferDeviceAddress);
    QLDX12_BOOL(descriptor_indexing, vk12.descriptorIndexing);
    QLDX12_BOOL(synchronization2, vk13.synchronization2);
    QLDX12_BOOL(dynamic_rendering, vk13.dynamicRendering);
    QLDX12_BOOL(maintenance4, vk13.maintenance4);
    QLDX12_BOOL(shader_demote_to_helper_invocation, vk13.shaderDemoteToHelperInvocation);
#undef QLDX12_BOOL
#define QLDX12_EVIDENCE_BOOL(field, value) evidence->field = ((value) != VK_FALSE)
    QLDX12_EVIDENCE_BOOL(sampler_mirror_clamp_to_edge, vk12.samplerMirrorClampToEdge);
    QLDX12_EVIDENCE_BOOL(robust_buffer_access2, robustness2.robustBufferAccess2);
    QLDX12_EVIDENCE_BOOL(robust_image_access2, robustness2.robustImageAccess2);
    QLDX12_EVIDENCE_BOOL(null_descriptor, robustness2.nullDescriptor);
    QLDX12_EVIDENCE_BOOL(shader_storage_texel_buffer_array_non_uniform_indexing, vk12.shaderStorageTexelBufferArrayNonUniformIndexing);
    QLDX12_EVIDENCE_BOOL(shader_storage_image_array_non_uniform_indexing, vk12.shaderStorageImageArrayNonUniformIndexing);
    QLDX12_EVIDENCE_BOOL(descriptor_binding_variable_descriptor_count, vk12.descriptorBindingVariableDescriptorCount);
    QLDX12_EVIDENCE_BOOL(robust_buffer_access_update_after_bind, properties12.robustBufferAccessUpdateAfterBind);
    QLDX12_EVIDENCE_BOOL(descriptor_buffer_feature, descriptor_buffer.descriptorBuffer);
    QLDX12_EVIDENCE_BOOL(shader_float16, vk12.shaderFloat16);
    QLDX12_EVIDENCE_BOOL(shader_int16, core.features.shaderInt16);
    QLDX12_EVIDENCE_BOOL(shader_storage_image_read_without_format, core.features.shaderStorageImageReadWithoutFormat);
    QLDX12_EVIDENCE_BOOL(shader_storage_image_write_without_format, core.features.shaderStorageImageWriteWithoutFormat);
    QLDX12_EVIDENCE_BOOL(fragment_shader_pixel_interlock, fragment_interlock.fragmentShaderPixelInterlock);
    QLDX12_EVIDENCE_BOOL(fragment_shader_sample_interlock, fragment_interlock.fragmentShaderSampleInterlock);
    QLDX12_EVIDENCE_BOOL(mesh_shader, mesh_shader.meshShader);
    QLDX12_EVIDENCE_BOOL(task_shader, mesh_shader.taskShader);
    QLDX12_EVIDENCE_BOOL(acceleration_structure, accel_struct.accelerationStructure);
    QLDX12_EVIDENCE_BOOL(ray_tracing_pipeline, rt_pipeline.rayTracingPipeline);
    QLDX12_EVIDENCE_BOOL(ray_query, ray_query.rayQuery);
    QLDX12_EVIDENCE_BOOL(pipeline_fragment_shading_rate, frag_shading_rate.pipelineFragmentShadingRate);
    QLDX12_EVIDENCE_BOOL(primitive_fragment_shading_rate, frag_shading_rate.primitiveFragmentShadingRate);
    QLDX12_EVIDENCE_BOOL(attachment_fragment_shading_rate, frag_shading_rate.attachmentFragmentShadingRate);
#undef QLDX12_EVIDENCE_BOOL
    evidence->max_per_stage_update_after_bind_sampled_images = properties12.maxPerStageDescriptorUpdateAfterBindSampledImages;
    evidence->max_per_stage_update_after_bind_storage_images = properties12.maxPerStageDescriptorUpdateAfterBindStorageImages;
    evidence->max_per_stage_update_after_bind_storage_buffers = properties12.maxPerStageDescriptorUpdateAfterBindStorageBuffers;
    return TRUE;
}

static BOOL physical_snapshot(struct backend_context *backend,
    PFN_vkGetInstanceProcAddr get, const QLGA_ADAPTER_IDENTITY *expected,
    QLDX12_BACKEND_SNAPSHOT *snapshot, QLDX12_EVIDENCE *evidence)
{
    struct physical_scratch *scratch = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*scratch));
    BOOL result;

    if (!scratch) {
        return FALSE;
    }

    result = physical_snapshot_inner(backend, get, expected, snapshot, evidence, scratch);
    HeapFree(GetProcessHeap(), 0, scratch);
    return result;
}

static BOOL win32_wsi_available(PFN_vkGetInstanceProcAddr get)
{
    enum { INSTANCE_EXTENSION_LIMIT = 128 };
    PFN_vkEnumerateInstanceExtensionProperties enumerate =
        (PFN_vkEnumerateInstanceExtensionProperties)(uintptr_t)
        get(VK_NULL_HANDLE, "vkEnumerateInstanceExtensionProperties");
    uint32_t count = 0;

    if (!enumerate || enumerate(NULL, &count, NULL) != VK_SUCCESS ||
        !count || count > INSTANCE_EXTENSION_LIMIT)
        return FALSE;

    VkExtensionProperties *properties = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY,
        count * sizeof(*properties));

    if (!properties)
        return FALSE;

    BOOL surface = FALSE, win32 = FALSE;

    if (enumerate(NULL, &count, properties) == VK_SUCCESS) {
        for (uint32_t i = 0; i < count; ++i) {
            surface |= lstrcmpA(properties[i].extensionName, VK_KHR_SURFACE_EXTENSION_NAME) == 0;
            win32 |= lstrcmpA(properties[i].extensionName, VK_KHR_WIN32_SURFACE_EXTENSION_NAME) == 0;
        }
    }
    HeapFree(GetProcessHeap(), 0, properties);
    return surface && win32;
}

HRESULT ql_dx12_backend_create(uintptr_t runtime_handle, QLDX12_BACKEND_SNAPSHOT *snapshot,
    uintptr_t *out_backend, uint32_t *guest_dimension, QLDX12_EVIDENCE *evidence)
{
    const struct runtime_context *runtime = (const void *)runtime_handle;
    struct backend_context *backend;
    QLGA_ADAPTER_IDENTITY identity = {0};
    WCHAR loader_path[MAX_PATH], icd_path[MAX_PATH];
    PFN_vkGetInstanceProcAddr get, driver_get;
    PFN_vkCreateInstance create;
    PFN_vkDestroyInstance destroy_export;
    VkApplicationInfo application = {0};
    VkDirectDriverLoadingInfoLUNARG driver = {0};
    VkDirectDriverLoadingListLUNARG drivers = {0};
    VkInstanceCreateInfo instance_info = {0};
    const char *instance_extensions[] = {
        VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME,
        VK_KHR_SURFACE_EXTENSION_NAME,
        VK_KHR_WIN32_SURFACE_EXTENSION_NAME,
    };
    HRESULT status;

    *out_backend = 0;
    *guest_dimension = 0;
    status = selected_identity(runtime, &identity, guest_dimension);

    if (FAILED(status)) {
        return status;
    }
    if (!sibling_path(LOADER_SUFFIX, ARRAYSIZE(LOADER_SUFFIX), loader_path) ||
        !sibling_path(ICD_SUFFIX, ARRAYSIZE(ICD_SUFFIX), icd_path)) {
        return HRESULT_FROM_WIN32(ERROR_BAD_PATHNAME);
    }

    backend = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*backend));

    if (backend == NULL) {
        return E_OUTOFMEMORY;
    }

    backend->loader = load_exact(loader_path);
    backend->icd = load_exact(icd_path);

    if (!backend->loader || !backend->icd) {
        ql_dx12_backend_destroy((uintptr_t)backend);
        return HRESULT_FROM_WIN32(ERROR_MOD_NOT_FOUND);
    }

    get = (PFN_vkGetInstanceProcAddr)(uintptr_t)GetProcAddress(backend->loader, "vkGetInstanceProcAddr");
    driver_get = (PFN_vkGetInstanceProcAddr)(uintptr_t)GetProcAddress(backend->icd, "vk_icdGetInstanceProcAddr");
    create = get ? (PFN_vkCreateInstance)(uintptr_t)get(VK_NULL_HANDLE, "vkCreateInstance") : NULL;
    /* Resolve the loader destruction thunk before creation. It accepts loader
     * dispatch handles; calling an ICD destructor on such a handle is invalid. */
    destroy_export = (PFN_vkDestroyInstance)(uintptr_t)GetProcAddress(backend->loader, "vkDestroyInstance");

    if (!create || !driver_get || !destroy_export) {
        ql_dx12_backend_destroy((uintptr_t)backend);
        return E_NOINTERFACE;
    }

    backend->destroy = destroy_export;
    backend->get = get;

    application.sType = VK_STRUCTURE_TYPE_APPLICATION_INFO;
    application.pApplicationName = "Lightning native D3D12 selected backend snapshot";
    application.apiVersion = QLDX12_REQUIRED_VULKAN_API;
    driver.sType = VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG;
    driver.pfnGetInstanceProcAddr = driver_get;
    drivers.sType = VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG;
    drivers.mode = VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG;
    drivers.driverCount = 1;
    drivers.pDrivers = &driver;
    instance_info.sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO;
    instance_info.pNext = &drivers;
    instance_info.pApplicationInfo = &application;
    BOOL use_wsi = win32_wsi_available(driver_get);
    instance_info.enabledExtensionCount = use_wsi ? ARRAYSIZE(instance_extensions) : 1;
    instance_info.ppEnabledExtensionNames = instance_extensions;
    VkResult created = create(&instance_info, NULL, &backend->instance);

    if (use_wsi && created == VK_ERROR_EXTENSION_NOT_PRESENT) {
        /* Older and modeled ICDs can continue to use the offscreen entry points. */
        instance_info.enabledExtensionCount = 1;
        backend->instance = VK_NULL_HANDLE;
        created = create(&instance_info, NULL, &backend->instance);
    } else {
        backend->wsi_enabled = use_wsi && created == VK_SUCCESS;
    }

    if (created != VK_SUCCESS || backend->instance == VK_NULL_HANDLE) {
        /* A conforming failed vkCreateInstance produces no instance. */
        backend->instance = VK_NULL_HANDLE;
        ql_dx12_backend_destroy((uintptr_t)backend);
        return E_FAIL;
    }

    if (!physical_snapshot(backend, get, &identity, snapshot, evidence)) {
        ql_dx12_backend_destroy((uintptr_t)backend);
        return E_NOINTERFACE;
    }

    *out_backend = (uintptr_t)backend;
    return S_OK;
}

void ql_dx12_backend_heap_budgets(uintptr_t handle, QLDX12_PHYSICAL_HEAP_BUDGETS *output)
{
    const struct backend_context *backend = (const void *)handle;
    const VkPhysicalDeviceMemoryProperties *memory = &backend->memory;
    VkPhysicalDeviceMemoryBudgetPropertiesEXT budgets = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_BUDGET_PROPERTIES_EXT,
    };
    VkPhysicalDeviceMemoryProperties2 query = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MEMORY_PROPERTIES_2,
        .pNext = &budgets,
    };

    if (extension_present(backend, VK_EXT_MEMORY_BUDGET_EXTENSION_NAME)) {
        PFN_vkGetPhysicalDeviceMemoryProperties2 get =
            (PFN_vkGetPhysicalDeviceMemoryProperties2)(uintptr_t)backend->get(
                backend->instance, "vkGetPhysicalDeviceMemoryProperties2");
        if (get) {
            get(backend->physical, &query);
        }
    }
    output->heap_count = memory->memoryHeapCount;
    output->type_count = memory->memoryTypeCount;
    for (UINT i = 0; i < memory->memoryTypeCount; ++i) {
        output->type_to_heap[i] = memory->memoryTypes[i].heapIndex;
    }
    for (UINT i = 0; i < memory->memoryHeapCount; ++i) {
        QLDX12_HEAP_BUDGET *heap = &output->heaps[i];
        heap->capacity = memory->memoryHeaps[i].size;
        if (memory->memoryHeaps[i].flags & VK_MEMORY_HEAP_DEVICE_LOCAL_BIT) {
            heap->flags |= QLDX12_HEAP_DEVICE_LOCAL;
        }
        if (query.memoryProperties.memoryHeapCount == memory->memoryHeapCount &&
            query.memoryProperties.memoryHeaps[i].size == heap->capacity &&
            budgets.heapBudget[i] && budgets.heapBudget[i] <= heap->capacity) {
            heap->flags |= QLDX12_HEAP_BUDGET_VALID;
            heap->budget = budgets.heapBudget[i];
            heap->usage = budgets.heapUsage[i];
        }
    }
}

/* Immutable physical queue data; the Rust initializing state or a reader lease
 * pins this backend until the copy completes. No official layout escapes C. */
unsigned char ql_dx12_backend_queue_candidate(uintptr_t handle, uint32_t index,
    QLDX12_QUEUE_CANDIDATE *candidate)
{
    const struct backend_context *backend = (const void *)handle;

    if (!backend || !candidate || index >= backend->family_count) {
        return 0;
    }
    candidate->graphics = (backend->families[index].queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0;
    candidate->compute = (backend->families[index].queueFlags & VK_QUEUE_COMPUTE_BIT) != 0;
    candidate->count = backend->families[index].queueCount;
    return 1;
}

struct device_context {
    BOOL sparse_buffers,sparse_images2d,sparse_images3d;VkDeviceSize sparse_address_space;
    QLDX12_BUFFER_ACCESS_BATCH *buffer_accesses;
    QLDX12_IMAGE_ACCESS_BATCH *image_accesses;
    /* Borrowed selected-instance dispatch stays pinned by Rust device/parent
     * ownership; format queries are lazy graphics operations outside its lock. */
    VkInstance instance;
    VkPhysicalDevice physical;
    PFN_vkGetInstanceProcAddr get_instance;
    VkDevice device;
    PFN_vkDestroyDevice destroy;
    uintptr_t queue_owner;
    PFN_QLV_QUEUE_BINDING native_queue_binding;
    QLDX12_NATIVE_QUEUE_EXPORTS native_exports;
    VkQueue queue;
    BOOL wsi_enabled;
    UINT family;
    PFN_vkGetDeviceProcAddr get;
    VkPhysicalDeviceMemoryProperties memory;
    VkDeviceSize max_addressable_buffer,so_size_limit;
    UINT maximum_allocations;
    VkPhysicalDeviceType physical_device_type;
    VkExtent2D framebuffer_limit;
    uint32_t compute_group_count[3], compute_group_size[3], compute_group_invocations;
    uint32_t framebuffer_layers;
    VkSampleCountFlags framebuffer_samples;
    VkSampleCountFlags no_attachment_samples;
    BOOL standard_sample_locations;
    VkSampleCountFlags depth_samples;
    VkSampleCountFlags stencil_samples;
    BOOL conditional_rendering;
    BOOL layer_output,geometry_shader,tessellation_shader,transform_feedback,geometry_streams,multi_viewport;
    uint32_t viewport_count_limit,viewport_dimensions[2];
    float viewport_bounds[2];
    BOOL full_draw_index_uint32;
    uint32_t vertex_stride_limit;
    uint32_t uniform_range,storage_range;
    VkDeviceSize uniform_alignment,storage_alignment;
    uint32_t sampler_limit;
    float sampler_lod_bias, sampler_max_anisotropy;
    BOOL sampler_anisotropy;
    BOOL gather_extended,dual_source_blend,sample_rate_shading,independent_blend,vertex_stores,fragment_stores,sampled_array_indexing,sampled_array_nonuniform,uniform_array_indexing,uniform_array_nonuniform,storage_array_indexing,storage_array_nonuniform,texel_array_indexing,texel_array_nonuniform,storage_texel_array_indexing,storage_texel_array_nonuniform,storage_image_array_indexing,storage_image_array_nonuniform,sampled_ms_array,sampled_cube_array,storage_read_without_format,storage_write_without_format,storage_extended_formats;
    BOOL fill_mode_non_solid;
    BOOL depth_clamp,clip_distance,cull_distance;
    BOOL depth_bias_clamp,depth_bias_float,depth_clip_enable;
    BOOL pipeline_statistics,occlusion_precise,stream_queries,texture_compression_bc;
    BOOL indirect_first_instance,multi_draw_indirect,maintenance5,maintenance8;
    QLDX12_VERTEX_DIVISOR_CAPS vertex_divisors;
    BOOL sliced_storage_views;
    BOOL border_color_swizzle;
    BOOL custom_border_color;uint32_t custom_border_limit;
    BOOL image_view_min_lod;
    BOOL unused_attachments;
    BOOL depth_range_unrestricted,native_input_coverage;
    BOOL shader_float64,shader_float16,shader_int16,shader_stencil_export,fragment_shader_interlock;
    BOOL mesh_shader,raytracing_tier_1_0,ray_query,vrs_tier_1,vrs_tier_2;
    uint32_t indirect_limit;
    uint32_t color_attachment_limit;
    BOOL shared_images;
    volatile LONG sampler_count,custom_sampler_count;
    uint32_t timestamp_bits,stream_count;
};

struct scratch_budget_sample {QLDX12_PHYSICAL_HEAP_BUDGETS *physical;uint64_t bytes;uint32_t allocations;};
static HRESULT scratch_budget_visit(void *context,uintptr_t owner,BOOL image)
{
 struct scratch_budget_sample *s=context;uint64_t bytes=0;uint32_t type=0;
 if(!(image?ql_dx12_image_memory_allocation(owner,&bytes,&type):ql_dx12_buffer_memory_allocation(owner,&bytes,&type)) || !bytes || type>=s->physical->type_count)return E_FAIL;
 const UINT heap=s->physical->type_to_heap[type];if(heap>=s->physical->heap_count)return E_FAIL;
 QLDX12_HEAP_BUDGET *h=&s->physical->heaps[heap];
 if(bytes>UINT64_MAX-h->owned_bytes || h->owned_allocations==UINT32_MAX || bytes>UINT64_MAX-s->bytes || s->allocations==UINT32_MAX)return E_FAIL;
 h->owned_bytes+=bytes;h->owned_allocations++;s->bytes+=bytes;s->allocations++;return S_OK;
}
HRESULT ql_dx12_device_scratch_budget(uintptr_t handle,QLDX12_PHYSICAL_HEAP_BUDGETS *physical,uint64_t *bytes,uint32_t *allocations)
{
 if(!physical || !bytes || !allocations)return E_INVALIDARG;
 *bytes=0;*allocations=0;if(!handle)return S_OK;
 const struct device_context *device=(const void*)handle;struct scratch_budget_sample sample={.physical=physical};
 HRESULT status=ql_dx12_queue_visit_allocations(device->queue_owner,&sample,scratch_budget_visit);
 if(SUCCEEDED(status)){*bytes=sample.bytes;*allocations=sample.allocations;}return status;
}

static uintptr_t track_buffer(struct device_context *device,uintptr_t handle)
{
    return !device->buffer_accesses || SUCCEEDED(ql_dx12_buffer_access_add(device->buffer_accesses,handle,device->device))?handle:0;
}
static uintptr_t track_image(struct device_context *device,uintptr_t handle)
{
    return !device->image_accesses || SUCCEEDED(ql_dx12_image_access_add(device->image_accesses,handle,device->device))?handle:0;
}
static uintptr_t track_image_view(struct device_context *device,uintptr_t handle)
{
    if(device->image_accesses){uintptr_t backing=0;
        HRESULT status=ql_dx12_image_view_backing(handle,device->device,&backing);
        if(SUCCEEDED(status))status=ql_dx12_image_access_add(device->image_accesses,backing,device->device);
        if(FAILED(status)){device->image_accesses->status=status;return 0;}}
    return handle;
}



HRESULT ql_dx12_device_native_queue_exports(uintptr_t handle,QLDX12_NATIVE_QUEUE_EXPORTS *output)
{
    const struct device_context *device=(const void*)handle;
    if(!device || !output)return E_INVALIDARG;
    if(!device->native_exports.submit || !device->native_exports.stage || !device->native_exports.cancel)return E_NOINTERFACE;
    *output=device->native_exports;return S_OK;
}

/* Identity-only export: no allocation, Vulkan submission or runtime callback.
 * The native child claim retains the selected device throughout the call. */
HRESULT ql_dx12_device_native_queue_binding(uintptr_t handle,QLV_NATIVE_CONTEXT *output)
{
    const struct device_context *device=(const void*)handle;
    if(!device || !output)return E_INVALIDARG;
    if(!device->native_queue_binding)return E_NOINTERFACE;
    QLV_NATIVE_CONTEXT binding={0};
    VkResult result=device->native_queue_binding(device->queue,sizeof(binding),&binding);
    if(result!=VK_SUCCESS)return result==VK_ERROR_DEVICE_LOST ? DXGI_ERROR_DEVICE_REMOVED : E_FAIL;
    if(binding.magic!=QLV_NATIVE_CONTEXT_MAGIC || binding.version!=QLV_NATIVE_CONTEXT_VERSION ||
       binding.bytes!=sizeof(binding) || !binding.session || !binding.queue_key)return E_FAIL;
    *output=binding;
    return S_OK;
}

/* Fallible draining is owned by the queue helper. A failure retains both owner
 * and device intact, so adapter retirement can be retried without freeing work. */
HRESULT ql_dx12_device_drain(uintptr_t handle)
{
    struct device_context *device = (void *)handle;
    HRESULT status;

    if (!device) { return S_OK; }
    status = ql_dx12_queue_destroy(device->queue_owner);
    if (SUCCEEDED(status)) { device->queue_owner = 0; }
    return status;
}

/* Caller has successfully drained and destroyed every child resource. No
 * fallible work remains after this point; the queue owner has been consumed. */
void ql_dx12_device_destroy(uintptr_t handle)
{
    struct device_context *device = (void *)handle;

    if (device) {
        device->destroy(device->device, NULL);
        HeapFree(GetProcessHeap(), 0, device);
    }
}

/* Rust has admitted the exact conservative feature subset and queue family.
 * These are genuine Vulkan structures from the pinned headers. Zero-initialized
 * fields stay disabled, including descriptor buffers, capture/replay and sparse
 * features. This creates a Vulkan backend object, never a D3D12 DDI device. */
static HRESULT create_history_storage(uintptr_t,uint64_t,uintptr_t*,VkBuffer*);
HRESULT ql_dx12_device_create(uintptr_t handle, uint32_t family, uint32_t shared_images, uintptr_t *out_device,
    uint32_t *enabled_extensions)
{
    const struct backend_context *backend = (const void *)handle;
    struct device_context *device;
    PFN_vkCreateDevice create;
    PFN_vkDestroySemaphore destroy_semaphore;
    PFN_vkGetDeviceProcAddr get_device;
    PFN_vkGetDeviceQueue get_queue;
    VkQueue queue = VK_NULL_HANDLE;
    VkPhysicalDeviceFeatures2 core = {0};
    VkPhysicalDeviceVulkan11Features vk11 = {0};
    VkPhysicalDeviceVulkan12Features vk12 = {0};
    VkPhysicalDeviceVulkan13Features vk13 = {0};
    VkPhysicalDeviceRobustness2FeaturesEXT robustness2 = {0};
    VkPhysicalDeviceMaintenance5FeaturesKHR maintenance5={0};
    VkPhysicalDeviceMaintenance8FeaturesKHR maintenance8={0};
    VkPhysicalDeviceConditionalRenderingFeaturesEXT conditional={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_CONDITIONAL_RENDERING_FEATURES_EXT};
    VkPhysicalDeviceTransformFeedbackFeaturesEXT transform_feedback={0};
    VkPhysicalDeviceVertexAttributeDivisorFeaturesKHR vertex_divisor={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VERTEX_ATTRIBUTE_DIVISOR_FEATURES_KHR};
    VkPhysicalDeviceImageSlicedViewOf3DFeaturesEXT sliced_views={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_SLICED_VIEW_OF_3D_FEATURES_EXT};
    VkPhysicalDeviceDepthBiasControlFeaturesEXT depth_bias={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEPTH_BIAS_CONTROL_FEATURES_EXT};
    VkPhysicalDeviceDepthClipEnableFeaturesEXT depth_clip={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DEPTH_CLIP_ENABLE_FEATURES_EXT};
    VkPhysicalDeviceBorderColorSwizzleFeaturesEXT border_swizzle={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_BORDER_COLOR_SWIZZLE_FEATURES_EXT};
    VkPhysicalDeviceCustomBorderColorFeaturesEXT custom_border={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_CUSTOM_BORDER_COLOR_FEATURES_EXT};
    VkPhysicalDeviceImageViewMinLodFeaturesEXT view_min_lod={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_VIEW_MIN_LOD_FEATURES_EXT};
    VkPhysicalDeviceDynamicRenderingUnusedAttachmentsFeaturesEXT unused={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_DYNAMIC_RENDERING_UNUSED_ATTACHMENTS_FEATURES_EXT};
    VkPhysicalDeviceFragmentShaderInterlockFeaturesEXT fragment_interlock={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADER_INTERLOCK_FEATURES_EXT};
    VkPhysicalDeviceMeshShaderFeaturesEXT mesh_shader={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MESH_SHADER_FEATURES_EXT};
    VkPhysicalDeviceAccelerationStructureFeaturesKHR accel_struct={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ACCELERATION_STRUCTURE_FEATURES_KHR};
    VkPhysicalDeviceRayTracingPipelineFeaturesKHR rt_pipeline={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_TRACING_PIPELINE_FEATURES_KHR};
    VkPhysicalDeviceRayQueryFeaturesKHR ray_query={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_RAY_QUERY_FEATURES_KHR};
    VkPhysicalDeviceFragmentShadingRateFeaturesKHR frag_shading_rate={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FRAGMENT_SHADING_RATE_FEATURES_KHR};
    VkDeviceQueueCreateInfo queue_info = {0};
    VkDeviceCreateInfo info = {0};
    const char *extensions[28] = {VK_EXT_ROBUSTNESS_2_EXTENSION_NAME,VK_KHR_PUSH_DESCRIPTOR_EXTENSION_NAME};
    const float priority = 1.0f;
    const VkQueueFlags required = VK_QUEUE_GRAPHICS_BIT | VK_QUEUE_COMPUTE_BIT;
    HRESULT status;

    *out_device = 0;
    if (!backend || family >= backend->family_count ||
        backend->families[family].queueCount == 0 ||
        (backend->families[family].queueFlags & required) != required) {
        return E_INVALIDARG;
    }
    if (shared_images && !extension_present(backend, VK_KHR_EXTERNAL_MEMORY_WIN32_EXTENSION_NAME)) {
        return E_NOINTERFACE;
    }
    device = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*device));
    if (!device) {
        return E_OUTOFMEMORY;
    }
    create = (PFN_vkCreateDevice)(uintptr_t)backend->get(backend->instance, "vkCreateDevice");
    device->destroy = (PFN_vkDestroyDevice)(uintptr_t)backend->get(backend->instance, "vkDestroyDevice");
    destroy_semaphore = (PFN_vkDestroySemaphore)(uintptr_t)backend->get(backend->instance, "vkDestroySemaphore");
    get_device = (PFN_vkGetDeviceProcAddr)(uintptr_t)backend->get(backend->instance, "vkGetDeviceProcAddr");

    /* Bind genuine loader dispatch cleanup thunks before any successful create. */
    if (!create || !device->destroy || !destroy_semaphore || !get_device) {
        HeapFree(GetProcessHeap(), 0, device);
        return E_NOINTERFACE;
    }
    core.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
    core.pNext = &vk11;
    core.features.robustBufferAccess = VK_TRUE;
    device->sparse_buffers=backend->sparse_buffers && backend->sparse_address_space &&
        (backend->families[family].queueFlags&VK_QUEUE_SPARSE_BINDING_BIT);
    device->sparse_address_space=backend->sparse_address_space;
    device->sparse_images2d=backend->sparse_images2d && backend->sparse_address_space && (backend->families[family].queueFlags&VK_QUEUE_SPARSE_BINDING_BIT);
    device->sparse_images3d=backend->sparse_images3d && backend->sparse_address_space && (backend->families[family].queueFlags&VK_QUEUE_SPARSE_BINDING_BIT);
    core.features.sparseBinding=device->sparse_buffers||device->sparse_images2d||device->sparse_images3d;core.features.sparseResidencyBuffer=device->sparse_buffers;core.features.sparseResidencyImage2D=device->sparse_images2d;core.features.sparseResidencyImage3D=device->sparse_images3d;core.features.sparseResidencyAliased=core.features.sparseBinding;
    core.features.fullDrawIndexUint32=backend->full_draw_index_uint32;
    core.features.samplerAnisotropy=backend->sampler_anisotropy;
    core.features.independentBlend=backend->independent_blend;core.features.dualSrcBlend=backend->dual_source_blend;
    core.features.shaderImageGatherExtended=backend->gather_extended;core.features.sampleRateShading=backend->sample_rate_shading;core.features.vertexPipelineStoresAndAtomics=backend->vertex_stores;core.features.fragmentStoresAndAtomics=backend->fragment_stores;core.features.shaderSampledImageArrayDynamicIndexing=backend->sampled_array_indexing;core.features.shaderUniformBufferArrayDynamicIndexing=backend->uniform_array_indexing;core.features.shaderStorageBufferArrayDynamicIndexing=backend->storage_array_indexing;core.features.shaderStorageImageArrayDynamicIndexing=backend->storage_image_array_indexing;core.features.shaderStorageImageMultisample=backend->sampled_ms_array;core.features.imageCubeArray=backend->sampled_cube_array;core.features.shaderStorageImageReadWithoutFormat=backend->storage_read_without_format;core.features.shaderStorageImageWriteWithoutFormat=backend->storage_write_without_format;core.features.shaderStorageImageExtendedFormats=backend->storage_extended_formats;
    core.features.fillModeNonSolid=backend->fill_mode_non_solid;
    core.features.shaderClipDistance=backend->clip_distance;core.features.shaderCullDistance=backend->cull_distance;
    core.features.depthClamp=backend->depth_clamp;core.features.depthBiasClamp=backend->depth_bias_clamp;
    core.features.textureCompressionBC=backend->texture_compression_bc;
    core.features.pipelineStatisticsQuery=backend->pipeline_statistics;
    core.features.occlusionQueryPrecise=backend->occlusion_precise;
    core.features.drawIndirectFirstInstance=backend->indirect_first_instance;
    core.features.multiDrawIndirect=backend->multi_draw_indirect;
    core.features.geometryShader = backend->geometry_shader;
    core.features.multiViewport = backend->multi_viewport;
    core.features.tessellationShader=backend->tessellation_shader;
    core.features.shaderFloat64 = backend->shader_float64;
    core.features.shaderInt16 = backend->shader_int16;
    vk11.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_1_FEATURES;
    vk11.pNext = &vk12;
    vk11.shaderDrawParameters = VK_TRUE;
    vk12.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES;
    vk12.pNext = &vk13;
    vk12.shaderFloat16 = backend->shader_float16;
    vk12.samplerMirrorClampToEdge = VK_TRUE;
    vk12.descriptorIndexing = VK_TRUE;
    vk12.shaderUniformTexelBufferArrayDynamicIndexing=backend->texel_array_indexing;vk12.shaderUniformTexelBufferArrayNonUniformIndexing=backend->texel_array_nonuniform;
    vk12.shaderSampledImageArrayNonUniformIndexing=backend->sampled_array_nonuniform;vk12.shaderUniformBufferArrayNonUniformIndexing=backend->uniform_array_nonuniform;vk12.shaderStorageBufferArrayNonUniformIndexing=backend->storage_array_nonuniform;
    vk12.shaderStorageTexelBufferArrayDynamicIndexing=backend->storage_texel_array_indexing;vk12.shaderStorageTexelBufferArrayNonUniformIndexing=backend->storage_texel_array_nonuniform;
    vk12.shaderStorageImageArrayNonUniformIndexing = backend->storage_image_array_nonuniform;
    vk12.descriptorBindingVariableDescriptorCount = VK_TRUE;
    vk12.timelineSemaphore = VK_TRUE;
    vk12.shaderOutputLayer = backend->layer_output;
    vk12.bufferDeviceAddress = VK_TRUE;
    vk13.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_FEATURES;
    vk13.pNext = &robustness2;
    vk13.synchronization2 = VK_TRUE;
    vk13.dynamicRendering = VK_TRUE;
    vk13.maintenance4 = VK_TRUE;
    robustness2.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ROBUSTNESS_2_FEATURES_EXT;
    robustness2.robustBufferAccess2 = VK_TRUE;
    robustness2.robustImageAccess2 = VK_TRUE;
    robustness2.nullDescriptor = VK_TRUE;
    if(backend->sliced_storage_views){sliced_views.imageSlicedViewOf3D=VK_TRUE;robustness2.pNext=&sliced_views;}
    if(backend->unused_attachments){unused.dynamicRenderingUnusedAttachments=VK_TRUE;unused.pNext=robustness2.pNext;robustness2.pNext=&unused;}
    if(backend->maintenance5){maintenance5.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_5_FEATURES_KHR;maintenance5.maintenance5=VK_TRUE;maintenance5.pNext=robustness2.pNext;robustness2.pNext=&maintenance5;}
    if(backend->maintenance8){maintenance8.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_MAINTENANCE_8_FEATURES_KHR;maintenance8.maintenance8=VK_TRUE;maintenance8.pNext=robustness2.pNext;robustness2.pNext=&maintenance8;}
    if(backend->transform_feedback){transform_feedback.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TRANSFORM_FEEDBACK_FEATURES_EXT;transform_feedback.transformFeedback=VK_TRUE;transform_feedback.geometryStreams=backend->geometry_streams;transform_feedback.pNext=robustness2.pNext;robustness2.pNext=&transform_feedback;}
    if(backend->vertex_divisors.supported){vertex_divisor.vertexAttributeInstanceRateDivisor=VK_TRUE;vertex_divisor.vertexAttributeInstanceRateZeroDivisor=backend->vertex_divisors.zero;if(backend->transform_feedback){vertex_divisor.pNext=transform_feedback.pNext;transform_feedback.pNext=&vertex_divisor;}else{vertex_divisor.pNext=robustness2.pNext;robustness2.pNext=&vertex_divisor;}}
    queue_info.sType = VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO;
    queue_info.queueFamilyIndex = family;
    queue_info.queueCount = 1;
    queue_info.pQueuePriorities = &priority;
    info.sType = VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO;
    info.pNext = &core;
    info.queueCreateInfoCount = 1;
    info.pQueueCreateInfos = &queue_info;
    device->wsi_enabled = backend->wsi_enabled &&
        extension_present(backend, VK_KHR_SWAPCHAIN_EXTENSION_NAME);
    if(backend->conditional_rendering){conditional.conditionalRendering=VK_TRUE;VkBaseOutStructure *tail=(void*)&robustness2;while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&conditional;}
    if(backend->depth_bias_float){depth_bias.depthBiasControl=VK_TRUE;depth_bias.floatRepresentation=VK_TRUE;VkBaseOutStructure *tail=(void*)&robustness2;while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&depth_bias;}
    if(backend->depth_clip_enable){depth_clip.depthClipEnable=VK_TRUE;VkBaseOutStructure *tail=(void*)&robustness2;while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&depth_clip;}
    if(backend->border_color_swizzle){
        border_swizzle.borderColorSwizzle=VK_TRUE;border_swizzle.borderColorSwizzleFromImage=VK_TRUE;
        VkBaseOutStructure *tail=(void*)&robustness2;while(tail->pNext)tail=tail->pNext;
        tail->pNext=(void*)&border_swizzle;
    }
    if(backend->custom_border_color){
        custom_border.customBorderColors=VK_TRUE;custom_border.customBorderColorWithoutFormat=VK_TRUE;
        VkBaseOutStructure *tail=(void*)&robustness2;while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&custom_border;
    }
    if(backend->image_view_min_lod){
        view_min_lod.minLod=VK_TRUE;VkBaseOutStructure *tail=(void*)&robustness2;
        while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&view_min_lod;
    }
    if(backend->fragment_shader_interlock){
        fragment_interlock.fragmentShaderPixelInterlock=VK_TRUE;
        fragment_interlock.fragmentShaderSampleInterlock=VK_TRUE;
        VkBaseOutStructure *tail=(void*)&robustness2;
        while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&fragment_interlock;
    }
    if(backend->mesh_shader){
        mesh_shader.meshShader=VK_TRUE;
        mesh_shader.taskShader=VK_TRUE;
        VkBaseOutStructure *tail=(void*)&robustness2;
        while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&mesh_shader;
    }
    if(backend->raytracing_tier_1_0){
        accel_struct.accelerationStructure=VK_TRUE;
        rt_pipeline.rayTracingPipeline=VK_TRUE;
        accel_struct.pNext=&rt_pipeline;
        VkBaseOutStructure *tail=(void*)&robustness2;
        while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&accel_struct;
    }
    if(backend->ray_query){
        ray_query.rayQuery=VK_TRUE;
        VkBaseOutStructure *tail=(void*)&robustness2;
        while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&ray_query;
    }
    if(backend->vrs_tier_1){
        frag_shading_rate.pipelineFragmentShadingRate=VK_TRUE;
        if(backend->vrs_tier_2){
            frag_shading_rate.attachmentFragmentShadingRate=VK_TRUE;
            frag_shading_rate.primitiveFragmentShadingRate=VK_TRUE;
        }
        VkBaseOutStructure *tail=(void*)&robustness2;
        while(tail->pNext)tail=tail->pNext;tail->pNext=(void*)&frag_shading_rate;
    }
    info.enabledExtensionCount = QLDX12_ENABLED_EXTENSION_COUNT;
    if (device->wsi_enabled) {
        extensions[info.enabledExtensionCount++] = VK_KHR_SWAPCHAIN_EXTENSION_NAME;
    }
    if (shared_images) {
        extensions[info.enabledExtensionCount++] = VK_KHR_EXTERNAL_MEMORY_WIN32_EXTENSION_NAME;
    }
    if(backend->maintenance5)extensions[info.enabledExtensionCount++]=VK_KHR_MAINTENANCE_5_EXTENSION_NAME;
    if(backend->maintenance8)extensions[info.enabledExtensionCount++]=VK_KHR_MAINTENANCE_8_EXTENSION_NAME;
    if(backend->transform_feedback)extensions[info.enabledExtensionCount++]=VK_EXT_TRANSFORM_FEEDBACK_EXTENSION_NAME;
    if(backend->vertex_divisors.supported)extensions[info.enabledExtensionCount++]=VK_KHR_VERTEX_ATTRIBUTE_DIVISOR_EXTENSION_NAME;
    if(backend->sliced_storage_views)extensions[info.enabledExtensionCount++]=VK_EXT_IMAGE_SLICED_VIEW_OF_3D_EXTENSION_NAME;
    if(backend->conditional_rendering)extensions[info.enabledExtensionCount++]=VK_EXT_CONDITIONAL_RENDERING_EXTENSION_NAME;
    if(backend->depth_bias_float)extensions[info.enabledExtensionCount++]=VK_EXT_DEPTH_BIAS_CONTROL_EXTENSION_NAME;
    if(backend->depth_clip_enable)extensions[info.enabledExtensionCount++]=VK_EXT_DEPTH_CLIP_ENABLE_EXTENSION_NAME;
    if(backend->border_color_swizzle)extensions[info.enabledExtensionCount++]=VK_EXT_BORDER_COLOR_SWIZZLE_EXTENSION_NAME;
    if(backend->image_view_min_lod)extensions[info.enabledExtensionCount++]=VK_EXT_IMAGE_VIEW_MIN_LOD_EXTENSION_NAME;
    if(backend->custom_border_color)extensions[info.enabledExtensionCount++]=VK_EXT_CUSTOM_BORDER_COLOR_EXTENSION_NAME;
    if(backend->depth_range_unrestricted)extensions[info.enabledExtensionCount++]=VK_EXT_DEPTH_RANGE_UNRESTRICTED_EXTENSION_NAME;
    if(backend->native_input_coverage)extensions[info.enabledExtensionCount++]="VK_QEMU_native_input_coverage";
    if(backend->unused_attachments)extensions[info.enabledExtensionCount++]=VK_EXT_DYNAMIC_RENDERING_UNUSED_ATTACHMENTS_EXTENSION_NAME;
    if(backend->shader_stencil_export)extensions[info.enabledExtensionCount++]=VK_EXT_SHADER_STENCIL_EXPORT_EXTENSION_NAME;
    if(backend->fragment_shader_interlock)extensions[info.enabledExtensionCount++]=VK_EXT_FRAGMENT_SHADER_INTERLOCK_EXTENSION_NAME;
    if(backend->mesh_shader)extensions[info.enabledExtensionCount++]=VK_EXT_MESH_SHADER_EXTENSION_NAME;
    if(backend->raytracing_tier_1_0){
        extensions[info.enabledExtensionCount++]=VK_KHR_ACCELERATION_STRUCTURE_EXTENSION_NAME;
        extensions[info.enabledExtensionCount++]=VK_KHR_RAY_TRACING_PIPELINE_EXTENSION_NAME;
        extensions[info.enabledExtensionCount++]=VK_KHR_DEFERRED_HOST_OPERATIONS_EXTENSION_NAME;
    }
    if(backend->ray_query)extensions[info.enabledExtensionCount++]=VK_KHR_RAY_QUERY_EXTENSION_NAME;
    if(backend->vrs_tier_1)extensions[info.enabledExtensionCount++]=VK_KHR_FRAGMENT_SHADING_RATE_EXTENSION_NAME;
    info.ppEnabledExtensionNames = extensions;
    device->shared_images = shared_images != 0;

    if (create(backend->physical, &info, NULL, &device->device) != VK_SUCCESS ||
        device->device == VK_NULL_HANDLE) {
        /* Failed creation owns no Vulkan device under the API contract. */
        HeapFree(GetProcessHeap(), 0, device);
        return E_FAIL;
    }
    get_queue = (PFN_vkGetDeviceQueue)(uintptr_t)get_device(device->device, "vkGetDeviceQueue");
    if (!get_queue) {
        device->destroy(device->device, NULL);
        HeapFree(GetProcessHeap(), 0, device);
        return E_NOINTERFACE;
    }
    get_queue(device->device, family, 0, &queue);
    if (queue == VK_NULL_HANDLE) {
        device->destroy(device->device, NULL);
        HeapFree(GetProcessHeap(), 0, device);
        return E_FAIL;
    }
    status = ql_dx12_queue_create(device->device, queue, get_device, destroy_semaphore, &device->queue_owner);
    if (FAILED(status)) {
        device->destroy(device->device, NULL);
        HeapFree(GetProcessHeap(), 0, device);
        return status;
    }
    device->queue = queue;
    device->native_exports.submit=(QLDX12_SCHEDULED_SUBMIT)(uintptr_t)GetProcAddress(backend->icd,"QemuLightningVulkanQueueSubmit2Scheduled");
    device->native_exports.sparse=(QLDX12_SCHEDULED_SPARSE)(uintptr_t)GetProcAddress(backend->icd,"QemuLightningVulkanQueueBindSparseScheduled");
    device->native_exports.stage=(QLDX12_STAGE_BATCH)(uintptr_t)GetProcAddress(backend->icd,"QemuLightningVulkanStageQueueBatch");
    device->native_exports.cancel=(QLDX12_CANCEL_BATCH)(uintptr_t)GetProcAddress(backend->icd,"QemuLightningVulkanCancelQueueBatch");
    device->native_queue_binding=(PFN_QLV_QUEUE_BINDING)(uintptr_t)GetProcAddress(backend->icd,"QemuLightningVulkanGetQueueBinding");
    device->instance = backend->instance;
    device->physical = backend->physical;
    device->get_instance = backend->get;
    device->family = family;
    device->get = get_device;
    device->memory = backend->memory;
    device->maximum_allocations = backend->maximum_allocations;
    device->max_addressable_buffer = backend->max_addressable_buffer;
    CopyMemory(device->compute_group_count, backend->compute_group_count, sizeof(device->compute_group_count));
    CopyMemory(device->compute_group_size, backend->compute_group_size, sizeof(device->compute_group_size));
    device->compute_group_invocations = backend->compute_group_invocations;
    device->physical_device_type = backend->physical_device_type;
    device->framebuffer_limit = backend->framebuffer_limit;
    device->vertex_stride_limit=backend->vertex_stride_limit;device->vertex_divisors=backend->vertex_divisors;device->sliced_storage_views=backend->sliced_storage_views;device->border_color_swizzle=backend->border_color_swizzle;device->image_view_min_lod=backend->image_view_min_lod;device->unused_attachments=backend->unused_attachments;device->depth_range_unrestricted=backend->depth_range_unrestricted;device->native_input_coverage=backend->native_input_coverage;
    device->uniform_range=backend->uniform_range;device->uniform_alignment=backend->uniform_alignment;
    device->storage_range=backend->storage_range;device->storage_alignment=backend->storage_alignment;
    device->sampler_limit=backend->sampler_limit;device->sampler_lod_bias=backend->sampler_lod_bias;
    device->sampler_max_anisotropy=backend->sampler_max_anisotropy;device->sampler_anisotropy=backend->sampler_anisotropy;
    device->custom_border_color=backend->custom_border_color;device->custom_border_limit=backend->custom_border_limit;
    device->framebuffer_layers = backend->framebuffer_layers;
    device->framebuffer_samples = backend->framebuffer_samples;
    device->no_attachment_samples = backend->no_attachment_samples;
    device->standard_sample_locations = backend->standard_sample_locations;
    device->fill_mode_non_solid=backend->fill_mode_non_solid;
    device->depth_clip_enable=backend->depth_clip_enable;
    device->clip_distance=backend->clip_distance;device->cull_distance=backend->cull_distance;
    device->depth_clamp=backend->depth_clamp;device->depth_bias_clamp=backend->depth_bias_clamp;device->depth_bias_float=backend->depth_bias_float;
    device->texture_compression_bc=backend->texture_compression_bc;
    device->pipeline_statistics=backend->pipeline_statistics;device->occlusion_precise=backend->occlusion_precise;
    device->timestamp_bits=backend->families[family].timestampValidBits;
    device->indirect_first_instance=backend->indirect_first_instance;device->multi_draw_indirect=backend->multi_draw_indirect;device->indirect_limit=backend->indirect_limit;device->maintenance5=backend->maintenance5;device->maintenance8=backend->maintenance8;
    device->gather_extended=backend->gather_extended;device->sample_rate_shading=backend->sample_rate_shading;device->vertex_stores=backend->vertex_stores;device->fragment_stores=backend->fragment_stores;device->sampled_array_indexing=backend->sampled_array_indexing;device->sampled_array_nonuniform=backend->sampled_array_nonuniform;device->uniform_array_indexing=backend->uniform_array_indexing;device->uniform_array_nonuniform=backend->uniform_array_nonuniform;device->storage_array_indexing=backend->storage_array_indexing;device->storage_array_nonuniform=backend->storage_array_nonuniform;device->texel_array_indexing=backend->texel_array_indexing;device->texel_array_nonuniform=backend->texel_array_nonuniform;device->storage_texel_array_indexing=backend->storage_texel_array_indexing;device->storage_texel_array_nonuniform=backend->storage_texel_array_nonuniform;device->storage_image_array_indexing=backend->storage_image_array_indexing;device->storage_image_array_nonuniform=backend->storage_image_array_nonuniform;device->sampled_ms_array=backend->sampled_ms_array;device->sampled_cube_array=backend->sampled_cube_array;device->storage_read_without_format=backend->storage_read_without_format;device->storage_write_without_format=backend->storage_write_without_format;device->storage_extended_formats=backend->storage_extended_formats;
    device->independent_blend=backend->independent_blend;device->dual_source_blend=backend->dual_source_blend;device->color_attachment_limit=backend->color_attachment_limit;
    device->depth_samples = backend->depth_samples;
    device->stencil_samples = backend->stencil_samples;
    device->conditional_rendering=backend->conditional_rendering;
    device->transform_feedback=backend->transform_feedback;device->geometry_streams=backend->geometry_streams;
    if(device->transform_feedback){VkPhysicalDeviceTransformFeedbackPropertiesEXT tf={0};tf.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TRANSFORM_FEEDBACK_PROPERTIES_EXT;
        VkPhysicalDeviceProperties2 p={0};p.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;p.pNext=&tf;
        PFN_vkGetPhysicalDeviceProperties2 query=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)backend->get(backend->instance,"vkGetPhysicalDeviceProperties2");query(backend->physical,&p);device->so_size_limit=tf.maxTransformFeedbackBufferSize;device->stream_queries=tf.transformFeedbackQueries;device->stream_count=backend->geometry_streams?tf.maxTransformFeedbackStreams:1;}
    device->multi_viewport=backend->multi_viewport;device->viewport_count_limit=backend->viewport_count_limit;
    CopyMemory(device->viewport_dimensions,backend->viewport_dimensions,sizeof(device->viewport_dimensions));
    CopyMemory(device->viewport_bounds,backend->viewport_bounds,sizeof(device->viewport_bounds));
    device->layer_output = backend->layer_output;device->geometry_shader=backend->geometry_shader;device->tessellation_shader=backend->tessellation_shader;
    device->shader_float64=backend->shader_float64;device->shader_float16=backend->shader_float16;device->shader_int16=backend->shader_int16;device->shader_stencil_export=backend->shader_stencil_export;device->fragment_shader_interlock=backend->fragment_shader_interlock;
    device->mesh_shader=backend->mesh_shader;device->raytracing_tier_1_0=backend->raytracing_tier_1_0;device->ray_query=backend->ray_query;device->vrs_tier_1=backend->vrs_tier_1;device->vrs_tier_2=backend->vrs_tier_2;
    device->full_draw_index_uint32=backend->full_draw_index_uint32;
    status=ql_dx12_queue_history_storage(device->queue_owner,(uintptr_t)device,create_history_storage,device->timestamp_bits);
    if(FAILED(status)){ql_dx12_queue_destroy(device->queue_owner);device->destroy(device->device,NULL);HeapFree(GetProcessHeap(),0,device);return status;}
    *out_device = (uintptr_t)device;
    *enabled_extensions = info.enabledExtensionCount;
    return S_OK;
}

/* The Rust registry owns exclusive queue-operation access and pins both device
 * and modules. The queue helper alone owns Vulkan submission/timeline semantics. */
HRESULT ql_dx12_device_execute(uintptr_t handle, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion)
{
    struct device_context *device = (void *)handle;

    if (!device || !plan || !completion) {
        return E_INVALIDARG;
    }
    return ql_dx12_queue_execute(device->queue_owner, plan, completion);
}

HRESULT ql_dx12_device_buffer_prepare(uintptr_t handle, uint64_t bytes, uint32_t kind, uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void*)handle;
    HRESULT status = ql_dx12_buffer_prepare(device->device, device->get, bytes, kind, owner, requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}
HRESULT ql_dx12_device_buffer_prepare_shared(uintptr_t handle, uint64_t bytes, uint32_t kind,
    uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void *)handle;
    if (!device || !device->shared_images) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_prepare_shared(device->device, device->get,
        device->physical, device->instance, device->get_instance, bytes, kind, owner, requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}
HRESULT ql_dx12_device_native_buffer_prepare(uintptr_t handle, uint64_t bytes, uint32_t kind, uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void*)handle;
    if (bytes > device->max_addressable_buffer) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_prepare_native_capture(device->device, device->get, bytes, kind, device->transform_feedback,owner, requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}
HRESULT ql_dx12_device_native_buffer_prepare_shared(uintptr_t handle, uint64_t bytes, uint32_t kind,
    uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void *)handle;
    if (!device || !device->shared_images) return E_NOINTERFACE;
    if (bytes > device->max_addressable_buffer) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_prepare_native_shared_capture(device->device, device->get,
        device->physical, device->instance, device->get_instance, bytes, kind, device->transform_feedback,owner, requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}
HRESULT ql_dx12_device_native_buffer_import(uintptr_t handle, uint32_t blob,
    const QLDX12_BUFFER_SHARED_ALLOCATION *allocation, uintptr_t *owner,
    QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void *)handle;
    if (!device || !allocation || !requirements || !owner) return E_INVALIDARG;
    if (!device->shared_images || allocation->byte_size > device->max_addressable_buffer ||
        (!device->transform_feedback && (allocation->usage &
         (VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_BUFFER_BIT_EXT|VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_COUNTER_BUFFER_BIT_EXT)))) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_import_shared(device->device,device->get,
        device->physical,device->instance,device->get_instance,blob,allocation,owner,requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}

HRESULT ql_dx12_device_native_heap_buffer_prepare(uintptr_t handle, uint64_t bytes, uint32_t kind, uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void*)handle;
    if (bytes > device->max_addressable_buffer) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_prepare_native_heap(device->device, device->get, bytes, kind, device->transform_feedback,owner, requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}
HRESULT ql_dx12_device_native_heap_buffer_prepare_shared(uintptr_t handle, uint64_t bytes, uint32_t kind,
    uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void *)handle;
    if (!device || !device->shared_images) return E_NOINTERFACE;
    if (bytes > device->max_addressable_buffer) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_prepare_native_heap_shared(device->device, device->get,
        device->physical, device->instance, device->get_instance, bytes, kind, device->transform_feedback,owner, requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}
HRESULT ql_dx12_device_native_heap_buffer_import(uintptr_t handle, uint32_t blob,
    const QLDX12_BUFFER_SHARED_ALLOCATION *allocation, uintptr_t *owner,
    QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *device = (void *)handle;
    if (!device || !allocation || !requirements || !owner) return E_INVALIDARG;
    if (!device->shared_images || allocation->byte_size > device->max_addressable_buffer ||
        (!device->transform_feedback && (allocation->usage &
         (VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_BUFFER_BIT_EXT|VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_COUNTER_BUFFER_BIT_EXT)))) return E_NOINTERFACE;
    HRESULT status = ql_dx12_buffer_import_heap_shared(device->device,device->get,
        device->physical,device->instance,device->get_instance,blob,allocation,owner,requirements);
    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}

static unsigned char memory_type(const VkPhysicalDeviceMemoryProperties *memory,
    VkPhysicalDeviceType physical_type, uint32_t index, QLDX12_MEMORY_CANDIDATE *candidate)
{
    const VkMemoryPropertyFlags known = VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT |
        VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT |
        VK_MEMORY_PROPERTY_HOST_CACHED_BIT;
    const VkMemoryType *type;

    if (index >= memory->memoryTypeCount || index >= VK_MAX_MEMORY_TYPES) {
        return 0;
    }
    type = &memory->memoryTypes[index];
    candidate->heap_index = type->heapIndex;
    candidate->physical_device_type = physical_type;
    if (type->heapIndex < memory->memoryHeapCount && type->heapIndex < VK_MAX_MEMORY_HEAPS) {
        candidate->heap_flags = memory->memoryHeaps[type->heapIndex].flags;
        candidate->heap_bytes = memory->memoryHeaps[type->heapIndex].size;
    } else {
        candidate->heap_flags = 0;
        candidate->heap_bytes = 0;
    }
    candidate->properties = type->propertyFlags & ~known ? QLDX12_MEMORY_UNSUPPORTED_FLAGS : 0;
#define PROPERTY(vulkan, bridge) if (type->propertyFlags & (vulkan)) { candidate->properties |= (bridge); }
    PROPERTY(VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, QLDX12_MEMORY_DEVICE_LOCAL)
    PROPERTY(VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT, QLDX12_MEMORY_HOST_VISIBLE)
    PROPERTY(VK_MEMORY_PROPERTY_HOST_COHERENT_BIT, QLDX12_MEMORY_HOST_COHERENT)
    PROPERTY(VK_MEMORY_PROPERTY_HOST_CACHED_BIT, QLDX12_MEMORY_HOST_CACHED)
#undef PROPERTY
    return 1;
}

unsigned char ql_dx12_device_memory_type(uintptr_t handle, uint32_t index, QLDX12_MEMORY_CANDIDATE *candidate)
{
    const struct device_context *device = (const void *)handle;

    return device ? memory_type(&device->memory, device->physical_device_type, index, candidate) : 0;
}

unsigned char ql_dx12_backend_memory_type(uintptr_t handle, uint32_t index, QLDX12_MEMORY_CANDIDATE *candidate)
{
    const struct backend_context *backend = (const void *)handle;

    return memory_type(&backend->memory, backend->physical_device_type, index, candidate);
}

static HRESULT device_transfer_with_buffers(uintptr_t handle, uintptr_t source_owner, uintptr_t destination_owner, const QLDX12_TRANSFER_PLAN *transfer, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void*)handle;
    VkBuffer source, destination;
    *attempted = 0;

    if (!device || !ql_dx12_buffer_handle(track_buffer(device,source_owner), device->device, &source) || !ql_dx12_buffer_handle(track_buffer(device,destination_owner), device->device, &destination)) {
        return E_INVALIDARG;
    }
    return ql_dx12_queue_transfer(device->queue_owner, device->family, source, destination, transfer, plan, completion, attempted);
}

HRESULT ql_dx12_device_native_pool_create(uintptr_t handle, uintptr_t *owner)
{
    struct device_context *device = (void*)handle;
    return ql_dx12_native_pool_construct(device->device, device->family, device->get, owner);
}

_Static_assert(VK_MEMORY_HEAP_DEVICE_LOCAL_BIT == 1u, "Rust native logical heap classification");
_Static_assert(VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU == 2u, "Rust native logical discrete device classification");

/* The parent Rust operation lease pins this exact selected VkDevice + loader.
 * Native object claims retain it beyond creation until actual object cleanup. */
HRESULT ql_dx12_device_empty_layout_create(uintptr_t handle, uintptr_t *owner)
{
    struct device_context *device = (void *)handle;

    if (!device) {
        return E_INVALIDARG;
    }
    return ql_dx12_vk_empty_layout_create(device->device, device->get, owner);
}
enum { NULL_BUFFER_VIEW_BYTES = 65536 };
HRESULT ql_dx12_device_root_descriptor_layout_create(uintptr_t,uint32_t,uint32_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint32_t,uintptr_t *);
HRESULT ql_dx12_device_root_layout_create(uintptr_t handle,uint32_t words,uint32_t descriptors,uintptr_t *owner)
{return ql_dx12_device_root_descriptor_layout_create(handle,words,descriptors,0,0,0,0,0,0,0,0,owner);}
HRESULT ql_dx12_device_root_descriptor_layout_create(uintptr_t handle,uint32_t words,uint32_t descriptors,uint64_t mask,uint64_t vertex,uint64_t pixel,uint64_t compute,uint64_t geometry,uint64_t hull,uint64_t domain,uint32_t table_uav,uintptr_t *owner)
{
    struct device_context *device=(void*)handle;
    if(!device || !owner || words>64)return E_INVALIDARG;
    PFN_vkGetPhysicalDeviceProperties2 get=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceProperties2");
    if(!get)return E_NOINTERFACE;
    VkPhysicalDeviceProperties2 properties={0};properties.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;get(device->physical,&properties);
    if(words*4>properties.properties.limits.maxPushConstantsSize)return E_NOINTERFACE;
    if(descriptors>32 || descriptors*2>words)return E_INVALIDARG;
    if((vertex|pixel|compute|geometry|hull|domain)!=mask)return E_INVALIDARG;
    if(mask){
        UINT count=0,vs=0,ps=0,cs=0,gs=0,hs=0,ds=0;for(UINT i=0;i<64;++i){uint64_t bit=UINT64_C(1)<<i;if(mask&bit)count++;if(vertex&bit)vs++;if(pixel&bit)ps++;if(compute&bit)cs++;if(geometry&bit)gs++;if(hull&bit)hs++;if(domain&bit)ds++;}
        const VkPhysicalDeviceLimits *limits=&properties.properties.limits;
        if(limits->maxBoundDescriptorSets<1 || count>limits->maxDescriptorSetUniformBuffers || vs>limits->maxPerStageDescriptorUniformBuffers || ps>limits->maxPerStageDescriptorUniformBuffers || cs>limits->maxPerStageDescriptorUniformBuffers || gs>limits->maxPerStageDescriptorUniformBuffers || hs>limits->maxPerStageDescriptorUniformBuffers || ds>limits->maxPerStageDescriptorUniformBuffers || vs>limits->maxPerStageResources || ps>limits->maxPerStageResources || cs>limits->maxPerStageResources || gs>limits->maxPerStageResources || hs>limits->maxPerStageResources || ds>limits->maxPerStageResources)return E_NOINTERFACE;
    }

    uintptr_t layout=0,zero=0;QLDX12_BUFFER_REQUIREMENTS requirements={0};
    HRESULT status=ql_dx12_vk_root_descriptor_layout_create_tessellation(device->device,device->get,words,mask,vertex,pixel,compute,geometry,hull,domain,&layout);if(FAILED(status))return status;
    if(descriptors){
        /* Null SRVs read the first region. Only roots with a table UAV need
         * a second, disjoint region for discarded stores. */
        UINT null_bytes = table_uav ? 2 * NULL_BUFFER_VIEW_BYTES : NULL_BUFFER_VIEW_BYTES;
        status=ql_dx12_buffer_prepare_native(device->device,device->get,null_bytes,QLDX12_BUFFER_UPLOAD,&zero,&requirements);if(FAILED(status))goto failed;
        uint32_t type;const VkMemoryPropertyFlags properties=VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
        for(type=0;type<device->memory.memoryTypeCount;++type)if((requirements.memory_type_bits&(1u<<type)) && (device->memory.memoryTypes[type].propertyFlags&properties)==properties)break;
        if(type==device->memory.memoryTypeCount){status=E_NOINTERFACE;goto failed;}
        status=ql_dx12_buffer_allocate(zero,type,device->memory.memoryTypes[type].propertyFlags);if(FAILED(status))goto failed;
        void *mapping=NULL;status=ql_dx12_buffer_map(zero,&mapping);if(FAILED(status))goto failed;
        SecureZeroMemory(mapping,NULL_BUFFER_VIEW_BYTES);ql_dx12_buffer_unmap(zero);
        ql_dx12_vk_layout_attach_null_cbv(layout,zero,ql_dx12_buffer_destroy);zero=0;
    }
    *owner=layout;return S_OK;
failed:
    if(zero)ql_dx12_buffer_destroy(zero);ql_dx12_vk_layout_destroy(layout);return status;
}


HRESULT ql_dx12_device_shader_create(uintptr_t handle, const uint32_t *words,
    SIZE_T bytes, uintptr_t *owner)
{
    struct device_context *device = (void *)handle;

    if (!device) {
        return E_INVALIDARG;
    }
    /* The translator emits literal OpExecutionMode LocalSize. Check the
     * executable dimensions against the selected adapter before creating it. */
    if (!words || bytes < 5 * sizeof(*words) || bytes % sizeof(*words) ||
        (uintptr_t)words % _Alignof(uint32_t)) return E_INVALIDARG;
    const SIZE_T count = bytes / sizeof(*words);
    enum { OP_EXECUTION_MODE = 16, LOCAL_SIZE = 17, OP_FUNCTION = 54 };
    BOOL geometry=FALSE,stream_output=FALSE,multistream=FALSE;UINT geometry_vertices=0,geometry_invocations=1,geometry_output=0;UINT so_budget[6]={0};
    for (SIZE_T at = 5; at < count;) {
        const UINT length = words[at] >> 16, opcode = words[at] & 65535;
        if (!length || length > count - at) return E_INVALIDARG;
        if (opcode == OP_FUNCTION) break;
        if(opcode==330){static const char marker[]="QemuLightning.NativeInputCoverage.1";
            const SIZE_T available=(length-1)*sizeof(UINT);
            if(available>=sizeof(marker) && !memcmp(words+at+1,marker,sizeof(marker)) && !device->native_input_coverage)return E_NOINTERFACE;
        }
        if(opcode==17 && length==2 && words[at+1]==2 && !device->geometry_shader)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==57 && !device->multi_viewport)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==32 && !device->clip_distance)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==33 && !device->cull_distance)return E_NOINTERFACE;
        if(opcode==17 && length==2 && (words[at+1]==35 || words[at+1]==52) && !device->sample_rate_shading)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==25 && !device->gather_extended)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5304 && !device->texel_array_indexing)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5311 && !device->texel_array_nonuniform)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5305 && !device->storage_texel_array_indexing)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5312 && !device->storage_texel_array_nonuniform)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==29 && !device->sampled_array_indexing)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5307 && !device->sampled_array_nonuniform)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==45 && !device->sampled_cube_array)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==48 && !device->sampled_ms_array)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==49 && !device->storage_extended_formats)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==55 && !device->storage_read_without_format)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==56 && !device->storage_write_without_format)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==28 && !device->uniform_array_indexing)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5306 && !device->uniform_array_nonuniform)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==30 && !device->storage_array_indexing)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5308 && !device->storage_array_nonuniform)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==31 && !device->storage_image_array_indexing)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==5309 && !device->storage_image_array_nonuniform)return E_NOINTERFACE;
        if(opcode==17 && length==2 && words[at+1]==54){if(!device->geometry_streams)return E_NOINTERFACE;multistream=TRUE;}
        if(opcode==71 && length==4 && words[at+2]==29 && words[at+3]>=device->stream_count)return E_NOINTERFACE;
        if(opcode==16 && length==3 && words[at+2]>=27 && words[at+2]<=29)geometry_output=words[at+2];
        if(opcode==17 && length==2 && words[at+1]==53){if(!device->transform_feedback)return E_NOINTERFACE;stream_output=TRUE;}
        if(opcode==15 && length>=4 && (words[at+1]==1 || words[at+1]==2) && !device->tessellation_shader)return E_NOINTERFACE;
        if (opcode==15 && length>=4 && words[at+1]==3){if(!device->geometry_shader)return E_NOINTERFACE;geometry=TRUE;}
        if(opcode==16 && length==4){if(words[at+2]==26)geometry_vertices=words[at+3];if(words[at+2]==0)geometry_invocations=words[at+3];}
        if (opcode == OP_EXECUTION_MODE && length >= 3 && words[at+2] == LOCAL_SIZE) {
            if (length != 6) return E_INVALIDARG;
            UINT remaining = device->compute_group_invocations;
            for (UINT axis = 0; axis < 3; ++axis) {
                const UINT size = words[at+3+axis];
                if (!size || size > device->compute_group_size[axis] || size > remaining)
                    return E_NOINTERFACE;
                remaining /= size;
            }
        }
        at += length;
    }
    if(geometry){
        PFN_vkGetPhysicalDeviceProperties2 get=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceProperties2");if(!get)return E_NOINTERFACE;
        VkPhysicalDeviceTransformFeedbackPropertiesEXT tf={0};tf.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_TRANSFORM_FEEDBACK_PROPERTIES_EXT;
        VkPhysicalDeviceProperties2 properties={0};properties.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;if(stream_output)properties.pNext=&tf;get(device->physical,&properties);const VkPhysicalDeviceLimits *limits=&properties.properties.limits;
        if(multistream && geometry_output!=27 && !tf.transformFeedbackStreamsLinesTriangles)return E_NOINTERFACE;
        if(stream_output){if(!ql_dx12_native_stream_output_budget(words,bytes,so_budget))return E_NOINTERFACE;UINT total=0;for(UINT slot=0;slot<4;++slot){if(so_budget[slot]>tf.maxTransformFeedbackBufferDataSize || ((so_budget[5]&(1u<<slot)) && slot>=tf.maxTransformFeedbackBuffers))return E_NOINTERFACE;total+=so_budget[slot];}
            if(so_budget[4]>tf.maxTransformFeedbackBufferDataStride || total>tf.maxTransformFeedbackStreamDataSize)return E_NOINTERFACE;}
        const uint64_t output=ql_dx12_native_shader_output_budget(words,bytes,0),input=ql_dx12_native_shader_input_budget(words,bytes);
        if(!geometry_vertices || !geometry_invocations || geometry_vertices>limits->maxGeometryOutputVertices || geometry_invocations>limits->maxGeometryShaderInvocations || output==UINT64_MAX || input==UINT64_MAX || (UINT)output>limits->maxGeometryOutputComponents || (UINT)(output>>32)>limits->maxGeometryOutputComponents || (uint64_t)(UINT)output*geometry_vertices>limits->maxGeometryTotalOutputComponents || (UINT)input>limits->maxGeometryInputComponents || (UINT)(input>>32)>limits->maxGeometryInputComponents)return E_NOINTERFACE;
    }
    return ql_dx12_vk_shader_create(device->device, device->get, words, bytes, owner);
}

/* Native list/allocator claims retain all three opaque owners through this call
 * and every pending submission. Only this C layer sees Vulkan pool/buffer views. */
static HRESULT device_native_transfer_with_buffers(uintptr_t handle, uintptr_t allocator,
    uintptr_t source_owner, uintptr_t destination_owner, const QLDX12_TRANSFER_PLAN *transfer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkBuffer source = VK_NULL_HANDLE, destination = VK_NULL_HANDLE;

    if (!attempted || !completion || !transfer || !plan) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool) ||
        !ql_dx12_buffer_handle(track_buffer(device,source_owner), device->device, &source) ||
        !ql_dx12_buffer_handle(track_buffer(device,destination_owner), device->device, &destination)) {
        return E_INVALIDARG;
    }
    return ql_dx12_queue_transfer_native(device->queue_owner, device->family, pool,
        source, destination, transfer, plan, completion, attempted);
}

HRESULT ql_dx12_device_drain_pending(uintptr_t handle, uint32_t *complete)
{
    struct device_context *device = (void *)handle;

    if (!device) {
        return E_INVALIDARG;
    }
    return ql_dx12_queue_drain_pending(device->queue_owner, complete);
}

HRESULT ql_dx12_device_compute_pipeline_create_cached(uintptr_t handle, uintptr_t layout,
    uintptr_t module,const void *initial,SIZE_T bytes,uintptr_t *output)
{
    struct device_context *device = (void *)handle;

    if (!device) {
        return E_INVALIDARG;
    }
    PFN_vkGetPhysicalDeviceProperties2 properties=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceProperties2");
    if(!properties)return E_NOINTERFACE;VkPhysicalDeviceProperties2 selected={0};selected.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;properties(device->physical,&selected);
    return ql_dx12_vk_compute_pipeline_create_cached(device->device, device->get, layout, module, &selected.properties.limits,initial,bytes,output);
}

HRESULT ql_dx12_device_compute_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t module,uintptr_t *output){return ql_dx12_device_compute_pipeline_create_cached(handle,layout,module,NULL,0,output);}

uintptr_t ql_dx12_native_cbv_work(uintptr_t node,QLDX12_NC_CBV_WORK *work);
HRESULT ql_dx12_native_buffer_read_owner(uintptr_t adapter,uint64_t token,uintptr_t *owner);
HRESULT ql_dx12_native_buffer_counter_owner(uintptr_t adapter,uint64_t token,uintptr_t *owner);
static HRESULT native_sampler_view(uintptr_t,VkDevice,VkSampler *);
/* An exact read-only staging view handles offsets not directly bindable as SSBOs.
 * The queue owns this buffer through the same receipt as its descriptor pool. */
static HRESULT create_scratch(uintptr_t context,uint64_t bytes,uintptr_t *output,VkBuffer *buffer,BOOL predicate)
{
    struct device_context *device=(void*)context;if(!bytes || bytes>device->max_addressable_buffer)return E_OUTOFMEMORY;QLDX12_BUFFER_REQUIREMENTS requirements={0};uintptr_t owner=0;
    HRESULT status=predicate?ql_dx12_buffer_prepare_predicate(device->device,device->get,&owner,&requirements):ql_dx12_buffer_prepare_native(device->device,device->get,bytes,QLDX12_BUFFER_DEFAULT,&owner,&requirements);if(FAILED(status))return status;
    UINT type=UINT_MAX;for(UINT i=0;i<device->memory.memoryTypeCount;++i)if(requirements.memory_type_bits&(1u<<i)){if(type==UINT_MAX)type=i;if(device->memory.memoryTypes[i].propertyFlags&VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT){type=i;break;}}
    if(type==UINT_MAX){ql_dx12_buffer_destroy(owner);return E_NOINTERFACE;}
    status=ql_dx12_buffer_allocate(owner,type,device->memory.memoryTypes[type].propertyFlags);
    if(SUCCEEDED(status) && !ql_dx12_buffer_storage_handle(track_buffer(device,owner),device->device,0,bytes,buffer))status=E_FAIL;
    if(FAILED(status)){ql_dx12_buffer_destroy(owner);return status;}*output=owner;return S_OK;
}
static HRESULT create_history_storage(uintptr_t context,uint64_t bytes,uintptr_t *output,VkBuffer *buffer)
{
    struct device_context *device=(void*)context;
    if(bytes>UINT64_MAX-4095)return E_OUTOFMEMORY;bytes=(bytes+4095)&~UINT64_C(4095);
    if(bytes>device->max_addressable_buffer)return E_OUTOFMEMORY;
    uintptr_t owner=0;QLDX12_BUFFER_REQUIREMENTS requirements={0};
    HRESULT status=ql_dx12_buffer_prepare_native_shared(device->device,device->get,device->physical,device->instance,device->get_instance,bytes,QLDX12_BUFFER_READBACK,&owner,&requirements);
    if(FAILED(status))return status;
    const VkMemoryPropertyFlags wanted=VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;UINT type=UINT_MAX;
    for(UINT i=0;i<device->memory.memoryTypeCount;++i)if((requirements.memory_type_bits&(1u<<i)) && (device->memory.memoryTypes[i].propertyFlags&wanted)==wanted){type=i;break;}
    if(type==UINT_MAX){ql_dx12_buffer_destroy(owner);return E_NOINTERFACE;}
    status=ql_dx12_buffer_allocate(owner,type,device->memory.memoryTypes[type].propertyFlags);
    if(SUCCEEDED(status) && !ql_dx12_buffer_handle(owner,device->device,buffer))status=E_FAIL;
    if(FAILED(status)){ql_dx12_buffer_destroy(owner);return status;}*output=owner;return S_OK;
}
static HRESULT create_storage_scratch(uintptr_t c,uint64_t n,uintptr_t *o,VkBuffer *b){return create_scratch(c,n,o,b,FALSE);}
/* Two receipt-owned UINT images preserve every multisample depth bit through
 * maintenance8 copies. Allocation follows the same owned image path as native
 * resources; no buffer/image aliasing or guessed device-memory layout. */
static HRESULT create_ms_raw_scratch(uintptr_t context,uint32_t width,uint32_t height,uint32_t samples,uint32_t format,uintptr_t *output,VkImage *image){
 struct device_context *device=(void*)context;uintptr_t owner=0;QLDX12_BUFFER_REQUIREMENTS requirements={0};uint64_t linear[4]={0};
 QLDX12_NATIVE_IMAGE_REQUEST request={.version=1,.size=sizeof(request),.width=width,.height=height,.format=format,.usage=QLDX12_NI_IMAGE_USAGE_RENDER_TARGET_TRANSFER,.resource_type=3,.array_layers=1,.depth=1,.sample_count=samples};
 PFN_vkGetPhysicalDeviceFormatProperties2 formats=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceFormatProperties2");
 PFN_vkGetPhysicalDeviceImageFormatProperties2 images=(PFN_vkGetPhysicalDeviceImageFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceImageFormatProperties2");
 if(!formats||!images)return E_NOINTERFACE;
 HRESULT status=ql_dx12_image_prepare_mips(device->device,device->get,device->physical,formats,images,&request,1,FALSE,&owner,&requirements,linear);if(FAILED(status))return status;
 UINT type=UINT_MAX;for(UINT i=0;i<device->memory.memoryTypeCount;++i)if(requirements.memory_type_bits&(1u<<i)){if(type==UINT_MAX)type=i;if(device->memory.memoryTypes[i].propertyFlags&VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT){type=i;break;}}
 if(type==UINT_MAX)status=E_NOINTERFACE;else status=ql_dx12_image_allocate(owner,requirements.allocation_size,type);
 if(SUCCEEDED(status)&&!ql_dx12_image_handle(owner,device->device,image,NULL))status=E_FAIL;
 if(FAILED(status)){ql_dx12_image_destroy(owner);return status;}*output=owner;return S_OK;
}
static HRESULT create_ms_depth_scratch(uintptr_t c,uint32_t w,uint32_t h,uint32_t samples,uintptr_t *o,VkImage *i){return create_ms_raw_scratch(c,w,h,samples,42,o,i);}
static HRESULT create_ms_depth_scratch16(uintptr_t c,uint32_t w,uint32_t h,uint32_t samples,uintptr_t *o,VkImage *i){return create_ms_raw_scratch(c,w,h,samples,57,o,i);}
static HRESULT create_predicate_scratch(uintptr_t c,uint64_t n,uintptr_t *o,VkBuffer *b){return create_scratch(c,n,o,b,TRUE);}
/* This upload contains only descriptor bounds, never application payload. */
static HRESULT create_buffer_metadata(uintptr_t context,const uint32_t *words,uint32_t bytes,uintptr_t *output,VkBuffer *buffer){
    struct device_context *device=(void*)context;QLDX12_BUFFER_REQUIREMENTS requirements={0};uintptr_t owner=0;
    HRESULT status=ql_dx12_buffer_prepare_native(device->device,device->get,bytes,QLDX12_BUFFER_UPLOAD,&owner,&requirements);if(FAILED(status))return status;
    UINT type=UINT_MAX;const VkMemoryPropertyFlags flags=VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    for(UINT i=0;i<device->memory.memoryTypeCount;++i)if((requirements.memory_type_bits&(1u<<i)) && (device->memory.memoryTypes[i].propertyFlags&flags)==flags){type=i;break;}
    if(type==UINT_MAX){ql_dx12_buffer_destroy(owner);return E_NOINTERFACE;}
    status=ql_dx12_buffer_allocate(owner,type,device->memory.memoryTypes[type].propertyFlags);
    if(SUCCEEDED(status))status=ql_dx12_buffer_copy(owner,0,bytes,TRUE,(void*)words);
    if(SUCCEEDED(status) && !ql_dx12_buffer_storage_handle(track_buffer(device,owner),device->device,0,bytes,buffer))status=E_FAIL;
    if(FAILED(status)){ql_dx12_buffer_destroy(owner);return status;}*output=owner;return S_OK;
}
extern void ql_dx12_native_counter_access_fault(uintptr_t context);
static HRESULT create_counter_fault(uintptr_t context,uintptr_t *output,VkBuffer *buffer){
    struct device_context *device=(void*)context;QLDX12_BUFFER_REQUIREMENTS requirements={0};uintptr_t owner=0;
    HRESULT status=ql_dx12_buffer_prepare_native(device->device,device->get,8,QLDX12_BUFFER_READBACK,&owner,&requirements);if(FAILED(status))return status;
    UINT type=UINT_MAX;const VkMemoryPropertyFlags flags=VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT|VK_MEMORY_PROPERTY_HOST_COHERENT_BIT;
    for(UINT i=0;i<device->memory.memoryTypeCount;++i)if((requirements.memory_type_bits&(1u<<i))&&(device->memory.memoryTypes[i].propertyFlags&flags)==flags){type=i;break;}
    if(type==UINT_MAX){ql_dx12_buffer_destroy(owner);return E_NOINTERFACE;}
    status=ql_dx12_buffer_allocate(owner,type,device->memory.memoryTypes[type].propertyFlags);
    if(SUCCEEDED(status)){void *mapped=NULL;status=ql_dx12_buffer_map(owner,&mapped);if(SUCCEEDED(status)){ZeroMemory(mapped,8);ql_dx12_buffer_unmap(owner);}}
    if(SUCCEEDED(status)&&!ql_dx12_buffer_storage_handle(track_buffer(device,owner),device->device,0,8,buffer))status=E_FAIL;
    if(FAILED(status)){ql_dx12_buffer_destroy(owner);return status;}*output=owner;return S_OK;
}
static HRESULT read_counter_fault(uintptr_t owner,UINT *fault){return ql_dx12_buffer_copy(owner,4,4,FALSE,fault);}
static HRESULT prepare_cbvs(struct device_context *device,uintptr_t adapter,uintptr_t null_cbv,QLDX12_NC_ROOT_CONSTANTS *constants,QLDX12_ROOT_CBV_BATCH *batch)
{
    batch->count=0;batch->uniform_count=0;batch->storage_alignment=device->storage_alignment;batch->scratch_context=(uintptr_t)device;batch->create_scratch=create_storage_scratch;batch->create_metadata=create_buffer_metadata;batch->create_counter_fault=create_counter_fault;batch->read_counter_fault=read_counter_fault;batch->report_counter_fault=ql_dx12_native_counter_access_fault;
    if(constants->words>64 || constants->cbv_reserved || constants->cbv_count>batch->uniform_bindings+32 || ((constants->cbv_count==0)!=(constants->cbv_head==0)))return E_INVALIDARG;
    if(constants->cbv_count>64){batch->array_uniforms=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)constants->cbv_count*sizeof(*batch->array_uniforms));if(!batch->array_uniforms)return E_OUTOFMEMORY;batch->array_capacity=constants->cbv_count;}
    UINT elements[256]={0};
    uintptr_t cursor=(uintptr_t)constants->cbv_head;uint64_t parameters=0,words=0,counters=0;
    for(uint32_t i=0;i<constants->cbv_count;++i) {
        QLDX12_NC_CBV_WORK work={0};uintptr_t backing;uint64_t address,storage_bytes=0;
        if(!cursor)return E_INVALIDARG;cursor=ql_dx12_native_cbv_work(cursor,&work);
        const UINT logical=work.parameter%64;
        if(work.kind==23){
            const uint64_t bit=UINT64_C(1)<<logical;
            if(work.parameter<128||work.parameter>=192||!batch->array_counts[logical]||work.view_owner!=elements[work.parameter]++||work.view_owner>=batch->array_counts[logical]||work.word_offset!=work.parameter||work.required_bytes!=4||work.bytes!=8||work.offset||!work.buffer_token||!(batch->counter_bindings&bit)||!batch->uniform_layout||batch->uniform_count>=batch->uniform_bindings||batch->uniform_count>=QLDX12_UNIFORM_CAPACITY(batch))return E_INVALIDARG;
            QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[batch->uniform_count++];step->binding=work.parameter;step->kind=4;step->array_element=(UINT)work.view_owner;step->bytes=8;step->counter_fault_context=work.buffer_token;counters|=bit;continue;
        }
        if(work.kind==20 || work.kind==22){
            const uint64_t bit=UINT64_C(1)<<logical;
            if(work.parameter<128 || work.parameter>=192 || work.word_offset!=work.parameter || work.required_bytes!=4 || work.bytes!=4 || !work.buffer_token || (work.kind==20?(work.view_owner || (counters&bit)):(work.view_owner!=elements[work.parameter]++ || work.view_owner>=(batch->array_counts[logical]?batch->array_counts[logical]:1))) || !(batch->counter_bindings&bit) || !device->storage_alignment || work.offset%device->storage_alignment || !batch->uniform_layout || batch->uniform_count>=batch->uniform_bindings || batch->uniform_count>=QLDX12_UNIFORM_CAPACITY(batch))return E_INVALIDARG;
            HRESULT status=ql_dx12_native_buffer_counter_owner(adapter,work.buffer_token,&backing);if(FAILED(status))return status;
            QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[batch->uniform_count++];step->binding=work.parameter;step->kind=4;step->array_element=(UINT)work.view_owner;step->offset=work.offset;step->bytes=4;
            if(!ql_dx12_buffer_storage_handle(track_buffer(device,backing),device->device,work.offset,4,&step->buffer))return E_INVALIDARG;counters|=bit;continue;
        }
        const BOOL storage_texel=work.parameter>=64 && work.parameter<128 && (work.kind==13 || work.kind==21);
        if(work.parameter>=192 || storage_texel){
            if(work.parameter>=256 || (!storage_texel && !((work.kind==11)||(work.kind==19))) || work.word_offset!=work.parameter || work.view_owner!=elements[work.parameter]++ || work.view_owner>=(batch->array_counts[logical]?batch->array_counts[logical]:1) || !batch->uniform_layout || batch->uniform_count>=batch->uniform_bindings || batch->uniform_count>=QLDX12_UNIFORM_CAPACITY(batch) || !(batch->bounds_mask&(UINT64_C(1)<<logical)))return E_INVALIDARG;
            QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[batch->uniform_count++];step->binding=work.parameter;step->kind=storage_texel?7:6;step->array_element=(UINT)work.view_owner;step->mapping=storage_texel?0:work.mapping;
            if(!work.buffer_token){if(work.offset || work.bytes!=NULL_BUFFER_VIEW_BYTES)return E_INVALIDARG;continue;}
            extern uint32_t ql_dx12_native_buffer_srv_texel_bytes(uint32_t),ql_dx12_native_buffer_uav_texel_bytes(uint32_t);
            const UINT texel_bytes=storage_texel?ql_dx12_native_buffer_uav_texel_bytes(work.format):ql_dx12_native_buffer_srv_texel_bytes(work.format);const VkFormat format=storage_texel?ql_dx12_buffer_uav_format(work.format):ql_dx12_buffer_srv_format(work.format);
            if(!texel_bytes || !format || !work.bytes || work.bytes%texel_bytes)return E_INVALIDARG;
            PFN_vkGetPhysicalDeviceProperties2 properties=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceProperties2");
            PFN_vkGetPhysicalDeviceFormatProperties2 format_properties=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceFormatProperties2");
            if(!properties||!format_properties)return E_NOINTERFACE;
            VkPhysicalDeviceVulkan13Properties alignment={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_3_PROPERTIES};VkPhysicalDeviceProperties2 selected={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,.pNext=&alignment};properties(device->physical,&selected);
            VkFormatProperties3 extended={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_3};VkFormatProperties2 supported={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2,.pNext=&extended};format_properties(device->physical,format,&supported);
            const VkFormatFeatureFlags2 features=extended.bufferFeatures;
            if(!(features&(storage_texel?VK_FORMAT_FEATURE_2_STORAGE_TEXEL_BUFFER_BIT:VK_FORMAT_FEATURE_2_UNIFORM_TEXEL_BUFFER_BIT)))return E_NOINTERFACE;
            if(storage_texel){
                /* A GetDimensions-only declaration needs no texel read/write. */
                const UINT access=work.mapping;if(access&~0x0700u)return E_INVALIDARG;
                if(access&0x0400u){if((work.format!=42 && work.format!=43) || !(features&VK_FORMAT_FEATURE_2_STORAGE_TEXEL_BUFFER_ATOMIC_BIT))return E_NOINTERFACE;}
                else if(((access&0x0100u) && (!device->storage_read_without_format || !(features&VK_FORMAT_FEATURE_2_STORAGE_READ_WITHOUT_FORMAT_BIT))) || ((access&0x0200u) && (!device->storage_write_without_format || !(features&VK_FORMAT_FEATURE_2_STORAGE_WRITE_WITHOUT_FORMAT_BIT))))return E_NOINTERFACE;
            }
            VkDeviceSize required_alignment=storage_texel?alignment.storageTexelBufferOffsetAlignmentBytes:alignment.uniformTexelBufferOffsetAlignmentBytes;const UINT component_alignment=texel_bytes%3?texel_bytes:texel_bytes/3;
            if((storage_texel?alignment.storageTexelBufferOffsetSingleTexelAlignment:alignment.uniformTexelBufferOffsetSingleTexelAlignment) && component_alignment<required_alignment)required_alignment=component_alignment;
            if(!required_alignment)return E_NOINTERFACE;const uint64_t prefix=storage_texel?work.offset%required_alignment:0;
            if((!storage_texel && work.offset%required_alignment) || prefix%texel_bytes || prefix/texel_bytes>0x0fffffffu || work.bytes>UINT64_MAX-prefix || (work.bytes+prefix)/texel_bytes>selected.properties.limits.maxTexelBufferElements)return E_NOINTERFACE;
            HRESULT status=ql_dx12_native_buffer_read_owner(adapter,work.buffer_token,&backing);if(FAILED(status))return status;
            const uintptr_t owner=track_buffer(device,backing);const uint64_t offset=work.offset-prefix,bytes=work.bytes+prefix;
            if(!(storage_texel?ql_dx12_buffer_storage_texel_handle(owner,device->device,offset,bytes,&step->buffer):ql_dx12_buffer_texel_handle(owner,device->device,offset,bytes,&step->buffer)))return E_INVALIDARG;
            step->offset=offset;step->bytes=bytes;step->texel_format=format;if(storage_texel)step->mapping=(UINT)(prefix/texel_bytes)|(ql_dx12_buffer_srv_vk_default_ones(format)<<28);continue;
        }
        if(work.parameter>=128 || (work.parameter>=64 && work.kind!=19) || (!((work.kind==6)||(work.kind==8)||(work.kind==16)||(work.kind==24)||(work.kind==17)||(work.kind==19)||(work.kind==21)) && (parameters&(UINT64_C(1)<<work.parameter))) || !work.required_bytes || work.required_bytes>65536)return E_INVALIDARG;
        if(work.kind!=6 && work.kind!=8 && work.kind!=16 && work.kind!=24 && work.kind!=17 && work.kind!=19)parameters|=UINT64_C(1)<<work.parameter;
        if(work.kind==6 || work.kind==8 || work.kind==17){
            if(work.word_offset!=work.parameter || work.required_bytes!=1 || work.buffer_token || (work.kind==6?(work.bytes&~((work.bytes&UINT64_C(0x8000000000000000))?UINT64_C(0xbfffffffffffffff):UINT64_C(0x0000000f00000001))):work.kind==8?((work.bytes&UINT64_C(0x80000000))?(work.bytes&UINT64_C(0x7ffffe00)):work.bytes>8):(work.bytes&UINT64_C(0x4000000000000001))) || work.offset!=elements[work.parameter]++ || work.offset>=(batch->array_counts[logical]?batch->array_counts[logical]:1) || !batch->uniform_layout || batch->uniform_count>=batch->uniform_bindings || batch->uniform_count>=QLDX12_UNIFORM_CAPACITY(batch))return E_INVALIDARG;
            QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[batch->uniform_count++];step->binding=work.parameter;step->array_element=(UINT)work.offset;step->kind=work.kind==17?5:work.kind==6?1:2;step->image_metadata=work.bytes;
            if(work.kind==8){HRESULT status=native_sampler_view(work.view_owner,device->device,&step->sampler);if(FAILED(status))return status;}
            else if(work.view_owner && !(work.kind==6 && (work.bytes>>63) && (work.bytes&1))){VkExtent2D extent;QLDX12_ATTACHMENT_RANGE range;
                HRESULT status=ql_dx12_vk_image_view_borrow(track_image_view(device,work.view_owner),device->device,&step->image,&step->view,&extent,&range);if(FAILED(status))return status;
                const VkImageAspectFlags depth_aspects=ql_dx12_vk_depth_aspects(range.format);
                if(range.barrier.aspectMask!=(depth_aspects?depth_aspects:VK_IMAGE_ASPECT_COLOR_BIT) || !range.barrier.layerCount)return E_INVALIDARG;
                step->range=range.barrier;step->idle_layout=ql_dx12_vk_image_idle_layout(range.format);
                if(work.kind==17){
                    if((work.mapping&0x00ffu)!=5 || work.mapping&~0x0705u || !(work.bytes>>63) || (work.bytes&(UINT64_C(7)<<29)) || (work.bytes&(UINT64_C(15)<<58)))return E_INVALIDARG;
                    const UINT access=work.mapping&0x0700u;
                    if(!(access&0x0400u) && (((access&0x0100u) && !device->storage_read_without_format) || ((access&0x0200u) && !device->storage_write_without_format)))return E_NOINTERFACE;
                    status=ql_dx12_vk_image_view_storage_access(work.view_owner,device->device,access);if(FAILED(status))return status;
                }
                status=ql_dx12_vk_image_view_comparison_copy(work.view_owner,device->device,&step->comparison_copy);if(FAILED(status))return status;
                status=ql_dx12_vk_image_view_shader_ranges(work.view_owner,device->device,&step->sampled_aspect,&step->allocation_range);if(FAILED(status))return status;
            }
            continue;
        }
        if(work.kind==11 || work.kind==13 || work.kind==19 || work.kind==21){
            if((work.kind==19 || work.kind==21) && (work.view_owner!=elements[work.parameter]++ || work.view_owner>=(batch->array_counts[logical]?batch->array_counts[logical]:1)))return E_INVALIDARG;
            const BOOL writable=work.kind==13 || work.kind==21;
            if(!batch->uniform_layout || batch->uniform_count>=batch->uniform_bindings || batch->uniform_count>=QLDX12_UNIFORM_CAPACITY(batch))return E_INVALIDARG;
            QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[batch->uniform_count++];step->binding=work.parameter;step->array_element=(work.kind==19 || work.kind==21)?(UINT)work.view_owner:0;step->kind=writable?4:3;
            if(!work.buffer_token){if(work.offset || work.bytes!=NULL_BUFFER_VIEW_BYTES)return E_INVALIDARG;step->buffer=VK_NULL_HANDLE;step->bytes=VK_WHOLE_SIZE;}
            else{
                storage_bytes=work.bytes&~UINT64_C(3);if(storage_bytes>device->storage_range || work.offset%4 || !device->storage_alignment)return E_NOINTERFACE;
                if(!storage_bytes){
                    // No complete DWORD remains in this legal root view. Both
                    // its descriptor reads and any static DWORD prefix are zero.
                    step->buffer=VK_NULL_HANDLE;step->bytes=VK_WHOLE_SIZE;work.buffer_token=0;work.offset=0;work.bytes=NULL_BUFFER_VIEW_BYTES;
                }else{
                    HRESULT status=ql_dx12_native_buffer_read_owner(adapter,work.buffer_token,&backing);if(FAILED(status))return status;
                    if(!ql_dx12_buffer_storage_handle(track_buffer(device,backing),device->device,work.offset,storage_bytes,&step->buffer))return E_INVALIDARG;
                    step->offset=work.offset;step->bytes=storage_bytes;
                }
            }
            if((writable || work.kind==19) && (batch->bounds_mask&(UINT64_C(1)<<logical)))continue;
            if(writable)return E_INVALIDARG;
            work.kind=3;if(work.bytes>65536)work.bytes=65536;
        }
        if((work.kind==16 || work.kind==24) && (work.view_owner!=elements[work.parameter]++ || work.view_owner>=(batch->array_counts[logical]?batch->array_counts[logical]:1)))return E_INVALIDARG;
        if(work.kind==5 || work.kind==10 || work.kind==16 || work.kind==24){
            const BOOL root=work.kind==10 || work.kind==24;
            if((!root && work.word_offset!=work.parameter) || !batch->uniform_layout || !batch->uniform_bindings || batch->uniform_count>=batch->uniform_bindings || batch->uniform_count>=QLDX12_UNIFORM_CAPACITY(batch))return E_INVALIDARG;
            QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[batch->uniform_count++];step->binding=work.parameter;step->array_element=(work.kind==16 || work.kind==24)?(UINT)work.view_owner:0;
            if(!work.buffer_token){
                if(work.offset || (root?work.bytes!=NULL_BUFFER_VIEW_BYTES:work.bytes!=0))return E_INVALIDARG;
                step->buffer=VK_NULL_HANDLE;step->offset=0;step->bytes=VK_WHOLE_SIZE;
            }else{
                if(!device->uniform_alignment || work.offset%device->uniform_alignment || !work.bytes || (!root && work.bytes%256) || work.bytes>65536 || work.bytes>device->uniform_range)return E_NOINTERFACE;
                HRESULT status=ql_dx12_native_buffer_read_owner(adapter,work.buffer_token,&backing);if(FAILED(status))return status;
                if(!ql_dx12_buffer_uniform_handle(track_buffer(device,backing),device->device,work.offset,work.bytes,&step->buffer))return E_INVALIDARG;
                step->offset=work.offset;step->bytes=work.bytes;
            }
            if(work.kind!=10)continue;
            // Another stage may still read this same root through its address pair.
            work.kind=2;
        }
        if(batch->count>=32 || (work.kind!=2 && work.kind!=3 && work.kind!=4) || !work.required_bytes || work.required_bytes>work.bytes || work.required_bytes>65536 || work.bytes>65536 ||
            work.word_offset%2 || work.word_offset>=63 || work.word_offset+1>=constants->words || words&(UINT64_C(3)<<work.word_offset) || constants->values[work.word_offset] || constants->values[work.word_offset+1])return E_INVALIDARG;
        HRESULT status;
        if(work.buffer_token){status=ql_dx12_native_buffer_read_owner(adapter,work.buffer_token,&backing);if(FAILED(status))return status;}
        else {
            if (!null_cbv || work.offset || work.bytes != NULL_BUFFER_VIEW_BYTES) return E_INVALIDARG;
            backing = null_cbv;
            if (work.kind == 4) work.offset = NULL_BUFFER_VIEW_BYTES;
        }
        status=ql_dx12_buffer_address(track_buffer(device,backing),device->device,work.offset,work.required_bytes,&address);if(FAILED(status))return status;
        if(address%(work.kind==2?16:4) || address>UINT64_MAX-work.required_bytes)return E_FAIL;
        QLDX12_ROOT_CBV_STEP *step=&batch->entries[batch->count];
        if(!ql_dx12_buffer_handle(track_buffer(device,backing),device->device,&step->buffer))return E_INVALIDARG;
        step->offset=work.offset;step->bytes=storage_bytes?storage_bytes:work.required_bytes;step->kind=work.kind;
        CopyMemory(&constants->values[work.word_offset],&address,sizeof(address));
        if(work.kind!=6 && work.kind!=8 && work.kind!=16 && work.kind!=24 && work.kind!=17 && work.kind!=19)parameters|=UINT64_C(1)<<work.parameter;words|=UINT64_C(3)<<work.word_offset;batch->count++;
    }
    for(UINT i=0;i<64;++i)if((counters&(UINT64_C(1)<<i)) && elements[128+i] && elements[128+i]!=(batch->array_counts[i]?batch->array_counts[i]:1))return E_INVALIDARG;
    return cursor || counters!=batch->counter_bindings?E_INVALIDARG:S_OK;
}

static HRESULT device_native_compute_with_buffers(uintptr_t handle,uintptr_t adapter, uintptr_t allocator,
    uint32_t count, const uintptr_t *pipeline_owners, const QLDX12_NC_DISPATCH_ARGUMENTS *arguments, const QLDX12_NC_ROOT_CONSTANTS *constants,const QLDX12_NC_INDIRECT_WORK *indirect, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkPipeline pipelines[QLDX12_NC_COMPUTE_STREAM_LIMIT];
    VkPipelineLayout layouts[QLDX12_NC_COMPUTE_STREAM_LIMIT];
    VkBuffer indirect_buffers[QLDX12_NC_COMPUTE_STREAM_LIMIT]={0};
    HRESULT status;
    QLDX12_NC_ROOT_CONSTANTS normalized[QLDX12_NC_COMPUTE_STREAM_LIMIT];
    QLDX12_ROOT_CBV_BATCH *cbvs=NULL;
    if (!indirect || !constants || !arguments || !pipeline_owners || !count || count > QLDX12_NC_COMPUTE_STREAM_LIMIT || !plan || !completion || !attempted) return E_INVALIDARG;
    *attempted = 0; SecureZeroMemory(completion, sizeof(*completion));
    if (!device) return E_INVALIDARG;
    if (!device->compute_group_count[0] || !device->compute_group_count[1] || !device->compute_group_count[2]) return E_NOINTERFACE;
    if (!ql_dx12_native_pool_view(allocator, device->device, &pool)) return E_INVALIDARG;
    cbvs=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,count*sizeof(*cbvs));if(!cbvs)return E_OUTOFMEMORY;
    CopyMemory(normalized,constants,count*sizeof(*constants));
    /* Preflight every selected pipeline/count before recording the first step. */
    for (uint32_t i = 0; i < count; ++i) {
        const QLDX12_NC_INDIRECT_WORK *work=&indirect[i];
        if(work->buffer_token){
            if(work->reserved || work->reserved1 || work->stride<12 || work->stride%4 || work->offset%4 || work->bytes!=(uint64_t)work->count*work->stride || arguments[i].x || arguments[i].y || arguments[i].z || !ql_dx12_buffer_indirect_handle(track_buffer(device,(uintptr_t)work->buffer_token),device->device,work->offset,work->bytes,&indirect_buffers[i])){status=E_INVALIDARG;goto done;}
            if(work->count && (device->compute_group_count[0]<QLDX12_NC_DISPATCH_GROUP_LIMIT || device->compute_group_count[1]<QLDX12_NC_DISPATCH_GROUP_LIMIT || device->compute_group_count[2]<QLDX12_NC_DISPATCH_GROUP_LIMIT)){status=E_NOINTERFACE;goto done;}
        }else if(work->offset || work->bytes || work->count || work->stride || work->reserved || work->reserved1){status=E_INVALIDARG;goto done;}
        if (arguments[i].x > device->compute_group_count[0] || arguments[i].y > device->compute_group_count[1] || arguments[i].z > device->compute_group_count[2]) {status=E_NOINTERFACE;goto done;}
        status = ql_dx12_vk_compute_pipeline_view(pipeline_owners[i], device->device, &pipelines[i]);
        if (FAILED(status)) goto done;
        uint32_t words;status=ql_dx12_vk_compute_root_view(pipeline_owners[i],device->device,&layouts[i],&words);
        if(FAILED(status))goto done;
        if(words>64 || constants[i].words!=words){status=E_INVALIDARG;goto done;}
        uintptr_t null_cbv=0;status=ql_dx12_vk_compute_null_cbv(pipeline_owners[i],device->device,&null_cbv);if(FAILED(status))goto done;
        status=ql_dx12_vk_compute_uniform_layout(pipeline_owners[i],device->device,&cbvs[i].uniform_layout,&cbvs[i].uniform_bindings);if(FAILED(status))goto done;status=ql_dx12_vk_compute_resources(pipeline_owners[i],device->device,cbvs[i].descriptor_counts,&cbvs[i].bounds_layout,&cbvs[i].bounds_mask);if(FAILED(status))goto done;status=ql_dx12_vk_compute_storage_image_count(pipeline_owners[i],device->device,&cbvs[i].storage_image_count);if(FAILED(status))goto done;status=ql_dx12_vk_compute_texel_count(pipeline_owners[i],device->device,&cbvs[i].texel_count);if(FAILED(status))goto done;status=ql_dx12_vk_compute_storage_texel_count(pipeline_owners[i],device->device,&cbvs[i].storage_texel_count);if(FAILED(status))goto done;status=ql_dx12_vk_compute_counters(pipeline_owners[i],device->device,&cbvs[i].counter_bindings);if(FAILED(status))goto done;
        status=ql_dx12_vk_compute_descriptor_arrays(pipeline_owners[i],device->device,cbvs[i].array_counts);if(FAILED(status))goto done;
        status=ql_dx12_vk_compute_descriptor_windows(pipeline_owners[i],device->device,cbvs[i].windows);if(FAILED(status))goto done;
        status=prepare_cbvs(device,adapter,null_cbv,&normalized[i],&cbvs[i]);if(FAILED(status))goto done;
    }
    status=ql_dx12_queue_compute_native(device->queue_owner, device->family, pool, count, pipelines, arguments, layouts,normalized,cbvs,indirect_buffers,indirect,plan, completion, attempted);
done:
    for(UINT i=0;i<count;++i)HeapFree(GetProcessHeap(),0,cbvs[i].array_uniforms);
    HeapFree(GetProcessHeap(),0,cbvs);return status;
}

static HRESULT device_buffer_initialize_with_buffers(uintptr_t handle, uintptr_t owner,
    uint64_t bytes, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkBuffer buffer = VK_NULL_HANDLE;

    if (!plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));
    if (!device || !ql_dx12_buffer_handle(track_buffer(device,owner), device->device, &buffer)) {
        return E_INVALIDARG;
    }
    return ql_dx12_queue_fill(device->queue_owner, device->family, buffer, bytes,
        plan, completion, attempted);
}

/* Only the already selected physical device is queried. Dynamic rendering was
 * explicitly enabled during device creation; no fallback device or format is
 * substituted when the requested color-attachment prerequisite is absent. */
static HRESULT device_graphics_limits(struct device_context *device,uintptr_t vertex,BOOL point,VkPhysicalDeviceLimits *limits){
 PFN_vkGetPhysicalDeviceProperties2 properties=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceProperties2");
 if(!properties)return E_NOINTERFACE;uint32_t components=0,extent=0;HRESULT status=ql_dx12_vk_shader_output_budget(vertex,device->device,point,&components,&extent);if(FAILED(status))return status;
 VkPhysicalDeviceProperties2 selected={0};selected.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;properties(device->physical,&selected);
 if(components>selected.properties.limits.maxVertexOutputComponents || extent>(selected.properties.limits.maxVertexOutputComponents/4)*4)return E_NOINTERFACE;
 *limits=selected.properties.limits;if(!device->dual_source_blend)limits->maxFragmentDualSrcAttachments=0;return S_OK;
}

/* A pipeline has formats but no bound images yet. Require one usable tiling
 * for the complete attachment request, including its sample count and blend state. */
static HRESULT probe_pipeline_attachment(uintptr_t device, QLDX12_NATIVE_IMAGE_REQUEST request,
    BOOL blend, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties)
{
    const BOOL allow_linear = request.sample_count == 1 &&
        request.format != QLDX12_NI_IMAGE_FORMAT_D24S8 && request.format != QLDX12_NI_IMAGE_FORMAT_D32S8;
    for (UINT linear = 0; linear <= (UINT)allow_linear; ++linear) {
        uintptr_t probe = 0;
        QLDX12_BUFFER_REQUIREMENTS requirements;
        request.linear_layout = linear;
        HRESULT status = ql_dx12_device_image_prepare(device, &request, &probe, &requirements, (uint64_t[4]){0});
        if (SUCCEEDED(status)) {
            BOOL usable = !blend || ql_dx12_image_blendable(probe);
            ql_dx12_image_destroy(probe);
            if (usable) return S_OK;
        } else if (status != E_NOINTERFACE || !format_properties) {
            return status;
        }
    }
    return DXGI_ERROR_UNSUPPORTED;
}

static HRESULT device_graphics_storage(struct device_context *device,uintptr_t vertex,uintptr_t pixel){
    uint64_t vs_resources[6]={0},ps_resources[6]={0};
    HRESULT storage=ql_dx12_vk_shader_compute_bindings(vertex,device->device,vs_resources);
    if(SUCCEEDED(storage) && pixel)storage=ql_dx12_vk_shader_compute_bindings(pixel,device->device,ps_resources);
    uint64_t vs_images=0,ps_images=0;if(SUCCEEDED(storage))storage=ql_dx12_vk_shader_storage_images(vertex,device->device,&vs_images);if(SUCCEEDED(storage)&&pixel)storage=ql_dx12_vk_shader_storage_images(pixel,device->device,&ps_images);
    if(FAILED(storage))return storage;if(((vs_resources[4]|vs_images) && !device->vertex_stores) || ((ps_resources[4]|ps_images) && !device->fragment_stores))return E_NOINTERFACE;
    return S_OK;
}
static HRESULT device_pixel_depth(struct device_context *device,uintptr_t pixel,UINT depth,const QLDX12_NATIVE_FIXED_PLAN *plan){
 if(depth && (plan->depth_stencil_flags & QLDX12_NF_DEPTH_ENABLE) && ql_dx12_vk_shader_output_depth(pixel,device->device) && (!device->depth_clamp || !device->depth_clip_enable))return E_NOINTERFACE;
 return S_OK;
}
static HRESULT device_depth_bias(struct device_context *device,const QLDX12_NATIVE_FIXED_PLAN *plan,UINT depth,BOOL polygon){
 if(!polygon || (!plan->depth_bias && plan->slope_scaled_depth_bias==0.0f))return S_OK;
 if((!depth && (plan->depth_bias || !device->depth_bias_float)) || (plan->depth_bias_clamp!=0.0f && !device->depth_bias_clamp))return E_NOINTERFACE;
 if(plan->depth_bias && (depth==QLDX12_NI_IMAGE_FORMAT_D16 || depth==QLDX12_NI_IMAGE_FORMAT_D24S8) && !device->depth_bias_float)return E_NOINTERFACE;
 return S_OK;
}
HRESULT ql_dx12_device_graphics_pipeline_create(uintptr_t handle, uintptr_t layout,
    uintptr_t vertex, uintptr_t pixel, uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count,
    const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, uintptr_t *output)
{
    struct device_context *device = (void *)handle;
    PFN_vkGetPhysicalDeviceFormatProperties2 format;
    VkPhysicalDeviceLimits vertex_limits={0};

    if (!device || !device->get_instance || !plan) {
        return E_INVALIDARG;
    }
    if((plan->raster_flags & QLDX12_NF_RASTER_WIREFRAME) && !device->fill_mode_non_solid)return E_NOINTERFACE;
    if(!(plan->raster_flags & QLDX12_NF_RASTER_DEPTH_CLIP) && !device->depth_clamp)return E_NOINTERFACE;
    HRESULT pixel_depth_status=device_pixel_depth(device,pixel,depth_format,plan);if(FAILED(pixel_depth_status))return pixel_depth_status;
    HRESULT bias_status=device_depth_bias(device,plan,depth_format,TRUE);if(FAILED(bias_status))return bias_status;
    format = (PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)
        device->get_instance(device->instance, "vkGetPhysicalDeviceFormatProperties2");
    if(!input || input->count>QLDX12_NF_VERTEX_ELEMENT_LIMIT)return E_INVALIDARG;
    HRESULT limit_status=device_graphics_limits(device,vertex,FALSE,&vertex_limits);if(FAILED(limit_status))return limit_status;
    const QLDX12_NATIVE_IMAGE_REQUEST request = {
        .version = QLDX12_NI_IMAGE_VERSION, .size = sizeof(request),
        .width = 1, .height = 1, .format = render_target_format,
        .usage = QLDX12_NI_IMAGE_USAGE_RENDER_TARGET_TRANSFER,
        .node_mask = QLDX12_NI_IMAGE_NODE_MASK, .resource_type = QLDX12_NI_IMAGE_RESOURCE_TEXTURE2D,
        .array_layers = 1, .depth = 1, .sample_count = sample_count
    };
    if (!blend_plan) return E_INVALIDARG;
    HRESULT support = probe_pipeline_attachment(handle, request, blend_plan->enabled, format);
    if (FAILED(support)) return support;
    if (depth_format) {
        QLDX12_NATIVE_IMAGE_REQUEST depth_request = request;
        depth_request.format = depth_format;
        depth_request.usage = QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER;
        support = probe_pipeline_attachment(handle, depth_request, FALSE, format);
        if (FAILED(support)) return support;
    }
    HRESULT storage=device_graphics_storage(device,vertex,pixel);if(FAILED(storage))return storage;
    QLDX12_NATIVE_MRT_PLAN mrt={0};mrt.count=1;mrt.formats[0]=render_target_format;mrt.blends[0]=*blend_plan;
    return ql_dx12_vk_selected_pipeline_create(device->device,device->get,device->physical,format,layout,vertex,pixel,0,0,0,0,depth_format,sample_count,plan,&mrt,input,&vertex_limits,1,FALSE,FALSE,UINT32_MAX,3,&device->vertex_divisors,output);
}

/* New explicit MRT constructor probes every requested color/sample format on
 * the same selected device. Each temporary image is destroyed before the next
 * probe or pipeline call. No actual draw or attachment binding is implied. */
static HRESULT device_shader_pipeline_create_cached(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,
    UINT depth_format,UINT sample_count,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
    const QLDX12_NATIVE_INPUT_LAYOUT *input,BOOL coverage,UINT sample_mask,UINT minimum_targets,UINT topology_class,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT points,const void *initial,SIZE_T bytes,uintptr_t *output)
{
    struct device_context *device=(void*)handle;VkPhysicalDeviceLimits vertex_limits={0};
    const BOOL discard=ql_dx12_vk_shader_rasterizer_discard(geometry);
    if(discard){minimum_targets=0;pixel=0;coverage=FALSE;}
    if(mrt && !mrt->count){minimum_targets=0;coverage=FALSE;}
    if(!device || !device->get_instance || !mrt || mrt->count<minimum_targets || mrt->count>8 || !input || input->count>QLDX12_NF_VERTEX_ELEMENT_LIMIT)return E_INVALIDARG;
    if(!plan)return E_INVALIDARG;
    if(hull && !device->tessellation_shader)return E_NOINTERFACE;
    if(geometry && !device->geometry_shader)return E_NOINTERFACE;
    if(topology_class<1 || topology_class>4 || (hull!=0)!=(domain!=0) || (hull!=0)!=(topology_class==4))return E_INVALIDARG;
    if(!geometry && topology_class==1 && !ql_dx12_vk_shader_point_size_one(vertex,device->device))return E_NOINTERFACE;
    if(topology_class>=3 && (plan->raster_flags & QLDX12_NF_RASTER_WIREFRAME) && !device->fill_mode_non_solid)return E_NOINTERFACE;
    if(!(plan->raster_flags & QLDX12_NF_RASTER_DEPTH_CLIP) && !device->depth_clamp)return E_NOINTERFACE;
    HRESULT pixel_depth_status=device_pixel_depth(device,pixel,depth_format,plan);if(FAILED(pixel_depth_status))return pixel_depth_status;
    const BOOL polygon=!discard && (geometry?ql_dx12_vk_shader_polygon_output(geometry,device->device):domain?ql_dx12_vk_shader_polygon_output(domain,device->device):topology_class==3);
    HRESULT bias_status=device_depth_bias(device,plan,depth_format,polygon);if(FAILED(bias_status))return bias_status;
    if(coverage && !ql_dx12_vk_shader_output_coverage(pixel,device->device) && !ql_dx12_vk_shader_alpha_guard(pixel,device->device))return E_NOINTERFACE;
    if(mrt->count>device->color_attachment_limit)return E_NOINTERFACE;
    for(UINT i=1;i<mrt->count;++i)if(!device->independent_blend && memcmp(&mrt->blends[0],&mrt->blends[i],sizeof(mrt->blends[0])))return E_NOINTERFACE;
    PFN_vkGetPhysicalDeviceFormatProperties2 format=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceFormatProperties2");
    HRESULT limit_status=device_graphics_limits(device,vertex,topology_class==1 && !geometry,&vertex_limits);if(FAILED(limit_status))return limit_status;
    for(UINT i=0;i<mrt->count+(depth_format!=0);++i){
        const QLDX12_NATIVE_IMAGE_REQUEST request={.version=QLDX12_NI_IMAGE_VERSION,.size=sizeof(request),.width=1,.height=1,
            .format=i<mrt->count?mrt->formats[i]:depth_format,.usage=i<mrt->count?QLDX12_NI_IMAGE_USAGE_RENDER_TARGET_TRANSFER:QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER,
            .node_mask=QLDX12_NI_IMAGE_NODE_MASK,.resource_type=QLDX12_NI_IMAGE_RESOURCE_TEXTURE2D,.array_layers=1,.depth=1,.sample_count=sample_count};
        HRESULT status = probe_pipeline_attachment(handle, request, i < mrt->count && mrt->blends[i].enabled, format);
        if (FAILED(status)) return status;
    }
    HRESULT storage=device_graphics_storage(device,vertex,pixel);if(FAILED(storage))return storage;
    const uintptr_t extra_stages[3]={geometry,hull,domain};
    for(UINT i=0;i<3;++i)if(extra_stages[i]){uint64_t usage[6]={0},images=0;HRESULT status=ql_dx12_vk_shader_compute_bindings(extra_stages[i],device->device,usage);if(SUCCEEDED(status))status=ql_dx12_vk_shader_storage_images(extra_stages[i],device->device,&images);if(FAILED(status))return status;if((usage[4]|images) && !device->vertex_stores)return E_NOINTERFACE;}
    return ql_dx12_vk_selected_pipeline_create_cached(device->device,device->get,device->physical,format,layout,vertex,pixel,geometry,hull,domain,points,depth_format,sample_count,plan,mrt,input,&vertex_limits,device->color_attachment_limit,device->independent_blend,coverage,sample_mask,topology_class,&device->vertex_divisors,initial,bytes,output);
}

static HRESULT device_shader_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,UINT depth,UINT samples,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,BOOL coverage,UINT mask,UINT minimum,UINT topology,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT points,uintptr_t *output){return device_shader_pipeline_create_cached(handle,layout,vertex,pixel,depth,samples,plan,mrt,input,coverage,mask,minimum,topology,geometry,hull,domain,points,NULL,0,output);}
HRESULT ql_dx12_device_graphics_pipeline_create_cached(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT points,UINT depth,UINT samples,UINT mask,UINT coverage,UINT topology,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,const void *initial,SIZE_T bytes,uintptr_t *output){return device_shader_pipeline_create_cached(handle,layout,vertex,pixel,depth,samples,plan,mrt,input,coverage,mask,1,topology,geometry,hull,domain,points,initial,bytes,output);}


static HRESULT device_mrt_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,UINT depth_format,UINT sample_count,
 const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,BOOL coverage,UINT sample_mask,UINT minimum_targets,UINT topology_class,uintptr_t geometry,uintptr_t *output)
{return device_shader_pipeline_create(handle,layout,vertex,pixel,depth_format,sample_count,plan,mrt,input,coverage,sample_mask,minimum_targets,topology_class,geometry,0,0,0,output);}

HRESULT ql_dx12_device_mrt_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,
    UINT depth_format,UINT sample_count,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
    const QLDX12_NATIVE_INPUT_LAYOUT *input,uintptr_t *output)
{ return device_mrt_pipeline_create(handle,layout,vertex,pixel,depth_format,sample_count,plan,mrt,input,FALSE,UINT32_MAX,2,3,0,output); }

HRESULT ql_dx12_device_coverage_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,
    UINT depth_format,UINT sample_count,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
    const QLDX12_NATIVE_INPUT_LAYOUT *input,uintptr_t *output)
{ return device_mrt_pipeline_create(handle,layout,vertex,pixel,depth_format,sample_count,plan,mrt,input,TRUE,UINT32_MAX,1,3,0,output); }

/* Typed native recording retains these genuine selected-device owners through
 * any actual attempt. No raw pool/pipeline handle crosses the Rust boundary. */
HRESULT ql_dx12_device_native_empty(uintptr_t handle, uintptr_t allocator,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    if (!plan || !completion || !attempted) return E_INVALIDARG;
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));
    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool)) return E_INVALIDARG;
    return ql_dx12_queue_empty_native(device->queue_owner, device->family, pool, plan, completion, attempted);
}

HRESULT ql_dx12_device_native_direct(uintptr_t handle, uintptr_t allocator,
    uintptr_t pipeline_owner, const QLDX12_NC_DIRECT_STATE *state,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkPipeline pipeline = VK_NULL_HANDLE;
    HRESULT status;

    if (!state || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool)) {
        return E_INVALIDARG;
    }
    status = ql_dx12_vk_graphics_pipeline_view(pipeline_owner, device->device, &pipeline);

    if (FAILED(status)) {
        return status;
    }
    return ql_dx12_queue_direct_native(device->queue_owner, device->family,
        pool, pipeline, state, plan, completion, attempted);
}

HRESULT ql_dx12_device_image_prepare(uintptr_t handle, const QLDX12_NATIVE_IMAGE_REQUEST *request,
    uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements, uint64_t linear[4])
{
    struct device_context *device = (void *)handle;
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties;
    PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties;
    HRESULT status;

    if (!device || !request) {
        return E_INVALIDARG;
    }
    if((request->format==65 && !device->maintenance5) || (ql_dx12_block_bytes(request->format)&&!device->texture_compression_bc))return E_NOINTERFACE;
    format_properties = (PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)
        device->get_instance(device->instance, "vkGetPhysicalDeviceFormatProperties2");
    image_properties = (PFN_vkGetPhysicalDeviceImageFormatProperties2)(uintptr_t)
        device->get_instance(device->instance, "vkGetPhysicalDeviceImageFormatProperties2");
    if ((request->format == 19 || request->format == 44 || request->format == QLDX12_NI_IMAGE_FORMAT_D24S8 || request->format == QLDX12_NI_IMAGE_FORMAT_D32S8) &&
        !(device->stencil_samples & request->sample_count)) return E_NOINTERFACE;
    if (request->width > device->framebuffer_limit.width || request->height > device->framebuffer_limit.height ||
        !((request->usage == QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER ? device->depth_samples : device->framebuffer_samples) & request->sample_count)) {
        return E_NOINTERFACE;
    }
    status = ql_dx12_image_prepare(device->device, device->get, device->physical,
        format_properties, image_properties, request, device->shared_images, owner, requirements, linear);

    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}

static HRESULT device_image_prepare_mips_mode(uintptr_t handle, const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mip_levels,BOOL heap_image,BOOL shared,
    uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements, uint64_t linear[4])
{
    struct device_context *device = (void *)handle;
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties;
    PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties;
    HRESULT status;

    if (!device || !request) {
        return E_INVALIDARG;
    }
    if((request->format==65 && !device->maintenance5) || (ql_dx12_block_bytes(request->format)&&!device->texture_compression_bc))return E_NOINTERFACE;
    format_properties = (PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)
        device->get_instance(device->instance, "vkGetPhysicalDeviceFormatProperties2");
    image_properties = (PFN_vkGetPhysicalDeviceImageFormatProperties2)(uintptr_t)
        device->get_instance(device->instance, "vkGetPhysicalDeviceImageFormatProperties2");
    if ((request->format == 19 || request->format == 44 || request->format == QLDX12_NI_IMAGE_FORMAT_D24S8 || request->format == QLDX12_NI_IMAGE_FORMAT_D32S8) &&
        !(device->stencil_samples & request->sample_count)) return E_NOINTERFACE;
    if (request->width > device->framebuffer_limit.width || request->height > device->framebuffer_limit.height ||
        !((request->usage == QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER ? device->depth_samples : device->framebuffer_samples) & request->sample_count)) {
        return E_NOINTERFACE;
    }
    status = heap_image ? ql_dx12_image_prepare_heap_mips(device->device,device->get,device->physical,
        format_properties,image_properties,request,mip_levels,shared,owner,requirements,linear) :
        ql_dx12_image_prepare_mips(device->device, device->get, device->physical,
        format_properties, image_properties, request,mip_levels, device->shared_images, owner, requirements, linear);

    if (SUCCEEDED(status)) {
        requirements->memory_type_count = device->memory.memoryTypeCount;
        requirements->heap_count = device->memory.memoryHeapCount;
        requirements->maximum_allocations = device->maximum_allocations;
    }
    return status;
}

HRESULT ql_dx12_device_image_prepare_mips(uintptr_t handle,const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mips,
    uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4])
{return device_image_prepare_mips_mode(handle,request,mips,FALSE,FALSE,owner,requirements,linear);}

HRESULT ql_dx12_device_image_prepare_placed_mips(uintptr_t handle,uintptr_t heap,uint64_t offset,
    const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mips,uintptr_t *owner,
    QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4])
{
    struct device_context *device=(void*)handle;QLDX12_HEAP_MEMORY memory={0};
    if(!device || !owner || !requirements || !linear)return E_INVALIDARG;
    HRESULT status=ql_dx12_buffer_retain_heap_memory(heap,device->device,&memory);
    if(FAILED(status))return status;
    status=device_image_prepare_mips_mode(handle,request,mips,TRUE,memory.external,owner,requirements,linear);
    if(SUCCEEDED(status))status=ql_dx12_image_bind_heap(*owner,heap,offset);
    ql_dx12_buffer_destroy(heap);
    return status;
}

static HRESULT device_image_initialize_with_backing(uintptr_t handle, uintptr_t owner,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkImage image = VK_NULL_HANDLE;VkFormat format;

    if (!plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));

    if (!device || !ql_dx12_image_handle(track_image(device,owner), device->device, &image, &format)) {
        return E_INVALIDARG;
    }
    if(ql_dx12_image_is_sparse(owner))return ql_dx12_queue_image_initialize_sparse(device->queue_owner,device->family,image,ql_dx12_image_array_layers(owner),ql_dx12_image_mip_levels(owner),ql_dx12_image_aspect(owner),ql_dx12_vk_image_idle_layout(format),plan,completion,attempted);
    const UINT block=ql_dx12_vk_block_bytes(format);
    if(block)return ql_dx12_queue_image_initialize_blocks(device->queue_owner,device->family,image,ql_dx12_image_full_extent(owner),ql_dx12_image_array_layers(owner),ql_dx12_image_mip_levels(owner),block,(uintptr_t)device,create_storage_scratch,plan,completion,attempted);
    return ql_dx12_queue_image_initialize_layout_mips(device->queue_owner, device->family, image,
        ql_dx12_image_array_layers(owner),ql_dx12_image_mip_levels(owner), ql_dx12_image_aspect(owner), (ql_dx12_image_aspect(owner)&VK_IMAGE_ASPECT_DEPTH_BIT)?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:ql_dx12_vk_color_idle_layout(format), plan, completion, attempted);
}

/* The native descriptor/image leases retain both the selected device and image
 * until after actual view teardown; Rust never receives a raw VkImageView. */
uint32_t ql_dx12_device_framebuffer_layer_limit(uintptr_t handle)
{
    const struct device_context *device=(const void*)handle;
    return device?device->framebuffer_layers:0;
}

HRESULT ql_dx12_device_image_view_create(uintptr_t handle, uintptr_t image_owner,
    uint32_t layer, uint32_t layer_count, uint32_t read_only_flags, uintptr_t *output)
{
    struct device_context *device = (void *)handle;

    if (!device) {
        return E_INVALIDARG;
    }
    if ((read_only_flags<=3 || read_only_flags==QLDX12_IMAGE_VIEW_UINT_CLEAR) && layer_count > device->framebuffer_layers) {
        return E_NOINTERFACE;
    }
    if((read_only_flags==4||read_only_flags==8||read_only_flags==16||read_only_flags==32||read_only_flags==64) &&
        ql_dx12_image_opaque_alpha(image_owner) && !device->border_color_swizzle)return E_NOINTERFACE;
    return ql_dx12_vk_image_view_create(device->device, device->get, image_owner, layer, layer_count, read_only_flags, output);
}

HRESULT ql_dx12_device_image_view_create_mips(uintptr_t handle, uintptr_t image_owner,
    uint32_t layer, uint32_t layer_count, uint32_t read_only_flags,uint32_t base_mip,uint32_t mip_levels, uintptr_t *output)
{
    struct device_context *device = (void *)handle;

    if (!device) {
        return E_INVALIDARG;
    }
    if (read_only_flags<=3 && layer_count > device->framebuffer_layers) {
        return E_NOINTERFACE;
    }
    if(read_only_flags==144){
        if(mip_levels!=1)return E_INVALIDARG;
        return ql_dx12_vk_image_storage_view_create_slices(device->device,device->get,image_owner,layer,layer_count,base_mip,device->sliced_storage_views,output);
    }
    if((read_only_flags==4||read_only_flags==8||read_only_flags==16||read_only_flags==32||read_only_flags==64) &&
        ql_dx12_image_opaque_alpha(image_owner) && !device->border_color_swizzle)return E_NOINTERFACE;
    return ql_dx12_vk_image_view_create_mips(device->device, device->get, image_owner, layer, layer_count, read_only_flags,base_mip,mip_levels, output);
}

HRESULT ql_dx12_device_image_view_create_mapped_mips(uintptr_t,uintptr_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uintptr_t*);

HRESULT ql_dx12_device_image_view_create_typed_mips(uintptr_t handle,uintptr_t image,uint32_t layer,uint32_t layers,uint32_t flags,uint32_t mip,uint32_t mips,uint32_t format,uintptr_t *output)
{
    struct device_context *device=(void*)handle;
    if(flags&QLDX12_IMAGE_VIEW_COMPARISON_COPY)return ql_dx12_device_image_view_create_mapped_mips(handle,image,layer,layers,flags,mip,mips,format,0x1688u,0,output);
    if(!format)return ql_dx12_device_image_view_create_mips(handle,image,layer,layers,flags,mip,mips,output);
    if(!device)return E_INVALIDARG;
    if(flags<=3 && layers>device->framebuffer_layers)return E_NOINTERFACE;
    if((flags==4||flags==8||flags==16||flags==32||flags==64) && ql_dx12_image_opaque_alpha(image) && !device->border_color_swizzle)return E_NOINTERFACE;
    if(flags==144){if(mips!=1)return E_INVALIDARG;return ql_dx12_vk_image_storage_view_create_typed_slices(device->device,device->get,image,layer,layers,mip,device->sliced_storage_views,format,output);}
    return ql_dx12_vk_image_view_create_typed_mips(device->device,device->get,image,layer,layers,flags,mip,mips,format,output);
}

HRESULT ql_dx12_device_image_view_create_mapped_mips(uintptr_t handle,uintptr_t image,
    uint32_t layer,uint32_t layers,uint32_t flags,uint32_t mip,uint32_t mips,
    uint32_t format,uint32_t mapping,uint32_t min_lod_bits,uintptr_t *output)
{
    struct device_context *device=(void*)handle;
    if(!device)return E_INVALIDARG;
    /* All sampler combinations must have defined border behavior, not only
     * in-range reads. Identity views keep their existing portable path. */
    float min_lod;memcpy(&min_lod,&min_lod_bits,sizeof(min_lod));
    const BOOL sampled=flags==4||flags==8||flags==16||flags==32||flags==64;
    if((mapping!=0x1688u || (sampled && ql_dx12_image_opaque_alpha(image))) && !device->border_color_swizzle)return E_NOINTERFACE;
    if(min_lod>(float)mip && !device->image_view_min_lod)return E_NOINTERFACE;
    if(flags&QLDX12_IMAGE_VIEW_COMPARISON_COPY){
        if(format==41 && !device->depth_range_unrestricted)return E_NOINTERFACE;
        PFN_vkGetPhysicalDeviceFormatProperties2 properties=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceFormatProperties2");
        PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties=(PFN_vkGetPhysicalDeviceImageFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceImageFormatProperties2");
        return ql_dx12_vk_comparison_view_create(device->device,device->get,device->physical,properties,image_properties,&device->memory,image,layer,layers,flags&~QLDX12_IMAGE_VIEW_COMPARISON_COPY,mip,mips,format,mapping==0x1688u?0:mapping,min_lod_bits,output);
    }
    return ql_dx12_vk_image_view_create_mapped_mips(device->device,device->get,image,
        layer,layers,flags,mip,mips,format,mapping==0x1688u?0:mapping,min_lod_bits,output);
}

/* Exact descriptor snapshots retain actual view/image owners. A clear is
 * independent of OM binding and requires no graphics pipeline or state. */
static HRESULT device_native_render_target_with_backing(uintptr_t handle, uintptr_t allocator,
    uintptr_t binding_owner, uintptr_t clear_owner, const QLDX12_NC_RENDER_TARGET_WORK *work,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkImage bound_image = VK_NULL_HANDLE, clear_image = VK_NULL_HANDLE;
    VkImageView bound_view = VK_NULL_HANDLE, clear_view = VK_NULL_HANDLE;
    VkExtent2D bound_extent = {0}, clear_extent = {0};
    QLDX12_ATTACHMENT_RANGE bound_range = {0}, clear_range = {0};
    HRESULT status;

    if (!work || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool)) {
        return E_INVALIDARG;
    }
    if (binding_owner) {
        status = ql_dx12_vk_image_view_borrow(track_image_view(device,binding_owner), device->device, &bound_image, &bound_view, &bound_extent, &bound_range);

        if (FAILED(status)) {
            return status;
        }
    }
    if (clear_owner) {
        status = ql_dx12_vk_image_view_borrow(track_image_view(device,clear_owner), device->device, &clear_image, &clear_view, &clear_extent, &clear_range);

        if (FAILED(status)) {
            return status;
        }
    }
    return ql_dx12_queue_render_target_native(device->queue_owner, device->family, pool,
        bound_image, bound_view, bound_extent, bound_range,
        clear_image, clear_view, clear_extent, clear_range, work, plan, completion, attempted);
}

static BOOL image_layer_available(uintptr_t image, uint32_t layer, uint64_t copy_layer)
{
    const uint64_t layers = (uint64_t)ql_dx12_image_array_layers(image)*ql_dx12_image_mip_levels(image);

    return copy_layer < layers && (layer == UINT32_MAX || layer == copy_layer);
}

/* Typed native image and allocator leases own both handles through each attempt;
 * device admission serializes this transaction with all other native work. */
static HRESULT device_native_image_transition_with_backing(uintptr_t handle, uintptr_t allocator,
    uintptr_t image_owner, uint32_t layer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkImage image = VK_NULL_HANDLE;

    if (!attempted || !completion || !plan) {
        return E_INVALIDARG;
    }
    *attempted = 0;

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool) ||
        !ql_dx12_image_handle(track_image(device,image_owner), device->device, &image, NULL)) {
        return E_INVALIDARG;
    }
    if (layer != UINT32_MAX && (uint64_t)layer >= (uint64_t)ql_dx12_image_array_layers(image_owner)*ql_dx12_image_mip_levels(image_owner)) {
        return E_INVALIDARG;
    }
    return ql_dx12_queue_image_transition_native_subresources(device->queue_owner, device->family,
        pool, image, layer,ql_dx12_image_mip_levels(image_owner),ql_dx12_image_array_layers(image_owner), plan, completion, attempted);
}

/* RGB32 logical rows are packed by the same retained GPU conversion batch
 * used by general public CopyTextureRegion. No CPU pixel conversion or mapping
 * of a DEFAULT texture is introduced by the legacy direct submission entry. */
static HRESULT native_rgb32_transfer(struct device_context *device,VkCommandPool pool,uintptr_t image_owner,VkImage image,uintptr_t buffer_owner,VkBuffer buffer,const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *f,uint64_t bytes,BOOL upload,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    if(!device->compute_group_count[0])return E_NOINTERFACE;
    const UINT mips=ql_dx12_image_mip_levels(image_owner);
    QLDX12_GRAPHICS_STEP step={0};step.work.kind=QLDX12_NC_TEXTURE_TRANSFER;step.work.texture.upload=upload;step.work.texture.footprint=*f;
    step.image=image;step.buffer=buffer;step.texture_bytes=bytes;step.predicate_group_limit=device->compute_group_count[0];step.cbvs.scratch_context=(uintptr_t)device;step.cbvs.create_scratch=create_storage_scratch;
    uint64_t *address=upload?&step.buffer_source_address:&step.buffer_destination_address;
    HRESULT status=ql_dx12_buffer_predicated_span(track_buffer(device,buffer_owner),device->device,f->offset,bytes,address);if(FAILED(status))return status;
    step.texture_region=(VkBufferImageCopy){.imageSubresource={VK_IMAGE_ASPECT_COLOR_BIT,(UINT)(f->source_subresource%mips),(UINT)(f->source_subresource/mips),1},.imageExtent={f->width,f->height,f->depth}};
    return ql_dx12_queue_graphics_stream(device->queue_owner,device->family,pool,1,&step,plan,completion,attempted);
}

/* The typed image, native READBACK and allocator leases retain exact backing.
 * Rust validates exact logical footprint and mapping class; genuine public
 * coherent READBACK pointers may remain live through actual result writes. */
static HRESULT device_native_image_readback_with_buffers(uintptr_t handle, uintptr_t allocator,
    uintptr_t image_owner, uint32_t layer, uintptr_t buffer_owner,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkImage image = VK_NULL_HANDLE;
    VkBuffer buffer = VK_NULL_HANDLE;

    if (!attempted || !completion || !plan || !footprint) {
        return E_INVALIDARG;
    }
    *attempted = 0;

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool) ||
        !ql_dx12_image_handle(track_image(device,image_owner), device->device, &image, NULL) ||
        !ql_dx12_buffer_handle(track_buffer(device,buffer_owner), device->device, &buffer)) {
        return E_INVALIDARG;
    }
    if (!image_layer_available(image_owner, layer, footprint->source_subresource) ||
        footprint->depth != ((ql_dx12_image_depth(image_owner)>>(footprint->source_subresource%ql_dx12_image_mip_levels(image_owner)))?ql_dx12_image_depth(image_owner)>>(footprint->source_subresource%ql_dx12_image_mip_levels(image_owner)):1) || ql_dx12_image_samples(image_owner) != 1) {
        return E_INVALIDARG;
    }
    if(ql_dx12_converted_texture(footprint->format))return native_rgb32_transfer(device,pool,image_owner,image,buffer_owner,buffer,footprint,active_bytes,FALSE,plan,completion,attempted);
    /* A typeless color footprint shares raw bits with its concrete color backing;
     * retain the actual color layout in the older dedicated transfer helper. */
    QLDX12_NC_IMAGE_READBACK_FOOTPRINT selected=*footprint;
    if(ql_dx12_image_aspect(image_owner)==VK_IMAGE_ASPECT_COLOR_BIT){if(selected.format==39)selected.format=41;if(selected.format==53)selected.format=54;}
    return ql_dx12_queue_image_readback_native_subresources(device->queue_owner, device->family,
        pool, image, layer,ql_dx12_image_mip_levels(image_owner),ql_dx12_image_array_layers(image_owner), buffer, &selected, active_bytes, plan, completion, attempted);
}

/* Rust retains typed graphics/RTV/pool leases; this boundary only resolves each
 * real object against the exact selected VkDevice before any queue attempt. */
static HRESULT device_native_draw_with_backing(uintptr_t handle, uintptr_t allocator,
    uintptr_t pipeline_owner, uintptr_t target_owner, uintptr_t depth_owner, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_DRAW_ARGUMENTS *arguments, const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkPipeline pipeline = VK_NULL_HANDLE;
    VkImage image = VK_NULL_HANDLE;
    VkImageView view = VK_NULL_HANDLE;
    VkExtent2D extent = {0};
    VkImage depth_image = VK_NULL_HANDLE;
    VkImageView depth_view = VK_NULL_HANDLE;
    VkExtent2D depth_extent = {0};
    QLDX12_ATTACHMENT_RANGE depth_range = {0};
    HRESULT status;

    if (!state || !arguments || !constants || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool)) {
        return E_INVALIDARG;
    }
    status = ql_dx12_vk_graphics_pipeline_view(pipeline_owner, device->device, &pipeline);

    if (FAILED(status)) {
        return status;
    }
    QLDX12_ATTACHMENT_RANGE range;
    status = ql_dx12_vk_image_view_borrow(track_image_view(device,target_owner), device->device, &image, &view, &extent, &range);

    if (FAILED(status)) {
        return status;
    }
    if (ql_dx12_vk_graphics_requires_blend(pipeline_owner, 0) && !range.blendable)
        return DXGI_ERROR_UNSUPPORTED;
    if (depth_owner) {
        status=ql_dx12_vk_image_view_borrow(track_image_view(device,depth_owner),device->device,&depth_image,&depth_view,&depth_extent,&depth_range);
        if (FAILED(status)) return status;
        if (!(depth_range.barrier.aspectMask & VK_IMAGE_ASPECT_DEPTH_BIT) || depth_extent.width!=extent.width || depth_extent.height!=extent.height || depth_range.framebuffer_layers!=range.framebuffer_layers) return E_INVALIDARG;
    }
    return ql_dx12_queue_draw_native(device->queue_owner, device->family,
        pool, pipeline, image, view, extent, range, depth_image, depth_view, depth_range, state, arguments, constants, plan, completion, attempted);
}

/* The typed image, native UPLOAD and allocator leases retain exact backing;
 * Rust has validated logical resource extents, unmapped state and footprint. */
static HRESULT device_native_image_upload_with_buffers(uintptr_t handle, uintptr_t allocator,
    uintptr_t image_owner, uint32_t layer, uintptr_t buffer_owner,
    const QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkImage image = VK_NULL_HANDLE;
    VkBuffer buffer = VK_NULL_HANDLE;

    if (!attempted || !completion || !plan || !footprint) {
        return E_INVALIDARG;
    }
    *attempted = 0;

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool) ||
        !ql_dx12_image_handle(track_image(device,image_owner), device->device, &image, NULL) ||
        !ql_dx12_buffer_handle(track_buffer(device,buffer_owner), device->device, &buffer)) {
        return E_INVALIDARG;
    }
    if (!image_layer_available(image_owner, layer, footprint->destination_subresource) ||
        footprint->depth != ((ql_dx12_image_depth(image_owner)>>(footprint->destination_subresource%ql_dx12_image_mip_levels(image_owner)))?ql_dx12_image_depth(image_owner)>>(footprint->destination_subresource%ql_dx12_image_mip_levels(image_owner)):1) || ql_dx12_image_samples(image_owner) != 1) {
        return E_INVALIDARG;
    }
    if(ql_dx12_converted_texture(footprint->format)){
        QLDX12_NC_IMAGE_READBACK_FOOTPRINT f;_Static_assert(sizeof(f)==sizeof(*footprint),"paired native upload/readback footprint ABI");CopyMemory(&f,footprint,sizeof(f));
        return native_rgb32_transfer(device,pool,image_owner,image,buffer_owner,buffer,&f,active_bytes,TRUE,plan,completion,attempted);
    }
    /* A typeless color footprint shares raw bits with its concrete color backing;
     * retain the actual color layout in the older dedicated transfer helper. */
    QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT selected=*footprint;
    if(ql_dx12_image_aspect(image_owner)==VK_IMAGE_ASPECT_COLOR_BIT){if(selected.format==39)selected.format=41;if(selected.format==53)selected.format=54;}
    return ql_dx12_queue_image_upload_native_subresources(device->queue_owner, device->family,
        pool, image, layer,ql_dx12_image_mip_levels(image_owner),ql_dx12_image_array_layers(image_owner), buffer, &selected, active_bytes, plan, completion, attempted);
}



/* The Rust adapter lease serializes this queue with all native submissions.
 * The typed source lease keeps the selected image alive through every wait. */
static HRESULT device_present_with_backing(uintptr_t handle, uintptr_t *state, uintptr_t image_owner,
    uintptr_t window, uint32_t interval, uint32_t width, uint32_t height, uint32_t *pending)
{
    struct device_context *device = (void *)handle;
    VkImage image;
    VkFormat source_format;

    *pending = 0;
    if (!device->wsi_enabled)
        return DXGI_ERROR_UNSUPPORTED;
    if (!ql_dx12_image_handle(track_image(device,image_owner), device->device, &image, &source_format))
        return E_INVALIDARG;

    return ql_dx12_present_frame(state, device->instance, device->physical, device->device,
        device->queue, device->family, device->get_instance, device->get, image, source_format, (HWND)window,
        interval, width, height, pending,device->image_accesses);
}

static HRESULT device_native_color_resolve_with_backing(uintptr_t handle, uintptr_t allocator,
    uintptr_t source, uintptr_t destination, uint32_t source_layer, uint32_t destination_layer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkImage src, dst;
    VkExtent2D extent;
    VkCommandPool pool;
    if (!attempted || !completion || !plan) return E_INVALIDARG;
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));
    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool) ||
        !ql_dx12_image_resolve_pair(track_image(device,source),track_image(device,destination), device->device,
            source_layer, destination_layer, &src, &dst, &extent)) return E_INVALIDARG;
    return ql_dx12_queue_color_resolve(device->queue_owner, device->family, pool,
        src, dst, extent, source_layer, destination_layer, plan, completion, attempted);
}

uint64_t ql_dx12_backend_addressable_bytes(uintptr_t handle)
{
    const struct backend_context *backend = (const void *)handle;
    return backend->max_addressable_buffer;
}

uint32_t ql_dx12_backend_layer_output(uintptr_t handle)
{
    const struct backend_context *backend = (const void *)handle;
    return backend && backend->layer_output;
}

uint32_t ql_dx12_device_layer_output(uintptr_t handle)
{
    const struct device_context *device = (const void *)handle;
    return device && device->layer_output;
}

/* DeviceStatusQuery is interpreted by the runtime, not forwarded to the KMD.
 * Use its real adapter handle plus the exact device handle copied at creation. */
HRESULT ql_dx12_runtime_execution_state(uintptr_t context, uintptr_t device, uintptr_t callback)
{
    const struct runtime_context *runtime = (const void *)context;
    D3DDDI_EXECUTIONSTATEESCAPE state = {0};
    D3DDDICB_ESCAPE args = {0};
    if (!runtime || !runtime->adapter || !device || !callback) return S_FALSE;
    args.hDevice = (HANDLE)device;
    args.Flags.DeviceStatusQuery = 1;
    args.pPrivateDriverData = &state;
    args.PrivateDriverDataSize = sizeof(state);
    HRESULT status = ((PFND3DDDI_ESCAPECB)callback)(runtime->adapter, &args);
    if (status == D3DDDIERR_DEVICEREMOVED || status == DXGI_ERROR_DEVICE_REMOVED)
        return DXGI_ERROR_DEVICE_REMOVED;
    // A positive non-S_OK result or a failure leaves even a written state
    // unconfirmed. Unknown, hung or memory errors are not proof of reset.
    if (status != S_OK) return S_FALSE;
    if (state.State == D3DDDI_DEVICEEXECUTION_RESET || state.State == D3DDDI_DEVICEEXECUTION_STOPPED)
        return DXGI_ERROR_DEVICE_REMOVED;
    return state.State == D3DDDI_DEVICEEXECUTION_ACTIVE ? S_OK : S_FALSE;
}

uint64_t ql_dx12_runtime_status_tick(void)
{
    return GetTickCount64();
}


static HRESULT device_native_transfer_many_with_buffers(uintptr_t handle, uintptr_t allocator,
    UINT count, const uintptr_t *source_owners, const uintptr_t *destination_owners,
    const QLDX12_TRANSFER_PLAN *transfers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkBuffer sources[QLDX12_NATIVE_COPY_BATCH_LIMIT], destinations[QLDX12_NATIVE_COPY_BATCH_LIMIT];
    if (!attempted || !completion || !transfers || !plan) return E_INVALIDARG;
    *attempted = 0;
    if (!device || !count || count > QLDX12_NATIVE_COPY_BATCH_LIMIT || !source_owners || !destination_owners ||
        !ql_dx12_native_pool_view(allocator, device->device, &pool)) return E_INVALIDARG;
    // Resolve every genuine view before recording or attempting any GPU work.
    for (UINT i = 0; i < count; ++i) {
        if (!ql_dx12_buffer_handle(track_buffer(device,source_owners[i]), device->device, &sources[i]) ||
            !ql_dx12_buffer_handle(track_buffer(device,destination_owners[i]), device->device, &destinations[i])) return E_INVALIDARG;
    }
    return ql_dx12_queue_transfer_native_many(device->queue_owner, device->family, pool,
        count, sources, destinations, transfers, plan, completion, attempted);
}

static HRESULT native_cross_depth_copy(struct device_context*,uintptr_t,uintptr_t,QLDX12_GRAPHICS_STEP*,VkFormat,VkFormat);
static HRESULT device_native_image_copy_with_backing(uintptr_t handle,uintptr_t allocator,uintptr_t source,uintptr_t destination,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct device_context *device=(void*)handle;VkCommandPool pool;VkImage src,dst;VkExtent3D extent;uint32_t layers;
    if(!plan || !completion || !attempted)return E_INVALIDARG;
    *attempted=0;SecureZeroMemory(completion,sizeof(*completion));
    if(!device || !ql_dx12_native_pool_view(allocator,device->device,&pool) ||
        !ql_dx12_image_copy_pair(track_image(device,source),track_image(device,destination),device->device,&src,&dst,&extent,&layers))return E_INVALIDARG;
    VkFormat sf,df;ql_dx12_image_handle(source,device->device,&src,&sf);ql_dx12_image_handle(destination,device->device,&dst,&df);
    if(ql_dx12_image_aspect(source)!=ql_dx12_image_aspect(destination)){
        QLDX12_GRAPHICS_STEP step={0};step.work.kind=QLDX12_NC_IMAGE_COPY;step.image=src;step.depth_image=dst;step.image_copy_extent=extent;step.image_copy_layers=layers;step.image_copy_mips=ql_dx12_image_mip_levels(source);step.image_idle_layout=ql_dx12_vk_image_idle_layout(sf);step.image_destination_idle_layout=ql_dx12_vk_image_idle_layout(df);
        HRESULT status=native_cross_depth_copy(device,source,destination,&step,sf,df);if(FAILED(status))return status;
        return ql_dx12_queue_graphics_stream(device->queue_owner,device->family,pool,1,&step,plan,completion,attempted);
    }
    VkFormat format;if(!ql_dx12_image_handle(track_image(device,source),device->device,&src,&format))return E_INVALIDARG;return ql_dx12_queue_image_copy_aspect_mips(device->queue_owner,device->family,pool,src,dst,extent,layers,ql_dx12_image_mip_levels(source),ql_dx12_image_aspect(source),ql_dx12_vk_image_idle_layout(format),plan,completion,attempted);
}

static HRESULT device_native_draw_indexed_with_buffers(uintptr_t handle, uintptr_t allocator,
    uintptr_t pipeline_owner, uintptr_t target_owner, uintptr_t depth_owner, uintptr_t buffer_owner, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_INDEXED_WORK *indexed, const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device = (void *)handle;
    VkCommandPool pool = VK_NULL_HANDLE;
    VkPipeline pipeline = VK_NULL_HANDLE;
    VkImage image = VK_NULL_HANDLE;
    VkImageView view = VK_NULL_HANDLE;
    VkExtent2D extent = {0};
    VkImage depth_image = VK_NULL_HANDLE;
    VkImageView depth_view = VK_NULL_HANDLE;
    VkExtent2D depth_extent = {0};
    QLDX12_ATTACHMENT_RANGE depth_range = {0};
    HRESULT status;

    if (!state || !indexed || !constants || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    SecureZeroMemory(completion, sizeof(*completion));

    if (!device || !ql_dx12_native_pool_view(allocator, device->device, &pool)) {
        return E_INVALIDARG;
    }
    VkBuffer buffer=VK_NULL_HANDLE;
    if(indexed->reserved || indexed->reserved1 || (indexed->format!=57 && indexed->format!=42) ||
        !ql_dx12_buffer_index_handle(track_buffer(device,buffer_owner),device->device,indexed->offset,indexed->bytes,&buffer))return E_INVALIDARG;
    if(indexed->format==42 && !device->full_draw_index_uint32)return E_NOINTERFACE;
    status = ql_dx12_vk_graphics_pipeline_view(pipeline_owner, device->device, &pipeline);

    if (FAILED(status)) {
        return status;
    }
    QLDX12_ATTACHMENT_RANGE range;
    status = ql_dx12_vk_image_view_borrow(track_image_view(device,target_owner), device->device, &image, &view, &extent, &range);

    if (FAILED(status)) {
        return status;
    }
    if (depth_owner) {
        status=ql_dx12_vk_image_view_borrow(track_image_view(device,depth_owner),device->device,&depth_image,&depth_view,&depth_extent,&depth_range);
        if (FAILED(status)) return status;
        if (!(depth_range.barrier.aspectMask & VK_IMAGE_ASPECT_DEPTH_BIT) || depth_extent.width!=extent.width || depth_extent.height!=extent.height || depth_range.framebuffer_layers!=range.framebuffer_layers) return E_INVALIDARG;
    }
    return ql_dx12_queue_draw_indexed_native(device->queue_owner, device->family,
        pool, pipeline, image, view, extent, range, depth_image, depth_view, depth_range, state, buffer, indexed, constants, plan, completion, attempted);
}

uintptr_t ql_dx12_native_vertex_work(uintptr_t node,QLDX12_NC_VERTEX_WORK *work);
HRESULT ql_dx12_native_buffer_read_owner(uintptr_t adapter,uint64_t token,uintptr_t *owner);
/* Validate logical elements without imposing Vulkan's physical type limit.
 * A batch that needs segmentation routes every counter family through caches. */
static HRESULT native_ms_copy_views(struct device_context *device,uintptr_t source,uintptr_t destination,QLDX12_GRAPHICS_STEP *step,VkImageAspectFlags aspects){
 if(step->image_copy_samples<=1)return S_OK;
 const VkSampleCountFlags samples=aspects==VK_IMAGE_ASPECT_COLOR_BIT?device->framebuffer_samples:(aspects&VK_IMAGE_ASPECT_DEPTH_BIT?device->depth_samples:~0u)&(aspects&VK_IMAGE_ASPECT_STENCIL_BIT?device->stencil_samples:~0u);
 if(!device->sample_rate_shading || !(samples&step->image_copy_samples))return E_NOINTERFACE;
 VkFormat target=VK_FORMAT_UNDEFINED;
 if((aspects&VK_IMAGE_ASPECT_DEPTH_BIT) && step->image_copy_format!=VK_FORMAT_D16_UNORM){
  VkImage image;VkFormat format=VK_FORMAT_UNDEFINED;
  if(!device->maintenance8 || !(device->framebuffer_samples&step->image_copy_samples) || !ql_dx12_image_handle(source,device->device,&image,&format) ||
     (format!=VK_FORMAT_D24_UNORM_S8_UINT&&format!=VK_FORMAT_D32_SFLOAT&&format!=VK_FORMAT_D32_SFLOAT_S8_UINT) ||
     !ql_dx12_image_handle(destination,device->device,&image,&target) || target!=format ||
     !(ql_dx12_image_usage(source)&VK_IMAGE_USAGE_TRANSFER_SRC_BIT) || !(ql_dx12_image_usage(destination)&VK_IMAGE_USAGE_TRANSFER_DST_BIT))return E_NOINTERFACE;
  if(aspects&VK_IMAGE_ASPECT_STENCIL_BIT){HRESULT status=ql_dx12_image_copy_view_format(source,device->device,TRUE,VK_IMAGE_ASPECT_STENCIL_BIT,&target);if(FAILED(status))return status;status=ql_dx12_image_copy_view_format(destination,device->device,FALSE,VK_IMAGE_ASPECT_STENCIL_BIT,&target);if(FAILED(status))return status;}
  step->image_copy_view_format=format;step->depth_color_copy=TRUE;step->create_image_scratch=create_ms_depth_scratch;step->destroy_image_scratch=ql_dx12_image_destroy;return S_OK;
 }
 HRESULT status=ql_dx12_image_copy_view_format(source,device->device,TRUE,aspects,&step->image_copy_view_format);
 if(SUCCEEDED(status))status=ql_dx12_image_copy_view_format(destination,device->device,FALSE,aspects,&target);
 if(SUCCEEDED(status)&&target!=step->image_copy_view_format)status=E_NOINTERFACE;return status;
}
static HRESULT native_cross_depth_copy(struct device_context *device,uintptr_t source,uintptr_t destination,QLDX12_GRAPHICS_STEP *step,VkFormat sf,VkFormat df){
 const VkImageAspectFlags sa=ql_dx12_image_aspect(source),da=ql_dx12_image_aspect(destination);
 if(sa==da)return S_OK;
 if(!ql_dx12_vk_depth_color_copy_compatible(sf,df))return E_INVALIDARG;
 if(df==VK_FORMAT_D32_SFLOAT && !device->depth_range_unrestricted)return E_NOINTERFACE;
 step->image_copy_aspects=sa;step->image_copy_destination_aspects=da;
 step->image_copy_format=sf;step->image_copy_samples=ql_dx12_image_samples(source);
 if(step->image_copy_samples>1){
  if(!device->maintenance8)return E_NOINTERFACE;
  if(step->predicate_index){if(!device->sample_rate_shading || !(device->framebuffer_samples&step->image_copy_samples))return E_NOINTERFACE;step->depth_color_copy=TRUE;step->image_copy_view_format=(sf==VK_FORMAT_D16_UNORM||df==VK_FORMAT_D16_UNORM)?VK_FORMAT_R16_UINT:VK_FORMAT_R32_UINT;step->create_image_scratch=step->image_copy_view_format==VK_FORMAT_R16_UINT?create_ms_depth_scratch16:create_ms_depth_scratch;step->destroy_image_scratch=ql_dx12_image_destroy;}
 }
 step->predicate_group_limit=device->compute_group_count[0];step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;
 return S_OK;
}
static HRESULT native_query_layout(struct device_context *device,UINT count,QLDX12_GRAPHICS_STEP *steps){
 UINT *links=HeapAlloc(GetProcessHeap(),0,(SIZE_T)count*sizeof(*links));if(!links)return E_OUTOFMEMORY;
 UINT head=UINT32_MAX,active[6]={0};BOOL virtualize=FALSE;HRESULT status=E_INVALIDARG;
 for(UINT i=0;i<count;++i){QLDX12_GRAPHICS_STEP *s=&steps[i];const QLDX12_NC_QUERY_WORK *q=&s->work.query;UINT kind=s->work.kind;
  if(kind==QLDX12_NC_QUERY_BEGIN||kind==QLDX12_NC_QUERY_END){UINT k=q->heap_kind==0?0:q->heap_kind==2?1:2+q->data_kind-4;if(k>=6)goto done;
   UINT *link=&head;while(*link!=UINT32_MAX){const QLDX12_NC_QUERY_WORK *prior=&steps[*link].work.query;if(prior->owner==q->owner&&prior->index==q->index)break;link=&links[*link];}
   if(kind==QLDX12_NC_QUERY_BEGIN){if(*link!=UINT32_MAX)goto done;if(active[k]++)virtualize=TRUE;links[i]=head;head=i;}
   else{if(*link==UINT32_MAX||!active[k]||steps[*link].work.query.data_kind!=q->data_kind)goto done;UINT begin=*link;*link=links[begin];--active[k];}
   if(q->data_kind==1||s->query_cache)virtualize=TRUE;
  }else if(kind==QLDX12_NC_QUERY_RESOLVE){for(UINT at=head;at!=UINT32_MAX;at=links[at]){const QLDX12_NC_QUERY_WORK *live=&steps[at].work.query;if(live->owner==q->owner&&live->index>=q->index&&live->index-q->index<q->count)goto done;}}
  if(kind==QLDX12_NC_IMAGE_BLIT)for(UINT k=0;k<6;++k)if(active[k])virtualize=TRUE;
  if((s->predicate_index || s->packed_plane_staging) && s->image_copy_samples>1 && (kind==QLDX12_NC_IMAGE_COPY||kind==QLDX12_NC_IMAGE_REGION_COPY))for(UINT k=0;k<6;++k)if(active[k])virtualize=TRUE;
  if(active[1]&&((kind==QLDX12_NC_PREDICATE_SET&&s->predicate_source)||(s->predicate_index&&(kind==QLDX12_NC_BUFFER_COPY||kind==QLDX12_NC_BUFFER_UAV_CLEAR||kind==QLDX12_NC_TEXTURE_TRANSFER||kind==QLDX12_NC_IMAGE_COPY||kind==QLDX12_NC_IMAGE_REGION_COPY||kind==QLDX12_NC_IMAGE_RESOLVE))))virtualize=TRUE;
 }
 if(head!=UINT32_MAX)goto done;
 status=S_OK;if(!virtualize)goto done;
 for(UINT i=0;i<count;++i){QLDX12_GRAPHICS_STEP *s=&steps[i];const QLDX12_NC_QUERY_WORK *q=&s->work.query;
  if(s->work.kind<QLDX12_NC_QUERY_BEGIN||s->work.kind>QLDX12_NC_QUERY_RESOLVE||q->heap_kind==1)continue;
  status=ql_dx12_vk_query_enable_cache((uintptr_t)q->owner,device->device,(uintptr_t)device,create_storage_scratch);if(FAILED(status))goto done;
  if(!ql_dx12_vk_query_cache_view((uintptr_t)q->owner,device->device,&s->query_cache,&s->query_cache_address)){status=E_FAIL;goto done;}
  s->cbvs.scratch_context=(uintptr_t)device;s->cbvs.create_scratch=create_storage_scratch;
 }
 done:HeapFree(GetProcessHeap(),0,links);return status;
}

static HRESULT device_native_graphics_stream_with_buffers(uintptr_t handle,uintptr_t allocator,uint32_t count,const QLDX12_NC_GRAPHICS_WORK *work,uintptr_t adapter,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct device_context *device=(void*)handle;VkCommandPool pool=VK_NULL_HANDLE;HRESULT status=E_INVALIDARG;
    QLDX12_GRAPHICS_STEP *steps=NULL;
    if(!plan || !completion || !attempted)return E_INVALIDARG;
    *attempted=0;SecureZeroMemory(completion,sizeof(*completion));
    if(!device || !work || !count || (SIZE_T)count>SIZE_MAX/sizeof(*steps) || !ql_dx12_native_pool_view(allocator,device->device,&pool))return E_INVALIDARG;
    steps=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)count*sizeof(*steps));if(!steps)return E_OUTOFMEMORY;
    for(uint32_t i=0;i<count;++i) {
        QLDX12_GRAPHICS_STEP *step=&steps[i];step->work=work[i];status=E_INVALIDARG;
        if(work[i].predicate){for(UINT j=0;j<i;++j)if(work[j].kind==QLDX12_NC_PREDICATE_SET && work[j].buffer==work[i].predicate && work[j].copy.source){step->predicate_index=j+1;break;}if(!step->predicate_index)goto done;}
        if(work[i].kind==QLDX12_NC_PREDICATE_SET){
            if(work[i].predicate || work[i].reserved>1)goto done;
            if(work[i].copy.source){if(!device->conditional_rendering){status=E_NOINTERFACE;goto done;}if(!ql_dx12_buffer_predicate_handle(track_buffer(device,(uintptr_t)work[i].copy.source),device->device,work[i].copy.source_offset,&step->predicate_source))goto done;step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_predicate_scratch;}
            continue;
        }
        if(work[i].kind==QLDX12_NC_HISTORY_MARKER){if(work[i].predicate)goto done;if(!device->timestamp_bits||device->timestamp_bits>64){status=E_NOINTERFACE;goto done;}continue;}
        if(work[i].kind==QLDX12_NC_MEMORY_BARRIER)continue;
        if(work[i].kind==QLDX12_NC_IMAGE_RESOLVE){
            const QLDX12_NC_IMAGE_RESOLVE_WORK *r=&work[i].image_resolve;
            if(!ql_dx12_image_resolve_pair(track_image(device,(uintptr_t)r->source),track_image(device,(uintptr_t)r->destination),device->device,r->source_subresource,r->destination_subresource,&step->image,&step->depth_image,&step->extent))goto done;
            const UINT sm=ql_dx12_image_mip_levels((uintptr_t)r->source),dm=ql_dx12_image_mip_levels((uintptr_t)r->destination);
            if(step->predicate_index){VkFormat format;if(!ql_dx12_image_handle(track_image(device,(uintptr_t)r->source),device->device,&step->image,&format))goto done;step->image_copy_format=format;step->image_copy_samples=ql_dx12_image_samples((uintptr_t)r->source);step->predicate_group_limit=device->compute_group_count[0];step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;}
            step->image_resolve_region=(VkImageResolve){.srcSubresource={VK_IMAGE_ASPECT_COLOR_BIT,r->source_subresource%sm,r->source_subresource/sm,1},.dstSubresource={VK_IMAGE_ASPECT_COLOR_BIT,r->destination_subresource%dm,r->destination_subresource/dm,1},.extent={step->extent.width,step->extent.height,1}};continue;
        }
        if(work[i].kind==QLDX12_NC_IMAGE_BLIT){
            const QLDX12_NC_IMAGE_BLIT_WORK *work_blit=&work[i].image_blit;QLDX12_BLIT_INFO *blit=&step->blit;
            const uintptr_t source=(uintptr_t)work_blit->source,destination=(uintptr_t)work_blit->destination;
            if(!ql_dx12_image_subresource(source,work_blit->input.source_subresource,&blit->source_part)||!ql_dx12_image_subresource(destination,work_blit->input.destination_subresource,&blit->destination_part)||
                blit->source_part.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT||blit->destination_part.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT||ql_dx12_image_type(source)!=VK_IMAGE_TYPE_2D||ql_dx12_image_type(destination)!=VK_IMAGE_TYPE_2D||ql_dx12_image_samples(destination)!=1||
                !ql_dx12_image_handle(track_image(device,source),device->device,&blit->source,&blit->source_format)||!ql_dx12_image_handle(track_image(device,destination),device->device,&blit->destination,&blit->destination_format))goto done;
            if(!(ql_dx12_image_usage(source)&VK_IMAGE_USAGE_SAMPLED_BIT)||!(ql_dx12_image_usage(destination)&VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)){status=E_NOINTERFACE;goto done;}
            if(ql_dx12_vk_color_scalar(blit->source_format)!=3||ql_dx12_vk_color_scalar(blit->destination_format)!=3){status=E_NOINTERFACE;goto done;}
            VkExtent3D se=ql_dx12_image_full_extent(source),de=ql_dx12_image_full_extent(destination);
            blit->source_extent=(VkExtent2D){se.width>>blit->source_part.mipLevel?se.width>>blit->source_part.mipLevel:1,se.height>>blit->source_part.mipLevel?se.height>>blit->source_part.mipLevel:1};
            blit->destination_extent=(VkExtent2D){de.width>>blit->destination_part.mipLevel?de.width>>blit->destination_part.mipLevel:1,de.height>>blit->destination_part.mipLevel?de.height>>blit->destination_part.mipLevel:1};
            blit->source_opaque_alpha=ql_dx12_image_opaque_alpha(source);
            blit->source_samples=ql_dx12_image_samples(source);blit->source_idle=ql_dx12_vk_image_idle_layout(blit->source_format);blit->input=work_blit->input;
            PFN_vkGetPhysicalDeviceFormatProperties2 query=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceFormatProperties2");if(!query){status=E_NOINTERFACE;goto done;}
            VkFormatProperties2 properties={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};query(device->physical,blit->source_format,&properties);
            const VkFormatFeatureFlags features=ql_dx12_image_tiling(source)==VK_IMAGE_TILING_LINEAR?properties.formatProperties.linearTilingFeatures:properties.formatProperties.optimalTilingFeatures;
            const VkFormatFeatureFlags required=VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT|(blit->source_samples==1?VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT:0);
            if((features&required)!=required){status=E_NOINTERFACE;goto done;}continue;
        }
        if(work[i].kind==QLDX12_NC_IMAGE_REGION_COPY){
            const QLDX12_NC_IMAGE_REGION_WORK *c=&work[i].image_region;const QLDX12_NC_IMAGE_REGION_INPUT *r=&c->region;VkFormat sf,df;const UINT sm=ql_dx12_image_mip_levels((uintptr_t)c->source),dm=ql_dx12_image_mip_levels((uintptr_t)c->destination);VkImageSubresourceLayers source_part,destination_part;
            if(!ql_dx12_image_subresource((uintptr_t)c->source,r->source_subresource,&source_part)||!ql_dx12_image_subresource((uintptr_t)c->destination,r->destination_subresource,&destination_part)||!sm||!dm||r->box_present!=1||r->right<=r->left||r->bottom<=r->top||r->back<=r->front||!ql_dx12_image_handle(track_image(device,(uintptr_t)c->source),device->device,&step->image,&sf)||!ql_dx12_image_handle(track_image(device,(uintptr_t)c->destination),device->device,&step->depth_image,&df))goto done;
            const BOOL cross=source_part.aspectMask!=destination_part.aspectMask;
            if(cross){status=native_cross_depth_copy(device,(uintptr_t)c->source,(uintptr_t)c->destination,step,sf,df);if(FAILED(status))goto done;}
            if(!cross && source_part.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT&&sf!=df)goto done;
            step->image_destination_idle_layout=ql_dx12_vk_image_idle_layout(df);
            if(!cross && source_part.aspectMask==VK_IMAGE_ASPECT_COLOR_BIT && !ql_dx12_vk_color_copy_compatible(sf,df) && !ql_dx12_vk_reinterpret_copy_compatible(sf,df))goto done;
            const UINT sb=ql_dx12_vk_block_bytes(sf)?4:1,db=ql_dx12_vk_block_bytes(df)?4:1;
            if(sb!=db){
                VkExtent3D de=ql_dx12_image_full_extent((uintptr_t)c->destination);const UINT mip=destination_part.mipLevel;
                de=(VkExtent3D){de.width>>mip?de.width>>mip:1,de.height>>mip?de.height>>mip:1,de.depth>>mip?de.depth>>mip:1};
                step->image_copy_destination_extent=(VkExtent3D){((r->right-r->left+sb-1)/sb)*db,((r->bottom-r->top+sb-1)/sb)*db,r->back-r->front};
                if(step->image_copy_destination_extent.width>de.width-r->x)step->image_copy_destination_extent.width=de.width-r->x;
                if(step->image_copy_destination_extent.height>de.height-r->y)step->image_copy_destination_extent.height=de.height-r->y;
            }
            step->image_copy_aspects=ql_dx12_image_aspect((uintptr_t)c->source);step->image_idle_layout=ql_dx12_vk_image_idle_layout(sf);
            step->image_copy_format=sf;step->image_copy_samples=ql_dx12_image_samples((uintptr_t)c->source);
            step->packed_plane_staging=device->physical_device_type==VK_PHYSICAL_DEVICE_TYPE_CPU && !!(step->image_copy_aspects&VK_IMAGE_ASPECT_STENCIL_BIT);
            if(step->packed_plane_staging&&step->image_copy_samples==1){step->predicate_group_limit=1;step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;}
            if(!cross && (step->predicate_index || (step->packed_plane_staging&&step->image_copy_samples>1))){step->image_copy_format=sf;step->image_copy_samples=ql_dx12_image_samples((uintptr_t)c->source);status=native_ms_copy_views(device,(uintptr_t)c->source,(uintptr_t)c->destination,step,source_part.aspectMask);if(FAILED(status))goto done;step->predicate_group_limit=device->compute_group_count[0];step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;}
            const VkImageType st=ql_dx12_image_type((uintptr_t)c->source),dt=ql_dx12_image_type((uintptr_t)c->destination);
            if(st!=dt && (st==VK_IMAGE_TYPE_1D || dt==VK_IMAGE_TYPE_1D) && !device->maintenance5){status=E_NOINTERFACE;goto done;}
            step->image_region=(VkImageCopy){.srcSubresource=source_part,.dstSubresource=destination_part,.srcOffset={(int32_t)r->left,(int32_t)r->top,(int32_t)r->front},.dstOffset={(int32_t)r->x,(int32_t)r->y,(int32_t)r->z},.extent={r->right-r->left,r->bottom-r->top,r->back-r->front}};continue;
        }
        if(work[i].kind==QLDX12_NC_IMAGE_COPY){
            if(!ql_dx12_image_copy_pair(track_image(device,(uintptr_t)work[i].image_copy.source),track_image(device,(uintptr_t)work[i].image_copy.destination),device->device,&step->image,&step->depth_image,&step->image_copy_extent,&step->image_copy_layers))goto done;
            VkFormat format;if(!ql_dx12_image_handle(track_image(device,(uintptr_t)work[i].image_copy.source),device->device,&step->image,&format))goto done;step->image_copy_aspects=ql_dx12_image_aspect((uintptr_t)work[i].image_copy.source);step->image_idle_layout=ql_dx12_vk_image_idle_layout(format);step->image_copy_mips=ql_dx12_image_mip_levels((uintptr_t)work[i].image_copy.source);
            VkFormat destination_format;VkImage destination_image;
            if(!ql_dx12_image_handle(track_image(device,(uintptr_t)work[i].image_copy.destination),device->device,&destination_image,&destination_format))goto done;
            step->image_destination_idle_layout=ql_dx12_vk_image_idle_layout(destination_format);
            if(format!=destination_format)step->image_copy_destination_extent=ql_dx12_image_full_extent((uintptr_t)work[i].image_copy.destination);
            const BOOL cross=ql_dx12_image_aspect((uintptr_t)work[i].image_copy.source)!=ql_dx12_image_aspect((uintptr_t)work[i].image_copy.destination);
            if(cross){status=native_cross_depth_copy(device,(uintptr_t)work[i].image_copy.source,(uintptr_t)work[i].image_copy.destination,step,format,destination_format);if(FAILED(status))goto done;}
            if(!cross && step->predicate_index){step->packed_plane_staging=device->physical_device_type==VK_PHYSICAL_DEVICE_TYPE_CPU && !!(step->image_copy_aspects&VK_IMAGE_ASPECT_STENCIL_BIT);step->image_copy_format=format;step->image_copy_samples=ql_dx12_image_samples((uintptr_t)work[i].image_copy.source);status=native_ms_copy_views(device,(uintptr_t)work[i].image_copy.source,(uintptr_t)work[i].image_copy.destination,step,step->image_copy_aspects);if(FAILED(status))goto done;step->predicate_group_limit=device->compute_group_count[0];step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;}continue;
        }
        if(work[i].kind==QLDX12_NC_TEXTURE_TRANSFER){
            const QLDX12_NC_TEXTURE_TRANSFER_WORK *t=&work[i].texture;const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *f=&t->footprint;
            VkFormat format;VkImageSubresourceLayers part;const UINT mips=ql_dx12_image_mip_levels((uintptr_t)t->image),layers=ql_dx12_image_array_layers((uintptr_t)t->image),texel=ql_dx12_copy_element_bytes(f->format),block_width=ql_dx12_copy_block_width(f->format),block_height=ql_dx12_copy_block_height(f->format);
            const UINT samples=t->region>=2 && t->region<=6?1u<<(t->region-2):1;
            const UINT rows=f->height/block_height+(f->height%block_height!=0),columns=f->width/block_width+(f->width%block_width!=0);
            if(t->region>6||t->upload>1||!mips||!layers||!texel||!ql_dx12_image_subresource((uintptr_t)t->image,f->source_subresource,&part)||ql_dx12_image_samples((uintptr_t)t->image)!=samples||!ql_dx12_image_handle(track_image(device,(uintptr_t)t->image),device->device,&step->image,&format)||(part.aspectMask==VK_IMAGE_ASPECT_COLOR_BIT?(format!=ql_dx12_vk_image_request_format(f->format,QLDX12_NI_IMAGE_USAGE_RENDER_TARGET_TRANSFER) && !ql_dx12_vk_color_copy_compatible(format,ql_dx12_vk_image_request_format(f->format,QLDX12_NI_IMAGE_USAGE_RENDER_TARGET_TRANSFER))):!ql_dx12_depth_footprint_format(format,part.aspectMask,f->format)))goto done;
            step->image_copy_format=format;step->image_copy_aspects=ql_dx12_image_aspect((uintptr_t)t->image);step->image_idle_layout=ql_dx12_vk_image_idle_layout(format);
            step->texture_bytes=(uint64_t)f->slice_pitch*(f->depth-1)+(uint64_t)f->row_pitch*(rows-1)+(uint64_t)columns*texel*samples;
            if(!f->width||!f->height||!f->depth||f->reserved||f->offset%(ql_dx12_converted_texture(f->format)?4:texel)||!f->row_pitch||f->row_pitch%(t->region>=2?texel:256)||f->row_pitch<(uint64_t)columns*texel*samples||f->slice_pitch%f->row_pitch||f->slice_pitch/f->row_pitch<rows||(!t->region&&(f->destination_x||f->destination_y||f->destination_z||f->offset%512||f->slice_pitch!=(uint64_t)f->row_pitch*rows))||
                !(t->upload?ql_dx12_buffer_transfer_source(track_buffer(device,(uintptr_t)t->buffer),device->device,f->offset,step->texture_bytes,&step->buffer):ql_dx12_buffer_transfer_destination(track_buffer(device,(uintptr_t)t->buffer),device->device,f->offset,step->texture_bytes,&step->buffer)))goto done;
            if(samples>1 || step->predicate_index || ql_dx12_converted_texture(f->format) || (!t->upload && format==VK_FORMAT_D24_UNORM_S8_UINT && part.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT)){
                uint64_t *address=t->upload?&step->buffer_source_address:&step->buffer_destination_address;
                status=ql_dx12_buffer_predicated_span(track_buffer(device,(uintptr_t)t->buffer),device->device,f->offset,step->texture_bytes,address);if(FAILED(status))goto done;
                step->predicate_group_limit=device->compute_group_count[0];step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;
            }
            if(samples>1){
                if(!device->sample_rate_shading ||
                   (t->upload?!(device->framebuffer_samples&samples):(!device->fragment_stores || !(device->no_attachment_samples&samples)))){status=E_NOINTERFACE;goto done;}
                if(part.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT && (format==VK_FORMAT_D16_UNORM || format==VK_FORMAT_D32_SFLOAT)){
                    if(!device->maintenance8 || (t->upload && format==VK_FORMAT_D32_SFLOAT && !device->depth_range_unrestricted)){status=E_NOINTERFACE;goto done;}
                    step->depth_color_copy=TRUE;step->image_copy_view_format=format==VK_FORMAT_D16_UNORM?VK_FORMAT_R16_UINT:VK_FORMAT_R32_UINT;
                    step->create_image_scratch=format==VK_FORMAT_D16_UNORM?create_ms_depth_scratch16:create_ms_depth_scratch;step->destroy_image_scratch=ql_dx12_image_destroy;step->cbvs.scratch_context=(uintptr_t)device;
                }else{
                    if(part.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT){status=E_NOINTERFACE;goto done;}
                    status=ql_dx12_image_copy_uint_format((uintptr_t)t->image,device->device,!t->upload,&step->image_copy_view_format);if(FAILED(status))goto done;
                }
                step->image_copy_samples=samples;
            }
            step->texture_region=(VkBufferImageCopy){.bufferOffset=f->offset,.bufferRowLength=f->row_pitch/texel*block_width,.bufferImageHeight=f->slice_pitch/f->row_pitch*block_height,.imageSubresource=part,.imageOffset={(int32_t)f->destination_x,(int32_t)f->destination_y,(int32_t)f->destination_z},.imageExtent={f->width,f->height,f->depth}};
            continue;
        }
        if(work[i].kind==QLDX12_NC_ATTACHMENT_CLEAR){
            status=ql_dx12_vk_image_view_borrow(track_image_view(device,(uintptr_t)work[i].target),device->device,&step->image,&step->view,&step->extent,&step->range);
            if(FAILED(status))goto done;
            if(step->range.read_only_flags&128u){status=E_INVALIDARG;goto done;}
            continue;
        }
        if(work[i].kind==QLDX12_NC_BUFFER_COPY){
            const QLDX12_NC_BUFFER_COPY_WORK *copy=&work[i].copy;
            if(copy->reserved || !copy->bytes || (copy->destination_kind!=QLDX12_BUFFER_DEFAULT && copy->destination_kind!=QLDX12_BUFFER_READBACK) || !ql_dx12_buffer_transfer_source(track_buffer(device,(uintptr_t)copy->source),device->device,copy->source_offset,copy->bytes,&step->copy_source) || !ql_dx12_buffer_transfer_destination(track_buffer(device,(uintptr_t)copy->destination),device->device,copy->destination_offset,copy->bytes,&step->copy_destination))goto done;
            if(step->predicate_index){
                status=ql_dx12_buffer_predicated_span(track_buffer(device,(uintptr_t)copy->source),device->device,copy->source_offset,copy->bytes,&step->buffer_source_address);if(FAILED(status))goto done;
                status=ql_dx12_buffer_predicated_span(track_buffer(device,(uintptr_t)copy->destination),device->device,copy->destination_offset,copy->bytes,&step->buffer_destination_address);if(FAILED(status))goto done;
                step->predicate_group_limit=device->compute_group_count[0];step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;
            }
            continue;
        }
        if(work[i].kind==QLDX12_NC_COMPUTE_DISPATCH){
            const QLDX12_NC_INDIRECT_WORK *indirect=&work[i].indirect;const QLDX12_NC_DISPATCH_ARGUMENTS *args=&work[i].dispatch;
            if(!work[i].pipeline || args->x>device->compute_group_count[0] || args->y>device->compute_group_count[1] || args->z>device->compute_group_count[2]){status=E_NOINTERFACE;goto done;}
            if(indirect->buffer_token){
                if(indirect->reserved || indirect->reserved1 || indirect->stride<12 || indirect->stride%4 || indirect->offset%4 || indirect->bytes!=(uint64_t)indirect->count*indirect->stride || args->x || args->y || args->z || !ql_dx12_buffer_indirect_handle(track_buffer(device,(uintptr_t)indirect->buffer_token),device->device,indirect->offset,indirect->bytes,&step->indirect_buffer))goto done;
                if(indirect->count && (device->compute_group_count[0]<QLDX12_NC_DISPATCH_GROUP_LIMIT || device->compute_group_count[1]<QLDX12_NC_DISPATCH_GROUP_LIMIT || device->compute_group_count[2]<QLDX12_NC_DISPATCH_GROUP_LIMIT)){status=E_NOINTERFACE;goto done;}
            }else if(indirect->offset || indirect->bytes || indirect->count || indirect->stride || indirect->reserved || indirect->reserved1)goto done;
            status=ql_dx12_vk_compute_pipeline_view((uintptr_t)work[i].pipeline,device->device,&step->pipeline);if(FAILED(status))goto done;
            UINT words;status=ql_dx12_vk_compute_root_view((uintptr_t)work[i].pipeline,device->device,&step->root_layout,&words);if(FAILED(status))goto done;
            if(words>64 || work[i].root_constants.words!=words){status=E_INVALIDARG;goto done;}
            uintptr_t null_cbv=0;status=ql_dx12_vk_compute_null_cbv((uintptr_t)work[i].pipeline,device->device,&null_cbv);if(FAILED(status))goto done;
            status=ql_dx12_vk_compute_uniform_layout((uintptr_t)work[i].pipeline,device->device,&step->cbvs.uniform_layout,&step->cbvs.uniform_bindings);if(FAILED(status))goto done;
            status=ql_dx12_vk_compute_resources((uintptr_t)work[i].pipeline,device->device,step->cbvs.descriptor_counts,&step->cbvs.bounds_layout,&step->cbvs.bounds_mask);if(FAILED(status))goto done;
            status=ql_dx12_vk_compute_storage_image_count((uintptr_t)work[i].pipeline,device->device,&step->cbvs.storage_image_count);if(FAILED(status))goto done;status=ql_dx12_vk_compute_texel_count((uintptr_t)work[i].pipeline,device->device,&step->cbvs.texel_count);if(FAILED(status))goto done;status=ql_dx12_vk_compute_storage_texel_count((uintptr_t)work[i].pipeline,device->device,&step->cbvs.storage_texel_count);if(FAILED(status))goto done;status=ql_dx12_vk_compute_counters((uintptr_t)work[i].pipeline,device->device,&step->cbvs.counter_bindings);if(FAILED(status))goto done;
            status=ql_dx12_vk_compute_descriptor_arrays((uintptr_t)work[i].pipeline,device->device,step->cbvs.array_counts);if(FAILED(status))goto done;
        status=ql_dx12_vk_compute_descriptor_windows((uintptr_t)work[i].pipeline,device->device,step->cbvs.windows);if(FAILED(status))goto done;
            status=prepare_cbvs(device,adapter,null_cbv,&step->work.root_constants,&step->cbvs);if(FAILED(status))goto done;continue;
        }
        if(work[i].kind==QLDX12_NC_IMAGE_UAV_CLEAR){
            if(work[i].image_clear.reserved || work[i].image_clear.float_clear>1)goto done;
            status=ql_dx12_vk_image_view_borrow(track_image_view(device,(uintptr_t)work[i].image_clear.owner),device->device,&step->image,&step->view,&step->extent,&step->range);
            if(FAILED(status))goto done;
            if(step->range.barrier.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT || step->range.read_only_flags!=0) {status=E_INVALIDARG;goto done;}
            continue;
        }
        if(work[i].kind==QLDX12_NC_BUFFER_UAV_CLEAR) {
            const QLDX12_NC_BUFFER_FILL_WORK *fill=&work[i].fill;
            if((fill->reserved!=0 && fill->reserved!=1 && fill->reserved!=2 && fill->reserved!=8 && fill->reserved!=16) || (fill->reserved && (fill->offset%fill->reserved || fill->bytes%fill->reserved)) || !fill->bytes || (!fill->reserved && ((fill->offset&3) || (fill->bytes&3))) ||
                !ql_dx12_buffer_transfer_destination(track_buffer(device,(uintptr_t)fill->buffer),device->device,fill->offset,fill->bytes,&step->fill_destination))goto done;
            if(step->predicate_index || fill->reserved){status=ql_dx12_buffer_predicated_span(track_buffer(device,(uintptr_t)fill->buffer),device->device,fill->offset,fill->bytes,&step->buffer_destination_address);if(FAILED(status))goto done;step->predicate_group_limit=device->compute_group_count[0];}
            continue;
        }
        if(work[i].kind>=QLDX12_NC_QUERY_TIMESTAMP && work[i].kind<=QLDX12_NC_QUERY_RESOLVE) {
            const QLDX12_NC_QUERY_WORK *q=&work[i].query;
            if(work[i].pipeline || work[i].target || work[i].depth_target || work[i].buffer || work[i].reserved ||
                work[i].target_count || work[i].target_reserved || work[i].vertex_head || work[i].vertex_count || work[i].vertex_reserved ||
                work[i].topology || work[i].topology_reserved || work[i].indirect.buffer_token || work[i].indirect.offset || work[i].indirect.bytes || work[i].indirect.count || work[i].indirect.stride || work[i].indirect.reserved || work[i].indirect.reserved1 || q->reserved || q->heap_kind>3 || !q->heap_count ||
                q->index>=q->heap_count || !q->count || q->count>q->heap_count-q->index ||
                (q->heap_kind==3?(q->data_kind<4 || q->data_kind>7 || q->data_kind-4>=device->stream_count):q->heap_kind==0?q->data_kind>1:q->data_kind!=(q->heap_kind==1?2u:3u)))goto done;
            if((q->heap_kind==0&&!device->occlusion_precise) ||
                (q->heap_kind==1&&(!device->timestamp_bits||device->timestamp_bits>64)) ||
                (q->heap_kind==2&&!device->pipeline_statistics) || (q->heap_kind==3&&!device->stream_queries)){status=E_NOINTERFACE;goto done;}
            step->query_pool=ql_dx12_vk_query_pool((uintptr_t)q->owner,device->device,q->heap_kind,q->heap_count);
            if(!step->query_pool)goto done;
            step->query_owner=(uintptr_t)q->owner;
            if(q->heap_kind!=1 && ql_dx12_vk_query_cache_view((uintptr_t)q->owner,device->device,&step->query_cache,&step->query_cache_address)){step->cbvs.scratch_context=(uintptr_t)device;step->cbvs.create_scratch=create_storage_scratch;}
            if(work[i].kind==QLDX12_NC_QUERY_RESOLVE) {
                if((q->offset&7) || q->bytes!=(uint64_t)q->count*(q->heap_kind==2?88u:q->heap_kind==3?16u:8u) ||
                    !ql_dx12_buffer_transfer_destination(track_buffer(device,(uintptr_t)q->buffer),device->device,q->offset,q->bytes,&step->query_destination))goto done;
                /* Valid producers may be in an earlier command list. Vulkan
                 * availability and the application's queue/fence ordering own
                 * this dependency; it is not a same-recording restriction. */
            } else if(q->count!=1 || q->buffer || q->offset || q->bytes ||
                ((work[i].kind==QLDX12_NC_QUERY_TIMESTAMP)!=(q->heap_kind==1)))goto done;
            continue;
        }
        if(work[i].reserved || (work[i].kind>1 && work[i].kind!=QLDX12_NC_INDIRECT_DRAW && work[i].kind!=QLDX12_NC_INDIRECT_INDEXED_DRAW) || !work[i].pipeline || work[i].target_reserved || work[i].target_count>8 || (!work[i].target_count && work[i].target))goto done;
        for(uint32_t j=0;j<7;++j)if(j+1>=work[i].target_count && work[i].targets_tail[j])goto done;
        step->rasterizer_discard=ql_dx12_vk_graphics_rasterizer_discard((uintptr_t)work[i].pipeline);
        const QLDX12_NC_RASTER_ARRAYS *raster=&work[i].raster;
        if(raster->enabled>1 || raster->reserved || raster->viewport_count>16 || raster->scissor_count>16){status=E_INVALIDARG;goto done;}
        if(raster->enabled && !step->rasterizer_discard){
            const UINT count=raster->viewport_count>raster->scissor_count?raster->viewport_count:raster->scissor_count;
            if(count>device->viewport_count_limit || (count>1 && !device->multi_viewport)){status=E_NOINTERFACE;goto done;}
            for(UINT v=0;v<raster->viewport_count;++v){
                const QLDX12_NC_DIRECT_STATE *state=&raster->states[v];
                if(state->viewport_width==0 || state->viewport_height==0)continue;
                if(state->viewport_width>device->viewport_dimensions[0] || state->viewport_height>device->viewport_dimensions[1] ||
                    state->viewport_x<device->viewport_bounds[0] || state->viewport_y<device->viewport_bounds[0] ||
                    (double)state->viewport_x+state->viewport_width>device->viewport_bounds[1] ||
                    (double)state->viewport_y+state->viewport_height>device->viewport_bounds[1]){status=E_NOINTERFACE;goto done;}
            }
        }
        const UINT capture_mask=work[i].so_mask&ql_dx12_vk_graphics_capture_mask((uintptr_t)work[i].pipeline);
        status=ql_dx12_vk_graphics_capture_view((uintptr_t)work[i].pipeline,device->device,capture_mask,&step->pipeline);if(FAILED(status))goto done;
        const UINT topology=work[i].topology?work[i].topology:4;
        if(work[i].topology_reserved){status=E_INVALIDARG;goto done;}
        status=ql_dx12_vk_graphics_topology((uintptr_t)work[i].pipeline,device->device,topology,&step->topology);if(FAILED(status))goto done;

        uint32_t root_words;
        status=ql_dx12_vk_graphics_root_view((uintptr_t)work[i].pipeline,device->device,&step->root_layout,&root_words);if(FAILED(status))goto done;
        status=ql_dx12_vk_graphics_static_sampler_set((uintptr_t)work[i].pipeline,device->device,&step->static_sampler_set);if(FAILED(status))goto done;
        if(root_words>64 || work[i].root_constants.words!=root_words){status=E_INVALIDARG;goto done;}
        uintptr_t null_cbv=0;status=ql_dx12_vk_graphics_null_cbv((uintptr_t)work[i].pipeline,device->device,&null_cbv);if(FAILED(status))goto done;
        status=ql_dx12_vk_graphics_uniform_layout((uintptr_t)work[i].pipeline,device->device,&step->cbvs.uniform_layout,&step->cbvs.uniform_bindings);if(FAILED(status))goto done;
        status=ql_dx12_vk_graphics_descriptor_counts((uintptr_t)work[i].pipeline,device->device,step->cbvs.descriptor_counts);if(FAILED(status))goto done;status=ql_dx12_vk_graphics_storage_image_count((uintptr_t)work[i].pipeline,device->device,&step->cbvs.storage_image_count);if(FAILED(status))goto done;status=ql_dx12_vk_graphics_texel_count((uintptr_t)work[i].pipeline,device->device,&step->cbvs.texel_count);if(FAILED(status))goto done;status=ql_dx12_vk_graphics_storage_texel_count((uintptr_t)work[i].pipeline,device->device,&step->cbvs.storage_texel_count);if(FAILED(status))goto done;status=ql_dx12_vk_graphics_counters((uintptr_t)work[i].pipeline,device->device,&step->cbvs.counter_bindings);if(FAILED(status))goto done;
        status=ql_dx12_vk_graphics_descriptor_arrays((uintptr_t)work[i].pipeline,device->device,step->cbvs.array_counts);if(FAILED(status))goto done;
        status=ql_dx12_vk_graphics_descriptor_windows((uintptr_t)work[i].pipeline,device->device,step->cbvs.windows);if(FAILED(status))goto done;
        status=ql_dx12_vk_graphics_bounds((uintptr_t)work[i].pipeline,device->device,&step->cbvs.bounds_layout,&step->cbvs.bounds_mask);if(FAILED(status))goto done;
        status=prepare_cbvs(device,adapter,null_cbv,&step->work.root_constants,&step->cbvs);if(FAILED(status))goto done;
        uint32_t target_count,samples,view_samples;VkFormat formats[8],depth_format,view_format;
        status=ql_dx12_vk_graphics_attachments((uintptr_t)work[i].pipeline,device->device,&target_count,formats,&depth_format,&samples);if(FAILED(status))goto done;
        if(target_count!=work[i].target_count){status=E_INVALIDARG;goto done;}
        VkImage images[9]={0};QLDX12_ATTACHMENT_RANGE ranges[9]={0};BOOL any_attachment=FALSE;
        step->extent=(VkExtent2D){1,1};step->range.framebuffer_layers=1;
        for(uint32_t j=0;j<target_count;++j){
            const uintptr_t view_owner=(uintptr_t)(j?work[i].targets_tail[j-1]:work[i].target);
            if(!view_owner){if(formats[j]!=VK_FORMAT_UNDEFINED && !device->unused_attachments){status=E_NOINTERFACE;goto done;}continue;}
            VkExtent2D extent;VkImage *image=j?&step->extra_images[j-1]:&step->image;VkImageView *view=j?&step->extra_views[j-1]:&step->view;
            QLDX12_ATTACHMENT_RANGE *range=j?&step->extra_ranges[j-1]:&step->range;
            status=ql_dx12_vk_image_view_borrow(track_image_view(device,view_owner),device->device,image,view,&extent,range);if(FAILED(status))goto done;
            if(any_attachment && (extent.width!=step->extent.width || extent.height!=step->extent.height || range->framebuffer_layers!=step->range.framebuffer_layers)){status=E_INVALIDARG;goto done;}
            step->extent=extent;step->range.framebuffer_layers=range->framebuffer_layers;any_attachment=TRUE;images[j]=*image;ranges[j]=*range;
            status=ql_dx12_vk_image_view_format(view_owner,device->device,&view_format,&view_samples);if(FAILED(status))goto done;
            if(ql_dx12_vk_graphics_requires_blend((uintptr_t)work[i].pipeline,j) && !range->blendable){status=DXGI_ERROR_UNSUPPORTED;goto done;}
            if(view_format!=formats[j] || view_samples!=samples || range->barrier.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT){status=E_INVALIDARG;goto done;}
        }
        if(work[i].depth_target){
            VkExtent2D extent;
            status=ql_dx12_vk_image_view_borrow(track_image_view(device,(uintptr_t)work[i].depth_target),device->device,&step->depth_image,&step->depth_view,&extent,&step->depth_range);if(FAILED(status))goto done;
            if(!(step->depth_range.barrier.aspectMask&VK_IMAGE_ASPECT_DEPTH_BIT) || (any_attachment && (extent.width!=step->extent.width || extent.height!=step->extent.height || step->depth_range.framebuffer_layers!=step->range.framebuffer_layers))){status=E_INVALIDARG;goto done;}
            step->extent=extent;step->range.framebuffer_layers=step->depth_range.framebuffer_layers;any_attachment=TRUE;
            status=ql_dx12_vk_image_view_format((uintptr_t)work[i].depth_target,device->device,&view_format,&view_samples);if(FAILED(status))goto done;
            if(view_format!=depth_format || view_samples!=samples){status=E_INVALIDARG;goto done;}
            images[target_count]=step->depth_image;ranges[target_count]=step->depth_range;
        }else if(depth_format!=VK_FORMAT_UNDEFINED && !device->unused_attachments){status=E_NOINTERFACE;goto done;}
        if(!any_attachment && !step->rasterizer_discard){
            if(!(device->no_attachment_samples&samples)){status=E_NOINTERFACE;goto done;}
            status=ql_dx12_attachmentless_extent(&work[i],device->framebuffer_limit,&step->extent);if(FAILED(status))goto done;
            step->range.framebuffer_layers=device->framebuffer_layers<2048?device->framebuffer_layers:2048;
        }
        status=ql_dx12_graphics_read_only_attachment(step);if(FAILED(status))goto done;
        for(UINT descriptor=0;descriptor<step->cbvs.uniform_count;++descriptor){
            const QLDX12_UNIFORM_STEP *sample=&QLDX12_UNIFORM_STEPS(&step->cbvs)[descriptor];if((sample->kind!=1&&sample->kind!=5) || !sample->image)continue;
            for(UINT attachment=0;attachment<target_count+(step->depth_view!=VK_NULL_HANDLE);++attachment)if(sample->image==images[attachment] && !(sample->kind==1 && attachment==target_count && sample->shader_layout==VK_IMAGE_LAYOUT_GENERAL)){const VkImageSubresourceRange a=sample->range,b=ranges[attachment].barrier;if((a.aspectMask&b.aspectMask) && (uint64_t)a.baseMipLevel+a.levelCount>b.baseMipLevel && (uint64_t)b.baseMipLevel+b.levelCount>a.baseMipLevel && (uint64_t)a.baseArrayLayer+a.layerCount>b.baseArrayLayer && (uint64_t)b.baseArrayLayer+b.layerCount>a.baseArrayLayer){status=E_INVALIDARG;goto done;}}
        }
        for(uint32_t j=0;j<target_count;++j)for(uint32_t k=j+1;k<target_count+(step->depth_view!=VK_NULL_HANDLE);++k) {
            const VkImageSubresourceRange a=ranges[j].barrier,b=ranges[k].barrier;
            if(images[j]==images[k] && (a.aspectMask&b.aspectMask) &&
                (uint64_t)a.baseMipLevel+a.levelCount>b.baseMipLevel && (uint64_t)b.baseMipLevel+b.levelCount>a.baseMipLevel &&
                (uint64_t)a.baseArrayLayer+a.layerCount>b.baseArrayLayer && (uint64_t)b.baseArrayLayer+b.layerCount>a.baseArrayLayer){status=E_INVALIDARG;goto done;}
        }
        UINT so_expected=0;status=ql_dx12_vk_graphics_stream_output((uintptr_t)work[i].pipeline,device->device,&so_expected);if(FAILED(status))goto done;
        const UINT captured=work[i].so_mask&so_expected;
        if(work[i].so_reserved || work[i].so_mask&~15u){status=E_NOINTERFACE;goto done;}
        if(captured && !device->transform_feedback){status=E_NOINTERFACE;goto done;}
        for(UINT slot=0;slot<4;++slot)if(captured&(1u<<slot)){
            const QLDX12_NC_STREAM_OUTPUT_WORK *so=&work[i].stream_output[slot];uintptr_t data=0,counter=0;
            if(so->offset%4 || so->counter_offset%4 || !so->bytes || so->bytes>device->so_size_limit){status=E_INVALIDARG;goto done;}
            status=ql_dx12_native_buffer_read_owner(adapter,so->buffer_token,&data);if(FAILED(status))goto done;
            status=ql_dx12_native_buffer_read_owner(adapter,so->counter_token,&counter);if(FAILED(status))goto done;
            if(!ql_dx12_buffer_stream_output_handle(track_buffer(device,data),device->device,so->offset,so->bytes,FALSE,&step->so_buffers[slot]) || !ql_dx12_buffer_stream_output_handle(track_buffer(device,counter),device->device,so->counter_offset,4,TRUE,&step->so_counters[slot])){status=E_INVALIDARG;goto done;}
            step->so_mask|=1u<<slot;step->so_offsets[slot]=so->offset;step->so_sizes[slot]=so->bytes;step->so_counter_offsets[slot]=so->counter_offset;
        }
        QLDX12_GRAPHICS_VERTEX_INPUTS inputs;
        status=ql_dx12_vk_graphics_pipeline_vertex_inputs((uintptr_t)work[i].pipeline,device->device,&inputs);if(FAILED(status))goto done;
        if(work[i].vertex_reserved || work[i].vertex_count>32 || ((work[i].vertex_count==0)!=(work[i].vertex_head==0))){status=E_INVALIDARG;goto done;}
        uintptr_t cursor=(uintptr_t)work[i].vertex_head;uint32_t mask=0;
        for(uint32_t v=0;v<work[i].vertex_count;++v) {
            QLDX12_NC_VERTEX_WORK view={0};uintptr_t backing;if(!cursor){status=E_INVALIDARG;goto done;}
            cursor=ql_dx12_native_vertex_work(cursor,&view);
            if(view.slot>=32 || mask&(1u<<view.slot) || !(inputs.bindings&(1u<<view.slot))){status=E_INVALIDARG;goto done;}
            if(!view.buffer_token) {
                // The actual device enables nullDescriptor. No backing, owner
                // lookup or buffer memory dependency is valid for a null slot.
                if(view.offset || view.bytes || view.stride){status=E_INVALIDARG;goto done;}
                step->vertex_slots[v]=view.slot;mask|=1u<<view.slot;continue;
            }
            if(!view.bytes){status=E_INVALIDARG;goto done;}
            if(!inputs.alignment[view.slot] || view.offset%inputs.alignment[view.slot] || view.stride%inputs.alignment[view.slot] || view.stride>device->vertex_stride_limit || (view.stride && view.stride<inputs.bytes[view.slot])){status=E_NOINTERFACE;goto done;}
            /* This actual device enables robustBufferAccess2. The exact
             * VkCmdBindVertexBuffers2 range bounds GPU index/instance fetches;
             * no CPU index inspection, guessed maximum, or allocation padding. */
            status=ql_dx12_native_buffer_read_owner(adapter,view.buffer_token,&backing);if(FAILED(status))goto done;
            if(!ql_dx12_buffer_vertex_handle(track_buffer(device,backing),device->device,view.offset,view.bytes,&step->vertex_buffers[v])){status=E_INVALIDARG;goto done;}
            step->vertex_slots[v]=view.slot;step->vertex_offsets[v]=view.offset;step->vertex_sizes[v]=view.bytes;step->vertex_strides[v]=view.stride;mask|=1u<<view.slot;
        }
        if(cursor || mask!=inputs.bindings){status=E_INVALIDARG;goto done;}
        if(work[i].kind==1 || work[i].kind==QLDX12_NC_INDIRECT_INDEXED_DRAW) {
            const QLDX12_NC_INDEXED_WORK *indexed=&work[i].indexed;
            if(indexed->reserved || indexed->reserved1 || (indexed->format!=57 && indexed->format!=42) || !indexed->bytes ||
                indexed->offset%(indexed->format==57?2:4) || ((uint64_t)indexed->first_index+indexed->count)*(indexed->format==57?2:4)>indexed->bytes ||
                !ql_dx12_buffer_index_handle(track_buffer(device,(uintptr_t)work[i].buffer),device->device,indexed->offset,indexed->bytes,&step->buffer)){status=E_INVALIDARG;goto done;}
            if(indexed->format==42 && !device->full_draw_index_uint32){status=E_NOINTERFACE;goto done;}
        }
        if(work[i].kind==QLDX12_NC_INDIRECT_DRAW || work[i].kind==QLDX12_NC_INDIRECT_INDEXED_DRAW) {
            const QLDX12_NC_INDIRECT_WORK *indirect=&work[i].indirect;
            if(indirect->reserved || indirect->reserved1 || indirect->stride<(work[i].kind==QLDX12_NC_INDIRECT_INDEXED_DRAW?20u:16u) || indirect->stride%4 || indirect->offset%4 ||
                indirect->bytes!=(uint64_t)indirect->count*indirect->stride || work[i].arguments.vertices || work[i].arguments.instances || work[i].arguments.first_vertex || work[i].arguments.first_instance ||
                !ql_dx12_buffer_indirect_handle(track_buffer(device,(uintptr_t)indirect->buffer_token),device->device,indirect->offset,indirect->bytes,&step->indirect_buffer)){status=E_INVALIDARG;goto done;}
            if(indirect->count && (!device->indirect_first_instance || !device->indirect_limit)){status=E_NOINTERFACE;goto done;}
            if(work[i].kind==QLDX12_NC_INDIRECT_INDEXED_DRAW && indirect->count && !device->maintenance5){status=E_NOINTERFACE;goto done;}
            if(work[i].kind==QLDX12_NC_INDIRECT_INDEXED_DRAW && (work[i].indexed.count || work[i].indexed.instances || work[i].indexed.first_index || work[i].indexed.base_vertex || work[i].indexed.first_instance)){status=E_INVALIDARG;goto done;}
            step->indirect_limit=device->multi_draw_indirect?device->indirect_limit:1;
        } else if(work[i].kind!=1 && work[i].buffer){status=E_INVALIDARG;goto done;}
    }
    status=native_query_layout(device,count,steps);if(FAILED(status))goto done;
    status=ql_dx12_queue_graphics_stream(device->queue_owner,device->family,pool,count,steps,plan,completion,attempted);
done:
    for(UINT i=0;i<count;++i)HeapFree(GetProcessHeap(),0,steps[i].cbvs.array_uniforms);
    HeapFree(GetProcessHeap(),0,steps);return status;
}

/* Immutable selected-device property: default Vulkan locations implement the
 * D3D standard pattern only when the physical device guarantees that pattern. */
uint32_t ql_dx12_device_standard_sample_locations(uintptr_t handle)
{
    const struct device_context *device=(const void*)handle;
    return device && device->standard_sample_locations ? 1 : 0;
}

HRESULT ql_dx12_device_format_features_query(uintptr_t handle, uint32_t format,
    uint32_t color_target, uint32_t linear, uint32_t *output)
{
    struct device_context *device = (void *)handle;
    if (!device || !output || !device->get_instance) return E_INVALIDARG;
    if(format==65 && !device->maintenance5){*output=0;return S_OK;}
    VkFormat vertex = ql_dx12_vk_vertex_format(format);
    VkFormat color = color_target ? ql_dx12_vk_color_format(format) : VK_FORMAT_UNDEFINED;
    VkFormat value = color_target ? color : vertex;
    VkFormat texel=ql_dx12_buffer_srv_format(format);
    VkFormat sampled=ql_dx12_converted_texture(format) && !ql_dx12_color_typeless(format)?ql_dx12_vk_image_format(format):ql_dx12_vk_color_format(format);
    if((ql_dx12_bgrx(format)||ql_dx12_converted_texture(format)) && !device->border_color_swizzle)sampled=VK_FORMAT_UNDEFINED;
    if(format==21 || format==22)sampled=VK_FORMAT_D32_SFLOAT_S8_UINT;
    if(format==46 || format==47)sampled=VK_FORMAT_D24_UNORM_S8_UINT;
    UINT sampled_scalar=(format==21 || format==46)?3:(format==22 || format==47)?1:ql_dx12_vk_color_scalar(sampled);
    if(sampled==VK_FORMAT_UNDEFINED && device->texture_compression_bc && ql_dx12_block_bytes(format) && !ql_dx12_block_typeless(format))sampled=ql_dx12_vk_image_format(format);
    if(!sampled_scalar && sampled!=VK_FORMAT_UNDEFINED)sampled_scalar=ql_dx12_vk_color_scalar(sampled);
    if (value == VK_FORMAT_UNDEFINED && sampled==VK_FORMAT_UNDEFINED && texel==VK_FORMAT_UNDEFINED) {*output=0;return S_OK;}
    PFN_vkGetPhysicalDeviceFormatProperties2 get = (PFN_vkGetPhysicalDeviceFormatProperties2)
        (uintptr_t)device->get_instance(device->instance, "vkGetPhysicalDeviceFormatProperties2");
    if (!get) return E_NOINTERFACE;
    VkFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};
    if(value!=VK_FORMAT_UNDEFINED)get(device->physical, value, &props);
    VkFormatFeatureFlags tiling = linear ? props.formatProperties.linearTilingFeatures :
        props.formatProperties.optimalTilingFeatures;
    uint32_t flags = 0;
    if (vertex == value && (props.formatProperties.bufferFeatures & VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT))
        flags |= QLDX12_FORMAT_VERTEX;
    if (color == value && (tiling & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT))
        flags |= QLDX12_FORMAT_BLEND;
    if(sampled!=VK_FORMAT_UNDEFINED){
        VkFormatProperties2 sample_props={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};get(device->physical,sampled,&sample_props);
        const VkFormatFeatureFlags features=sample_props.formatProperties.optimalTilingFeatures;
        const VkFormatFeatureFlags filtered=VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT|VK_FORMAT_FEATURE_SAMPLED_IMAGE_FILTER_LINEAR_BIT;
        if(sampled_scalar==3 && (features&filtered)==filtered)flags|=QLDX12_FORMAT_SAMPLED;
        if(device->gather_extended && (features&VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT))flags|=QLDX12_FORMAT_GATHER;
    }
    if(texel!=VK_FORMAT_UNDEFINED){
        VkFormatProperties2 buffer_props={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};get(device->physical,texel,&buffer_props);
        if(buffer_props.formatProperties.bufferFeatures&VK_FORMAT_FEATURE_UNIFORM_TEXEL_BUFFER_BIT)flags|=QLDX12_FORMAT_BUFFER;
    }
    /* A format-wide UAV bit covers every implemented legal resource class.
     * Alpha-only and BGRA formats have no legal typed-buffer UAV role. */
    const VkFormat storage_image=ql_dx12_storage_image_format(format);
    if(storage_image!=VK_FORMAT_UNDEFINED){
        VkFormatProperties3 extended={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_3};
        VkFormatProperties2 access={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2,.pNext=&extended};
        get(device->physical,storage_image,&access);
        const VkFormatFeatureFlags2 image=linear?extended.linearTilingFeatures:extended.optimalTilingFeatures;
        BOOL write=device->storage_write_without_format && (image&VK_FORMAT_FEATURE_2_STORAGE_IMAGE_BIT) && (image&VK_FORMAT_FEATURE_2_STORAGE_WRITE_WITHOUT_FORMAT_BIT);
        BOOL read=device->storage_read_without_format && (image&VK_FORMAT_FEATURE_2_STORAGE_READ_WITHOUT_FORMAT_BIT);
        const VkFormat storage_buffer=ql_dx12_buffer_uav_format(format);
        if(storage_buffer!=VK_FORMAT_UNDEFINED){
            VkFormatProperties3 buffer={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_3};
            access.pNext=&buffer;get(device->physical,storage_buffer,&access);
            write=write && (buffer.bufferFeatures&VK_FORMAT_FEATURE_2_STORAGE_TEXEL_BUFFER_BIT) && (buffer.bufferFeatures&VK_FORMAT_FEATURE_2_STORAGE_WRITE_WITHOUT_FORMAT_BIT);
            read=read && (buffer.bufferFeatures&VK_FORMAT_FEATURE_2_STORAGE_READ_WITHOUT_FORMAT_BIT);
        }
        if(write)flags|=QLDX12_FORMAT_UAV_WRITE;
        if(write && read)flags|=QLDX12_FORMAT_UAV_READ;
    }
    *output = flags;
    return S_OK;
}

/* Real immutable sampler owners. Heap child claims retain this exact selected
 * device through all construction/rollback/destruction. Independent heap cleanup
 * may overlap another create, so quota reservations are atomic. */
struct native_sampler_owner {
    struct device_context *context;
    VkSampler sampler;
    PFN_vkDestroySampler destroy;
    BOOL custom;
};
static FLOAT sampler_float(uint32_t bits) { FLOAT value; CopyMemory(&value,&bits,sizeof(value));return value; }
static BOOL sampler_finite(FLOAT value) { uint32_t bits;CopyMemory(&bits,&value,sizeof(bits));return (bits&0x7f800000u)!=0x7f800000u; }
void ql_dx12_sampler_destroy(uintptr_t handle)
{
    struct native_sampler_owner *owner=(void*)handle;
    if(!owner)return;
    owner->destroy(owner->context->device,owner->sampler,NULL);
    InterlockedDecrement(&owner->context->sampler_count);
    if(owner->custom)InterlockedDecrement(&owner->context->custom_sampler_count);
    HeapFree(GetProcessHeap(),0,owner);
}
static HRESULT native_sampler_view(uintptr_t handle,VkDevice device,VkSampler *output){
    const struct native_sampler_owner *owner=(const void*)handle;
    if(!owner || owner->context->device!=device || !output)return E_INVALIDARG;
    *output=owner->sampler;return S_OK;
}
HRESULT ql_dx12_native_layout_static_sampler_bank(uintptr_t layout,UINT count,const uintptr_t *owners,const UINT *stages,const uint64_t *metadata)
{
    VkDevice device=ql_dx12_vk_layout_device(layout);
    if(!device || !count || count>QLDX12_STATIC_SAMPLER_BANK_CAPACITY || !owners || !stages || !metadata)return E_INVALIDARG;
    const VkShaderStageFlags flags[5]={VK_SHADER_STAGE_VERTEX_BIT,VK_SHADER_STAGE_FRAGMENT_BIT,VK_SHADER_STAGE_GEOMETRY_BIT,VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
    VkSampler samplers[QLDX12_STATIC_SAMPLER_BANK_CAPACITY];VkShaderStageFlags visibility[QLDX12_STATIC_SAMPLER_BANK_CAPACITY]={0};
    for(UINT i=0;i<count;++i){
        if(!stages[i] || (stages[i]&~31u))return E_INVALIDARG;
        HRESULT status=native_sampler_view(owners[i],device,&samplers[i]);if(FAILED(status))return status;
        for(UINT stage=0;stage<5;++stage)if(stages[i]&(1u<<stage))visibility[i]|=flags[stage];
    }
    return ql_dx12_vk_layout_static_samplers(layout,device,count,samplers,visibility,metadata);
}
static BOOL sampler_reserve(volatile LONG *count,LONG quota){
 LONG current=InterlockedCompareExchange(count,0,0);
 for(;;){if(current>=quota)return FALSE;LONG observed=InterlockedCompareExchange(count,current+1,current);if(observed==current)return TRUE;current=observed;}
}
HRESULT ql_dx12_device_sampler_create_color(uintptr_t handle,const QLDX12_ND_SAMPLER_PLAN *plan,const uint32_t color[4],uintptr_t *output)
{
    struct device_context *device=(void*)handle;VkSamplerCreateInfo info={0};
    const VkSamplerAddressMode addresses[]={VK_SAMPLER_ADDRESS_MODE_REPEAT,VK_SAMPLER_ADDRESS_MODE_MIRRORED_REPEAT,VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_BORDER,VK_SAMPLER_ADDRESS_MODE_MIRROR_CLAMP_TO_EDGE};
    const VkBorderColor borders[]={VK_BORDER_COLOR_FLOAT_TRANSPARENT_BLACK,VK_BORDER_COLOR_FLOAT_OPAQUE_BLACK,VK_BORDER_COLOR_FLOAT_OPAQUE_WHITE};
    if(!device || !plan || !output || plan->min_linear>1 || plan->mag_linear>1 || plan->mip_linear>1 ||
        !plan->address_u || plan->address_u>5 || !plan->address_v || plan->address_v>5 || !plan->address_w || plan->address_w>5 ||
        !plan->comparison || plan->comparison>8 || plan->compare_enable>1 || plan->border>3 || (plan->border==3 && !color) || plan->max_anisotropy>16)return E_INVALIDARG;
    info.sType=VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO;
    info.minFilter=plan->min_linear?VK_FILTER_LINEAR:VK_FILTER_NEAREST;info.magFilter=plan->mag_linear?VK_FILTER_LINEAR:VK_FILTER_NEAREST;
    info.mipmapMode=plan->mip_linear?VK_SAMPLER_MIPMAP_MODE_LINEAR:VK_SAMPLER_MIPMAP_MODE_NEAREST;
    info.addressModeU=addresses[plan->address_u-1];info.addressModeV=addresses[plan->address_v-1];info.addressModeW=addresses[plan->address_w-1];
    info.mipLodBias=sampler_float(plan->lod_bias);info.minLod=sampler_float(plan->min_lod);info.maxLod=sampler_float(plan->max_lod);
    info.anisotropyEnable=plan->max_anisotropy!=0;info.maxAnisotropy=plan->max_anisotropy?(FLOAT)plan->max_anisotropy:1.0f;
    info.compareEnable=plan->compare_enable;info.compareOp=(VkCompareOp)(plan->comparison-1);
    const BOOL custom=plan->border==3;
    VkSamplerCustomBorderColorCreateInfoEXT border={.sType=VK_STRUCTURE_TYPE_SAMPLER_CUSTOM_BORDER_COLOR_CREATE_INFO_EXT,.format=VK_FORMAT_UNDEFINED};
    if(custom){
        if(!device->custom_border_color)return E_NOINTERFACE;
        for(UINT i=0;i<4;++i){FLOAT value=sampler_float(color[i]);if(!(value>=0.0f && value<=1.0f))return E_INVALIDARG;border.customBorderColor.float32[i]=value;}
        info.borderColor=VK_BORDER_COLOR_FLOAT_CUSTOM_EXT;info.pNext=&border;
    }else info.borderColor=borders[plan->border];
    if(!sampler_finite(info.mipLodBias) || !sampler_finite(info.minLod) || !sampler_finite(info.maxLod) || info.minLod>info.maxLod)return E_INVALIDARG;
    if(!device->sampler_limit || !sampler_finite(device->sampler_lod_bias) || device->sampler_lod_bias<0 ||
        info.mipLodBias>device->sampler_lod_bias || -info.mipLodBias>device->sampler_lod_bias ||
        (info.anisotropyEnable && (!device->sampler_anisotropy || !sampler_finite(device->sampler_max_anisotropy) || info.maxAnisotropy>device->sampler_max_anisotropy)))return E_NOINTERFACE;
    PFN_vkCreateSampler create=(PFN_vkCreateSampler)(uintptr_t)device->get(device->device,"vkCreateSampler");
    PFN_vkDestroySampler destroy=(PFN_vkDestroySampler)(uintptr_t)device->get(device->device,"vkDestroySampler");
    if(!create || !destroy)return E_NOINTERFACE;
    LONG quota=device->sampler_limit<INT32_MAX?(LONG)device->sampler_limit:INT32_MAX;
    if(!sampler_reserve(&device->sampler_count,quota))return E_OUTOFMEMORY;
    if(custom && !sampler_reserve(&device->custom_sampler_count,device->custom_border_limit<INT32_MAX?(LONG)device->custom_border_limit:INT32_MAX)){
        InterlockedDecrement(&device->sampler_count);return E_OUTOFMEMORY;
    }
    struct native_sampler_owner *owner=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*owner));
    if(!owner){InterlockedDecrement(&device->sampler_count);if(custom)InterlockedDecrement(&device->custom_sampler_count);return E_OUTOFMEMORY;}
    VkSampler sampler=VK_NULL_HANDLE;VkResult result=create(device->device,&info,NULL,&sampler);
    if(result!=VK_SUCCESS || sampler==VK_NULL_HANDLE){
        /* A failed Vulkan create has no owned output, even if it wrote bits. */
        InterlockedDecrement(&device->sampler_count);if(custom)InterlockedDecrement(&device->custom_sampler_count);HeapFree(GetProcessHeap(),0,owner);
        if(result==VK_ERROR_DEVICE_LOST)return DXGI_ERROR_DEVICE_REMOVED;
        if(result==VK_ERROR_OUT_OF_HOST_MEMORY || result==VK_ERROR_OUT_OF_DEVICE_MEMORY || result==VK_ERROR_TOO_MANY_OBJECTS)return E_OUTOFMEMORY;
        return E_FAIL;
    }
    owner->context=device;owner->sampler=sampler;owner->destroy=destroy;owner->custom=custom;*output=(uintptr_t)owner;return S_OK;
}

HRESULT ql_dx12_device_sampler_create(uintptr_t handle,const QLDX12_ND_SAMPLER_PLAN *plan,uintptr_t *output)
{return ql_dx12_device_sampler_create_color(handle,plan,NULL,output);}

HRESULT ql_dx12_device_masked_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,
 UINT depth,UINT samples,UINT sample_mask,BOOL coverage,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
 const QLDX12_NATIVE_INPUT_LAYOUT *input,uintptr_t *output)
{ if(coverage<0 || coverage>1)return E_INVALIDARG;
 return device_mrt_pipeline_create(handle,layout,vertex,pixel,depth,samples,plan,mrt,input,coverage,sample_mask,1,3,0,output); }

HRESULT ql_dx12_device_primitive_pipeline_create(uintptr_t handle,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,
 UINT depth,UINT samples,UINT sample_mask,BOOL coverage,UINT topology_class,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
 const QLDX12_NATIVE_INPUT_LAYOUT *input,uintptr_t *output)
{if(coverage<0 || coverage>1 || (topology_class<1 || topology_class>3))return E_INVALIDARG;
 return device_mrt_pipeline_create(handle,layout,vertex,pixel,depth,samples,plan,mrt,input,coverage,sample_mask,1,topology_class,0,output);}

/* Query pools use only actual selected queue properties and explicitly enabled
 * observed core features. Shape sizing remains a separate CPU-only operation. */
HRESULT ql_dx12_device_query_heap_create(uintptr_t handle,uint32_t kind,uint32_t count,uintptr_t*output){
 struct device_context*device=(void*)handle;if(!device||!output||!count)return E_INVALIDARG;
 if(kind>3)return E_NOINTERFACE;
 if((kind==0&&!device->occlusion_precise)||(kind==1&&(!device->timestamp_bits||device->timestamp_bits>64))||(kind==2&&!device->pipeline_statistics)||(kind==3&&!device->stream_queries))return E_NOINTERFACE;
 return ql_dx12_vk_query_heap_create(device->device,device->get,kind,count,output);
}

HRESULT ql_dx12_device_geometry_pipeline_create(uintptr_t device,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,UINT depth,UINT samples,UINT mask,UINT coverage,UINT topology,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,uintptr_t *output){
 if(!geometry || coverage>1)return E_INVALIDARG;
 return device_mrt_pipeline_create(device,layout,vertex,pixel,depth,samples,plan,mrt,input,coverage,mask,1,topology,geometry,output);
}

HRESULT ql_dx12_device_tessellation_pipeline_create(uintptr_t device,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT points,UINT depth,UINT samples,UINT mask,UINT coverage,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,uintptr_t *output)
{
 if(!hull || !domain || !points || points>32 || coverage>1)return E_INVALIDARG;
 return device_shader_pipeline_create(device,layout,vertex,pixel,depth,samples,plan,mrt,input,coverage,mask,1,4,geometry,hull,domain,points,output);
}

HRESULT ql_dx12_backend_pipeline_identity(uintptr_t handle,UINT identity[8]){
 const struct backend_context *backend=(const void*)handle;if(!backend || !identity)return E_INVALIDARG;
 PFN_vkGetPhysicalDeviceProperties2 get=(PFN_vkGetPhysicalDeviceProperties2)(uintptr_t)backend->get(backend->instance,"vkGetPhysicalDeviceProperties2");if(!get)return E_NOINTERFACE;
 VkPhysicalDeviceProperties2 properties={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2};get(backend->physical,&properties);const VkPhysicalDeviceProperties *p=&properties.properties;
 identity[0]=p->vendorID;identity[1]=p->deviceID;identity[2]=p->driverVersion;identity[3]=p->apiVersion;
 for(UINT i=0;i<4;++i){const BYTE *b=p->pipelineCacheUUID+4*i;identity[4+i]=(UINT)b[0]|((UINT)b[1]<<8)|((UINT)b[2]<<16)|((UINT)b[3]<<24);}return S_OK;
}

struct device_access {QLDX12_BUFFER_ACCESS_BATCH buffers;QLDX12_IMAGE_ACCESS_BATCH images;};
static HRESULT begin_device_access(struct device_context *device,struct device_access *access)
{
    if(!device || device->buffer_accesses || device->image_accesses)return E_INVALIDARG;
    HRESULT status=ql_dx12_queue_buffer_accesses(device->queue_owner,&access->buffers);
    if(FAILED(status))return status;
    status=ql_dx12_queue_image_accesses(device->queue_owner,&access->images);
    if(FAILED(status)){(void)ql_dx12_queue_buffer_accesses(device->queue_owner,NULL);return status;}
    device->buffer_accesses=&access->buffers;device->image_accesses=&access->images;return S_OK;
}
static HRESULT end_device_access(struct device_context *device,struct device_access *access,HRESULT status)
{
    device->buffer_accesses=NULL;device->image_accesses=NULL;
    (void)ql_dx12_queue_buffer_accesses(device->queue_owner,NULL);
    (void)ql_dx12_queue_image_accesses(device->queue_owner,NULL);
    return FAILED(access->buffers.status)?access->buffers.status:FAILED(access->images.status)?access->images.status:status;
}

/* All used shared backing is scoped to the same recorded command receipt. */
HRESULT ql_dx12_device_transfer(uintptr_t handle, uintptr_t source_owner, uintptr_t destination_owner, const QLDX12_TRANSFER_PLAN *transfer, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_transfer_with_buffers(handle,source_owner,destination_owner,transfer,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_transfer(uintptr_t handle, uintptr_t allocator,
    uintptr_t source_owner, uintptr_t destination_owner, const QLDX12_TRANSFER_PLAN *transfer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_transfer_with_buffers(handle,allocator,source_owner,destination_owner,transfer,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_compute(uintptr_t handle,uintptr_t adapter, uintptr_t allocator,
    uint32_t count, const uintptr_t *pipeline_owners, const QLDX12_NC_DISPATCH_ARGUMENTS *arguments, const QLDX12_NC_ROOT_CONSTANTS *constants,const QLDX12_NC_INDIRECT_WORK *indirect, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_compute_with_buffers(handle,adapter,allocator,count,pipeline_owners,arguments,constants,indirect,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_buffer_initialize(uintptr_t handle, uintptr_t owner,
    uint64_t bytes, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_buffer_initialize_with_buffers(handle,owner,bytes,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_image_readback(uintptr_t handle, uintptr_t allocator,
    uintptr_t image_owner, uint32_t layer, uintptr_t buffer_owner,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_image_readback_with_buffers(handle,allocator,image_owner,layer,buffer_owner,footprint,active_bytes,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_image_upload(uintptr_t handle, uintptr_t allocator,
    uintptr_t image_owner, uint32_t layer, uintptr_t buffer_owner,
    const QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_image_upload_with_buffers(handle,allocator,image_owner,layer,buffer_owner,footprint,active_bytes,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_transfer_many(uintptr_t handle, uintptr_t allocator,
    UINT count, const uintptr_t *source_owners, const uintptr_t *destination_owners,
    const QLDX12_TRANSFER_PLAN *transfers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_transfer_many_with_buffers(handle,allocator,count,source_owners,destination_owners,transfers,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_draw_indexed(uintptr_t handle, uintptr_t allocator,
    uintptr_t pipeline_owner, uintptr_t target_owner, uintptr_t depth_owner, uintptr_t buffer_owner, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_INDEXED_WORK *indexed, const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_draw_indexed_with_buffers(handle,allocator,pipeline_owner,target_owner,depth_owner,buffer_owner,state,indexed,constants,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_graphics_stream(uintptr_t handle,uintptr_t allocator,uint32_t count,const QLDX12_NC_GRAPHICS_WORK *work,uintptr_t adapter,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct device_context *device=(void*)handle;
    struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);
    if(FAILED(status))return status;
    status=device_native_graphics_stream_with_buffers(handle,allocator,count,work,adapter,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_buffer_release(uintptr_t handle,uintptr_t owner,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct device_context *device=(void*)handle;QLDX12_BUFFER_ACCESS_BATCH accesses={0};
    if(!device || !attempted || !completion || !plan || device->buffer_accesses)return E_INVALIDARG;
    *attempted=0;ZeroMemory(completion,sizeof(*completion));
    HRESULT status=ql_dx12_buffer_access_add(&accesses,owner,device->device);
    if(FAILED(status))return status;
    status=ql_dx12_queue_buffer_accesses(device->queue_owner,&accesses);
    if(FAILED(status))return status;
    status=ql_dx12_queue_release_external(device->queue_owner,device->family,plan,completion,attempted);
    (void)ql_dx12_queue_buffer_accesses(device->queue_owner,NULL);return status;
}

HRESULT ql_dx12_device_native_image_import(uintptr_t handle,uint32_t blob,const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *allocation,
    uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4])
{
    struct device_context *device=(void*)handle;
    if(!device || !allocation || !owner || !requirements || !linear)return E_INVALIDARG;
    if(!device->shared_images || (allocation->format==65 && !device->maintenance5) || (ql_dx12_block_bytes(allocation->format)&&!device->texture_compression_bc))return E_NOINTERFACE;
    if(allocation->width>device->framebuffer_limit.width || allocation->height>device->framebuffer_limit.height ||
        !((allocation->usage==QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER?device->depth_samples:device->framebuffer_samples)&allocation->sample_count) ||
        ((allocation->format==19 || allocation->format==44 || allocation->format==QLDX12_NI_IMAGE_FORMAT_D24S8 || allocation->format==QLDX12_NI_IMAGE_FORMAT_D32S8) && !(device->stencil_samples&allocation->sample_count)))return E_NOINTERFACE;
    PFN_vkGetPhysicalDeviceFormatProperties2 formats=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceFormatProperties2");
    PFN_vkGetPhysicalDeviceImageFormatProperties2 images=(PFN_vkGetPhysicalDeviceImageFormatProperties2)(uintptr_t)device->get_instance(device->instance,"vkGetPhysicalDeviceImageFormatProperties2");
    HRESULT status=ql_dx12_image_import_shared(device->device,device->get,device->physical,formats,images,&device->memory,blob,allocation,owner,requirements,linear);
    if(SUCCEEDED(status)){requirements->memory_type_count=device->memory.memoryTypeCount;requirements->heap_count=device->memory.memoryHeapCount;requirements->maximum_allocations=device->maximum_allocations;}
    return status;
}

HRESULT ql_dx12_device_image_initialize(uintptr_t handle, uintptr_t owner,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_image_initialize_with_backing(handle,owner,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_render_target(uintptr_t handle, uintptr_t allocator,
    uintptr_t binding_owner, uintptr_t clear_owner, const QLDX12_NC_RENDER_TARGET_WORK *work,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_native_render_target_with_backing(handle,allocator,binding_owner,clear_owner,work,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_image_transition(uintptr_t handle, uintptr_t allocator,
    uintptr_t image_owner, uint32_t layer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_native_image_transition_with_backing(handle,allocator,image_owner,layer,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_draw(uintptr_t handle, uintptr_t allocator,
    uintptr_t pipeline_owner, uintptr_t target_owner, uintptr_t depth_owner, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_DRAW_ARGUMENTS *arguments, const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_native_draw_with_backing(handle,allocator,pipeline_owner,target_owner,depth_owner,state,arguments,constants,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_color_resolve(uintptr_t handle, uintptr_t allocator,
    uintptr_t source, uintptr_t destination, uint32_t source_layer, uint32_t destination_layer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_native_color_resolve_with_backing(handle,allocator,source,destination,source_layer,destination_layer,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_native_image_copy(uintptr_t handle,uintptr_t allocator,uintptr_t source,uintptr_t destination,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_native_image_copy_with_backing(handle,allocator,source,destination,plan,completion,attempted);
    return end_device_access(device,&access,status);
}

HRESULT ql_dx12_device_present(uintptr_t handle, uintptr_t *state, uintptr_t image_owner,
    uintptr_t window, uint32_t interval, uint32_t width, uint32_t height, uint32_t *pending)
{
    struct device_context *device=(void*)handle;struct device_access access={0};
    HRESULT status=begin_device_access(device,&access);if(FAILED(status))return status;
    status=device_present_with_backing(handle,state,image_owner,window,interval,width,height,pending);
    return end_device_access(device,&access,status);
}

/* The runtime adapter/device select the KMD allocation owner. The kernel
 * replaces the packet context with its independently retained blob context. */
#include "native_primary.h"
#include "../guest-vulkan/transport.h"
HRESULT ql_dx12_runtime_register_primary(uintptr_t context,uintptr_t device,uintptr_t callback,
    const QLDX12_NATIVE_PRIMARY_INFO *image)
{
    const struct runtime_context *runtime=(const void*)context;
    if(!runtime || !runtime->adapter || !device || !callback || !image || !image->allocation)
        return E_INVALIDARG;
    QLV_HEADER packet={0};D3DDDICB_ESCAPE args={0};
    packet.magic=QLV_MAGIC;packet.version=QLV_VERSION;packet.operation=QLV_REGISTER_SCANOUT;
    packet.context=1;packet.resource=image->shared_id;packet.value=image->allocation;
    packet.bytes=(UINT64)image->width|((UINT64)image->height<<32);
    packet.offset=(UINT64)image->pitch|((UINT64)image->offset<<32);packet.flags=image->format;
    args.hDevice=(HANDLE)device;args.pPrivateDriverData=&packet;args.PrivateDriverDataSize=sizeof(packet);
    HRESULT status=((PFND3DDDI_ESCAPECB)callback)(runtime->adapter,&args);
    if(status!=S_OK)return FAILED(status)?status:DXGI_ERROR_WAS_STILL_DRAWING;
    return packet.status==QLV_STATUS_SUCCESS?S_OK:E_FAIL;
}

HRESULT ql_dx12_device_native_sparse_prepare(uintptr_t handle,uint64_t bytes,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *d=(void*)handle;
    if(!d||!d->sparse_buffers||!bytes||bytes>d->sparse_address_space||bytes>d->max_addressable_buffer)return E_NOINTERFACE;
    return ql_dx12_buffer_prepare_sparse(d->device,d->get,d->physical,d->instance,d->get_instance,bytes,d->shared_images,d->transform_feedback,owner,requirements);
}
HRESULT ql_dx12_device_native_full_heap_prepare(uintptr_t handle,uint64_t bytes,uint32_t kind,BOOL external,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct device_context *d=(void*)handle;
    if(!d||kind!=QLDX12_BUFFER_DEFAULT||bytes>d->max_addressable_buffer||!d->sparse_buffers)return E_NOINTERFACE;
    if(external&&!d->shared_images)return E_NOINTERFACE;
    HRESULT status=ql_dx12_buffer_prepare_native_full_heap(d->device,d->get,d->physical,d->instance,d->get_instance,bytes,external,d->transform_feedback,owner,requirements);
    if(SUCCEEDED(status)){requirements->memory_type_count=d->memory.memoryTypeCount;requirements->heap_count=d->memory.memoryHeapCount;requirements->maximum_allocations=d->maximum_allocations;}
    return status;
}

static HRESULT device_native_sparse_records(uintptr_t handle,uintptr_t virtual_owner,UINT count,
    const QLDX12_SPARSE_BIND *records,const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion,UINT *attempted)
{
    struct device_context *d=(void*)handle;VkBuffer buffer=VK_NULL_HANDLE;
    if(attempted)*attempted=0;
    if(!d||!d->sparse_buffers||!count||!records||(plan&&(!completion||!attempted))||
        !ql_dx12_buffer_is_sparse(virtual_owner)||!ql_dx12_buffer_handle(virtual_owner,d->device,&buffer))return E_INVALIDARG;
    if((SIZE_T)count>SIZE_MAX/sizeof(VkSparseMemoryBind))return E_OUTOFMEMORY;
    VkSparseMemoryBind *binds=HeapAlloc(GetProcessHeap(),0,(SIZE_T)count*sizeof(*binds));
    if(!binds)return E_OUTOFMEMORY;
    HRESULT status=S_OK;
    for(UINT i=0;i<count;++i){
        const QLDX12_SPARSE_BIND record=records[i];
        status=ql_dx12_buffer_sparse_binding(virtual_owner,(uintptr_t)record.heap,d->device,
            record.offset,record.heap_offset,record.bytes,&binds[i]);
        if(FAILED(status))break;
    }
    if(SUCCEEDED(status) && plan)status=ql_dx12_queue_sparse(d->queue_owner,buffer,count,binds,plan,completion,attempted);
    HeapFree(GetProcessHeap(),0,binds);return status;
}

HRESULT ql_dx12_device_native_sparse_bind(uintptr_t d,uintptr_t owner,UINT count,const QLDX12_SPARSE_BIND *records,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted)
{return device_native_sparse_records(d,owner,count,records,plan,completion,attempted);}
HRESULT ql_dx12_device_native_sparse_validate(uintptr_t d,uintptr_t owner,UINT count,const QLDX12_SPARSE_BIND *records)
{return device_native_sparse_records(d,owner,count,records,NULL,NULL,NULL);}
HRESULT ql_dx12_device_native_sparse_support(uintptr_t handle,uint64_t bytes)
{
    const struct device_context *d=(void*)handle;
    if(!d||!d->sparse_buffers||!bytes||bytes>d->sparse_address_space||bytes>d->max_addressable_buffer||
        (d->native_queue_binding&&!d->native_exports.sparse))return E_NOINTERFACE;
    return S_OK;
}

HRESULT ql_dx12_device_sparse_image_prepare(uintptr_t handle,const QLDX12_NATIVE_IMAGE_REQUEST *request,UINT mips,uintptr_t *output,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t facts[4]){
    struct device_context *d=(void*)handle;
    if(!d||!request||(request->resource_type==QLDX12_NI_IMAGE_RESOURCE_TEXTURE3D?!d->sparse_images3d:!d->sparse_images2d)||(d->native_queue_binding&&!d->native_exports.sparse))return E_NOINTERFACE;
    PFN_vkGetPhysicalDeviceFormatProperties2 formats=(PFN_vkGetPhysicalDeviceFormatProperties2)(uintptr_t)d->get_instance(d->instance,"vkGetPhysicalDeviceFormatProperties2");
    PFN_vkGetPhysicalDeviceImageFormatProperties2 images=(PFN_vkGetPhysicalDeviceImageFormatProperties2)(uintptr_t)d->get_instance(d->instance,"vkGetPhysicalDeviceImageFormatProperties2");
    HRESULT status=ql_dx12_image_prepare_sparse(d->device,d->get,d->physical,formats,images,request,mips,d->shared_images,output,requirements,facts);
    if(SUCCEEDED(status)&&(!requirements->allocation_size||requirements->allocation_size>d->sparse_address_space)){ql_dx12_image_destroy(*output);*output=0;return E_NOINTERFACE;}
    return status;
}
static HRESULT sparse_image_records(uintptr_t handle,uintptr_t owner,UINT count,const QLDX12_SPARSE_BIND *records,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted){
    struct device_context *d=(void*)handle;VkImage image=VK_NULL_HANDLE;
    if(attempted)*attempted=0;
    if(!d||(!d->sparse_images2d&&!d->sparse_images3d)||!count||!records||(plan&&(!completion||!attempted))||!ql_dx12_image_is_sparse(owner)||!ql_dx12_image_handle(owner,d->device,&image,NULL))return E_INVALIDARG;
    if((SIZE_T)count>SIZE_MAX/sizeof(VkSparseImageMemoryBind))return E_OUTOFMEMORY;
    VkSparseImageMemoryBind *binds=HeapAlloc(GetProcessHeap(),0,(SIZE_T)count*sizeof(*binds));if(!binds)return E_OUTOFMEMORY;
    HRESULT status=S_OK;
    for(UINT i=0;i<count;++i){const QLDX12_SPARSE_BIND r=records[i];if(r.offset%65536 || r.bytes!=65536){status=E_INVALIDARG;break;}status=ql_dx12_image_sparse_binding(owner,(uintptr_t)r.heap,d->device,r.offset/65536,r.heap_offset,&binds[i]);if(FAILED(status))break;}
    if(SUCCEEDED(status)&&plan)status=ql_dx12_queue_sparse_image(d->queue_owner,image,count,binds,plan,completion,attempted);
    HeapFree(GetProcessHeap(),0,binds);return status;
}
HRESULT ql_dx12_device_sparse_image_validate(uintptr_t d,uintptr_t owner,UINT count,const QLDX12_SPARSE_BIND *records){return sparse_image_records(d,owner,count,records,NULL,NULL,NULL);}
HRESULT ql_dx12_device_sparse_image_bind(uintptr_t d,uintptr_t owner,UINT count,const QLDX12_SPARSE_BIND *records,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted){return sparse_image_records(d,owner,count,records,plan,completion,attempted);}

HRESULT ql_dx12_device_sparse_image_support(uintptr_t handle,uint64_t bytes){const struct device_context *d=(const void*)handle;return d&&(d->sparse_images2d||d->sparse_images3d)&&bytes&&bytes<=d->sparse_address_space&&(!d->native_queue_binding||d->native_exports.sparse)?S_OK:E_NOINTERFACE;}
