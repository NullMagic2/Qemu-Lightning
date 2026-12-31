/* Module: lightning.direct3d12_umd.native_wddm_resources
 * Purpose: Own exact WDDM allocation,resource association and paging lifetimes.
 * Architecture: Rust owns native claims and validates shared scalar records;
 * this C boundary invokes runtime callbacks and retains acknowledged OS handles.
 */
#include "native_wddm.h"
#include "graphics_policy.h"
extern uint32_t ql_dx12_validate_native_buffer_share_allocation(const QLG_NATIVE_BUFFER_ALLOCATION_DESC *allocation);
extern uint32_t ql_dx12_validate_native_image_share_allocation(const QLG_NATIVE_IMAGE_ALLOCATION_DESC *allocation);

typedef struct WDDM_IMAGE {
    HANDLE runtime_device;
    HANDLE runtime_resource;
    D3DKMT_HANDLE kernel_resource;
    PFND3DDDI_DEALLOCATECB deallocate;
    PFND3DDDI_DEALLOCATE2CB deallocate2;
    D3DKMT_HANDLE allocation;
    PFND3DDDI_CREATEPAGINGQUEUECB create_paging;
    PFND3DDDI_DESTROYPAGINGQUEUECB destroy_paging;
    PFND3DDDI_MAPGPUVIRTUALADDRESSCB map_gpuva;
    PFND3DDDI_FREEGPUVIRTUALADDRESSCB free_gpuva;
    PFND3DDDI_WAITFORSYNCHRONIZATIONOBJECTFROMCPUCB wait_cpu;
    D3DKMT_HANDLE paging_sync;
    D3DKMT_HANDLE paging_queue;
    const volatile UINT64 *paging_value;
    UINT64 bytes, gpu_va, pending_value;
    BOOL pending, associated, reserved;
    HRESULT mapping_error;
} WDDM_IMAGE;

/* Read-only monitored fence mapping: never issue a read/modify/write to it. */
static HRESULT mapping_complete(WDDM_IMAGE *owner)
{
    if (FAILED(owner->mapping_error)) return owner->mapping_error;
    if (!owner->pending) return S_OK;
    if (!owner->paging_value || !owner->pending_value) return E_FAIL;
    UINT64 observed = *owner->paging_value;
    MemoryBarrier();
    if (observed == UINT64_MAX) return DXGI_ERROR_DEVICE_REMOVED;
    if (observed < owner->pending_value) return DXGI_ERROR_WAS_STILL_DRAWING;
    owner->pending = FALSE;
    return S_OK;
}

static HRESULT prepare_paging(WDDM_IMAGE *owner)
{
    if (owner->paging_queue) return owner->paging_value ? S_OK : E_FAIL;
    if (!owner->create_paging || !owner->destroy_paging || !owner->map_gpuva) return E_NOINTERFACE;
    D3DDDICB_CREATEPAGINGQUEUE queue = {0};
    HRESULT status = owner->create_paging(owner->runtime_device, &queue);
    if (status != S_OK) return FAILED(status) ? status : E_FAIL;
    owner->paging_queue = queue.hPagingQueue;
    if (!queue.hPagingQueue || !queue.hSyncObject || !queue.FenceValueCPUVirtualAddress ||
        (uintptr_t)queue.FenceValueCPUVirtualAddress % sizeof(UINT64)) return E_FAIL;
    owner->paging_sync = queue.hSyncObject;
    owner->paging_value = queue.FenceValueCPUVirtualAddress;
    return S_OK;
}

