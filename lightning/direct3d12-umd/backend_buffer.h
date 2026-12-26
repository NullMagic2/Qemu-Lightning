/* Module: lightning.direct3d12_umd.backend_buffer
 * Purpose: Own genuine Vulkan buffer/memory objects behind Rust resource policy.
 * Created: 2026-10-24
 * Architecture: The adapter serializes and pins device access; no handles or maps
 * escape this thin official Vulkan boundary. GPU copies retain owners until observed completion.
 */
#pragma once
#include <windows.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "resource_contract.h"
HRESULT ql_dx12_buffer_prepare(VkDevice device, PFN_vkGetDeviceProcAddr get,
    uint64_t bytes, uint32_t kind, uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements);
HRESULT ql_dx12_buffer_prepare_shared(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, VkInstance instance, PFN_vkGetInstanceProcAddr get_instance,
    uint64_t bytes, uint32_t kind, uintptr_t *owner, QLDX12_BUFFER_REQUIREMENTS *requirements);
HRESULT ql_dx12_buffer_export_blob(uintptr_t owner, uint32_t *output);
/* Allocation facts accompany the paired ICD's retained blob ID. Opaque Vulkan
 * imports preserve the exporting memory type, size and buffer creation usage.
 * This is an internal owned-backend record, not a Windows share handle or wire ABI. */
HRESULT ql_dx12_buffer_shared_allocation(uintptr_t owner,
    QLDX12_BUFFER_SHARED_ALLOCATION *allocation);
HRESULT ql_dx12_buffer_export_allocation(uintptr_t owner, uint32_t *blob,
    QLDX12_BUFFER_SHARED_ALLOCATION *allocation);
HRESULT ql_dx12_buffer_import_shared(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, VkInstance instance, PFN_vkGetInstanceProcAddr get_instance,
    uint32_t blob, const QLDX12_BUFFER_SHARED_ALLOCATION *allocation, uintptr_t *owner,
    QLDX12_BUFFER_REQUIREMENTS *requirements);
HRESULT ql_dx12_buffer_allocate(uintptr_t owner, uint32_t type, uint32_t properties);
void ql_dx12_buffer_destroy(uintptr_t owner);
HRESULT ql_dx12_buffer_copy(uintptr_t owner,uint64_t offset,uint32_t bytes,BOOL write,void *data);

BOOL ql_dx12_buffer_handle(uintptr_t owner,VkDevice expected,VkBuffer *buffer);

/* The Rust/native heap owner bounds map references and pins device + buffer.
 * Map is idempotent; Unmap ends the actual map once the last Rust lease leaves.
 * No transfer may reference a mapped allocation in this bounded native stage.
 * External CPU pointer users must serialize with every CPU copy/retirement. */
HRESULT ql_dx12_buffer_map(uintptr_t owner, void **pointer);
void ql_dx12_buffer_unmap(uintptr_t owner);

HRESULT ql_dx12_buffer_prepare_native(VkDevice device,PFN_vkGetDeviceProcAddr get,uint64_t bytes,uint32_t kind,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements);
HRESULT ql_dx12_buffer_prepare_native_shared(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,VkInstance instance,PFN_vkGetInstanceProcAddr get_instance,
    uint64_t bytes,uint32_t kind,uintptr_t *owner,QLDX12_BUFFER_REQUIREMENTS *requirements);
BOOL ql_dx12_buffer_index_handle(uintptr_t owner,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer);

BOOL ql_dx12_buffer_vertex_handle(uintptr_t handle,VkDevice device,uint64_t offset,uint64_t bytes,VkBuffer *buffer);

HRESULT ql_dx12_buffer_address(uintptr_t owner,VkDevice expected,uint64_t offset,uint64_t bytes,uint64_t *address);

BOOL ql_dx12_buffer_uniform_handle(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer *);

/* Exact query-result writer; retained native DEFAULT/READBACK backing only. */
BOOL ql_dx12_buffer_transfer_source(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer *);
BOOL ql_dx12_buffer_transfer_destination(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer *);

BOOL ql_dx12_buffer_indirect_handle(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer *);

BOOL ql_dx12_buffer_storage_handle(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer *);

