/* Module: lightning.direct3d12_umd.backend_queue
 * Purpose: Execute genuine copy/compute/direct state commands, fills and signals.
 * Created: 2026-10-24
 * Architecture: Thin official Vulkan calls surround Rust command policy. The
 * device owner serializes operations and close; this module never invokes the
 * adapter registry or exports handles. Destruction drains before releasing refs.
 */
#include "backend_queue.h"
#include "backend_buffer.h"
#include "../graphics-driver/native_history.h"
#include "backend_image.h"
#include <stdatomic.h>
static BOOL ms_tile_step(const QLDX12_GRAPHICS_STEP *);
#include "backend_predication.h"
#include "backend_ms_tiles.h"

struct uniform_scratch_buffer {
    struct uniform_scratch_buffer *next;
    QLDX12_COMPARISON_COPY comparison_copy;
    VkDevice device;VkBufferView texel_view;PFN_vkDestroyBufferView destroy_texel_view;
    VkDescriptorSet set,bounds_set;VkBuffer source,buffer;VkDeviceSize offset,bytes;uintptr_t owner;HRESULT (*read_counter_fault)(uintptr_t,UINT*);void (*report_counter_fault)(uintptr_t);uintptr_t fault_context;BOOL fault_reported;
};
static void release_uniform_scratch(struct uniform_scratch_buffer *head){
    while(head){struct uniform_scratch_buffer *next=head->next;if(head->texel_view)head->destroy_texel_view(head->device,head->texel_view,NULL);ql_dx12_buffer_destroy(head->owner);HeapFree(GetProcessHeap(),0,head);head=next;}
}

extern uint32_t ql_dx12_native_color_texel_bytes(uint32_t format);

_Static_assert(VK_HEADER_VERSION == 335, "pinned Vulkan-Headers v1.4.335");

struct queue_history {
    VkQueryPool pool;
    uint64_t target;
    uint32_t count;
    BOOL submitted;
    uintptr_t buffer_owner,binding;
    VkBuffer buffer;
    QLDX12_BUFFER_ACCESS_BATCH accesses;
    QLDX12_QUEUE_SUBMIT_SCOPE scope;
    QLDX12_GPU_HISTORY_RECORD values[];
};
struct queue_owner {
    struct queue_history *history,*completed_history;
    uintptr_t history_context;
    QLDX12_HISTORY_STORAGE create_history;
    UINT history_precision;
    QLDX12_BUFFER_ACCESS_BATCH *buffer_accesses;
    QLDX12_IMAGE_ACCESS_BATCH *image_accesses;
    PFN_vkCmdPipelineBarrier2 external_barrier;
    uint32_t recorded_family;
    struct predicate_batch *predicates;
    QLDX12_BLIT *blits;
    struct ms_tiles *ms_tiles;
    VkDevice device;
    VkQueue queue;
    VkSemaphore timeline;
    PFN_vkDestroySemaphore destroy;
    PFN_vkGetSemaphoreCounterValue counter;
    PFN_vkQueueSubmit2 submit;
    PFN_vkWaitSemaphores wait;
    PFN_vkQueueWaitIdle drain;
    uint64_t submitted;
    uint64_t completed;
    BOOL submission_attempted;
    QLDX12_QUEUE_SUBMIT_SCOPE native_pending;
    uint64_t native_target;
    PFN_vkGetDeviceProcAddr get;
    VkCommandPool pool;
    VkCommandBuffer command;
    VkCommandPool native_pool;
    VkCommandBuffer native_command;
    VkDescriptorPool uniform_pool;
    struct uniform_scratch_buffer *uniform_scratch;
    PFN_vkDestroyDescriptorPool destroy_uniform_pool;
    PFN_vkCmdBindDescriptorSets bind_uniform_sets;
    uint32_t family;
    BOOL command_inflight,command_uncertain;
    uint64_t command_target;
    PFN_vkDestroyCommandPool destroy_pool;
    PFN_vkResetCommandPool reset_pool;
    PFN_vkAllocateCommandBuffers allocate_commands;
    PFN_vkFreeCommandBuffers free_commands;
    PFN_vkBeginCommandBuffer begin;
    PFN_vkEndCommandBuffer end;
    PFN_vkCmdCopyBuffer copy;
    PFN_vkCmdCopyImageToBuffer comparison_to_buffer;
    PFN_vkCmdCopyBufferToImage comparison_to_image;
    PFN_vkCmdPipelineBarrier2 barrier;
    PFN_vkCmdBindPipeline bind_pipeline;
    PFN_vkCmdDispatch dispatch;
    PFN_vkCmdFillBuffer fill;
    PFN_vkCmdBindPipeline bind_graphics;
    PFN_vkCmdSetViewportWithCount set_viewport;
    PFN_vkCmdSetPrimitiveTopology set_topology;
    PFN_vkCmdSetScissorWithCount set_scissor;
    PFN_vkCmdSetStencilReference set_stencil_reference;
    PFN_vkCmdDraw draw;
    PFN_vkCmdBindTransformFeedbackBuffersEXT bind_so;
    PFN_vkCmdBeginTransformFeedbackEXT begin_so;
    PFN_vkCmdEndTransformFeedbackEXT end_so;
    PFN_vkCmdSetBlendConstants set_blend_constants;
    PFN_vkCmdClearColorImage clear_image;
    PFN_vkCmdPipelineBarrier2 image_barrier;
    PFN_vkCmdBeginRendering begin_rendering;
    PFN_vkCmdEndRendering end_rendering;
    PFN_vkCmdClearAttachments clear_attachments;
    PFN_vkCmdPipelineBarrier2 rendering_barrier;
};

HRESULT ql_dx12_queue_buffer_accesses(uintptr_t handle,QLDX12_BUFFER_ACCESS_BATCH *batch)
{
    struct queue_owner *owner=(void*)handle;
    if(!owner || (batch && owner->buffer_accesses))return E_INVALIDARG;
    owner->buffer_accesses=batch;return S_OK;
}

HRESULT ql_dx12_queue_image_accesses(uintptr_t handle,QLDX12_IMAGE_ACCESS_BATCH *batch)
{
    struct queue_owner *owner=(void*)handle;
    if(!owner || (batch && owner->image_accesses))return E_INVALIDARG;
    owner->image_accesses=batch;return S_OK;
}

static _Atomic(QLDX12_QUEUE_SCOPE_RESOLVER) native_scope_resolver;
HRESULT ql_dx12_queue_set_scope_resolver(QLDX12_QUEUE_SCOPE_RESOLVER resolver)
{
    if(!resolver)return E_INVALIDARG;
    QLDX12_QUEUE_SCOPE_RESOLVER expected=NULL;
    if(!atomic_compare_exchange_strong(&native_scope_resolver,&expected,resolver) && expected!=resolver)return E_FAIL;
    return S_OK;
}
static VkResult submit_scoped(struct queue_owner *owner,uint32_t count,const VkSubmitInfo2 *submits,VkFence fence,uint64_t target)
{
    QLDX12_QUEUE_SCOPE_RESOLVER resolver=atomic_load(&native_scope_resolver);
    QLDX12_QUEUE_SUBMIT_SCOPE scope={0};
    if(resolver && resolver(&scope)){
        if(owner->native_pending.cookie)return VK_NOT_READY;
        owner->native_pending=scope;owner->native_target=target;
        return scope.submit(scope.cookie,owner->queue,count,submits,fence);
    }
    return owner->submit(owner->queue,count,submits,fence);
}

HRESULT ql_dx12_queue_history_storage(uintptr_t handle,uintptr_t context,QLDX12_HISTORY_STORAGE create,UINT precision)
{
    struct queue_owner *owner=(void*)handle;
    if(!owner || !context || !create || owner->create_history)return E_INVALIDARG;
    owner->history_context=context;owner->create_history=create;owner->history_precision=precision;return S_OK;
}
static HRESULT history_destroy(struct queue_owner *owner,struct queue_history *history){
    if(!history)return S_OK;
    if(history->binding){HRESULT status=history->scope.history_release(history->binding,FALSE);if(status!=S_OK)return status;history->binding=0;}
    if(history->pool)((PFN_vkDestroyQueryPool)(uintptr_t)owner->get(owner->device,"vkDestroyQueryPool"))(owner->device,history->pool,NULL);
    ql_dx12_buffer_destroy(history->buffer_owner);HeapFree(GetProcessHeap(),0,history);return S_OK;
}
static HRESULT history_create(struct queue_owner *owner,uint32_t count,const QLDX12_GRAPHICS_STEP *steps,struct queue_history **output){
    UINT markers=0;for(UINT i=0;i<count;++i)markers+=steps[i].work.kind==QLDX12_NC_HISTORY_MARKER;
    QLDX12_QUEUE_SUBMIT_SCOPE scope={0};QLDX12_QUEUE_SCOPE_RESOLVER resolver=atomic_load(&native_scope_resolver);
    const BOOL native=owner->create_history && resolver && resolver(&scope) && scope.history_prepare && scope.history_release;
    if(!markers && !native){*output=NULL;return S_OK;}
    if(native && (owner->history_precision<32 || owner->history_precision>64))return E_NOINTERFACE;
    if(markers>UINT32_MAX-2 || (SIZE_T)markers+2>(SIZE_MAX-sizeof(struct queue_history))/sizeof(QLDX12_GPU_HISTORY_RECORD))return E_OUTOFMEMORY;
    const char *required[]={"vkCreateQueryPool","vkDestroyQueryPool","vkGetQueryPoolResults","vkCmdResetQueryPool","vkCmdWriteTimestamp2"};
    for(UINT i=0;i<ARRAYSIZE(required);++i)if(!owner->get(owner->device,required[i]))return E_NOINTERFACE;
    if(native && (!owner->get(owner->device,"vkCmdCopyQueryPoolResults") || !owner->get(owner->device,"vkCmdPipelineBarrier2")))return E_NOINTERFACE;
    struct queue_history *history=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*history)+((SIZE_T)markers+2)*sizeof(history->values[0]));if(!history)return E_OUTOFMEMORY;
    history->count=markers;UINT at=2;for(UINT i=0;i<count;++i)if(steps[i].work.kind==QLDX12_NC_HISTORY_MARKER)history->values[at++].marker=steps[i].work.query.owner;
    VkQueryPoolCreateInfo info={.sType=VK_STRUCTURE_TYPE_QUERY_POOL_CREATE_INFO,.queryType=VK_QUERY_TYPE_TIMESTAMP,.queryCount=markers+2};VkQueryPool pool=VK_NULL_HANDLE;
    VkResult status=((PFN_vkCreateQueryPool)(uintptr_t)owner->get(owner->device,"vkCreateQueryPool"))(owner->device,&info,NULL,&pool);
    if(status!=VK_SUCCESS||pool==VK_NULL_HANDLE){HeapFree(GetProcessHeap(),0,history);return status==VK_SUCCESS?E_FAIL:status==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:status==VK_ERROR_OUT_OF_HOST_MEMORY||status==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:E_FAIL;}
    history->pool=pool;
    if(native){
        history->scope=scope;
        HRESULT created=owner->create_history(owner->history_context,sizeof(QLG_NATIVE_HISTORY_HEADER)+((uint64_t)markers+2)*8,&history->buffer_owner,&history->buffer);
        if(SUCCEEDED(created))created=ql_dx12_buffer_access_add(&history->accesses,history->buffer_owner,owner->device);
        if(FAILED(created)){history_destroy(owner,history);return created;}
    }
    *output=history;return S_OK;
}
static HRESULT history_attach(struct queue_owner *owner,struct queue_history *history){
    if(!history || !history->buffer_owner)return S_OK;
    UINT blob=0,sequence=0;QLDX12_BUFFER_SHARED_ALLOCATION allocation={0};
    HRESULT status=ql_dx12_buffer_export_allocation(history->buffer_owner,&blob,&allocation);if(FAILED(status))return status;
    status=history->scope.history_prepare(history->scope.cookie,blob,allocation.allocation_size,&sequence,&history->binding);
    if(status!=S_OK)return status;
    QLG_NATIVE_HISTORY_HEADER header={sequence,history->count+2,8,0,owner->history_precision,0};void *mapped=NULL;
    status=ql_dx12_buffer_map(history->buffer_owner,&mapped);if(FAILED(status))return status;
    CopyMemory(mapped,&header,sizeof(header));ql_dx12_buffer_unmap(history->buffer_owner);return S_OK;
}
static HRESULT history_complete(struct queue_owner *owner){
    struct queue_history *history=owner->history;if(!history)return S_OK;
    if(!history->submitted){HRESULT status=history_destroy(owner,history);if(status==S_OK)owner->history=NULL;return status;}
    if(owner->command_uncertain)return S_OK;
    const SIZE_T bytes=((SIZE_T)history->count+1)*sizeof(history->values[0])+sizeof(UINT64);
    VkResult status=((PFN_vkGetQueryPoolResults)(uintptr_t)owner->get(owner->device,"vkGetQueryPoolResults"))(owner->device,history->pool,0,history->count+2,bytes,&history->values[0].timestamp,sizeof(history->values[0]),VK_QUERY_RESULT_64_BIT);
    if(status!=VK_SUCCESS)return status==VK_NOT_READY?DXGI_ERROR_WAS_STILL_DRAWING:status==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:E_FAIL;
    if(history->binding){HRESULT released=history->scope.history_release(history->binding,TRUE);if(released!=S_OK)return released;history->binding=0;}
    ql_dx12_buffer_destroy(history->buffer_owner);history->buffer_owner=0;
    ((PFN_vkDestroyQueryPool)(uintptr_t)owner->get(owner->device,"vkDestroyQueryPool"))(owner->device,history->pool,NULL);history->pool=VK_NULL_HANDLE;
    history_destroy(owner,owner->completed_history);owner->completed_history=history;owner->history=NULL;return S_OK;
}
HRESULT ql_dx12_queue_history(uintptr_t handle,uint64_t target,uint32_t capacity,QLDX12_GPU_HISTORY_RECORD *markers,UINT *count,uint64_t *begin,uint64_t *end){
    struct queue_owner *owner=(void*)handle;if(!owner||!target||!count||!begin||!end||(capacity&&!markers))return E_INVALIDARG;
    if(owner->history&&owner->history->target==target)return DXGI_ERROR_WAS_STILL_DRAWING;
    const struct queue_history *history=owner->completed_history;if(!history||history->target!=target)return E_INVALIDARG;
    if(capacity&&capacity<history->count)return HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER);
    if(capacity)CopyMemory(markers,history->values+2,(SIZE_T)history->count*sizeof(*markers));
    *count=history->count;*begin=history->values[0].timestamp;*end=history->values[1].timestamp;return S_OK;
}

static HRESULT inspect_counter_faults(struct queue_owner *owner){
    HRESULT history_status=history_complete(owner);if(FAILED(history_status))return history_status;
    for(struct uniform_scratch_buffer *view=owner->uniform_scratch;view;view=view->next)if(view->read_counter_fault&&!view->fault_reported){UINT fault=0;HRESULT status=view->read_counter_fault(view->owner,&fault);if(FAILED(status))return status;if(fault){view->report_counter_fault(view->fault_context);view->fault_reported=TRUE;}}
    return S_OK;
}

static void release_native_command(struct queue_owner *owner)
{
    if (owner->native_command != VK_NULL_HANDLE) {
        owner->free_commands(owner->device, owner->native_pool, 1, &owner->native_command);
        owner->native_command = VK_NULL_HANDLE;
        owner->native_pool = VK_NULL_HANDLE;
    }
    /* Completion/drain has made the command inactive. Drop its recorded
     * references before retiring helper pipelines and scratch backing. */
    if(history_destroy(owner,owner->history)==S_OK)owner->history=NULL;
    predicate_destroy(owner->predicates);owner->predicates=NULL;
    ql_dx12_blit_release(&owner->blits);
    ms_tiles_release(&owner->ms_tiles);
    if(owner->uniform_pool){owner->destroy_uniform_pool(owner->device,owner->uniform_pool,NULL);owner->uniform_pool=VK_NULL_HANDLE;}
    release_uniform_scratch(owner->uniform_scratch);owner->uniform_scratch=NULL;
}

static HRESULT result(VkResult status)
{
    switch (status) {
    case VK_SUCCESS:
        return S_OK;
    case VK_TIMEOUT:
        return DXGI_ERROR_WAIT_TIMEOUT;
    case VK_ERROR_DEVICE_LOST:
        return DXGI_ERROR_DEVICE_REMOVED;
    case VK_ERROR_OUT_OF_HOST_MEMORY:
    case VK_ERROR_OUT_OF_DEVICE_MEMORY:
        return E_OUTOFMEMORY;
    default:
        return E_FAIL;
    }
}

HRESULT ql_dx12_queue_create(VkDevice device, VkQueue queue, PFN_vkGetDeviceProcAddr get,
    PFN_vkDestroySemaphore destroy_fallback, uintptr_t *out_owner)
{
    struct queue_owner *owner;
    PFN_vkCreateSemaphore create;
    VkSemaphoreTypeCreateInfo type = {0};
    VkSemaphoreCreateInfo info = {0};
    VkResult status;
    uint64_t initial = UINT64_MAX;

    if (device == VK_NULL_HANDLE || queue == VK_NULL_HANDLE || !get || !out_owner) {
        return E_INVALIDARG;
    }
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));

    if (!owner) {
        return E_OUTOFMEMORY;
    }
    owner->device = device;
    owner->get = get;
    owner->queue = queue;
    create = (PFN_vkCreateSemaphore)(uintptr_t)get(device, "vkCreateSemaphore");
    owner->destroy = (PFN_vkDestroySemaphore)(uintptr_t)get(device, "vkDestroySemaphore");
    owner->counter = (PFN_vkGetSemaphoreCounterValue)(uintptr_t)get(device, "vkGetSemaphoreCounterValue");
    owner->submit = (PFN_vkQueueSubmit2)(uintptr_t)get(device, "vkQueueSubmit2");
    owner->wait = (PFN_vkWaitSemaphores)(uintptr_t)get(device, "vkWaitSemaphores");
    owner->drain = (PFN_vkQueueWaitIdle)(uintptr_t)get(device, "vkQueueWaitIdle");

    if (!owner->destroy) {
        owner->destroy = destroy_fallback;
    }
    if (!create || !owner->destroy || !owner->counter || !owner->submit || !owner->wait || !owner->drain) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_NOINTERFACE;
    }
    type.sType = VK_STRUCTURE_TYPE_SEMAPHORE_TYPE_CREATE_INFO;
    type.semaphoreType = VK_SEMAPHORE_TYPE_TIMELINE;
    type.initialValue = 0;
    info.sType = VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO;
    info.pNext = &type;
    status = create(device, &info, NULL, &owner->timeline);

    if (status != VK_SUCCESS || owner->timeline == VK_NULL_HANDLE) {
        HeapFree(GetProcessHeap(), 0, owner);
        return status == VK_SUCCESS ? E_FAIL : result(status);
    }
    status = owner->counter(device, owner->timeline, &initial);

    if (status != VK_SUCCESS || initial != 0) {
        owner->destroy(device, owner->timeline, NULL);
        HeapFree(GetProcessHeap(), 0, owner);
        return status == VK_SUCCESS ? E_FAIL : result(status);
    }
    *out_owner = (uintptr_t)owner;
    return S_OK;
}

/* This drain keeps the shared queue/timeline owner alive. A completed drain
 * permits reference cleanup even on device loss; it never reports lost work as
 * completed successfully. Failed ordinary drains retain every borrowed object. */
HRESULT ql_dx12_queue_drain_pending(uintptr_t handle, uint32_t *complete)
{
    struct queue_owner *owner = (void *)handle;
    VkResult status = VK_SUCCESS;

    if (!owner || !complete) {
        return E_INVALIDARG;
    }
    *complete = 0;
    if(owner->native_pending.cookie){
        /* QueueWaitIdle alone can run before a deferred OS packet publishes
         * its Vulkan commands. Drain the native OS context first. */
        HRESULT drained=owner->native_pending.drain(owner->native_pending.cookie);
        if(drained!=S_OK)return FAILED(drained)?drained:DXGI_ERROR_WAS_STILL_DRAWING;
        ZeroMemory(&owner->native_pending,sizeof(owner->native_pending));
        owner->native_target=0;
    }
    if (owner->submission_attempted) {
        status = owner->drain(owner->queue);
        if (status != VK_SUCCESS && status != VK_ERROR_DEVICE_LOST) {
            return result(status);
        }
    }
    if(status==VK_SUCCESS){HRESULT checked=inspect_counter_faults(owner);if(FAILED(checked))return checked;}
    HRESULT history_cleanup=history_destroy(owner,owner->history);if(history_cleanup!=S_OK)return history_cleanup;owner->history=NULL;
    release_native_command(owner);
    owner->command_inflight = FALSE;
    owner->command_uncertain = FALSE;
    owner->submission_attempted = FALSE;
    if (status == VK_SUCCESS) {
        owner->completed = owner->submitted;
    }
    *complete = 1;
    return result(status);
}

HRESULT ql_dx12_queue_destroy(uintptr_t handle)
{
    struct queue_owner *owner = (void *)handle;
    uint32_t complete = 0;
    HRESULT status;

    if (!owner) {
        return S_OK;
    }
    status = ql_dx12_queue_drain_pending(handle, &complete);
    if (!complete) {
        return status;
    }
    if (owner->pool != VK_NULL_HANDLE) {
        owner->destroy_pool(owner->device, owner->pool, NULL);
    }
    owner->destroy(owner->device, owner->timeline, NULL);
    history_destroy(owner,owner->completed_history);owner->completed_history=NULL;
    HeapFree(GetProcessHeap(), 0, owner);
    return S_OK;
}

static HRESULT observe(struct queue_owner *owner, QLDX12_QUEUE_COMPLETION *completion)
{
    uint64_t value = 0;
    VkResult status = owner->counter(owner->device, owner->timeline, &value);

    if (status != VK_SUCCESS) {
        return result(status);
    }
    if (value < owner->completed || value > owner->submitted) {
        return E_FAIL;
    }
    owner->completed = value;
    if(owner->native_pending.cookie && value>=owner->native_target){
        ZeroMemory(&owner->native_pending,sizeof(owner->native_pending));owner->native_target=0;
    }
    if (owner->command_inflight && !owner->command_uncertain && value >= owner->command_target) {
        HRESULT checked=inspect_counter_faults(owner);if(FAILED(checked))return checked;
        owner->command_inflight = FALSE;
        release_native_command(owner);
    }
    completion->completed = value;
    return S_OK;
}

HRESULT ql_dx12_queue_execute(uintptr_t handle, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion)
{
    struct queue_owner *owner = (void *)handle;
    VkResult status;
    HRESULT observed;

    if (!owner || !plan || !completion) {
        return E_INVALIDARG;
    }
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;

    if (plan->reserved) {
        return E_INVALIDARG;
    }
    switch (plan->operation) {
    case QLDX12_QUEUE_SIGNAL: {
        VkSemaphoreSubmitInfo signal = {0};
        VkSubmitInfo2 submit = {0};

        if (owner->submitted == UINT64_MAX || plan->value != owner->submitted + 1 || plan->timeout_ns) {
            return E_INVALIDARG;
        }
        signal.sType = VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO;
        signal.semaphore = owner->timeline;
        signal.value = plan->value;
        signal.stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        submit.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO_2;
        submit.signalSemaphoreInfoCount = 1;
        submit.pSignalSemaphoreInfos = &signal;
        /* Even a failed submission attempt is drained on close: do not infer
         * that an error return proves no queue-side reference can remain. */
        owner->submission_attempted = TRUE;
        status = submit_scoped(owner,1,&submit,VK_NULL_HANDLE,plan->value);

        if (status != VK_SUCCESS) {
            return result(status);
        }
        owner->submitted = plan->value;
        completion->accepted = 1;
        break;
    }
    case QLDX12_QUEUE_QUERY:
        if (plan->value || plan->timeout_ns) {
            return E_INVALIDARG;
        }
        break;
    case QLDX12_QUEUE_WAIT: {
        VkSemaphoreWaitInfo wait = {0};

        if (plan->value > owner->submitted || plan->timeout_ns > QLDX12_QUEUE_MAX_WAIT_NS) {
            return E_INVALIDARG;
        }
        wait.sType = VK_STRUCTURE_TYPE_SEMAPHORE_WAIT_INFO;
        wait.semaphoreCount = 1;
        wait.pSemaphores = &owner->timeline;
        wait.pValues = &plan->value;
        status = owner->wait(owner->device, &wait, plan->timeout_ns);

        if (status == VK_TIMEOUT) {
            completion->outcome = QLDX12_QUEUE_TIMEOUT;
            return DXGI_ERROR_WAIT_TIMEOUT;
        }
        if (status != VK_SUCCESS) {
            return result(status);
        }
        break;
    }
    default:
        return E_INVALIDARG;
    }
    observed = observe(owner, completion);

    if (FAILED(observed)) {
        return observed;
    }
    if (plan->operation == QLDX12_QUEUE_WAIT && completion->completed < plan->value) {
        return E_FAIL;
    }
    completion->outcome = QLDX12_QUEUE_SUCCESS;
    return S_OK;
}

/* Sparse binds use the same real queue timeline and native OS submission
 * scope as command submissions. Completion,not API return, releases owners. */
