#include "native_signatures.h"
/*
 * Module: lightning.direct3d12_umd.native_commands_abi
 * Purpose: Bind genuine R0 COPY/COMPUTE/DIRECT callbacks to retained execution policy.
 * Created: 2026-10-24
 * Architecture: Descriptor/handle normalization stays here. Rust owns lifetimes;
 * actual selected-device commands and completion remain in native transfer C.
 */
#include "native_commands.h"
#include "native_resources.h"
#include "native_queries.h"
#include "native_descriptors.h"
#include "native_dispatch.h"
#include "native_compute_commands.h"
#include "native_command_reset.h"
#include "native_direct_commands.h"
#include "native_draw_commands.h"
#include "native_render_target_commands.h"
#include "native_image_transition_commands.h"
#include "native_image_readback_commands.h"
#include "native_image_upload_commands.h"
#include <string.h>
#include "native_primary.h"

/* Bundle tapes are private to this paired driver; public R0 layouts stay fixed. */
SIZE_T ql_dx12_native_bundle_list_size(uintptr_t,UINT64,uintptr_t,UINT64);
HRESULT ql_dx12_native_bundle_list_create(uintptr_t,UINT64,uintptr_t,uintptr_t,UINT64,UINT64*);
HRESULT ql_dx12_native_bundle_append(uintptr_t,UINT64,uintptr_t);
HRESULT ql_dx12_native_bundle_pipeline(uintptr_t,UINT64,uintptr_t,UINT64);
HRESULT ql_dx12_native_bundle_begin(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t*);
void ql_dx12_native_bundle_note_error(uintptr_t,UINT64,HRESULT);
HRESULT ql_dx12_native_bundle_replay_status(uintptr_t,UINT64);
void ql_dx12_native_bundle_end(uintptr_t,UINT64,uintptr_t,UINT64);
HRESULT ql_dx12_native_bundle_match_heaps(uintptr_t,UINT64,UINT,const UINT64*);
void *ql_dx12_native_recording_allocate(SIZE_T);
void ql_dx12_native_recording_free(void*);
static uintptr_t bundle_recording_table(void);
UINT ql_dx12_native_list_is_bundle(uintptr_t);
static const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *bundle_functions(D3D12DDI_HCOMMANDLIST list){return ql_dx12_native_list_is_bundle((uintptr_t)list.pDrvPrivate)?(const void*)bundle_recording_table():NULL;}
#define BUNDLE_FORWARD(list,field,...) do{const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *b=bundle_functions(list);if(b){b->field(__VA_ARGS__);return;}}while(0)
static void APIENTRY r0_stencil(D3D12DDI_HCOMMANDLIST,UINT);

static void APIENTRY execute_bundle(D3D12DDI_HCOMMANDLIST,D3D12DDI_HCOMMANDLIST);

enum direct_recording_mode {
    DIRECT_RECORDING_BUNDLE,
    DIRECT_RECORDING_STATE,
    DIRECT_RECORDING_RENDER_TARGET,
    DIRECT_RECORDING_IMAGE_TRANSITION,
    DIRECT_RECORDING_IMAGE_READBACK,
    DIRECT_RECORDING_IMAGE_UPLOAD,
    DIRECT_RECORDING_DRAW
};

static HRESULT child(void *storage, UINT kind, uint64_t *cookie, QLDX12_NATIVE_CALLBACK_LEASE *lease)
{
    uintptr_t owner;
    uint64_t device_cookie;
    HRESULT status = ql_dx12_native_cookie_for(storage, kind, cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_child_owner((uintptr_t)storage, *cookie, kind, &owner, &device_cookie);
    }

    if (SUCCEEDED(status) && lease) {
        status = ql_dx12_native_callback_begin(owner, device_cookie, lease);
    }

    return status;
}
static void finish_notification(QLDX12_NATIVE_CALLBACK_LEASE *lease, HRESULT status)
{
    if (FAILED(status)) {
        ql_dx12_native_error_with_lease(lease, status);
    } else {
        ql_dx12_native_callback_end(lease);
    }
}
static void finish_list_notification(QLDX12_NATIVE_CALLBACK_LEASE *lease,
    D3D12DDI_HCOMMANDLIST list, uint64_t cookie, HRESULT status)
{
    uintptr_t runtime;
    if(FAILED(status))ql_dx12_native_bundle_note_error((uintptr_t)list.pDrvPrivate,cookie,status);
    uintptr_t callback = FAILED(status) ?
        ql_dx12_native_list_runtime_error((uintptr_t)list.pDrvPrivate, cookie, &runtime) : 0;

    if (!callback) {
        finish_notification(lease, status);
        return;
    }

    HRESULT recording_error = D3DDDIERR_APPLICATIONERROR;

    if (status == DXGI_ERROR_DEVICE_REMOVED || status == D3DDDIERR_DEVICEREMOVED) {
        recording_error = D3DDDIERR_DEVICEREMOVED;
    } else if (status == E_OUTOFMEMORY) {
        recording_error = E_OUTOFMEMORY;
    }
    if (ql_dx12_native_callback_enter(lease, recording_error, FALSE)) {
        D3D12DDI_HRTCOMMANDLIST runtime_list = {(void *)runtime};

        ((PFND3D12DDI_SETCOMMANDLISTERROR_CB)callback)(runtime_list, recording_error);
        ql_dx12_native_callback_leave(lease);
    }
    ql_dx12_native_callback_end(lease);
}


static void APIENTRY set_predication(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HRESOURCE source,UINT64 offset,D3D12DDI_PREDICATION_OP operation){
 uint64_t cookie,generation=0;QLDX12_NATIVE_CALLBACK_LEASE lease={0};HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
 if(source.pDrvPrivate)(void)ql_dx12_native_cookie_for(source.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&generation);
 status=ql_dx12_native_predication_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)source.pDrvPrivate,generation,offset,(UINT)operation);
 finish_list_notification(&lease,list,cookie,status);
}

/* Official R0 order is (list,heap,type,index), unlike the older draft typedef. */
static void query_record(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HQUERYHEAP heap,D3D12DDI_QUERY_TYPE type,UINT index,UINT count,D3D12DDI_HRESOURCE destination,UINT64 offset,UINT operation){
 QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t list_cookie,heap_cookie=0,destination_cookie=0;HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&list_cookie,&lease);if(FAILED(status))return;
 // A failed foreign/stale key lookup stays zero. Rust performs the recording
 // rejection under this exact list generation so no old list can be revived.
 (void)ql_dx12_native_cookie_for(heap.pDrvPrivate,QLDX12_NATIVE_KIND_QUERY_HEAP,&heap_cookie);
 if(operation==QLDX12_NC_QUERY_RESOLVE)(void)ql_dx12_native_cookie_for(destination.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&destination_cookie);
 status=ql_dx12_native_query_record((uintptr_t)list.pDrvPrivate,list_cookie,(uintptr_t)heap.pDrvPrivate,heap_cookie,operation,(UINT)type,index,count,(uintptr_t)destination.pDrvPrivate,destination_cookie,offset);
 finish_list_notification(&lease,list,list_cookie,status);
}
static void APIENTRY query_begin(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HQUERYHEAP heap,D3D12DDI_QUERY_TYPE type,UINT index){const D3D12DDI_HRESOURCE none={0};query_record(list,heap,type,index,1,none,0,QLDX12_NC_QUERY_BEGIN);}
static void APIENTRY query_end(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HQUERYHEAP heap,D3D12DDI_QUERY_TYPE type,UINT index){const D3D12DDI_HRESOURCE none={0};query_record(list,heap,type,index,1,none,0,QLDX12_NC_QUERY_END);}
static void APIENTRY query_resolve(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HQUERYHEAP heap,D3D12DDI_QUERY_TYPE type,UINT first,UINT count,D3D12DDI_HRESOURCE destination,UINT64 offset){query_record(list,heap,type,first,count,destination,offset,QLDX12_NC_QUERY_RESOLVE);}


static void APIENTRY execute_indirect(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HCOMMANDSIGNATURE signature,UINT count,D3D12DDIARG_BUFFER_PLACEMENT arguments,D3D12DDIARG_BUFFER_PLACEMENT counter)
{
    BUNDLE_FORWARD(list,pfnExecuteIndirect,list,signature,count,arguments,counter);
    uint64_t cookie,signature_cookie=0,argument_cookie=0,count_cookie=0;QLDX12_NATIVE_CALLBACK_LEASE lease={0};
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    (void)ql_dx12_native_cookie_for(signature.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_SIGNATURE,&signature_cookie);
    (void)ql_dx12_native_cookie_for(arguments.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&argument_cookie);
    if(counter.BaseAddress.UMD.hResource.pDrvPrivate)(void)ql_dx12_native_cookie_for(counter.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&count_cookie);
    status=ql_dx12_native_execute_indirect_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)signature.pDrvPrivate,signature_cookie,count,
        (uintptr_t)arguments.BaseAddress.UMD.hResource.pDrvPrivate,argument_cookie,arguments.BaseAddress.UMD.Offset,
        (uintptr_t)counter.BaseAddress.UMD.hResource.pDrvPrivate,count_cookie,counter.BaseAddress.UMD.Offset);
    finish_list_notification(&lease,list,cookie,status);
}
static D3D12DDI_COMMAND_QUEUE_FLAGS normalize_r0_queue_flags(D3D12DDI_COMMAND_QUEUE_FLAGS flags)
{
    const UINT all = D3D12DDI_COMMAND_QUEUE_FLAG_3D |
        D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE |
        D3D12DDI_COMMAND_QUEUE_FLAG_COPY;
    if (flags == 0 || ((UINT)flags & ~all) != 0) {
        return (D3D12DDI_COMMAND_QUEUE_FLAGS)0;
    }
    if ((UINT)flags & D3D12DDI_COMMAND_QUEUE_FLAG_3D) {
        return D3D12DDI_COMMAND_QUEUE_FLAG_3D;
    }
    if ((UINT)flags & D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE) {
        return D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE;
    }
    return D3D12DDI_COMMAND_QUEUE_FLAG_COPY;
}

static BOOL queue_shape(const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags)
{
    return normalize_r0_queue_flags(args->QueueFlags) == flags && args->NodeMask <= 1;
}
static BOOL list_shape(const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags)
{
    return args->Type == D3D12DDI_COMMAND_LIST_TYPE_DIRECT &&
        normalize_r0_queue_flags(args->QueueFlags) == flags && args->NodeMask <= 1 &&
        args->CommandListFlags == D3D12DDI_COMMAND_LIST_FLAG_NONE;
}
static SIZE_T queue_size_kind(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags)
{
    D3D12DDIARG_CREATECOMMANDQUEUE_0001 snapshot;
    uint64_t cookie;

    if (!args) {
        return 0;
    }

    snapshot = *args;

    if (!queue_shape(&snapshot, flags) || FAILED(ql_dx12_native_cookie_for(device.pDrvPrivate,
            QLDX12_NATIVE_KIND_DEVICE, &cookie))) {
        return 0;
    }

    return QLDX12_NATIVE_STORAGE_BYTES;
}
static HRESULT queue_create_impl(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags,BOOL public_queue)
{
    D3D12DDIARG_CREATECOMMANDQUEUE_0001 snapshot;
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t device_cookie, cookie;
    HRESULT status;

    if (!args) {
        return E_INVALIDARG;
    }

    snapshot = *args;

    if (!queue_shape(&snapshot, flags) || !snapshot.hRTCommandQueue.handle ||
        !ql_dx12_native_storage_disjoint(snapshot.hDrvCommandQueue.pDrvPrivate,
            QLDX12_NATIVE_STORAGE_BYTES, args, sizeof(*args))) {
        return E_INVALIDARG;
    }

    status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_callback_begin((uintptr_t)device.pDrvPrivate, device_cookie, &lease);
    }
    if (FAILED(status)) {
        return status;
    }

    status = (public_queue?ql_dx12_native_runtime_queue_create:ql_dx12_native_queue_create)((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)snapshot.hDrvCommandQueue.pDrvPrivate, (uintptr_t)snapshot.hRTCommandQueue.handle, flags, &cookie);
    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(snapshot.hDrvCommandQueue.pDrvPrivate, cookie);
    }
    ql_dx12_native_callback_end(&lease);

    return status;
}
static HRESULT queue_create_kind(D3D12DDI_HDEVICE device,const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args,D3D12DDI_COMMAND_QUEUE_FLAGS flags)
{return queue_create_impl(device,args,flags,FALSE);}
static SIZE_T list_size_kind(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags,
    enum direct_recording_mode direct_mode)
{
    D3D12DDIARG_CREATE_COMMAND_LIST_0001 snapshot;
    uint64_t device_cookie, allocator_cookie;

    if (!args) {
        return 0;
    }

    snapshot = *args;

    if (!(direct_mode==DIRECT_RECORDING_BUNDLE?(snapshot.Type==D3D12DDI_COMMAND_LIST_TYPE_BUNDLE && flags==D3D12DDI_COMMAND_QUEUE_FLAG_3D && snapshot.QueueFlags==flags && snapshot.NodeMask<=1 && snapshot.CommandListFlags==D3D12DDI_COMMAND_LIST_FLAG_NONE):list_shape(&snapshot,flags)) || FAILED(ql_dx12_native_cookie_for(device.pDrvPrivate,
            QLDX12_NATIVE_KIND_DEVICE, &device_cookie)) ||
        FAILED(ql_dx12_native_cookie_for(snapshot.hDrvCommandAllocator.pDrvPrivate,
            QLDX12_NATIVE_KIND_ALLOCATOR, &allocator_cookie))) {
        return 0;
    }

