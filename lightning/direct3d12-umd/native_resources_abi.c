/*
 * Module: lightning.direct3d12_umd.native_resources_abi
 * Purpose: Implement genuine heap/resource DDI signatures for an experimental subset.
 * Created: 2026-10-24
 * Architecture: Rust owns normalized admission and actual child/buffer/map lifetime.
 * The opt-in profile4 adds actual WDDM allocation association. Mandatory public tables and GPU VA remain gated.
 */
#include "native_resources.h"
#include "native_dispatch.h"
#include "graphics_policy.h"
#include "native_images.h"
extern HRESULT ql_dx12_native_resources_decode_open_buffer(uintptr_t device,uint64_t cookie,
    const QLG_NATIVE_BUFFER_ALLOCATION_DESC *description,uint32_t initial_state,
    QLDX12_NR_SHAPE *shape,QLDX12_BUFFER_SHARED_ALLOCATION *facts);
extern HRESULT ql_dx12_native_resources_open_buffer(uintptr_t,uint64_t,uintptr_t,uintptr_t,uintptr_t,
    const QLG_NATIVE_BUFFER_ALLOCATION_DESC *,uint32_t,uint32_t,uint32_t,QLDX12_NR_CREATED *);
extern HRESULT ql_dx12_native_resources_decode_open_image(uintptr_t,uint64_t,
    const QLG_NATIVE_IMAGE_ALLOCATION_DESC *,uint32_t,QLDX12_NI_HEAP *,QLDX12_NI_SHAPE *,QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *);
extern HRESULT ql_dx12_native_resources_open_image(uintptr_t,uint64_t,uintptr_t,uintptr_t,uintptr_t,
    const QLG_NATIVE_IMAGE_ALLOCATION_DESC *,uint32_t,uint32_t,uint32_t,QLDX12_NI_CREATED *);
_Static_assert(QLDX12_NR_MEMORY_L0 == D3D12DDI_MEMORY_POOL_L0, "native logical pool L0");
_Static_assert(QLDX12_NR_MEMORY_L1 == D3D12DDI_MEMORY_POOL_L1, "native logical pool L1");
_Static_assert(QLDX12_NR_CPU_NOT_AVAILABLE == D3D12DDI_CPU_PAGE_PROPERTY_NOT_AVAILABLE, "native CPU unavailable");
_Static_assert(QLDX12_NR_CPU_WRITE_BACK == D3D12DDI_CPU_PAGE_PROPERTY_WRITE_BACK, "native cached logical intent");
_Static_assert(QLDX12_NR_HEAP_BUFFERS == D3D12DDI_HEAP_FLAG_BUFFERS, "native buffer heap flag");
_Static_assert(QLDX12_NR_HEAP_RT_DS == D3D12DDI_HEAP_FLAG_RT_DS_TEXTURES, "native RT/DS heap flag");
_Static_assert(QLDX12_NR_HEAP_NON_RT_DS == D3D12DDI_HEAP_FLAG_NON_RT_DS_TEXTURES, "native sampled texture heap flag");
_Static_assert(QLDX12_NR_RESOURCE_BUFFER == D3D12DDI_RT_BUFFER, "native buffer resource type");
_Static_assert(QLDX12_NR_ROW_MAJOR == D3D12DDI_TL_ROW_MAJOR, "native buffer layout");
_Static_assert(QLDX12_NR_COPY_DEST == D3D12DDI_RESOURCE_STATE_COPY_DEST, "native copy destination state");
_Static_assert(QLDX12_NR_COPY_SOURCE == D3D12DDI_RESOURCE_STATE_COPY_SOURCE, "native copy source state");

static void resource_shape(const D3D12DDIARG_CREATERESOURCE_0003 *resource, QLDX12_NR_SHAPE *shape)
{
    shape->width = resource->Width;
    shape->resource_type = resource->ResourceType;
    shape->height = resource->Height;
    shape->depth = resource->DepthOrArraySize;
    shape->mips = resource->MipLevels;
    shape->format = resource->Format;
    shape->samples = resource->SampleDesc.Count;
    shape->quality = resource->SampleDesc.Quality;
    shape->layout = resource->Layout;
    shape->resource_flags = resource->Flags;
    shape->initial_state = resource->InitialResourceState;
    shape->row_layout = resource->pRowMajorLayout != NULL;
    shape->reuse = resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate != NULL ||
        resource->ReuseBufferGPUVA.BaseAddress.UMD.Offset != 0;
}