static HRESULT map_buffer(WDDM_IMAGE *owner, uint32_t writable)
{
    D3DDDI_MAPGPUVIRTUALADDRESS args = {0};
    HRESULT status = prepare_paging(owner);
    if (FAILED(status)) return status;
    args.hPagingQueue = owner->paging_queue;
    args.hAllocation = owner->allocation;
    args.SizeInPages = owner->bytes / QLG_PAGE_BYTES;
    args.Protection.Write = writable != 0;
    status = owner->map_gpuva(owner->runtime_device, &args);
    if (status != S_OK && status != E_PENDING) return FAILED(status) ? status : E_FAIL;
    owner->pending = status == E_PENDING;
    owner->pending_value = args.PagingFenceValue;
    if (!args.VirtualAddress || args.VirtualAddress % QLG_PAGE_BYTES ||
        owner->bytes > UINT64_MAX - args.VirtualAddress) return E_FAIL;
    owner->gpu_va = args.VirtualAddress;
    if (!owner->pending) return S_OK;
    status = mapping_complete(owner);
    if (status != DXGI_ERROR_WAS_STILL_DRAWING) return status;
    if (owner->wait_cpu) {
        D3DDDICB_WAITFORSYNCHRONIZATIONOBJECTFROMCPU wait = {0};
        wait.ObjectCount = 1;
        wait.ObjectHandleArray = &owner->paging_sync;
        wait.FenceValueArray = &owner->pending_value;
        // A NULL event makes the runtime wait for this actual monitored fence.
        // Recheck its read-only mapping before publishing the GPU address.
        status = owner->wait_cpu(owner->runtime_device, &wait);
        if (status != S_OK) return FAILED(status) ? status : E_FAIL;
        return mapping_complete(owner);
    }
    // Preserve the bounded polling fallback for legacy diagnostic callbacks.
    const ULONGLONG started = GetTickCount64();
    do {
        status = mapping_complete(owner);
        if (status != DXGI_ERROR_WAS_STILL_DRAWING) return status;
        Sleep(1);
    } while (GetTickCount64() - started < 100);
    return DXGI_ERROR_WAS_STILL_DRAWING;
}

