/* Module: lightning.direct3d12_umd.backend_buffer
 * Purpose: Create/bind/map real standalone buffers using official Vulkan types.
 * Created: 2026-10-24
 * Architecture: Rust admits sizes, memory types, tokens and ranges. This C layer
 * resolves genuine device functions, owns partial objects, and snapshots CPU data.
 */
#include "backend_buffer.h"
#include <vulkan/vulkan_win32.h>
#include <stdatomic.h>
#include "native_image_contract.h"
_Static_assert(VK_HEADER_VERSION == 335, "pinned official Vulkan headers");
struct buffer_owner {
    VkDevice device;
    VkBuffer buffer;
    VkDeviceMemory memory;
    VkDeviceSize allocation_size;
    uint64_t requested_size;
    uint32_t kind, properties;
    BOOL external,heap_memory,imported,imported_reusable,sparse;
    atomic_uint references;
    enum {BUFFER_NEW,BUFFER_RELEASED,BUFFER_UNCERTAIN} external_state;
    uint32_t memory_type_bits, memory_type_index;
    VkBufferUsageFlags usage;
    void *mapped;
    PFN_vkDestroyBuffer destroy;
    PFN_vkFreeMemory free_memory;
    PFN_vkAllocateMemory allocate;
    PFN_vkBindBufferMemory bind;
    PFN_vkMapMemory map;
    PFN_vkUnmapMemory unmap;
    PFN_vkGetMemoryWin32HandleKHR export_memory;
    PFN_vkGetBufferDeviceAddress address;
};
static HRESULT result(VkResult status)
{
    if (status == VK_SUCCESS) {
        return S_OK;
    }
    if (status == VK_ERROR_DEVICE_LOST) {
        return DXGI_ERROR_DEVICE_REMOVED;
    }
    if (status == VK_ERROR_OUT_OF_HOST_MEMORY || status == VK_ERROR_OUT_OF_DEVICE_MEMORY) {
        return E_OUTOFMEMORY;
    }
    return E_FAIL;
}

void ql_dx12_buffer_destroy(uintptr_t handle)
{
    struct buffer_owner *owner = (void*)handle;

    if (!owner) {
        return;
    }
    if (atomic_fetch_sub_explicit(&owner->references,1,memory_order_acq_rel)!=1) return;
    ql_dx12_buffer_unmap(handle);
    if (owner->buffer != VK_NULL_HANDLE) {
        owner->destroy(owner->device, owner->buffer, NULL);
    }
    if (owner->memory != VK_NULL_HANDLE) {
        owner->free_memory(owner->device, owner->memory, NULL);
    }
    HeapFree(GetProcessHeap(), 0, owner);
}

static VkBufferUsageFlags buffer_usage(uint32_t kind, BOOL native)
{
    // Texture heap memory uses this buffer only for zeroing and external
    // ownership transfer. It is never an application buffer resource.
    if(native&8)return VK_BUFFER_USAGE_TRANSFER_SRC_BIT|VK_BUFFER_USAGE_TRANSFER_DST_BIT;
    VkBufferUsageFlags usage=kind==QLDX12_BUFFER_UPLOAD?VK_BUFFER_USAGE_TRANSFER_SRC_BIT:
        kind==QLDX12_BUFFER_READBACK?VK_BUFFER_USAGE_TRANSFER_DST_BIT:
        VK_BUFFER_USAGE_TRANSFER_SRC_BIT|VK_BUFFER_USAGE_TRANSFER_DST_BIT|VK_BUFFER_USAGE_STORAGE_BUFFER_BIT;
    if(native && kind!=QLDX12_BUFFER_READBACK)usage|=VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT|VK_BUFFER_USAGE_STORAGE_BUFFER_BIT|VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT|VK_BUFFER_USAGE_INDEX_BUFFER_BIT|VK_BUFFER_USAGE_VERTEX_BUFFER_BIT|VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT|VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT;
    if(native && kind==QLDX12_BUFFER_DEFAULT)usage|=VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT;
    if((native&2) && kind==QLDX12_BUFFER_DEFAULT)usage|=VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_BUFFER_BIT_EXT|VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_COUNTER_BUFFER_BIT_EXT;
    if(native&4)usage|=VK_BUFFER_USAGE_CONDITIONAL_RENDERING_BIT_EXT;
    if(native && kind==QLDX12_BUFFER_READBACK)usage|=VK_BUFFER_USAGE_TRANSFER_SRC_BIT|VK_BUFFER_USAGE_STORAGE_BUFFER_BIT|VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT;
    return usage;
}
enum external_buffer_mode { BUFFER_LOCAL, BUFFER_EXPORT, BUFFER_IMPORT };
static HRESULT prepare_buffer_usage(VkDevice device, PFN_vkGetDeviceProcAddr get,
    uint64_t bytes, uint32_t kind, enum external_buffer_mode mode, VkBufferUsageFlags usage, BOOL heap_memory, VkBufferCreateFlags flags,
    uintptr_t *out, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    struct buffer_owner *owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));
    PFN_vkCreateBuffer create;
    PFN_vkGetBufferMemoryRequirements2 get_requirements;
    VkBufferCreateInfo info = {0};
    VkExternalMemoryBufferCreateInfo external = {0};
    VkBufferMemoryRequirementsInfo2 query = {0};
    VkMemoryDedicatedRequirements dedicated = {0};
    VkMemoryRequirements2 memory = {0};
    VkResult status;

    if (!owner) {
        return E_OUTOFMEMORY;
    }
    owner->device = device;
    owner->sparse=(flags&VK_BUFFER_CREATE_SPARSE_BINDING_BIT)!=0;
    owner->heap_memory=heap_memory;atomic_init(&owner->references,1);
    owner->external=mode!=BUFFER_LOCAL;owner->imported=mode==BUFFER_IMPORT;
    owner->external_state=mode==BUFFER_IMPORT?BUFFER_RELEASED:BUFFER_NEW;
    owner->requested_size = bytes;
    owner->kind = kind;
