/*
 * Module: lightning.direct3d12_umd.native_wddm
 * Purpose: Invoke exact R0 WDDM2 queue and allocation callbacks outside policy locks.
 * Created: 2026-11-18
 * Architecture: Rust serializes the native queue lifetime. This owner retains
 * only successful OS handles and consumes them after acknowledged destruction.
 */
#include "native_wddm.h"

_Static_assert(sizeof(QLDX12_WDDM_QUEUE_CALLBACKS) == 17 * sizeof(uintptr_t),
    "scalar Rust and WDK callback layouts agree");

typedef struct WDDM_QUEUE {
    D3D12DDI_HRTCOMMANDQUEUE runtime;
    PFND3D12DDI_DESTROYCONTEXT_CB destroy_context;
    PFND3D12DDI_CREATEPAGINGQUEUE_CB create_paging_queue;
    PFND3D12DDI_DESTROYPAGINGQUEUE_CB destroy_paging_queue;
    HANDLE paging_device;
    PFND3DDDI_CREATEPAGINGQUEUECB create_device_paging;
    PFND3DDDI_DESTROYPAGINGQUEUECB destroy_device_paging;
    QLDX12_WDDM_QUEUE_INFO handles;
    BOOL paging_ready;
    QLV_NATIVE_CONTEXT binding;
    uintptr_t submit_owner;
    BOOL scheduled;
    BOOL runtime_detached;
} WDDM_QUEUE;

extern HRESULT ql_dx12_native_queue_binding(uintptr_t adapter,QLV_NATIVE_CONTEXT *binding);
extern HRESULT ql_dx12_native_queue_exports(uintptr_t adapter,QLDX12_NATIVE_QUEUE_EXPORTS *exports);

PFND3D12DDI_CREATECONTEXT_CB ql_dx12_wddm_legacy_create_context_cb = NULL;

HRESULT ql_dx12_wddm_context_create(const QLDX12_WDDM_QUEUE_CALLBACKS *callbacks,
    uintptr_t runtime_queue, uintptr_t adapter, uintptr_t *output)
{
    return ql_dx12_wddm_context_create_with_wait(callbacks,0,runtime_queue,adapter,output);
}
HRESULT ql_dx12_wddm_context_create_with_wait(const QLDX12_WDDM_QUEUE_CALLBACKS *callbacks,
    uintptr_t wait_cpu,uintptr_t runtime_queue,uintptr_t adapter,uintptr_t *output)
{
    WDDM_QUEUE *queue = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*queue));
    D3DDDICB_CREATECONTEXTVIRTUAL args = {0};
    HRESULT status;

    if (!queue) {
        return E_OUTOFMEMORY;
    }

    queue->runtime.handle = (void *)runtime_queue;
    queue->destroy_context = (PFND3D12DDI_DESTROYCONTEXT_CB)callbacks->destroy_context;
    queue->create_paging_queue = (PFND3D12DDI_CREATEPAGINGQUEUE_CB)callbacks->create_paging_queue;
    queue->destroy_paging_queue = (PFND3D12DDI_DESTROYPAGINGQUEUE_CB)callbacks->destroy_paging_queue;
    if (!queue->create_paging_queue || !queue->destroy_paging_queue) {
        queue->paging_device = (HANDLE)callbacks->submit.runtime_device;
        queue->create_device_paging = (PFND3DDDI_CREATEPAGINGQUEUECB)callbacks->submit.create_paging;
        queue->destroy_device_paging = (PFND3DDDI_DESTROYPAGINGQUEUECB)callbacks->submit.destroy_paging;
        if (!queue->paging_device || !queue->create_device_paging || !queue->destroy_device_paging) {
            HeapFree(GetProcessHeap(),0,queue);
            return E_INVALIDARG;
        }
    }
    status=ql_dx12_native_queue_binding(adapter,&queue->binding);
    if(FAILED(status) && (callbacks->submit.submit_command || status != E_NOINTERFACE)){
        HeapFree(GetProcessHeap(),0,queue);return status;
    }
    BOOL has_binding = SUCCEEDED(status);
    if(callbacks->submit.submit_command){
        queue->scheduled=TRUE;
        QLDX12_NATIVE_QUEUE_EXPORTS exports;
        status=ql_dx12_native_queue_exports(adapter,&exports);
        if(status==S_OK)status=ql_dx12_native_submit_create_with_wait(callbacks,wait_cpu,&exports,&queue->binding,
            runtime_queue,&queue->handles.context,&queue->submit_owner);
        if(status!=S_OK){HeapFree(GetProcessHeap(),0,queue);return status;}
    }
    /* Input only: Dxgkrnl copies identity to the KMD. Never expect context
     * private bytes to carry output handles or pointers back to the UMD. */
    args.NodeOrdinal = 0;
    args.EngineAffinity = 0;
    if (has_binding) {
        args.pPrivateDriverData=&queue->binding;
        args.PrivateDriverDataSize=sizeof(queue->binding);
    }
    status = ((PFND3D12DDI_CREATECONTEXTVIRTUAL_CB)callbacks->create_context)(queue->runtime, &args);
    if ((status != S_OK || !args.hContext) && !has_binding) {
        D3DDDICB_CREATECONTEXTVIRTUAL a2 = {0};
        a2.NodeOrdinal = 0; a2.EngineAffinity = 0; a2.Flags.NoKmdAccess = 1;
        status = ((PFND3D12DDI_CREATECONTEXTVIRTUAL_CB)callbacks->create_context)(queue->runtime, &a2);
        if (status == S_OK && a2.hContext) args = a2;
    }
    if ((status != S_OK || !args.hContext) && !has_binding) {
        D3DDDICB_CREATECONTEXTVIRTUAL a3 = {0};
        a3.NodeOrdinal = 0; a3.EngineAffinity = 0; a3.Flags.SynchronizationOnly = 1;
        status = ((PFND3D12DDI_CREATECONTEXTVIRTUAL_CB)callbacks->create_context)(queue->runtime, &a3);
        if (status == S_OK && a3.hContext) args = a3;
    }
    if ((status != S_OK || !args.hContext) && !has_binding && ql_dx12_wddm_legacy_create_context_cb) {
        D3DDDICB_CREATECONTEXT legacy = {0};
        legacy.NodeOrdinal = 0;
        legacy.EngineAffinity = 1;
        status = ql_dx12_wddm_legacy_create_context_cb(queue->runtime, &legacy);
        if (status == S_OK && legacy.hContext) args.hContext = legacy.hContext;
    }
    if (status != S_OK || !args.hContext) {
        if (!callbacks->submit.submit_command) {
            queue->handles.context = NULL;
            *output = (uintptr_t)queue;
            return S_OK;
        }
        (void)ql_dx12_native_submit_destroy(queue->submit_owner);
        HeapFree(GetProcessHeap(), 0, queue);
        return FAILED(status) ? status : E_FAIL;
    }

    queue->handles.context = args.hContext;
    *output = (uintptr_t)queue;
    return S_OK;
}