static BOOL alias_shape(D3D12DDI_HDEVICE device,const D3D12DDIARG_CREATERESOURCE_0003 *resource,QLDX12_NR_SHAPE *shape,uint64_t *device_cookie,uint64_t *parent_cookie)
{
    if(!resource || !resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate)return FALSE;
    resource_shape(resource,shape);
    return SUCCEEDED(ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,device_cookie)) &&
        SUCCEEDED(ql_dx12_native_cookie_for(resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,parent_cookie)) &&
        ql_dx12_native_resources_alias_valid((uintptr_t)device.pDrvPrivate,*device_cookie,(uintptr_t)resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate,*parent_cookie,resource->ReuseBufferGPUVA.BaseAddress.UMD.Offset,shape);
}
static HRESULT create_buffer_alias(D3D12DDI_HDEVICE device,D3D12DDI_HHEAP heap,const D3D12DDIARG_CREATERESOURCE_0003 *resource,const D3D12DDI_CLEAR_VALUES *clear,D3D12DDI_HRESOURCE result)
{
    QLDX12_NR_SHAPE shape={0};QLDX12_NR_CREATED created={0};uint64_t cookie,parent_cookie;
    if(heap.pDrvPrivate || clear || !alias_shape(device,resource,&shape,&cookie,&parent_cookie) ||
        !ql_dx12_native_storage_disjoint(result.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,resource,sizeof(*resource)))return E_INVALIDARG;
    HRESULT status=ql_dx12_native_resources_alias_create((uintptr_t)device.pDrvPrivate,cookie,(uintptr_t)resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate,parent_cookie,resource->ReuseBufferGPUVA.BaseAddress.UMD.Offset,(uintptr_t)result.pDrvPrivate,&shape,&created);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(result.pDrvPrivate,created.resource_cookie);
    return status;
}
HRESULT ql_dx12_r0_resources_retire_alias(D3D12DDI_HDEVICE device,D3D12DDI_HRESOURCE resource)
{
    uint64_t cookie,generation;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(resource.pDrvPrivate,QLDX12_NATIVE_KIND_RESOURCE,&generation);
    if(SUCCEEDED(status))status=ql_dx12_native_resources_retire((uintptr_t)device.pDrvPrivate,cookie,0,0,(uintptr_t)resource.pDrvPrivate,generation);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(resource.pDrvPrivate,0);
    return status;
}

static BOOL shape_for(const D3D12DDIARG_CREATEHEAP_0001 *heap,
    const D3D12DDIARG_CREATERESOURCE_0003 *resource, QLDX12_NR_SHAPE *shape, BOOL public_mode)
{
    if (heap == NULL || (resource == NULL && !public_mode)) {
        return FALSE;
    }

    shape->heap_bytes = heap->ByteSize;
    shape->alignment = heap->Alignment;
    shape->memory_pool = heap->MemoryPool;
    shape->cpu_page = heap->CPUPageProperty;
    shape->heap_flags = heap->Flags;
    shape->creation_node = heap->CreationNodeMask;
    shape->visible_node = heap->VisibleNodeMask;
    if(!resource)return ql_dx12_native_resources_valid_heap_shape(shape)!=0;
    resource_shape(resource, shape);
    if (public_mode && shape->heap_bytes == UINT64_MAX && resource->Width != 0 &&
        resource->Width <= UINT64_MAX - 0xFFFFULL) {
        shape->heap_bytes = (resource->Width + 0xFFFFULL) & ~0xFFFFULL;
    }
    if (public_mode && shape->heap_flags == (D3D12DDI_HEAP_FLAG_BUFFERS | 0x8u)) {
        shape->heap_flags = D3D12DDI_HEAP_FLAG_BUFFERS;
    }
    if (public_mode && shape->memory_pool == D3D12DDI_MEMORY_POOL_L0 &&
        shape->cpu_page == D3D12DDI_CPU_PAGE_PROPERTY_WRITE_COMBINE && shape->initial_state == 0) {
        shape->initial_state = D3D12DDI_RESOURCE_STATE_COPY_SOURCE;
    }
    return (public_mode ? ql_dx12_native_resources_valid_public_shape : ql_dx12_native_resources_valid_shape)(shape) != 0;
}