    if(direct_mode==DIRECT_RECORDING_BUNDLE)return ql_dx12_native_bundle_list_size((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate,allocator_cookie);
    if (flags == D3D12DDI_COMMAND_QUEUE_FLAG_COPY) {
        return ql_dx12_native_copy_list_size((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie);
    }
    if (flags == D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE) {
        return ql_dx12_native_compute_list_size((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie);
    }

    if (direct_mode == DIRECT_RECORDING_RENDER_TARGET) {
        return ql_dx12_native_render_target_list_size((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie);
    }

    return ql_dx12_native_direct_list_size((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie);
}
static HRESULT list_create_with_runtime(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags,
    enum direct_recording_mode direct_mode, uintptr_t error_callback)
{
    D3D12DDIARG_CREATE_COMMAND_LIST_0001 snapshot;
    uint64_t device_cookie, allocator_cookie, cookie;
    HRESULT status;

    if (!args) {
        return E_INVALIDARG;
    }

    snapshot = *args;

    if (!(direct_mode==DIRECT_RECORDING_BUNDLE?(snapshot.Type==D3D12DDI_COMMAND_LIST_TYPE_BUNDLE && flags==D3D12DDI_COMMAND_QUEUE_FLAG_3D && snapshot.QueueFlags==flags && snapshot.NodeMask<=1 && snapshot.CommandListFlags==D3D12DDI_COMMAND_LIST_FLAG_NONE):list_shape(&snapshot,flags)) || !snapshot.hRTCommandList.handle ||
        !ql_dx12_native_storage_disjoint(snapshot.hDrvCommandList.pDrvPrivate,
            QLDX12_NATIVE_STORAGE_BYTES, args, sizeof(*args))) {
        return E_INVALIDARG;
    }

    status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(snapshot.hDrvCommandAllocator.pDrvPrivate,
            QLDX12_NATIVE_KIND_ALLOCATOR, &allocator_cookie);
    }

    if (SUCCEEDED(status)) {
        if(direct_mode==DIRECT_RECORDING_BUNDLE){
            status=ql_dx12_native_bundle_list_create((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,(uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate,allocator_cookie,&cookie);
        }else if (flags == D3D12DDI_COMMAND_QUEUE_FLAG_COPY) {
            status = ql_dx12_native_copy_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else if (flags == D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE) {
            status = ql_dx12_native_compute_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else if (direct_mode == DIRECT_RECORDING_RENDER_TARGET) {
            status = ql_dx12_native_render_target_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else if (direct_mode == DIRECT_RECORDING_IMAGE_TRANSITION) {
            status = ql_dx12_native_image_transition_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else if (direct_mode == DIRECT_RECORDING_IMAGE_READBACK) {
            status = ql_dx12_native_image_readback_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else if (direct_mode == DIRECT_RECORDING_IMAGE_UPLOAD) {
            status = ql_dx12_native_image_upload_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else if (direct_mode == DIRECT_RECORDING_DRAW) {
            status = ql_dx12_native_draw_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        } else {
            status = ql_dx12_native_direct_list_create((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie, &cookie);
        }
    }

    if (SUCCEEDED(status)) {
        if (error_callback) {
            ql_dx12_native_list_set_runtime((uintptr_t)snapshot.hDrvCommandList.pDrvPrivate,
                cookie, (uintptr_t)snapshot.hRTCommandList.handle, error_callback);
        }
        ql_dx12_native_write_cookie(snapshot.hDrvCommandList.pDrvPrivate, cookie);
    }

    return status;
}
static HRESULT list_create_kind(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args, D3D12DDI_COMMAND_QUEUE_FLAGS flags,
    enum direct_recording_mode direct_mode)
{
    return list_create_with_runtime(device, args, flags, direct_mode, 0);
}
static SIZE_T APIENTRY queue_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    return queue_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COPY);
}
static HRESULT APIENTRY queue_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    return queue_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COPY);
}
static SIZE_T APIENTRY list_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COPY, DIRECT_RECORDING_STATE);
}
static HRESULT APIENTRY list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COPY, DIRECT_RECORDING_STATE);
}
static SIZE_T APIENTRY compute_queue_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    return queue_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE);
}
static HRESULT APIENTRY compute_queue_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    return queue_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE);
}
static SIZE_T APIENTRY compute_list_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE, DIRECT_RECORDING_STATE);
}
static HRESULT APIENTRY compute_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_COMPUTE, DIRECT_RECORDING_STATE);
}
static void APIENTRY list_close(D3D12DDI_HCOMMANDLIST list)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_copy_close((uintptr_t)list.pDrvPrivate, cookie);

        finish_list_notification(&lease, list, cookie, status);
    }
}
static void APIENTRY copy_buffer(D3D12DDI_HCOMMANDLIST list,
    D3D12DDIARG_BUFFER_PLACEMENT destination, D3D12DDIARG_BUFFER_PLACEMENT source, UINT64 bytes)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, source_cookie, destination_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = ql_dx12_native_cookie_for(source.BaseAddress.UMD.hResource.pDrvPrivate,
        QLDX12_NATIVE_KIND_RESOURCE, &source_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(destination.BaseAddress.UMD.hResource.pDrvPrivate,
            QLDX12_NATIVE_KIND_RESOURCE, &destination_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_copy_record((uintptr_t)list.pDrvPrivate, cookie,
            (uintptr_t)source.BaseAddress.UMD.hResource.pDrvPrivate, source_cookie,
            (uintptr_t)destination.BaseAddress.UMD.hResource.pDrvPrivate, destination_cookie,
            source.BaseAddress.UMD.Offset, destination.BaseAddress.UMD.Offset, bytes);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}
HRESULT ql_dx12_native_image_tiles_record(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t,UINT64,UINT64,UINT,const UINT[9]);
UINT ql_dx12_native_is_image_resource(uintptr_t,uint64_t);
static void APIENTRY copy_tiles(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HRESOURCE tiled,
    const D3D12DDI_TILED_RESOURCE_COORDINATE *start,const D3D12DDI_TILE_REGION_SIZE *size,
    D3D12DDI_HRESOURCE buffer,UINT64 buffer_offset,D3D12DDI_TILE_COPY_FLAGS flags)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie,tiled_cookie,buffer_cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    const UINT direction=(UINT)flags&6u;
    if(!start || !size || buffer_offset%65536 || ((UINT)flags&~7u) || (direction!=2 && direction!=4))status=E_INVALIDARG;
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(tiled.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&tiled_cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(buffer.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&buffer_cookie);
    if(SUCCEEDED(status) && ql_dx12_native_is_image_resource((uintptr_t)buffer.pDrvPrivate,buffer_cookie))status=E_INVALIDARG;
    if(SUCCEEDED(status) && ql_dx12_native_is_image_resource((uintptr_t)tiled.pDrvPrivate,tiled_cookie)){
        const UINT input[9]={start->X,start->Y,start->Z,start->Subresource,size->NumTiles,!!size->UseBox,size->Width,size->Height,size->Depth};
        status=ql_dx12_native_image_tiles_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)tiled.pDrvPrivate,tiled_cookie,
            (uintptr_t)buffer.pDrvPrivate,buffer_cookie,buffer_offset,direction==2,input);
    }else if(SUCCEEDED(status)){
        const UINT count=size->UseBox?size->Width:size->NumTiles;
        if(start->Y || start->Z || start->Subresource || !count || (size->UseBox && (size->Height!=1 || size->Depth!=1)))status=E_INVALIDARG;
        else{
            const BOOL upload=direction==2;const UINT64 tiled_offset=(UINT64)start->X*65536,bytes=(UINT64)count*65536;
            status=ql_dx12_native_copy_record((uintptr_t)list.pDrvPrivate,cookie,
                (uintptr_t)(upload?buffer.pDrvPrivate:tiled.pDrvPrivate),upload?buffer_cookie:tiled_cookie,
                (uintptr_t)(upload?tiled.pDrvPrivate:buffer.pDrvPrivate),upload?tiled_cookie:buffer_cookie,
                upload?buffer_offset:tiled_offset,upload?tiled_offset:buffer_offset,bytes);
        }
    }
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

static void APIENTRY resource_copy(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HRESOURCE destination, D3D12DDI_HRESOURCE source)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, source_cookie, destination_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    status = ql_dx12_native_cookie_for(source.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &source_cookie);
    if (SUCCEEDED(status)) status = ql_dx12_native_cookie_for(destination.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &destination_cookie);
    if (SUCCEEDED(status)) status = ql_dx12_native_resource_copy_record((uintptr_t)list.pDrvPrivate, cookie,
        (uintptr_t)source.pDrvPrivate, source_cookie, (uintptr_t)destination.pDrvPrivate, destination_cookie);
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