HRESULT ql_dx12_wddm_submission_begin(uintptr_t storage)
{
    WDDM_QUEUE *queue=(void*)storage;
    return queue && queue->submit_owner ? ql_dx12_native_submit_begin(queue->submit_owner) : S_OK;
}
HRESULT ql_dx12_wddm_submission_begin_history(uintptr_t storage,UINT count,const QLDX12_NATIVE_HISTORY_MARKER *markers)
{
    WDDM_QUEUE *queue=(void*)storage;
    return queue && queue->submit_owner ? ql_dx12_native_submit_begin_history(queue->submit_owner,count,markers) : S_OK;
}
void ql_dx12_wddm_submission_end(uintptr_t storage)
{
    WDDM_QUEUE *queue=(void*)storage;
    if(queue && queue->submit_owner)ql_dx12_native_submit_end(queue->submit_owner);
}

HRESULT ql_dx12_wddm_fence_signal_gpu(uintptr_t storage,uint32_t sync_object,uint64_t value)
{
    WDDM_QUEUE *queue=(void*)storage;
    if(!queue || queue->runtime_detached || !queue->submit_owner)return S_FALSE;
    return ql_dx12_native_submit_signal_gpu(queue->submit_owner,sync_object,value);
}

HRESULT ql_dx12_wddm_fence_wait_gpu(uintptr_t storage,uint32_t sync_object,uint64_t value)
{
    WDDM_QUEUE *queue=(void*)storage;
    if(!queue || queue->runtime_detached || !queue->submit_owner)return S_FALSE;
    return ql_dx12_native_submit_wait_gpu(queue->submit_owner,sync_object,value);
}

static HRESULT close_paging(WDDM_QUEUE *queue)
{
    D3DDDI_DESTROYPAGINGQUEUE args = {queue->handles.paging_queue};
    HRESULT status;

    if (!args.hPagingQueue) {
        return S_OK;
    }
    status = queue->destroy_device_paging ? queue->destroy_device_paging(queue->paging_device, &args) :
        queue->destroy_paging_queue(queue->runtime, &args);
    if (status == S_OK) {
        queue->handles.paging_queue = 0;
        queue->handles.paging_fence = 0;
        queue->paging_ready = FALSE;
    }
    return status == S_OK || FAILED(status) ? status : DXGI_ERROR_WAS_STILL_DRAWING;
}