HRESULT ql_dx12_buffer_prepare_native_capture(VkDevice,PFN_vkGetDeviceProcAddr,uint64_t,uint32_t,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
HRESULT ql_dx12_buffer_prepare_native_shared_capture(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,VkInstance,PFN_vkGetInstanceProcAddr,uint64_t,uint32_t,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
BOOL ql_dx12_buffer_stream_output_handle(uintptr_t,VkDevice,uint64_t,uint64_t,BOOL,VkBuffer*);

HRESULT ql_dx12_buffer_prepare_predicate(VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
BOOL ql_dx12_buffer_predicate_handle(uintptr_t,VkDevice,uint64_t,VkBuffer*);

HRESULT ql_dx12_buffer_predicated_span(uintptr_t,VkDevice,uint64_t,uint64_t,uint64_t*);

/* Exact consumed external buffers, bounded by the owning Rust buffer registry.
 * The parent operation lease pins every owner through recording/submission.
 * Recorded commands keep their existing Rust resource leases until completion. */
typedef struct QLDX12_BUFFER_ACCESS_BATCH {
    uintptr_t owners[QLDX12_BUFFER_CAPACITY];
    uint32_t count;
    HRESULT status;
} QLDX12_BUFFER_ACCESS_BATCH;
HRESULT ql_dx12_buffer_access_add(QLDX12_BUFFER_ACCESS_BATCH *,uintptr_t,VkDevice);
void ql_dx12_buffer_access_barrier(const QLDX12_BUFFER_ACCESS_BATCH *,uint32_t,
    VkCommandBuffer,PFN_vkCmdPipelineBarrier2,BOOL);
void ql_dx12_buffer_access_submitted(const QLDX12_BUFFER_ACCESS_BATCH *,VkResult);

typedef struct QLDX12_HEAP_MEMORY {VkDeviceMemory memory;uint64_t bytes;uint32_t memory_type;BOOL external,imported;} QLDX12_HEAP_MEMORY;
HRESULT ql_dx12_buffer_prepare_native_heap(VkDevice,PFN_vkGetDeviceProcAddr,uint64_t,uint32_t,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
HRESULT ql_dx12_buffer_prepare_native_heap_shared(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,VkInstance,PFN_vkGetInstanceProcAddr,uint64_t,uint32_t,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
HRESULT ql_dx12_buffer_import_heap_shared(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,VkInstance,PFN_vkGetInstanceProcAddr,uint32_t,const QLDX12_BUFFER_SHARED_ALLOCATION*,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
HRESULT ql_dx12_buffer_retain_heap_memory(uintptr_t,VkDevice,QLDX12_HEAP_MEMORY*);

VkFormat ql_dx12_buffer_srv_format(uint32_t);
VkFormat ql_dx12_buffer_uav_format(uint32_t);
BOOL ql_dx12_buffer_storage_texel_handle(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer*);
BOOL ql_dx12_buffer_texel_handle(uintptr_t,VkDevice,uint64_t,uint64_t,VkBuffer*);

UINT ql_dx12_buffer_srv_vk_bytes(VkFormat);

/* Non-null typed buffer OOB defaults for missing native format components. */
UINT ql_dx12_buffer_srv_vk_default_ones(VkFormat);

/* Borrowed immutable allocation facts; caller retains the actual buffer owner. */
BOOL ql_dx12_buffer_memory_allocation(uintptr_t,uint64_t*,uint32_t*);

/* Existing token owner for virtual storage; no VkDeviceMemory allocation. */
HRESULT ql_dx12_buffer_prepare_sparse(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,VkInstance,PFN_vkGetInstanceProcAddr,uint64_t,BOOL,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
HRESULT ql_dx12_buffer_prepare_native_full_heap(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,VkInstance,PFN_vkGetInstanceProcAddr,uint64_t,BOOL,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*);
HRESULT ql_dx12_buffer_sparse_binding(uintptr_t,uintptr_t,VkDevice,uint64_t,uint64_t,uint64_t,VkSparseMemoryBind*);
BOOL ql_dx12_buffer_is_sparse(uintptr_t);

typedef struct QLDX12_SPARSE_BIND {uint64_t offset,heap,heap_offset,bytes;} QLDX12_SPARSE_BIND;
_Static_assert(sizeof(QLDX12_SPARSE_BIND)==32,"paired sparse bind facts");