static void APIENTRY execute(D3D12DDI_HCOMMANDQUEUE queue, UINT count,
    const D3D12DDI_HCOMMANDLIST *lists)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t queue_cookie, list_cookie;
    HRESULT status = child(queue.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_QUEUE, &queue_cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = count == 1 && lists ? S_OK : E_INVALIDARG;

    if (SUCCEEDED(status)) {
        D3D12DDI_HCOMMANDLIST list = lists[0];
        status = ql_dx12_native_cookie_for(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &list_cookie);

        if (SUCCEEDED(status)) {
            status = ql_dx12_native_copy_execute((uintptr_t)queue.pDrvPrivate, queue_cookie,
                (uintptr_t)list.pDrvPrivate, list_cookie);
        }
    }

    finish_notification(&lease, status);
}
void *ql_dx12_native_recording_allocate(SIZE_T bytes);
void ql_dx12_native_recording_free(void *memory);
typedef struct QLDX12_LIST_REFERENCE {uintptr_t storage;uint64_t cookie;} QLDX12_LIST_REFERENCE;
HRESULT ql_dx12_native_execute_many(uintptr_t queue,uint64_t cookie,SIZE_T count,const QLDX12_LIST_REFERENCE *refs);
HRESULT ql_dx12_native_runtime_execute_many(uintptr_t,uint64_t,SIZE_T,const QLDX12_LIST_REFERENCE*);
static void APIENTRY r0_execute(D3D12DDI_HCOMMANDQUEUE queue,UINT count,const D3D12DDI_HCOMMANDLIST *lists)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;HRESULT status=child(queue.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_QUEUE,&cookie,&lease);if(FAILED(status))return;
    QLDX12_LIST_REFERENCE *refs=NULL;
    if(count && !lists)status=E_INVALIDARG;
    else if(count){refs=(QLDX12_LIST_REFERENCE*)ql_dx12_native_recording_allocate((SIZE_T)count*sizeof(*refs));if(!refs)status=E_OUTOFMEMORY;}
    for(UINT i=0;SUCCEEDED(status)&&i<count;++i){refs[i].storage=(uintptr_t)lists[i].pDrvPrivate;status=ql_dx12_native_cookie_for(lists[i].pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&refs[i].cookie);}
    if(SUCCEEDED(status))status=ql_dx12_native_runtime_execute_many((uintptr_t)queue.pDrvPrivate,cookie,count,refs);
    if(SUCCEEDED(status)&&count){QLDX12_NC_COMPLETION c={0};HRESULT d=ql_dx12_native_copy_poll((uintptr_t)queue.pDrvPrivate,cookie,&c,1);if(FAILED(d)&&d!=E_INVALIDARG&&d!=DXGI_ERROR_WAS_STILL_DRAWING)status=d;}
    if(refs)ql_dx12_native_recording_free(refs);finish_notification(&lease,status);
}
HRESULT ql_dx12_native_runtime_poll(uintptr_t,UINT64,QLDX12_NC_COMPLETION*);
static HRESULT APIENTRY poll(D3D12DDI_HCOMMANDQUEUE queue, UINT bytes, QLDX12_NC_COMPLETION *output)
{
    QLDX12_NC_COMPLETION report;
    uint64_t cookie;
    HRESULT status;

    if (bytes != sizeof(report) || !ql_dx12_native_output_available((uintptr_t)output, sizeof(report))) {
        return E_INVALIDARG;
    }

    status = child(queue.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_QUEUE, &cookie, NULL);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_runtime_poll((uintptr_t)queue.pDrvPrivate, cookie, &report);
    }

    if (SUCCEEDED(status)) {
        memcpy(output, &report, sizeof(report));
    }

    return status;
}
static HRESULT APIENTRY drain(D3D12DDI_HCOMMANDQUEUE queue)
{
    QLDX12_NC_COMPLETION report;
    uint64_t cookie;
    HRESULT status = child(queue.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_QUEUE, &cookie, NULL);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_copy_poll((uintptr_t)queue.pDrvPrivate, cookie, &report, 1);
    }

    return status;
}
static HRESULT APIENTRY list_retire(D3D12DDI_HDEVICE device, D3D12DDI_HCOMMANDLIST list)
{
    uint64_t device_cookie, list_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &list_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_copy_list_retire((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)list.pDrvPrivate, list_cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(list.pDrvPrivate, 0);
    }

    return status;
}
HRESULT ql_dx12_native_copy_queue_retire_owned(uintptr_t, uint64_t, uintptr_t, uint64_t);
HRESULT ql_dx12_native_copy_queue_destroy_deferred(uintptr_t,uint64_t,uintptr_t,uint64_t);
static HRESULT queue_retire_impl(D3D12DDI_HDEVICE device, D3D12DDI_HCOMMANDQUEUE queue,
    BOOL drain_pending)
{
    uint64_t device_cookie, queue_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(queue.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_QUEUE, &queue_cookie);
    }

    if (SUCCEEDED(status)) {
        /* The public destructor is void: settle its accepted GPU receipt using
         * the same owned drain as device teardown. The private diagnostic
         * retirement entry remains nonblocking and preserves BUSY. */
        status = drain_pending
            ? ql_dx12_native_copy_queue_retire_owned((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)queue.pDrvPrivate, queue_cookie)
            : ql_dx12_native_copy_queue_retire((uintptr_t)device.pDrvPrivate, device_cookie,
                (uintptr_t)queue.pDrvPrivate, queue_cookie);
        if (drain_pending && FAILED(status))
            status=ql_dx12_native_copy_queue_destroy_deferred((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)queue.pDrvPrivate,queue_cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(queue.pDrvPrivate, 0);
    }

    return status;
}
static HRESULT APIENTRY queue_retire(D3D12DDI_HDEVICE device, D3D12DDI_HCOMMANDQUEUE queue)
{
    return queue_retire_impl(device, queue, FALSE);
}
static void destroy(D3D12DDI_HDEVICE device, void *storage, BOOL queue)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &cookie);

    if (FAILED(status) || FAILED(ql_dx12_native_callback_begin(
            (uintptr_t)device.pDrvPrivate, cookie, &lease))) {
        return;
    }

    if (queue) {
        D3D12DDI_HCOMMANDQUEUE handle = {0};
        handle.pDrvPrivate = storage;
        status = queue_retire_impl(device, handle, TRUE);
    } else {
        D3D12DDI_HCOMMANDLIST handle = {0};
        handle.pDrvPrivate = storage;
        status = list_retire(device, handle);
    }

    finish_notification(&lease, status);
}
static void APIENTRY list_destroy(D3D12DDI_HDEVICE device, D3D12DDI_HCOMMANDLIST list)
{
    destroy(device, list.pDrvPrivate, FALSE);
}
static void APIENTRY queue_destroy(D3D12DDI_HDEVICE device, D3D12DDI_HCOMMANDQUEUE queue)
{
    destroy(device, queue.pDrvPrivate, TRUE);
}
HRESULT ql_dx12_native_command_functions(UINT version, UINT bytes, QLDX12_NATIVE_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NC_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = queue_size;
    functions.CreateCommandQueue = queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = list_size;
    functions.CreateCommandList = list_create;
    functions.DestroyCommandList = list_destroy;
    functions.CloseCommandList = list_close;
    functions.CopyBufferRegion = copy_buffer;
    functions.ExecuteCommandLists = execute;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static void set_pipeline_kind(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HPIPELINESTATE pipeline, BOOL graphics)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, pipeline_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = ql_dx12_native_cookie_for(pipeline.pDrvPrivate,
        QLDX12_NATIVE_KIND_PIPELINE_STATE, &pipeline_cookie);

    if (SUCCEEDED(status)) {
        status = graphics ?
            ql_dx12_native_direct_set_pipeline((uintptr_t)list.pDrvPrivate, cookie,
                (uintptr_t)pipeline.pDrvPrivate, pipeline_cookie) :
            ql_dx12_native_compute_set_pipeline((uintptr_t)list.pDrvPrivate, cookie,
                (uintptr_t)pipeline.pDrvPrivate, pipeline_cookie);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}
static void set_root_kind(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HROOTSIGNATURE root, BOOL graphics)
{
    const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *b=bundle_functions(list);if(b){if(graphics)b->pfnSetGraphicsRootSignature(list,root);else b->pfnSetComputeRootSignature(list,root);return;}
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, root_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = ql_dx12_native_cookie_for(root.pDrvPrivate, QLDX12_NATIVE_KIND_ROOT_SIGNATURE, &root_cookie);

    if (SUCCEEDED(status)) {
        status = graphics ?
            ql_dx12_native_direct_set_root((uintptr_t)list.pDrvPrivate, cookie,
                (uintptr_t)root.pDrvPrivate, root_cookie) :
            ql_dx12_native_compute_set_root((uintptr_t)list.pDrvPrivate, cookie,
                (uintptr_t)root.pDrvPrivate, root_cookie);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}
static void APIENTRY set_pipeline(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HPIPELINESTATE pipeline)
{
    set_pipeline_kind(list, pipeline, FALSE);
}
static void APIENTRY set_compute_root(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HROOTSIGNATURE root)
{
    set_root_kind(list, root, FALSE);
}
static void APIENTRY set_graphics_pipeline(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HPIPELINESTATE pipeline)
{
    set_pipeline_kind(list, pipeline, TRUE);
}
static void APIENTRY set_graphics_root(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HROOTSIGNATURE root)
{
    set_root_kind(list, root, TRUE);
}

static void APIENTRY graphics_root_values(D3D12DDI_HCOMMANDLIST list,UINT parameter,UINT count,const void *values,UINT offset)
{
    BUNDLE_FORWARD(list,pfnSetGraphicsRoot32BitConstants,list,parameter,count,values,offset);
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=ql_dx12_native_graphics_root_constants((uintptr_t)list.pDrvPrivate,cookie,parameter,count,values,offset);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY compute_root_values(D3D12DDI_HCOMMANDLIST list,UINT parameter,UINT count,const void *values,UINT offset)
{
    BUNDLE_FORWARD(list,pfnSetComputeRoot32BitConstants,list,parameter,count,values,offset);
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=ql_dx12_native_compute_root_constants((uintptr_t)list.pDrvPrivate,cookie,parameter,count,values,offset);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}
static void root_cbv(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address,BOOL graphics)
{
    const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *b=bundle_functions(list);if(b){if(graphics)b->pfnSetGraphicsRootConstantBufferView(list,parameter,address);else b->pfnSetComputeRootConstantBufferView(list,parameter,address);return;}
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=graphics?ql_dx12_native_graphics_root_cbv((uintptr_t)list.pDrvPrivate,cookie,parameter,address):
        ql_dx12_native_compute_root_cbv((uintptr_t)list.pDrvPrivate,cookie,parameter,address);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY graphics_root_cbv(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address)
{root_cbv(list,parameter,address,TRUE);}
static void APIENTRY compute_root_cbv(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address)
{root_cbv(list,parameter,address,FALSE);}

static void root_srv(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address,BOOL graphics)
{
    const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *b=bundle_functions(list);if(b){if(graphics)b->pfnSetGraphicsRootShaderResourceView(list,parameter,address);else b->pfnSetComputeRootShaderResourceView(list,parameter,address);return;}
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=graphics?ql_dx12_native_graphics_root_srv((uintptr_t)list.pDrvPrivate,cookie,parameter,address):ql_dx12_native_compute_root_srv((uintptr_t)list.pDrvPrivate,cookie,parameter,address);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY graphics_root_srv(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address){root_srv(list,parameter,address,TRUE);}
static void APIENTRY compute_root_srv(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address){root_srv(list,parameter,address,FALSE);}
static void root_uav(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address,BOOL graphics)
{
    const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *b=bundle_functions(list);if(b){if(graphics)b->pfnSetGraphicsRootUnorderedAccessView(list,parameter,address);else b->pfnSetComputeRootUnorderedAccessView(list,parameter,address);return;}
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=graphics?ql_dx12_native_graphics_root_uav((uintptr_t)list.pDrvPrivate,cookie,parameter,address):ql_dx12_native_compute_root_uav((uintptr_t)list.pDrvPrivate,cookie,parameter,address);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY graphics_root_uav(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address){root_uav(list,parameter,address,TRUE);}
static void APIENTRY compute_root_uav(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_VIRTUAL_ADDRESS address){root_uav(list,parameter,address,FALSE);}
static void root_descriptor_table(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_DESCRIPTOR_HANDLE handle,BOOL graphics)
{
    const D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *b=bundle_functions(list);if(b){if(graphics)b->pfnSetGraphicsRootDescriptorTable(list,parameter,handle);else b->pfnSetComputeRootDescriptorTable(list,parameter,handle);return;}
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=ql_dx12_native_root_descriptor_table((uintptr_t)list.pDrvPrivate,cookie,parameter,handle.ptr,(unsigned char)graphics);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY graphics_root_table(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_DESCRIPTOR_HANDLE handle){root_descriptor_table(list,parameter,handle,TRUE);}
static void APIENTRY compute_root_table(D3D12DDI_HCOMMANDLIST list,UINT parameter,D3D12DDI_GPU_DESCRIPTOR_HANDLE handle){root_descriptor_table(list,parameter,handle,FALSE);}

static void APIENTRY set_descriptor_heaps(D3D12DDI_HCOMMANDLIST list, UINT count, D3D12DDI_HDESCRIPTORHEAP *heaps)
{
    BUNDLE_FORWARD(list,pfnSetDescriptorHeaps,list,count,heaps);
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uintptr_t handles[2] = {0};
    uint64_t cookies[2] = {0}, cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    if (count > 2 || (count && !heaps)) status = E_INVALIDARG;
    for (UINT i = 0; SUCCEEDED(status) && i < count; ++i) {
        handles[i] = (uintptr_t)heaps[i].pDrvPrivate;
        status = ql_dx12_native_cookie_for((void *)handles[i], QLDX12_NATIVE_KIND_DESCRIPTOR_HEAP, &cookies[i]);
    }
    if (SUCCEEDED(status))
        status = ql_dx12_native_set_descriptor_heaps((uintptr_t)list.pDrvPrivate, cookie,
            handles[0], cookies[0], handles[1], cookies[1]);
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

static void APIENTRY compute_root_value(D3D12DDI_HCOMMANDLIST list,UINT parameter,UINT value,UINT offset)
{ compute_root_values(list,parameter,1,&value,offset); }
static void APIENTRY graphics_root_value(D3D12DDI_HCOMMANDLIST list,UINT parameter,UINT value,UINT offset)
{
    graphics_root_values(list,parameter,1,&value,offset);
}

static void APIENTRY dispatch(D3D12DDI_HCOMMANDLIST list, UINT x, UINT y, UINT z)
{
    BUNDLE_FORWARD(list,pfnDispatch,list,x,y,z);
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = ql_dx12_native_compute_dispatch((uintptr_t)list.pDrvPrivate, cookie, x, y, z);
    finish_list_notification(&lease, list, cookie, status);
}
HRESULT ql_dx12_native_compute_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_COMPUTE_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_COMPUTE_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_COMPUTE_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NC_COMPUTE_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = compute_queue_size;
    functions.CreateCommandQueue = compute_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = compute_list_size;
    functions.CreateCommandList = compute_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.SetPipelineState = set_pipeline;
    functions.SetComputeRootSignature = set_compute_root;
    functions.Dispatch = dispatch;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static void APIENTRY reset_command_list(D3D12DDI_HCOMMANDLIST list,
    const D3D12DDIARG_RESETCOMMANDLIST *args)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    D3D12DDIARG_RESETCOMMANDLIST snapshot;
    uint64_t cookie, allocator_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    if (!args) {
        finish_list_notification(&lease, list, cookie, E_INVALIDARG);
        return;
    }

    snapshot = *args;
    const UINT normalized_slot = snapshot.Slot == UINT_MAX ? 0u : snapshot.Slot;

    if (normalized_slot != 0 || snapshot.CommandListFlags != D3D12DDI_COMMAND_LIST_FLAG_NONE) {
        finish_list_notification(&lease, list, cookie, E_INVALIDARG);
        return;
    }

    status = ql_dx12_native_cookie_for(snapshot.hDrvCommandAllocator.pDrvPrivate,
        QLDX12_NATIVE_KIND_ALLOCATOR, &allocator_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_command_list_reset((uintptr_t)list.pDrvPrivate, cookie,
            (uintptr_t)snapshot.hDrvCommandAllocator.pDrvPrivate, allocator_cookie,
            normalized_slot, snapshot.ID);
    }

    /* A failed reset is transactional: it must not poison the old recording. */
    finish_list_notification(&lease, list, cookie, status);
}

static HRESULT APIENTRY query_recording(D3D12DDI_HCOMMANDLIST list, UINT bytes,
    QLDX12_NC_RECORDING_INFO *output)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_RECORDING_INFO snapshot;
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return status;
    }

    if (bytes != sizeof(snapshot) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(snapshot))) {
        status = E_INVALIDARG;
    } else {
        status = ql_dx12_native_command_recording((uintptr_t)list.pDrvPrivate, cookie,
            sizeof(snapshot), &snapshot);

        if (SUCCEEDED(status)) {
            memcpy(output, &snapshot, sizeof(snapshot));
        }
    }

    ql_dx12_native_callback_end(&lease);
    return status;
}

HRESULT ql_dx12_native_command_reset_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_COMMAND_RESET_FUNCTIONS *output)
{
    QLDX12_NATIVE_COMMAND_RESET_FUNCTIONS functions;

    if (version != QLDX12_NATIVE_COMMAND_RESET_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NATIVE_COMMAND_RESET_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.ResetCommandList = reset_command_list;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static SIZE_T APIENTRY direct_queue_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    return queue_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D);
}
static HRESULT APIENTRY direct_queue_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    return queue_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D);
}
static SIZE_T APIENTRY direct_list_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D, DIRECT_RECORDING_STATE);
}
static HRESULT APIENTRY direct_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D, DIRECT_RECORDING_STATE);
}

static void APIENTRY direct_topology(D3D12DDI_HCOMMANDLIST list, D3D12DDI_PRIMITIVE_TOPOLOGY topology)
{
    BUNDLE_FORWARD(list,pfnIaSetTopology,list,topology);
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = ql_dx12_native_direct_set_topology((uintptr_t)list.pDrvPrivate, cookie, topology);
    finish_list_notification(&lease, list, cookie, status);
}

static void APIENTRY direct_viewports(D3D12DDI_HCOMMANDLIST list, UINT count,
    const D3D12DDI_VIEWPORT *viewports)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_DIRECT_STATE state = {0};
    D3D12DDI_VIEWPORT snapshot;
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = E_INVALIDARG;

    if (count == 1 && viewports) {
        snapshot = viewports[0];
        state.viewport_x = snapshot.TopLeftX;
        state.viewport_y = snapshot.TopLeftY;
        state.viewport_width = snapshot.Width;
        state.viewport_height = snapshot.Height;
        state.min_depth = snapshot.MinDepth;
        state.max_depth = snapshot.MaxDepth;
        status = ql_dx12_native_direct_set_viewport((uintptr_t)list.pDrvPrivate, cookie, &state);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}

static void APIENTRY direct_scissors(D3D12DDI_HCOMMANDLIST list, UINT count,
    const D3D12DDI_RECT *rectangles)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_DIRECT_STATE state = {0};
    D3D12DDI_RECT snapshot;
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    status = E_INVALIDARG;

    if (count == 1 && rectangles) {
        snapshot = rectangles[0];
        state.scissor_left = snapshot.left;
        state.scissor_top = snapshot.top;
        state.scissor_right = snapshot.right;
        state.scissor_bottom = snapshot.bottom;
        status = ql_dx12_native_direct_set_scissor((uintptr_t)list.pDrvPrivate, cookie, &state);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_raster_array(uintptr_t,UINT64,UINT,UINT,const QLDX12_NC_DIRECT_STATE*);
static void APIENTRY r0_viewports(D3D12DDI_HCOMMANDLIST list,UINT count,const D3D12DDI_VIEWPORT *viewports){
 QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie;HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
 QLDX12_NC_DIRECT_STATE states[16]={{0}};
 if(count>16 || (count&&!viewports))status=E_INVALIDARG;else{for(UINT i=0;i<count;++i){D3D12DDI_VIEWPORT v=viewports[i];states[i].viewport_x=v.TopLeftX;states[i].viewport_y=v.TopLeftY;states[i].viewport_width=v.Width;states[i].viewport_height=v.Height;states[i].min_depth=v.MinDepth;states[i].max_depth=v.MaxDepth;}status=ql_dx12_native_raster_array((uintptr_t)list.pDrvPrivate,cookie,0,count,states);}
 if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY r0_scissors(D3D12DDI_HCOMMANDLIST list,UINT count,const D3D12DDI_RECT *rectangles){
 QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie;HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
 QLDX12_NC_DIRECT_STATE states[16]={{0}};
 if(count>16 || (count&&!rectangles))status=E_INVALIDARG;else{for(UINT i=0;i<count;++i){D3D12DDI_RECT v=rectangles[i];states[i].scissor_left=v.left;states[i].scissor_top=v.top;states[i].scissor_right=v.right;states[i].scissor_bottom=v.bottom;}status=ql_dx12_native_raster_array((uintptr_t)list.pDrvPrivate,cookie,1,count,states);}
 if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);
}

HRESULT ql_dx12_native_direct_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_DIRECT_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_DIRECT_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_DIRECT_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NC_DIRECT_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = direct_queue_size;
    functions.CreateCommandQueue = direct_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = direct_list_size;
    functions.CreateCommandList = direct_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.SetPipelineState = set_graphics_pipeline;
    functions.SetGraphicsRootSignature = set_graphics_root;
    functions.IaSetTopology = direct_topology;
    functions.RsSetViewports = direct_viewports;
    functions.RsSetScissorRects = direct_scissors;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.ResetCommandList = reset_command_list;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static SIZE_T APIENTRY render_target_list_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D, DIRECT_RECORDING_RENDER_TARGET);
}

static HRESULT APIENTRY render_target_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D, DIRECT_RECORDING_RENDER_TARGET);
}

uint32_t ql_dx12_native_depth_binding_allowed(uintptr_t list, uint64_t cookie);
HRESULT ql_dx12_native_render_targets_bind(uintptr_t list, uint64_t cookie, uintptr_t color, uintptr_t depth);
static void APIENTRY om_set_render_targets(D3D12DDI_HCOMMANDLIST list, UINT count,
    const D3D12DDI_CPU_DESCRIPTOR_HANDLE *targets, BOOL single_range,
    const D3D12DDI_CPU_DESCRIPTOR_HANDLE *depth_stencil)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    D3D12DDI_CPU_DESCRIPTOR_HANDLE target;
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    /* A single descriptor has identical range/array interpretation for either
     * BOOL value. No depth/stencil handle or unused array element is read. */
    (void)single_range;
    status = E_INVALIDARG;

    if (count == 1 && targets && (!depth_stencil || ql_dx12_native_depth_binding_allowed((uintptr_t)list.pDrvPrivate,cookie))) {
        target = targets[0];
        if (depth_stencil) {
            const D3D12DDI_CPU_DESCRIPTOR_HANDLE depth = *depth_stencil;
            status = ql_dx12_native_render_targets_bind((uintptr_t)list.pDrvPrivate,cookie,target.ptr,depth.ptr);
        } else status = ql_dx12_native_render_target_bind((uintptr_t)list.pDrvPrivate,cookie,target.ptr);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_mrt_bind(uintptr_t list,uint64_t cookie,uint32_t count,const uintptr_t *addresses,uint32_t single_range,uintptr_t depth);
static void APIENTRY public_om_set_render_targets(D3D12DDI_HCOMMANDLIST list,UINT count,
    const D3D12DDI_CPU_DESCRIPTOR_HANDLE *targets,BOOL single_range,
    const D3D12DDI_CPU_DESCRIPTOR_HANDLE *depth_stencil)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;uintptr_t addresses[8]={0};
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    status=E_INVALIDARG;
    if(count<=8 && (single_range==FALSE || single_range==TRUE) && (!count || targets)) {
        for(UINT i=0;i<(single_range && count?1:count);++i)addresses[i]=targets[i].ptr;
        const uintptr_t depth=depth_stencil?depth_stencil->ptr:0;
        status=ql_dx12_native_mrt_bind((uintptr_t)list.pDrvPrivate,cookie,count,addresses,(uint32_t)single_range,depth);
    }
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

static void APIENTRY clear_render_target(D3D12DDI_HCOMMANDLIST list,
    D3D12DDI_CPU_DESCRIPTOR_HANDLE target, const FLOAT color[4], UINT rect_count,
    const D3D12DDI_RECT *rectangles)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_CLEAR_COLOR snapshot;
    QLDX12_NC_CLEAR_RECT rects[QLDX12_NC_CLEAR_RECT_LIMIT] = {{0}};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }

    /* The internal payload holds a small fixed rectangle block. Public R0
     * recordings append as many ordered blocks as the caller actually supplies;
     * the frozen private bundle retains its original finite subset. */
    uintptr_t runtime=0;
    const BOOL public_recording=ql_dx12_native_list_runtime_error((uintptr_t)list.pDrvPrivate,cookie,&runtime)!=0;
    status = E_INVALIDARG;
    if (color && (public_recording || rect_count<=QLDX12_NC_CLEAR_RECT_LIMIT) && (!rect_count || rectangles)) {
        snapshot.red=color[0];snapshot.green=color[1];snapshot.blue=color[2];snapshot.alpha=color[3];
        UINT offset=0;
        do {
            const UINT count=rect_count-offset>QLDX12_NC_CLEAR_RECT_LIMIT?QLDX12_NC_CLEAR_RECT_LIMIT:rect_count-offset;
            for(UINT i=0;i<count;++i){const D3D12DDI_RECT *r=&rectangles[offset+i];rects[i]=(QLDX12_NC_CLEAR_RECT){r->left,r->top,r->right,r->bottom};}
            status=ql_dx12_native_render_target_clear((uintptr_t)list.pDrvPrivate,cookie,target.ptr,&snapshot,count,rects);
            offset+=count;
        }while(SUCCEEDED(status)&&offset<rect_count);
    }

    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }

    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_render_target_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_RENDER_TARGET_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_RENDER_TARGET_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_RENDER_TARGET_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = version;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = direct_queue_size;
    functions.CreateCommandQueue = direct_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = render_target_list_size;
    functions.CreateCommandList = render_target_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.OmSetRenderTargets = om_set_render_targets;
    functions.ClearRenderTargetView = clear_render_target;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.ResetCommandList = reset_command_list;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static HRESULT APIENTRY image_transition_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D,
        DIRECT_RECORDING_IMAGE_TRANSITION);
}