#define PROC(field,type,name) owner->field=(type)(uintptr_t)get(device,name)
    PROC(destroy, PFN_vkDestroyBuffer, "vkDestroyBuffer");
    PROC(free_memory, PFN_vkFreeMemory, "vkFreeMemory");
    PROC(allocate, PFN_vkAllocateMemory, "vkAllocateMemory");
    PROC(bind, PFN_vkBindBufferMemory, "vkBindBufferMemory");
    PROC(map, PFN_vkMapMemory, "vkMapMemory");
    PROC(unmap, PFN_vkUnmapMemory, "vkUnmapMemory");
    PROC(address,PFN_vkGetBufferDeviceAddress,"vkGetBufferDeviceAddress");
#undef PROC
    create = (PFN_vkCreateBuffer)(uintptr_t)get(device, "vkCreateBuffer");
    get_requirements = (PFN_vkGetBufferMemoryRequirements2)(uintptr_t)get(device, "vkGetBufferMemoryRequirements2");

    if (!create || !get_requirements || !owner->destroy || !owner->free_memory ||
        !owner->allocate || !owner->bind || !owner->map || !owner->unmap) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_NOINTERFACE;
    }
    info.sType = VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO;
    info.flags = flags;
    info.size = bytes;
    info.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    info.usage = usage;
    owner->usage=info.usage;
    if (mode == BUFFER_EXPORT) {
        owner->export_memory = (PFN_vkGetMemoryWin32HandleKHR)(uintptr_t)get(device, "vkGetMemoryWin32HandleKHR");
        if (!owner->export_memory) {
            HeapFree(GetProcessHeap(), 0, owner);
            return E_NOINTERFACE;
        }
    }
    if (mode != BUFFER_LOCAL) {
        external.sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_BUFFER_CREATE_INFO;
        external.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
        info.pNext = &external;
    }
    status = create(device, &info, NULL, &owner->buffer);

    if (status != VK_SUCCESS || owner->buffer == VK_NULL_HANDLE) {
        HeapFree(GetProcessHeap(), 0, owner);
        return status == VK_SUCCESS?E_FAIL:result(status);
    }
    query.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_REQUIREMENTS_INFO_2;
    query.buffer = owner->buffer;
    dedicated.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_REQUIREMENTS;
    memory.sType = VK_STRUCTURE_TYPE_MEMORY_REQUIREMENTS_2;
    memory.pNext = &dedicated;
    get_requirements(device, &query, &memory);
    if((heap_memory || owner->sparse) && dedicated.requiresDedicatedAllocation){owner->destroy(device,owner->buffer,NULL);HeapFree(GetProcessHeap(),0,owner);return E_NOINTERFACE;}
    owner->allocation_size = memory.memoryRequirements.size;
    owner->memory_type_bits = memory.memoryRequirements.memoryTypeBits;
    requirements->allocation_size = memory.memoryRequirements.size;
    requirements->alignment = memory.memoryRequirements.alignment;
    requirements->memory_type_bits = memory.memoryRequirements.memoryTypeBits;
    *out = (uintptr_t)owner;
    return S_OK;
}

static HRESULT prepare_buffer(VkDevice device, PFN_vkGetDeviceProcAddr get,
    uint64_t bytes, uint32_t kind, BOOL shared, BOOL native, uintptr_t *out, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    return prepare_buffer_usage(device, get, bytes, kind,
        shared ? BUFFER_EXPORT : BUFFER_LOCAL, buffer_usage(kind,native), (native&24)!=0, 0, out, requirements);
}

HRESULT ql_dx12_buffer_prepare(VkDevice device, PFN_vkGetDeviceProcAddr get,
    uint64_t bytes, uint32_t kind, uintptr_t *out, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    return prepare_buffer(device, get, bytes, kind, FALSE, FALSE, out, requirements);
}

static HRESULT prepare_shared_buffer(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, VkInstance instance, PFN_vkGetInstanceProcAddr get_instance,
    uint64_t bytes, uint32_t kind, BOOL native, uintptr_t *out, QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    PFN_vkGetPhysicalDeviceExternalBufferProperties query =
        (PFN_vkGetPhysicalDeviceExternalBufferProperties)(uintptr_t)get_instance(instance, "vkGetPhysicalDeviceExternalBufferProperties");
    VkPhysicalDeviceExternalBufferInfo info = {0};
    VkExternalBufferProperties properties = {0};
    if (!query) return E_NOINTERFACE;
    info.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO;
    info.usage = buffer_usage(kind,native);
    info.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
    properties.sType = VK_STRUCTURE_TYPE_EXTERNAL_BUFFER_PROPERTIES;
    query(physical, &info, &properties);
    if (!(properties.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_EXPORTABLE_BIT) ||
        !(properties.externalMemoryProperties.compatibleHandleTypes & info.handleType)) return E_NOINTERFACE;
    if((native&24) && (properties.externalMemoryProperties.externalMemoryFeatures&VK_EXTERNAL_MEMORY_FEATURE_DEDICATED_ONLY_BIT))return E_NOINTERFACE;
    return prepare_buffer(device, get, bytes, kind, TRUE, native, out, requirements);
}