static HRESULT queue_sparse_submit(uintptr_t handle,const VkBindSparseInfo *input,const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion,UINT *attempted)
{
    struct queue_owner *owner=(void*)handle;
    if(attempted)*attempted=0;
    if(!owner||!input||!plan||!completion||!attempted||
        plan->operation!=QLDX12_QUEUE_SIGNAL||plan->reserved||plan->timeout_ns||
        owner->submitted==UINT64_MAX||plan->value!=owner->submitted+1)return E_INVALIDARG;
    *completion=(QLDX12_QUEUE_COMPLETION){0};completion->outcome=QLDX12_QUEUE_FAILED;
    HRESULT observed=observe(owner,completion);if(FAILED(observed))return observed;
    if(owner->command_inflight||owner->command_uncertain||owner->native_pending.cookie)return DXGI_ERROR_WAS_STILL_DRAWING;
    PFN_vkQueueBindSparse submit=(PFN_vkQueueBindSparse)(uintptr_t)owner->get(owner->device,"vkQueueBindSparse");
    if(!submit)return E_NOINTERFACE;
    const uint64_t previous=owner->submitted;
    VkTimelineSemaphoreSubmitInfo timeline={.sType=VK_STRUCTURE_TYPE_TIMELINE_SEMAPHORE_SUBMIT_INFO,.waitSemaphoreValueCount=previous?1:0,.pWaitSemaphoreValues=previous?&previous:NULL,.signalSemaphoreValueCount=1,.pSignalSemaphoreValues=&plan->value};
    VkBindSparseInfo info=*input;info.pNext=&timeline;info.waitSemaphoreCount=previous?1:0;info.pWaitSemaphores=previous?&owner->timeline:NULL;info.signalSemaphoreCount=1;info.pSignalSemaphores=&owner->timeline;
    QLDX12_QUEUE_SCOPE_RESOLVER resolver=atomic_load(&native_scope_resolver);
    QLDX12_QUEUE_SUBMIT_SCOPE scope={0};VkResult status;
    if(resolver&&resolver(&scope)){
        if(!scope.sparse)return E_NOINTERFACE;
        owner->native_pending=scope;owner->native_target=plan->value;
        owner->submission_attempted=TRUE;*attempted=1;
        status=scope.sparse(scope.cookie,owner->queue,1,&info,VK_NULL_HANDLE);
    }else{
        owner->submission_attempted=TRUE;*attempted=1;
        status=submit(owner->queue,1,&info,VK_NULL_HANDLE);
    }
    if(status!=VK_SUCCESS)return result(status);
    owner->submitted=plan->value;completion->accepted=1;
    observed=observe(owner,completion);if(FAILED(observed))return observed;
    completion->outcome=QLDX12_QUEUE_SUCCESS;return S_OK;
}

HRESULT ql_dx12_queue_sparse(uintptr_t handle,VkBuffer buffer,UINT count,const VkSparseMemoryBind *binds,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted){
    if(!buffer||!count||!binds)return E_INVALIDARG;
    const VkSparseBufferMemoryBindInfo binding={buffer,count,binds};const VkBindSparseInfo info={.sType=VK_STRUCTURE_TYPE_BIND_SPARSE_INFO,.bufferBindCount=1,.pBufferBinds=&binding};
    return queue_sparse_submit(handle,&info,plan,completion,attempted);
}
HRESULT ql_dx12_queue_sparse_image(uintptr_t handle,VkImage image,UINT count,const VkSparseImageMemoryBind *binds,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted){
    if(!image||!count||!binds)return E_INVALIDARG;
    const VkSparseImageMemoryBindInfo binding={image,count,binds};const VkBindSparseInfo info={.sType=VK_STRUCTURE_TYPE_BIND_SPARSE_INFO,.imageBindCount=1,.pImageBinds=&binding};
    return queue_sparse_submit(handle,&info,plan,completion,attempted);
}

static HRESULT command_functions(struct queue_owner *owner)
{
    PFN_vkAllocateCommandBuffers allocate;
    PFN_vkFreeCommandBuffers free;
    PFN_vkBeginCommandBuffer begin;
    PFN_vkEndCommandBuffer end;

    if (owner->begin) {
        return S_OK;
    }
    allocate = (PFN_vkAllocateCommandBuffers)(uintptr_t)owner->get(owner->device, "vkAllocateCommandBuffers");
    free = (PFN_vkFreeCommandBuffers)(uintptr_t)owner->get(owner->device, "vkFreeCommandBuffers");
    begin = (PFN_vkBeginCommandBuffer)(uintptr_t)owner->get(owner->device, "vkBeginCommandBuffer");
    end = (PFN_vkEndCommandBuffer)(uintptr_t)owner->get(owner->device, "vkEndCommandBuffer");

    if (!allocate || !free || !begin || !end) {
        return E_NOINTERFACE;
    }
    owner->allocate_commands = allocate;
    owner->free_commands = free;
    owner->begin = begin;
    owner->end = end;
    return S_OK;
}

static HRESULT transfer_functions(struct queue_owner *owner)
{
    PFN_vkCmdCopyBuffer copy;
    PFN_vkCmdPipelineBarrier2 barrier;

    if (owner->copy && owner->barrier) {
        return S_OK;
    }
    copy = owner->copy ? owner->copy : (PFN_vkCmdCopyBuffer)(uintptr_t)owner->get(owner->device, "vkCmdCopyBuffer");
    barrier = owner->barrier ? owner->barrier : (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");

    if (!copy || !barrier) {
        return E_NOINTERFACE;
    }
    owner->copy = copy;
    owner->barrier = barrier;
    return S_OK;
}

static HRESULT compute_functions(struct queue_owner *owner,BOOL dispatch_required)
{
    if(!owner->bind_pipeline)owner->bind_pipeline=(PFN_vkCmdBindPipeline)(uintptr_t)owner->get(owner->device,"vkCmdBindPipeline");
    if(dispatch_required && !owner->dispatch)owner->dispatch=(PFN_vkCmdDispatch)(uintptr_t)owner->get(owner->device,"vkCmdDispatch");
    return !owner->bind_pipeline || (dispatch_required && !owner->dispatch)?E_NOINTERFACE:S_OK;
}

/* Independent lazy command groups keep DIRECT state recording separate from
 * COMPUTE dispatch prerequisites even though vkCmdBindPipeline is shared. */
static HRESULT direct_functions(struct queue_owner *owner)
{
    PFN_vkCmdBindPipeline bind;
    PFN_vkCmdSetViewportWithCount viewport;
    PFN_vkCmdSetScissorWithCount scissor;
    PFN_vkCmdSetStencilReference stencil;

    if (owner->bind_graphics) {
        return S_OK;
    }
    bind = (PFN_vkCmdBindPipeline)(uintptr_t)owner->get(owner->device, "vkCmdBindPipeline");
    viewport = (PFN_vkCmdSetViewportWithCount)(uintptr_t)owner->get(owner->device, "vkCmdSetViewportWithCount");
    scissor = (PFN_vkCmdSetScissorWithCount)(uintptr_t)owner->get(owner->device, "vkCmdSetScissorWithCount");

    stencil=(PFN_vkCmdSetStencilReference)(uintptr_t)owner->get(owner->device,"vkCmdSetStencilReference");
    PFN_vkCmdSetPrimitiveTopology topology=(PFN_vkCmdSetPrimitiveTopology)(uintptr_t)owner->get(owner->device,"vkCmdSetPrimitiveTopology");
    if (!bind || !viewport || !scissor || !stencil || !topology) {
        return E_NOINTERFACE;
    }
    owner->bind_graphics = bind;
    owner->set_topology=topology;
    owner->set_viewport = viewport;
    owner->set_scissor = scissor;
    owner->set_stencil_reference = stencil;
    return S_OK;
}

static HRESULT fill_functions(struct queue_owner *owner)
{
    PFN_vkCmdFillBuffer fill;
    PFN_vkCmdPipelineBarrier2 barrier;

    if (owner->fill) {
        return S_OK;
    }
    fill = (PFN_vkCmdFillBuffer)(uintptr_t)owner->get(owner->device, "vkCmdFillBuffer");
    barrier = (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");

    if (!fill || !barrier) {
        return E_NOINTERFACE;
    }
    owner->fill = fill;
    owner->barrier = barrier;
    return S_OK;
}

static HRESULT recording_commands(struct queue_owner *owner, uint32_t family,
    VkCommandPool borrowed, VkCommandBuffer *output)
{
    VkCommandPool pool = borrowed;
    VkCommandBuffer command = VK_NULL_HANDLE;
    VkCommandPoolCreateInfo pool_info = {0};
    VkCommandBufferAllocateInfo allocation = {0};
    VkResult status;
    HRESULT functions = command_functions(owner);

    if (FAILED(functions)) {
        return functions;
    }
    if (borrowed == VK_NULL_HANDLE) {
        if (owner->pool == VK_NULL_HANDLE) {
            PFN_vkCreateCommandPool create = (PFN_vkCreateCommandPool)(uintptr_t)owner->get(owner->device, "vkCreateCommandPool");
            PFN_vkDestroyCommandPool destroy = (PFN_vkDestroyCommandPool)(uintptr_t)owner->get(owner->device, "vkDestroyCommandPool");
            PFN_vkResetCommandPool reset = (PFN_vkResetCommandPool)(uintptr_t)owner->get(owner->device, "vkResetCommandPool");
            if (!create || !destroy || !reset) {
                return E_NOINTERFACE;
            }
            pool_info.sType = VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO;
            pool_info.queueFamilyIndex = family;
            status = create(owner->device, &pool_info, NULL, &pool);
            if (status != VK_SUCCESS) {
                return result(status);
            }
            if (pool == VK_NULL_HANDLE) {
                return E_FAIL;
            }
            owner->pool = pool;
            owner->family = family;
            owner->destroy_pool = destroy;
            owner->reset_pool = reset;
        }
        if (owner->family != family) {
            return E_INVALIDARG;
        }
        pool = owner->pool;
        if (owner->command != VK_NULL_HANDLE) {
            *output = owner->command;
            return S_OK;
        }
    }
    allocation.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO;
    allocation.commandPool = pool;
    allocation.level = VK_COMMAND_BUFFER_LEVEL_PRIMARY;
    allocation.commandBufferCount = 1;
    status = owner->allocate_commands(owner->device, &allocation, &command);
    if (status != VK_SUCCESS) {
        return result(status);
    }
    if (command == VK_NULL_HANDLE) {
        return E_FAIL;
    }
    if (borrowed == VK_NULL_HANDLE) {
        owner->command = command;
    } else {
        owner->native_pool = borrowed;
        owner->native_command = command;
    }
    *output = command;
    return S_OK;
}

/* COPY, COMPUTE and DIRECT share storage, attempt bookkeeping and teardown.
 * Borrowed pools stay pinned by native list/allocator claims until completion. */
static HRESULT recorded_begin_history(struct queue_owner *owner, uint32_t family,
    VkCommandPool borrowed, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted, VkCommandBuffer *recorded,struct queue_history *history)
{
    VkCommandBufferBeginInfo begin = {0};
    HRESULT initialized;
    VkResult status;

    if (!owner || !plan || !completion || !attempted || !recorded) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;

    if (owner->command_inflight) {
        return DXGI_ERROR_WAS_STILL_DRAWING;
    }
    if (plan->operation != QLDX12_QUEUE_SIGNAL || plan->reserved || plan->timeout_ns || owner->submitted == UINT64_MAX || plan->value != owner->submitted + 1) {
        return E_INVALIDARG;
    }
    if(owner->buffer_accesses && FAILED(owner->buffer_accesses->status))return owner->buffer_accesses->status;
    if(owner->image_accesses && FAILED(owner->image_accesses->status))return owner->image_accesses->status;
    if((owner->buffer_accesses && owner->buffer_accesses->count) || (owner->image_accesses && owner->image_accesses->count)){
        owner->external_barrier=(PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2");
        if(!owner->external_barrier)return E_NOINTERFACE;
    }
    if(owner->history){initialized=history_destroy(owner,owner->history);if(initialized!=S_OK)return initialized;owner->history=NULL;}
    initialized = recording_commands(owner, family, borrowed, recorded);

    if (FAILED(initialized)) {
        return initialized;
    }
    if (borrowed == VK_NULL_HANDLE) {
        status = owner->reset_pool(owner->device, owner->pool, 0);
        if (status != VK_SUCCESS) {
            return result(status);
        }
    }
    begin.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO;
    begin.flags = VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT;
    status = owner->begin(*recorded, &begin);

    if (status != VK_SUCCESS) {
        release_native_command(owner);
        return result(status);
    }
    if(!history){
        initialized=history_create(owner,0,NULL,&history);
        if(FAILED(initialized)){release_native_command(owner);return initialized;}
    }
    owner->history=history;
    if(history){history->target=plan->value;
        ((PFN_vkCmdResetQueryPool)(uintptr_t)owner->get(owner->device,"vkCmdResetQueryPool"))(*recorded,history->pool,0,history->count+2);
        ((PFN_vkCmdWriteTimestamp2)(uintptr_t)owner->get(owner->device,"vkCmdWriteTimestamp2"))(*recorded,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,history->pool,0);
    }
    owner->recorded_family=family;
    ql_dx12_buffer_access_barrier(owner->buffer_accesses,family,*recorded,owner->external_barrier,FALSE);
    ql_dx12_image_access_barrier(owner->image_accesses,family,*recorded,owner->external_barrier,FALSE);
    return S_OK;
}

static HRESULT recorded_begin(struct queue_owner *owner,uint32_t family,VkCommandPool pool,const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted,VkCommandBuffer *recorded)
{return recorded_begin_history(owner,family,pool,plan,completion,attempted,recorded,NULL);}

static HRESULT recorded_submit(struct queue_owner *owner, VkCommandBuffer recorded,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    VkCommandBufferSubmitInfo command = {0};
    VkSemaphoreSubmitInfo signal = {0};
    VkSubmitInfo2 submit = {0};
    VkResult status;
    HRESULT observed;

    HRESULT attached=history_attach(owner,owner->history);
    if(attached!=S_OK){release_native_command(owner);return attached;}
    if(owner->history){
        struct queue_history *history=owner->history;
        ((PFN_vkCmdWriteTimestamp2)(uintptr_t)owner->get(owner->device,"vkCmdWriteTimestamp2"))(recorded,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,history->pool,1);
        if(history->buffer_owner){
            ((PFN_vkCmdCopyQueryPoolResults)(uintptr_t)owner->get(owner->device,"vkCmdCopyQueryPoolResults"))(recorded,history->pool,0,history->count+2,history->buffer,sizeof(QLG_NATIVE_HISTORY_HEADER),8,VK_QUERY_RESULT_64_BIT|VK_QUERY_RESULT_WAIT_BIT);
            VkBufferMemoryBarrier2 host={.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2,
                .srcStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT,.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT,
                .dstStageMask=VK_PIPELINE_STAGE_2_HOST_BIT,.dstAccessMask=VK_ACCESS_2_HOST_READ_BIT,
                .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,
                .buffer=history->buffer,.size=VK_WHOLE_SIZE};
            VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.bufferMemoryBarrierCount=1,.pBufferMemoryBarriers=&host};
            ((PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2"))(recorded,&dependency);
            ql_dx12_buffer_access_barrier(&history->accesses,owner->recorded_family,recorded,(PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2"),TRUE);
        }
    }
    ql_dx12_buffer_access_barrier(owner->buffer_accesses,owner->recorded_family,recorded,owner->external_barrier,TRUE);
    ql_dx12_image_access_barrier(owner->image_accesses,owner->recorded_family,recorded,owner->external_barrier,TRUE);
    status = owner->end(recorded);

    if (status != VK_SUCCESS) {
        release_native_command(owner);
        return result(status);
    }
    command.sType = VK_STRUCTURE_TYPE_COMMAND_BUFFER_SUBMIT_INFO;
    command.commandBuffer = recorded;
    signal.sType = VK_STRUCTURE_TYPE_SEMAPHORE_SUBMIT_INFO;
    signal.semaphore = owner->timeline;
    signal.value = plan->value;
    signal.stageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    submit.sType = VK_STRUCTURE_TYPE_SUBMIT_INFO_2;
    submit.commandBufferInfoCount = 1;
    submit.pCommandBufferInfos = &command;
    submit.signalSemaphoreInfoCount = 1;
    submit.pSignalSemaphoreInfos = &signal;
    owner->submission_attempted = TRUE;
    owner->command_inflight = TRUE;
    owner->command_uncertain = TRUE;
    *attempted = 1;
    if(owner->history)owner->history->submitted=TRUE;
    status = submit_scoped(owner,1,&submit,VK_NULL_HANDLE,plan->value);
    if(owner->history)ql_dx12_buffer_access_submitted(&owner->history->accesses,status);
    ql_dx12_buffer_access_submitted(owner->buffer_accesses,status);
    ql_dx12_image_access_submitted(owner->image_accesses,status);

    if (status != VK_SUCCESS) {
        return result(status);
    }
    owner->submitted = plan->value;
    owner->command_target = plan->value;
    owner->command_uncertain = FALSE;
    completion->accepted = 1;
    observed = observe(owner, completion);

    if (FAILED(observed)) {
        return observed;
    }
    completion->outcome = QLDX12_QUEUE_SUCCESS;
    return S_OK;
}

static HRESULT queue_transfer_many(uintptr_t handle, uint32_t family, VkCommandPool borrowed,
    UINT count, const VkBuffer *sources, const VkBuffer *destinations,
    const QLDX12_TRANSFER_PLAN *transfers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkBufferMemoryBarrier2 barriers[2] = {{0}, {0}};
    VkDependencyInfo dependency = {0};
    VkBufferCopy region = {0};
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    HRESULT status;

    if (!owner || !count || count > QLDX12_NATIVE_COPY_BATCH_LIMIT ||
        !sources || !destinations || !transfers || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    status = transfer_functions(owner);

    if (FAILED(status)) {
        *attempted = 0;
        completion->outcome = QLDX12_QUEUE_FAILED;
        completion->accepted = 0;
        completion->completed = owner->completed;
        return status;
    }
    status = recorded_begin(owner, family, borrowed, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    for (UINT operation = 0; operation < count; ++operation) {
        const VkBuffer source = sources[operation], destination = destinations[operation];
        const QLDX12_TRANSFER_PLAN *transfer = &transfers[operation];
        for (UINT index = 0; index < 2; ++index) {
            barriers[index].sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
            barriers[index].srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT | VK_PIPELINE_STAGE_2_HOST_BIT;
            barriers[index].srcAccessMask = VK_ACCESS_2_MEMORY_WRITE_BIT | VK_ACCESS_2_HOST_WRITE_BIT;
            barriers[index].dstStageMask = VK_PIPELINE_STAGE_2_TRANSFER_BIT;
            barriers[index].srcQueueFamilyIndex = barriers[index].dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
            barriers[index].buffer = index == 0 ? source : destination;
            barriers[index].offset = index == 0 ? transfer->source_offset : transfer->destination_offset;
            barriers[index].size = transfer->byte_size;
        }
        barriers[0].dstAccessMask = VK_ACCESS_2_TRANSFER_READ_BIT;
        barriers[1].srcAccessMask |= VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_HOST_READ_BIT;
        barriers[1].dstAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
        dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
        dependency.bufferMemoryBarrierCount = 2;
        dependency.pBufferMemoryBarriers = barriers;
        owner->barrier(recorded, &dependency);
        region.srcOffset = transfer->source_offset;
        region.dstOffset = transfer->destination_offset;
        region.size = transfer->byte_size;
        owner->copy(recorded, source, destination, 1, &region);

        if (transfer->destination_kind == QLDX12_BUFFER_READBACK) {
            barriers[1].srcStageMask = VK_PIPELINE_STAGE_2_TRANSFER_BIT;
            barriers[1].srcAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
            barriers[1].dstStageMask = VK_PIPELINE_STAGE_2_HOST_BIT;
            barriers[1].dstAccessMask = VK_ACCESS_2_HOST_READ_BIT;
            dependency.bufferMemoryBarrierCount = 1;
            dependency.pBufferMemoryBarriers = &barriers[1];
            owner->barrier(recorded, &dependency);
        }
    }
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

static HRESULT queue_transfer(uintptr_t handle, uint32_t family, VkCommandPool borrowed,
    VkBuffer source, VkBuffer destination, const QLDX12_TRANSFER_PLAN *transfer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    return queue_transfer_many(handle, family, borrowed, 1, &source, &destination,
        transfer, plan, completion, attempted);
}

HRESULT ql_dx12_queue_transfer(uintptr_t owner, uint32_t family, VkBuffer source,
    VkBuffer destination, const QLDX12_TRANSFER_PLAN *transfer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    return queue_transfer(owner, family, VK_NULL_HANDLE, source, destination, transfer,
        plan, completion, attempted);
}

HRESULT ql_dx12_queue_transfer_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkBuffer source, VkBuffer destination,
    const QLDX12_TRANSFER_PLAN *transfer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    if (pool == VK_NULL_HANDLE) {
        return E_INVALIDARG;
    }
    return queue_transfer(owner, family, pool, source, destination, transfer,
        plan, completion, attempted);
}

/* Each attempted native command owns a descriptor pool until the same receipt
 * releases its command buffer. Every draw/dispatch gets independent set data. */
static const QLDX12_ROOT_CBV_BATCH *uniform_batch_at(const QLDX12_ROOT_CBV_BATCH *first,SIZE_T stride,UINT i){return (const void*)((const BYTE*)first+(SIZE_T)i*stride);}
static HRESULT prepare_uniform_sets(struct queue_owner *owner,UINT count,const QLDX12_ROOT_CBV_BATCH *first,SIZE_T stride,VkDescriptorPool *pool_out,VkDescriptorSet **sets_out,struct uniform_scratch_buffer **scratch_out)
{
    *pool_out=VK_NULL_HANDLE;*sets_out=NULL;*scratch_out=NULL;struct uniform_scratch_buffer *scratch_buffers=NULL;UINT used=0,total=0,totals[7]={0},widest=0,metadata_capacity=512;
    for(UINT i=0;i<count;++i){const QLDX12_ROOT_CBV_BATCH *batch=uniform_batch_at(first,stride,i);if(batch->counter_bindings&~batch->bounds_mask || (batch->counter_bindings && !batch->uniform_count))return E_INVALIDARG;if(!batch->uniform_count)continue;
        if(!batch->uniform_layout || !batch->uniform_bindings || batch->uniform_count>QLDX12_UNIFORM_CAPACITY(batch) || batch->uniform_count>batch->uniform_bindings || total>UINT32_MAX-batch->uniform_bindings)return E_INVALIDARG;
        UINT declared=0;for(UINT type=0;type<4;++type){if(batch->descriptor_counts[type]>batch->uniform_bindings || UINT32_MAX-totals[type]<batch->descriptor_counts[type])return E_INVALIDARG;totals[type]+=batch->descriptor_counts[type];declared+=batch->descriptor_counts[type];}
        if(batch->storage_image_count>batch->uniform_bindings || UINT32_MAX-totals[4]<batch->storage_image_count)return E_INVALIDARG;totals[4]+=batch->storage_image_count;declared+=batch->storage_image_count;
        if(batch->texel_count>batch->uniform_bindings || UINT32_MAX-totals[5]<batch->texel_count)return E_INVALIDARG;totals[5]+=batch->texel_count;declared+=batch->texel_count;
        if(batch->storage_texel_count>batch->uniform_bindings || UINT32_MAX-totals[6]<batch->storage_texel_count)return E_INVALIDARG;totals[6]+=batch->storage_texel_count;declared+=batch->storage_texel_count;
        BOOL packed=FALSE;for(UINT b=0;b<256;++b)if(batch->windows[b].count && (batch->windows[b].first || batch->windows[b].count!=batch->array_counts[b%64]))packed=TRUE;
        if(declared>batch->uniform_bindings || (!packed && declared!=batch->uniform_bindings))return E_INVALIDARG;
        total+=declared;used++;if(batch->uniform_count>widest)widest=batch->uniform_count;
        if(batch->bounds_mask){if(!batch->bounds_layout || !batch->create_metadata)return E_INVALIDARG;totals[3]++;used++;UINT entries=64;for(UINT b=0;b<64;++b)if(batch->bounds_mask&(UINT64_C(1)<<b)){UINT n=batch->array_counts[b]?batch->array_counts[b]:1;if(n>128)return E_INVALIDARG;entries+=n;if(batch->array_counts[b]&&(batch->counter_bindings&(UINT64_C(1)<<b)))entries+=n;}if(entries*8>metadata_capacity)metadata_capacity=entries*8;}
    }
    if(!used)return S_OK;
    if(owner->command_inflight || owner->uniform_pool || owner->uniform_scratch)return DXGI_ERROR_WAS_STILL_DRAWING;
    PFN_vkCreateDescriptorPool create=(PFN_vkCreateDescriptorPool)(uintptr_t)owner->get(owner->device,"vkCreateDescriptorPool");
    PFN_vkAllocateDescriptorSets allocate=(PFN_vkAllocateDescriptorSets)(uintptr_t)owner->get(owner->device,"vkAllocateDescriptorSets");
    PFN_vkUpdateDescriptorSets update=(PFN_vkUpdateDescriptorSets)(uintptr_t)owner->get(owner->device,"vkUpdateDescriptorSets");
    owner->destroy_uniform_pool=(PFN_vkDestroyDescriptorPool)(uintptr_t)owner->get(owner->device,"vkDestroyDescriptorPool");
    owner->bind_uniform_sets=(PFN_vkCmdBindDescriptorSets)(uintptr_t)owner->get(owner->device,"vkCmdBindDescriptorSets");
    if(!create || !allocate || !update || !owner->destroy_uniform_pool || !owner->bind_uniform_sets)return E_NOINTERFACE;
    SIZE_T set_bytes=(SIZE_T)count*sizeof(VkDescriptorSet),element_bytes=sizeof(VkWriteDescriptorSet)+sizeof(VkDescriptorBufferInfo)+sizeof(VkDescriptorImageInfo)+sizeof(VkBufferView);if(set_bytes>SIZE_MAX-metadata_capacity || widest>(SIZE_MAX-set_bytes-metadata_capacity)/element_bytes)return E_OUTOFMEMORY;SIZE_T scratch_bytes=(SIZE_T)widest*element_bytes;
    VkDescriptorSet *sets=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,set_bytes+scratch_bytes+metadata_capacity);if(!sets)return E_OUTOFMEMORY;
    BYTE *scratch=(BYTE*)sets+set_bytes;
    const VkDescriptorType types[7]={VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER,VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,VK_DESCRIPTOR_TYPE_SAMPLER,VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,VK_DESCRIPTOR_TYPE_STORAGE_IMAGE,VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER,VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER};
    VkDescriptorPoolSize sizes[7]={{0}};UINT size_count=0;for(UINT type=0;type<7;++type)if(totals[type])sizes[size_count++]=(VkDescriptorPoolSize){types[type],totals[type]};
    VkDescriptorPoolCreateInfo info={0};info.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO;info.maxSets=used;info.poolSizeCount=size_count;info.pPoolSizes=sizes;
    VkDescriptorPool pool=VK_NULL_HANDLE;VkResult vk=create(owner->device,&info,NULL,&pool);HRESULT status;
    if(vk!=VK_SUCCESS){HeapFree(GetProcessHeap(),0,sets);return result(vk);}if(!pool){HeapFree(GetProcessHeap(),0,sets);return E_FAIL;}
    for(UINT i=0;i<count;++i){const QLDX12_ROOT_CBV_BATCH *batch=uniform_batch_at(first,stride,i);if(!batch->uniform_count)continue;
        VkDescriptorSetAllocateInfo allocation={0};allocation.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO;allocation.descriptorPool=pool;allocation.descriptorSetCount=1;allocation.pSetLayouts=&batch->uniform_layout;
        VkDescriptorSet set=VK_NULL_HANDLE;vk=allocate(owner->device,&allocation,&set);if(vk!=VK_SUCCESS){status=result(vk);goto failed;}if(!set){status=E_FAIL;goto failed;}sets[i]=set;
        uint32_t *metadata=(void*)(scratch+scratch_bytes);ZeroMemory(metadata,metadata_capacity);UINT metadata_entries=64;for(UINT b=0;b<64;++b)if(batch->bounds_mask&(UINT64_C(1)<<b)){UINT n=batch->array_counts[b]?batch->array_counts[b]:1;metadata[b*2]=metadata_entries;metadata[b*2+1]=n;metadata_entries+=n;if(batch->array_counts[b]&&(batch->counter_bindings&(UINT64_C(1)<<b)))metadata_entries+=n;}const uint32_t metadata_bytes=metadata_entries*8;
        ZeroMemory(scratch,scratch_bytes);VkWriteDescriptorSet *writes=(void*)scratch;VkDescriptorBufferInfo *buffers=(void*)(scratch+widest*sizeof(*writes));VkDescriptorImageInfo *images=(void*)((BYTE*)buffers+widest*sizeof(*buffers));VkBufferView *texels=(void*)(images+widest);
        uint64_t counters=0;UINT counter_elements[64]={0};UINT written=0;for(UINT j=0;j<batch->uniform_count;++j){const QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[j];
            const UINT logical=step->binding%64;
            const BOOL counter=step->binding>=128 && step->binding<192;
            const BOOL storage_texel=step->kind==7;const BOOL texel=step->binding>=192 || storage_texel;
            if(step->kind>7 || step->binding>=256 || (texel?((storage_texel?(step->binding<64 || step->binding>=128):step->kind!=6) || !(batch->bounds_mask&(UINT64_C(1)<<logical))):counter?(step->kind!=4 || step->array_element!=counter_elements[logical] || (step->counter_fault_context?(step->buffer||step->offset||step->bytes!=8||!batch->array_counts[logical]||!batch->create_counter_fault||!batch->read_counter_fault||!batch->report_counter_fault):(!step->buffer||step->bytes!=4)) || !(batch->counter_bindings&(UINT64_C(1)<<logical))):(step->binding>=64 && (step->kind!=3 || !batch->array_counts[logical] || !(batch->bounds_mask&(UINT64_C(1)<<logical))))) || step->array_element>=(batch->array_counts[logical]?batch->array_counts[logical]:1)){status=E_INVALIDARG;goto failed;}
            if(!counter&&step->counter_fault_context){status=E_INVALIDARG;goto failed;}
            if(counter){counters|=UINT64_C(1)<<logical;counter_elements[logical]++;}
            QLDX12_DESCRIPTOR_WINDOW window={0};if(!counter)window=batch->windows[step->binding];
            if(window.count && !ql_dx12_window_has(&window,step->array_element)){
                if(((step->kind==1 || step->kind==5) && (step->image || step->view || (step->kind==5 && step->image_metadata))) || ((step->kind==3 || step->kind==4) && step->buffer) || ((step->kind==6 || step->kind==7) && step->buffer) || (step->kind!=1 && step->kind!=3 && step->kind!=4 && step->kind!=5 && step->kind!=6 && step->kind!=7)){status=E_INVALIDARG;goto failed;}continue;
            }
            writes[written].sType=VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;writes[written].dstSet=set;writes[written].dstBinding=step->binding;writes[written].dstArrayElement=window.count?ql_dx12_window_rank(&window,step->array_element):step->array_element;writes[written].descriptorCount=1;writes[written].descriptorType=types[step->kind==4?3:step->kind==5?4:step->kind==6?5:step->kind==7?6:step->kind];
            if(texel){
                const UINT mapping=storage_texel?0:(step->mapping?step->mapping:0x1688u);
                if(!storage_texel && ((mapping&~0x1fffu) || !(mapping&0x1000u))){status=E_INVALIDARG;goto failed;}
                for(UINT lane=0;!storage_texel && lane<4;++lane)if(((mapping>>(lane*3))&7)>5){status=E_INVALIDARG;goto failed;}
                const UINT metadata_entry=(metadata[logical*2]+step->array_element)*2;
                writes[written].pTexelBufferView=&texels[written];
                if(step->buffer){
                    PFN_vkCreateBufferView create_view=(PFN_vkCreateBufferView)(uintptr_t)owner->get(owner->device,"vkCreateBufferView");PFN_vkDestroyBufferView destroy_view=(PFN_vkDestroyBufferView)(uintptr_t)owner->get(owner->device,"vkDestroyBufferView");
                    if(!create_view || !destroy_view || !step->texel_format || !step->bytes){status=E_NOINTERFACE;goto failed;}
                    struct uniform_scratch_buffer *view=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*view));if(!view){status=E_OUTOFMEMORY;goto failed;}
                    VkBufferViewCreateInfo info={.sType=VK_STRUCTURE_TYPE_BUFFER_VIEW_CREATE_INFO,.buffer=step->buffer,.format=step->texel_format,.offset=step->offset,.range=step->bytes};
                    VkBufferView created=VK_NULL_HANDLE;VkResult made=create_view(owner->device,&info,NULL,&created);if(made!=VK_SUCCESS || !created){HeapFree(GetProcessHeap(),0,view);status=made!=VK_SUCCESS?result(made):E_FAIL;goto failed;}
                    view->device=owner->device;view->texel_view=created;view->destroy_texel_view=destroy_view;view->next=scratch_buffers;scratch_buffers=view;texels[written]=created;
                    extern uint32_t ql_dx12_native_buffer_srv_texel_bytes(uint32_t);
                    /* Format facts were validated before recording. The Vulkan
                     * block size also establishes the exact element bound. */
                    const UINT bytes=ql_dx12_buffer_srv_vk_bytes(step->texel_format);if(!bytes || step->bytes%bytes || step->bytes/bytes>UINT32_MAX){status=E_INVALIDARG;goto failed;}
                    const UINT bias=storage_texel?(step->mapping&0x0fffffffu):0;
                    if(bias>=step->bytes/bytes){status=E_INVALIDARG;goto failed;}
                    metadata[metadata_entry]=storage_texel?step->mapping:mapping|(ql_dx12_buffer_srv_vk_default_ones(step->texel_format)<<16);
                    metadata[metadata_entry+1]=(UINT)(step->bytes/bytes)-bias;
                }
            }
            else if(!step->kind || step->kind==3 || step->kind==4){
                buffers[written].buffer=step->buffer;buffers[written].offset=step->offset;buffers[written].range=step->bytes;writes[written].pBufferInfo=&buffers[written];
                if(counter&&step->counter_fault_context){
                    struct uniform_scratch_buffer *view=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*view));if(!view){status=E_OUTOFMEMORY;goto failed;}
                    status=batch->create_counter_fault(batch->scratch_context,&view->owner,&view->buffer);if(FAILED(status)){HeapFree(GetProcessHeap(),0,view);goto failed;}
                    view->set=set;view->bytes=8;view->read_counter_fault=batch->read_counter_fault;view->report_counter_fault=batch->report_counter_fault;view->fault_context=step->counter_fault_context;view->next=scratch_buffers;scratch_buffers=view;
                    buffers[written].buffer=view->buffer;metadata[(metadata[logical*2]+batch->array_counts[logical]+step->array_element)*2]=1;
                }
                if(step->kind>=3 && step->buffer){
                    if(!batch->storage_alignment || !step->bytes || step->offset%4 || step->bytes%4){status=E_INVALIDARG;goto failed;}
                    if(counter){if(step->offset%batch->storage_alignment){status=E_INVALIDARG;goto failed;}}
                    else if(batch->bounds_mask&(UINT64_C(1)<<logical)){
                        const uint64_t bias=step->offset%batch->storage_alignment;
                        if(bias%4 || bias/4>UINT32_MAX || step->bytes>UINT64_C(0xfffffffc)-bias){status=E_INVALIDARG;goto failed;}
                        metadata[(metadata[logical*2]+step->array_element)*2]=(uint32_t)(bias/4);metadata[(metadata[logical*2]+step->array_element)*2+1]=(uint32_t)(step->bytes/4);
                        buffers[written].offset-=bias;buffers[written].range+=bias;
                    }else if(step->kind==4){status=E_INVALIDARG;goto failed;}
                    else if(step->offset%batch->storage_alignment){
                        if(!batch->create_scratch){status=E_INVALIDARG;goto failed;}
                        if(!owner->copy)owner->copy=(PFN_vkCmdCopyBuffer)(uintptr_t)owner->get(owner->device,"vkCmdCopyBuffer");
                        if(!owner->copy){status=E_NOINTERFACE;goto failed;}
                        struct uniform_scratch_buffer *view=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*view));if(!view){status=E_OUTOFMEMORY;goto failed;}
                        status=batch->create_scratch(batch->scratch_context,step->bytes,&view->owner,&view->buffer);if(FAILED(status)){HeapFree(GetProcessHeap(),0,view);goto failed;}
                        view->set=set;view->source=step->buffer;view->offset=step->offset;view->bytes=step->bytes;view->next=scratch_buffers;scratch_buffers=view;
                        buffers[written].buffer=view->buffer;buffers[written].offset=0;
                    }
                }
            }
            else {if((((step->kind==1 || step->kind==5) && (step->image || (step->image_metadata&1)))||(step->kind==2 && step->sampler)) && (batch->bounds_mask&(UINT64_C(1)<<logical))){
                    const UINT entry=(metadata[logical*2]+step->array_element)*2;
                    metadata[entry]=(UINT)step->image_metadata;metadata[entry+1]=(UINT)(step->image_metadata>>32);
                }
                VkDescriptorImageInfo *image=&images[written];image->imageView=(step->kind==1 && (step->image_metadata>>63) && (step->image_metadata&1))?VK_NULL_HANDLE:step->view;image->sampler=step->sampler;image->imageLayout=step->kind==1?(step->shader_layout?step->shader_layout:VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL):step->kind==5?VK_IMAGE_LAYOUT_GENERAL:VK_IMAGE_LAYOUT_UNDEFINED;writes[written].pImageInfo=image;}
            if(step->comparison_copy.source){
                const QLDX12_COMPARISON_COPY *copy=&step->comparison_copy;
                if(step->kind!=1 || !step->image || copy->destination!=step->image || !copy->extent.width || !copy->extent.height || !copy->source_range.levelCount || copy->source_range.levelCount!=copy->destination_range.levelCount || copy->source_range.layerCount!=copy->destination_range.layerCount || copy->source_range.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT || copy->destination_range.aspectMask!=VK_IMAGE_ASPECT_DEPTH_BIT || (copy->texel_bytes!=2 && copy->texel_bytes!=4) || !batch->create_scratch){status=E_INVALIDARG;goto failed;}
                struct uniform_scratch_buffer *view=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*view));if(!view){status=E_OUTOFMEMORY;goto failed;}
                view->bytes=((uint64_t)copy->extent.width*copy->extent.height*copy->texel_bytes+3)&~UINT64_C(3);
                status=batch->create_scratch(batch->scratch_context,view->bytes,&view->owner,&view->buffer);if(FAILED(status)){HeapFree(GetProcessHeap(),0,view);goto failed;}
                view->comparison_copy=*copy;view->set=set;view->next=scratch_buffers;scratch_buffers=view;
                owner->comparison_to_buffer=(PFN_vkCmdCopyImageToBuffer)(uintptr_t)owner->get(owner->device,"vkCmdCopyImageToBuffer");
                owner->comparison_to_image=(PFN_vkCmdCopyBufferToImage)(uintptr_t)owner->get(owner->device,"vkCmdCopyBufferToImage");
                if(!owner->comparison_to_buffer || !owner->comparison_to_image){status=E_NOINTERFACE;goto failed;}
            }
            ++written;
        }
        if(counters!=batch->counter_bindings){status=E_INVALIDARG;goto failed;}for(UINT b=0;b<64;++b)if((counters&(UINT64_C(1)<<b)) && counter_elements[b]!=(batch->array_counts[b]?batch->array_counts[b]:1)){status=E_INVALIDARG;goto failed;}
        update(owner->device,written,writes,0,NULL);
        if(batch->bounds_mask){
            struct uniform_scratch_buffer *view=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*view));if(!view){status=E_OUTOFMEMORY;goto failed;}
            status=batch->create_metadata(batch->scratch_context,metadata,metadata_bytes,&view->owner,&view->buffer);if(FAILED(status)){HeapFree(GetProcessHeap(),0,view);goto failed;}
            view->set=set;view->bytes=metadata_bytes;view->next=scratch_buffers;scratch_buffers=view;
            allocation.pSetLayouts=&batch->bounds_layout;vk=allocate(owner->device,&allocation,&view->bounds_set);
            if(vk!=VK_SUCCESS || !view->bounds_set){status=vk!=VK_SUCCESS?result(vk):E_FAIL;goto failed;}
            VkDescriptorBufferInfo bounds={view->buffer,0,metadata_bytes};VkWriteDescriptorSet write={0};write.sType=VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET;write.dstSet=view->bounds_set;write.descriptorCount=1;write.descriptorType=VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;write.pBufferInfo=&bounds;
            update(owner->device,1,&write,0,NULL);
        }
    }
    *pool_out=pool;*sets_out=sets;*scratch_out=scratch_buffers;return S_OK;