static D3D12DDI_HEAP_AND_RESOURCE_SIZES resource_sizes_mode(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATEHEAP_0001 *heap, const D3D12DDIARG_CREATERESOURCE_0003 *resource, BOOL public_mode)
{
    D3D12DDI_HEAP_AND_RESOURCE_SIZES sizes = {0};
    QLDX12_NR_SHAPE shape = {0};
    uint64_t cookie;

    if(public_mode && !heap){
        uint64_t parent_cookie;
        if(resource && !resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate){
            resource_shape(resource,&shape);
            if(SUCCEEDED(ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie)) &&
                ql_dx12_native_resources_reserved_valid((uintptr_t)device.pDrvPrivate,cookie,&shape))sizes.Resource=QLDX12_NATIVE_STORAGE_BYTES;
        }else if(alias_shape(device,resource,&shape,&cookie,&parent_cookie))sizes.Resource=QLDX12_NATIVE_STORAGE_BYTES;
        return sizes;
    }
    if (SUCCEEDED(ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &cookie)) &&
        shape_for(heap, resource, &shape, public_mode)) {
        sizes.Heap = QLDX12_NATIVE_STORAGE_BYTES;
        if(resource)sizes.Resource = QLDX12_NATIVE_STORAGE_BYTES;
    }

    return sizes;
}

D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_resources_private_sizes(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATEHEAP_0001 *heap, const D3D12DDIARG_CREATERESOURCE_0003 *resource)
{ return resource_sizes_mode(device, heap, resource, FALSE); }
D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_resources_public_sizes(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATEHEAP_0001 *heap, const D3D12DDIARG_CREATERESOURCE_0003 *resource)
{ return resource_sizes_mode(device, heap, resource, TRUE); }

D3D12DDI_HEAP_AND_RESOURCE_SIZES APIENTRY ql_dx12_r0_resources_open_sizes(
    D3D12DDI_HDEVICE device,const D3D12DDIARG_OPENHEAP_0003 *input)
{
    D3D12DDI_HEAP_AND_RESOURCE_SIZES sizes={0};
    QLG_NATIVE_BUFFER_ALLOCATION_DESC description;
    QLDX12_NR_SHAPE shape={0};QLDX12_BUFFER_SHARED_ALLOCATION facts={0};uint64_t cookie;
    if(!input || input->NumAllocations!=1 || !input->pOpenAllocationInfo ||
        !input->hKMResource.handle || input->PrivateDriverDataSize ||
        !input->pOpenAllocationInfo[0].hAllocation || !input->pOpenAllocationInfo[0].pPrivateDriverData ||
        FAILED(ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie)))return sizes;
    if(input->pOpenAllocationInfo[0].PrivateDriverDataSize==sizeof(QLG_NATIVE_IMAGE_ALLOCATION_DESC)) {
        QLG_NATIVE_IMAGE_ALLOCATION_DESC image;QLDX12_NI_HEAP image_heap;QLDX12_NI_SHAPE image_shape;QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION image_facts;
        CopyMemory(&image,input->pOpenAllocationInfo[0].pPrivateDriverData,sizeof(image));
        if(SUCCEEDED(ql_dx12_native_resources_decode_open_image((uintptr_t)device.pDrvPrivate,cookie,&image,
            input->InitialResourceState,&image_heap,&image_shape,&image_facts)))sizes.Heap=sizes.Resource=QLDX12_NATIVE_STORAGE_BYTES;
        return sizes;
    }
    if(input->pOpenAllocationInfo[0].PrivateDriverDataSize!=sizeof(description))return sizes;
    CopyMemory(&description,input->pOpenAllocationInfo[0].pPrivateDriverData,sizeof(description));
    if(SUCCEEDED(ql_dx12_native_resources_decode_open_buffer((uintptr_t)device.pDrvPrivate,cookie,
        &description,input->InitialResourceState,&shape,&facts))){
        sizes.Heap=QLDX12_NATIVE_STORAGE_BYTES;
        if(shape.width)sizes.Resource=QLDX12_NATIVE_STORAGE_BYTES;
    }
    return sizes;
}