HRESULT ql_dx12_buffer_prepare_shared(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,VkInstance instance,PFN_vkGetInstanceProcAddr get_instance,
    uint64_t bytes,uint32_t kind,uintptr_t *out,QLDX12_BUFFER_REQUIREMENTS *requirements)
{return prepare_shared_buffer(device,get,physical,instance,get_instance,bytes,kind,FALSE,out,requirements);}
HRESULT ql_dx12_buffer_prepare_native(VkDevice device,PFN_vkGetDeviceProcAddr get,uint64_t bytes,uint32_t kind,uintptr_t *out,QLDX12_BUFFER_REQUIREMENTS *requirements)
{return prepare_buffer(device,get,bytes,kind,FALSE,TRUE,out,requirements);}
HRESULT ql_dx12_buffer_prepare_native_shared(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,VkInstance instance,PFN_vkGetInstanceProcAddr get_instance,
    uint64_t bytes,uint32_t kind,uintptr_t *out,QLDX12_BUFFER_REQUIREMENTS *requirements)
{return prepare_shared_buffer(device,get,physical,instance,get_instance,bytes,kind,TRUE,out,requirements);}
BOOL ql_dx12_buffer_index_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer)
{
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&VK_BUFFER_USAGE_INDEX_BUFFER_BIT)!=0 && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

HRESULT ql_dx12_buffer_export_blob(uintptr_t handle, uint32_t *output)
{
    const struct buffer_owner *owner = (const void *)handle;
    VkMemoryGetWin32HandleInfoKHR info = {0};
    HANDLE blob = NULL;
    if (!owner || !output || !owner->export_memory || !owner->memory) return E_NOINTERFACE;
    info.sType = VK_STRUCTURE_TYPE_MEMORY_GET_WIN32_HANDLE_INFO_KHR;
    info.memory = owner->memory;
    info.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
    VkResult status = owner->export_memory(owner->device, &info, &blob);
    if (status != VK_SUCCESS) return result(status);
    /* The selected paired Lightning ICD uses this opaque value as a blob ID,
     * not a transferable Windows HANDLE. Failed output never establishes ownership. */
    if (!blob || (uintptr_t)blob > INT32_MAX) return E_FAIL;
    *output = (uint32_t)(uintptr_t)blob;
    return S_OK;
}

HRESULT ql_dx12_buffer_shared_allocation(uintptr_t handle,
    QLDX12_BUFFER_SHARED_ALLOCATION *allocation)
{
    const struct buffer_owner *owner = (const void *)handle;
    if (!owner || !allocation || !owner->memory || !owner->export_memory) return E_INVALIDARG;
    QLDX12_BUFFER_SHARED_ALLOCATION facts = {0};
    facts.byte_size = owner->requested_size;
    facts.allocation_size = owner->allocation_size;
    facts.kind = owner->kind;
    facts.memory_type_index = owner->memory_type_index;
    facts.usage = owner->usage;
    // New allocations prove this at creation. An import can re-publish only
    // the immutable reuse fact it received, never infer it from handle usage.
    facts.allocation_flags = owner->heap_memory && (owner->usage&VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT) && (!owner->imported || owner->imported_reusable)?QLDX12_SHARED_MEMORY_REUSABLE:0;
    *allocation = facts;
    return S_OK;
}

HRESULT ql_dx12_buffer_export_allocation(uintptr_t handle, uint32_t *blob,
    QLDX12_BUFFER_SHARED_ALLOCATION *allocation)
{
    QLDX12_BUFFER_SHARED_ALLOCATION facts;
    uint32_t id;
    if (!blob || !allocation) return E_INVALIDARG;
    HRESULT status = ql_dx12_buffer_shared_allocation(handle,&facts);
    if (FAILED(status)) return status;
    status = ql_dx12_buffer_export_blob(handle,&id);
    if (FAILED(status)) return status;
    *allocation = facts;
    *blob = id;
    return S_OK;
}

static HRESULT allocate_buffer(struct buffer_owner *owner, uint32_t type,
    uint32_t properties, uint32_t import_blob)
{
    VkMemoryDedicatedAllocateInfo dedicated = {0};
    VkExportMemoryAllocateInfo external = {0};
    VkImportMemoryWin32HandleInfoKHR imported = {0};
    VkMemoryAllocateFlagsInfo address_flags={0};
    VkMemoryAllocateInfo info = {0};
    VkResult status;
    VkDeviceMemory allocated = VK_NULL_HANDLE;
    if (!owner || owner->memory || type >= 32 || !(owner->memory_type_bits & (UINT32_C(1)<<type)))
        return E_INVALIDARG;
    dedicated.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO;
    dedicated.buffer = owner->buffer;
    if (import_blob) {
        imported.sType = VK_STRUCTURE_TYPE_IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR;
        imported.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
        imported.handle = (HANDLE)(uintptr_t)import_blob;
        dedicated.pNext = &imported;
    } else if (owner->export_memory) {
        external.sType = VK_STRUCTURE_TYPE_EXPORT_MEMORY_ALLOCATE_INFO;
        external.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
        dedicated.pNext = &external;
    }
    if(owner->usage&VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT) {
        address_flags.sType=VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO;address_flags.flags=VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT;
        address_flags.pNext=dedicated.pNext;dedicated.pNext=&address_flags;
    }
    info.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    info.pNext = owner->heap_memory ? dedicated.pNext : &dedicated;
    info.allocationSize = owner->allocation_size;
    info.memoryTypeIndex = type;
    status = owner->allocate(owner->device, &info, NULL, &allocated);

    /* Failed creation output is undefined, even if a driver scribbles a nonnull
     * value. Status establishes ownership before the local handle is inspected. */
    if (status != VK_SUCCESS) {
        return result(status);
    }
    if (allocated == VK_NULL_HANDLE) {
        return E_FAIL;
    }
    owner->memory = allocated;
    status = owner->bind(owner->device, owner->buffer, owner->memory, 0);

    if (status == VK_SUCCESS) {
        owner->properties = properties;
        owner->memory_type_index = type;
    } else {
        // A failed single-resource bind publishes no usable backing. Keep the
        // same unpublished buffer available for another compatible memory type.
        owner->free_memory(owner->device,owner->memory,NULL);
        owner->memory=VK_NULL_HANDLE;
    }
    return result(status);
}