failed:
    owner->destroy_uniform_pool(owner->device,pool,NULL);release_uniform_scratch(scratch_buffers);HeapFree(GetProcessHeap(),0,sets);return status;
}

/* The typed native owner has admitted a resource-free compute PSO and retained
 * it plus the actual allocator pool. The shared submit engine retains command
 * storage after any actual queue attempt, including an uncertain failure. */
static void bind_bounds_set(struct queue_owner *owner,VkCommandBuffer command,VkPipelineBindPoint point,VkPipelineLayout layout,VkDescriptorSet set){
 for(const struct uniform_scratch_buffer *view=owner->uniform_scratch;view;view=view->next)if(view->set==set && view->bounds_set)owner->bind_uniform_sets(command,point,layout,1,1,&view->bounds_set,0,NULL);
}
static void record_comparison_copy(struct queue_owner *owner,VkCommandBuffer command,const struct uniform_scratch_buffer *scratch)
{
 const QLDX12_COMPARISON_COPY *copy=&scratch->comparison_copy;
 VkImageMemoryBarrier2 images[2]={{.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_MEMORY_READ_BIT,
  .dstStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT,.oldLayout=copy->source_idle,.newLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
  .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=copy->source,.subresourceRange=copy->source_range},
 {.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.dstStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT,
  .oldLayout=VK_IMAGE_LAYOUT_UNDEFINED,.newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=copy->destination,.subresourceRange=copy->destination_range}};
 VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=2,.pImageMemoryBarriers=images};owner->rendering_barrier(command,&dependency);
 for(UINT layer=0;layer<copy->source_range.layerCount;++layer)for(UINT mip=0;mip<copy->source_range.levelCount;++mip){
  VkBufferMemoryBarrier2 b={.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
   .dstStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.buffer=scratch->buffer,.size=scratch->bytes};
  VkDependencyInfo bd={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.bufferMemoryBarrierCount=1,.pBufferMemoryBarriers=&b};owner->rendering_barrier(command,&bd);
  VkBufferImageCopy region={.imageSubresource={VK_IMAGE_ASPECT_COLOR_BIT,copy->source_range.baseMipLevel+mip,copy->source_range.baseArrayLayer+layer,1},
   .imageExtent={copy->extent.width>>mip?copy->extent.width>>mip:1,copy->extent.height>>mip?copy->extent.height>>mip:1,1}};
  owner->comparison_to_buffer(command,copy->source,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,scratch->buffer,1,&region);
  b.srcStageMask=b.dstStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT;b.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;b.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;owner->rendering_barrier(command,&bd);
  region.imageSubresource=(VkImageSubresourceLayers){VK_IMAGE_ASPECT_DEPTH_BIT,copy->destination_range.baseMipLevel+mip,copy->destination_range.baseArrayLayer+layer,1};
  owner->comparison_to_image(command,scratch->buffer,copy->destination,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&region);
 }
 for(UINT i=0;i<2;++i){images[i].srcStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT;images[i].srcAccessMask=i?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT;
  images[i].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;images[i].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;
  images[i].oldLayout=images[i].newLayout;images[i].newLayout=i?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:copy->source_idle;}
 owner->rendering_barrier(command,&dependency);
}
static void record_cbv_reads(struct queue_owner *owner,VkCommandBuffer command,const QLDX12_ROOT_CBV_BATCH *batch,BOOL before,VkDescriptorSet set)
{
    if(before){
            for(const struct uniform_scratch_buffer *view=owner->uniform_scratch;view;view=view->next)if(view->set==set && view->bounds_set){
                VkBufferMemoryBarrier2 barrier={0};barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;barrier.srcStageMask=VK_PIPELINE_STAGE_2_HOST_BIT;barrier.srcAccessMask=VK_ACCESS_2_HOST_WRITE_BIT;barrier.dstStageMask=(VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT|VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT);barrier.dstAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT;barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.buffer=view->buffer;barrier.size=view->bytes;
                VkDependencyInfo dep={0};dep.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dep.bufferMemoryBarrierCount=1;dep.pBufferMemoryBarriers=&barrier;owner->rendering_barrier(command,&dep);
            }
    }
    for(const struct uniform_scratch_buffer *view=owner->uniform_scratch;view;view=view->next)if(view->set==set&&view->read_counter_fault){
        VkBufferMemoryBarrier2 b={0};b.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;b.srcStageMask=before?(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT):(VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT|VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT);b.dstStageMask=before?(VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT|VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT):(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT);b.srcAccessMask=before?(VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT):(VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT);b.dstAccessMask=before?(VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT):(VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT);b.srcQueueFamilyIndex=b.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;b.buffer=view->buffer;b.size=8;VkDependencyInfo dep={0};dep.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dep.bufferMemoryBarrierCount=1;dep.pBufferMemoryBarriers=&b;owner->rendering_barrier(command,&dep);
    }
    if(before)for(const struct uniform_scratch_buffer *view=owner->uniform_scratch;view;view=view->next){
        if(view->set!=set || view->bounds_set || view->read_counter_fault)continue;
        if(view->comparison_copy.source){record_comparison_copy(owner,command,view);continue;}
        VkBufferMemoryBarrier2 source={0};source.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        source.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;source.dstStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT;
        source.srcAccessMask=VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;source.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;
        source.srcQueueFamilyIndex=source.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;source.buffer=view->source;source.offset=view->offset;source.size=view->bytes;
        VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.bufferMemoryBarrierCount=1;dependency.pBufferMemoryBarriers=&source;owner->rendering_barrier(command,&dependency);
        VkBufferCopy region={view->offset,0,view->bytes};owner->copy(command,view->source,view->buffer,1,&region);
    }
    for(UINT i=0;i<batch->uniform_count;++i){const QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[i];if((step->kind!=1&&step->kind!=5) || !step->image || (step->kind==1 && (step->image_metadata>>63) && (step->image_metadata&1)))continue;
        BOOL duplicate=FALSE;for(UINT j=0;j<i;++j){const QLDX12_UNIFORM_STEP *old=&QLDX12_UNIFORM_STEPS(batch)[j];if(old->kind==step->kind && !(old->kind==1 && (old->image_metadata>>63) && (old->image_metadata&1)) && old->image==step->image && !memcmp(&old->range,&step->range,sizeof(step->range)))duplicate=TRUE;}if(duplicate)continue;
        const VkPipelineStageFlags2 shaders=VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT|VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;
        VkImageMemoryBarrier2 barrier={0};barrier.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
        barrier.srcStageMask=before?VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT:shaders;barrier.dstStageMask=before?shaders:VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        const VkAccessFlags2 access=step->kind==5?VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT:VK_ACCESS_2_SHADER_SAMPLED_READ_BIT;
        barrier.srcAccessMask=before?VK_ACCESS_2_MEMORY_WRITE_BIT:access;barrier.dstAccessMask=before?access:(VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT);
        const VkImageLayout attachment=(step->range.aspectMask&VK_IMAGE_ASPECT_DEPTH_BIT)?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:step->idle_layout?step->idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        const VkImageLayout shader_layout=step->kind==5?VK_IMAGE_LAYOUT_GENERAL:step->shader_layout?step->shader_layout:VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL;barrier.oldLayout=before?attachment:shader_layout;barrier.newLayout=before?shader_layout:attachment;
        barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.image=step->image;barrier.subresourceRange=step->range;
        VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.imageMemoryBarrierCount=1;dependency.pImageMemoryBarriers=&barrier;owner->rendering_barrier(command,&dependency);
    }
    for(UINT i=0;i<batch->uniform_count;++i){const QLDX12_UNIFORM_STEP *step=&QLDX12_UNIFORM_STEPS(batch)[i];if(!step->buffer)continue;
        const VkPipelineStageFlags2 shaders=VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT|VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;
        VkBufferMemoryBarrier2 barrier={0};barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        barrier.srcStageMask=before?(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT):shaders;barrier.dstStageMask=before?shaders:(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT);
        const VkAccessFlags2 read=step->kind==6?VK_ACCESS_2_SHADER_SAMPLED_READ_BIT:step->kind>=3?(VK_ACCESS_2_SHADER_STORAGE_READ_BIT|((step->kind==4 || step->kind==7)?VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT:0)):VK_ACCESS_2_UNIFORM_READ_BIT;
        barrier.srcAccessMask=before?(VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT):read;barrier.dstAccessMask=before?read:(VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT|((step->kind==4 || step->kind==7)?VK_ACCESS_2_HOST_READ_BIT:0));
        barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.buffer=step->buffer;barrier.offset=step->offset;barrier.size=step->bytes;
        if(step->kind==3)for(const struct uniform_scratch_buffer *view=owner->uniform_scratch;view;view=view->next)if(view->set==set && view->source==step->buffer && view->offset==step->offset && view->bytes==step->bytes){
            barrier.buffer=view->buffer;barrier.offset=0;if(before){barrier.srcStageMask=VK_PIPELINE_STAGE_2_TRANSFER_BIT;barrier.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;}break;
        }
        VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.bufferMemoryBarrierCount=1;dependency.pBufferMemoryBarriers=&barrier;owner->rendering_barrier(command,&dependency);
    }

    for(uint32_t i=0;i<batch->count;++i){const QLDX12_ROOT_CBV_STEP *step=&batch->entries[i];
        VkBufferMemoryBarrier2 barrier={0};VkDependencyInfo dependency={0};barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        const VkPipelineStageFlags2 shaders=VK_PIPELINE_STAGE_2_ALL_GRAPHICS_BIT|VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;
        barrier.srcStageMask=before?(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT):shaders;
        barrier.dstStageMask=before?shaders:(VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT);
        const VkAccessFlags2 access=VK_ACCESS_2_SHADER_READ_BIT|(step->kind==4?VK_ACCESS_2_SHADER_WRITE_BIT:0);
        barrier.srcAccessMask=before?(VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT):access;
        barrier.dstAccessMask=before?access:(VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT|(step->kind==4?VK_ACCESS_2_HOST_READ_BIT:0));
        barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.buffer=step->buffer;barrier.offset=step->offset;barrier.size=step->bytes;
        dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.bufferMemoryBarrierCount=1;dependency.pBufferMemoryBarriers=&barrier;owner->rendering_barrier(command,&dependency);
    }
}