static HRESULT bind_allocation(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device, uint32_t shared_id, uint64_t bytes, uint64_t logical_bytes, BOOL buffer, uint32_t writable,
    uintptr_t *output,const QLG_NATIVE_BUFFER_SHARE *native,uintptr_t runtime_resource,
    const QLG_NATIVE_IMAGE_SHARE *native_image)
{
    QLG_ALLOCATION_DESC description = {0};
    QLG_NATIVE_BUFFER_ALLOCATION_DESC shared = {0};
    QLG_NATIVE_IMAGE_ALLOCATION_DESC shared_image={0};
    const BOOL associated=native!=NULL || native_image!=NULL;
    D3DDDI_ALLOCATIONINFO info = {0};
    D3DDDI_ALLOCATIONINFO2 modern = {0};
    D3DDDICB_ALLOCATE args = {0};
    WDDM_IMAGE *owner;
    HRESULT status;

    if (!callbacks || !callbacks->allocate || (!callbacks->deallocate && !callbacks->deallocate2) || !output ||
        !runtime_device || !shared_id || !logical_bytes || logical_bytes > bytes || !bytes || bytes > QLG_MAX_ALLOCATION_BYTES ||
        bytes % QLG_PAGE_BYTES || (native && !buffer) || (native_image && buffer) ||
        (associated && !runtime_resource) || (native && native_image)) {
        return E_INVALIDARG;
    }
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));
    if (!owner) {
        return E_OUTOFMEMORY;
    }
    owner->runtime_device = (HANDLE)runtime_device;
    owner->runtime_resource = (HANDLE)runtime_resource;
    owner->bytes = bytes;
    if (buffer && callbacks->map_gpuva) {
        if (!callbacks->create_paging || !callbacks->destroy_paging || !callbacks->free_gpuva) {
            HeapFree(GetProcessHeap(), 0, owner);
            return E_INVALIDARG;
        }
        owner->create_paging = (PFND3DDDI_CREATEPAGINGQUEUECB)callbacks->create_paging;
        owner->destroy_paging = (PFND3DDDI_DESTROYPAGINGQUEUECB)callbacks->destroy_paging;
        owner->map_gpuva = (PFND3DDDI_MAPGPUVIRTUALADDRESSCB)callbacks->map_gpuva;
        owner->free_gpuva = (PFND3DDDI_FREEGPUVIRTUALADDRESSCB)callbacks->free_gpuva;
        owner->wait_cpu = (PFND3DDDI_WAITFORSYNCHRONIZATIONOBJECTFROMCPUCB)callbacks->wait_cpu;
    }
    owner->deallocate = (PFND3DDDI_DEALLOCATECB)callbacks->deallocate;
    owner->deallocate2 = (PFND3DDDI_DEALLOCATE2CB)callbacks->deallocate2;

    /* The miniport's opaque buffer descriptor accepts the actual aligned
     * backing size and retains the Venus blob by its ID. There is no
     * invented CPU pitch or physical scanout placement for optimal tiling.
     * Legacy private allocations remain device-owned. Public native buffer
     * heaps carry their genuine runtime handle and tagged import facts. */
    description.magic = QLG_PRIVATE_MAGIC;
    description.version = QLG_PRIVATE_VERSION;
    description.kind = QLG_RESOURCE_BUFFER;
    description.bytes = bytes;
    description.logical_bytes = logical_bytes;
    description.shared_id = shared_id;
    info.pPrivateDriverData = &description;
    info.PrivateDriverDataSize = sizeof(description);
    if (native) {
        shared.allocation = description;
        shared.native = *native;
        if (!ql_dx12_validate_native_buffer_share_allocation(&shared)) {
            HeapFree(GetProcessHeap(),0,owner);
            return E_INVALIDARG;
        }
        info.pPrivateDriverData = &shared;
        info.PrivateDriverDataSize = sizeof(shared);
        args.hResource = owner->runtime_resource;
    }
    if(native_image) {
        shared_image.allocation=description;shared_image.native=*native_image;
        shared_image.allocation.image_format=native_image->format;
        shared_image.allocation.levels=native_image->mip_levels;
        shared_image.allocation.layers=native_image->resource_type==4?1:native_image->depth_or_array;
        if(!ql_dx12_validate_native_image_share_allocation(&shared_image)) {
            HeapFree(GetProcessHeap(),0,owner);return E_INVALIDARG;
        }
        info.pPrivateDriverData=&shared_image;info.PrivateDriverDataSize=sizeof(shared_image);
        args.hResource=owner->runtime_resource;
    }
    args.NumAllocations = 1;
    args.pAllocationInfo = &info;
    if(callbacks->map_gpuva){
        modern.pPrivateDriverData=info.pPrivateDriverData;modern.PrivateDriverDataSize=info.PrivateDriverDataSize;
        args.pAllocationInfo2=&modern;
    }
    status = ((PFND3DDDI_ALLOCATECB)callbacks->allocate)(owner->runtime_device, &args);
    const D3DKMT_HANDLE allocation=callbacks->map_gpuva ? modern.hAllocation : info.hAllocation;

    if (status != S_OK) {
        HeapFree(GetProcessHeap(), 0, owner);
        return FAILED(status) ? status : E_FAIL;
    }
    if (!allocation && !associated) {
        HeapFree(GetProcessHeap(),0,owner);
        return E_FAIL;
    }
    owner->allocation = allocation;
    owner->associated = associated;
    owner->kernel_resource = args.hKMResource;
    *output = (uintptr_t)owner;
    /* A successful association is owned even if a required returned handle is
     * missing. Note: Dxgkrnl only populates hKMResource for shared resources;
     * non-shared committed resources return hAllocation != 0 and hKMResource == 0. */
    if (!allocation) return E_FAIL;
    return owner->map_gpuva ? map_buffer(owner, writable) : S_OK;
}