HRESULT ql_dx12_buffer_allocate(uintptr_t handle, uint32_t type, uint32_t properties)
{
    return allocate_buffer((void *)handle,type,properties,0);
}

// Reopen the exact published creation usage. Older native shares predate
// typed-buffer SRVs/UAVs; importing them must not silently add texel usages.
static BOOL shared_buffer_usage(uint32_t kind,VkBufferUsageFlags usage,BOOL heap_memory)
{
    if(heap_memory && kind==QLDX12_BUFFER_DEFAULT && usage==buffer_usage(kind,9))return TRUE;
    if(usage==buffer_usage(kind,FALSE))return TRUE;
    const VkBufferUsageFlags texels=kind==QLDX12_BUFFER_DEFAULT?
        VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT|VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT:
        kind==QLDX12_BUFFER_UPLOAD?VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT:0;
    const VkBufferUsageFlags base=buffer_usage(kind,TRUE)&~texels;
    const VkBufferUsageFlags actual=usage&~texels;
    return actual==base || (kind==QLDX12_BUFFER_DEFAULT && actual==(base|
        VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_BUFFER_BIT_EXT|VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_COUNTER_BUFFER_BIT_EXT));
}

static HRESULT import_shared(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, VkInstance instance, PFN_vkGetInstanceProcAddr get_instance,
    uint32_t blob, const QLDX12_BUFFER_SHARED_ALLOCATION *allocation, BOOL heap_memory, uintptr_t *out,
    QLDX12_BUFFER_REQUIREMENTS *out_requirements)
{
    PFN_vkGetPhysicalDeviceExternalBufferProperties query;
    PFN_vkGetPhysicalDeviceMemoryProperties memory_properties;
    VkPhysicalDeviceExternalBufferInfo info = {0};
    VkExternalBufferProperties external = {0};
    VkPhysicalDeviceMemoryProperties memory;
    QLDX12_BUFFER_REQUIREMENTS requirements = {0};
    uintptr_t handle = 0;
    if (!device || !get || !get_instance || !allocation || !out || !blob || blob > INT32_MAX ||
        !allocation->byte_size || allocation->allocation_size < allocation->byte_size ||
        allocation->memory_type_index >= VK_MAX_MEMORY_TYPES ||
        (allocation->kind != QLDX12_BUFFER_DEFAULT && allocation->kind != QLDX12_BUFFER_UPLOAD &&
         allocation->kind != QLDX12_BUFFER_READBACK)) return E_INVALIDARG;
    /* Recreate an identical supported buffer; importing is not an opportunity
     * to add usages or select a different physical memory type. */
    if(allocation->allocation_flags&~QLDX12_SHARED_MEMORY_REUSABLE)return E_INVALIDARG;
    if(allocation->allocation_flags){if(allocation->kind!=QLDX12_BUFFER_DEFAULT)return E_INVALIDARG;heap_memory=TRUE;}
    if(!shared_buffer_usage(allocation->kind,allocation->usage,heap_memory))return E_INVALIDARG;
    query = (PFN_vkGetPhysicalDeviceExternalBufferProperties)(uintptr_t)
        get_instance(instance,"vkGetPhysicalDeviceExternalBufferProperties");
    memory_properties = (PFN_vkGetPhysicalDeviceMemoryProperties)(uintptr_t)
        get_instance(instance,"vkGetPhysicalDeviceMemoryProperties");
    if (!query || !memory_properties) return E_NOINTERFACE;
    info.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO;
    info.usage = allocation->usage;
    info.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
    external.sType = VK_STRUCTURE_TYPE_EXTERNAL_BUFFER_PROPERTIES;
    query(physical,&info,&external);
    if (!(external.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT) ||
        !(external.externalMemoryProperties.compatibleHandleTypes & info.handleType)) return E_NOINTERFACE;
    if(heap_memory && (external.externalMemoryProperties.externalMemoryFeatures&VK_EXTERNAL_MEMORY_FEATURE_DEDICATED_ONLY_BIT))return E_NOINTERFACE;
    memory_properties(physical,&memory);
    if (allocation->memory_type_index >= memory.memoryTypeCount) return E_INVALIDARG;
    HRESULT status = prepare_buffer_usage(device,get,allocation->byte_size,allocation->kind,
        BUFFER_IMPORT,allocation->usage,heap_memory,0,&handle,&requirements);
    if (FAILED(status)) return status;
    struct buffer_owner *owner = (void *)handle;
    if (requirements.allocation_size > allocation->allocation_size ||
        !(requirements.memory_type_bits & (UINT32_C(1)<<allocation->memory_type_index))) {
        ql_dx12_buffer_destroy(handle);
        return E_INVALIDARG;
    }
    owner->allocation_size = allocation->allocation_size;
    owner->imported_reusable=(allocation->allocation_flags&QLDX12_SHARED_MEMORY_REUSABLE)!=0;
    status = allocate_buffer(owner,allocation->memory_type_index,
        memory.memoryTypes[allocation->memory_type_index].propertyFlags,blob);
    if (FAILED(status)) {
        ql_dx12_buffer_destroy(handle);
        return status;
    }
    *out = handle;
    if (out_requirements) {
        requirements.allocation_size = allocation->allocation_size;
        *out_requirements = requirements;
    }
    return S_OK;
}