/* Shared argument visibility for graphics and compute indirect execution. */
static void record_indirect_barrier(struct queue_owner *owner, VkCommandBuffer command,
    VkBuffer buffer, const QLDX12_NC_INDIRECT_WORK *work, BOOL before)
{
    VkBufferMemoryBarrier2 barrier = {0};
    VkDependencyInfo dependency = {0};
    const VkPipelineStageFlags2 general = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT | VK_PIPELINE_STAGE_2_HOST_BIT;
    barrier.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
    barrier.srcStageMask = before ? general : VK_PIPELINE_STAGE_2_DRAW_INDIRECT_BIT;
    barrier.dstStageMask = before ? VK_PIPELINE_STAGE_2_DRAW_INDIRECT_BIT : general;
    barrier.srcAccessMask = before ? VK_ACCESS_2_MEMORY_WRITE_BIT | VK_ACCESS_2_HOST_WRITE_BIT : VK_ACCESS_2_INDIRECT_COMMAND_READ_BIT;
    barrier.dstAccessMask = before ? VK_ACCESS_2_INDIRECT_COMMAND_READ_BIT : VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT | VK_ACCESS_2_HOST_WRITE_BIT;
    barrier.srcQueueFamilyIndex = barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.buffer = buffer; barrier.offset = work->offset; barrier.size = work->bytes;
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.bufferMemoryBarrierCount = 1; dependency.pBufferMemoryBarriers = &barrier;
    owner->rendering_barrier(command, &dependency);
}

static void record_compute_step(struct queue_owner *owner,VkCommandBuffer recorded,VkPipeline pipeline,const QLDX12_NC_DISPATCH_ARGUMENTS *arguments,VkPipelineLayout layout,const QLDX12_NC_ROOT_CONSTANTS *constants,const QLDX12_ROOT_CBV_BATCH *cbvs,VkBuffer indirect_buffer,const QLDX12_NC_INDIRECT_WORK *indirect,VkDescriptorSet set,PFN_vkCmdDispatchIndirect dispatch_indirect,PFN_vkCmdPushConstants push)
{
        if((*indirect).buffer_token && !(*indirect).count){owner->bind_pipeline(recorded,VK_PIPELINE_BIND_POINT_COMPUTE,pipeline);return;}
        if ((*indirect).buffer_token) record_indirect_barrier(owner, recorded, indirect_buffer, &(*indirect), TRUE);
        record_cbv_reads(owner,recorded,&(*cbvs),TRUE,set);
        owner->bind_pipeline(recorded, VK_PIPELINE_BIND_POINT_COMPUTE, pipeline);
        if(set){
            owner->bind_uniform_sets(recorded,VK_PIPELINE_BIND_POINT_COMPUTE,layout,0,1,&set,0,NULL);
            bind_bounds_set(owner,recorded,VK_PIPELINE_BIND_POINT_COMPUTE,layout,set);
        }
        if((*constants).words)push(recorded,layout,VK_SHADER_STAGE_VERTEX_BIT|VK_SHADER_STAGE_FRAGMENT_BIT|VK_SHADER_STAGE_COMPUTE_BIT|VK_SHADER_STAGE_GEOMETRY_BIT|VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT|VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT,0,(*constants).words*4,(*constants).values);
        if((*indirect).buffer_token){
            VkDeviceSize offset=(*indirect).offset;
            for(uint32_t draw=0;draw<(*indirect).count;++draw){dispatch_indirect(recorded,indirect_buffer,offset);offset+=(*indirect).stride;}
        }else owner->dispatch(recorded, (*arguments).x, (*arguments).y, (*arguments).z);
        record_cbv_reads(owner,recorded,&(*cbvs),FALSE,set);
        if ((*indirect).buffer_token) record_indirect_barrier(owner, recorded, indirect_buffer, &(*indirect), FALSE);
}

HRESULT ql_dx12_queue_compute_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, uint32_t count, const VkPipeline *pipelines, const QLDX12_NC_DISPATCH_ARGUMENTS *arguments,const VkPipelineLayout *layouts,const QLDX12_NC_ROOT_CONSTANTS *constants,const QLDX12_ROOT_CBV_BATCH *cbvs,const VkBuffer *indirect_buffers,const QLDX12_NC_INDIRECT_WORK *indirect,const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    HRESULT status;

    if (!owner || pool == VK_NULL_HANDLE || !count || count > QLDX12_NC_COMPUTE_STREAM_LIMIT || !pipelines ||
        !indirect_buffers || !indirect || !cbvs || !constants || !layouts || !arguments || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;
    for (uint32_t i = 0; i < count; ++i) if (pipelines[i] == VK_NULL_HANDLE) return E_INVALIDARG;
    BOOL direct_required=FALSE,indirect_required=FALSE;
    for(uint32_t i=0;i<count;++i){if(indirect[i].buffer_token){if(!indirect_buffers[i])return E_INVALIDARG;if(indirect[i].count)indirect_required=TRUE;}else direct_required=TRUE;}
    PFN_vkCmdDispatchIndirect dispatch_indirect=indirect_required?(PFN_vkCmdDispatchIndirect)(uintptr_t)owner->get(owner->device,"vkCmdDispatchIndirect"):NULL;
    if(indirect_required && !dispatch_indirect)return E_NOINTERFACE;
    BOOL push_required=FALSE;
    for(uint32_t i=0;i<count;++i){if(!layouts[i] || constants[i].words>64)return E_INVALIDARG;if(constants[i].words && (!indirect[i].buffer_token || indirect[i].count))push_required=TRUE;}
    PFN_vkCmdPushConstants push=(PFN_vkCmdPushConstants)(uintptr_t)owner->get(owner->device,"vkCmdPushConstants");
    if(push_required && !push)return E_NOINTERFACE;
    status = compute_functions(owner,direct_required);

    if (FAILED(status)) {
        return status;
    }
    BOOL reads=indirect_required;for(uint32_t i=0;i<count;++i){if(cbvs[i].count>32 || cbvs[i].uniform_count>QLDX12_UNIFORM_CAPACITY(&cbvs[i]))return E_INVALIDARG;if(cbvs[i].count || cbvs[i].uniform_count)reads=TRUE;}
    if(reads && !owner->rendering_barrier)owner->rendering_barrier=(PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2");
    if(reads && !owner->rendering_barrier)return E_NOINTERFACE;
    VkDescriptorPool uniform_pool=VK_NULL_HANDLE;VkDescriptorSet *sets=NULL;struct uniform_scratch_buffer *scratch_buffers=NULL;
    status=prepare_uniform_sets(owner,count,cbvs,sizeof(*cbvs),&uniform_pool,&sets,&scratch_buffers);if(FAILED(status))return status;
    status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);
    if (FAILED(status)){if(uniform_pool)owner->destroy_uniform_pool(owner->device,uniform_pool,NULL);if(sets)HeapFree(GetProcessHeap(),0,sets);release_uniform_scratch(scratch_buffers);return status;}
    owner->uniform_pool=uniform_pool;owner->uniform_scratch=scratch_buffers;
    for(uint32_t i=0;i<count;++i)record_compute_step(owner,recorded,pipelines[i],&arguments[i],layouts[i],&constants[i],&cbvs[i],indirect_buffers[i],&indirect[i],sets?sets[i]:VK_NULL_HANDLE,dispatch_indirect,push);
    status=recorded_submit(owner, recorded, plan, completion, attempted);if(sets)HeapFree(GetProcessHeap(),0,sets);return status;
}

/* Resource construction owns the buffer in the Rust registry before this call.
 * The shared internal command pool is retained by the selected device; unlike
 * native list recording, no borrowed allocator pool is required here. */