HRESULT ql_dx12_wddm_paging_prepare(uintptr_t storage, QLDX12_WDDM_QUEUE_INFO *output)
{
    WDDM_QUEUE *queue = (void *)storage;
    D3DDDICB_CREATEPAGINGQUEUE args = {0};
    HRESULT status;

    if(queue->submit_owner){
        status=ql_dx12_native_submit_ensure_context(queue->submit_owner);
        if(status!=S_OK)return status;
    }
    if (queue->paging_ready) {
        *output = queue->handles;
        return S_OK;
    }
    /* A successful callback can give a handle with unusable fence metadata.
     * Retain it through a failed cleanup and retry before any new request. */
    status = close_paging(queue);
    if (FAILED(status)) {
        return status;
    }

    args.Priority = D3DDDI_PAGINGQUEUE_PRIORITY_NORMAL;
    status = queue->create_device_paging ? queue->create_device_paging(queue->paging_device, &args) :
        queue->create_paging_queue(queue->runtime, &args);
    if (status != S_OK) {
        /* Outputs have no ownership meaning without acknowledged creation. */
        return FAILED(status) ? status : E_FAIL;
    }
    queue->handles.paging_queue = args.hPagingQueue;
    if (!args.hPagingQueue || !args.hSyncObject || !args.FenceValueCPUVirtualAddress ||
        (uintptr_t)args.FenceValueCPUVirtualAddress % sizeof(UINT64)) {
        return E_FAIL;
    }
    queue->handles.paging_fence = args.hSyncObject;
    queue->paging_ready = TRUE;
    *output = queue->handles;
    return S_OK;
}

static HRESULT acknowledged_context_close(HRESULT status)
{return status==S_OK || FAILED(status)?status:DXGI_ERROR_WAS_STILL_DRAWING;}
/* Runtime queue handles expire when the void destructor returns. Close all
 * OS ownership while that handle is valid;the receipt may retain this small
 * backing until actual Vulkan completion,but cannot call the old runtime. */
HRESULT ql_dx12_wddm_queue_detach_runtime(uintptr_t storage)
{
    WDDM_QUEUE *queue=(void*)storage;if(!queue || queue->runtime_detached)return S_OK;
    HRESULT status;
    if(!queue->scheduled){status=close_paging(queue);if(status!=S_OK)return status;}
    if(queue->handles.context){
        const D3DDDICB_DESTROYCONTEXT args={queue->handles.context};
        status=queue->destroy_context(queue->runtime,&args);
        if(status!=S_OK)return acknowledged_context_close(status);
        queue->handles.context=NULL;
    }
    if(queue->scheduled){
        status=ql_dx12_native_submit_detach_runtime(queue->submit_owner);if(status!=S_OK)return status;
        status=close_paging(queue);if(status!=S_OK)return status;
    }
    queue->runtime.handle=NULL;queue->runtime_detached=TRUE;return S_OK;
}
HRESULT ql_dx12_wddm_queue_close(uintptr_t storage)
{
    WDDM_QUEUE *queue = (void *)storage;
    HRESULT status;

    if (!queue) {
        return S_OK;
    }
    if(queue->runtime_detached){
        status=ql_dx12_native_submit_destroy(queue->submit_owner);if(status!=S_OK)return status;
        HeapFree(GetProcessHeap(),0,queue);return S_OK;
    }
    if(queue->scheduled){
        if(queue->handles.context){
            const D3DDDICB_DESTROYCONTEXT args={queue->handles.context};
            status=queue->destroy_context(queue->runtime,&args);
            if(status!=S_OK)return acknowledged_context_close(status);
            queue->handles.context=NULL;
        }
        status=ql_dx12_native_submit_destroy(queue->submit_owner);
        if(status!=S_OK)return status;
        queue->submit_owner=0;
        status=close_paging(queue);
        if(status!=S_OK)return status;
        HeapFree(GetProcessHeap(),0,queue);return S_OK;
    }
    status = close_paging(queue);
    if (FAILED(status)) {
        return status;
    }

    D3DDDICB_DESTROYCONTEXT args = {queue->handles.context};

    status = queue->destroy_context(queue->runtime, &args);
    if (status == S_OK) {
        HeapFree(GetProcessHeap(), 0, queue);
    }
    return status == S_OK || FAILED(status) ? status : DXGI_ERROR_WAS_STILL_DRAWING;
}



HRESULT ql_dx12_wddm_present_context(uintptr_t storage,uintptr_t *context)
{
    WDDM_QUEUE *queue=(void*)storage;
    if(!queue || queue->runtime_detached || !context)return E_INVALIDARG;
    if(!queue->handles.context && queue->submit_owner){
        HRESULT status=ql_dx12_native_submit_ensure_context(queue->submit_owner);
        if(status!=S_OK)return status;
    }
    if(!queue->handles.context)return E_INVALIDARG;
    *context=(uintptr_t)queue->handles.context;return S_OK;
}