HRESULT ql_dx12_native_buffer_transition_record(uintptr_t list, uint64_t cookie,
    uintptr_t resource, uint64_t resource_cookie, UINT subresource, UINT before, UINT after);
HRESULT ql_dx12_native_resolve_transition_record(uintptr_t list, uint64_t cookie,
    uintptr_t resource, uint64_t resource_cookie, UINT subresource, UINT before, UINT after);
HRESULT ql_dx12_native_color_resolve_record_typed(uintptr_t list, uint64_t cookie,
    uintptr_t source, uint64_t source_cookie, uintptr_t destination, uint64_t destination_cookie,
    UINT source_layer, UINT destination_layer, UINT format);
_Static_assert(D3D12DDI_RESOURCE_STATE_RESOLVE_DEST == 0x1000 &&
    D3D12DDI_RESOURCE_STATE_RESOLVE_SOURCE == 0x2000, "genuine R0 resolve states");

UINT ql_dx12_native_is_image_resource(uintptr_t,uint64_t);
_Static_assert(QLDX12_NI_IMAGE_STATE_DEPTH_READ==D3D12DDI_RESOURCE_STATE_DEPTH_READ,"native depth-read state");
HRESULT ql_dx12_native_sampled_image_transition_record(uintptr_t,uint64_t,uintptr_t,uint64_t,UINT,UINT,UINT);
HRESULT ql_dx12_native_uav_barrier_record(uintptr_t,uint64_t,uintptr_t,uint64_t);
HRESULT ql_dx12_native_aliasing_barrier_record(uintptr_t,uint64_t,uintptr_t,uint64_t,uintptr_t,uint64_t);
HRESULT ql_dx12_native_transition_barrier_record(uintptr_t,uint64_t,uintptr_t,uint64_t,UINT,UINT,UINT,UINT);
static void APIENTRY image_resource_barrier(D3D12DDI_HCOMMANDLIST list, UINT count,
    const D3D12DDIARG_RESOURCE_BARRIER_0003 *barriers)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    D3D12DDIARG_RESOURCE_BARRIER_0003 barrier;
    uint64_t cookie, resource_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }
    status = E_INVALIDARG;

    /* Count is validated before array access. Never inspect inactive union arms
     * or retain a caller pointer after the genuine callback. */
    if (count == 1 && barriers) {
        barrier = barriers[0];

        if(barrier.Type==D3D12DDI_RESOURCE_BARRIER_TYPE_UAV && barrier.Flags==D3D12DDI_RESOURCE_BARRIER_FLAG_NONE){
            resource_cookie=0;status=S_OK;
            if(barrier.UAV.hResource.pDrvPrivate)status=ql_dx12_native_cookie_for(barrier.UAV.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&resource_cookie);
            if(SUCCEEDED(status))status=ql_dx12_native_uav_barrier_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)barrier.UAV.hResource.pDrvPrivate,resource_cookie);
        } else if (barrier.Type == D3D12DDI_RESOURCE_BARRIER_TYPE_TRANSITION &&
            barrier.Flags == D3D12DDI_RESOURCE_BARRIER_FLAG_NONE) {
            status = ql_dx12_native_cookie_for(barrier.Transition.hResource.pDrvPrivate,
                QLDX12_NATIVE_KIND_RESOURCE, &resource_cookie);

            if (SUCCEEDED(status)) {
                if(ql_dx12_native_is_image_resource((uintptr_t)barrier.Transition.hResource.pDrvPrivate,resource_cookie)) {
                    const UINT states=barrier.Transition.StateBefore|barrier.Transition.StateAfter;
                    if(states&(D3D12DDI_RESOURCE_STATE_RESOLVE_SOURCE|D3D12DDI_RESOURCE_STATE_RESOLVE_DEST))
                        status=ql_dx12_native_resolve_transition_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)barrier.Transition.hResource.pDrvPrivate,resource_cookie,barrier.Transition.Subresource,barrier.Transition.StateBefore,barrier.Transition.StateAfter);
                    else if(states&(D3D12DDI_RESOURCE_STATE_COPY_SOURCE|D3D12DDI_RESOURCE_STATE_COPY_DEST))
                        status=ql_dx12_native_image_transition_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)barrier.Transition.hResource.pDrvPrivate,resource_cookie,barrier.Transition.Subresource,barrier.Transition.StateBefore,barrier.Transition.StateAfter);
                    else status=ql_dx12_native_sampled_image_transition_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)barrier.Transition.hResource.pDrvPrivate,resource_cookie,barrier.Transition.Subresource,barrier.Transition.StateBefore,barrier.Transition.StateAfter);
                } else if ((barrier.Transition.StateBefore == 0 || barrier.Transition.StateBefore == D3D12DDI_RESOURCE_STATE_COPY_SOURCE ||
                    barrier.Transition.StateBefore == D3D12DDI_RESOURCE_STATE_COPY_DEST ||
                    barrier.Transition.StateBefore == D3D12DDI_RESOURCE_STATE_UNORDERED_ACCESS ||
                    (barrier.Transition.StateBefore>0 && !(barrier.Transition.StateBefore&~(D3D12DDI_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER|D3D12DDI_RESOURCE_STATE_INDEX_BUFFER|D3D12DDI_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE|D3D12DDI_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12DDI_RESOURCE_STATE_COPY_SOURCE|D3D12DDI_RESOURCE_STATE_INDIRECT_ARGUMENT)))) &&
                    (barrier.Transition.StateAfter == 0 || barrier.Transition.StateAfter == D3D12DDI_RESOURCE_STATE_COPY_SOURCE ||
                    barrier.Transition.StateAfter == D3D12DDI_RESOURCE_STATE_COPY_DEST ||
                    barrier.Transition.StateAfter == D3D12DDI_RESOURCE_STATE_UNORDERED_ACCESS ||
                    (barrier.Transition.StateAfter>0 && !(barrier.Transition.StateAfter&~(D3D12DDI_RESOURCE_STATE_VERTEX_AND_CONSTANT_BUFFER|D3D12DDI_RESOURCE_STATE_INDEX_BUFFER|D3D12DDI_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE|D3D12DDI_RESOURCE_STATE_PIXEL_SHADER_RESOURCE|D3D12DDI_RESOURCE_STATE_COPY_SOURCE|D3D12DDI_RESOURCE_STATE_INDIRECT_ARGUMENT))))) {
                    status = ql_dx12_native_buffer_transition_record((uintptr_t)list.pDrvPrivate, cookie,
                        (uintptr_t)barrier.Transition.hResource.pDrvPrivate, resource_cookie,
                        barrier.Transition.Subresource, barrier.Transition.StateBefore, barrier.Transition.StateAfter);
                } else if ((barrier.Transition.StateBefore | barrier.Transition.StateAfter) &
                    (D3D12DDI_RESOURCE_STATE_RESOLVE_SOURCE | D3D12DDI_RESOURCE_STATE_RESOLVE_DEST)) {
                    status = ql_dx12_native_resolve_transition_record((uintptr_t)list.pDrvPrivate, cookie,
                        (uintptr_t)barrier.Transition.hResource.pDrvPrivate, resource_cookie,
                        barrier.Transition.Subresource, barrier.Transition.StateBefore, barrier.Transition.StateAfter);
                } else {
                    status = ql_dx12_native_image_transition_record((uintptr_t)list.pDrvPrivate, cookie,
                        (uintptr_t)barrier.Transition.hResource.pDrvPrivate, resource_cookie,
                        barrier.Transition.Subresource, barrier.Transition.StateBefore, barrier.Transition.StateAfter);
                }
            }
        }
    }
    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }
    finish_list_notification(&lease, list, cookie, status);
}

/* The original public DDI consumes an ordered barrier array. Private version1
 * bundles keep their singular transaction protocol. No caller array survives. */
static void APIENTRY genuine_resource_barriers(D3D12DDI_HCOMMANDLIST list,UINT count,const D3D12DDIARG_RESOURCE_BARRIER_0003 *barriers)
{
    if(!count){QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(SUCCEEDED(status))finish_list_notification(&lease,list,cookie,S_OK);return;}
    if(!barriers){image_resource_barrier(list,1,NULL);return;}
    for(UINT i=0;i<count;++i) {
        D3D12DDIARG_RESOURCE_BARRIER_0003 barrier=barriers[i];
        if(barrier.Type==D3D12DDI_RESOURCE_BARRIER_TYPE_ALIASING && barrier.Flags==D3D12DDI_RESOURCE_BARRIER_FLAG_NONE) {
            QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie,before_cookie=0,after_cookie=0;
            HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
            if(FAILED(status))continue;
            if(barrier.Aliasing.hResourceBefore.pDrvPrivate)status=ql_dx12_native_cookie_for(barrier.Aliasing.hResourceBefore.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&before_cookie);
            if(SUCCEEDED(status) && barrier.Aliasing.hResourceAfter.pDrvPrivate)status=ql_dx12_native_cookie_for(barrier.Aliasing.hResourceAfter.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&after_cookie);
            if(SUCCEEDED(status))status=ql_dx12_native_aliasing_barrier_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)barrier.Aliasing.hResourceBefore.pDrvPrivate,before_cookie,(uintptr_t)barrier.Aliasing.hResourceAfter.pDrvPrivate,after_cookie);
            if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
            finish_list_notification(&lease,list,cookie,status);continue;
        }
        if(barrier.Type==D3D12DDI_RESOURCE_BARRIER_TYPE_TRANSITION) {
            QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie,resource_cookie=0;
            HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
            if(FAILED(status))continue;
            status=ql_dx12_native_cookie_for(barrier.Transition.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&resource_cookie);
            if(SUCCEEDED(status))status=ql_dx12_native_transition_barrier_record((uintptr_t)list.pDrvPrivate,cookie,
                (uintptr_t)barrier.Transition.hResource.pDrvPrivate,resource_cookie,
                barrier.Transition.Subresource,barrier.Transition.StateBefore,barrier.Transition.StateAfter,(UINT)barrier.Flags);
            if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
            finish_list_notification(&lease,list,cookie,status);continue;
        }
        image_resource_barrier(list,1,&barrier);
    }
}

HRESULT ql_dx12_native_image_transition_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_IMAGE_TRANSITION_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_IMAGE_TRANSITION_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_IMAGE_TRANSITION_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }
    memset(&functions, 0, sizeof(functions));
    functions.version = version;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = direct_queue_size;
    functions.CreateCommandQueue = direct_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = direct_list_size;
    functions.CreateCommandList = image_transition_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.ResourceBarrier = image_resource_barrier;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.ResetCommandList = reset_command_list;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static HRESULT APIENTRY image_readback_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D,
        DIRECT_RECORDING_IMAGE_READBACK);
}

static void APIENTRY image_copy_texture(D3D12DDI_HCOMMANDLIST list,
    const D3D12DDIARG_BUFFER_PLACEMENT *destination,
    D3D12DDIARG_PLACED_RESOURCE destination_layout, UINT x, UINT y, UINT z,
    const D3D12DDIARG_BUFFER_PLACEMENT *source,
    D3D12DDIARG_PLACED_RESOURCE source_layout, const D3D12DDI_BOX *source_box)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_IMAGE_READBACK_FOOTPRINT footprint = {0};
    D3D12DDIARG_BUFFER_PLACEMENT source_snapshot, destination_snapshot;
    D3D12DDIARG_PHYSICAL_SUBRESOURCE_PITCHED_LAYOUT physical;
    uint64_t cookie, source_cookie, destination_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }
    status = E_INVALIDARG;

    /* Validate active ABI arms before reading caller structures. Source layout
     * SELECT_SUBRESOURCE uses the UMD offset as subresource index; its pLayout
     * is unused and never dereferenced. No caller layout pointer survives. */
    if (destination && source && !source_box &&
        source_layout.Layout == D3D12DDI_RL_SELECT_SUBRESOURCE &&
        destination_layout.Layout == D3D12DDI_RL_PLACED_PHYSICAL_SUBRESOURCE_PITCHED &&
        destination_layout.pLayout) {
        source_snapshot = *source;
        destination_snapshot = *destination;
        physical = *(const D3D12DDIARG_PHYSICAL_SUBRESOURCE_PITCHED_LAYOUT *)destination_layout.pLayout;
        footprint.offset = destination_snapshot.BaseAddress.UMD.Offset;
        footprint.source_subresource = source_snapshot.BaseAddress.UMD.Offset;
        footprint.row_pitch = physical.Pitch;
        footprint.slice_pitch = physical.SlicePitch;
        footprint.width = physical.PhysicalWidth;
        footprint.height = physical.PhysicalHeight;
        footprint.depth = physical.PhysicalDepth;
        footprint.format = (uint32_t)physical.Format;
        footprint.destination_x = x;
        footprint.destination_y = y;
        footprint.destination_z = z;
        status = ql_dx12_native_cookie_for(source_snapshot.BaseAddress.UMD.hResource.pDrvPrivate,
            QLDX12_NATIVE_KIND_RESOURCE, &source_cookie);

        if (SUCCEEDED(status)) {
            status = ql_dx12_native_cookie_for(destination_snapshot.BaseAddress.UMD.hResource.pDrvPrivate,
                QLDX12_NATIVE_KIND_RESOURCE, &destination_cookie);
        }
        if (SUCCEEDED(status)) {
            status = ql_dx12_native_image_readback_record((uintptr_t)list.pDrvPrivate, cookie,
                (uintptr_t)source_snapshot.BaseAddress.UMD.hResource.pDrvPrivate, source_cookie,
                (uintptr_t)destination_snapshot.BaseAddress.UMD.hResource.pDrvPrivate, destination_cookie,
                &footprint);
        }
    }
    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }
    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_image_readback_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_IMAGE_READBACK_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_IMAGE_READBACK_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_IMAGE_READBACK_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }
    memset(&functions, 0, sizeof(functions));
    functions.version = version;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = direct_queue_size;
    functions.CreateCommandQueue = direct_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = direct_list_size;
    functions.CreateCommandList = image_readback_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.ResourceBarrier = image_resource_barrier;
    functions.CopyTextureRegion = image_copy_texture;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.ResetCommandList = reset_command_list;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