HRESULT ql_dx12_wddm_bind_image(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device, uint32_t shared_id, uint64_t bytes, uintptr_t *output)
{
    return bind_allocation(callbacks, runtime_device, shared_id, bytes, bytes, FALSE, 0, output,NULL,0,NULL);
}

HRESULT ql_dx12_wddm_bind_buffer(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device, uint32_t shared_id, uint64_t bytes, uint64_t logical_bytes, uint32_t writable, uintptr_t *output)
{
    return bind_allocation(callbacks, runtime_device, shared_id, bytes, logical_bytes, TRUE, writable, output,NULL,0,NULL);
}

HRESULT ql_dx12_wddm_bind_native_buffer(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uintptr_t runtime_resource,uint32_t shared_id,
    const QLDX12_NR_SHAPE *shape,const QLDX12_BUFFER_SHARED_ALLOCATION *facts,
    uint32_t writable,uintptr_t *output)
{
    if (!shape || !facts || facts->byte_size!=shape->heap_bytes || (facts->allocation_flags&~QLDX12_SHARED_MEMORY_REUSABLE) || (facts->allocation_flags && (shape->width || facts->kind!=QLDX12_BUFFER_DEFAULT))) return E_INVALIDARG;
    QLG_NATIVE_BUFFER_SHARE native={0};
    native.magic=QLG_NATIVE_BUFFER_SHARE_MAGIC;
    native.version=facts->allocation_flags?QLG_NATIVE_BUFFER_SHARE_REUSABLE_VERSION:QLG_NATIVE_BUFFER_SHARE_VERSION;
    native.reserved=facts->allocation_flags;
    native.heap_bytes=shape->heap_bytes;native.alignment=shape->alignment;native.width=shape->width;
    native.allocation_size=facts->allocation_size;native.memory_pool=shape->memory_pool;
    native.cpu_page=shape->cpu_page;native.heap_flags=shape->heap_flags;
    native.creation_node=shape->creation_node;native.visible_node=shape->visible_node;
    native.resource_flags=shape->resource_flags;native.buffer_kind=facts->kind;
    native.memory_type_index=facts->memory_type_index;native.buffer_usage=facts->usage;
    return bind_allocation(callbacks,runtime_device,shared_id,facts->allocation_size,facts->allocation_size,
        TRUE,writable,output,&native,runtime_resource,NULL);
}

HRESULT ql_dx12_wddm_bind_native_image(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uintptr_t runtime_resource,uint32_t shared_id,
    const QLDX12_NI_HEAP *heap,const QLDX12_NI_SHAPE *shape,
    const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *facts,uintptr_t *output)
{
    if(!heap || !shape || !facts || facts->allocation_size!=heap->byte_size ||
        facts->width!=shape->width || facts->height!=shape->height || facts->resource_type!=shape->resource_type ||
        facts->format!=shape->format || facts->mip_levels!=shape->mip_levels || facts->sample_count!=shape->sample_count ||
        facts->linear_layout!=shape->linear_layout || facts->node_mask!=1 ||
        facts->array_layers!=(shape->resource_type==4?1:shape->depth_or_array) ||
        facts->depth!=(shape->resource_type==4?shape->depth_or_array:1))return E_INVALIDARG;
    QLG_NATIVE_IMAGE_SHARE native={0};
    native.magic=QLG_NATIVE_IMAGE_SHARE_MAGIC;native.version=QLG_NATIVE_IMAGE_SHARE_VERSION;
    native.heap_bytes=heap->byte_size;native.alignment=heap->alignment;
    native.width=shape->width;native.height=shape->height;native.depth_or_array=shape->depth_or_array;
    native.resource_type=shape->resource_type;native.format=shape->format;
    native.mip_levels=shape->mip_levels;native.sample_count=shape->sample_count;native.sample_quality=shape->sample_quality;
    native.resource_flags=shape->resource_flags;native.initial_state=shape->initial_state;native.layout=shape->layout;
    native.linear_layout=shape->linear_layout;native.memory_pool=heap->memory_pool;native.cpu_page=heap->cpu_page;
    native.heap_flags=heap->heap_flags;native.creation_node=heap->creation_node;native.visible_node=heap->visible_node;
    native.image_usage=facts->usage;native.memory_type_index=facts->memory_type_index;
    native.vk_format=facts->vk_format;native.vk_flags=facts->vk_flags;native.vk_usage=facts->vk_usage;
    native.linear_offset=facts->linear_offset;native.row_pitch=facts->row_pitch;
    native.depth_pitch=facts->depth_pitch;native.array_pitch=facts->array_pitch;
    return bind_allocation(callbacks,runtime_device,shared_id,facts->allocation_size,facts->allocation_size,
        FALSE,0,output,NULL,runtime_resource,&native);
}

