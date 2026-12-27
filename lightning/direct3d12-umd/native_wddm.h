/*
 * Module: lightning.direct3d12_umd.native_wddm
 * Purpose: Keep adapter-owned WDDM callbacks and returned queue/allocation handles.
 * Created: 2026-11-18
 */
#pragma once
#include <windows.h>
#include <d3d9types.h>
#include <d3dumddi.h>
#include <stdint.h>
#include <d3d12umddi.h>
#include "../guest-vulkan/native_context.h"
#include "native_submit.h"
#include "native_resource_contract.h"
#include "resource_contract.h"

typedef struct QLDX12_WDDM_QUEUE_CALLBACKS {
    uintptr_t create_context;
    uintptr_t destroy_context;
    uintptr_t create_paging_queue;
    uintptr_t destroy_paging_queue;
    QLDX12_NATIVE_SUBMIT_CALLBACKS submit;
} QLDX12_WDDM_QUEUE_CALLBACKS;

typedef struct QLDX12_WDDM_QUEUE_INFO {
    HANDLE context;
    D3DKMT_HANDLE paging_queue;
    D3DKMT_HANDLE paging_fence;
} QLDX12_WDDM_QUEUE_INFO;

/* Returned handles are borrowed until explicit retirement. A failed destroy
 * retains runtime queue ownership and must be retried before releasing it. */
typedef HRESULT (APIENTRY *QLDX12_PREPARE_NATIVE_PAGING_QUEUE)(D3D12DDI_HCOMMANDQUEUE,
    UINT bytes, QLDX12_WDDM_QUEUE_INFO *output);

HRESULT ql_dx12_wddm_context_create(const QLDX12_WDDM_QUEUE_CALLBACKS *callbacks,
    uintptr_t runtime_queue, uintptr_t adapter, uintptr_t *output);
/* Optional internal CPU wait; the original factories and callback frames stay valid. */
HRESULT ql_dx12_wddm_context_create_with_wait(const QLDX12_WDDM_QUEUE_CALLBACKS*,
    uintptr_t wait_cpu,uintptr_t runtime_queue,uintptr_t adapter,uintptr_t *output);
HRESULT ql_dx12_native_submit_create_with_wait(const QLDX12_WDDM_QUEUE_CALLBACKS*,
    uintptr_t wait_cpu,const QLDX12_NATIVE_QUEUE_EXPORTS*,const QLV_NATIVE_CONTEXT*,
    uintptr_t runtime_queue,HANDLE *context,uintptr_t *output);
HRESULT ql_dx12_native_submit_create(const QLDX12_WDDM_QUEUE_CALLBACKS*,
    const QLDX12_NATIVE_QUEUE_EXPORTS*,const QLV_NATIVE_CONTEXT*,uintptr_t runtime_queue,
    HANDLE *context,uintptr_t *output);
HRESULT ql_dx12_wddm_submission_begin(uintptr_t queue);
HRESULT ql_dx12_wddm_submission_begin_history(uintptr_t queue,UINT count,const QLDX12_NATIVE_HISTORY_MARKER *markers);
void ql_dx12_wddm_submission_end(uintptr_t queue);
HRESULT ql_dx12_wddm_fence_signal_gpu(uintptr_t queue,uint32_t sync_object,uint64_t value);
HRESULT ql_dx12_wddm_fence_wait_gpu(uintptr_t queue,uint32_t sync_object,uint64_t value);
HRESULT ql_dx12_wddm_paging_prepare(uintptr_t queue, QLDX12_WDDM_QUEUE_INFO *output);
HRESULT ql_dx12_wddm_queue_close(uintptr_t queue);

HRESULT APIENTRY ql_dx12_native_ddi_prepare_paging(D3D12DDI_HCOMMANDQUEUE queue,
    UINT bytes, QLDX12_WDDM_QUEUE_INFO *output);


typedef struct QLDX12_WDDM_RESOURCE_CALLBACKS {
    uintptr_t allocate;
    uintptr_t deallocate;
    uintptr_t register_buffers;
    uintptr_t create_paging;
    uintptr_t destroy_paging;
    uintptr_t map_gpuva;
    uintptr_t free_gpuva;
    uintptr_t make_resident;
    uintptr_t evict;
    uintptr_t offer;
    uintptr_t reclaim;
    uintptr_t deallocate2;
    uintptr_t reserve_gpuva;
    uintptr_t wait_cpu;
} QLDX12_WDDM_RESOURCE_CALLBACKS;

HRESULT ql_dx12_wddm_bind_image(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device, uint32_t shared_id, uint64_t bytes, uintptr_t *output);
HRESULT ql_dx12_wddm_bind_buffer(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device, uint32_t shared_id, uint64_t bytes, uint64_t logical_bytes, uint32_t writable, uintptr_t *output);
HRESULT ql_dx12_wddm_bind_native_buffer(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uintptr_t runtime_resource,uint32_t shared_id,
    const QLDX12_NR_SHAPE *shape,const QLDX12_BUFFER_SHARED_ALLOCATION *facts,
    uint32_t writable,uintptr_t *output);
HRESULT ql_dx12_wddm_open_native_buffer(const QLDX12_WDDM_RESOURCE_CALLBACKS *,uintptr_t,
    uintptr_t,uint32_t,uint32_t,uint64_t,uint32_t,uintptr_t *);
HRESULT ql_dx12_wddm_reserve_resource(const QLDX12_WDDM_RESOURCE_CALLBACKS *,uintptr_t,uint64_t,uintptr_t *);
HRESULT ql_dx12_wddm_map_reserved(uintptr_t,uint32_t,uint64_t,uint64_t,uint32_t *);
HRESULT ql_dx12_wddm_poll_reserved(uintptr_t);
HRESULT ql_dx12_wddm_unbind_image(uintptr_t owner);
D3DKMT_HANDLE ql_dx12_wddm_image_allocation(uintptr_t owner);
uint64_t ql_dx12_wddm_resource_gpuva(uintptr_t owner);

#include "native_image_contract.h"
HRESULT ql_dx12_wddm_bind_native_image(const QLDX12_WDDM_RESOURCE_CALLBACKS *,uintptr_t,uintptr_t,uint32_t,
    const QLDX12_NI_HEAP *,const QLDX12_NI_SHAPE *,const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *,uintptr_t *);

HRESULT ql_dx12_wddm_open_native_image(const QLDX12_WDDM_RESOURCE_CALLBACKS *,uintptr_t,uintptr_t,
    uint32_t,uint32_t,uint64_t,uintptr_t *);

/* Close runtime-bound handles now;retain callback-free receipt backing. */
HRESULT ql_dx12_wddm_queue_detach_runtime(uintptr_t);
HRESULT ql_dx12_native_submit_detach_runtime(uintptr_t);

HRESULT ql_dx12_wddm_present_context(uintptr_t queue,uintptr_t *context);