static SIZE_T APIENTRY draw_list_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_size_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D, DIRECT_RECORDING_DRAW);
}

static HRESULT APIENTRY draw_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D, DIRECT_RECORDING_DRAW);
}

static void APIENTRY draw_instanced(D3D12DDI_HCOMMANDLIST list, UINT vertices,
    UINT instances, UINT first_vertex, UINT first_instance)
{
    BUNDLE_FORWARD(list,pfnDrawInstanced,list,vertices,instances,first_vertex,first_instance);
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }
    status = ql_dx12_native_draw_record((uintptr_t)list.pDrvPrivate, cookie,
        vertices, instances, first_vertex, first_instance);
    finish_list_notification(&lease, list, cookie, status);
}

static void APIENTRY set_index_buffer(D3D12DDI_HCOMMANDLIST list,const D3D12DDI_INDEX_BUFFER_VIEW *description)
{
    BUNDLE_FORWARD(list,pfnIASetIndexBuffer,list,description);
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    D3D12DDI_INDEX_BUFFER_VIEW snapshot={0};if(description)snapshot=*description;
    status=ql_dx12_native_direct_set_index_buffer((uintptr_t)list.pDrvPrivate,cookie,snapshot.BufferLocation,snapshot.SizeInBytes,snapshot.Format,description?0:1);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY draw_indexed(D3D12DDI_HCOMMANDLIST list,UINT count,UINT instances,UINT first_index,INT base_vertex,UINT first_instance)
{
    BUNDLE_FORWARD(list,pfnDrawIndexedInstanced,list,count,instances,first_index,base_vertex,first_instance);
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    status=ql_dx12_native_draw_indexed_record((uintptr_t)list.pDrvPrivate,cookie,count,instances,first_index,base_vertex,first_instance);
    finish_list_notification(&lease,list,cookie,status);
}
HRESULT ql_dx12_native_draw_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_DRAW_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_DRAW_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_DRAW_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NC_DRAW_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = direct_queue_size;
    functions.CreateCommandQueue = direct_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = draw_list_size;
    functions.CreateCommandList = draw_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.SetPipelineState = set_graphics_pipeline;
    functions.SetGraphicsRootSignature = set_graphics_root;
    functions.IaSetTopology = direct_topology;
    functions.RsSetViewports = direct_viewports;
    functions.RsSetScissorRects = direct_scissors;
    functions.OmSetRenderTargets = om_set_render_targets;
    functions.DrawInstanced = draw_instanced;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.ResetCommandList = reset_command_list;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}


static HRESULT APIENTRY image_upload_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    return list_create_kind(device, args, D3D12DDI_COMMAND_QUEUE_FLAG_3D,
        DIRECT_RECORDING_IMAGE_UPLOAD);
}

static void APIENTRY image_upload_texture(D3D12DDI_HCOMMANDLIST list,
    const D3D12DDIARG_BUFFER_PLACEMENT *destination,
    D3D12DDIARG_PLACED_RESOURCE destination_layout, UINT x, UINT y, UINT z,
    const D3D12DDIARG_BUFFER_PLACEMENT *source,
    D3D12DDIARG_PLACED_RESOURCE source_layout, const D3D12DDI_BOX *source_box)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT footprint = {0};
    D3D12DDIARG_BUFFER_PLACEMENT source_snapshot, destination_snapshot;
    D3D12DDIARG_PHYSICAL_SUBRESOURCE_PITCHED_LAYOUT physical;
    uint64_t cookie, source_cookie, destination_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);

    if (FAILED(status)) {
        return;
    }
    status = E_INVALIDARG;

    /* Snapshot only active arms: destination SELECT_SUBRESOURCE consumes its
     * UMD offset as an index and never dereferences its unused layout pointer.
     * Source physical footprint and placements are borrowed for this call only. */
    if (destination && source && !source_box &&
        destination_layout.Layout == D3D12DDI_RL_SELECT_SUBRESOURCE &&
        source_layout.Layout == D3D12DDI_RL_PLACED_PHYSICAL_SUBRESOURCE_PITCHED &&
        source_layout.pLayout) {
        source_snapshot = *source;
        destination_snapshot = *destination;
        physical = *(const D3D12DDIARG_PHYSICAL_SUBRESOURCE_PITCHED_LAYOUT *)source_layout.pLayout;
        footprint.offset = source_snapshot.BaseAddress.UMD.Offset;
        footprint.destination_subresource = destination_snapshot.BaseAddress.UMD.Offset;
        footprint.row_pitch = physical.Pitch;
        footprint.slice_pitch = physical.SlicePitch;
        footprint.width = physical.PhysicalWidth;
        footprint.height = physical.PhysicalHeight;
        footprint.depth = physical.PhysicalDepth;
        footprint.format = (uint32_t)physical.Format;
        footprint.destination_x = x;
        footprint.destination_y = y;
        footprint.destination_z = z;
        status = ql_dx12_native_cookie_for(source_snapshot.BaseAddress.UMD.hResource.pDrvPrivate,
            QLDX12_NATIVE_KIND_RESOURCE, &source_cookie);

        if (SUCCEEDED(status)) {
            status = ql_dx12_native_cookie_for(destination_snapshot.BaseAddress.UMD.hResource.pDrvPrivate,
                QLDX12_NATIVE_KIND_RESOURCE, &destination_cookie);
        }
        if (SUCCEEDED(status)) {
            status = ql_dx12_native_image_upload_record((uintptr_t)list.pDrvPrivate, cookie,
                (uintptr_t)source_snapshot.BaseAddress.UMD.hResource.pDrvPrivate, source_cookie,
                (uintptr_t)destination_snapshot.BaseAddress.UMD.hResource.pDrvPrivate, destination_cookie,
                &footprint);
        }
    }
    if (FAILED(status)) {
        ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    }
    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_image_upload_command_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_IMAGE_UPLOAD_COMMAND_FUNCTIONS *output)
{
    QLDX12_NATIVE_IMAGE_UPLOAD_COMMAND_FUNCTIONS functions;

    if (version != QLDX12_NC_IMAGE_UPLOAD_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }
    memset(&functions, 0, sizeof(functions));
    functions.version = version;
    functions.bytes = sizeof(functions);
    functions.CalcPrivateCommandQueueSize = direct_queue_size;
    functions.CreateCommandQueue = direct_queue_create;
    functions.DestroyCommandQueue = queue_destroy;
    functions.CalcPrivateCommandListSize = direct_list_size;
    functions.CreateCommandList = image_upload_list_create;
    functions.DestroyCommandList = list_destroy;
    functions.ResourceBarrier = image_resource_barrier;
    functions.CopyTextureRegion = image_upload_texture;
    functions.CloseCommandList = list_close;
    functions.ExecuteCommandLists = execute;
    functions.ResetCommandList = reset_command_list;
    functions.PollCompletion = poll;
    functions.Drain = drain;
    functions.RetireCommandQueue = queue_retire;
    functions.RetireCommandList = list_retire;
    functions.QueryRecording = query_recording;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}



static SIZE_T APIENTRY r0_queue_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    D3D12DDI_COMMAND_QUEUE_FLAGS norm = args ? normalize_r0_queue_flags(args->QueueFlags) : 0;
    return norm ? queue_size_kind(device, args, norm) : 0;
}

static HRESULT APIENTRY r0_queue_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATECOMMANDQUEUE_0001 *args)
{
    D3D12DDI_COMMAND_QUEUE_FLAGS norm = args ? normalize_r0_queue_flags(args->QueueFlags) : 0;
    return norm ? queue_create_impl(device, args, norm, TRUE) : E_INVALIDARG;
}

static SIZE_T APIENTRY r0_list_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    D3D12DDI_COMMAND_QUEUE_FLAGS norm = args ? normalize_r0_queue_flags(args->QueueFlags) : 0;
    return norm
        ? list_size_kind(device,args,norm,args->Type==D3D12DDI_COMMAND_LIST_TYPE_BUNDLE?DIRECT_RECORDING_BUNDLE:DIRECT_RECORDING_DRAW) : 0;
}

static HRESULT APIENTRY r0_list_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_COMMAND_LIST_0001 *args)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uintptr_t callback, error_callback, table;
    uint64_t cookie;
    HRESULT status;
    D3D12DDI_COMMAND_QUEUE_FLAGS norm = args ? normalize_r0_queue_flags(args->QueueFlags) : 0;

    if (!norm) {
        return E_INVALIDARG;
    }
    status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &cookie);
    if (SUCCEEDED(status)) {
        status = ql_dx12_native_command_table_begin((uintptr_t)device.pDrvPrivate, cookie,
            &callback, &error_callback, &table, &lease);
    }
    if (FAILED(status)) {
        return status;
    }

    const D3D12DDI_HRTCOMMANDLIST runtime_list = args->hRTCommandList;

    status = list_create_with_runtime(device,args,norm,args->Type==D3D12DDI_COMMAND_LIST_TYPE_BUNDLE?DIRECT_RECORDING_BUNDLE:DIRECT_RECORDING_DRAW,error_callback);
    if (SUCCEEDED(status)) {
        D3D12DDI_HRTTABLE runtime_table = {(void *)table};

        ((PFND3D12DDI_SETCOMMANDLISTDDITABLE_CB)callback)(runtime_list, runtime_table);
    }
    ql_dx12_native_callback_end(&lease);
    return status;
}

static void APIENTRY r0_set_pipeline(D3D12DDI_HCOMMANDLIST list, D3D12DDI_HPIPELINESTATE pipeline)
{
    BUNDLE_FORWARD(list,pfnSetPipelineState,list,pipeline);
    uint64_t cookie;

    if (SUCCEEDED(ql_dx12_native_cookie_for(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie))) {
        const UINT flags = ql_dx12_native_list_queue_flags((uintptr_t)list.pDrvPrivate, cookie);

        set_pipeline_kind(list, pipeline, flags == D3D12DDI_COMMAND_QUEUE_FLAG_3D);
    }
}

void ql_dx12_native_r0_core_commands(D3D12DDI_DEVICE_FUNCS_CORE_0003 *table)
{
    table->pfnCalcPrivateCommandQueueSize = r0_queue_size;
    table->pfnCreateCommandQueue = r0_queue_create;
    table->pfnDestroyCommandQueue = queue_destroy;
    table->pfnCalcPrivateCommandListSize = r0_list_size;
    table->pfnCreateCommandList = r0_list_create;
    table->pfnDestroyCommandList = list_destroy;
}

HRESULT ql_dx12_native_direct_set_blend_constants(uintptr_t list, uint64_t cookie,
    const QLDX12_NC_BLEND_CONSTANTS *constants);
static void APIENTRY set_blend_factor(D3D12DDI_HCOMMANDLIST list, const FLOAT factors[4])
{
    BUNDLE_FORWARD(list,pfnOmSetBlendFactor,list,factors);
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0}; uint64_t cookie;
    QLDX12_NC_BLEND_CONSTANTS snapshot = {0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000};
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    if (factors) CopyMemory(&snapshot, factors, sizeof(snapshot));
    status = ql_dx12_native_direct_set_blend_constants((uintptr_t)list.pDrvPrivate, cookie, &snapshot);
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_direct_set_stencil_reference(uintptr_t list,uint64_t cookie,uint32_t reference);
__declspec(dllexport) void APIENTRY QemuLightningInternalSetNativeStencilReference(D3D12DDI_HCOMMANDLIST list,UINT reference)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    status=ql_dx12_native_direct_set_stencil_reference((uintptr_t)list.pDrvPrivate,cookie,reference);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

__declspec(dllexport) void APIENTRY QemuLightningInternalClearNativeDepthStencilView(D3D12DDI_HCOMMANDLIST,
    D3D12DDI_CPU_DESCRIPTOR_HANDLE, UINT, FLOAT, UINT8, UINT, const D3D12DDI_RECT *);

HRESULT ql_dx12_native_image_region_record(uintptr_t,uint64_t,uintptr_t,uint64_t,uintptr_t,uint64_t,const QLDX12_NC_IMAGE_REGION_INPUT*);
HRESULT ql_dx12_native_texture_region_record(uintptr_t,uint64_t,uintptr_t,uint64_t,uintptr_t,uint64_t,const QLDX12_NC_TEXTURE_COPY_REGION*,uint32_t);
static void APIENTRY r0_copy_texture(D3D12DDI_HCOMMANDLIST list,
    const D3D12DDIARG_BUFFER_PLACEMENT *destination,D3D12DDIARG_PLACED_RESOURCE destination_layout,
    UINT x,UINT y,UINT z,const D3D12DDIARG_BUFFER_PLACEMENT *source,
    D3D12DDIARG_PLACED_RESOURCE source_layout,const D3D12DDI_BOX *source_box)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie,image_cookie,buffer_cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    status=E_INVALIDARG;
    if(destination&&source&&destination_layout.Layout==D3D12DDI_RL_SELECT_SUBRESOURCE&&source_layout.Layout==D3D12DDI_RL_SELECT_SUBRESOURCE){
        const D3D12DDIARG_BUFFER_PLACEMENT src=*source,dst=*destination;QLDX12_NC_IMAGE_REGION_INPUT region={0};region.physical_blocks=1;region.source_subresource=src.BaseAddress.UMD.Offset;region.destination_subresource=dst.BaseAddress.UMD.Offset;region.x=x;region.y=y;region.z=z;
        if(source_box){const D3D12DDI_BOX box=*source_box;region.box_present=1;region.left=box.Left;region.top=box.Top;region.front=box.Front;region.right=box.Right;region.bottom=box.Bottom;region.back=box.Back;}
        status=ql_dx12_native_cookie_for(src.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&image_cookie);if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(dst.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&buffer_cookie);
        if(SUCCEEDED(status))status=ql_dx12_native_image_region_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)src.BaseAddress.UMD.hResource.pDrvPrivate,image_cookie,(uintptr_t)dst.BaseAddress.UMD.hResource.pDrvPrivate,buffer_cookie,&region);
        if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);return;
    }
    const BOOL upload=destination_layout.Layout==D3D12DDI_RL_SELECT_SUBRESOURCE&&source_layout.Layout==D3D12DDI_RL_PLACED_PHYSICAL_SUBRESOURCE_PITCHED;
    const BOOL readback=source_layout.Layout==D3D12DDI_RL_SELECT_SUBRESOURCE&&destination_layout.Layout==D3D12DDI_RL_PLACED_PHYSICAL_SUBRESOURCE_PITCHED;
    const void *layout=upload?source_layout.pLayout:readback?destination_layout.pLayout:NULL;
    if(destination&&source&&layout){
        const D3D12DDIARG_BUFFER_PLACEMENT src=*source,dst=*destination;
        const D3D12DDIARG_BUFFER_PLACEMENT image=upload?dst:src,buffer=upload?src:dst;
        const D3D12DDIARG_PHYSICAL_SUBRESOURCE_PITCHED_LAYOUT physical=*(const D3D12DDIARG_PHYSICAL_SUBRESOURCE_PITCHED_LAYOUT*)layout;
        QLDX12_NC_TEXTURE_COPY_REGION region={0};region.physical_blocks=1;region.offset=buffer.BaseAddress.UMD.Offset;region.subresource=image.BaseAddress.UMD.Offset;region.row_pitch=physical.Pitch;region.slice_pitch=physical.SlicePitch;region.width=physical.PhysicalWidth;region.height=physical.PhysicalHeight;region.depth=physical.PhysicalDepth;region.format=physical.Format;region.x=x;region.y=y;region.z=z;
        if(source_box){const D3D12DDI_BOX box=*source_box;region.box_present=1;region.left=box.Left;region.top=box.Top;region.front=box.Front;region.right=box.Right;region.bottom=box.Bottom;region.back=box.Back;}
        status=ql_dx12_native_cookie_for(image.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&image_cookie);
        if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(buffer.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&buffer_cookie);
        if(SUCCEEDED(status))status=ql_dx12_native_texture_region_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)image.BaseAddress.UMD.hResource.pDrvPrivate,image_cookie,(uintptr_t)buffer.BaseAddress.UMD.hResource.pDrvPrivate,buffer_cookie,&region,upload);
    }
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