/* Persistent mappings belong to a Rust/native heap mapping lease. The parent
 * serializes Vulkan map calls and pins this owner. Genuine coherent UPLOAD
 * maps may coexist with retained GPU reads; application fences order writes.
 * HOST_COHERENT removes cache-management calls; it does not establish completion
 * or classify the platform mapping as write-combined or write-back memory. */
HRESULT ql_dx12_buffer_map(uintptr_t handle, void **output)
{
    struct buffer_owner *owner = (void *)handle;
    const uint32_t required = QLDX12_MEMORY_HOST_VISIBLE | QLDX12_MEMORY_HOST_COHERENT;
    VkResult status;
    void *mapped = NULL;

    if (!owner || !output || owner->memory == VK_NULL_HANDLE ||
        (owner->properties & required) != required ||
        (owner->kind != QLDX12_BUFFER_UPLOAD && owner->kind != QLDX12_BUFFER_READBACK)) {
        return E_INVALIDARG;
    }
    if (owner->mapped) {
        *output = owner->mapped;
        return S_OK;
    }
    status = owner->map(owner->device, owner->memory, 0, VK_WHOLE_SIZE, 0, &mapped);
    /* A failed Vulkan output is undefined. Never publish or unmap its value. */
    if (status != VK_SUCCESS) {
        return result(status);
    }
    if (!mapped) {
        owner->unmap(owner->device, owner->memory);
        return E_FAIL;
    }
    owner->mapped = mapped;
    *output = mapped;
    return S_OK;
}

void ql_dx12_buffer_unmap(uintptr_t handle)
{
    struct buffer_owner *owner = (void *)handle;

    if (owner && owner->mapped) {
        owner->unmap(owner->device, owner->memory);
        owner->mapped = NULL;
    }
}

HRESULT ql_dx12_buffer_copy(uintptr_t handle, uint64_t offset, uint32_t bytes, BOOL write, void *data)
{
    struct buffer_owner *owner = (void *)handle;
    void *mapped = NULL, *staged;
    BOOL persistent;
    HRESULT status;

    if (!owner || !data || !bytes || bytes > QLDX12_MAX_COPY_BYTES ||
        offset > owner->requested_size || bytes > owner->requested_size - offset ||
        owner->kind != (write ? QLDX12_BUFFER_UPLOAD : QLDX12_BUFFER_READBACK)) {
        return E_INVALIDARG;
    }
    staged = HeapAlloc(GetProcessHeap(), 0, bytes);
    if (!staged) {
        return E_OUTOFMEMORY;
    }
    if (write) {
        CopyMemory(staged, data, bytes);
    }
    persistent = owner->mapped != NULL;
    status = ql_dx12_buffer_map(handle, &mapped);
    if (FAILED(status)) {
        HeapFree(GetProcessHeap(), 0, staged);
        return status;
    }
    /* The caller excludes concurrent access through an external native mapping.
     * Reusing its map avoids a forbidden second vkMapMemory on the allocation. */
    if (write) {
        CopyMemory((BYTE *)mapped + (SIZE_T)offset, staged, bytes);
    } else {
        CopyMemory(staged, (BYTE *)mapped + (SIZE_T)offset, bytes);
    }
    if (!persistent) {
        ql_dx12_buffer_unmap(handle);
    }
    if (!write) {
        CopyMemory(data, staged, bytes);
    }
    HeapFree(GetProcessHeap(), 0, staged);
    return S_OK;
}

/* Internal C-only view. Rust pins this owner and excludes mutation/destruction
 * until the submitted copy has completed or the queue has safely drained. */
BOOL ql_dx12_buffer_handle(uintptr_t handle, VkDevice expected, VkBuffer *buffer)
{
    const struct buffer_owner *owner = (const void*)handle;

    if (!owner || owner->device != expected || owner->buffer == VK_NULL_HANDLE || (owner->memory == VK_NULL_HANDLE && !owner->sparse)) {
        return FALSE;
    }
    *buffer = owner->buffer;
    return TRUE;
}

BOOL ql_dx12_buffer_vertex_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer)
{
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&VK_BUFFER_USAGE_VERTEX_BUFFER_BIT)!=0 && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

HRESULT ql_dx12_buffer_address(uintptr_t handle,VkDevice expected,uint64_t offset,uint64_t bytes,uint64_t *output)
{
    const struct buffer_owner *owner=(void*)handle;
    if(!owner || owner->device!=expected || (!owner->memory && !owner->sparse) || !output || !bytes || offset>owner->requested_size || bytes>owner->requested_size-offset)return E_INVALIDARG;
    if(!(owner->usage&VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT) || !owner->address)return E_NOINTERFACE;
    VkBufferDeviceAddressInfo info={0};info.sType=VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO;info.buffer=owner->buffer;
    const VkDeviceAddress base=owner->address(owner->device,&info);
    if(!base || base>UINT64_MAX-offset)return E_FAIL;
    *output=base+offset;return S_OK;
}

BOOL ql_dx12_buffer_uniform_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer){
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&VK_BUFFER_USAGE_UNIFORM_BUFFER_BIT)!=0 && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