HRESULT ql_dx12_queue_fill(uintptr_t handle, uint32_t family, VkBuffer buffer,
    VkDeviceSize bytes, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    VkBufferMemoryBarrier2 barrier = {0};
    VkDependencyInfo dependency = {0};
    HRESULT status;
    const VkDeviceSize fill_alignment = sizeof(uint32_t);

    if (!owner || buffer == VK_NULL_HANDLE || !bytes || bytes % fill_alignment ||
        !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;
    status = fill_functions(owner);

    if (FAILED(status)) {
        return status;
    }
    status = recorded_begin(owner, family, VK_NULL_HANDLE, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    barrier.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_TRANSFER_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
    barrier.srcQueueFamilyIndex = barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.buffer = buffer;
    barrier.size = bytes;
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.bufferMemoryBarrierCount = 1;
    dependency.pBufferMemoryBarriers = &barrier;
    owner->barrier(recorded, &dependency);
    owner->fill(recorded, buffer, 0, bytes, 0);
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_TRANSFER_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    owner->barrier(recorded, &dependency);
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

/* The selected backend requires Vulkan 1.3. Its core viewport minimum is 4096 and
 * bounds include [-8192, 8191]; Rust admits only nonnegative endpoints <=4096.
 * https://docs.vulkan.org/spec/latest/chapters/limits.html
 * Negative viewport height is core 1.1+: y=top+height and height=-height preserve
 * the native D3D orientation. This records state only, without raster output.
 * https://docs.vulkan.org/refpages/latest/refpages/source/VkViewport.html */
static void record_direct_state(struct queue_owner *owner, VkCommandBuffer recorded,
    VkPipeline pipeline, const QLDX12_NC_DIRECT_STATE *state,VkPrimitiveTopology topology)
{
    VkViewport viewport = {0};
    VkRect2D scissor = {0};

    viewport.x = state->viewport_x;
    viewport.y = state->viewport_y + state->viewport_height;
    viewport.width = state->viewport_width;
    viewport.height = -state->viewport_height;
    viewport.minDepth = state->min_depth;
    viewport.maxDepth = state->max_depth;
    scissor.offset.x = state->scissor_left;
    scissor.offset.y = state->scissor_top;
    scissor.extent.width = (uint32_t)(state->scissor_right - state->scissor_left);
    scissor.extent.height = (uint32_t)(state->scissor_bottom - state->scissor_top);
    owner->bind_graphics(recorded, VK_PIPELINE_BIND_POINT_GRAPHICS, pipeline);
    owner->set_topology(recorded,topology);
    owner->set_viewport(recorded, 1, &viewport);
    owner->set_scissor(recorded, 1, &scissor);
    owner->set_stencil_reference(recorded,VK_STENCIL_FACE_FRONT_AND_BACK,state->stencil_reference);
}

/* D3D arrays are immutable recording snapshots. Missing viewports or scissors
 * discard their viewport index. Vulkan requires positive viewport width and
 * nonzero counts, so those indices use a dummy viewport and an empty scissor. */
static void record_raster_arrays(struct queue_owner *owner,VkCommandBuffer command,
    VkPipeline pipeline,const QLDX12_NC_DIRECT_STATE *scalar,
    const QLDX12_NC_RASTER_ARRAYS *arrays,VkExtent2D extent,VkPrimitiveTopology topology)
{
    if(!arrays->enabled){record_direct_state(owner,command,pipeline,scalar,topology);return;}
    VkViewport viewports[16]={{0}};VkRect2D scissors[16]={0};
    uint32_t count=arrays->viewport_count>arrays->scissor_count?arrays->viewport_count:arrays->scissor_count;
    if(!count)count=1;
    for(uint32_t i=0;i<count;++i){
        const QLDX12_NC_DIRECT_STATE *v=&arrays->states[i];
        const BOOL active=i<arrays->viewport_count && i<arrays->scissor_count && v->viewport_width>0 && v->viewport_height>0;
        viewports[i]=(VkViewport){0,1,1,-1,0,1};
        if(i<arrays->viewport_count && v->viewport_width>0 && v->viewport_height>0)
            viewports[i]=(VkViewport){v->viewport_x,v->viewport_y+v->viewport_height,v->viewport_width,-v->viewport_height,v->min_depth,v->max_depth};
        if(active){
            int64_t left=v->scissor_left,top=v->scissor_top,right=v->scissor_right,bottom=v->scissor_bottom;
            if(left<0)left=0;if(top<0)top=0;if(right<left)right=left;if(bottom<top)bottom=top;
            if(left>extent.width)left=extent.width;if(right>extent.width)right=extent.width;
            if(top>extent.height)top=extent.height;if(bottom>extent.height)bottom=extent.height;
            scissors[i]=(VkRect2D){{(int32_t)left,(int32_t)top},{(uint32_t)(right-left),(uint32_t)(bottom-top)}};
        }
    }
    owner->bind_graphics(command,VK_PIPELINE_BIND_POINT_GRAPHICS,pipeline);
    owner->set_topology(command,topology);
    owner->set_viewport(command,count,viewports);owner->set_scissor(command,count,scissors);
    owner->set_stencil_reference(command,VK_STENCIL_FACE_FRONT_AND_BACK,scalar->stencil_reference);
}

/* Publish initialized CPU backing to external users without filling its bytes. */
HRESULT ql_dx12_queue_release_external(uintptr_t handle,uint32_t family,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct queue_owner *owner=(void*)handle;VkCommandBuffer recorded=VK_NULL_HANDLE;
    if(!owner || !owner->buffer_accesses || owner->buffer_accesses->count!=1)return E_INVALIDARG;
    HRESULT status=recorded_begin(owner,family,VK_NULL_HANDLE,plan,completion,attempted,&recorded);
    return FAILED(status)?status:recorded_submit(owner,recorded,plan,completion,attempted);
}

HRESULT ql_dx12_queue_empty_native(uintptr_t handle, uint32_t family, VkCommandPool pool,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    if (!owner || pool == VK_NULL_HANDLE || !plan || !completion || !attempted) return E_INVALIDARG;
    HRESULT status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);
    if (FAILED(status)) return status;
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

HRESULT ql_dx12_queue_direct_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkPipeline pipeline, const QLDX12_NC_DIRECT_STATE *state,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    HRESULT status;

    if (!owner || pool == VK_NULL_HANDLE || pipeline == VK_NULL_HANDLE || !state ||
        !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;
    status = direct_functions(owner);

    if (FAILED(status)) {
        return status;
    }
    status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    record_direct_state(owner, recorded, pipeline, state,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST);
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

/* Real optimal-image initialization shares the retained construction pool and
 * exact submit receipt with buffer fill. Only Rust's observed own target may
 * publish a native resource; all attempted failures remain drain-only cleanup. */
HRESULT ql_dx12_queue_image_initialize(uintptr_t handle,uint32_t family,VkImage image,uint32_t layers,VkImageAspectFlags aspect,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted){return ql_dx12_queue_image_initialize_mips(handle,family,image,layers,1,aspect,plan,completion,attempted);}
HRESULT ql_dx12_queue_image_initialize_mips(uintptr_t handle, uint32_t family, VkImage image,
    uint32_t array_layers,uint32_t mip_levels, VkImageAspectFlags aspect, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{return ql_dx12_queue_image_initialize_layout_mips(handle,family,image,array_layers,mip_levels,aspect,(aspect&VK_IMAGE_ASPECT_DEPTH_BIT)?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,plan,completion,attempted);}
HRESULT ql_dx12_queue_image_initialize_layout_mips(uintptr_t handle, uint32_t family, VkImage image,
    uint32_t array_layers,uint32_t mip_levels, VkImageAspectFlags aspect,VkImageLayout idle_layout, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    VkImageMemoryBarrier2 barrier = {0};
    VkDependencyInfo dependency = {0};
    VkClearColorValue zero = {0};
    VkImageSubresourceRange range = {0};
    PFN_vkCmdClearDepthStencilImage depth_clear = NULL;
    const BOOL depth = !!(aspect & VK_IMAGE_ASPECT_DEPTH_BIT);
    HRESULT status;

    if (!owner || image == VK_NULL_HANDLE || !array_layers || !mip_levels || (aspect != VK_IMAGE_ASPECT_COLOR_BIT && aspect != VK_IMAGE_ASPECT_DEPTH_BIT && aspect != (VK_IMAGE_ASPECT_DEPTH_BIT | VK_IMAGE_ASPECT_STENCIL_BIT)) || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;

    PFN_vkCmdPipelineBarrier2 image_barrier = (PFN_vkCmdPipelineBarrier2)(uintptr_t)
        owner->get(owner->device, "vkCmdPipelineBarrier2");
    if (depth) depth_clear = (PFN_vkCmdClearDepthStencilImage)(uintptr_t)owner->get(owner->device, "vkCmdClearDepthStencilImage");
    else if (!owner->clear_image) owner->clear_image = (PFN_vkCmdClearColorImage)(uintptr_t)owner->get(owner->device, "vkCmdClearColorImage");
    if (!image_barrier || (depth ? !depth_clear : !owner->clear_image)) return E_NOINTERFACE;
    owner->image_barrier = image_barrier;
    status = recorded_begin(owner, family, VK_NULL_HANDLE, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    range.aspectMask = aspect;
    range.levelCount = mip_levels;
    range.layerCount = array_layers;
    barrier.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_NONE;
    barrier.srcAccessMask = VK_ACCESS_2_NONE;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_CLEAR_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
    barrier.oldLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    barrier.newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.image = image;
    barrier.subresourceRange = range;
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.imageMemoryBarrierCount = 1;
    dependency.pImageMemoryBarriers = &barrier;
    owner->image_barrier(recorded, &dependency);
    if (depth) {
        const VkClearDepthStencilValue initial = {0.0f, 0};
        depth_clear(recorded, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &initial, 1, &range);
    } else owner->clear_image(recorded, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, &zero, 1, &range);
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_CLEAR_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
    barrier.dstStageMask = depth ? VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT | VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT : VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT;
    barrier.dstAccessMask = depth ? VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT | VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT : VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT;
    if(idle_layout==VK_IMAGE_LAYOUT_GENERAL){barrier.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;barrier.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;}
    barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    barrier.newLayout = idle_layout;
    owner->image_barrier(recorded, &dependency);
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

/* A sparse address-space image must not be cleared: unbound pages have no
 * memory and aliases may already contain application data. Only its initial
 * layout is established on the same observed queue receipt as other work. */
HRESULT ql_dx12_queue_image_initialize_sparse(uintptr_t handle,UINT family,VkImage image,UINT layers,UINT mips,VkImageAspectFlags aspect,VkImageLayout idle,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted){
    struct queue_owner *owner=(void*)handle;VkCommandBuffer command=VK_NULL_HANDLE;
    if(!owner||!image||!layers||!mips||(aspect!=VK_IMAGE_ASPECT_COLOR_BIT&&aspect!=VK_IMAGE_ASPECT_DEPTH_BIT)||!plan||!completion||!attempted)return E_INVALIDARG;
    *attempted=0;*completion=(QLDX12_QUEUE_COMPLETION){.outcome=QLDX12_QUEUE_FAILED,.completed=owner->completed};
    PFN_vkCmdPipelineBarrier2 barrier=(PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2");if(!barrier)return E_NOINTERFACE;
    owner->image_barrier=barrier;
    HRESULT status=recorded_begin(owner,family,VK_NULL_HANDLE,plan,completion,attempted,&command);if(FAILED(status))return status;
    VkImageMemoryBarrier2 image_barrier={.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_NONE,.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,.oldLayout=VK_IMAGE_LAYOUT_UNDEFINED,.newLayout=idle,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=image,.subresourceRange={aspect,0,mips,0,layers}};
    VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&image_barrier};barrier(command,&dependency);
    return recorded_submit(owner,command,plan,completion,attempted);
}

/* Compressed image clears are not Vulkan clear commands. Fill one block arena
 * with zero bits and copy it into every mip/layer,retaining it on the receipt. */
HRESULT ql_dx12_queue_image_initialize_blocks(uintptr_t handle,uint32_t family,VkImage image,VkExtent3D extent,UINT layers,UINT mips,UINT bytes_per_block,uintptr_t context,QLDX12_BLOCK_ZERO_CREATE create,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,UINT *attempted){
 struct queue_owner *owner=(void*)handle;VkCommandBuffer command=VK_NULL_HANDLE;
 if(!owner||!image||!extent.width||!extent.height||!extent.depth||!layers||!mips||(bytes_per_block!=8&&bytes_per_block!=16)||!create||!plan||!completion||!attempted)return E_INVALIDARG;
 *attempted=0;SecureZeroMemory(completion,sizeof(*completion));completion->outcome=QLDX12_QUEUE_FAILED;completion->completed=owner->completed;
 PFN_vkCmdFillBuffer fill=(PFN_vkCmdFillBuffer)(uintptr_t)owner->get(owner->device,"vkCmdFillBuffer");PFN_vkCmdCopyBufferToImage copy=(PFN_vkCmdCopyBufferToImage)(uintptr_t)owner->get(owner->device,"vkCmdCopyBufferToImage");PFN_vkCmdPipelineBarrier2 barrier=(PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2");if(!fill||!copy||!barrier)return E_NOINTERFACE;
 struct uniform_scratch_buffer *scratch=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*scratch));if(!scratch)return E_OUTOFMEMORY;
 uint64_t rows=extent.height/4+(extent.height%4!=0),columns=extent.width/4+(extent.width%4!=0);
 if(columns>UINT64_MAX/bytes_per_block/rows/extent.depth){HeapFree(GetProcessHeap(),0,scratch);return E_OUTOFMEMORY;}scratch->bytes=columns*rows*extent.depth*bytes_per_block;
 HRESULT status=create(context,scratch->bytes,&scratch->owner,&scratch->buffer);if(FAILED(status)){release_uniform_scratch(scratch);return status;}
 status=recorded_begin(owner,family,VK_NULL_HANDLE,plan,completion,attempted,&command);if(FAILED(status)){release_uniform_scratch(scratch);return status;}owner->uniform_scratch=scratch;
 fill(command,scratch->buffer,0,scratch->bytes,0);
 VkMemoryBarrier2 memory={.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_CLEAR_BIT,.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT,.dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT};
 VkImageMemoryBarrier2 transition={.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT,.oldLayout=VK_IMAGE_LAYOUT_UNDEFINED,.newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=image,.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,0,mips,0,layers}};
 VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&transition};barrier(command,&dependency);
 for(UINT mip=0;mip<mips;++mip){VkBufferImageCopy region={.imageSubresource={VK_IMAGE_ASPECT_COLOR_BIT,mip,0,1},.imageExtent={extent.width>>mip?extent.width>>mip:1,extent.height>>mip?extent.height>>mip:1,extent.depth>>mip?extent.depth>>mip:1}};for(UINT layer=0;layer<layers;++layer){region.imageSubresource.baseArrayLayer=layer;copy(command,scratch->buffer,image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&region);}}
 transition.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;transition.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;transition.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;transition.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;transition.oldLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;transition.newLayout=VK_IMAGE_LAYOUT_GENERAL;dependency.memoryBarrierCount=0;barrier(command,&dependency);
 return recorded_submit(owner,command,plan,completion,attempted);
}

/* Independent dynamic-rendering group: a valid clear requires neither pipeline
 * nor viewport state. Missing functions reject before recording/submission. */
static HRESULT rendering_functions(struct queue_owner *owner, BOOL rectangles)
{
    PFN_vkCmdBeginRendering begin;
    PFN_vkCmdEndRendering end;
    PFN_vkCmdPipelineBarrier2 barrier;

    if (rectangles && !owner->clear_attachments) {
        owner->clear_attachments = (PFN_vkCmdClearAttachments)(uintptr_t)
            owner->get(owner->device, "vkCmdClearAttachments");
        if (!owner->clear_attachments) {
            return E_NOINTERFACE;
        }
    }
    if (owner->begin_rendering) {
        return S_OK;
    }
    begin = (PFN_vkCmdBeginRendering)(uintptr_t)owner->get(owner->device, "vkCmdBeginRendering");
    end = (PFN_vkCmdEndRendering)(uintptr_t)owner->get(owner->device, "vkCmdEndRendering");
    barrier = (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");

    if (!begin || !end || !barrier) {
        return E_NOINTERFACE;
    }
    owner->begin_rendering = begin;
    owner->end_rendering = end;
    owner->rendering_barrier = barrier;
    return S_OK;
}

/* Images enter and leave in COLOR_ATTACHMENT_OPTIMAL. Full-subresource barriers
 * serialize prior initialization/rendering and later attachment/transfer use.
 * LOAD/STORE binds an OM snapshot without clearing or inventing draw work.
 * CLEAR/STORE implements an explicit full clear. Rectangle clears use LOAD to
 * preserve untouched texels, then vkCmdClearAttachments with clipped positive
 * rectangles. Explicit lists clipped to empty issue no attachment clear.
 * https://docs.vulkan.org/refpages/latest/refpages/source/VkRenderingAttachmentInfo.html */
static VkImageLayout attachment_layout(QLDX12_ATTACHMENT_RANGE range)
{
    if (!(range.barrier.aspectMask & VK_IMAGE_ASPECT_DEPTH_BIT)) return VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    const BOOL stencil=!!(range.barrier.aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT);
    if (range.read_only_flags & 1) return !stencil || (range.read_only_flags & 2) ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL : VK_IMAGE_LAYOUT_DEPTH_READ_ONLY_STENCIL_ATTACHMENT_OPTIMAL;
    if (stencil && (range.read_only_flags & 2)) return VK_IMAGE_LAYOUT_DEPTH_ATTACHMENT_STENCIL_READ_ONLY_OPTIMAL;
    return VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
}

static void record_blend_constants(struct queue_owner *owner, VkCommandBuffer recorded,
    const QLDX12_NC_BLEND_CONSTANTS *constants)
{
    float values[4];
    _Static_assert(sizeof(values) == sizeof(*constants), "four exact blend float scalars");
    CopyMemory(values, constants, sizeof(values));
    owner->set_blend_constants(recorded, values);
}

static void record_render_target(struct queue_owner *owner, VkCommandBuffer recorded,
    VkImage image, VkImageView view, VkExtent2D extent, QLDX12_ATTACHMENT_RANGE range, BOOL clear, const QLDX12_NC_RENDER_TARGET_WORK *work,
    VkPipeline pipeline, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_DRAW_ARGUMENTS *arguments, const QLDX12_NC_BLEND_CONSTANTS *constants,const VkClearColorValue *typed_color)
{
    VkImageMemoryBarrier2 barrier = {0};
    VkDependencyInfo dependency = {0};
    VkRenderingAttachmentInfo attachment = {0};
    VkRenderingInfo rendering = {0};
    VkRenderingAttachmentInfo stencil_attachment = {0};
    VkClearAttachment clear_attachment = {0};
    VkClearRect rectangles[QLDX12_NC_CLEAR_RECT_LIMIT] = {0};
    const BOOL depth = !!(range.barrier.aspectMask & VK_IMAGE_ASPECT_DEPTH_BIT);
    const BOOL stencil = !!(range.barrier.aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT);
    const VkImageLayout layout = attachment_layout(range);
    const VkPipelineStageFlags2 stages = depth ? VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT | VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT : VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT;
    const VkAccessFlags2 access = depth ? VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT | VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT : VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT | VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT;
    BOOL partial = clear && (work->flags & QLDX12_NC_RENDER_TARGET_CLEAR_RECTS);

    barrier.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    barrier.dstStageMask = stages;
    barrier.dstAccessMask = access;
    barrier.oldLayout = depth ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL : VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    barrier.newLayout = layout;
    barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.image = image;
    barrier.subresourceRange = range.barrier;
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.imageMemoryBarrierCount = 1;
    dependency.pImageMemoryBarriers = &barrier;
    owner->rendering_barrier(recorded, &dependency);
    attachment.sType = VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO;
    attachment.imageView = view;
    attachment.imageLayout = layout;
    attachment.loadOp = clear && !partial ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD;
    attachment.storeOp = VK_ATTACHMENT_STORE_OP_STORE;

    if (clear) {
        attachment.clearValue.color.float32[0] = work->clear_red;
        attachment.clearValue.color.float32[1] = work->clear_green;
        attachment.clearValue.color.float32[2] = work->clear_blue;
        attachment.clearValue.color.float32[3] = work->clear_alpha;
    }
    if (clear && !typed_color && ql_dx12_vk_color_scalar(range.format)!=3) {
        const UINT scalar=ql_dx12_vk_color_scalar(range.format);
        for(UINT component=0;component<4;++component) {
            const float value=attachment.clearValue.color.float32[component];
            const UINT bits=ql_dx12_vk_color_component_bits(range.format,component);
            // Vulkan integer clears must already fit the target component.
            // Direct3D float clears truncate and clamp to that component range.
            if(scalar==1){const uint32_t maximum=bits==32?UINT32_MAX:(UINT32_C(1)<<bits)-1;
                attachment.clearValue.color.uint32[component]=!(value>0.f)?0:value>=(float)maximum?maximum:(uint32_t)value;
            }else{const int32_t maximum=bits==32?INT32_MAX:(INT32_C(1)<<(bits-1))-1;const int32_t minimum=-maximum-1;
                attachment.clearValue.color.int32[component]=value!=value?0:value<=(float)minimum?minimum:value>=(float)maximum?maximum:(int32_t)value;
            }
        }
    }
    if(clear && typed_color)attachment.clearValue.color=*typed_color;
    if (depth) {
        if (clear) attachment.clearValue.depthStencil = (VkClearDepthStencilValue){work->clear_red, (uint32_t)work->clear_green};
        stencil_attachment = attachment;
        attachment.loadOp = clear && !partial && (work->flags & QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR) ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD;
        stencil_attachment.loadOp = clear && !partial && (work->flags & QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR) ? VK_ATTACHMENT_LOAD_OP_CLEAR : VK_ATTACHMENT_LOAD_OP_LOAD;
    }
    rendering.sType = VK_STRUCTURE_TYPE_RENDERING_INFO;
    rendering.renderArea.extent = extent;
    rendering.layerCount = range.framebuffer_layers;
    rendering.colorAttachmentCount = depth ? 0 : 1;
    rendering.pColorAttachments = depth ? NULL : &attachment;
    rendering.pDepthAttachment = depth ? &attachment : NULL;
    rendering.pStencilAttachment = stencil ? &stencil_attachment : NULL;
    owner->begin_rendering(recorded, &rendering);
    if (partial && work->rect_count) {
        clear_attachment.aspectMask = depth ? ((work->flags & QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR ? VK_IMAGE_ASPECT_DEPTH_BIT : 0) | (work->flags & QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR ? VK_IMAGE_ASPECT_STENCIL_BIT : 0)) : VK_IMAGE_ASPECT_COLOR_BIT;
        clear_attachment.colorAttachment = 0;
        clear_attachment.clearValue = attachment.clearValue;
        for (uint32_t index = 0; index < work->rect_count; ++index) {
            const QLDX12_NC_CLEAR_RECT *source = &work->rectangles[index];
            rectangles[index].rect.offset.x = source->left;
            rectangles[index].rect.offset.y = source->top;
            rectangles[index].rect.extent.width = (uint32_t)(source->right - source->left);
            rectangles[index].rect.extent.height = (uint32_t)(source->bottom - source->top);
            rectangles[index].baseArrayLayer = 0;
            rectangles[index].layerCount = range.framebuffer_layers;
        }
        owner->clear_attachments(recorded, 1, &clear_attachment, work->rect_count, rectangles);
    }
    if (state) {
        record_direct_state(owner, recorded, pipeline, state,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST);
        record_blend_constants(owner, recorded, constants);
        owner->draw(recorded, arguments->vertices, arguments->instances, arguments->first_vertex, arguments->first_instance);
    }
    owner->end_rendering(recorded);
    barrier.oldLayout = layout;
    barrier.newLayout = depth ? VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL : VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    barrier.srcStageMask = stages;
    barrier.srcAccessMask = access;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    owner->rendering_barrier(recorded, &dependency);
}

/* Typed callers retain both optional RTV snapshots and their images plus the
 * actual DIRECT allocator pool. Each attempted submit follows the shared
 * uncertain/accepted receipt and command retirement machinery. */
HRESULT ql_dx12_queue_render_target_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage bound_image, VkImageView bound_view, VkExtent2D bound_extent, QLDX12_ATTACHMENT_RANGE bound_range,
    VkImage clear_image, VkImageView clear_view, VkExtent2D clear_extent, QLDX12_ATTACHMENT_RANGE clear_range, const QLDX12_NC_RENDER_TARGET_WORK *work,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    HRESULT status;

    if (!owner || pool == VK_NULL_HANDLE || !work || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;

    if (!work->flags || (work->flags & ~(QLDX12_NC_RENDER_TARGET_BIND | QLDX12_NC_RENDER_TARGET_CLEAR | QLDX12_NC_RENDER_TARGET_CLEAR_RECTS | QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR | QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR)) ||
        work->reserved ||
        ((work->flags & QLDX12_NC_RENDER_TARGET_BIND) ?
            (bound_image == VK_NULL_HANDLE || bound_view == VK_NULL_HANDLE) :
            (bound_image != VK_NULL_HANDLE || bound_view != VK_NULL_HANDLE)) ||
        ((work->flags & QLDX12_NC_RENDER_TARGET_CLEAR) ?
            (clear_image == VK_NULL_HANDLE || clear_view == VK_NULL_HANDLE) :
            (clear_image != VK_NULL_HANDLE || clear_view != VK_NULL_HANDLE))) {
        return E_INVALIDARG;
    }
    if (work->rect_count > QLDX12_NC_CLEAR_RECT_LIMIT ||
        ((work->flags & QLDX12_NC_RENDER_TARGET_CLEAR_RECTS) &&
            !(work->flags & QLDX12_NC_RENDER_TARGET_CLEAR)) ||
        (!(work->flags & QLDX12_NC_RENDER_TARGET_CLEAR_RECTS) && work->rect_count)) {
        return E_INVALIDARG;
    }
    if (((work->flags & QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR) && (clear_range.read_only_flags & 1)) ||
        ((work->flags & QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR) && (clear_range.read_only_flags & 2))) return E_INVALIDARG;
    for (uint32_t index = 0; index < QLDX12_NC_CLEAR_RECT_LIMIT; ++index) {
        const QLDX12_NC_CLEAR_RECT *rect = &work->rectangles[index];
        if (index < work->rect_count ?
            (rect->left < 0 || rect->top < 0 || rect->right <= rect->left || rect->bottom <= rect->top ||
                rect->right > (int32_t)clear_extent.width || rect->bottom > (int32_t)clear_extent.height) :
            (rect->left || rect->top || rect->right || rect->bottom)) {
            return E_INVALIDARG;
        }
    }
    if ((work->flags & QLDX12_NC_RENDER_TARGET_BIND) && bound_range.barrier.aspectMask != VK_IMAGE_ASPECT_COLOR_BIT) return E_INVALIDARG;
    if ((work->flags & QLDX12_NC_RENDER_TARGET_CLEAR) &&
        (!!(clear_range.barrier.aspectMask & VK_IMAGE_ASPECT_DEPTH_BIT) != !!(work->flags & (QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR | QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR)))) return E_INVALIDARG;
    status = rendering_functions(owner, work->rect_count != 0);

    if (FAILED(status)) {
        return status;
    }
    status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    if (work->flags & QLDX12_NC_RENDER_TARGET_BIND) {
        record_render_target(owner, recorded, bound_image, bound_view, bound_extent, bound_range, FALSE, work, VK_NULL_HANDLE, NULL, NULL, NULL,NULL);
    }
    if (work->flags & QLDX12_NC_RENDER_TARGET_CLEAR) {
        record_render_target(owner, recorded, clear_image, clear_view, clear_extent, clear_range, TRUE, work, VK_NULL_HANDLE, NULL, NULL, NULL,NULL);
    }
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

/* Exact genuine original R0 transition callbacks have recorded a closed
 * RENDER_TARGET -> COPY_SOURCE -> RENDER_TARGET transaction. Emit both ordered
 * Vulkan barriers. An optional validated READBACK copy executes strictly between
 * them. There is no draw, implicit transition or persistent inter-list state.
 * An attempted failure keeps the original unknown/terminal work state and all
 * owners until actual completion/drain; no CPU state pretends to roll it back. */
static HRESULT image_transaction_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, VkBuffer buffer,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    PFN_vkCmdPipelineBarrier2 transition;
    VkImageMemoryBarrier2 barrier = {0};
    VkDependencyInfo dependency = {0};
    PFN_vkCmdCopyImageToBuffer copy = NULL;
    uint32_t texel_bytes = 0;
    VkBufferMemoryBarrier2 buffer_barrier = {0};
    VkDependencyInfo buffer_dependency = {0};
    VkBufferImageCopy region = {0};
    HRESULT status;

    if (!owner || !mip_levels || !array_layers || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;

    if (pool == VK_NULL_HANDLE || image == VK_NULL_HANDLE) {
        return E_INVALIDARG;
    }
    transition = (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");

    if (!transition) {
        return E_NOINTERFACE;
    }
    if (footprint) {
        texel_bytes = ql_dx12_copy_element_bytes(footprint->format);
        if (buffer == VK_NULL_HANDLE || !texel_bytes) {
            return E_INVALIDARG;
        }
        copy = (PFN_vkCmdCopyImageToBuffer)(uintptr_t)owner->get(owner->device, "vkCmdCopyImageToBuffer");

        if (!copy) {
            return E_NOINTERFACE;
        }
    }
    status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    if (footprint) {
        buffer_barrier.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        buffer_barrier.srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT | VK_PIPELINE_STAGE_2_HOST_BIT;
        buffer_barrier.srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT | VK_ACCESS_2_HOST_READ_BIT | VK_ACCESS_2_HOST_WRITE_BIT;
        buffer_barrier.dstStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
        buffer_barrier.dstAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
        buffer_barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        buffer_barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        buffer_barrier.buffer = buffer;
        buffer_barrier.offset = footprint->offset;
        buffer_barrier.size = active_bytes;
        buffer_dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
        buffer_dependency.bufferMemoryBarrierCount = 1;
        buffer_dependency.pBufferMemoryBarriers = &buffer_barrier;
        transition(recorded, &buffer_dependency);
    }
    barrier.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_TRANSFER_READ_BIT;
    barrier.oldLayout = (footprint?ql_dx12_dxgi_idle_layout(footprint->format):VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
    barrier.newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.image = image;
    barrier.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    barrier.subresourceRange.baseMipLevel=layer==UINT32_MAX?0:layer%mip_levels;
    barrier.subresourceRange.levelCount = layer==UINT32_MAX?mip_levels:1;
    barrier.subresourceRange.baseArrayLayer = layer == UINT32_MAX ? 0 : layer/mip_levels;
    barrier.subresourceRange.layerCount = layer == UINT32_MAX ? array_layers : 1;
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.imageMemoryBarrierCount = 1;
    dependency.pImageMemoryBarriers = &barrier;
    transition(recorded, &dependency);

    if (copy) {
        region.bufferOffset = footprint->offset;
        region.bufferRowLength = footprint->row_pitch / texel_bytes * ql_dx12_copy_block_width(footprint->format);
        region.bufferImageHeight = (footprint->height/ql_dx12_copy_block_height(footprint->format)+(footprint->height%ql_dx12_copy_block_height(footprint->format)!=0))*ql_dx12_copy_block_height(footprint->format);
        region.imageSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
        region.imageSubresource.mipLevel=(uint32_t)(footprint->source_subresource%mip_levels);
        region.imageSubresource.baseArrayLayer = (uint32_t)(footprint->source_subresource/mip_levels);
        region.imageSubresource.layerCount = 1;
        region.imageExtent.width = footprint->width;
        region.imageExtent.height = footprint->height;
        region.imageExtent.depth = footprint->depth;
        copy(recorded, image, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, buffer, 1, &region);
    }
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_TRANSFER_READ_BIT;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    barrier.newLayout = (footprint?ql_dx12_dxgi_idle_layout(footprint->format):VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL);
    transition(recorded, &dependency);

    if (copy) {
        buffer_barrier.srcStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
        buffer_barrier.srcAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
        buffer_barrier.dstStageMask = VK_PIPELINE_STAGE_2_HOST_BIT;
        buffer_barrier.dstAccessMask = VK_ACCESS_2_HOST_READ_BIT;
        transition(recorded, &buffer_dependency);
    }
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

HRESULT ql_dx12_queue_image_transition_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    return image_transaction_native(handle, family, pool, image, layer,1,VK_REMAINING_ARRAY_LAYERS, VK_NULL_HANDLE,
        NULL, 0, plan, completion, attempted);
}

HRESULT ql_dx12_queue_image_transition_native_subresources(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    return image_transaction_native(handle, family, pool, image, layer,mip_levels,array_layers, VK_NULL_HANDLE,
        NULL, 0, plan, completion, attempted);
}

HRESULT ql_dx12_queue_image_readback_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer, VkBuffer buffer,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    if (!footprint) {
        return E_INVALIDARG;
    }
    return image_transaction_native(handle, family, pool, image, layer,1,VK_REMAINING_ARRAY_LAYERS, buffer,
        footprint, active_bytes, plan, completion, attempted);
}

HRESULT ql_dx12_queue_image_readback_native_subresources(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, VkBuffer buffer,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    if (!footprint) {
        return E_INVALIDARG;
    }
    return image_transaction_native(handle, family, pool, image, layer,mip_levels,array_layers, buffer,
        footprint, active_bytes, plan, completion, attempted);
}

/* Admission and the fixed draw shape are Rust policy. The Vulkan boundary emits
 * that exact procedural triangle within the retained single color attachment LOAD/STORE
 * rendering scope, preserving the explicit COLOR_ATTACHMENT_OPTIMAL state. */
static void record_depth_draw(struct queue_owner *owner, VkCommandBuffer recorded, VkPipeline pipeline,
    VkImage color_image, VkImageView color_view, VkExtent2D extent, QLDX12_ATTACHMENT_RANGE color_range,
    VkImage depth_image, VkImageView depth_view, QLDX12_ATTACHMENT_RANGE depth_range, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_DRAW_ARGUMENTS *arguments, const QLDX12_NC_BLEND_CONSTANTS *constants)
{
    VkImageMemoryBarrier2 barriers[2]={{0}};
    const VkPipelineStageFlags2 stages[]={VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT,VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT|VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT};
    const VkAccessFlags2 access[]={VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT,VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT|VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT};
    const VkImage images[]={color_image,depth_image};
    const VkImageLayout layouts[]={VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,attachment_layout(depth_range)};
    const VkImageSubresourceRange ranges[]={color_range.barrier,depth_range.barrier};
    for(uint32_t index=0;index<2;++index) {
        VkImageMemoryBarrier2 *b=&barriers[index];b->sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
        b->srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;b->srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;
        b->dstStageMask=stages[index];b->dstAccessMask=access[index];b->oldLayout=index?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;b->newLayout=layouts[index];
        b->srcQueueFamilyIndex=b->dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;b->image=images[index];b->subresourceRange=ranges[index];
    }
    VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.imageMemoryBarrierCount=2;dependency.pImageMemoryBarriers=barriers;
    owner->rendering_barrier(recorded,&dependency);
    const VkRenderingAttachmentInfo color={VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,NULL,color_view,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,VK_RESOLVE_MODE_NONE,VK_NULL_HANDLE,VK_IMAGE_LAYOUT_UNDEFINED,VK_ATTACHMENT_LOAD_OP_LOAD,VK_ATTACHMENT_STORE_OP_STORE,{{0}}};
    VkRenderingAttachmentInfo depth=color;depth.imageView=depth_view;depth.imageLayout=layouts[1];
    VkRenderingInfo rendering={0};rendering.sType=VK_STRUCTURE_TYPE_RENDERING_INFO;rendering.renderArea.extent=extent;rendering.layerCount=color_range.framebuffer_layers;
    rendering.colorAttachmentCount=1;rendering.pColorAttachments=&color;rendering.pDepthAttachment=&depth;
    rendering.pStencilAttachment=depth_range.barrier.aspectMask & VK_IMAGE_ASPECT_STENCIL_BIT ? &depth : NULL;
    owner->begin_rendering(recorded,&rendering);
    record_direct_state(owner,recorded,pipeline,state,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST);
    record_blend_constants(owner, recorded, constants);
    owner->draw(recorded,arguments->vertices,arguments->instances,arguments->first_vertex,arguments->first_instance);
    owner->end_rendering(recorded);
    for(uint32_t index=0;index<2;++index) {
        barriers[index].oldLayout=layouts[index];barriers[index].newLayout=index?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        barriers[index].srcStageMask=stages[index];barriers[index].srcAccessMask=access[index];
        barriers[index].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;barriers[index].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;
    }
    owner->rendering_barrier(recorded,&dependency);
}

HRESULT ql_dx12_queue_draw_native(uintptr_t handle, uint32_t family, VkCommandPool pool,
    VkPipeline pipeline, VkImage image, VkImageView view, VkExtent2D extent, QLDX12_ATTACHMENT_RANGE range, VkImage depth_image, VkImageView depth_view, QLDX12_ATTACHMENT_RANGE depth_range, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_DRAW_ARGUMENTS *arguments, const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    QLDX12_NC_RENDER_TARGET_WORK work = {0};
    HRESULT status;

    if (!owner || pool == VK_NULL_HANDLE || pipeline == VK_NULL_HANDLE ||
        image == VK_NULL_HANDLE || view == VK_NULL_HANDLE || !state || !arguments || !constants ||
        !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;
    status = direct_functions(owner);

    if (FAILED(status)) {
        return status;
    }
    if (!owner->set_blend_constants) {
        owner->set_blend_constants = (PFN_vkCmdSetBlendConstants)(uintptr_t)owner->get(owner->device, "vkCmdSetBlendConstants");
        if (!owner->set_blend_constants) return E_NOINTERFACE;
    }
    status = rendering_functions(owner, FALSE);

    if (FAILED(status)) {
        return status;
    }
    if (!owner->draw) {
        owner->draw = (PFN_vkCmdDraw)(uintptr_t)owner->get(owner->device, "vkCmdDraw");

        if (!owner->draw) {
            return E_NOINTERFACE;
        }
    }
    status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    if (depth_view != VK_NULL_HANDLE) record_depth_draw(owner,recorded,pipeline,image,view,extent,range,depth_image,depth_view,depth_range,state,arguments,constants);
    else record_render_target(owner, recorded, image, view, extent, range, FALSE, &work, pipeline, state, arguments, constants,NULL);
    return recorded_submit(owner, recorded, plan, completion, attempted);
}

/* A genuine closed RT/COPY_DEST/RT transaction uploads from an unmapped retained
 * native source. Rust owns placement, source extent and destination admission.
 * Host writes become transfer reads; the explicit reverse barrier makes actual
 * copied texels available for later attachment use without persistent state. */
HRESULT ql_dx12_queue_image_upload_native(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer, VkBuffer buffer,
    const QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{return ql_dx12_queue_image_upload_native_subresources(handle,family,pool,image,layer,1,VK_REMAINING_ARRAY_LAYERS,buffer,footprint,active_bytes,plan,completion,attempted);}

HRESULT ql_dx12_queue_image_upload_native_subresources(uintptr_t handle, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, VkBuffer buffer,
    const QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer recorded = VK_NULL_HANDLE;
    PFN_vkCmdPipelineBarrier2 transition;
    VkImageMemoryBarrier2 barrier = {0};
    VkDependencyInfo dependency = {0};
    PFN_vkCmdCopyBufferToImage copy = NULL;
    VkBufferMemoryBarrier2 buffer_barrier = {0};
    VkDependencyInfo buffer_dependency = {0};
    VkBufferImageCopy region = {0};
    HRESULT status;

    if (!owner || !mip_levels || !array_layers || !footprint || !plan || !completion || !attempted) {
        return E_INVALIDARG;
    }
    *attempted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->accepted = 0;
    completion->completed = owner->completed;

    if (pool == VK_NULL_HANDLE || image == VK_NULL_HANDLE) {
        return E_INVALIDARG;
    }
    transition = (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");

    if (!transition) {
        return E_NOINTERFACE;
    }
    const uint32_t texel_bytes = ql_dx12_copy_element_bytes(footprint->format);

    if (buffer == VK_NULL_HANDLE || !texel_bytes) {
        return E_INVALIDARG;
    }
    copy = (PFN_vkCmdCopyBufferToImage)(uintptr_t)owner->get(owner->device, "vkCmdCopyBufferToImage");

    if (!copy) {
        return E_NOINTERFACE;
    }

    status = recorded_begin(owner, family, pool, plan, completion, attempted, &recorded);

    if (FAILED(status)) {
        return status;
    }
    buffer_barrier.sType = VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
    buffer_barrier.srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT | VK_PIPELINE_STAGE_2_HOST_BIT;
    buffer_barrier.srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT | VK_ACCESS_2_HOST_WRITE_BIT;
    buffer_barrier.dstStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
    buffer_barrier.dstAccessMask = VK_ACCESS_2_TRANSFER_READ_BIT;
    buffer_barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    buffer_barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    buffer_barrier.buffer = buffer;
    buffer_barrier.offset = footprint->offset;
    buffer_barrier.size = active_bytes;
    buffer_dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    buffer_dependency.bufferMemoryBarrierCount = 1;
    buffer_dependency.pBufferMemoryBarriers = &buffer_barrier;
    transition(recorded, &buffer_dependency);

    barrier.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
    barrier.srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
    barrier.oldLayout = ql_dx12_dxgi_idle_layout(footprint->format);
    barrier.newLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    barrier.srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
    barrier.image = image;
    barrier.subresourceRange.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    barrier.subresourceRange.baseMipLevel=layer==UINT32_MAX?0:layer%mip_levels;
    barrier.subresourceRange.levelCount = layer==UINT32_MAX?mip_levels:1;
    barrier.subresourceRange.baseArrayLayer = layer == UINT32_MAX ? 0 : layer/mip_levels;
    barrier.subresourceRange.layerCount = layer == UINT32_MAX ? array_layers : 1;
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.imageMemoryBarrierCount = 1;
    dependency.pImageMemoryBarriers = &barrier;
    transition(recorded, &dependency);

    region.bufferOffset = footprint->offset;
    region.bufferRowLength = footprint->row_pitch / texel_bytes * ql_dx12_copy_block_width(footprint->format);
    region.bufferImageHeight = (footprint->height/ql_dx12_copy_block_height(footprint->format)+(footprint->height%ql_dx12_copy_block_height(footprint->format)!=0))*ql_dx12_copy_block_height(footprint->format);
    region.imageSubresource.aspectMask = VK_IMAGE_ASPECT_COLOR_BIT;
    region.imageSubresource.mipLevel=(uint32_t)(footprint->destination_subresource%mip_levels);
    region.imageSubresource.baseArrayLayer = (uint32_t)(footprint->destination_subresource/mip_levels);
    region.imageSubresource.layerCount = 1;
    region.imageExtent.width = footprint->width;
    region.imageExtent.height = footprint->height;
    region.imageExtent.depth = footprint->depth;
    copy(recorded, buffer, image, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, &region);

    barrier.srcStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
    barrier.srcAccessMask = VK_ACCESS_2_TRANSFER_WRITE_BIT;
    barrier.dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
    barrier.dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
    barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
    barrier.newLayout = ql_dx12_dxgi_idle_layout(footprint->format);
    transition(recorded, &dependency);

    buffer_barrier.srcStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
    buffer_barrier.srcAccessMask = VK_ACCESS_2_TRANSFER_READ_BIT;
    buffer_barrier.dstStageMask = VK_PIPELINE_STAGE_2_HOST_BIT;
    buffer_barrier.dstAccessMask = VK_ACCESS_2_HOST_WRITE_BIT;
    transition(recorded, &buffer_dependency);

    return recorded_submit(owner, recorded, plan, completion, attempted);
}


static void record_color_resolve(PFN_vkCmdPipelineBarrier2 transition,PFN_vkCmdResolveImage resolve,VkCommandBuffer command,VkImage source,VkImage destination,const VkImageResolve *region){
    VkImageMemoryBarrier2 barriers[2]={{0}};VkDependencyInfo dependency={0};
    for (uint32_t i = 0; i < 2; ++i) {
        barriers[i].sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
        barriers[i].srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barriers[i].srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
        barriers[i].dstStageMask = VK_PIPELINE_STAGE_2_RESOLVE_BIT;
        barriers[i].dstAccessMask = i ? VK_ACCESS_2_TRANSFER_WRITE_BIT : VK_ACCESS_2_TRANSFER_READ_BIT;
        barriers[i].oldLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        barriers[i].newLayout = i ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        barriers[i].srcQueueFamilyIndex = barriers[i].dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        barriers[i].image = i ? destination : source;
        barriers[i].subresourceRange = (VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT,i?region->dstSubresource.mipLevel:region->srcSubresource.mipLevel,1,i?region->dstSubresource.baseArrayLayer:region->srcSubresource.baseArrayLayer,1};
    }
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.imageMemoryBarrierCount = 2;
    dependency.pImageMemoryBarriers = barriers;
    transition(command, &dependency);
    resolve(command, source, VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
        destination, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL, 1, region);
    for (uint32_t i = 0; i < 2; ++i) {
        barriers[i].srcStageMask = VK_PIPELINE_STAGE_2_RESOLVE_BIT;
        barriers[i].srcAccessMask = barriers[i].dstAccessMask;
        barriers[i].dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barriers[i].dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
        barriers[i].oldLayout = barriers[i].newLayout;
        barriers[i].newLayout = VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    }
    transition(command, &dependency);
}

HRESULT ql_dx12_queue_color_resolve(uintptr_t handle, uint32_t family, VkCommandPool pool,
    VkImage source, VkImage destination, VkExtent2D extent, uint32_t source_layer, uint32_t destination_layer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer command = VK_NULL_HANDLE;
    VkImageResolve region = {0};
    if (!owner || !plan || !completion || !attempted) return E_INVALIDARG;
    *attempted = 0;
    completion->accepted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->completed = owner->completed;
    PFN_vkCmdResolveImage resolve = (PFN_vkCmdResolveImage)(uintptr_t)owner->get(owner->device, "vkCmdResolveImage");
    PFN_vkCmdPipelineBarrier2 transition = (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");
    if (!resolve || !transition) return E_NOINTERFACE;
    if (!source || !destination || source == destination || !extent.width || !extent.height || !pool)
        return E_INVALIDARG;
    HRESULT status = recorded_begin(owner, family, pool, plan, completion, attempted, &command);
    if (FAILED(status)) return status;
    region.srcSubresource=(VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT,0,source_layer,1};region.dstSubresource=(VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT,0,destination_layer,1};region.extent=(VkExtent3D){extent.width,extent.height,1};
    record_color_resolve(transition,resolve,command,source,destination,&region);
    return recorded_submit(owner, command, plan, completion, attempted);
}


HRESULT ql_dx12_queue_transfer_native_many(uintptr_t owner, uint32_t family,
    VkCommandPool pool, UINT count, const VkBuffer *sources, const VkBuffer *destinations,
    const QLDX12_TRANSFER_PLAN *transfers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{
    if (pool == VK_NULL_HANDLE) return E_INVALIDARG;
    return queue_transfer_many(owner, family, pool, count, sources, destinations,
        transfers, plan, completion, attempted);
}


HRESULT ql_dx12_queue_image_copy(uintptr_t handle, uint32_t family, VkCommandPool pool,
    VkImage source, VkImage destination, VkExtent3D extent, uint32_t layers,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{return ql_dx12_queue_image_copy_mips(handle,family,pool,source,destination,extent,layers,1,plan,completion,attempted);}

static void record_image_copy_regions(PFN_vkCmdPipelineBarrier2 transition,PFN_vkCmdCopyImage copy,VkCommandBuffer command,VkImage source,VkImage destination,uint32_t count,const VkImageCopy *regions,const VkImageSubresourceRange ranges[2],VkImageLayout idle_layout,VkImageLayout destination_idle){
    VkImageMemoryBarrier2 barriers[2]={{0}};VkDependencyInfo dependency={0};
    for (uint32_t i = 0; i < 2; ++i) {
        barriers[i].sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
        barriers[i].srcStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barriers[i].srcAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
        barriers[i].dstStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
        barriers[i].dstAccessMask = i ? VK_ACCESS_2_TRANSFER_WRITE_BIT : VK_ACCESS_2_TRANSFER_READ_BIT;
        barriers[i].oldLayout = i?destination_idle:idle_layout;
        barriers[i].newLayout = i ? VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL : VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        barriers[i].srcQueueFamilyIndex = barriers[i].dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED;
        barriers[i].image = i ? destination : source;
        barriers[i].subresourceRange = ranges[i];
    }
    dependency.sType = VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
    dependency.imageMemoryBarrierCount = 2;
    dependency.pImageMemoryBarriers = barriers;
    transition(command, &dependency);
    copy(command,source,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,destination,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,count,regions);
    for (uint32_t i = 0; i < 2; ++i) {
        barriers[i].srcStageMask = VK_PIPELINE_STAGE_2_COPY_BIT;
        barriers[i].srcAccessMask = barriers[i].dstAccessMask;
        barriers[i].dstStageMask = VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barriers[i].dstAccessMask = VK_ACCESS_2_MEMORY_READ_BIT | VK_ACCESS_2_MEMORY_WRITE_BIT;
        barriers[i].oldLayout = barriers[i].newLayout;
        barriers[i].newLayout = i?destination_idle:idle_layout;
    }
    transition(command, &dependency);
}

static void record_image_copy(PFN_vkCmdPipelineBarrier2 transition,PFN_vkCmdCopyImage copy,VkCommandBuffer command,VkImage source,VkImage destination,VkExtent3D extent,uint32_t layers,uint32_t mip_levels,VkImageAspectFlags aspects,VkImageAspectFlags destination_aspects,VkImageLayout idle_layout,VkImageLayout destination_idle){
    VkImageCopy regions[32]={{0}};for(uint32_t mip=0;mip<mip_levels;++mip){regions[mip].srcSubresource=(VkImageSubresourceLayers){aspects,mip,0,layers};regions[mip].dstSubresource=regions[mip].srcSubresource;regions[mip].dstSubresource.aspectMask=destination_aspects?destination_aspects:aspects;regions[mip].extent=(VkExtent3D){extent.width>>mip?extent.width>>mip:1,extent.height>>mip?extent.height>>mip:1,extent.depth>>mip?extent.depth>>mip:1};}
    const VkImageSubresourceRange ranges[2]={{aspects,0,mip_levels,0,layers},{destination_aspects?destination_aspects:aspects,0,mip_levels,0,layers}};record_image_copy_regions(transition,copy,command,source,destination,mip_levels,regions,ranges,idle_layout,destination_idle);
}

HRESULT ql_dx12_queue_image_copy_mips(uintptr_t handle, uint32_t family, VkCommandPool pool,
    VkImage source, VkImage destination, VkExtent3D extent, uint32_t layers,uint32_t mip_levels,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{return ql_dx12_queue_image_copy_layout_mips(handle,family,pool,source,destination,extent,layers,mip_levels,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,plan,completion,attempted);}
HRESULT ql_dx12_queue_image_copy_layout_mips(uintptr_t handle, uint32_t family, VkCommandPool pool,
    VkImage source, VkImage destination, VkExtent3D extent, uint32_t layers,uint32_t mip_levels,VkImageLayout idle_layout,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted)
{return ql_dx12_queue_image_copy_aspect_mips(handle,family,pool,source,destination,extent,layers,mip_levels,VK_IMAGE_ASPECT_COLOR_BIT,idle_layout,plan,completion,attempted);}
HRESULT ql_dx12_queue_image_copy_aspect_mips(uintptr_t handle,uint32_t family,VkCommandPool pool,
    VkImage source,VkImage destination,VkExtent3D extent,uint32_t layers,uint32_t mip_levels,VkImageAspectFlags aspects,VkImageLayout idle_layout,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct queue_owner *owner = (void *)handle;
    VkCommandBuffer command = VK_NULL_HANDLE;
    if (!owner || !mip_levels || mip_levels>32 || !plan || !completion || !attempted) return E_INVALIDARG;
    *attempted = 0;
    completion->accepted = 0;
    completion->outcome = QLDX12_QUEUE_FAILED;
    completion->completed = owner->completed;
    PFN_vkCmdCopyImage copy = (PFN_vkCmdCopyImage)(uintptr_t)owner->get(owner->device, "vkCmdCopyImage");
    PFN_vkCmdPipelineBarrier2 transition = (PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device, "vkCmdPipelineBarrier2");
    if (!copy || !transition) return E_NOINTERFACE;
    if (!source || !destination || source == destination || !extent.width || !extent.height || !extent.depth || !layers || !pool)
        return E_INVALIDARG;
    HRESULT status = recorded_begin(owner, family, pool, plan, completion, attempted, &command);
    if (FAILED(status)) return status;
    record_image_copy(transition,copy,command,source,destination,extent,layers,mip_levels,aspects,0,idle_layout,idle_layout);
    return recorded_submit(owner, command, plan, completion, attempted);
}

/* One retained indexed draw. Every procedure and selected object is admitted
 * before recorded_begin, preserving whole-list no-attempt retry semantics. */
HRESULT ql_dx12_queue_draw_indexed_native(uintptr_t handle,uint32_t family,VkCommandPool pool,VkPipeline pipeline,
    VkImage image,VkImageView view,VkExtent2D extent,QLDX12_ATTACHMENT_RANGE range,VkImage depth_image,VkImageView depth_view,QLDX12_ATTACHMENT_RANGE depth_range,
    const QLDX12_NC_DIRECT_STATE *state,VkBuffer buffer,const QLDX12_NC_INDEXED_WORK *indexed,const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct queue_owner *owner=(void*)handle;VkCommandBuffer command=VK_NULL_HANDLE;HRESULT status;
    if(!owner || !pool || !pipeline || !image || !view || !buffer || !state || !indexed || !constants || !plan || !completion || !attempted)return E_INVALIDARG;
    *attempted=0;completion->accepted=0;completion->outcome=QLDX12_QUEUE_FAILED;completion->completed=owner->completed;
    if(indexed->format!=57 && indexed->format!=42)return E_INVALIDARG;
    PFN_vkCmdBindIndexBuffer bind=(PFN_vkCmdBindIndexBuffer)(uintptr_t)owner->get(owner->device,"vkCmdBindIndexBuffer");
    PFN_vkCmdDrawIndexed draw=(PFN_vkCmdDrawIndexed)(uintptr_t)owner->get(owner->device,"vkCmdDrawIndexed");
    if(!bind || !draw)return E_NOINTERFACE;
    status=direct_functions(owner);if(FAILED(status))return status;
    status=rendering_functions(owner,FALSE);if(FAILED(status))return status;
    if(!owner->set_blend_constants)owner->set_blend_constants=(PFN_vkCmdSetBlendConstants)(uintptr_t)owner->get(owner->device,"vkCmdSetBlendConstants");
    if(!owner->set_blend_constants)return E_NOINTERFACE;
    status=recorded_begin(owner,family,pool,plan,completion,attempted,&command);if(FAILED(status))return status;
    VkBufferMemoryBarrier2 index_barrier={0};VkDependencyInfo index_dependency={0};
    index_barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
    index_barrier.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
    index_barrier.srcAccessMask=VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
    index_barrier.dstStageMask=VK_PIPELINE_STAGE_2_INDEX_INPUT_BIT;index_barrier.dstAccessMask=VK_ACCESS_2_INDEX_READ_BIT;
    index_barrier.srcQueueFamilyIndex=index_barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
    index_barrier.buffer=buffer;index_barrier.offset=indexed->offset;index_barrier.size=indexed->bytes;
    index_dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;index_dependency.bufferMemoryBarrierCount=1;index_dependency.pBufferMemoryBarriers=&index_barrier;
    owner->rendering_barrier(command,&index_dependency);
    VkImageMemoryBarrier2 barriers[2]={{0}};VkDependencyInfo dependency={0};
    const VkImage images[]={image,depth_image};
    const VkImageLayout original[]={VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL};
    const VkImageLayout layouts[]={VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,attachment_layout(depth_range)};
    const VkPipelineStageFlags2 stages[]={VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT,VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT|VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT};
    const VkAccessFlags2 access[]={VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT,VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT|VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT};
    const VkImageSubresourceRange ranges[]={range.barrier,depth_range.barrier};const uint32_t count=depth_view?2:1;
    for(uint32_t i=0;i<count;++i){
        barriers[i].sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;barriers[i].srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barriers[i].srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barriers[i].dstStageMask=stages[i];barriers[i].dstAccessMask=access[i];
        barriers[i].srcQueueFamilyIndex=barriers[i].dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
        barriers[i].image=images[i];barriers[i].oldLayout=original[i];barriers[i].newLayout=layouts[i];barriers[i].subresourceRange=ranges[i];
    }
    dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.imageMemoryBarrierCount=count;dependency.pImageMemoryBarriers=barriers;
    owner->rendering_barrier(command,&dependency);
    const VkRenderingAttachmentInfo color={VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,NULL,view,VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,VK_RESOLVE_MODE_NONE,VK_NULL_HANDLE,VK_IMAGE_LAYOUT_UNDEFINED,VK_ATTACHMENT_LOAD_OP_LOAD,VK_ATTACHMENT_STORE_OP_STORE,{{0}}};
    VkRenderingAttachmentInfo depth=color;depth.imageView=depth_view;depth.imageLayout=layouts[1];
    VkRenderingInfo rendering={0};rendering.sType=VK_STRUCTURE_TYPE_RENDERING_INFO;rendering.renderArea.extent=extent;rendering.layerCount=range.framebuffer_layers;
    rendering.colorAttachmentCount=1;rendering.pColorAttachments=&color;rendering.pDepthAttachment=depth_view?&depth:NULL;
    rendering.pStencilAttachment=depth_view && (depth_range.barrier.aspectMask&VK_IMAGE_ASPECT_STENCIL_BIT)?&depth:NULL;
    owner->begin_rendering(command,&rendering);record_direct_state(owner,command,pipeline,state,VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST);record_blend_constants(owner,command,constants);
    bind(command,buffer,indexed->offset,indexed->format==57?VK_INDEX_TYPE_UINT16:VK_INDEX_TYPE_UINT32);
    draw(command,indexed->count,indexed->instances,indexed->first_index,indexed->base_vertex,indexed->first_instance);
    owner->end_rendering(command);
    for(uint32_t i=0;i<count;++i){barriers[i].srcStageMask=stages[i];barriers[i].srcAccessMask=access[i];barriers[i].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barriers[i].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barriers[i].oldLayout=layouts[i];barriers[i].newLayout=original[i];}
    owner->rendering_barrier(command,&dependency);
    index_barrier.srcStageMask=VK_PIPELINE_STAGE_2_INDEX_INPUT_BIT;index_barrier.srcAccessMask=VK_ACCESS_2_INDEX_READ_BIT;
    index_barrier.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
    index_barrier.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
    owner->rendering_barrier(command,&index_dependency);
    return recorded_submit(owner,command,plan,completion,attempted);
}


static void stream_output_barriers(struct queue_owner *owner,VkCommandBuffer command,const QLDX12_GRAPHICS_STEP *step,BOOL before)
{
    VkBufferMemoryBarrier2 barriers[8]={{0}};UINT count=0;
    for(UINT i=0;i<4;++i)if(step->so_mask&(1u<<i))for(UINT counter=0;counter<2;++counter){
        VkBufferMemoryBarrier2 *barrier=&barriers[count++];barrier->sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        barrier->srcStageMask=before?VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT:VK_PIPELINE_STAGE_2_TRANSFORM_FEEDBACK_BIT_EXT;
        barrier->srcAccessMask=before?VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT:counter?VK_ACCESS_2_TRANSFORM_FEEDBACK_COUNTER_WRITE_BIT_EXT:VK_ACCESS_2_TRANSFORM_FEEDBACK_WRITE_BIT_EXT;
        barrier->dstStageMask=before?VK_PIPELINE_STAGE_2_TRANSFORM_FEEDBACK_BIT_EXT:VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
        barrier->dstAccessMask=before?(counter?VK_ACCESS_2_TRANSFORM_FEEDBACK_COUNTER_READ_BIT_EXT|VK_ACCESS_2_TRANSFORM_FEEDBACK_COUNTER_WRITE_BIT_EXT:VK_ACCESS_2_TRANSFORM_FEEDBACK_WRITE_BIT_EXT):VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
        barrier->srcQueueFamilyIndex=barrier->dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
        barrier->buffer=counter?step->so_counters[i]:step->so_buffers[i];barrier->offset=counter?step->so_counter_offsets[i]:step->so_offsets[i];barrier->size=counter?4:step->so_sizes[i];
    }
    if(count){VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.bufferMemoryBarrierCount=count;dependency.pBufferMemoryBarriers=barriers;owner->rendering_barrier(command,&dependency);}
}
/* No attachment limits the render area. Use the visible viewport/scissor
 * union;empty state still has a legal1x1 area with empty scissors. */
HRESULT ql_dx12_attachmentless_extent(const QLDX12_NC_GRAPHICS_WORK *work,VkExtent2D maximum,VkExtent2D *output)
{
    if(!work || !output || !maximum.width || !maximum.height)return E_INVALIDARG;
    const QLDX12_NC_RASTER_ARRAYS *a=&work->raster;
    if(a->enabled>1 || a->viewport_count>16 || a->scissor_count>16)return E_INVALIDARG;
    UINT count=a->enabled?(a->viewport_count<a->scissor_count?a->viewport_count:a->scissor_count):1;
    double width=1,height=1;
    for(UINT i=0;i<count;++i){
        const QLDX12_NC_DIRECT_STATE *v=a->enabled?&a->states[i]:&work->state;
        double left=v->viewport_x,top=v->viewport_y,right=left+v->viewport_width,bottom=top+v->viewport_height;
        if(v->viewport_width<=0 || v->viewport_height<=0)continue;
        if(left<v->scissor_left)left=v->scissor_left;if(top<v->scissor_top)top=v->scissor_top;
        if(left<0)left=0;if(top<0)top=0;
        if(right>v->scissor_right)right=v->scissor_right;if(bottom>v->scissor_bottom)bottom=v->scissor_bottom;
        if(!(right>left && bottom>top))continue;
        if(right>maximum.width || bottom>maximum.height)return E_NOINTERFACE;
        if(right>width)width=right;if(bottom>height)height=bottom;
    }
    UINT w=(UINT)width,h=(UINT)height;if((double)w<width)++w;if((double)h<height)++h;
    *output=(VkExtent2D){w,h};return S_OK;
}

static BOOL subresource_overlap(VkImageSubresourceRange a,VkImageSubresourceRange b){return a.baseMipLevel<b.baseMipLevel+b.levelCount && b.baseMipLevel<a.baseMipLevel+a.levelCount && a.baseArrayLayer<b.baseArrayLayer+b.layerCount && b.baseArrayLayer<a.baseArrayLayer+a.layerCount;}
HRESULT ql_dx12_graphics_read_only_attachment(QLDX12_GRAPHICS_STEP *step)
{
 if(!step)return E_INVALIDARG;if(!step->depth_image)return S_OK;
 for(UINT i=0;i<step->cbvs.uniform_count;++i){QLDX12_UNIFORM_STEP *view=&QLDX12_UNIFORM_STEPS(&step->cbvs)[i];
  if(view->kind!=1 || !view->image || view->image!=step->depth_image)continue;
  if(!view->sampled_aspect || !view->allocation_range.levelCount || !view->allocation_range.layerCount)return E_INVALIDARG;
  if(subresource_overlap(view->range,step->depth_range.barrier)){
   const UINT required=(view->sampled_aspect&VK_IMAGE_ASPECT_DEPTH_BIT?1u:0u)|(view->sampled_aspect&VK_IMAGE_ASPECT_STENCIL_BIT?2u:0u);
   if(!required || (step->depth_range.read_only_flags&required)!=required)return E_INVALIDARG;
  }
  view->shader_layout=VK_IMAGE_LAYOUT_GENERAL;view->range=view->allocation_range;
 }
 return S_OK;
}
static BOOL sampled_depth_attachment(const QLDX12_GRAPHICS_STEP *step){for(UINT i=0;i<step->cbvs.uniform_count;++i){const QLDX12_UNIFORM_STEP *view=&QLDX12_UNIFORM_STEPS(&step->cbvs)[i];if(view->kind==1 && view->image==step->depth_image && view->shader_layout==VK_IMAGE_LAYOUT_GENERAL)return TRUE;}return FALSE;}
static void record_graphics_step(struct queue_owner *owner,VkCommandBuffer command,const QLDX12_GRAPHICS_STEP *step,
    PFN_vkCmdBindIndexBuffer bind,PFN_vkCmdDrawIndexed draw,PFN_vkCmdDraw plain,PFN_vkCmdDrawIndirect indirect_draw,PFN_vkCmdDrawIndexedIndirect indirect_indexed,PFN_vkCmdBindIndexBuffer2KHR bind_index_range,PFN_vkCmdBindVertexBuffers2 bind_vertices,PFN_vkCmdPushConstants push_constants,VkDescriptorSet uniform_set)
{
    const VkPipeline pipeline=step->pipeline;const VkImage image=step->image,depth_image=step->depth_image;
    const VkImageView view=step->view,depth_view=step->depth_view;const VkExtent2D extent=step->extent;
    const QLDX12_ATTACHMENT_RANGE range=step->range,depth_range=step->depth_range;const VkBuffer buffer=step->buffer;
    const QLDX12_NC_DIRECT_STATE *state=&step->work.state;const QLDX12_NC_BLEND_CONSTANTS *constants=&step->work.constants;
    const BOOL indirect_index=step->work.kind==QLDX12_NC_INDIRECT_INDEXED_DRAW;
    const QLDX12_NC_INDEXED_WORK *indexed=(step->work.kind==1 || (indirect_index && step->work.indirect.count))?&step->work.indexed:NULL;
    const QLDX12_NC_DRAW_ARGUMENTS *arguments=&step->work.arguments;
    stream_output_barriers(owner,command,step,TRUE);
    record_cbv_reads(owner,command,&step->cbvs,TRUE,uniform_set);
    for(uint32_t v=0;v<step->work.vertex_count;++v) {
        if(step->vertex_buffers[v]==VK_NULL_HANDLE)continue;
        VkBufferMemoryBarrier2 barrier={0};VkDependencyInfo dependency={0};barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        barrier.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;barrier.srcAccessMask=VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
        barrier.dstStageMask=VK_PIPELINE_STAGE_2_VERTEX_ATTRIBUTE_INPUT_BIT;barrier.dstAccessMask=VK_ACCESS_2_VERTEX_ATTRIBUTE_READ_BIT;
        barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.buffer=step->vertex_buffers[v];barrier.offset=step->vertex_offsets[v];barrier.size=step->vertex_sizes[v];
        dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.bufferMemoryBarrierCount=1;dependency.pBufferMemoryBarriers=&barrier;owner->rendering_barrier(command,&dependency);
    }
    const BOOL indirect=step->work.kind==QLDX12_NC_INDIRECT_DRAW || indirect_index;
    if (indirect && step->work.indirect.count) record_indirect_barrier(owner, command, step->indirect_buffer, &step->work.indirect, TRUE);
    VkBufferMemoryBarrier2 index_barrier={0};VkDependencyInfo index_dependency={0};
    if(indexed) {
    index_barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
    index_barrier.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
    index_barrier.srcAccessMask=VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
    index_barrier.dstStageMask=VK_PIPELINE_STAGE_2_INDEX_INPUT_BIT;index_barrier.dstAccessMask=VK_ACCESS_2_INDEX_READ_BIT;
    index_barrier.srcQueueFamilyIndex=index_barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
    index_barrier.buffer=buffer;index_barrier.offset=indexed->offset;index_barrier.size=indexed->bytes;
    index_dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;index_dependency.bufferMemoryBarrierCount=1;index_dependency.pBufferMemoryBarriers=&index_barrier;
    owner->rendering_barrier(command,&index_dependency);
    }
    VkImageMemoryBarrier2 barriers[9]={{0}};VkDependencyInfo dependency={0};
    VkImage images[9]={image};VkImageSubresourceRange ranges[9]={range.barrier};
    VkImageLayout original[9],layouts[9];VkPipelineStageFlags2 stages[9];VkAccessFlags2 access[9];
    VkRenderingAttachmentInfo colors[8]={{0}},depth={0};
    const uint32_t colors_count=step->work.target_count,count=colors_count+(depth_view!=VK_NULL_HANDLE);
    for(uint32_t i=0;i<colors_count;++i) {
        if(i){images[i]=step->extra_images[i-1];ranges[i]=step->extra_ranges[i-1].barrier;}
        original[i]=layouts[i]=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
        stages[i]=VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT;access[i]=VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT;
        colors[i].sType=VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO;colors[i].imageView=i?step->extra_views[i-1]:view;
        colors[i].imageLayout=layouts[i];colors[i].loadOp=VK_ATTACHMENT_LOAD_OP_LOAD;colors[i].storeOp=VK_ATTACHMENT_STORE_OP_STORE;
    }
    if(depth_view) {
        const uint32_t i=colors_count;images[i]=depth_image;ranges[i]=depth_range.barrier;
        original[i]=sampled_depth_attachment(step)?VK_IMAGE_LAYOUT_GENERAL:VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;layouts[i]=sampled_depth_attachment(step)?VK_IMAGE_LAYOUT_GENERAL:attachment_layout(depth_range);
        stages[i]=VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT|VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT;
        access[i]=VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT|VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT;
        depth.sType=VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO;depth.imageView=depth_view;depth.imageLayout=layouts[i];
        depth.loadOp=VK_ATTACHMENT_LOAD_OP_LOAD;depth.storeOp=VK_ATTACHMENT_STORE_OP_STORE;
    }
    uint32_t barrier_count=0;
    for(uint32_t i=0;i<count;++i){
        if(!images[i])continue;
        VkImageMemoryBarrier2 *barrier=&barriers[barrier_count++];
        barrier->sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;barrier->srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barrier->srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barrier->dstStageMask=stages[i];barrier->dstAccessMask=access[i];
        barrier->srcQueueFamilyIndex=barrier->dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
        barrier->image=images[i];barrier->oldLayout=original[i];barrier->newLayout=layouts[i];barrier->subresourceRange=ranges[i];
    }
    dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.imageMemoryBarrierCount=barrier_count;dependency.pImageMemoryBarriers=barriers;
    if(barrier_count)owner->rendering_barrier(command,&dependency);
    VkRenderingInfo rendering={0};rendering.sType=VK_STRUCTURE_TYPE_RENDERING_INFO;rendering.renderArea.extent=extent;rendering.layerCount=range.framebuffer_layers;
    rendering.colorAttachmentCount=colors_count;rendering.pColorAttachments=colors_count?colors:NULL;rendering.pDepthAttachment=depth_view?&depth:NULL;
    rendering.pStencilAttachment=depth_view && (depth_range.barrier.aspectMask&VK_IMAGE_ASPECT_STENCIL_BIT)?&depth:NULL;
    owner->begin_rendering(command,&rendering);record_raster_arrays(owner,command,pipeline,state,&step->work.raster,extent,step->topology);record_blend_constants(owner,command,constants);
    if(uniform_set){owner->bind_uniform_sets(command,VK_PIPELINE_BIND_POINT_GRAPHICS,step->root_layout,0,1,&uniform_set,0,NULL);bind_bounds_set(owner,command,VK_PIPELINE_BIND_POINT_GRAPHICS,step->root_layout,uniform_set);}
    if(step->static_sampler_set)owner->bind_uniform_sets(command,VK_PIPELINE_BIND_POINT_GRAPHICS,step->root_layout,2,1,&step->static_sampler_set,0,NULL);
    if(step->work.root_constants.words)push_constants(command,step->root_layout,VK_SHADER_STAGE_VERTEX_BIT|VK_SHADER_STAGE_FRAGMENT_BIT|VK_SHADER_STAGE_COMPUTE_BIT|VK_SHADER_STAGE_GEOMETRY_BIT|VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT|VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT,0,step->work.root_constants.words*4,step->work.root_constants.values);
    for(uint32_t v=0;v<step->work.vertex_count;++v)bind_vertices(command,step->vertex_slots[v],1,&step->vertex_buffers[v],&step->vertex_offsets[v],&step->vertex_sizes[v],&step->vertex_strides[v]);
    UINT so_count=0;for(UINT slot=0;slot<4;++slot)if(step->so_mask&(1u<<slot))so_count=slot+1;
    for(UINT slot=0;slot<4;++slot)if(step->so_mask&(1u<<slot))owner->bind_so(command,slot,1,&step->so_buffers[slot],&step->so_offsets[slot],&step->so_sizes[slot]);
    if(step->so_mask)owner->begin_so(command,0,so_count,step->so_counters,step->so_counter_offsets);
    if(step->work.kind==1) {
        bind(command,buffer,indexed->offset,indexed->format==57?VK_INDEX_TYPE_UINT16:VK_INDEX_TYPE_UINT32);
        draw(command,indexed->count,indexed->instances,indexed->first_index,indexed->base_vertex,indexed->first_instance);
    } else if(indirect) {
        if(indexed)bind_index_range(command,buffer,indexed->offset,indexed->bytes,indexed->format==57?VK_INDEX_TYPE_UINT16:VK_INDEX_TYPE_UINT32);
        /* The GPU consumes each argument record; no CPU decode/readback. A
         * selected device without multiDrawIndirect executes single-record
         * calls; larger supported histories split at the actual reported limit. */
        uint32_t remaining=step->work.indirect.count;VkDeviceSize offset=step->work.indirect.offset;
        while(remaining){const uint32_t batch=remaining<step->indirect_limit?remaining:step->indirect_limit;
            if(indirect_index)indirect_indexed(command,step->indirect_buffer,offset,batch,step->work.indirect.stride);
            else indirect_draw(command,step->indirect_buffer,offset,batch,step->work.indirect.stride);
            remaining-=batch;offset+=(uint64_t)batch*step->work.indirect.stride;}
    } else {plain(command,arguments->vertices,arguments->instances,arguments->first_vertex,arguments->first_instance);}
    if(step->so_mask)owner->end_so(command,0,so_count,step->so_counters,step->so_counter_offsets);
    owner->end_rendering(command);
    stream_output_barriers(owner,command,step,FALSE);
    if (indirect && step->work.indirect.count) record_indirect_barrier(owner, command, step->indirect_buffer, &step->work.indirect, FALSE);
    record_cbv_reads(owner,command,&step->cbvs,FALSE,uniform_set);
    for(uint32_t i=0;i<barrier_count;++i){
        VkImageMemoryBarrier2 *barrier=&barriers[i];const VkImageLayout original_layout=barrier->oldLayout;
        barrier->srcStageMask=barrier->dstStageMask;barrier->srcAccessMask=barrier->dstAccessMask;barrier->dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;
        barrier->dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barrier->oldLayout=barrier->newLayout;barrier->newLayout=original_layout;
    }
    if(barrier_count)owner->rendering_barrier(command,&dependency);
    if(indexed) {
    index_barrier.srcStageMask=VK_PIPELINE_STAGE_2_INDEX_INPUT_BIT;index_barrier.srcAccessMask=VK_ACCESS_2_INDEX_READ_BIT;
    index_barrier.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
    index_barrier.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
    owner->rendering_barrier(command,&index_dependency);
    }
    for(uint32_t v=0;v<step->work.vertex_count;++v) {
        if(step->vertex_buffers[v]==VK_NULL_HANDLE)continue;
        VkBufferMemoryBarrier2 barrier={0};VkDependencyInfo dependency={0};barrier.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
        barrier.srcStageMask=VK_PIPELINE_STAGE_2_VERTEX_ATTRIBUTE_INPUT_BIT;barrier.srcAccessMask=VK_ACCESS_2_VERTEX_ATTRIBUTE_READ_BIT;
        barrier.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;barrier.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
        barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.buffer=step->vertex_buffers[v];barrier.offset=step->vertex_offsets[v];barrier.size=step->vertex_sizes[v];
        dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.bufferMemoryBarrierCount=1;dependency.pBufferMemoryBarriers=&barrier;owner->rendering_barrier(command,&dependency);
    }

}
/* Query commands are outside dynamic rendering and may encompass complete
 * render-pass instances (Vulkan queries chapter). The exact node chain retains
 * every pool and writer. Initialization proofs precede any WAIT result copy. */
static void query_memory_barrier(PFN_vkCmdPipelineBarrier2 barrier,VkCommandBuffer command,
    VkPipelineStageFlags2 source,VkAccessFlags2 source_access,VkPipelineStageFlags2 destination,VkAccessFlags2 destination_access)
{
    VkMemoryBarrier2 memory={0};VkDependencyInfo dependency={0};
    memory.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2;memory.srcStageMask=source;memory.srcAccessMask=source_access;
    memory.dstStageMask=destination;memory.dstAccessMask=destination_access;
    dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;dependency.memoryBarrierCount=1;dependency.pMemoryBarriers=&memory;
    barrier(command,&dependency);
}
HRESULT ql_dx12_queue_graphics_stream(uintptr_t handle,uint32_t family,VkCommandPool pool,uint32_t count,const QLDX12_GRAPHICS_STEP *steps,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted)
{
    struct queue_owner *owner=(void*)handle;VkCommandBuffer command=VK_NULL_HANDLE;HRESULT status;
    BOOL so=FALSE,indexed_query_begin=FALSE,indexed_query_end=FALSE;
    BOOL compute=FALSE,compute_direct=FALSE,compute_indirect=FALSE,compute_reads=FALSE,image_clears=FALSE,fills=FALSE,indexed=FALSE,plain=FALSE,indirect_work=FALSE,indirect_call=FALSE,indirect_indexed_call=FALSE,vertices=FALSE,root_constants=FALSE,queries=FALSE,reset=FALSE,begin_query=FALSE,end_query=FALSE,timestamp=FALSE,resolve=FALSE;
    if(!owner || !pool || !count || !steps || !plan || !completion || !attempted)return E_INVALIDARG;
    *attempted=0;completion->accepted=0;completion->outcome=QLDX12_QUEUE_FAILED;completion->completed=owner->completed;
    BOOL pipeline_query=FALSE,pipeline_query_cached=FALSE;
    BOOL memory_barriers=FALSE,copies=FALSE,attachment_clears=FALSE,clear_rectangles=FALSE,texture_uploads=FALSE,texture_readbacks=FALSE,image_copies=FALSE,image_resolves=FALSE;
    for(uint32_t i=0;i<count;++i) {
        if(steps[i].so_mask&~15u)return E_INVALIDARG;
        if(steps[i].so_mask){so=TRUE;for(UINT slot=0;slot<4;++slot)if(steps[i].so_mask&(1u<<slot)){
            if(!steps[i].so_buffers[slot] || !steps[i].so_counters[slot] || !steps[i].so_sizes[slot] || (steps[i].so_offsets[slot]&3) || (steps[i].so_counter_offsets[slot]&3))return E_INVALIDARG;}}
        const UINT kind=steps[i].work.kind;
        if(steps[i].predicate_index){
            const UINT p=steps[i].predicate_index-1;
            if(p>=i || steps[p].work.kind!=QLDX12_NC_PREDICATE_SET || !steps[p].predicate_source)return E_INVALIDARG;
            const BOOL query=kind>=QLDX12_NC_QUERY_TIMESTAMP&&kind<=QLDX12_NC_QUERY_RESOLVE;
            if(!(kind<=1||kind==QLDX12_NC_INDIRECT_DRAW||kind==QLDX12_NC_INDIRECT_INDEXED_DRAW||kind==QLDX12_NC_COMPUTE_DISPATCH||kind==QLDX12_NC_ATTACHMENT_CLEAR||kind==QLDX12_NC_BUFFER_COPY||kind==QLDX12_NC_BUFFER_UAV_CLEAR||kind==QLDX12_NC_TEXTURE_TRANSFER||kind==QLDX12_NC_IMAGE_COPY||kind==QLDX12_NC_IMAGE_REGION_COPY||kind==QLDX12_NC_IMAGE_BLIT||kind==QLDX12_NC_IMAGE_RESOLVE||(kind==QLDX12_NC_IMAGE_UAV_CLEAR && (steps[i].work.attachment_clear.flags&QLDX12_NC_RENDER_TARGET_CLEAR_RECTS))||query||kind==QLDX12_NC_MEMORY_BARRIER))return E_NOINTERFACE;
        }
        if(predicate_buffer_step(&steps[i])||predicate_texture_step(&steps[i])||predicate_image_step(&steps[i])){
            if(pipeline_query&&!pipeline_query_cached)return E_INVALIDARG;
            if(!steps[i].predicate_group_limit)return E_INVALIDARG;
            if(predicate_texture_step(&steps[i])){if(!(steps[i].work.texture.upload?steps[i].buffer_source_address:steps[i].buffer_destination_address))return E_INVALIDARG;}
            else if(!predicate_image_step(&steps[i]) && (!steps[i].buffer_destination_address || (kind==QLDX12_NC_BUFFER_COPY&&!steps[i].buffer_source_address)))return E_INVALIDARG;
        }
        if(predicate_image_step(&steps[i]))texture_uploads=texture_readbacks=TRUE;
        if(kind==QLDX12_NC_PREDICATE_SET){if(steps[i].work.reserved>1 || steps[i].predicate_index)return E_INVALIDARG;if(steps[i].predicate_source&&pipeline_query&&!pipeline_query_cached)return E_INVALIDARG;continue;}
        if(kind==QLDX12_NC_QUERY_BEGIN&&steps[i].work.query.heap_kind==2){pipeline_query=TRUE;pipeline_query_cached=steps[i].query_cache!=VK_NULL_HANDLE;}
        if(kind==QLDX12_NC_QUERY_END&&steps[i].work.query.heap_kind==2)pipeline_query=FALSE;
        if(kind==QLDX12_NC_QUERY_END&&steps[i].query_cache)resolve=TRUE;
        if(kind==QLDX12_NC_HISTORY_MARKER){if(steps[i].predicate_index)return E_INVALIDARG;timestamp=TRUE;reset=TRUE;continue;}
        if(kind==QLDX12_NC_MEMORY_BARRIER){memory_barriers=TRUE;continue;}
        if(kind==QLDX12_NC_IMAGE_BLIT)continue;
        if(kind==QLDX12_NC_IMAGE_RESOLVE){
            if(!steps[i].image||!steps[i].depth_image||steps[i].image==steps[i].depth_image||!steps[i].image_resolve_region.extent.width||!steps[i].image_resolve_region.extent.height||steps[i].image_resolve_region.extent.depth!=1||steps[i].image_resolve_region.srcSubresource.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT||steps[i].image_resolve_region.dstSubresource.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT||steps[i].image_resolve_region.srcSubresource.layerCount!=1||steps[i].image_resolve_region.dstSubresource.layerCount!=1)return E_INVALIDARG;image_resolves=TRUE;continue;
        }
        if(kind==QLDX12_NC_IMAGE_REGION_COPY){const VkImageCopy *r=&steps[i].image_region;if(steps[i].packed_plane_staging&&steps[i].image_copy_samples>1&&!predicate_multisample_step(&steps[i]))return E_NOINTERFACE;if(!steps[i].image||!steps[i].depth_image||!r->extent.width||!r->extent.height||!r->extent.depth||!(r->srcSubresource.aspectMask==VK_IMAGE_ASPECT_COLOR_BIT||r->srcSubresource.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT||r->srcSubresource.aspectMask==VK_IMAGE_ASPECT_STENCIL_BIT)||(r->srcSubresource.aspectMask!=r->dstSubresource.aspectMask&&!cross_aspect_copy(&steps[i]))||r->srcSubresource.layerCount!=1||r->dstSubresource.layerCount!=1||(steps[i].image==steps[i].depth_image&&r->srcSubresource.mipLevel==r->dstSubresource.mipLevel&&r->srcSubresource.baseArrayLayer==r->dstSubresource.baseArrayLayer))return E_INVALIDARG;image_copies=TRUE;continue;}
        if(kind==QLDX12_NC_IMAGE_COPY){
            if(!steps[i].image||!steps[i].depth_image||steps[i].image==steps[i].depth_image||!steps[i].image_copy_mips||steps[i].image_copy_mips>32||!steps[i].image_copy_layers||!steps[i].image_copy_extent.width||!steps[i].image_copy_extent.height||!steps[i].image_copy_extent.depth)return E_INVALIDARG;image_copies=TRUE;continue;
        }
        if(ms_tile_step(&steps[i])){const QLDX12_GRAPHICS_STEP *s=&steps[i];if(!s->image||!s->buffer||!s->texture_bytes||s->work.texture.upload>1||s->work.texture.region>6||s->image_copy_samples!=(1u<<(s->work.texture.region-2))||!s->texture_region.imageExtent.width||!s->texture_region.imageExtent.height||s->texture_region.imageExtent.depth!=1||(s->texture_region.imageSubresource.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT && !(s->texture_region.imageSubresource.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT && s->depth_color_copy))||s->texture_region.imageSubresource.layerCount!=1)return E_INVALIDARG;continue;}
        if(kind==QLDX12_NC_TEXTURE_TRANSFER){
            if(!steps[i].image||!steps[i].buffer||!steps[i].texture_bytes||steps[i].work.texture.region>6||steps[i].work.texture.upload>1||!steps[i].texture_region.imageExtent.width||!steps[i].texture_region.imageExtent.height||!steps[i].texture_region.imageExtent.depth||(steps[i].texture_region.imageSubresource.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT && steps[i].texture_region.imageSubresource.aspectMask!=VK_IMAGE_ASPECT_DEPTH_BIT && steps[i].texture_region.imageSubresource.aspectMask!=VK_IMAGE_ASPECT_STENCIL_BIT)||steps[i].texture_region.imageSubresource.layerCount!=1)return E_INVALIDARG;
            if(predicate_texture_step(&steps[i]))texture_uploads=texture_readbacks=TRUE;else if(steps[i].work.texture.upload)texture_uploads=TRUE;else texture_readbacks=TRUE;continue;
        }
        if(kind==QLDX12_NC_ATTACHMENT_CLEAR){
            const QLDX12_NC_RENDER_TARGET_WORK *clear=&steps[i].work.attachment_clear;
            const QLDX12_ATTACHMENT_RANGE range=steps[i].range;
            if(!steps[i].image || !steps[i].view || !(clear->flags&QLDX12_NC_RENDER_TARGET_CLEAR) ||
                (clear->flags&~(QLDX12_NC_RENDER_TARGET_CLEAR|QLDX12_NC_RENDER_TARGET_CLEAR_RECTS|QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR|QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR)) || clear->reserved || clear->rect_count>QLDX12_NC_CLEAR_RECT_LIMIT ||
                (!(clear->flags&QLDX12_NC_RENDER_TARGET_CLEAR_RECTS)&&clear->rect_count) ||
                (!!(range.barrier.aspectMask&VK_IMAGE_ASPECT_DEPTH_BIT)!=!!(clear->flags&(QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR|QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR))) ||
                ((clear->flags&QLDX12_NC_RENDER_TARGET_DEPTH_CLEAR)&&(range.read_only_flags&1)) ||
                ((clear->flags&QLDX12_NC_RENDER_TARGET_STENCIL_CLEAR)&&(!(range.barrier.aspectMask&VK_IMAGE_ASPECT_STENCIL_BIT)||(range.read_only_flags&2))))return E_INVALIDARG;
            for(UINT j=0;j<QLDX12_NC_CLEAR_RECT_LIMIT;++j){const QLDX12_NC_CLEAR_RECT *r=&clear->rectangles[j];if(j<clear->rect_count?(r->left<0 || r->top<0 || r->right<=r->left || r->bottom<=r->top || (UINT)r->right>steps[i].extent.width || (UINT)r->bottom>steps[i].extent.height):(r->left || r->top || r->right || r->bottom))return E_INVALIDARG;}
            attachment_clears=TRUE;clear_rectangles|=clear->rect_count!=0||steps[i].predicate_index!=0;continue;
        }
        if(kind==QLDX12_NC_BUFFER_COPY){if(!steps[i].copy_source || !steps[i].copy_destination || (steps[i].copy_source==steps[i].copy_destination && !(steps[i].work.copy.source_offset+steps[i].work.copy.bytes<=steps[i].work.copy.destination_offset || steps[i].work.copy.destination_offset+steps[i].work.copy.bytes<=steps[i].work.copy.source_offset)) || !steps[i].work.copy.bytes || steps[i].work.copy.reserved)return E_INVALIDARG;copies=TRUE;continue;}
        if(kind==QLDX12_NC_COMPUTE_DISPATCH){
            if(!steps[i].pipeline || !steps[i].root_layout || steps[i].work.root_constants.words>64 || steps[i].cbvs.count>32 || steps[i].cbvs.uniform_count>QLDX12_UNIFORM_CAPACITY(&steps[i].cbvs))return E_INVALIDARG;
            compute=TRUE;if(steps[i].work.indirect.buffer_token){if(!steps[i].indirect_buffer)return E_INVALIDARG;if(steps[i].work.indirect.count){compute_indirect=TRUE;compute_reads=TRUE;}}else compute_direct=TRUE;
            if(steps[i].cbvs.count || steps[i].cbvs.uniform_count)compute_reads=TRUE;
            if(steps[i].work.root_constants.words && (!steps[i].work.indirect.buffer_token || steps[i].work.indirect.count))root_constants=TRUE;
            continue;
        }
        if(kind==QLDX12_NC_IMAGE_UAV_CLEAR){
            if(!steps[i].image || steps[i].range.barrier.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT || steps[i].work.image_clear.reserved || steps[i].work.image_clear.float_clear>1)return E_INVALIDARG;
            if(steps[i].work.attachment_clear.flags&QLDX12_NC_RENDER_TARGET_CLEAR_RECTS){
                if(steps[i].work.attachment_clear.rect_count>QLDX12_NC_CLEAR_RECT_LIMIT || !steps[i].view || !steps[i].range.framebuffer_layers)return E_INVALIDARG;
                attachment_clears=TRUE;clear_rectangles=TRUE;
            }else image_clears=TRUE;
            continue;
        }
        if(kind==QLDX12_NC_BUFFER_UAV_CLEAR) {
            const QLDX12_NC_BUFFER_FILL_WORK *f=&steps[i].work.fill;
            if(!steps[i].fill_destination || !f->bytes || (f->reserved!=0 && f->reserved!=1 && f->reserved!=2 && f->reserved!=8 && f->reserved!=16) || (f->reserved?(f->offset%f->reserved || f->bytes%f->reserved):((f->offset&3) || (f->bytes&3))))return E_INVALIDARG;
            fills|=f->reserved==0;continue;
        }
        if(kind>=QLDX12_NC_QUERY_TIMESTAMP && kind<=QLDX12_NC_QUERY_RESOLVE) {
            if(!steps[i].query_pool || (kind==QLDX12_NC_QUERY_RESOLVE && !steps[i].query_destination))return E_INVALIDARG;
            queries=TRUE;
            if(kind==QLDX12_NC_QUERY_BEGIN){reset=TRUE;if(steps[i].work.query.heap_kind==3 && steps[i].work.query.data_kind>4)indexed_query_begin=TRUE;else begin_query=TRUE;}
            if(kind==QLDX12_NC_QUERY_TIMESTAMP){reset=TRUE;timestamp=TRUE;}
            if(kind==QLDX12_NC_QUERY_END){if(steps[i].work.query.heap_kind==3 && steps[i].work.query.data_kind>4)indexed_query_end=TRUE;else end_query=TRUE;}
            if(kind==QLDX12_NC_QUERY_RESOLVE)resolve=TRUE;
            continue;
        }
        if((kind>1 && kind!=QLDX12_NC_INDIRECT_DRAW && kind!=QLDX12_NC_INDIRECT_INDEXED_DRAW) || !steps[i].pipeline || steps[i].work.target_count>8 ||
            ((steps[i].depth_image!=VK_NULL_HANDLE)!=(steps[i].depth_view!=VK_NULL_HANDLE)) || (steps[i].rasterizer_discard && (steps[i].work.target_count || steps[i].depth_view)))return E_INVALIDARG;
        for(UINT slot=0;slot<8;++slot){
            const VkImage image=slot?steps[i].extra_images[slot-1]:steps[i].image;
            const VkImageView view=slot?steps[i].extra_views[slot-1]:steps[i].view;
            if((image!=VK_NULL_HANDLE)!=(view!=VK_NULL_HANDLE) || (slot>=steps[i].work.target_count && (image || view)))return E_INVALIDARG;
        }
        if(kind==QLDX12_NC_INDIRECT_DRAW || kind==QLDX12_NC_INDIRECT_INDEXED_DRAW){indirect_work=TRUE;if(!steps[i].indirect_buffer || (steps[i].work.indirect.count && !steps[i].indirect_limit))return E_INVALIDARG;if(steps[i].work.indirect.count){if(kind==QLDX12_NC_INDIRECT_INDEXED_DRAW)indirect_indexed_call=TRUE;else indirect_call=TRUE;}}
        else if(kind)indexed=TRUE;else plain=TRUE;
        if(steps[i].work.vertex_count)vertices=TRUE;if(steps[i].work.root_constants.words)root_constants=TRUE;
    }
    for(UINT i=0;i<count;++i)if(steps[i].query_cache)copies=TRUE;
    if(copies){status=transfer_functions(owner);if(FAILED(status))return status;}
    if(attachment_clears){status=rendering_functions(owner,clear_rectangles);if(FAILED(status))return status;}
    if(so){
        owner->bind_so=(PFN_vkCmdBindTransformFeedbackBuffersEXT)(uintptr_t)owner->get(owner->device,"vkCmdBindTransformFeedbackBuffersEXT");
        owner->begin_so=(PFN_vkCmdBeginTransformFeedbackEXT)(uintptr_t)owner->get(owner->device,"vkCmdBeginTransformFeedbackEXT");
        owner->end_so=(PFN_vkCmdEndTransformFeedbackEXT)(uintptr_t)owner->get(owner->device,"vkCmdEndTransformFeedbackEXT");
        if(!owner->bind_so || !owner->begin_so || !owner->end_so)return E_NOINTERFACE;
    }
#define GET_QUERY(type,name,needed) type name=(needed)?(type)(uintptr_t)owner->get(owner->device,#name):NULL
    GET_QUERY(PFN_vkCmdResetQueryPool,vkCmdResetQueryPool,reset);
    GET_QUERY(PFN_vkCmdBeginQuery,vkCmdBeginQuery,begin_query);
    GET_QUERY(PFN_vkCmdEndQuery,vkCmdEndQuery,end_query);
    GET_QUERY(PFN_vkCmdBeginQueryIndexedEXT,vkCmdBeginQueryIndexedEXT,indexed_query_begin);
    GET_QUERY(PFN_vkCmdEndQueryIndexedEXT,vkCmdEndQueryIndexedEXT,indexed_query_end);
    GET_QUERY(PFN_vkCmdWriteTimestamp2,vkCmdWriteTimestamp2,timestamp);
    GET_QUERY(PFN_vkCmdCopyQueryPoolResults,vkCmdCopyQueryPoolResults,resolve);
    GET_QUERY(PFN_vkCmdPipelineBarrier2,vkCmdPipelineBarrier2,memory_barriers||queries||fills||image_clears||texture_uploads||texture_readbacks||image_copies||image_resolves);
    GET_QUERY(PFN_vkCmdResolveImage,vkCmdResolveImage,image_resolves);
    GET_QUERY(PFN_vkCmdCopyImage,vkCmdCopyImage,image_copies);
    GET_QUERY(PFN_vkCmdCopyBufferToImage,vkCmdCopyBufferToImage,texture_uploads);
    GET_QUERY(PFN_vkCmdCopyImageToBuffer,vkCmdCopyImageToBuffer,texture_readbacks);
    GET_QUERY(PFN_vkCmdClearColorImage,vkCmdClearColorImage,image_clears);
    GET_QUERY(PFN_vkCmdFillBuffer,vkCmdFillBuffer,fills);
#undef GET_QUERY
    if((indexed_query_begin&&!vkCmdBeginQueryIndexedEXT)||(indexed_query_end&&!vkCmdEndQueryIndexedEXT)||(reset&&!vkCmdResetQueryPool)||(begin_query&&!vkCmdBeginQuery)||(end_query&&!vkCmdEndQuery)||
        (timestamp&&!vkCmdWriteTimestamp2)||(resolve&&!vkCmdCopyQueryPoolResults)||((memory_barriers||queries||fills||image_clears||texture_uploads||texture_readbacks||image_copies||image_resolves)&&!vkCmdPipelineBarrier2)||(texture_uploads&&!vkCmdCopyBufferToImage)||(texture_readbacks&&!vkCmdCopyImageToBuffer)||(image_copies&&!vkCmdCopyImage)||(image_resolves&&!vkCmdResolveImage)||(fills&&!vkCmdFillBuffer)||(image_clears&&!vkCmdClearColorImage))return E_NOINTERFACE;
    PFN_vkCmdDrawIndirect draw_indirect=indirect_call?(PFN_vkCmdDrawIndirect)(uintptr_t)owner->get(owner->device,"vkCmdDrawIndirect"):NULL;
    if(indirect_call && !draw_indirect)return E_NOINTERFACE;
    PFN_vkCmdDrawIndexedIndirect draw_indexed_indirect=indirect_indexed_call?(PFN_vkCmdDrawIndexedIndirect)(uintptr_t)owner->get(owner->device,"vkCmdDrawIndexedIndirect"):NULL;
    PFN_vkCmdBindIndexBuffer2KHR bind_index_range=indirect_indexed_call?(PFN_vkCmdBindIndexBuffer2KHR)(uintptr_t)owner->get(owner->device,"vkCmdBindIndexBuffer2KHR"):NULL;
    if(indirect_indexed_call && (!draw_indexed_indirect || !bind_index_range))return E_NOINTERFACE;
    PFN_vkCmdBindIndexBuffer bind=indexed?(PFN_vkCmdBindIndexBuffer)(uintptr_t)owner->get(owner->device,"vkCmdBindIndexBuffer"):NULL;
    PFN_vkCmdDrawIndexed draw=indexed?(PFN_vkCmdDrawIndexed)(uintptr_t)owner->get(owner->device,"vkCmdDrawIndexed"):NULL;
    PFN_vkCmdDraw nonindexed=plain?(PFN_vkCmdDraw)(uintptr_t)owner->get(owner->device,"vkCmdDraw"):NULL;
    PFN_vkCmdBindVertexBuffers2 bind_vertices=vertices?(PFN_vkCmdBindVertexBuffers2)(uintptr_t)owner->get(owner->device,"vkCmdBindVertexBuffers2"):NULL;
    PFN_vkCmdPushConstants push_constants=root_constants?(PFN_vkCmdPushConstants)(uintptr_t)owner->get(owner->device,"vkCmdPushConstants"):NULL;
    if((root_constants && !push_constants) || (vertices && !bind_vertices) || (indexed && (!bind || !draw)) || (plain && !nonindexed))return E_NOINTERFACE;
    PFN_vkCmdDispatchIndirect dispatch_indirect=compute_indirect?(PFN_vkCmdDispatchIndirect)(uintptr_t)owner->get(owner->device,"vkCmdDispatchIndirect"):NULL;
    if(compute_indirect && !dispatch_indirect)return E_NOINTERFACE;
    if(compute){status=compute_functions(owner,compute_direct);if(FAILED(status))return status;}
    if(compute_reads && !owner->rendering_barrier)owner->rendering_barrier=(PFN_vkCmdPipelineBarrier2)(uintptr_t)owner->get(owner->device,"vkCmdPipelineBarrier2");
    if(compute_reads && !owner->rendering_barrier)return E_NOINTERFACE;
    const BOOL graphics=indexed||plain||indirect_work;
    if(graphics) {
        // Immutable sampler-only pipelines can have no ordinary descriptor set.
        // Resolve this before beginning command recording,including that case.
        owner->bind_uniform_sets=(PFN_vkCmdBindDescriptorSets)(uintptr_t)owner->get(owner->device,"vkCmdBindDescriptorSets");
        for(UINT i=0;i<count;++i)if(steps[i].static_sampler_set && !owner->bind_uniform_sets)return E_NOINTERFACE;
        status=direct_functions(owner);if(FAILED(status))return status;
        status=rendering_functions(owner,FALSE);if(FAILED(status))return status;
        if(!owner->set_blend_constants)owner->set_blend_constants=(PFN_vkCmdSetBlendConstants)(uintptr_t)owner->get(owner->device,"vkCmdSetBlendConstants");
        if(!owner->set_blend_constants)return E_NOINTERFACE;
    }
    VkDescriptorPool uniform_pool=VK_NULL_HANDLE;VkDescriptorSet *sets=NULL;struct uniform_scratch_buffer *scratch_buffers=NULL;
    if(graphics||compute){status=prepare_uniform_sets(owner,count,&steps[0].cbvs,sizeof(*steps),&uniform_pool,&sets,&scratch_buffers);if(FAILED(status))return status;}
    struct predicate_batch *predicates=NULL;
    status=predicate_prepare(owner->device,owner->get,count,steps,&predicates);
    if(FAILED(status)){if(uniform_pool)owner->destroy_uniform_pool(owner->device,uniform_pool,NULL);if(sets)HeapFree(GetProcessHeap(),0,sets);release_uniform_scratch(scratch_buffers);return status;}
    struct ms_tiles *ms_tiles=NULL;
    for(UINT at=count;at;--at)if(ms_tile_step(&steps[at-1])){status=ms_tiles_prepare(owner->device,owner->get,&steps[at-1],&ms_tiles);if(FAILED(status)){ms_tiles_release(&ms_tiles);predicate_destroy(predicates);if(uniform_pool)owner->destroy_uniform_pool(owner->device,uniform_pool,NULL);if(sets)HeapFree(GetProcessHeap(),0,sets);release_uniform_scratch(scratch_buffers);return status;}}
    QLDX12_BLIT *blits=NULL;
    for(UINT at=count;at;--at)if(steps[at-1].work.kind==QLDX12_NC_IMAGE_BLIT){status=ql_dx12_blit_prepare(owner->device,owner->get,&steps[at-1].blit,&blits);if(FAILED(status)){ql_dx12_blit_release(&blits);ms_tiles_release(&ms_tiles);predicate_destroy(predicates);if(uniform_pool)owner->destroy_uniform_pool(owner->device,uniform_pool,NULL);if(sets)HeapFree(GetProcessHeap(),0,sets);release_uniform_scratch(scratch_buffers);return status;}}
    struct queue_history *history=NULL;
    status=history_create(owner,count,steps,&history);
    if(SUCCEEDED(status))status=recorded_begin_history(owner,family,pool,plan,completion,attempted,&command,history);
    if(FAILED(status)){history_destroy(owner,history);ql_dx12_blit_release(&blits);ms_tiles_release(&ms_tiles);predicate_destroy(predicates);if(uniform_pool)owner->destroy_uniform_pool(owner->device,uniform_pool,NULL);if(sets)HeapFree(GetProcessHeap(),0,sets);release_uniform_scratch(scratch_buffers);return status;}
    owner->predicates=predicates;owner->blits=blits;owner->ms_tiles=ms_tiles;
    UINT history_at=2;
    struct ms_tiles *ms_cursor=ms_tiles;
    BOOL conditional=FALSE;
    owner->uniform_pool=uniform_pool;owner->uniform_scratch=scratch_buffers;
    for(uint32_t i=0;i<count;++i) {
        const QLDX12_GRAPHICS_STEP *step=&steps[i];const QLDX12_NC_QUERY_WORK *q=&step->work.query;
        if(conditional){predicates->end(command);conditional=FALSE;}
        if(step->work.kind==QLDX12_NC_HISTORY_MARKER){vkCmdWriteTimestamp2(command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,history->pool,history_at++);continue;}
        query_split_before(predicates,command,i,vkCmdEndQuery);
        if(query_virtual_record(predicates,command,i,step))continue;
        if(step->work.kind==QLDX12_NC_PREDICATE_SET){if(step->predicate_source)predicate_snapshot(predicates,command,i,step);query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;}
        if(ms_tile_step(step)){
            if(step->predicate_index)predicate_begin(predicates,command,step->predicate_index-1,steps[step->predicate_index-1].work.reserved);
            ms_tiles_record(ms_cursor,command,step);ms_cursor=ms_cursor->next;
            if(step->predicate_index)predicates->end(command);
            query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;
        }
        if(predicate_multisample_step(step)){
            multisample_copy_record(predicates,command,i,step,step->predicate_index?steps[step->predicate_index-1].work.reserved:0);
            query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;
        }
        if(predicate_image_step(step)){
            predicate_image_record(predicates,command,i,step,step->predicate_index?steps[step->predicate_index-1].work.reserved:0,vkCmdCopyImageToBuffer,vkCmdCopyBufferToImage,vkCmdResolveImage);
            query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;
        }
        if(predicate_texture_step(step)){
            predicate_texture_record(predicates,command,i,step,step->predicate_index?steps[step->predicate_index-1].work.reserved:0,vkCmdCopyImageToBuffer,vkCmdCopyBufferToImage);
            query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;
        }
        if(step->predicate_index && !(step->work.kind>=QLDX12_NC_QUERY_TIMESTAMP&&step->work.kind<=QLDX12_NC_QUERY_RESOLVE) && step->work.kind!=QLDX12_NC_MEMORY_BARRIER){
            const UINT p=step->predicate_index-1;predicate_begin(predicates,command,p,steps[p].work.reserved);conditional=TRUE;
        }
        if(predicate_buffer_step(step)){predicate_buffer_record(predicates,command,i,step);if(conditional){predicates->end(command);conditional=FALSE;}query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;}
        if(step->work.kind==QLDX12_NC_MEMORY_BARRIER){
            const VkPipelineStageFlags2 stages=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
            const VkAccessFlags2 access=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
            query_memory_barrier(vkCmdPipelineBarrier2,command,stages,access,stages,access);continue;
        }
        if(step->work.kind==QLDX12_NC_IMAGE_RESOLVE){record_color_resolve(vkCmdPipelineBarrier2,vkCmdResolveImage,command,step->image,step->depth_image,&step->image_resolve_region);continue;}
        if(step->work.kind==QLDX12_NC_IMAGE_BLIT){ql_dx12_blit_record(&blits,command);query_split_resume(predicates,command,i,vkCmdResetQueryPool,vkCmdBeginQuery);continue;}
        if(step->work.kind==QLDX12_NC_IMAGE_REGION_COPY){const VkImageCopy *r=&step->image_region;const VkImageAspectFlags aspects=step->image_copy_aspects?step->image_copy_aspects:VK_IMAGE_ASPECT_COLOR_BIT;const VkImageSubresourceRange ranges[2]={{aspects,r->srcSubresource.mipLevel,1,r->srcSubresource.baseArrayLayer,1},{step->image_copy_destination_aspects?step->image_copy_destination_aspects:aspects,r->dstSubresource.mipLevel,1,r->dstSubresource.baseArrayLayer,1}};record_image_copy_regions(vkCmdPipelineBarrier2,vkCmdCopyImage,command,step->image,step->depth_image,1,r,ranges,step->image_idle_layout?step->image_idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,step->image_destination_idle_layout?step->image_destination_idle_layout:(step->image_idle_layout?step->image_idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));continue;}
        if(step->work.kind==QLDX12_NC_IMAGE_COPY){record_image_copy(vkCmdPipelineBarrier2,vkCmdCopyImage,command,step->image,step->depth_image,step->image_copy_extent,step->image_copy_layers,step->image_copy_mips,step->image_copy_aspects?step->image_copy_aspects:VK_IMAGE_ASPECT_COLOR_BIT,step->image_copy_destination_aspects,step->image_idle_layout?step->image_idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,step->image_destination_idle_layout?step->image_destination_idle_layout:(step->image_idle_layout?step->image_idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL));continue;}
        if(step->work.kind==QLDX12_NC_TEXTURE_TRANSFER){
            const BOOL upload=step->work.texture.upload!=0;
            const VkImageLayout transfer_layout=upload?VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL:VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
            const VkAccessFlags2 image_access=upload?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT;
            const VkAccessFlags2 buffer_access=upload?VK_ACCESS_2_TRANSFER_READ_BIT:VK_ACCESS_2_TRANSFER_WRITE_BIT;
            VkImageMemoryBarrier2 image={.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,
                .srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
                .dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=image_access,
                .oldLayout=(step->image_idle_layout?step->image_idle_layout:ql_dx12_dxgi_idle_layout(step->work.texture.footprint.format)),.newLayout=transfer_layout,
                .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=step->image,
                .subresourceRange={step->image_copy_aspects?step->image_copy_aspects:step->texture_region.imageSubresource.aspectMask,step->texture_region.imageSubresource.mipLevel,1,step->texture_region.imageSubresource.baseArrayLayer,1}};
            VkBufferMemoryBarrier2 buffer={.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2,
                .srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,
                .srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT,
                .dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=buffer_access,
                .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.buffer=step->buffer,.offset=step->texture_region.bufferOffset,.size=step->texture_bytes};
            VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.bufferMemoryBarrierCount=1,.pBufferMemoryBarriers=&buffer,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&image};
            vkCmdPipelineBarrier2(command,&dependency);
            if(upload)vkCmdCopyBufferToImage(command,step->buffer,step->image,transfer_layout,1,&step->texture_region);
            else vkCmdCopyImageToBuffer(command,step->image,transfer_layout,step->buffer,1,&step->texture_region);
            image.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;image.srcAccessMask=image_access;image.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;image.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;image.oldLayout=transfer_layout;image.newLayout=(step->image_idle_layout?step->image_idle_layout:ql_dx12_dxgi_idle_layout(step->work.texture.footprint.format));
            buffer.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;buffer.srcAccessMask=buffer_access;buffer.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;buffer.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
            vkCmdPipelineBarrier2(command,&dependency);continue;
        }
        if(step->work.kind==QLDX12_NC_ATTACHMENT_CLEAR){
            QLDX12_NC_RENDER_TARGET_WORK clear=step->work.attachment_clear;
            if(step->predicate_index && !(clear.flags&QLDX12_NC_RENDER_TARGET_CLEAR_RECTS)){clear.flags|=QLDX12_NC_RENDER_TARGET_CLEAR_RECTS;clear.rect_count=1;clear.rectangles[0]=(QLDX12_NC_CLEAR_RECT){0,0,(int32_t)step->extent.width,(int32_t)step->extent.height};}
            record_render_target(owner,command,step->image,step->view,step->extent,step->range,TRUE,&clear,VK_NULL_HANDLE,NULL,NULL,NULL,NULL);continue;
        }
        if(step->work.kind==QLDX12_NC_BUFFER_COPY){
            const QLDX12_NC_BUFFER_COPY_WORK *copy=&step->work.copy;
            VkBufferMemoryBarrier2 barriers[2]={{0}};
            for(UINT j=0;j<2;++j){
                VkBufferMemoryBarrier2 *bar=&barriers[j];
                bar->sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2;
                bar->srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
                bar->srcAccessMask=VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
                if(j)bar->srcAccessMask|=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_HOST_READ_BIT;
                bar->dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;
                bar->dstAccessMask=j?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT;
                bar->srcQueueFamilyIndex=bar->dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;
                bar->buffer=j?step->copy_destination:step->copy_source;
                bar->offset=j?copy->destination_offset:copy->source_offset;bar->size=copy->bytes;
            }
            VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,
                .bufferMemoryBarrierCount=2,.pBufferMemoryBarriers=barriers};
            owner->barrier(command,&dependency);
            VkBufferCopy region={copy->source_offset,copy->destination_offset,copy->bytes};
            owner->copy(command,step->copy_source,step->copy_destination,1,&region);
            for(UINT j=0;j<2;++j){
                VkBufferMemoryBarrier2 *bar=&barriers[j];
                bar->srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;
                bar->srcAccessMask=j?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT;
                bar->dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
                bar->dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|
                    VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
            }
            owner->barrier(command,&dependency);
            continue;
        }

        const UINT kind=step->work.kind;
        if(kind==QLDX12_NC_COMPUTE_DISPATCH){record_compute_step(owner,command,step->pipeline,&step->work.dispatch,step->root_layout,&step->work.root_constants,&step->cbvs,step->indirect_buffer,&step->work.indirect,sets?sets[i]:VK_NULL_HANDLE,dispatch_indirect,push_constants);continue;}
        if(kind<=1 || kind==QLDX12_NC_INDIRECT_DRAW || kind==QLDX12_NC_INDIRECT_INDEXED_DRAW){record_graphics_step(owner,command,step,bind,draw,nonindexed,draw_indirect,draw_indexed_indirect,bind_index_range,bind_vertices,push_constants,sets?sets[i]:VK_NULL_HANDLE);continue;}
        if(kind==QLDX12_NC_IMAGE_UAV_CLEAR){
            if(step->work.attachment_clear.flags&QLDX12_NC_RENDER_TARGET_CLEAR_RECTS){
                VkClearColorValue value;CopyMemory(&value,&step->work.image_clear.r,sizeof(value));
                record_render_target(owner,command,step->image,step->view,step->extent,step->range,TRUE,&step->work.attachment_clear,VK_NULL_HANDLE,NULL,NULL,NULL,&value);continue;
            }
            VkImageMemoryBarrier2 barrier={0};barrier.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;barrier.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;barrier.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barrier.dstStageMask=VK_PIPELINE_STAGE_2_CLEAR_BIT;barrier.dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;barrier.oldLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;barrier.newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;barrier.srcQueueFamilyIndex=barrier.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED;barrier.image=step->image;barrier.subresourceRange=step->range.barrier;VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&barrier};vkCmdPipelineBarrier2(command,&dependency);
            VkClearColorValue value;CopyMemory(&value,&step->work.image_clear.r,sizeof(value));vkCmdClearColorImage(command,step->image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,&value,1,&barrier.subresourceRange);
            barrier.srcStageMask=VK_PIPELINE_STAGE_2_CLEAR_BIT;barrier.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;barrier.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;barrier.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barrier.oldLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;barrier.newLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;vkCmdPipelineBarrier2(command,&dependency);continue;
        }
        if(kind==QLDX12_NC_BUFFER_UAV_CLEAR) {
            query_memory_barrier(vkCmdPipelineBarrier2,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,
                VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT,
                VK_PIPELINE_STAGE_2_CLEAR_BIT,VK_ACCESS_2_TRANSFER_WRITE_BIT);
            vkCmdFillBuffer(command,step->fill_destination,step->work.fill.offset,step->work.fill.bytes,step->work.fill.value);
            query_memory_barrier(vkCmdPipelineBarrier2,command,VK_PIPELINE_STAGE_2_CLEAR_BIT,VK_ACCESS_2_TRANSFER_WRITE_BIT,
                VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT);
            continue;
        }
        if(kind==QLDX12_NC_QUERY_BEGIN || kind==QLDX12_NC_QUERY_TIMESTAMP) {
            /* Reset/reuse cannot race earlier query reads or writers. This is
             * outside all rendering, including replay of a closed list. */
            query_memory_barrier(vkCmdPipelineBarrier2,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
                VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT);
            vkCmdResetQueryPool(command,step->query_pool,q->index,1);
            if(kind==QLDX12_NC_QUERY_BEGIN){if(q->heap_kind==3 && q->data_kind>4)vkCmdBeginQueryIndexedEXT(command,step->query_pool,q->index,0,q->data_kind-4);else vkCmdBeginQuery(command,step->query_pool,q->index,q->heap_kind==0?VK_QUERY_CONTROL_PRECISE_BIT:0);}
            else vkCmdWriteTimestamp2(command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,step->query_pool,q->index);
        } else if(kind==QLDX12_NC_QUERY_END){if(q->heap_kind==3 && q->data_kind>4)vkCmdEndQueryIndexedEXT(command,step->query_pool,q->index,q->data_kind-4);else vkCmdEndQuery(command,step->query_pool,q->index);}
        else {
            query_memory_barrier(vkCmdPipelineBarrier2,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT,
                VK_PIPELINE_STAGE_2_COPY_BIT,VK_ACCESS_2_TRANSFER_WRITE_BIT);
            vkCmdCopyQueryPoolResults(command,step->query_pool,q->index,q->count,step->query_destination,q->offset,q->heap_kind==2?88:q->heap_kind==3?16:8,VK_QUERY_RESULT_64_BIT|VK_QUERY_RESULT_WAIT_BIT);
            if(step->query_cache){
                query_memory_barrier(vkCmdPipelineBarrier2,command,VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,VK_ACCESS_2_MEMORY_WRITE_BIT,VK_PIPELINE_STAGE_2_COPY_BIT,VK_ACCESS_2_TRANSFER_READ_BIT|VK_ACCESS_2_TRANSFER_WRITE_BIT);
                for(UINT index=0;index<q->count;++index){BOOL cached=ql_dx12_vk_query_cache_route(step->query_owner,q->index+index);
                    for(UINT j=0;j<i;++j)if(steps[j].query_owner==step->query_owner&&steps[j].work.query.index==q->index+index){if(steps[j].work.kind==QLDX12_NC_QUERY_BEGIN)cached=FALSE;else if(steps[j].work.kind==QLDX12_NC_QUERY_END)cached=TRUE;}
                    if(cached){const UINT stride=ql_dx12_query_stride(q->heap_kind);VkBufferCopy copy={(uint64_t)(q->index+index)*stride,q->offset+(uint64_t)index*stride,stride};owner->copy(command,step->query_cache,step->query_destination,1,&copy);}
                }
            }
            query_memory_barrier(vkCmdPipelineBarrier2,command,VK_PIPELINE_STAGE_2_COPY_BIT,VK_ACCESS_2_TRANSFER_WRITE_BIT,
                VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT);
        }
    }
    if(conditional)predicates->end(command);
    status=recorded_submit(owner,command,plan,completion,attempted);
    if(*attempted&&completion->accepted)for(UINT i=0;i<count;++i)if(steps[i].work.kind==QLDX12_NC_QUERY_END&&steps[i].query_cache)ql_dx12_vk_query_cache_submit(steps[i].query_owner,steps[i].work.query.index);
    if(sets)HeapFree(GetProcessHeap(),0,sets);return status;
}

static HRESULT visit_ms_copy_allocations(const struct ms_copy *copy,void *context,QLDX12_QUEUE_ALLOCATION_VISITOR visit)
{
 if(!copy)return S_OK;
 for(UINT i=0;i<2;++i)if(copy->raw_owners[i]){HRESULT status=visit(context,copy->raw_owners[i],TRUE);if(FAILED(status))return status;}
 return visit_ms_copy_allocations(copy->raw_depth,context,visit);
}
HRESULT ql_dx12_queue_visit_allocations(uintptr_t handle,void *context,QLDX12_QUEUE_ALLOCATION_VISITOR visit)
{
 const struct queue_owner *owner=(const void*)handle;if(!owner || !visit)return E_INVALIDARG;
 if(owner->history && owner->history->buffer_owner){HRESULT status=visit(context,owner->history->buffer_owner,FALSE);if(FAILED(status))return status;}
 // Follow exactly the owners released by release_native_command. Descriptor
 // views and external resources are borrowed,not additional memory allocations.
 for(const struct uniform_scratch_buffer *v=owner->uniform_scratch;v;v=v->next)if(v->owner){HRESULT status=visit(context,v->owner,FALSE);if(FAILED(status))return status;}
 const struct predicate_batch *b=owner->predicates;
 if(b){for(UINT i=0;b->entries && i<b->count;++i){const struct predicate_entry *e=&b->entries[i];HRESULT status;
   if(e->owner){status=visit(context,e->owner,FALSE);if(FAILED(status))return status;}
   if(e->copy_owner){status=visit(context,e->copy_owner,FALSE);if(FAILED(status))return status;}
   status=visit_ms_copy_allocations(e->multisample,context,visit);if(FAILED(status))return status;
  }
  if(b->query_splits)for(UINT k=0;k<QUERY_LANES;++k)if(b->query_splits->lanes[k].owner){HRESULT status=visit(context,b->query_splits->lanes[k].owner,FALSE);if(FAILED(status))return status;}
 }
 for(const struct ms_tiles *m=owner->ms_tiles;m;m=m->next)if(m->raw_owner){HRESULT status=visit(context,m->raw_owner,TRUE);if(FAILED(status))return status;}
 return S_OK;
}