static void APIENTRY r0_resolve_subresource(D3D12DDI_HCOMMANDLIST list,
    D3D12DDI_HRESOURCE destination, UINT destination_layer,
    D3D12DDI_HRESOURCE source, UINT source_layer, DXGI_FORMAT format)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, source_cookie, destination_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    status = ql_dx12_native_cookie_for(source.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &source_cookie);
    if (SUCCEEDED(status)) status = ql_dx12_native_cookie_for(destination.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &destination_cookie);
    if (SUCCEEDED(status)) status = ql_dx12_native_color_resolve_record_typed((uintptr_t)list.pDrvPrivate,
        cookie, (uintptr_t)source.pDrvPrivate, source_cookie, (uintptr_t)destination.pDrvPrivate,
        destination_cookie, source_layer, destination_layer, format);
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_direct_set_vertex_buffers(uintptr_t list,uint64_t cookie,UINT start,UINT count,const QLDX12_NC_VERTEX_VIEW_INPUT *views);
HRESULT ql_dx12_native_direct_set_stream_output(uintptr_t,UINT64,UINT,UINT,const QLDX12_NC_STREAM_OUTPUT_VIEW*);
_Static_assert(sizeof(QLDX12_NC_STREAM_OUTPUT_VIEW)==sizeof(D3D12DDI_STREAM_OUTPUT_BUFFER_VIEW),"original SO view layout");
static void APIENTRY set_stream_output(D3D12DDI_HCOMMANDLIST list,UINT start,UINT count,const D3D12DDI_STREAM_OUTPUT_BUFFER_VIEW *views)
{
 QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie=0;
 HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
 status=ql_dx12_native_direct_set_stream_output((uintptr_t)list.pDrvPrivate,cookie,start,count,(const QLDX12_NC_STREAM_OUTPUT_VIEW*)views);
 if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
 finish_list_notification(&lease,list,cookie,status);
}
static void APIENTRY set_vertex_buffers(D3D12DDI_HCOMMANDLIST list,UINT start,UINT count,const D3D12DDI_VERTEX_BUFFER_VIEW *views)
{
    BUNDLE_FORWARD(list,pfnIASetVertexBuffers,list,start,count,views);
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};uint64_t cookie;QLDX12_NC_VERTEX_VIEW_INPUT snapshot[32];
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    if(start>32 || count>32-start)status=E_INVALIDARG;
    else {
        if(views)for(UINT i=0;i<count;++i)snapshot[i]=(QLDX12_NC_VERTEX_VIEW_INPUT){views[i].BufferLocation,views[i].SizeInBytes,views[i].StrideInBytes};
        status=ql_dx12_native_direct_set_vertex_buffers((uintptr_t)list.pDrvPrivate,cookie,start,count,views?snapshot:NULL);
    }
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

static void APIENTRY clear_root_arguments(D3D12DDI_HCOMMANDLIST list)
{
    BUNDLE_FORWARD(list,pfnClearRootArguments,list);
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    status = ql_dx12_native_clear_root_arguments((uintptr_t)list.pDrvPrivate, cookie);
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

HRESULT ql_dx12_native_clear_image_uav(uintptr_t,uint64_t,uint64_t,uintptr_t,uintptr_t,uint64_t,const UINT[4],UINT,UINT,const QLDX12_NC_CLEAR_RECT*);
HRESULT ql_dx12_native_clear_buffer_uav(uintptr_t list, uint64_t cookie, uint64_t gpu, uintptr_t cpu,
    uintptr_t resource, uint64_t resource_cookie, UINT value, UINT float_clear);
HRESULT ql_dx12_native_clear_buffer_uav_rectangles(uintptr_t,uint64_t,uint64_t,uintptr_t,uintptr_t,uint64_t,UINT,UINT,UINT,const QLDX12_NC_CLEAR_RECT*);
HRESULT ql_dx12_native_clear_buffer_uav_values(uintptr_t,uint64_t,uint64_t,uintptr_t,uintptr_t,uint64_t,const UINT[4],UINT,UINT,const QLDX12_NC_CLEAR_RECT*);
static void clear_buffer_uav(D3D12DDI_HCOMMANDLIST list, D3D12DDI_GPU_DESCRIPTOR_HANDLE gpu,
    D3D12DDI_CPU_DESCRIPTOR_HANDLE cpu, D3D12DDI_HRESOURCE resource, const void *values, UINT rectangles, const D3D12DDI_RECT *rects, BOOL floats)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, resource_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    status = values && (!rectangles || rects) ? S_OK : E_INVALIDARG;
    if (SUCCEEDED(status)) status = ql_dx12_native_cookie_for(resource.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &resource_cookie);
    if (SUCCEEDED(status)) {
        if(ql_dx12_native_is_image_resource((uintptr_t)resource.pDrvPrivate,resource_cookie)){
            UINT snapshot[4];memcpy(snapshot,values,sizeof(snapshot));
            if(!rectangles)status=ql_dx12_native_clear_image_uav((uintptr_t)list.pDrvPrivate,cookie,gpu.ptr,cpu.ptr,(uintptr_t)resource.pDrvPrivate,resource_cookie,snapshot,floats,0,NULL);
            else for(UINT at=0;at<rectangles && SUCCEEDED(status);){
                const UINT count=rectangles-at>QLDX12_NC_CLEAR_RECT_LIMIT?QLDX12_NC_CLEAR_RECT_LIMIT:rectangles-at;
                QLDX12_NC_CLEAR_RECT regions[QLDX12_NC_CLEAR_RECT_LIMIT];
                _Static_assert(sizeof(regions[0])==sizeof(rects[0]),"original UAV rectangle layout");
                memcpy(regions,rects+at,(SIZE_T)count*sizeof(regions[0]));
                status=ql_dx12_native_clear_image_uav((uintptr_t)list.pDrvPrivate,cookie,gpu.ptr,cpu.ptr,(uintptr_t)resource.pDrvPrivate,resource_cookie,snapshot,floats,count,regions);at+=count;
            }
        }else{
            UINT snapshot[4];memcpy(snapshot,values,sizeof(snapshot));
            _Static_assert(sizeof(QLDX12_NC_CLEAR_RECT)==sizeof(D3D12DDI_RECT),"original buffer UAV rectangle layout");
            status=ql_dx12_native_clear_buffer_uav_values((uintptr_t)list.pDrvPrivate,cookie,gpu.ptr,cpu.ptr,(uintptr_t)resource.pDrvPrivate,resource_cookie,snapshot,floats,rectangles,(const QLDX12_NC_CLEAR_RECT*)rects);
        }
    }
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

static void APIENTRY clear_uav_uint(D3D12DDI_HCOMMANDLIST list, D3D12DDI_GPU_DESCRIPTOR_HANDLE gpu,
    D3D12DDI_CPU_DESCRIPTOR_HANDLE cpu, D3D12DDI_HRESOURCE resource, const UINT values[4], UINT rectangles, const D3D12DDI_RECT *rects)
{
    clear_buffer_uav(list, gpu, cpu, resource, values, rectangles, rects, FALSE);
}

static void APIENTRY clear_uav_float(D3D12DDI_HCOMMANDLIST list, D3D12DDI_GPU_DESCRIPTOR_HANDLE gpu,
    D3D12DDI_CPU_DESCRIPTOR_HANDLE cpu, D3D12DDI_HRESOURCE resource, const FLOAT values[4], UINT rectangles, const D3D12DDI_RECT *rects)
{
    clear_buffer_uav(list, gpu, cpu, resource, values, rectangles, rects, TRUE);
}

/* Discard permits old contents to be dropped; it does not require a clear.
 * Current buffers/images already have valid initialized backing and metadata.
 * Keeping that backing unchanged is the conservative implementation of the hint. */
static void APIENTRY discard_resource(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HRESOURCE resource,const D3D12DDIARG_DISCARD_RESOURCE_0003 *region)
{
    (void)list;(void)resource;(void)region;
}

HRESULT ql_dx12_native_marker_record(uintptr_t,UINT64,UINT64);
static void APIENTRY r0_marker(D3D12DDI_HCOMMANDLIST list,UINT64 marker)
{
    BUNDLE_FORWARD(list,pfnSetMarker,list,marker);
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    status=ql_dx12_native_marker_record((uintptr_t)list.pDrvPrivate,cookie,marker);
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

static void APIENTRY r0_blit(D3D12DDI_HCOMMANDLIST list,const D3D12DDIARG_BLT *args)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie,source_cookie,destination_cookie;
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);if(FAILED(status))return;
    if(!args)status=E_INVALIDARG;
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(args->hSrcResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&source_cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(args->hDstResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&destination_cookie);
    if(SUCCEEDED(status)){
        const QLDX12_NC_IMAGE_BLIT_INPUT input={.source_subresource=args->SrcSubresource,.destination_subresource=args->DstSubresource,
            .source_left=args->SrcLeft,.source_top=args->SrcTop,.source_right=args->SrcRight,.source_bottom=args->SrcBottom,
            .destination_left=args->DstLeft,.destination_top=args->DstTop,.destination_right=args->DstRight,.destination_bottom=args->DstBottom,
            .flags=args->Flags.Value,.rotation=args->Rotate};
        status=ql_dx12_native_image_blit_record((uintptr_t)list.pDrvPrivate,cookie,(uintptr_t)args->hSrcResource.pDrvPrivate,source_cookie,(uintptr_t)args->hDstResource.pDrvPrivate,destination_cookie,&input);
    }
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);finish_list_notification(&lease,list,cookie,status);
}


HRESULT ql_dx12_native_primary_present(uintptr_t,UINT64,uintptr_t,UINT64,const QLDX12_NATIVE_PRESENT_INPUT*,QLDX12_NATIVE_PRESENT_OUTPUT*);
HRESULT ql_dx12_native_present_compose(uintptr_t,UINT64,const QLDX12_NATIVE_PRESENT_INPUT*);
void ql_dx12_native_fences_pump(void);
static void APIENTRY r0_present(D3D12DDI_HCOMMANDLIST list,D3D12DDI_HCOMMANDQUEUE queue,
    const D3D12DDIARG_PRESENT_0001 *args,D3D12DDI_PRESENT_0003 *output)
{
    UINT64 cookie,queue_cookie=0;QLDX12_NATIVE_CALLBACK_LEASE lease={0};
    HRESULT status=child(list.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_LIST,&cookie,&lease);
    if(FAILED(status))return;
    const BOOL compose=args && args->hDstResource.pDrvPrivate!=NULL;
    if(!args || !output || args->SurfacesToPresent==0 || !args->phSurfacesToPresent ||
        (args->DirtyRects && !args->pDirtyRects) ||
        (args->Flags.Blt && args->Flags.Flip) ||
        (compose && (args->Flags.Flip || !args->pPrivateDriverData ||
            args->PrivateDriverDataSize<sizeof(QLV_NATIVE_PRESENT_PACKET)))){
        status=E_INVALIDARG;
    }else{
        const D3D12DDI_ARG_PRESENTSURFACE surface=args->phSurfacesToPresent[0];
        QLDX12_NATIVE_PRESENT_INPUT input={.source=(uintptr_t)surface.hSurface.pDrvPrivate,
            .destination=(uintptr_t)args->hDstResource.pDrvPrivate,.source_subresource=surface.SubResourceIndex,
            .destination_subresource=compose?args->DstSubResourceIndex:0,.rect_count=args->DirtyRects,.rects=(uintptr_t)args->pDirtyRects};
        QLDX12_NATIVE_PRESENT_OUTPUT handoff={0};
        status=ql_dx12_native_cookie_for(queue.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_QUEUE,&queue_cookie);
        if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(surface.hSurface.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&input.source_cookie);
        for(UINT i=1;SUCCEEDED(status) && i<args->SurfacesToPresent;++i){
            UINT64 extra_cookie=0;
            status=ql_dx12_native_cookie_for(args->phSurfacesToPresent[i].hSurface.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&extra_cookie);
        }
        if(SUCCEEDED(status) && compose)status=ql_dx12_native_cookie_for(args->hDstResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&input.destination_cookie);
        // Record once: a busy queue handoff must never append the copy again.
        if(SUCCEEDED(status) && compose)status=ql_dx12_native_present_compose((uintptr_t)list.pDrvPrivate,cookie,&input);
        if(SUCCEEDED(status)){
            do{
                status=ql_dx12_native_primary_present((uintptr_t)list.pDrvPrivate,cookie,
                    (uintptr_t)queue.pDrvPrivate,queue_cookie,&input,&handoff);
                if(status==DXGI_ERROR_WAS_STILL_DRAWING){ql_dx12_native_fences_pump();Sleep(1);}
            }while(status==DXGI_ERROR_WAS_STILL_DRAWING);
        }
        if(status==S_OK){
            D3D12DDI_PRESENT_0003 result={0};result.hSrcAllocation=handoff.source_allocation;
            result.hDstAllocation=handoff.destination_allocation;result.hContext=(HANDLE)handoff.context;
            result.AddedGpuWork=handoff.added_work!=0;result.BackBufferMultiplicity=1;
            if(compose){
                CopyMemory(args->pPrivateDriverData,&handoff.packet,sizeof(handoff.packet));
            }else if(args->pPrivateDriverData && args->PrivateDriverDataSize){
                ZeroMemory(args->pPrivateDriverData,args->PrivateDriverDataSize);
            }
            *output=result;
        }
    }
    if(FAILED(status))ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate,cookie);
    finish_list_notification(&lease,list,cookie,status);
}

