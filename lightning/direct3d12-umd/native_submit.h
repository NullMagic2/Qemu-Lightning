/* Native Windows scheduling adapter. The context and its immutable resident
 * launch buffer live until acknowledged context destruction. A staged payload
 * is accepted only by the real runtime SubmitCommand callback. */
#pragma once
#include <windows.h>
#include <stdint.h>
#include "../guest-vulkan/native_queue_submit.h"
#include "../guest-vulkan/native_job.h"
typedef VkResult (VKAPI_PTR *QLDX12_SCHEDULED_SUBMIT)(VkQueue,uint32_t,const VkSubmitInfo2*,VkFence,QLV_NATIVE_QUEUE_SCHEDULE,void*);
typedef VkResult (VKAPI_PTR *QLDX12_SCHEDULED_SPARSE)(VkQueue,uint32_t,const VkBindSparseInfo*,VkFence,QLV_NATIVE_QUEUE_SCHEDULE,void*);
typedef VkResult (VKAPI_PTR *QLDX12_STAGE_BATCH)(const QLV_NATIVE_QUEUE_BATCH*,uint64_t,uint64_t*);
typedef VkResult (VKAPI_PTR *QLDX12_CANCEL_BATCH)(QLV_NATIVE_SESSION*,uint64_t,uint64_t);
typedef struct QLDX12_NATIVE_QUEUE_EXPORTS {
    QLDX12_SCHEDULED_SUBMIT submit;
    QLDX12_STAGE_BATCH stage;
    QLDX12_CANCEL_BATCH cancel;
    QLDX12_SCHEDULED_SPARSE sparse;
} QLDX12_NATIVE_QUEUE_EXPORTS;
typedef struct QLDX12_NATIVE_SUBMIT_CALLBACKS {
    uintptr_t runtime_device,submit_command,allocate,deallocate2,lock2,unlock2;
    uintptr_t create_paging,destroy_paging,map_gpuva,free_gpuva,make_resident;
    uintptr_t signal_gpu,wait_gpu;
} QLDX12_NATIVE_SUBMIT_CALLBACKS;
HRESULT ql_dx12_native_submit_ensure_context(uintptr_t owner);
HRESULT ql_dx12_native_submit_signal_gpu(uintptr_t owner,uint32_t sync_object,uint64_t value);
HRESULT ql_dx12_native_submit_wait_gpu(uintptr_t owner,uint32_t sync_object,uint64_t value);
HRESULT ql_dx12_native_history_prepare(uintptr_t owner,UINT blob,UINT64 bytes,UINT *sequence,uintptr_t *binding);
HRESULT ql_dx12_native_history_release(uintptr_t binding,BOOL completed);

#include "native_command_contract.h"
HRESULT ql_dx12_native_submit_begin_history(uintptr_t owner,UINT count,const QLDX12_NATIVE_HISTORY_MARKER *markers);
HRESULT ql_dx12_native_submit_begin(uintptr_t owner);
void ql_dx12_native_submit_end(uintptr_t owner);
/* Destroy is retryable and requires acknowledged context destruction first. */
HRESULT ql_dx12_native_submit_destroy(uintptr_t owner);