HRESULT APIENTRY ql_dx12_r0_resources_open_pair(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_OPENHEAP_0003 *input,D3D12DDI_HHEAP heap,D3D12DDI_HRTRESOURCE runtime,D3D12DDI_HRESOURCE resource)
{
    QLG_NATIVE_BUFFER_ALLOCATION_DESC description;QLDX12_NR_CREATED created={0};uint64_t cookie;
    if(!input || input->NumAllocations!=1 || !input->pOpenAllocationInfo || !input->hKMResource.handle ||
        input->PrivateDriverDataSize || !input->pOpenAllocationInfo[0].hAllocation ||
        !input->pOpenAllocationInfo[0].pPrivateDriverData || !runtime.handle || !heap.pDrvPrivate ||
        !ql_dx12_native_storage_disjoint(heap.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,input,sizeof(*input)) ||
        (resource.pDrvPrivate && !ql_dx12_native_storage_disjoint(heap.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,resource.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES)))return E_INVALIDARG;
    if(input->pOpenAllocationInfo[0].PrivateDriverDataSize==sizeof(QLG_NATIVE_IMAGE_ALLOCATION_DESC)) {
        QLG_NATIVE_IMAGE_ALLOCATION_DESC image;QLDX12_NI_CREATED opened={0};
        if(!resource.pDrvPrivate)return E_INVALIDARG;
        CopyMemory(&image,input->pOpenAllocationInfo[0].pPrivateDriverData,sizeof(image));
        HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie);
        if(FAILED(status))return status;
        status=ql_dx12_native_resources_open_image((uintptr_t)device.pDrvPrivate,cookie,(uintptr_t)heap.pDrvPrivate,
            (uintptr_t)resource.pDrvPrivate,(uintptr_t)runtime.handle,&image,input->pOpenAllocationInfo[0].hAllocation,
            input->hKMResource.handle,input->InitialResourceState,&opened);
        if(SUCCEEDED(status)){ql_dx12_native_write_cookie(heap.pDrvPrivate,opened.heap_cookie);ql_dx12_native_write_cookie(resource.pDrvPrivate,opened.resource_cookie);}
        return status;
    }
    if(input->pOpenAllocationInfo[0].PrivateDriverDataSize!=sizeof(description))return E_INVALIDARG;
    CopyMemory(&description,input->pOpenAllocationInfo[0].pPrivateDriverData,sizeof(description));
    if((description.native.width!=0)!=(resource.pDrvPrivate!=NULL))return E_INVALIDARG;
    HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie);
    if(FAILED(status))return status;
    status=ql_dx12_native_resources_open_buffer((uintptr_t)device.pDrvPrivate,cookie,(uintptr_t)heap.pDrvPrivate,
        (uintptr_t)resource.pDrvPrivate,(uintptr_t)runtime.handle,&description,input->pOpenAllocationInfo[0].hAllocation,
        input->hKMResource.handle,input->InitialResourceState,&created);
    if(SUCCEEDED(status)){ql_dx12_native_write_cookie(heap.pDrvPrivate,created.heap_cookie);
        if(resource.pDrvPrivate)ql_dx12_native_write_cookie(resource.pDrvPrivate,created.resource_cookie);}
    return status;
}

static BOOL output_disjoint(void *output, const D3D12DDIARG_CREATEHEAP_0001 *heap,
    const D3D12DDIARG_CREATERESOURCE_0003 *resource)
{
    return output != NULL &&
        ql_dx12_native_storage_disjoint(output, QLDX12_NATIVE_STORAGE_BYTES, heap, sizeof(*heap)) &&
        ql_dx12_native_storage_disjoint(output, QLDX12_NATIVE_STORAGE_BYTES, resource, sizeof(*resource));
}