/* The runtime has already opened this resource view. Preserve its distinct
 * runtime handle; do not allocate another kernel resource for imported memory. */
static HRESULT open_allocation(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uintptr_t runtime_resource,uint32_t kernel_resource,
    uint32_t allocation,uint64_t bytes,BOOL buffer,uint32_t writable,uintptr_t *output)
{
    if(!callbacks || !runtime_device || !runtime_resource || !kernel_resource || !allocation ||
        !bytes || bytes>QLG_MAX_ALLOCATION_BYTES || bytes%QLG_PAGE_BYTES || !output ||
        (!callbacks->deallocate && !callbacks->deallocate2) ||
        (buffer && callbacks->map_gpuva && (!callbacks->create_paging || !callbacks->destroy_paging || !callbacks->free_gpuva)))return E_INVALIDARG;
    WDDM_IMAGE *owner=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*owner));
    if(!owner)return E_OUTOFMEMORY;
    owner->runtime_device=(HANDLE)runtime_device;owner->runtime_resource=(HANDLE)runtime_resource;
    owner->kernel_resource=kernel_resource;owner->allocation=allocation;owner->bytes=bytes;owner->associated=TRUE;
    owner->deallocate=(PFND3DDDI_DEALLOCATECB)callbacks->deallocate;
    owner->deallocate2=(PFND3DDDI_DEALLOCATE2CB)callbacks->deallocate2;
    if(buffer){
        owner->create_paging=(PFND3DDDI_CREATEPAGINGQUEUECB)callbacks->create_paging;
        owner->destroy_paging=(PFND3DDDI_DESTROYPAGINGQUEUECB)callbacks->destroy_paging;
        owner->map_gpuva=(PFND3DDDI_MAPGPUVIRTUALADDRESSCB)callbacks->map_gpuva;
        owner->free_gpuva=(PFND3DDDI_FREEGPUVIRTUALADDRESSCB)callbacks->free_gpuva;
        owner->wait_cpu=(PFND3DDDI_WAITFORSYNCHRONIZATIONOBJECTFROMCPUCB)callbacks->wait_cpu;
    }
    *output=(uintptr_t)owner;
    return owner->map_gpuva?map_buffer(owner,writable):S_OK;
}

HRESULT ql_dx12_wddm_open_native_buffer(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uintptr_t runtime_resource,uint32_t kernel_resource,
    uint32_t allocation,uint64_t bytes,uint32_t writable,uintptr_t *output)
{return open_allocation(callbacks,runtime_device,runtime_resource,kernel_resource,allocation,bytes,TRUE,writable,output);}
HRESULT ql_dx12_wddm_open_native_image(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uintptr_t runtime_resource,uint32_t kernel_resource,
    uint32_t allocation,uint64_t bytes,uintptr_t *output)
{return open_allocation(callbacks,runtime_device,runtime_resource,kernel_resource,allocation,bytes,FALSE,0,output);}

