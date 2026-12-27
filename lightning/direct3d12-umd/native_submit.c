/* Exact Windows callback adapter for native scheduled submissions. A queue has
 * one immutable resident launch allocation; each submission's copied private
 * ticket selects its separately owned kernel payload. Context destruction is
 * the OS barrier before freeing that allocation or trusting Vulkan idle. */
#include "native_wddm.h"
#include "backend_queue.h"
#include "graphics_policy.h"
#include "../graphics-driver/native_history.h"

typedef struct NATIVE_TICKET {
    D3DKMT_HANDLE allocation,paging,paging_sync;
    const volatile UINT64 *paging_value;
    UINT64 gpu;
    BOOL locked,pending,ready;
} NATIVE_TICKET;
typedef struct NATIVE_HISTORY_BINDING NATIVE_HISTORY_BINDING;
typedef struct NATIVE_SUBMIT {
    struct NATIVE_SUBMIT *next;
    QLDX12_WDDM_QUEUE_CALLBACKS callbacks;
    PFND3DDDI_WAITFORSYNCHRONIZATIONOBJECTFROMCPUCB wait_cpu;
    QLDX12_NATIVE_QUEUE_EXPORTS exports;
    QLV_NATIVE_CONTEXT binding;
    D3D12DDI_HRTCOMMANDQUEUE runtime;
    HANDLE *context;
    NATIVE_TICKET ticket;
    NATIVE_HISTORY_BINDING *history;
    D3DDDI_BATCHEDMARKERDATA *markers;
    UINT marker_count;
    DWORD thread,sequence;
    BOOL active,faulted;
} NATIVE_SUBMIT;
struct NATIVE_HISTORY_BINDING {
    NATIVE_SUBMIT *owner;
    D3DKMT_HANDLE allocation;
    UINT sequence;
    BOOL submitted,completed;
};
static UINT next_sequence(UINT current){UINT value=(current+1)|0x80000000u;return value==0x80000000u?value+1:value;}
static HRESULT release_history_allocation(NATIVE_HISTORY_BINDING *history)
{
    if(!history->allocation)return S_OK;
    NATIVE_SUBMIT *owner=history->owner;
    D3DDDICB_DEALLOCATE2 args={0};args.NumAllocations=1;args.HandleList=&history->allocation;
    args.Flags.SynchronousDestroy=1;
    HRESULT status=((PFND3DDDI_DEALLOCATE2CB)owner->callbacks.submit.deallocate2)(
        (HANDLE)owner->callbacks.submit.runtime_device,&args);
    if(status!=S_OK)return FAILED(status)?status:DXGI_ERROR_WAS_STILL_DRAWING;
    history->allocation=0;return S_OK;
}
HRESULT ql_dx12_native_history_release(uintptr_t handle,BOOL completed)
{
    NATIVE_HISTORY_BINDING *history=(void*)handle;if(!history)return S_OK;
    history->completed|=completed;
    if(history->owner){
        NATIVE_SUBMIT *owner=history->owner;
        if(history->submitted && !history->completed && *owner->context)return DXGI_ERROR_WAS_STILL_DRAWING;
        HRESULT status=release_history_allocation(history);if(status!=S_OK)return status;
        owner->history=NULL;history->owner=NULL;
    }
    HeapFree(GetProcessHeap(),0,history);return S_OK;
}
static HRESULT detach_history(NATIVE_SUBMIT *owner)
{
    NATIVE_HISTORY_BINDING *history=owner->history;if(!history)return S_OK;
    HRESULT status=release_history_allocation(history);if(status!=S_OK)return status;
    /* The backend still owns the binding and Vulkan backing. It can retire
     * them after this runtime/context owner has acknowledged detachment. */
    history->owner=NULL;owner->history=NULL;return S_OK;
}
static HRESULT prepare_history(void *owner,UINT blob,UINT64 bytes,UINT *sequence,uintptr_t *binding)
{return ql_dx12_native_history_prepare((uintptr_t)owner,blob,bytes,sequence,binding);}