BOOL ql_dx12_buffer_transfer_source(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer)
{const struct buffer_owner *owner=(const void*)handle;return ql_dx12_buffer_handle(handle,device,buffer) && (owner->kind==QLDX12_BUFFER_UPLOAD || owner->kind==QLDX12_BUFFER_DEFAULT) && (owner->usage&VK_BUFFER_USAGE_TRANSFER_SRC_BIT)!=0 && (!owner->mapped || owner->kind==QLDX12_BUFFER_UPLOAD) && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;}
BOOL ql_dx12_buffer_transfer_destination(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer)
{
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) &&
        (owner->kind==QLDX12_BUFFER_DEFAULT || owner->kind==QLDX12_BUFFER_READBACK) &&
        (owner->usage&VK_BUFFER_USAGE_TRANSFER_DST_BIT)!=0 && (!owner->mapped || owner->kind==QLDX12_BUFFER_READBACK) && bytes &&
        offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

BOOL ql_dx12_buffer_indirect_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer)
{
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->kind==QLDX12_BUFFER_UPLOAD || owner->kind==QLDX12_BUFFER_DEFAULT) &&
        (owner->usage&VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT)!=0 && !(offset&3) && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

BOOL ql_dx12_buffer_storage_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer){
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&VK_BUFFER_USAGE_STORAGE_BUFFER_BIT)!=0 && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

VkFormat ql_dx12_buffer_srv_format(uint32_t format){
    switch(format){
#define TEXEL_FORMAT(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case dxgi:return encoding!=5 && dxgi!=65 && dxgi!=67 && dxgi!=85 && dxgi!=86 && dxgi!=87?vk:VK_FORMAT_UNDEFINED;
        QLDX12_NATIVE_COLOR_FORMATS(TEXEL_FORMAT)
        QLDX12_NATIVE_RGB32_FORMATS(TEXEL_FORMAT)
#undef TEXEL_FORMAT
        default:return VK_FORMAT_UNDEFINED;
    }
}
VkFormat ql_dx12_buffer_uav_format(uint32_t format){switch(format){
#define UAV_FORMAT(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case dxgi:return encoding!=5 && dxgi!=65 && dxgi!=67 && dxgi!=85 && dxgi!=86 && dxgi!=87?vk:VK_FORMAT_UNDEFINED;
    QLDX12_NATIVE_COLOR_FORMATS(UAV_FORMAT)
#undef UAV_FORMAT
    default:return VK_FORMAT_UNDEFINED;}}
BOOL ql_dx12_buffer_storage_texel_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer){
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&VK_BUFFER_USAGE_STORAGE_TEXEL_BUFFER_BIT)!=0 && owner->kind==QLDX12_BUFFER_DEFAULT && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}
UINT ql_dx12_buffer_srv_vk_bytes(VkFormat format){switch(format){
#define TEXEL_BYTES(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return bytes;
    QLDX12_NATIVE_COLOR_FORMATS(TEXEL_BYTES)
    QLDX12_NATIVE_RGB32_FORMATS(TEXEL_BYTES)
#undef TEXEL_BYTES
    default:return 0;}}
UINT ql_dx12_buffer_srv_vk_default_ones(VkFormat format){switch(format){
#define TEXEL_DEFAULTS(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return encoding!=5 && dxgi!=65 && dxgi!=67 && dxgi!=85 && dxgi!=86 && dxgi!=87 && channels<4?8u:0u;
    QLDX12_NATIVE_COLOR_FORMATS(TEXEL_DEFAULTS)
    QLDX12_NATIVE_RGB32_FORMATS(TEXEL_DEFAULTS)
#undef TEXEL_DEFAULTS
    default:return 0;}}
BOOL ql_dx12_buffer_texel_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer){
    const struct buffer_owner *owner=(const void*)handle;
    return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&VK_BUFFER_USAGE_UNIFORM_TEXEL_BUFFER_BIT)!=0 && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;
}

