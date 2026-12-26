/*
 * Module: lightning.direct3d12_umd.native_dispatch
 * Purpose: Negotiate a scoped adapter through genuine R0 WDK table layouts.
 * Created: 2026-11-18
 */
#pragma once
#include "native_objects.h"

#define QLDX12_R0_DISPATCH_VERSION 1u
#define QLDX12_R0_WDDM_VERSION 2u

/* Sampling/UAV optimization hints do not change the allocation contract. The
 * selected usage flags already cover these roles. Primary and deterministic
 * layouts need separate guarantees and are not implied by this path. */
static inline BOOL ql_dx12_r0_allocation_hints(D3D12DDI_RESOURCE_OPTIMIZATION_FLAGS flags)
{
    return ((UINT)flags & ~(UINT)(D3D12DDI_RESOURCE_OPTIMIZATION_FLAG_SHADER_RESOURCE |
        D3D12DDI_RESOURCE_OPTIMIZATION_FLAG_UNORDERED_ACCESS)) == 0;
}

typedef HRESULT (APIENTRY *QLDX12_OPEN_NATIVE_ADAPTER_R0)(UINT version, D3D12DDIARG_OPENADAPTER *args);

HRESULT ql_dx12_native_fill_r0(D3D12DDI_HADAPTER adapter, D3D12DDI_TABLE_TYPE type,
    void *table, SIZE_T bytes, UINT table_index, D3D12DDI_HRTTABLE runtime_table);
void ql_dx12_native_r0_core_pipelines(D3D12DDI_DEVICE_FUNCS_CORE_0003 *table);
void ql_dx12_native_r0_core_commands(D3D12DDI_DEVICE_FUNCS_CORE_0003 *table);
void ql_dx12_native_r0_recording(D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *table);
void ql_dx12_native_r0_queue(D3D12DDI_COMMAND_QUEUE_FUNCS_CORE_0001 *table);

HRESULT APIENTRY ql_dx12_r0_resources_retire_pair(D3D12DDI_HDEVICE, D3D12DDI_HHEAP, D3D12DDI_HRESOURCE);
HRESULT APIENTRY ql_dx12_r0_images_retire_pair(D3D12DDI_HDEVICE, D3D12DDI_HHEAP, D3D12DDI_HRESOURCE);
uint32_t ql_dx12_native_pair_backing(uintptr_t device, uint64_t device_cookie,
    uintptr_t heap, uint64_t heap_cookie, uintptr_t resource, uint64_t resource_cookie);

D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_resources_public_sizes(D3D12DDI_HDEVICE,
    const D3D12DDIARG_CREATEHEAP_0001 *, const D3D12DDIARG_CREATERESOURCE_0003 *);
HRESULT APIENTRY ql_dx12_r0_resources_create_public_pair(D3D12DDI_HDEVICE, const D3D12DDIARG_CREATEHEAP_0001 *,
    D3D12DDI_HHEAP, D3D12DDI_HRTRESOURCE, const D3D12DDIARG_CREATERESOURCE_0003 *, const D3D12DDI_CLEAR_VALUES *, D3D12DDI_HRESOURCE);
D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_resources_private_sizes(D3D12DDI_HDEVICE,
    const D3D12DDIARG_CREATEHEAP_0001 *, const D3D12DDIARG_CREATERESOURCE_0003 *);
HRESULT APIENTRY ql_dx12_r0_resources_create_pair(D3D12DDI_HDEVICE, const D3D12DDIARG_CREATEHEAP_0001 *,
    D3D12DDI_HHEAP, D3D12DDI_HRTRESOURCE, const D3D12DDIARG_CREATERESOURCE_0003 *,
    const D3D12DDI_CLEAR_VALUES *, D3D12DDI_HRESOURCE);

D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_images_private_sizes(D3D12DDI_HDEVICE,
    const D3D12DDIARG_CREATEHEAP_0001 *, const D3D12DDIARG_CREATERESOURCE_0003 *);
HRESULT APIENTRY ql_dx12_r0_images_create_pair(D3D12DDI_HDEVICE, const D3D12DDIARG_CREATEHEAP_0001 *,
    D3D12DDI_HHEAP, D3D12DDI_HRTRESOURCE, const D3D12DDIARG_CREATERESOURCE_0003 *,
    const D3D12DDI_CLEAR_VALUES *, D3D12DDI_HRESOURCE);

void APIENTRY ql_dx12_r0_images_public_allocation_info(D3D12DDI_HDEVICE, const D3D12DDIARG_CREATERESOURCE_0003 *,
    D3D12DDI_RESOURCE_OPTIMIZATION_FLAGS, UINT64, UINT, D3D12DDI_RESOURCE_ALLOCATION_INFO *);
D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_images_public_sizes(D3D12DDI_HDEVICE,
    const D3D12DDIARG_CREATEHEAP_0001 *, const D3D12DDIARG_CREATERESOURCE_0003 *);
HRESULT APIENTRY ql_dx12_r0_images_public_create(D3D12DDI_HDEVICE, const D3D12DDIARG_CREATEHEAP_0001 *,
    D3D12DDI_HHEAP, D3D12DDI_HRTRESOURCE, const D3D12DDIARG_CREATERESOURCE_0003 *,
    const D3D12DDI_CLEAR_VALUES *, D3D12DDI_HRESOURCE);