_Static_assert(sizeof(QLV_NATIVE_LAUNCH_PACKET)==32,"resident native launch ABI");
_Static_assert(sizeof(QLDX12_NATIVE_SUBMIT_CALLBACKS)==13*sizeof(uintptr_t),"copied native submit callbacks");
static SRWLOCK scopes_lock=SRWLOCK_INIT;
static NATIVE_SUBMIT *scopes;
static VkResult submit_native(void*,VkQueue,uint32_t,const VkSubmitInfo2*,VkFence);
static HRESULT drain_native(void*);
static VkResult sparse_native(void*,VkQueue,uint32_t,const VkBindSparseInfo*,VkFence);

/* Intrusive active scopes avoid a CRT TLS dependency or per-thread slot leaks.
 * No runtime/Vulkan operation occurs under this lock. The Rust queue operation
 * retains each owner until its same-thread scope exits. */
static BOOL current_scope(QLDX12_QUEUE_SUBMIT_SCOPE *out)
{
    const DWORD thread=GetCurrentThreadId();BOOL found=FALSE;
    AcquireSRWLockShared(&scopes_lock);
    for(NATIVE_SUBMIT *owner=scopes;owner;owner=owner->next)
        if(owner->thread==thread){
            *out=(QLDX12_QUEUE_SUBMIT_SCOPE){submit_native,drain_native,owner,prepare_history,ql_dx12_native_history_release,sparse_native};found=TRUE;break;
        }
    ReleaseSRWLockShared(&scopes_lock);return found;
}
static HRESULT acknowledged(HRESULT status)
{return status==S_OK || FAILED(status) ? status : DXGI_ERROR_WAS_STILL_DRAWING;}
static VkResult vk_result(HRESULT status)
{
    if(status==S_OK)return VK_SUCCESS;
    if(status==E_OUTOFMEMORY || status==DXGI_ERROR_WAS_STILL_DRAWING)return VK_ERROR_OUT_OF_DEVICE_MEMORY;
    return VK_ERROR_DEVICE_LOST;
}
HRESULT ql_dx12_native_submit_create(const QLDX12_WDDM_QUEUE_CALLBACKS *callbacks,
    const QLDX12_NATIVE_QUEUE_EXPORTS *exports,const QLV_NATIVE_CONTEXT *binding,
    uintptr_t runtime_queue,HANDLE *context,uintptr_t *output)
{
    return ql_dx12_native_submit_create_with_wait(callbacks,0,exports,binding,runtime_queue,context,output);
}
HRESULT ql_dx12_native_submit_create_with_wait(const QLDX12_WDDM_QUEUE_CALLBACKS *callbacks,
    uintptr_t wait_cpu,const QLDX12_NATIVE_QUEUE_EXPORTS *exports,const QLV_NATIVE_CONTEXT *binding,
    uintptr_t runtime_queue,HANDLE *context,uintptr_t *output)
{
    const QLDX12_NATIVE_SUBMIT_CALLBACKS *cb=&callbacks->submit;
    if(!output || !context || !runtime_queue || !exports || !exports->submit || !exports->stage || !exports->cancel ||
       !cb->runtime_device || !cb->submit_command || !cb->allocate || !cb->deallocate2 || !cb->lock2 || !cb->unlock2 ||
       !cb->create_paging || !cb->destroy_paging || !cb->map_gpuva || !cb->free_gpuva || !cb->make_resident)
        return E_INVALIDARG;
    NATIVE_SUBMIT *owner=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*owner));
    if(!owner)return E_OUTOFMEMORY;
    HRESULT status=ql_dx12_queue_set_scope_resolver(current_scope);
    if(FAILED(status)){HeapFree(GetProcessHeap(),0,owner);return status;}
    owner->callbacks=*callbacks;owner->exports=*exports;owner->binding=*binding;
    owner->wait_cpu=(PFND3DDDI_WAITFORSYNCHRONIZATIONOBJECTFROMCPUCB)wait_cpu;
    owner->runtime.handle=(void*)runtime_queue;owner->context=context;owner->sequence=0x80000000u;
    *output=(uintptr_t)owner;return S_OK;
}
HRESULT ql_dx12_native_submit_ensure_context(uintptr_t storage)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    if(owner->faulted || !owner->runtime.handle)return DXGI_ERROR_DEVICE_REMOVED;
    if(*owner->context)return S_OK;
    D3DDDICB_CREATECONTEXTVIRTUAL args={0};args.pPrivateDriverData=&owner->binding;
    args.PrivateDriverDataSize=sizeof(owner->binding);
    HRESULT status=((PFND3D12DDI_CREATECONTEXTVIRTUAL_CB)owner->callbacks.create_context)(owner->runtime,&args);
    if(status!=S_OK)return acknowledged(status);
    if(!args.hContext)return E_FAIL;
    *owner->context=args.hContext;return S_OK;
}
HRESULT ql_dx12_native_submit_begin_history(uintptr_t storage,UINT count,const QLDX12_NATIVE_HISTORY_MARKER *markers)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    if(count && !markers)return E_INVALIDARG;
    for(UINT i=0;i<count;++i)if(!markers[i].runtime_list)return E_INVALIDARG;
    HRESULT status=ql_dx12_native_submit_ensure_context(storage);
    if(FAILED(status))return status;
    const DWORD thread=GetCurrentThreadId();
    AcquireSRWLockExclusive(&scopes_lock);
    BOOL busy=owner->active;
    for(NATIVE_SUBMIT *entry=scopes;entry && !busy;entry=entry->next)busy=entry->thread==thread;
    if(!busy){owner->active=TRUE;owner->thread=thread;owner->next=scopes;scopes=owner;}
    ReleaseSRWLockExclusive(&scopes_lock);
    if(busy)return DXGI_ERROR_WAS_STILL_DRAWING;
    if(count){
        const SIZE_T item_bytes=sizeof(D3DDDI_BATCHEDMARKERDATA)+sizeof(UINT);
        if((SIZE_T)count>SIZE_MAX/item_bytes){ql_dx12_native_submit_end(storage);return E_OUTOFMEMORY;}
        D3DDDI_BATCHEDMARKERDATA *data=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)count*item_bytes);
        if(!data){ql_dx12_native_submit_end(storage);return E_OUTOFMEMORY;}
        UINT *lows=(UINT*)(void*)(data+count),groups=0;
        for(UINT i=0;i<count;++i){
            const HANDLE runtime=(HANDLE)(uintptr_t)markers[i].runtime_list;
            const UINT high=(UINT)(markers[i].sequence>>32);
            if(!groups || data[groups-1].hRTCommandListHandle!=runtime || data[groups-1].FirstAPISequenceNumberHigh!=high){
                data[groups]=(D3DDDI_BATCHEDMARKERDATA){runtime,high,0,lows+i};++groups;
            }
            lows[i]=(UINT)markers[i].sequence;++data[groups-1].CompletedAPISequenceNumberLowSize;
        }
        owner->markers=data;owner->marker_count=groups;
    }
    return S_OK;
}
HRESULT ql_dx12_native_submit_begin(uintptr_t storage)
{return ql_dx12_native_submit_begin_history(storage,0,NULL);}
void ql_dx12_native_submit_end(uintptr_t storage)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    D3DDDI_BATCHEDMARKERDATA *markers=NULL;
    AcquireSRWLockExclusive(&scopes_lock);
    if(owner->active && owner->thread==GetCurrentThreadId()){
        markers=owner->markers;owner->markers=NULL;owner->marker_count=0;
        NATIVE_SUBMIT **entry=&scopes;while(*entry && *entry!=owner)entry=&(*entry)->next;
        if(*entry==owner)*entry=owner->next;
        owner->active=FALSE;owner->next=NULL;
    }
    ReleaseSRWLockExclusive(&scopes_lock);
    if(markers)HeapFree(GetProcessHeap(),0,markers);
}
static HRESULT paging_complete(NATIVE_TICKET *ticket,UINT64 target)
{
    const UINT64 value=*ticket->paging_value;MemoryBarrier();
    if(value==UINT64_MAX)return DXGI_ERROR_DEVICE_REMOVED;
    if(value<target)return DXGI_ERROR_WAS_STILL_DRAWING;
    ticket->pending=FALSE;return S_OK;
}
static HRESULT wait_paging(NATIVE_SUBMIT *owner,UINT64 target)
{
    NATIVE_TICKET *ticket=&owner->ticket;
    if(!target || !ticket->paging_value || !ticket->paging_sync)return E_FAIL;
    HRESULT status=paging_complete(ticket,target);
    if(status!=DXGI_ERROR_WAS_STILL_DRAWING)return status;
    if(owner->wait_cpu){
        D3DDDICB_WAITFORSYNCHRONIZATIONOBJECTFROMCPU wait={0};
        wait.ObjectCount=1;wait.ObjectHandleArray=&ticket->paging_sync;wait.FenceValueArray=&target;
        /* NULL event waits on the real OS fence; its CPU mapping is read-only. */
        status=owner->wait_cpu((HANDLE)owner->callbacks.submit.runtime_device,&wait);
        if(status!=S_OK)return acknowledged(status);
        return paging_complete(ticket,target);
    }
    /* Keep the legacy factory's bounded polling fallback. */
    const ULONGLONG started=GetTickCount64();
    do {
        status=paging_complete(ticket,target);
        if(status!=DXGI_ERROR_WAS_STILL_DRAWING)return status;
        Sleep(1);
    } while(GetTickCount64()-started<2000);
    return DXGI_ERROR_WAS_STILL_DRAWING;
}
static HRESULT release_ticket(NATIVE_SUBMIT *owner)
{
    NATIVE_TICKET *ticket=&owner->ticket;
    const QLDX12_NATIVE_SUBMIT_CALLBACKS *cb=&owner->callbacks.submit;
    HANDLE device=(HANDLE)cb->runtime_device;HRESULT status;
    if(ticket->locked){
        const D3DDDICB_UNLOCK2 args={ticket->allocation};
        status=((PFND3DDDI_UNLOCK2CB)cb->unlock2)(device,&args);
        if(status!=S_OK)return acknowledged(status);ticket->locked=FALSE;
    }
    if(ticket->gpu && !ticket->pending){
        const D3DDDICB_FREEGPUVIRTUALADDRESS args={ticket->gpu,QLG_PAGE_BYTES};
        status=((PFND3DDDI_FREEGPUVIRTUALADDRESSCB)cb->free_gpuva)(device,&args);
        if(status!=S_OK)return acknowledged(status);ticket->gpu=0;
    }
    if(ticket->allocation){
        D3DDDICB_DEALLOCATE2 args={0};args.NumAllocations=1;args.HandleList=&ticket->allocation;
        args.Flags.AssumeNotInUse=1;args.Flags.SynchronousDestroy=1;
        status=((PFND3DDDI_DEALLOCATE2CB)cb->deallocate2)(device,&args);
        if(status!=S_OK)return acknowledged(status);
        ticket->allocation=0;ticket->gpu=0;ticket->pending=FALSE;
    }
    if(ticket->paging){
        const D3DDDI_DESTROYPAGINGQUEUE args={ticket->paging};
        status=((PFND3DDDI_DESTROYPAGINGQUEUECB)cb->destroy_paging)(device,&args);
        if(status!=S_OK)return acknowledged(status);
        ticket->paging=0;ticket->paging_value=NULL;
    }
    ZeroMemory(ticket,sizeof(*ticket));return S_OK;
}
static HRESULT prepare_ticket(NATIVE_SUBMIT *owner)
{
    NATIVE_TICKET *ticket=&owner->ticket;
    const QLDX12_NATIVE_SUBMIT_CALLBACKS *cb=&owner->callbacks.submit;
    HANDLE device=(HANDLE)cb->runtime_device;HRESULT status;
    if(ticket->ready)return S_OK;
    /* A failed preparation has never submitted this allocation. Retain any
     * failed cleanup and retry it before creating a replacement. */
    status=release_ticket(owner);if(status!=S_OK)return status;
    QLG_ALLOCATION_DESC description={0};description.magic=QLG_PRIVATE_MAGIC;
    description.version=QLG_PRIVATE_VERSION;description.kind=QLG_RESOURCE_BUFFER;
    description.bytes=QLG_PAGE_BYTES;description.logical_bytes=sizeof(QLV_NATIVE_LAUNCH_PACKET);
    D3DDDI_ALLOCATIONINFO2 info={0};info.pPrivateDriverData=&description;info.PrivateDriverDataSize=sizeof(description);
    D3DDDICB_ALLOCATE allocate={0};allocate.NumAllocations=1;allocate.pAllocationInfo2=&info;
    status=((PFND3DDDI_ALLOCATECB)cb->allocate)(device,&allocate);
    if(status!=S_OK)return acknowledged(status);
    ticket->allocation=info.hAllocation;if(!ticket->allocation)return E_FAIL;
    D3DDDICB_LOCK2 lock={0};lock.hAllocation=ticket->allocation;
    status=((PFND3DDDI_LOCK2CB)cb->lock2)(device,&lock);
    if(status!=S_OK)return acknowledged(status);ticket->locked=TRUE;
    if(!lock.pData)return E_FAIL;
    const QLV_NATIVE_LAUNCH_PACKET launch={QLV_NATIVE_LAUNCH_MAGIC,QLV_NATIVE_JOB_VERSION,
        sizeof(launch),owner->binding.queue_key,0};
    CopyMemory(lock.pData,&launch,sizeof(launch));MemoryBarrier();
    const D3DDDICB_UNLOCK2 unlock={ticket->allocation};
    status=((PFND3DDDI_UNLOCK2CB)cb->unlock2)(device,&unlock);
    if(status!=S_OK)return acknowledged(status);ticket->locked=FALSE;
    D3DDDICB_CREATEPAGINGQUEUE paging={0};paging.Priority=D3DDDI_PAGINGQUEUE_PRIORITY_NORMAL;
    status=((PFND3DDDI_CREATEPAGINGQUEUECB)cb->create_paging)(device,&paging);
    if(status!=S_OK)return acknowledged(status);ticket->paging=paging.hPagingQueue;
    if(!ticket->paging || !paging.hSyncObject || !paging.FenceValueCPUVirtualAddress ||
       (uintptr_t)paging.FenceValueCPUVirtualAddress%sizeof(UINT64))return E_FAIL;
    ticket->paging_sync=paging.hSyncObject;
    ticket->paging_value=paging.FenceValueCPUVirtualAddress;
    D3DDDI_MAPGPUVIRTUALADDRESS map={0};map.hPagingQueue=ticket->paging;
    map.hAllocation=ticket->allocation;map.SizeInPages=1;
    status=((PFND3DDDI_MAPGPUVIRTUALADDRESSCB)cb->map_gpuva)(device,&map);
    if(status!=S_OK && status!=E_PENDING)return acknowledged(status);
    ticket->gpu=map.VirtualAddress;ticket->pending=status==E_PENDING;
    if(!ticket->gpu || ticket->gpu%QLG_PAGE_BYTES)return E_FAIL;
    if(ticket->pending){status=wait_paging(owner,map.PagingFenceValue);if(status!=S_OK)return status;}
    D3DDDI_MAKERESIDENT resident={0};resident.hPagingQueue=ticket->paging;
    resident.NumAllocations=1;resident.AllocationList=&ticket->allocation;
    status=((PFND3DDDI_MAKERESIDENTCB)cb->make_resident)(device,&resident);
    if(status!=S_OK && status!=E_PENDING)return acknowledged(status);
    ticket->pending=status==E_PENDING;
    if(resident.NumAllocations!=1)return E_FAIL;
    if(ticket->pending){status=wait_paging(owner,resident.PagingFenceValue);if(status!=S_OK)return status;}
    ticket->ready=TRUE;return S_OK;
}
HRESULT ql_dx12_native_history_prepare(uintptr_t storage,UINT blob,UINT64 bytes,UINT *sequence,uintptr_t *output)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    if(!owner || !owner->active || !blob || !bytes || bytes%QLG_PAGE_BYTES || !sequence || !output)return E_INVALIDARG;
    if(owner->history)return DXGI_ERROR_WAS_STILL_DRAWING;
    NATIVE_HISTORY_BINDING *history=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*history));
    if(!history)return E_OUTOFMEMORY;
    history->owner=owner;history->sequence=next_sequence(owner->sequence);owner->history=history;*output=(uintptr_t)history;
    HRESULT status=prepare_ticket(owner);if(status!=S_OK)return status;
    struct {QLG_ALLOCATION_DESC allocation;QLG_NATIVE_HISTORY_ALLOCATION_TAG tag;} description={0};
    _Static_assert(sizeof(description)==sizeof(QLG_ALLOCATION_DESC)+sizeof(QLG_NATIVE_HISTORY_ALLOCATION_TAG),"history allocation prefix");
    description.allocation.magic=QLG_PRIVATE_MAGIC;description.allocation.version=QLG_PRIVATE_VERSION;
    description.allocation.kind=QLG_RESOURCE_BUFFER;description.allocation.bytes=description.allocation.logical_bytes=bytes;description.allocation.shared_id=blob;
    description.tag=(QLG_NATIVE_HISTORY_ALLOCATION_TAG){QLG_NATIVE_HISTORY_ALLOCATION_MAGIC,QLG_NATIVE_HISTORY_ALLOCATION_VERSION};
    D3DDDI_ALLOCATIONINFO2 info={0};info.pPrivateDriverData=&description;info.PrivateDriverDataSize=sizeof(description);
    D3DDDICB_ALLOCATE args={0};args.NumAllocations=1;args.pAllocationInfo2=&info;
    status=((PFND3DDDI_ALLOCATECB)owner->callbacks.submit.allocate)((HANDLE)owner->callbacks.submit.runtime_device,&args);
    if(status!=S_OK)return acknowledged(status);
    history->allocation=info.hAllocation;if(!history->allocation)return E_FAIL;
    D3DDDI_MAKERESIDENT resident={0};resident.hPagingQueue=owner->ticket.paging;resident.NumAllocations=1;resident.AllocationList=&history->allocation;
    status=((PFND3DDDI_MAKERESIDENTCB)owner->callbacks.submit.make_resident)((HANDLE)owner->callbacks.submit.runtime_device,&resident);
    if(status!=S_OK && status!=E_PENDING)return acknowledged(status);
    if(resident.NumAllocations!=1)return E_FAIL;
    if(status==E_PENDING){status=wait_paging(owner,resident.PagingFenceValue);if(status!=S_OK)return status;}
    *sequence=history->sequence;return S_OK;
}
static VkResult schedule_batch(void *cookie,const QLV_NATIVE_QUEUE_BATCH *batch)
{
    NATIVE_SUBMIT *owner=cookie;
    HRESULT status=prepare_ticket(owner);
    if(status!=S_OK)return vk_result(status);
    UINT64 job=0;VkResult staged=owner->exports.stage(batch,owner->binding.queue_key,&job);
    if(staged!=VK_SUCCESS)return staged;
    if(!job){owner->faulted=TRUE;return VK_ERROR_DEVICE_LOST;}
    if(!*owner->context){
        (void)owner->exports.cancel(batch->session,owner->binding.queue_key,job);
        owner->faulted=TRUE;return VK_ERROR_DEVICE_LOST;
    }
    const QLV_NATIVE_COMMAND ticket={QLV_NATIVE_COMMAND_MAGIC,QLV_NATIVE_JOB_VERSION,sizeof(ticket),job,0};
    D3DDDICB_SUBMITCOMMAND args={0};args.Commands=owner->ticket.gpu;args.CommandLength=sizeof(QLV_NATIVE_LAUNCH_PACKET);
    args.BroadcastContextCount=1;args.BroadcastContext[0]=*owner->context;
    args.pPrivateDriverData=(void*)&ticket;args.PrivateDriverDataSize=sizeof(ticket);
    owner->sequence=next_sequence(owner->sequence);
    args.RenderCBSequence=owner->sequence;
    if(owner->history){
        if(owner->history->sequence!=owner->sequence || !owner->history->allocation){owner->faulted=TRUE;return VK_ERROR_DEVICE_LOST;}
        args.NumHistoryBuffers=1;args.HistoryBufferArray=&owner->history->allocation;
        owner->history->submitted=TRUE;
    }
    if(owner->marker_count){
        args.MarkerLogType=D3DDDIMLT_BATCHED;
        args.BatchedMarkerDataCount=owner->marker_count;args.pBatchedMarkerData=owner->markers;
    }
    /* An error does not prove that an OS packet was unaccepted. Preserve the
     * allocation and staged job until acknowledged context destruction. */
    status=((PFND3DDDI_SUBMITCOMMANDCB)owner->callbacks.submit.submit_command)(
        (HANDLE)owner->callbacks.submit.runtime_device,&args);
    if(status!=S_OK){owner->faulted=TRUE;return VK_ERROR_DEVICE_LOST;}
    return VK_SUCCESS;
}
static VkResult submit_native(void *cookie,VkQueue queue,uint32_t count,const VkSubmitInfo2 *submits,VkFence fence)
{
    NATIVE_SUBMIT *owner=cookie;
    if(owner->faulted)return VK_ERROR_DEVICE_LOST;
    return owner->exports.submit(queue,count,submits,fence,schedule_batch,owner);
}
static VkResult sparse_native(void *cookie,VkQueue queue,uint32_t count,const VkBindSparseInfo *binds,VkFence fence)
{
    NATIVE_SUBMIT *owner=cookie;
    if(owner->faulted)return VK_ERROR_DEVICE_LOST;
    if(!owner->exports.sparse)return VK_ERROR_FEATURE_NOT_PRESENT;
    return owner->exports.sparse(queue,count,binds,fence,schedule_batch,owner);
}
static HRESULT drain_native(void *cookie)
{
    NATIVE_SUBMIT *owner=cookie;
    if(!*owner->context)return S_OK;
    const D3DDDICB_DESTROYCONTEXT args={*owner->context};
    HRESULT status=((PFND3D12DDI_DESTROYCONTEXT_CB)owner->callbacks.destroy_context)(owner->runtime,&args);
    if(status==S_OK)*owner->context=NULL;
    return acknowledged(status);
}
HRESULT ql_dx12_native_submit_signal_gpu(uintptr_t storage,uint32_t sync_object,uint64_t value)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    if(!owner || !sync_object || !owner->callbacks.submit.signal_gpu || !owner->callbacks.submit.runtime_device)
        return S_FALSE;
    if(owner->faulted || !owner->runtime.handle)return DXGI_ERROR_DEVICE_REMOVED;
    if(!*owner->context){
        HRESULT ensure=ql_dx12_native_submit_ensure_context(storage);
        if(ensure==DXGI_ERROR_DEVICE_REMOVED){owner->faulted=TRUE;return ensure;}
        if(ensure!=S_OK || !*owner->context)return S_FALSE;
    }
    const D3DKMT_HANDLE object=(D3DKMT_HANDLE)sync_object;
    const HANDLE context=*owner->context;
    D3DDDICB_SIGNALSYNCHRONIZATIONOBJECTFROMGPU2 args={0};
    args.ObjectCount=1;
    args.ObjectHandleArray=&object;
    args.BroadcastContextCount=1;
    args.BroadcastContextArray=&context;
    args.MonitoredFenceValueArray=&value;
    HRESULT status=((PFND3DDDI_SIGNALSYNCHRONIZATIONOBJECTFROMGPU2CB)owner->callbacks.submit.signal_gpu)(
        (HANDLE)owner->callbacks.submit.runtime_device,&args);
    if(status==S_OK)return S_OK;
    if(status==E_INVALIDARG || status==E_NOTIMPL || status==E_NOINTERFACE)return S_FALSE;
    if(status==DXGI_ERROR_DEVICE_REMOVED)owner->faulted=TRUE;
    return acknowledged(status);
}
HRESULT ql_dx12_native_submit_wait_gpu(uintptr_t storage,uint32_t sync_object,uint64_t value)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    if(!owner || !sync_object || !owner->callbacks.submit.wait_gpu || !owner->callbacks.submit.runtime_device)
        return S_FALSE;
    if(owner->faulted || !owner->runtime.handle)return DXGI_ERROR_DEVICE_REMOVED;
    if(!*owner->context){
        HRESULT ensure=ql_dx12_native_submit_ensure_context(storage);
        if(ensure==DXGI_ERROR_DEVICE_REMOVED){owner->faulted=TRUE;return ensure;}
        if(ensure!=S_OK || !*owner->context)return S_FALSE;
    }
    const D3DKMT_HANDLE object=(D3DKMT_HANDLE)sync_object;
    D3DDDICB_WAITFORSYNCHRONIZATIONOBJECTFROMGPU args={0};
    args.hContext=*owner->context;
    args.ObjectCount=1;
    args.ObjectHandleArray=&object;
    args.MonitoredFenceValueArray=&value;
    HRESULT status=((PFND3DDDI_WAITFORSYNCHRONIZATIONOBJECTFROMGPUCB)owner->callbacks.submit.wait_gpu)(
        (HANDLE)owner->callbacks.submit.runtime_device,&args);
    if(status==S_OK)return S_OK;
    if(status==E_INVALIDARG || status==E_NOTIMPL || status==E_NOINTERFACE)return S_FALSE;
    if(status==DXGI_ERROR_DEVICE_REMOVED)owner->faulted=TRUE;
    return acknowledged(status);
}
HRESULT ql_dx12_native_submit_detach_runtime(uintptr_t storage)
{
    NATIVE_SUBMIT *owner=(void*)storage;if(!owner)return S_OK;
    if(owner->active || *owner->context)return DXGI_ERROR_WAS_STILL_DRAWING;
    HRESULT status=detach_history(owner);if(status!=S_OK)return status;
    status=release_ticket(owner);
    if(status==S_OK)owner->runtime.handle=NULL;
    return status;
}
HRESULT ql_dx12_native_submit_destroy(uintptr_t storage)
{
    NATIVE_SUBMIT *owner=(void*)storage;
    if(!owner)return S_OK;
    if(owner->active || *owner->context)return DXGI_ERROR_WAS_STILL_DRAWING;
    HRESULT status=detach_history(owner);if(status!=S_OK)return status;
    status=release_ticket(owner);
    if(status==S_OK)HeapFree(GetProcessHeap(),0,owner);
    return status;
}