HRESULT ql_dx12_wddm_reserve_resource(const QLDX12_WDDM_RESOURCE_CALLBACKS *callbacks,
    uintptr_t runtime_device,uint64_t bytes,uintptr_t *output)
{
    if(!callbacks || !runtime_device || !output || !bytes || bytes>QLG_MAX_ALLOCATION_BYTES || bytes%65536)return E_INVALIDARG;
    if(!callbacks->reserve_gpuva || !callbacks->free_gpuva)return E_NOINTERFACE;
    WDDM_IMAGE *owner=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*owner));
    if(!owner)return E_OUTOFMEMORY;
    owner->runtime_device=(HANDLE)runtime_device;owner->bytes=bytes;owner->reserved=TRUE;
    owner->create_paging=(PFND3DDDI_CREATEPAGINGQUEUECB)callbacks->create_paging;
    owner->destroy_paging=(PFND3DDDI_DESTROYPAGINGQUEUECB)callbacks->destroy_paging;
    owner->map_gpuva=(PFND3DDDI_MAPGPUVIRTUALADDRESSCB)callbacks->map_gpuva;
    owner->free_gpuva=(PFND3DDDI_FREEGPUVIRTUALADDRESSCB)callbacks->free_gpuva;
    D3DDDI_RESERVEGPUVIRTUALADDRESS args={0};args.Size=bytes;
    HRESULT status=((PFND3DDDI_RESERVEGPUVIRTUALADDRESSCB)callbacks->reserve_gpuva)(owner->runtime_device,&args);
    if(status!=S_OK){HeapFree(GetProcessHeap(),0,owner);return FAILED(status)?status:E_FAIL;}
    owner->gpu_va=args.VirtualAddress;*output=(uintptr_t)owner;
    return owner->gpu_va && owner->gpu_va%65536==0 && bytes<=UINT64_MAX-owner->gpu_va?S_OK:E_FAIL;
}

/* Physical allocation ownership stays with the heap. The resource owns only
 * its reservation and paging queue; the caller pins both heaps during a remap. */
HRESULT ql_dx12_wddm_map_reserved_span(uintptr_t storage,uint64_t resource_offset,uint64_t bytes,
    uint32_t allocation,uint64_t offset,uint64_t allocation_bytes,uint32_t *accepted)
{
    WDDM_IMAGE *owner=(void*)storage;
    if(!accepted)return E_INVALIDARG;*accepted=0;
    if(!owner||!owner->reserved||!owner->gpu_va||!bytes||bytes%65536||resource_offset%65536||
        resource_offset>owner->bytes||bytes>owner->bytes-resource_offset||
        (allocation?offset%65536||offset>allocation_bytes||bytes>allocation_bytes-offset:offset||allocation_bytes))return E_INVALIDARG;
    HRESULT status=mapping_complete(owner);if(FAILED(status))return status;
    status=prepare_paging(owner);if(FAILED(status))return status;
    D3DDDI_MAPGPUVIRTUALADDRESS args={0};args.hPagingQueue=owner->paging_queue;
    args.BaseAddress=owner->gpu_va+resource_offset;args.hAllocation=allocation;
    args.OffsetInPages=offset/QLG_PAGE_BYTES;args.SizeInPages=bytes/QLG_PAGE_BYTES;
    if(allocation)args.Protection.Write=1;else args.Protection.Zero=1;
    status=owner->map_gpuva(owner->runtime_device,&args);
    if(status!=S_OK&&status!=E_PENDING)return FAILED(status)?status:E_FAIL;
    *accepted=1;owner->pending=status==E_PENDING;owner->pending_value=args.PagingFenceValue;
    if(args.VirtualAddress!=owner->gpu_va+resource_offset||(owner->pending&&!owner->pending_value)){
        owner->mapping_error=DXGI_ERROR_DEVICE_REMOVED;return owner->mapping_error;
    }
    return mapping_complete(owner);
}
HRESULT ql_dx12_wddm_map_reserved(uintptr_t storage,uint32_t allocation,
    uint64_t offset,uint64_t allocation_bytes,uint32_t *accepted)
{
    const WDDM_IMAGE *owner=(void*)storage;
    return ql_dx12_wddm_map_reserved_span(storage,0,owner?owner->bytes:0,allocation,offset,allocation_bytes,accepted);
}
HRESULT ql_dx12_wddm_poll_reserved(uintptr_t storage)
{
    WDDM_IMAGE *owner=(void *)storage;
    return owner && owner->reserved ? mapping_complete(owner) : E_INVALIDARG;
}