static HRESULT create_pair_mode(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATEHEAP_0001 *heap, D3D12DDI_HHEAP heap_handle, D3D12DDI_HRTRESOURCE runtime,
    const D3D12DDIARG_CREATERESOURCE_0003 *resource, const D3D12DDI_CLEAR_VALUES *clear,
    D3D12DDI_HRESOURCE resource_handle, BOOL public_mode)
{
    QLDX12_NR_SHAPE shape = {0};
    QLDX12_NR_CREATED created;
    uint64_t cookie;
    HRESULT status;

    if(public_mode && !heap){
        if(resource && !resource->ReuseBufferGPUVA.BaseAddress.UMD.hResource.pDrvPrivate){
            if(heap_handle.pDrvPrivate || clear || !ql_dx12_native_storage_disjoint(resource_handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,resource,sizeof(*resource)))return E_INVALIDARG;
            resource_shape(resource,&shape);
            status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&cookie);
            if(SUCCEEDED(status))status=ql_dx12_native_resources_reserve((uintptr_t)device.pDrvPrivate,cookie,(uintptr_t)resource_handle.pDrvPrivate,&shape,&created);
            if(SUCCEEDED(status))ql_dx12_native_write_cookie(resource_handle.pDrvPrivate,created.resource_cookie);
            return status;
        }
        return create_buffer_alias(device,heap_handle,resource,clear,resource_handle);
    }
    const BOOL heap_only=public_mode && !resource;
    if(heap_only){
        if(clear || !runtime.handle || resource_handle.pDrvPrivate || !shape_for(heap,NULL,&shape,TRUE) ||
           !ql_dx12_native_storage_disjoint(heap_handle.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,heap,sizeof(*heap)))return E_INVALIDARG;
    }else if (clear != NULL || runtime.handle == NULL || !shape_for(heap, resource, &shape, public_mode) ||
        !output_disjoint(heap_handle.pDrvPrivate, heap, resource) ||
        !output_disjoint(resource_handle.pDrvPrivate, heap, resource) ||
        !ql_dx12_native_storage_disjoint(heap_handle.pDrvPrivate, QLDX12_NATIVE_STORAGE_BYTES,
            resource_handle.pDrvPrivate, QLDX12_NATIVE_STORAGE_BYTES)) {
        return E_INVALIDARG;
    }

    status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &cookie);

    if (FAILED(status)) {
        return status;
    }

    if (public_mode) {
        status = ql_dx12_native_resources_create_public((uintptr_t)device.pDrvPrivate,cookie,
            (uintptr_t)heap_handle.pDrvPrivate,(uintptr_t)resource_handle.pDrvPrivate,(uintptr_t)runtime.handle,&shape,&created);
    } else {
        status = ql_dx12_native_resources_create((uintptr_t)device.pDrvPrivate,cookie,
            (uintptr_t)heap_handle.pDrvPrivate,(uintptr_t)resource_handle.pDrvPrivate,&shape,&created);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(heap_handle.pDrvPrivate, created.heap_cookie);
        if(resource_handle.pDrvPrivate)ql_dx12_native_write_cookie(resource_handle.pDrvPrivate, created.resource_cookie);
    }

    return status;
}

HRESULT APIENTRY ql_dx12_r0_resources_create_pair(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATEHEAP_0001 *heap, D3D12DDI_HHEAP heap_handle, D3D12DDI_HRTRESOURCE runtime,
    const D3D12DDIARG_CREATERESOURCE_0003 *resource, const D3D12DDI_CLEAR_VALUES *clear, D3D12DDI_HRESOURCE resource_handle)
{ return create_pair_mode(device, heap, heap_handle, runtime, resource, clear, resource_handle, FALSE); }
HRESULT APIENTRY ql_dx12_r0_resources_create_public_pair(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATEHEAP_0001 *heap, D3D12DDI_HHEAP heap_handle, D3D12DDI_HRTRESOURCE runtime,
    const D3D12DDIARG_CREATERESOURCE_0003 *resource, const D3D12DDI_CLEAR_VALUES *clear, D3D12DDI_HRESOURCE resource_handle)
{ return create_pair_mode(device, heap, heap_handle, runtime, resource, clear, resource_handle, TRUE); }