void ql_dx12_native_r0_recording(D3D12DDI_COMMAND_LIST_FUNCS_3D_0003 *table)
{
    table->pfnCloseCommandList = list_close;
    table->pfnResetCommandList = reset_command_list;
    table->pfnCopyBufferRegion = copy_buffer;
    table->pfnCopyTiles = copy_tiles;
    table->pfnSetMarker = r0_marker;
    table->pfnBlt = r0_blit;
    table->pfnPresent = r0_present;
    table->pfnResourceCopy = resource_copy;
    table->pfnDiscardResource = discard_resource;
    table->pfnResourceBarrier = genuine_resource_barriers;
    table->pfnCopyTextureRegion = r0_copy_texture;
    table->pfnResourceResolveSubresource = r0_resolve_subresource;
    table->pfnDispatch = dispatch;
    table->pfnSetPipelineState = r0_set_pipeline;
    table->pfnSetDescriptorHeaps=set_descriptor_heaps;
    table->pfnSetGraphicsRootDescriptorTable=graphics_root_table;
    table->pfnSetComputeRootDescriptorTable=compute_root_table;
    table->pfnClearRootArguments = clear_root_arguments;
    table->pfnClearUnorderedAccessViewUint = clear_uav_uint;
    table->pfnClearUnorderedAccessViewFloat = clear_uav_float;
    table->pfnSetComputeRootSignature = set_compute_root;
    table->pfnSetGraphicsRootSignature = set_graphics_root;
    table->pfnSetComputeRootConstantBufferView=compute_root_cbv;
    table->pfnSetGraphicsRootConstantBufferView=graphics_root_cbv;
    table->pfnSetGraphicsRootShaderResourceView=graphics_root_srv;
    table->pfnSetComputeRootShaderResourceView=compute_root_srv;
    table->pfnSetGraphicsRootUnorderedAccessView=graphics_root_uav;
    table->pfnSetComputeRootUnorderedAccessView=compute_root_uav;
    table->pfnSetComputeRoot32BitConstant=compute_root_value;
    table->pfnSetComputeRoot32BitConstants=compute_root_values;
    table->pfnSetGraphicsRoot32BitConstant=graphics_root_value;
    table->pfnSetGraphicsRoot32BitConstants=graphics_root_values;
    table->pfnIaSetTopology = direct_topology;
    table->pfnRsSetViewports = r0_viewports;
    table->pfnRsSetScissorRects = r0_scissors;
    table->pfnOMSetRenderTargets = public_om_set_render_targets;
    table->pfnClearRenderTargetView = clear_render_target;
    table->pfnClearDepthStencilView = QemuLightningInternalClearNativeDepthStencilView;
    table->pfnOmSetBlendFactor = set_blend_factor;
    table->pfnOmSetStencilRef = r0_stencil;
    table->pfnDrawInstanced = draw_instanced;
    table->pfnExecuteIndirect=execute_indirect;
    table->pfnExecuteBundle=execute_bundle;
    table->pfnSetPredication=set_predication;
    table->pfnBeginQuery=query_begin;table->pfnEndQuery=query_end;table->pfnResolveQueryData=query_resolve;
    table->pfnDrawIndexedInstanced=draw_indexed;
    table->pfnIASetIndexBuffer=set_index_buffer;
    table->pfnSOSetTargets=set_stream_output;
    table->pfnIASetVertexBuffers=set_vertex_buffers;
}

HRESULT ql_dx12_fence_queue_sparse_update(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t,UINT64,UINT,const QLDX12_NR_SPARSE_UPDATE*);
HRESULT ql_dx12_fence_queue_sparse_copy(uintptr_t,UINT64,uintptr_t,UINT64,UINT,uintptr_t,UINT64,UINT,UINT);
/* Flatten D3D regions against independently partitioned heap ranges. The
 * retained Rust owner captures these logical operations before returning. */
static HRESULT sparse_buffer_update(const QLDX12_NATIVE_CALLBACK_LEASE *lease,
    D3D12DDI_HCOMMANDQUEUE queue,UINT64 queue_cookie,D3D12DDI_HRESOURCE resource,UINT64 generation,
    UINT regions,const D3D12DDI_TILED_RESOURCE_COORDINATE *coordinates,const D3D12DDI_TILE_REGION_SIZE *sizes,
    D3D12DDI_HHEAP heap,UINT ranges,const D3D12DDI_TILE_RANGE_FLAGS *flags,const UINT *offsets,const UINT *counts)
{
    QLDX12_NR_EXTENT extent={0};
    HRESULT status=ql_dx12_native_resources_extent(lease->device,lease->cookie,(uintptr_t)resource.pDrvPrivate,generation,&extent);
    if(FAILED(status))return E_NOINTERFACE;
    if(!regions||!ranges||(regions>1&&!coordinates))return E_INVALIDARG;
    const UINT64 whole=(extent.resource_bytes+65535)/65536;
    if(!whole||whole>UINT_MAX)return E_INVALIDARG;
    UINT64 total=0,physical=0;BOOL uses_heap=FALSE;
    for(UINT i=0;i<regions;++i){
        const D3D12DDI_TILED_RESOURCE_COORDINATE c=coordinates?coordinates[i]:(D3D12DDI_TILED_RESOURCE_COORDINATE){0};
        if(c.Y||c.Z||c.Subresource)return E_INVALIDARG;
        UINT64 count=sizes?(sizes[i].UseBox?sizes[i].Width:sizes[i].NumTiles):coordinates?1:whole;
        if(sizes&&sizes[i].UseBox&&(sizes[i].Height!=1||sizes[i].Depth!=1))return E_INVALIDARG;
        if(!count||c.X>whole||count>whole-c.X)return E_INVALIDARG;
        total+=count;
    }
    for(UINT i=0;i<ranges;++i){
        const UINT flag=flags?(UINT)flags[i]:0;
        if(flag!=0&&flag!=1&&flag!=2&&flag!=4)return E_INVALIDARG;
        const UINT64 count=counts?counts[i]:ranges==1?total:1;
        if(!count)return E_INVALIDARG;physical+=count;
        uses_heap|=flag==0||flag==4;
    }
    if(total!=physical)return E_INVALIDARG;
    UINT64 heap_cookie=0;if(uses_heap){status=ql_dx12_native_cookie_for(heap.pDrvPrivate,QLDX12_NATIVE_KIND_HEAP,&heap_cookie);if(FAILED(status))return status;}
    const SIZE_T capacity=(SIZE_T)regions+(SIZE_T)ranges;
    if(capacity<regions||capacity>SIZE_MAX/sizeof(QLDX12_NR_SPARSE_UPDATE))return E_OUTOFMEMORY;
    QLDX12_NR_SPARSE_UPDATE *updates=HeapAlloc(GetProcessHeap(),0,capacity*sizeof(*updates));
    if(!updates)return E_OUTOFMEMORY;
    UINT region=0,range=0,used=0;UINT64 region_used=0,range_used=0;
    while(region<regions&&range<ranges){
        const UINT64 size=sizes?(sizes[region].UseBox?sizes[region].Width:sizes[region].NumTiles):coordinates?1:whole;
        const UINT64 range_size=counts?counts[range]:ranges==1?total:1;
        const UINT64 a=size-region_used,b=range_size-range_used,n=a<b?a:b;
        const UINT flag=flags?(UINT)flags[range]:0;
        QLDX12_NR_SPARSE_UPDATE u={0};u.tile=(coordinates?coordinates[region].X:0)+(UINT)region_used;u.count=(UINT)n;u.flags=flag;
        if(flag==0||flag==4)u.heap_tile=(offsets?offsets[range]:0)+(flag==0?range_used:0);
        updates[used++]=u;region_used+=n;range_used+=n;
        if(region_used==size){++region;region_used=0;}if(range_used==range_size){++range;range_used=0;}
    }
    status=ql_dx12_fence_queue_sparse_update((uintptr_t)queue.pDrvPrivate,queue_cookie,(uintptr_t)resource.pDrvPrivate,generation,
        uses_heap?(uintptr_t)heap.pDrvPrivate:0,heap_cookie,used,updates);
    HeapFree(GetProcessHeap(),0,updates);return status;
}

UINT ql_dx12_native_sparse_image_tiles(uintptr_t,UINT64,uintptr_t,UINT64);
HRESULT ql_dx12_native_sparse_image_tile_at(uintptr_t,UINT64,uintptr_t,UINT64,const UINT*,UINT,UINT*);
HRESULT ql_dx12_fence_queue_sparse_image_copy(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t,UINT64,UINT,const QLDX12_NR_SPARSE_UPDATE*);
static BOOL image_region(const D3D12DDI_TILED_RESOURCE_COORDINATE *coordinate,const D3D12DDI_TILE_REGION_SIZE *size,UINT whole,UINT input[9],UINT *count){
    memset(input,0,9*sizeof(*input));if(coordinate){input[0]=coordinate->X;input[1]=coordinate->Y;input[2]=coordinate->Z;input[3]=coordinate->Subresource;}
    if(size){input[4]=size->NumTiles;input[5]=!!size->UseBox;input[6]=size->Width;input[7]=size->Height;input[8]=size->Depth;}else input[4]=coordinate?1:whole;
    UINT64 n=input[4];if(input[5]){n=(UINT64)input[6]*input[7];if(input[8]&&n>UINT_MAX/input[8])return FALSE;n*=input[8];}if(!n||n>UINT_MAX)return FALSE;*count=(UINT)n;return TRUE;
}
static HRESULT sparse_image_update(const QLDX12_NATIVE_CALLBACK_LEASE *lease,D3D12DDI_HCOMMANDQUEUE queue,UINT64 queue_cookie,D3D12DDI_HRESOURCE resource,UINT64 generation,UINT regions,const D3D12DDI_TILED_RESOURCE_COORDINATE *coordinates,const D3D12DDI_TILE_REGION_SIZE *sizes,D3D12DDI_HHEAP heap,UINT ranges,const D3D12DDI_TILE_RANGE_FLAGS *flags,const UINT *offsets,const UINT *counts){
    const UINT whole=ql_dx12_native_sparse_image_tiles(lease->device,lease->cookie,(uintptr_t)resource.pDrvPrivate,generation);if(!whole)return E_NOINTERFACE;if(!regions||!ranges||(regions>1&&!coordinates))return E_INVALIDARG;
    UINT64 total=0,physical=0;BOOL uses_heap=FALSE;UINT input[9],n;
    for(UINT i=0;i<regions;++i){if(!image_region(coordinates?&coordinates[i]:NULL,sizes?&sizes[i]:NULL,whole,input,&n)||n>UINT_MAX-total)return E_INVALIDARG;total+=n;}
    for(UINT i=0;i<ranges;++i){UINT flag=flags?(UINT)flags[i]:0;if(flag!=0&&flag!=1&&flag!=2&&flag!=4)return E_INVALIDARG;UINT64 count=counts?counts[i]:ranges==1?total:1;if(!count||count>UINT_MAX-physical)return E_INVALIDARG;physical+=count;uses_heap|=flag==0||flag==4;}
    if(total!=physical||total>SIZE_MAX/sizeof(QLDX12_NR_SPARSE_UPDATE))return E_INVALIDARG;UINT64 heap_cookie=0;HRESULT status=S_OK;if(uses_heap){status=ql_dx12_native_cookie_for(heap.pDrvPrivate,QLDX12_NATIVE_KIND_HEAP,&heap_cookie);if(FAILED(status))return status;}
    QLDX12_NR_SPARSE_UPDATE *updates=HeapAlloc(GetProcessHeap(),0,(SIZE_T)total*sizeof(*updates));if(!updates)return E_OUTOFMEMORY;
    UINT used=0,range=0;UINT64 consumed=0;for(UINT i=0;i<regions&&SUCCEEDED(status);++i){if(!image_region(coordinates?&coordinates[i]:NULL,sizes?&sizes[i]:NULL,whole,input,&n)){status=E_INVALIDARG;break;}for(UINT j=0;j<n;++j){UINT tile=0;status=ql_dx12_native_sparse_image_tile_at(lease->device,lease->cookie,(uintptr_t)resource.pDrvPrivate,generation,input,j,&tile);if(FAILED(status))break;UINT flag=flags?(UINT)flags[range]:0;updates[used++]=(QLDX12_NR_SPARSE_UPDATE){.tile=tile,.count=1,.flags=flag,.heap_tile=flag==0||flag==4?(offsets?offsets[range]:0)+(flag==0?consumed:0):0};consumed++;UINT64 count=counts?counts[range]:ranges==1?total:1;if(consumed==count){range++;consumed=0;}}}
    if(SUCCEEDED(status))status=ql_dx12_fence_queue_sparse_update((uintptr_t)queue.pDrvPrivate,queue_cookie,(uintptr_t)resource.pDrvPrivate,generation,uses_heap?(uintptr_t)heap.pDrvPrivate:0,heap_cookie,used,updates);HeapFree(GetProcessHeap(),0,updates);return status;
}
static HRESULT sparse_image_copy(const QLDX12_NATIVE_CALLBACK_LEASE *lease,D3D12DDI_HCOMMANDQUEUE queue,UINT64 queue_cookie,D3D12DDI_HRESOURCE destination,UINT64 destination_generation,const D3D12DDI_TILED_RESOURCE_COORDINATE *destination_start,D3D12DDI_HRESOURCE source,UINT64 source_generation,const D3D12DDI_TILED_RESOURCE_COORDINATE *source_start,const D3D12DDI_TILE_REGION_SIZE *size){
    UINT whole=ql_dx12_native_sparse_image_tiles(lease->device,lease->cookie,(uintptr_t)destination.pDrvPrivate,destination_generation);if(!whole)return E_NOINTERFACE;if(!source_start||!destination_start||!size)return E_INVALIDARG;UINT d[9],s[9],count,source_count;if(!image_region(destination_start,size,whole,d,&count)||!image_region(source_start,size,whole,s,&source_count)||count!=source_count||(SIZE_T)count>SIZE_MAX/sizeof(QLDX12_NR_SPARSE_UPDATE))return E_INVALIDARG;
    QLDX12_NR_SPARSE_UPDATE *updates=HeapAlloc(GetProcessHeap(),0,(SIZE_T)count*sizeof(*updates));if(!updates)return E_OUTOFMEMORY;HRESULT status=S_OK;
    for(UINT i=0;i<count;++i){UINT dt=0,st=0;status=ql_dx12_native_sparse_image_tile_at(lease->device,lease->cookie,(uintptr_t)destination.pDrvPrivate,destination_generation,d,i,&dt);if(SUCCEEDED(status))status=ql_dx12_native_sparse_image_tile_at(lease->device,lease->cookie,(uintptr_t)source.pDrvPrivate,source_generation,s,i,&st);if(FAILED(status))break;updates[i]=(QLDX12_NR_SPARSE_UPDATE){.tile=dt,.count=1,.flags=5,.heap_tile=st};}
    if(SUCCEEDED(status))status=ql_dx12_fence_queue_sparse_image_copy((uintptr_t)queue.pDrvPrivate,queue_cookie,(uintptr_t)destination.pDrvPrivate,destination_generation,(uintptr_t)source.pDrvPrivate,source_generation,count,updates);HeapFree(GetProcessHeap(),0,updates);return status;
}

/* Multiple region/range partitions may describe one existing whole-buffer
 * placement. Flatten only that representation; image/sparse layout ownership
 * remains with the existing resource service. No mapping state is added. */