HRESULT ql_dx12_wddm_unbind_image(uintptr_t storage)
{
    WDDM_IMAGE *owner = (void *)storage;
    D3DDDICB_DEALLOCATE args = {0};
    HRESULT status;

    if (!owner) {
        return S_OK;
    }
    status=mapping_complete(owner);
    /* FreeGPUVA synchronously cancels pending mappings of this reservation.
     * Queue/resource pins already exclude rendering here; the borrowed heap
     * allocation stays alive until this exact free is acknowledged. */
    if (owner->gpu_va && (owner->reserved || !owner->pending)) {
        D3DDDICB_FREEGPUVIRTUALADDRESS free = {owner->gpu_va, owner->bytes};
        status = owner->free_gpuva(owner->runtime_device, &free);
        if (status != S_OK) return FAILED(status) ? status : DXGI_ERROR_WAS_STILL_DRAWING;
        owner->gpu_va = 0;
        owner->pending = FALSE;
    }
    if (owner->allocation || owner->associated) {
        /* Destruction of this exact allocation also retires its VA mapping.
         * This is the cancellation path for an unproven pending/invalid map;
         * do not free or report that mapping as completed beforehand. */
        if (owner->associated && owner->kernel_resource) {
            args.hResource = owner->runtime_resource;
            args.NumAllocations = 0;
            args.HandleList = NULL;
        } else {
            args.NumAllocations = 1;
            args.HandleList = &owner->allocation;
        }
        if (owner->deallocate2) {
            D3DDDICB_DEALLOCATE2 destroy = {0};
            destroy.NumAllocations = args.NumAllocations;
            destroy.HandleList = args.HandleList;
            destroy.hResource = args.hResource;
            /* The app has synchronized destruction and native leases retain
             * submitted work. Windows must release residency before returning. */
            destroy.Flags.AssumeNotInUse = 1;
            destroy.Flags.SynchronousDestroy = 1;
            status = owner->deallocate2(owner->runtime_device, &destroy);
        } else {
            /* Legacy diagnostic profiles may still use the pre-WDDM2 callback. */
            status = owner->deallocate(owner->runtime_device, &args);
        }
        if (status != S_OK) return FAILED(status) ? status : DXGI_ERROR_WAS_STILL_DRAWING;
        owner->allocation = 0;
        owner->kernel_resource = 0;
        owner->associated = FALSE;
        owner->gpu_va = 0;
    }
    if (owner->paging_queue) {
        const D3DDDI_DESTROYPAGINGQUEUE queue = {owner->paging_queue};
        status = owner->destroy_paging(owner->runtime_device, &queue);
        if (status != S_OK) return FAILED(status) ? status : DXGI_ERROR_WAS_STILL_DRAWING;
        owner->paging_queue = 0;
        owner->paging_value = NULL;
    }
    HeapFree(GetProcessHeap(), 0, owner);
    return S_OK;
}

D3DKMT_HANDLE ql_dx12_wddm_image_allocation(uintptr_t storage)
{
    const WDDM_IMAGE *owner = (const void *)storage;

    return owner ? owner->allocation : 0;
}

uint64_t ql_dx12_wddm_resource_gpuva(uintptr_t storage)
{
    const WDDM_IMAGE *owner = (const void *)storage;
    return owner && !owner->pending && SUCCEEDED(owner->mapping_error) ? owner->gpu_va : 0;
}