HRESULT APIENTRY ql_dx12_r0_resources_retire_pair(D3D12DDI_HDEVICE device, D3D12DDI_HHEAP heap, D3D12DDI_HRESOURCE resource)
{
    uint64_t device_cookie, heap_cookie, resource_cookie=0;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (FAILED(status)) {
        return status;
    }

    status = ql_dx12_native_cookie_for(heap.pDrvPrivate, QLDX12_NATIVE_KIND_HEAP, &heap_cookie);

    if (FAILED(status)) {
        return status;
    }

    if(resource.pDrvPrivate)status = ql_dx12_native_cookie_for(resource.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &resource_cookie);

    if (FAILED(status)) {
        return status;
    }

    status = ql_dx12_native_resources_retire((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)heap.pDrvPrivate, heap_cookie, (uintptr_t)resource.pDrvPrivate, resource_cookie);

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(heap.pDrvPrivate, 0);
        if(resource.pDrvPrivate)ql_dx12_native_write_cookie(resource.pDrvPrivate, 0);
    }

    return status;
}

static void APIENTRY destroy_pair(D3D12DDI_HDEVICE device, D3D12DDI_HHEAP heap, D3D12DDI_HRESOURCE resource)
{
    HRESULT status = ql_dx12_r0_resources_retire_pair(device, heap, resource);

    if (FAILED(status)) {
        ql_dx12_native_device_error(device, status);
    }
}

static HRESULT map_heap_mode(D3D12DDI_HDEVICE device, D3D12DDI_HHEAP heap, void **output, BOOL public_map)
{
    uint64_t device_cookie, heap_cookie;
    uintptr_t address;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (FAILED(status)) {
        return status;
    }

    status = ql_dx12_native_cookie_for(heap.pDrvPrivate, QLDX12_NATIVE_KIND_HEAP, &heap_cookie);

    if (FAILED(status)) {
        return status;
    }

    status = (public_map ? ql_dx12_native_resources_map_public : ql_dx12_native_resources_map)((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)heap.pDrvPrivate, heap_cookie, (uintptr_t)output, &address);

    if (SUCCEEDED(status)) {
        *output = (void *)address;
    }

    return status;
}

static HRESULT APIENTRY map_heap(D3D12DDI_HDEVICE device, D3D12DDI_HHEAP heap, void **output)
{
    return map_heap_mode(device, heap, output, FALSE);
}
HRESULT APIENTRY ql_dx12_r0_map_heap(D3D12DDI_HDEVICE device, D3D12DDI_HHEAP heap, void **output)
{
    return map_heap_mode(device, heap, output, TRUE);
}

static void APIENTRY unmap_heap(D3D12DDI_HDEVICE device, D3D12DDI_HHEAP heap)
{
    uint64_t device_cookie, heap_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(heap.pDrvPrivate, QLDX12_NATIVE_KIND_HEAP, &heap_cookie);
    }
    if (SUCCEEDED(status)) {
        status = ql_dx12_native_resources_unmap((uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)heap.pDrvPrivate, heap_cookie);
    }
    if (FAILED(status)) {
        ql_dx12_native_device_error(device, status);
    }
}

static HRESULT APIENTRY collect(D3D12DDI_HDEVICE device)
{
    uint64_t cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &cookie);

    if (FAILED(status)) {
        return status;
    }

    return ql_dx12_native_resources_collect((uintptr_t)device.pDrvPrivate, cookie);
}