static HRESULT contiguous_buffer_update(const QLDX12_NATIVE_CALLBACK_LEASE *lease,
    D3D12DDI_HRESOURCE resource,UINT64 generation,UINT regions,
    const D3D12DDI_TILED_RESOURCE_COORDINATE *coordinates,const D3D12DDI_TILE_REGION_SIZE *sizes,
    UINT ranges,const D3D12DDI_TILE_RANGE_FLAGS *flags,const UINT *offsets,const UINT *counts,
    UINT *tiles,BOOL *null_range,UINT64 *heap_offset)
{
    QLDX12_NR_EXTENT extent={0};
    HRESULT status=ql_dx12_native_resources_extent(lease->device,lease->cookie,
        (uintptr_t)resource.pDrvPrivate,generation,&extent);
    if(FAILED(status))return E_NOINTERFACE; /* This normalization is buffer-only. */
    const UINT64 whole=(extent.resource_bytes+65535)/65536;
    if(!whole || whole>UINT_MAX || (regions>1 && !coordinates))return E_INVALIDARG;
    UINT64 logical=0;
    for(UINT i=0;i<regions;++i){
        const D3D12DDI_TILED_RESOURCE_COORDINATE start=coordinates?coordinates[i]:(D3D12DDI_TILED_RESOURCE_COORDINATE){0};
        if(start.Y || start.Z || start.Subresource || start.X!=logical)return E_NOINTERFACE;
        UINT64 count=coordinates?1:whole;
        if(sizes){
            const D3D12DDI_TILE_REGION_SIZE size=sizes[i];
            if(size.UseBox && (size.Height!=1 || size.Depth!=1))return E_NOINTERFACE;
            count=size.UseBox?size.Width:size.NumTiles;
        }
        if(!count || count>UINT_MAX-logical)return E_INVALIDARG;
        logical+=count;
    }
    if(logical!=whole)return E_NOINTERFACE; /* Actual partial placement is separate. */
    const D3D12DDI_TILE_RANGE_FLAGS mode=flags?flags[0]:D3D12DDI_TILE_RANGE_FLAG_NONE;
    if(mode!=D3D12DDI_TILE_RANGE_FLAG_NONE && mode!=D3D12DDI_TILE_RANGE_FLAG_NULL)return E_NOINTERFACE;
    const UINT64 base=mode==D3D12DDI_TILE_RANGE_FLAG_NULL?0:offsets?offsets[0]:0;
    UINT64 physical=0;
    for(UINT i=0;i<ranges;++i){
        if(flags && flags[i]!=mode)return E_NOINTERFACE;
        const UINT64 count=counts?counts[i]:ranges==1?logical:1;
        if(!count || count>UINT_MAX-physical)return E_INVALIDARG;
        if(mode==D3D12DDI_TILE_RANGE_FLAG_NONE && (offsets?offsets[i]:0)!=base+physical)return E_NOINTERFACE;
        physical+=count;
    }
    if(physical!=logical)return E_INVALIDARG;
    *tiles=(UINT)logical;*null_range=mode==D3D12DDI_TILE_RANGE_FLAG_NULL;*heap_offset=base*65536;
    return S_OK;
}

HRESULT ql_dx12_fence_queue_map_buffer(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t,UINT64,UINT64,UINT);
static void APIENTRY r0_update_tiles(D3D12DDI_HCOMMANDQUEUE queue,D3D12DDI_HRESOURCE resource,
    UINT regions,const D3D12DDI_TILED_RESOURCE_COORDINATE *coordinates,const D3D12DDI_TILE_REGION_SIZE *sizes,
    D3D12DDI_HHEAP heap,UINT ranges,const D3D12DDI_TILE_RANGE_FLAGS *flags,const UINT *offsets,
    const UINT *counts,D3D12DDI_TILE_MAPPING_FLAGS mapping_flags)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie,resource_cookie=0,heap_cookie;
    HRESULT status=child(queue.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_QUEUE,&cookie,&lease);
    if(FAILED(status))return;
    UINT tiles=0;BOOL null_range=ranges==1 && flags && flags[0]==D3D12DDI_TILE_RANGE_FLAG_NULL;
    UINT64 heap_offset=ranges && !null_range && offsets?(UINT64)offsets[0]*65536:0;
    if(regions&&ranges&&(UINT)mapping_flags<=1&&SUCCEEDED(ql_dx12_native_cookie_for(resource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&resource_cookie))&&ql_dx12_native_sparse_image_tiles(lease.device,lease.cookie,(uintptr_t)resource.pDrvPrivate,resource_cookie)){
        status=sparse_image_update(&lease,queue,cookie,resource,resource_cookie,regions,coordinates,sizes,heap,ranges,flags,offsets,counts);finish_notification(&lease,status);return;
    }
    if(!regions || !ranges || (UINT)mapping_flags>1)status=E_NOINTERFACE;
    else if(regions>1 || ranges>1){
        status=ql_dx12_native_cookie_for(resource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&resource_cookie);
        if(SUCCEEDED(status))status=contiguous_buffer_update(&lease,resource,resource_cookie,regions,
            coordinates,sizes,ranges,flags,offsets,counts,&tiles,&null_range,&heap_offset);
    }else if((coordinates && (coordinates->X || coordinates->Y || coordinates->Z || coordinates->Subresource)) ||
        (flags && flags[0]!=D3D12DDI_TILE_RANGE_FLAG_NONE && !null_range))status=E_NOINTERFACE;
    else {
        tiles=sizes?(sizes->UseBox?sizes->Width:sizes->NumTiles):(coordinates?1:(counts?counts[0]:0));
        if((sizes && (!tiles || (sizes->UseBox && (sizes->Height!=1 || sizes->Depth!=1)))) ||
            (counts && (!counts[0] || counts[0]!=tiles)))status=E_INVALIDARG;
    }
    if((status==E_NOINTERFACE||SUCCEEDED(status)) && regions && ranges && (UINT)mapping_flags<=1){
        if(!resource_cookie){HRESULT found=ql_dx12_native_cookie_for(resource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&resource_cookie);if(FAILED(found))status=found;}
        QLDX12_NR_EXTENT extent={0};
        if(resource_cookie&&SUCCEEDED(ql_dx12_native_resources_extent(lease.device,lease.cookie,(uintptr_t)resource.pDrvPrivate,resource_cookie,&extent))&&
            (status==E_NOINTERFACE||(SUCCEEDED(status)&&tiles&&tiles!=(extent.resource_bytes+65535)/65536))){
            status=sparse_buffer_update(&lease,queue,cookie,resource,resource_cookie,regions,coordinates,sizes,heap,ranges,flags,offsets,counts);
            finish_notification(&lease,status);return;
        }
    }
    if(SUCCEEDED(status) && !resource_cookie)status=ql_dx12_native_cookie_for(resource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&resource_cookie);
    heap_cookie=0;
    if(SUCCEEDED(status) && !null_range)status=ql_dx12_native_cookie_for(heap.pDrvPrivate,QLDX12_NATIVE_KIND_HEAP,&heap_cookie);
    if(SUCCEEDED(status))status=ql_dx12_fence_queue_map_buffer((uintptr_t)queue.pDrvPrivate,cookie,
        (uintptr_t)resource.pDrvPrivate,resource_cookie,null_range?0:(uintptr_t)heap.pDrvPrivate,heap_cookie,
        heap_offset,tiles);
    finish_notification(&lease,status);
}

HRESULT ql_dx12_fence_queue_copy_mapping_span(uintptr_t,UINT64,uintptr_t,UINT64,uintptr_t,UINT64,UINT64,UINT);
static BOOL origin_tile(const D3D12DDI_TILED_RESOURCE_COORDINATE *coordinate)
{return coordinate && !coordinate->X && !coordinate->Y && !coordinate->Z && !coordinate->Subresource;}
static void APIENTRY r0_copy_tiles(D3D12DDI_HCOMMANDQUEUE queue,D3D12DDI_HRESOURCE destination,
    const D3D12DDI_TILED_RESOURCE_COORDINATE *destination_start,D3D12DDI_HRESOURCE source,
    const D3D12DDI_TILED_RESOURCE_COORDINATE *source_start,const D3D12DDI_TILE_REGION_SIZE *size,
    D3D12DDI_TILE_MAPPING_FLAGS flags)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease={0};UINT64 cookie,source_cookie,destination_cookie;
    HRESULT status=child(queue.pDrvPrivate,QLDX12_NATIVE_KIND_COMMAND_QUEUE,&cookie,&lease);
    if(FAILED(status))return;
    if((UINT)flags<=1&&SUCCEEDED(ql_dx12_native_cookie_for(destination.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&destination_cookie))&&ql_dx12_native_sparse_image_tiles(lease.device,lease.cookie,(uintptr_t)destination.pDrvPrivate,destination_cookie)){
        status=ql_dx12_native_cookie_for(source.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&source_cookie);if(SUCCEEDED(status))status=sparse_image_copy(&lease,queue,cookie,destination,destination_cookie,destination_start,source,source_cookie,source_start,size);finish_notification(&lease,status);return;
    }
    UINT tiles=0;
    if(!source_start || source_start->Y || source_start->Z || source_start->Subresource ||
        !origin_tile(destination_start) || !size || (UINT)flags>1)status=E_NOINTERFACE;
    else {
        tiles=size->UseBox?size->Width:size->NumTiles;
        if(!tiles || (size->UseBox && (size->Height!=1 || size->Depth!=1)))status=E_INVALIDARG;
    }
    if(source_start&&destination_start&&size&&(UINT)flags<=1&&!source_start->Y&&!source_start->Z&&!source_start->Subresource&&
        !destination_start->Y&&!destination_start->Z&&!destination_start->Subresource&&
        (!size->UseBox||(size->Height==1&&size->Depth==1))){
        const UINT count=size->UseBox?size->Width:size->NumTiles;
        UINT64 sc=0,dc=0;QLDX12_NR_EXTENT se={0},de={0};
        if(count&&SUCCEEDED(ql_dx12_native_cookie_for(source.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&sc))&&
            SUCCEEDED(ql_dx12_native_cookie_for(destination.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&dc))&&
            SUCCEEDED(ql_dx12_native_resources_extent(lease.device,lease.cookie,(uintptr_t)source.pDrvPrivate,sc,&se))&&
            SUCCEEDED(ql_dx12_native_resources_extent(lease.device,lease.cookie,(uintptr_t)destination.pDrvPrivate,dc,&de))&&
            (destination_start->X||(UINT64)count*65536!=de.heap_bytes)){
            status=ql_dx12_fence_queue_sparse_copy((uintptr_t)queue.pDrvPrivate,cookie,(uintptr_t)destination.pDrvPrivate,dc,destination_start->X,
                (uintptr_t)source.pDrvPrivate,sc,source_start->X,count);finish_notification(&lease,status);return;
        }
    }
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(source.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&source_cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(destination.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&destination_cookie);
    if(SUCCEEDED(status))status=ql_dx12_fence_queue_copy_mapping_span((uintptr_t)queue.pDrvPrivate,cookie,
        (uintptr_t)destination.pDrvPrivate,destination_cookie,(uintptr_t)source.pDrvPrivate,source_cookie,(UINT64)source_start->X*65536,tiles);
    finish_notification(&lease,status);
}

void ql_dx12_native_r0_queue(D3D12DDI_COMMAND_QUEUE_FUNCS_CORE_0001 *table)
{
    table->pfnExecuteCommandLists = r0_execute;
    table->pfnUpdateTileMappings = r0_update_tiles;
    table->pfnCopyTileMappings = r0_copy_tiles;
}


HRESULT APIENTRY ql_dx12_native_ddi_prepare_paging(D3D12DDI_HCOMMANDQUEUE queue,
    UINT bytes, QLDX12_WDDM_QUEUE_INFO *output)
{
    QLDX12_WDDM_QUEUE_INFO snapshot;
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie;
    HRESULT status;

    if (bytes != sizeof(snapshot) || !ql_dx12_native_output_available((uintptr_t)output, bytes)) {
        return E_INVALIDARG;
    }
    status = child(queue.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_QUEUE, &cookie, &lease);
    if (FAILED(status)) {
        return status;
    }
    status = ql_dx12_native_prepare_paging((uintptr_t)queue.pDrvPrivate, cookie, &snapshot);
    if (SUCCEEDED(status)) {
        *output = snapshot;
    }
    ql_dx12_native_callback_end(&lease);
    return status;
}

extern HRESULT ql_dx12_native_color_resolve_record(uintptr_t storage, uint64_t cookie,
    uintptr_t source, uint64_t source_cookie, uintptr_t destination, uint64_t destination_cookie,
    uint32_t source_layer, uint32_t destination_layer);

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalRecordNativeColorResolve(
    D3D12DDI_HCOMMANDLIST list, D3D12DDI_HRESOURCE source, UINT source_layer,
    D3D12DDI_HRESOURCE destination, UINT destination_layer)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t cookie, source_cookie, destination_cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return status;
    status = ql_dx12_native_cookie_for(source.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &source_cookie);
    if (SUCCEEDED(status))
        status = ql_dx12_native_cookie_for(destination.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &destination_cookie);
    if (SUCCEEDED(status))
        status = ql_dx12_native_color_resolve_record((uintptr_t)list.pDrvPrivate, cookie,
            (uintptr_t)source.pDrvPrivate, source_cookie, (uintptr_t)destination.pDrvPrivate,
            destination_cookie, source_layer, destination_layer);
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
    return status;
}

HRESULT ql_dx12_native_depth_clear(uintptr_t list, uint64_t cookie, uintptr_t descriptor, uint32_t flags, float depth, uint32_t stencil, uint32_t rect_count, const QLDX12_NC_CLEAR_RECT *rectangles);
/* Exact R0 DDI signature. Full clears and ordered snapshotted rectangle blocks
 * independently select depth and stencil. Invalid input poisons the recording. */
__declspec(dllexport) void APIENTRY QemuLightningInternalClearNativeDepthStencilView(
    D3D12DDI_HCOMMANDLIST list, D3D12DDI_CPU_DESCRIPTOR_HANDLE target,
    UINT flags, FLOAT depth, UINT8 stencil, UINT rect_count, const D3D12DDI_RECT *rectangles)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NC_CLEAR_RECT rects[QLDX12_NC_CLEAR_RECT_LIMIT] = {{0}};
    uint64_t cookie;
    HRESULT status = child(list.pDrvPrivate, QLDX12_NATIVE_KIND_COMMAND_LIST, &cookie, &lease);
    if (FAILED(status)) return;
    status = E_INVALIDARG;
    uintptr_t runtime=0;
    const BOOL public_recording=ql_dx12_native_list_runtime_error((uintptr_t)list.pDrvPrivate,cookie,&runtime)!=0;
    if (flags && !(flags & ~(D3D10_DDI_CLEAR_DEPTH | D3D10_DDI_CLEAR_STENCIL)) &&
        (public_recording || rect_count<=QLDX12_NC_CLEAR_RECT_LIMIT) && (!rect_count || rectangles)) {
        UINT offset=0;
        do {
            const UINT count=rect_count-offset>QLDX12_NC_CLEAR_RECT_LIMIT?QLDX12_NC_CLEAR_RECT_LIMIT:rect_count-offset;
            for(UINT i=0;i<count;++i){const D3D12DDI_RECT *r=&rectangles[offset+i];rects[i]=(QLDX12_NC_CLEAR_RECT){r->left,r->top,r->right,r->bottom};}
            status=ql_dx12_native_depth_clear((uintptr_t)list.pDrvPrivate,cookie,target.ptr,flags,depth,stencil,count,rects);
            offset+=count;
        }while(SUCCEEDED(status)&&offset<rect_count);
    }
    if (FAILED(status)) ql_dx12_native_copy_list_poison((uintptr_t)list.pDrvPrivate, cookie);
    finish_list_notification(&lease, list, cookie, status);
}

/* Growable recording memory has Windows allocation at this thin ABI boundary.
 * Rust alone initializes, traverses and retires the unique typed owners. */
void *ql_dx12_native_recording_allocate(size_t bytes)
{
    return bytes ? HeapAlloc(GetProcessHeap(), 0, bytes) : NULL;
}
void ql_dx12_native_recording_free(void *memory)
{
    if (memory) HeapFree(GetProcessHeap(), 0, memory);
}

_Static_assert(D3D12DDI_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE==0x40,"official non-pixel buffer read state");
_Static_assert(D3D12DDI_RESOURCE_STATE_PIXEL_SHADER_RESOURCE==0x80,"official pixel buffer read state");

_Static_assert(D3D12DDI_RESOURCE_STATE_UNORDERED_ACCESS==0x8,"official unordered-access buffer state");

#include "native_bundles_abi.inc"