HRESULT ql_dx12_buffer_prepare_native_capture(VkDevice device,PFN_vkGetDeviceProcAddr get,uint64_t bytes,uint32_t kind,BOOL so,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{return prepare_buffer(device,get,bytes,kind,FALSE,so?3:1,owner,requirements);}
HRESULT ql_dx12_buffer_prepare_native_shared_capture(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,VkInstance instance,PFN_vkGetInstanceProcAddr get_instance,uint64_t bytes,uint32_t kind,BOOL so,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{return prepare_shared_buffer(device,get,physical,instance,get_instance,bytes,kind,so?3:1,owner,requirements);}
BOOL ql_dx12_buffer_stream_output_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,BOOL counter,VkBuffer *buffer)
{const struct buffer_owner *owner=(const void*)handle;return ql_dx12_buffer_handle(handle,device,buffer) && (owner->usage&(counter?VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_COUNTER_BUFFER_BIT_EXT:VK_BUFFER_USAGE_TRANSFORM_FEEDBACK_BUFFER_BIT_EXT)) && !owner->mapped && bytes && offset<=owner->requested_size && bytes<=owner->requested_size-offset;}

HRESULT ql_dx12_buffer_prepare_predicate(VkDevice d,PFN_vkGetDeviceProcAddr g,uintptr_t *o,QLDX12_BUFFER_REQUIREMENTS *r){return prepare_buffer(d,g,12,QLDX12_BUFFER_DEFAULT,FALSE,5,o,r);}
BOOL ql_dx12_buffer_predicate_handle(uintptr_t h,VkDevice d,uint64_t offset,VkBuffer *b){const struct buffer_owner *o=(const void*)h;return ql_dx12_buffer_handle(h,d,b)&&(o->usage&VK_BUFFER_USAGE_TRANSFER_SRC_BIT)&&!(offset&7)&&offset<=o->requested_size&&8<=o->requested_size-offset;}

/* Internal byte copies may access a boundary DWORD, preserving its other bytes.
 * The native resource layer checked the logical span; this verifies the padded
 * physical backing separately before exposing only a GPU address. */
HRESULT ql_dx12_buffer_predicated_span(uintptr_t owner,VkDevice device,uint64_t offset,uint64_t bytes,uint64_t *address){
    if(!bytes || bytes>UINT64_MAX-(offset&3)-3)return E_INVALIDARG;
    const uint64_t start=offset&~UINT64_C(3),span=((offset&3)+bytes+3)&~UINT64_C(3);VkBuffer buffer;
    if(!ql_dx12_buffer_storage_handle(owner,device,start,span,&buffer))return E_NOINTERFACE;
    return ql_dx12_buffer_address(owner,device,offset,bytes,address);
}

HRESULT ql_dx12_buffer_access_add(QLDX12_BUFFER_ACCESS_BATCH *batch,uintptr_t handle,VkDevice device)
{
    const struct buffer_owner *owner=(const void*)handle;
    if(!batch || !owner || owner->device!=device || !owner->buffer || (!owner->memory && !owner->sparse))return E_INVALIDARG;
    if(FAILED(batch->status))return batch->status;
    if(!owner->external)return S_OK;
    if(owner->external_state==BUFFER_UNCERTAIN)return batch->status=E_FAIL;
    for(UINT i=0;i<batch->count;++i)if(batch->owners[i]==handle)return S_OK;
    if(batch->count==QLDX12_BUFFER_CAPACITY)return batch->status=E_OUTOFMEMORY;
    batch->owners[batch->count++]=handle;
    return S_OK;
}
void ql_dx12_buffer_access_barrier(const QLDX12_BUFFER_ACCESS_BATCH *batch,uint32_t family,
    VkCommandBuffer command,PFN_vkCmdPipelineBarrier2 barrier,BOOL release)
{
    if(!batch || !batch->count)return;
    enum { BARRIER_BATCH=32 };
    VkBufferMemoryBarrier2 buffers[BARRIER_BATCH]={{0}};UINT count=0;
    for(UINT i=0;i<batch->count;++i){
        const struct buffer_owner *owner=(const void*)batch->owners[i];
        if(!release && owner->external_state==BUFFER_NEW)continue;
        VkBufferMemoryBarrier2 *b=&buffers[count++];b->sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        b->buffer=owner->buffer;b->size=owner->requested_size;
        b->srcQueueFamilyIndex=release?family:VK_QUEUE_FAMILY_EXTERNAL;
        b->dstQueueFamilyIndex=release?VK_QUEUE_FAMILY_EXTERNAL:family;
        const VkPipelineStageFlags2 stages=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
        const VkAccessFlags2 access=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
        b->srcStageMask=release?stages:VK_PIPELINE_STAGE_2_NONE;b->srcAccessMask=release?access:VK_ACCESS_2_NONE;
        b->dstStageMask=release?VK_PIPELINE_STAGE_2_NONE:stages;b->dstAccessMask=release?VK_ACCESS_2_NONE:access;
        if(count==BARRIER_BATCH){VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
            dependency.bufferMemoryBarrierCount=count;dependency.pBufferMemoryBarriers=buffers;barrier(command,&dependency);count=0;}
    }
    if(count){VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
        dependency.bufferMemoryBarrierCount=count;dependency.pBufferMemoryBarriers=buffers;barrier(command,&dependency);}
}
void ql_dx12_buffer_access_submitted(const QLDX12_BUFFER_ACCESS_BATCH *batch,VkResult status)
{
    if(!batch)return;
    // A failed actual submit cannot prove whether the ownership transfers ran.
    // Retain the existing command/resource owners and refuse reusing these bytes.
    for(UINT i=0;i<batch->count;++i){struct buffer_owner *owner=(void*)batch->owners[i];
        owner->external_state=status==VK_SUCCESS?BUFFER_RELEASED:BUFFER_UNCERTAIN;}
}

HRESULT ql_dx12_buffer_prepare_native_heap(VkDevice d,PFN_vkGetDeviceProcAddr g,uint64_t bytes,uint32_t kind,BOOL so,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{if(kind!=QLDX12_BUFFER_DEFAULT)return E_INVALIDARG;return prepare_buffer(d,g,bytes,kind,FALSE,(so?3:1)|8,owner,requirements);}
HRESULT ql_dx12_buffer_prepare_native_heap_shared(VkDevice d,PFN_vkGetDeviceProcAddr g,VkPhysicalDevice p,VkInstance i,PFN_vkGetInstanceProcAddr gi,uint64_t bytes,uint32_t kind,BOOL so,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{if(kind!=QLDX12_BUFFER_DEFAULT)return E_INVALIDARG;return prepare_shared_buffer(d,g,p,i,gi,bytes,kind,(so?3:1)|8,owner,requirements);}
HRESULT ql_dx12_buffer_import_shared(VkDevice d,PFN_vkGetDeviceProcAddr g,VkPhysicalDevice p,VkInstance i,PFN_vkGetInstanceProcAddr gi,uint32_t blob,const QLDX12_BUFFER_SHARED_ALLOCATION *facts,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{return import_shared(d,g,p,i,gi,blob,facts,FALSE,owner,requirements);}
HRESULT ql_dx12_buffer_import_heap_shared(VkDevice d,PFN_vkGetDeviceProcAddr g,VkPhysicalDevice p,VkInstance i,PFN_vkGetInstanceProcAddr gi,uint32_t blob,const QLDX12_BUFFER_SHARED_ALLOCATION *facts,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{if(!facts || facts->kind!=QLDX12_BUFFER_DEFAULT)return E_INVALIDARG;return import_shared(d,g,p,i,gi,blob,facts,TRUE,owner,requirements);}
HRESULT ql_dx12_buffer_retain_heap_memory(uintptr_t handle,VkDevice expected,QLDX12_HEAP_MEMORY *out)
{
 struct buffer_owner *owner=(void*)handle;
 if(!owner || !out || owner->device!=expected || !owner->heap_memory || !owner->memory)return E_INVALIDARG;
 unsigned refs=atomic_load_explicit(&owner->references,memory_order_relaxed);
 do{if(!refs || refs==UINT32_MAX)return E_OUTOFMEMORY;}while(!atomic_compare_exchange_weak_explicit(&owner->references,&refs,refs+1,memory_order_relaxed,memory_order_relaxed));
 *out=(QLDX12_HEAP_MEMORY){owner->memory,owner->requested_size,owner->memory_type_index,owner->external,owner->imported};return S_OK;
}

BOOL ql_dx12_buffer_memory_allocation(uintptr_t handle,uint64_t *bytes,uint32_t *memory_type)
{
    const struct buffer_owner *owner=(const void*)handle;
    if(!owner || !owner->memory || !bytes || !memory_type)return FALSE;
    *bytes=owner->allocation_size;*memory_type=owner->memory_type_index;return TRUE;
}

/* A sparse buffer owns virtual address space only. Its physical memory remains
 * with exact native heap owners; it is never exported as an allocation. */
HRESULT ql_dx12_buffer_prepare_sparse(VkDevice d,PFN_vkGetDeviceProcAddr g,
    VkPhysicalDevice p,VkInstance instance,PFN_vkGetInstanceProcAddr gi,
    uint64_t bytes,BOOL external,BOOL so,uintptr_t *out,QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    const VkBufferCreateFlags flags=VK_BUFFER_CREATE_SPARSE_BINDING_BIT|
        VK_BUFFER_CREATE_SPARSE_RESIDENCY_BIT|VK_BUFFER_CREATE_SPARSE_ALIASED_BIT;
    const VkBufferUsageFlags usage=buffer_usage(QLDX12_BUFFER_DEFAULT,so?3:1);
    if(external){
        PFN_vkGetPhysicalDeviceExternalBufferProperties query=(PFN_vkGetPhysicalDeviceExternalBufferProperties)(uintptr_t)gi(instance,"vkGetPhysicalDeviceExternalBufferProperties");
        if(!query)return E_NOINTERFACE;
        VkPhysicalDeviceExternalBufferInfo info={.sType=VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_BUFFER_INFO,.flags=flags,.usage=usage,.handleType=VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT};
        VkExternalBufferProperties props={.sType=VK_STRUCTURE_TYPE_EXTERNAL_BUFFER_PROPERTIES};query(p,&info,&props);
        if(!(props.externalMemoryProperties.externalMemoryFeatures&VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT)||
            (props.externalMemoryProperties.externalMemoryFeatures&VK_EXTERNAL_MEMORY_FEATURE_DEDICATED_ONLY_BIT)||
            !(props.externalMemoryProperties.compatibleHandleTypes&info.handleType))return E_NOINTERFACE;
    }
    uintptr_t owner=0;HRESULT status=prepare_buffer_usage(d,g,bytes,QLDX12_BUFFER_DEFAULT,
        external?BUFFER_IMPORT:BUFFER_LOCAL,usage,FALSE,flags,&owner,requirements);
    if(FAILED(status))return status;
    if(!requirements->alignment || 65536%requirements->alignment || requirements->allocation_size>bytes){
        ql_dx12_buffer_destroy(owner);return E_NOINTERFACE;
    }
    *out=owner;return S_OK;
}
HRESULT ql_dx12_buffer_prepare_native_full_heap(VkDevice d,PFN_vkGetDeviceProcAddr g,
    VkPhysicalDevice p,VkInstance i,PFN_vkGetInstanceProcAddr gi,uint64_t bytes,
    BOOL external,BOOL so,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements)
{
    const UINT native=(so?3:1)|16;
    return external?prepare_shared_buffer(d,g,p,i,gi,bytes,QLDX12_BUFFER_DEFAULT,native,owner,requirements):
        prepare_buffer(d,g,bytes,QLDX12_BUFFER_DEFAULT,FALSE,native,owner,requirements);
}
HRESULT ql_dx12_buffer_sparse_binding(uintptr_t virtual_owner,uintptr_t heap_owner,VkDevice d,
    uint64_t offset,uint64_t heap_offset,uint64_t bytes,VkSparseMemoryBind *output)
{
    const struct buffer_owner *v=(void*)virtual_owner,*h=(void*)heap_owner;
    if(!v||!output||!v->sparse||v->device!=d||!bytes||offset%65536||bytes%65536||
        offset>v->requested_size||bytes>v->requested_size-offset)return E_INVALIDARG;
    VkSparseMemoryBind bind={.resourceOffset=offset,.size=bytes};
    if(h){
        if(h->device!=d||!h->heap_memory||(h->imported&&!h->imported_reusable)||!h->memory||h->kind!=QLDX12_BUFFER_DEFAULT||
            h->external!=v->external||heap_offset%65536||heap_offset>h->requested_size||bytes>h->requested_size-heap_offset||
            !(v->memory_type_bits&(UINT32_C(1)<<h->memory_type_index)))return E_NOINTERFACE;
        bind.memory=h->memory;bind.memoryOffset=heap_offset;
    }else if(heap_offset)return E_INVALIDARG;
    *output=bind;return S_OK;
}
BOOL ql_dx12_buffer_is_sparse(uintptr_t handle){const struct buffer_owner *owner=(void*)handle;return owner&&owner->sparse;}