static HRESULT APIENTRY query_extents(D3D12DDI_HDEVICE device, D3D12DDI_HRESOURCE resource,
    UINT bytes, QLDX12_NR_EXTENT *output)
{
    uint64_t device_cookie, resource_cookie;
    QLDX12_NR_EXTENT extent;
    HRESULT status;

    if (output == NULL || bytes != sizeof(extent) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(extent)) ||
        !ql_dx12_native_storage_disjoint(output, sizeof(extent), device.pDrvPrivate, QLDX12_NATIVE_STORAGE_BYTES) ||
        !ql_dx12_native_storage_disjoint(output, sizeof(extent), resource.pDrvPrivate, QLDX12_NATIVE_STORAGE_BYTES)) {
        return E_INVALIDARG;
    }

    status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (FAILED(status)) {
        return status;
    }

    status = ql_dx12_native_cookie_for(resource.pDrvPrivate, QLDX12_NATIVE_KIND_RESOURCE, &resource_cookie);

    if (FAILED(status)) {
        return status;
    }

    status = ql_dx12_native_resources_extent((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)resource.pDrvPrivate, resource_cookie, &extent);

    if (SUCCEEDED(status)) {
        *output = extent;
    }

    return status;
}

HRESULT ql_dx12_native_resource_functions(UINT version, UINT bytes, QLDX12_NATIVE_RESOURCE_FUNCTIONS *output)
{
    QLDX12_NATIVE_RESOURCE_FUNCTIONS functions = {
        QLDX12_NATIVE_RESOURCE_BUNDLE_VERSION, sizeof(functions),
        ql_dx12_r0_resources_private_sizes, ql_dx12_r0_resources_create_pair, destroy_pair, map_heap, unmap_heap,
        ql_dx12_r0_resources_retire_pair, collect, query_extents
    };

    if (version != QLDX12_NATIVE_RESOURCE_BUNDLE_VERSION || bytes != sizeof(functions) || output == NULL) {
        return E_INVALIDARG;
    }

    *output = functions;
    return S_OK;
}

/* Genuine allocation-info callback for the bounded committed copy-buffer path. */
void APIENTRY ql_dx12_r0_resources_allocation_info(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATERESOURCE_0003 *resource, D3D12DDI_RESOURCE_OPTIMIZATION_FLAGS flags,
    UINT64 alignment_restriction, UINT visible_node, D3D12DDI_RESOURCE_ALLOCATION_INFO *output)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    QLDX12_NR_ALLOCATION_REQUIREMENTS requirements;
    QLDX12_NR_SHAPE shape = {0};
    uint64_t cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate, QLDX12_NATIVE_KIND_DEVICE, &cookie);
    if (FAILED(status)) return;
    status = ql_dx12_native_callback_begin((uintptr_t)device.pDrvPrivate, cookie, &lease);
    if (FAILED(status)) return;
    status = E_INVALIDARG;
    if (resource && ql_dx12_r0_allocation_hints(flags) &&
        ql_dx12_native_output_available((uintptr_t)output, sizeof(*output)) &&
        ql_dx12_native_storage_disjoint(output, sizeof(*output), resource, sizeof(*resource))) {
        const D3D12DDIARG_CREATERESOURCE_0003 snapshot = *resource;
        resource_shape(&snapshot, &shape);
        uint64_t parent_cookie;
        if (!shape.reuse || alias_shape(device, &snapshot, &shape, &cookie, &parent_cookie)) {
            /* Placement changes the address, not the resource's size/alignment. */
            shape.reuse = 0;
            status = ql_dx12_native_resources_requirements((uintptr_t)device.pDrvPrivate, cookie,
                &shape, alignment_restriction, visible_node, &requirements);
        }
        if (SUCCEEDED(status)) {
            const D3D12DDI_RESOURCE_ALLOCATION_INFO info = {
                .ResourceDataSize = requirements.bytes, .ResourceDataAlignment = requirements.alignment,
                .Layout = D3D12DDI_TL_ROW_MAJOR,
            };
            *output = info;
        }
    }
    if (FAILED(status)) {
        ql_dx12_native_error_with_lease(&lease, status);
    } else ql_dx12_native_callback_end(&lease);
}

_Static_assert(D3D12DDI_RESOURCE_FLAG_0003_SHADER_RESOURCE==0x10,"official R0 shader-resource allocation flag");
