/*
 * Module: lightning.direct3d12_umd.native_pipelines_abi
 * Purpose: Normalize genuine unified R0 pipeline callbacks into Rust ownership.
 * Created: 2026-10-24
 * Architecture: This thin WDK shim observes genuine descriptor handles and keeps
 * VOID error callbacks pinned to their exact native device generation. Rust
 * validates shape and typed CS/root identity; backend C creates real pipelines.
 */
#include "native_pipelines.h"
#include "native_dispatch.h"
#include "native_graphics_pipelines.h"
#include <string.h>

/* Compute does not consume graphics-only scalar state. Presence of graphics
 * objects or render targets is outside this deliberately bounded private slice. */
static UINT graphics_state(const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    return args->hVertexShader.pDrvPrivate || args->hPixelShader.pDrvPrivate ||
        args->hDomainShader.pDrvPrivate || args->hHullShader.pDrvPrivate ||
        args->hGeometryShader.pDrvPrivate || args->hBlendState.pDrvPrivate ||
        args->hRasterizerState.pDrvPrivate || args->hDepthStencilState.pDrvPrivate ||
        args->hElementLayout.pDrvPrivate || args->NumRenderTargets != 0;
}

static HRESULT inputs(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args, uint64_t *device_cookie,
    uint64_t *root_cookie, uint64_t *shader_cookie)
{
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hRootSignature.pDrvPrivate,
            QLDX12_NATIVE_KIND_ROOT_SIGNATURE, root_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hComputeShader.pDrvPrivate,
            QLDX12_NATIVE_KIND_SHADER, shader_cookie);
    }

    return status;
}

static SIZE_T APIENTRY pipeline_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    D3D12DDIARG_CREATE_PIPELINE_STATE_0001 snapshot;
    uint64_t device_cookie, root_cookie, shader_cookie;

    if (!args) {
        return 0;
    }

    snapshot = *args;

    if (FAILED(inputs(device, &snapshot, &device_cookie, &root_cookie, &shader_cookie))) {
        return 0;
    }

    return ql_dx12_native_compute_pipeline_size((uintptr_t)device.pDrvPrivate, device_cookie,
        (uintptr_t)snapshot.hRootSignature.pDrvPrivate, root_cookie,
        (uintptr_t)snapshot.hComputeShader.pDrvPrivate, shader_cookie,
        snapshot.NodeMask, graphics_state(&snapshot));
}

static HRESULT APIENTRY pipeline_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    D3D12DDIARG_CREATE_PIPELINE_STATE_0001 snapshot;
    uint64_t device_cookie, root_cookie, shader_cookie, cookie;
    HRESULT status;

    if (!args) {
        return E_INVALIDARG;
    }

    snapshot = *args;

    if (!ql_dx12_native_storage_disjoint(snapshot.hDrvPipelineState.pDrvPrivate,
            QLDX12_NATIVE_STORAGE_BYTES, args, sizeof(*args))) {
        return E_INVALIDARG;
    }

    status = inputs(device, &snapshot, &device_cookie, &root_cookie, &shader_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_compute_pipeline_create_owned((uintptr_t)device.pDrvPrivate,
            device_cookie, (uintptr_t)snapshot.hRootSignature.pDrvPrivate, root_cookie,
            (uintptr_t)snapshot.hComputeShader.pDrvPrivate, shader_cookie,
            (uintptr_t)snapshot.hDrvPipelineState.pDrvPrivate, snapshot.NodeMask,
            graphics_state(&snapshot), &cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(snapshot.hDrvPipelineState.pDrvPrivate, cookie);
    }

    return status;
}

static HRESULT APIENTRY pipeline_retire(D3D12DDI_HDEVICE device, D3D12DDI_HPIPELINESTATE pipeline)
{
    uint64_t device_cookie, pipeline_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(pipeline.pDrvPrivate,
            QLDX12_NATIVE_KIND_PIPELINE_STATE, &pipeline_cookie);
    }

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_compute_pipeline_retire((uintptr_t)device.pDrvPrivate,
            device_cookie, (uintptr_t)pipeline.pDrvPrivate, pipeline_cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(pipeline.pDrvPrivate, 0);
    }

    return status;
}

static void APIENTRY pipeline_destroy(D3D12DDI_HDEVICE device, D3D12DDI_HPIPELINESTATE pipeline)
{
    QLDX12_NATIVE_CALLBACK_LEASE lease = {0};
    uint64_t device_cookie;
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, &device_cookie);

    if (FAILED(status) || FAILED(ql_dx12_native_callback_begin(
            (uintptr_t)device.pDrvPrivate, device_cookie, &lease))) {
        return;
    }

    status = pipeline_retire(device, pipeline);

    if (FAILED(status)) {
        ql_dx12_native_error_with_lease(&lease, status);
    } else {
        ql_dx12_native_callback_end(&lease);
    }
}

HRESULT ql_dx12_native_pipeline_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_PIPELINE_FUNCTIONS *output)
{
    QLDX12_NATIVE_PIPELINE_FUNCTIONS functions;

    if (version != QLDX12_NP_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NP_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivatePipelineStateSize = pipeline_size;
    functions.CreatePipelineState = pipeline_create;
    functions.DestroyPipelineState = pipeline_destroy;
    functions.RetirePipelineState = pipeline_retire;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}

/* The genuine R0 pipeline descriptor has no cached blob or flags member. Later
 * revision-only fields are deliberately not invented at this ABI boundary. */
static HRESULT graphics_inputs(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args, uint64_t *device_cookie,
    QLDX12_NATIVE_GRAPHICS_REQUEST *request)
{
    HRESULT status = ql_dx12_native_cookie_for(device.pDrvPrivate,
        QLDX12_NATIVE_KIND_DEVICE, device_cookie);

    memset(request, 0, sizeof(*request));
    request->root = (uintptr_t)args->hRootSignature.pDrvPrivate;

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hRootSignature.pDrvPrivate,
            QLDX12_NATIVE_KIND_ROOT_SIGNATURE, &request->root_cookie);
    }

    request->vertex = (uintptr_t)args->hVertexShader.pDrvPrivate;

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hVertexShader.pDrvPrivate,
            QLDX12_NATIVE_KIND_SHADER, &request->vertex_cookie);
    }

    request->pixel = (uintptr_t)args->hPixelShader.pDrvPrivate;

    if (SUCCEEDED(status) && request->pixel) {
        status = ql_dx12_native_cookie_for(args->hPixelShader.pDrvPrivate,
            QLDX12_NATIVE_KIND_SHADER, &request->pixel_cookie);
    }

    request->blend = (uintptr_t)args->hBlendState.pDrvPrivate;

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hBlendState.pDrvPrivate,
            QLDX12_NATIVE_KIND_BLEND_STATE, &request->blend_cookie);
    }

    request->rasterizer = (uintptr_t)args->hRasterizerState.pDrvPrivate;

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hRasterizerState.pDrvPrivate,
            QLDX12_NATIVE_KIND_RASTERIZER_STATE, &request->rasterizer_cookie);
    }

    request->depth_stencil = (uintptr_t)args->hDepthStencilState.pDrvPrivate;

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_cookie_for(args->hDepthStencilState.pDrvPrivate,
            QLDX12_NATIVE_KIND_DEPTH_STENCIL_STATE, &request->depth_stencil_cookie);
    }

    request->input_layout = (uintptr_t)args->hElementLayout.pDrvPrivate;

    if (SUCCEEDED(status) && request->input_layout) {
        status = ql_dx12_native_cookie_for(args->hElementLayout.pDrvPrivate,
            QLDX12_NATIVE_KIND_ELEMENT_LAYOUT, &request->input_layout_cookie);
    }

    request->geometry=(uintptr_t)args->hGeometryShader.pDrvPrivate;
    if(SUCCEEDED(status) && request->geometry)status=ql_dx12_native_cookie_for(args->hGeometryShader.pDrvPrivate,QLDX12_NATIVE_KIND_SHADER,&request->geometry_cookie);
    request->hull=(uintptr_t)args->hHullShader.pDrvPrivate;request->domain=(uintptr_t)args->hDomainShader.pDrvPrivate;
    if(SUCCEEDED(status) && request->hull)status=ql_dx12_native_cookie_for(args->hHullShader.pDrvPrivate,QLDX12_NATIVE_KIND_SHADER,&request->hull_cookie);
    if(SUCCEEDED(status) && request->domain)status=ql_dx12_native_cookie_for(args->hDomainShader.pDrvPrivate,QLDX12_NATIVE_KIND_SHADER,&request->domain_cookie);
    request->node_mask = args->NodeMask;
    request->unsupported_shaders = args->hComputeShader.pDrvPrivate != NULL;
    request->sample_mask = args->SampleMask;
    request->strip_cut = args->IBStripCutValue;
    request->topology = args->PrimitiveTopologyType;
    request->render_target_count = args->NumRenderTargets;
    request->render_target_format = args->NumRenderTargets ? args->RTVFormats[0] : DXGI_FORMAT_UNKNOWN;
    for(UINT i=1;i<args->NumRenderTargets && i<8;++i)request->render_target_format_tail[i-1]=args->RTVFormats[i];
    request->depth_format = args->DSVFormat;
    request->sample_count = args->SampleDesc.Count;
    request->sample_quality = args->SampleDesc.Quality;
    return status;
}

static SIZE_T APIENTRY graphics_pipeline_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    D3D12DDIARG_CREATE_PIPELINE_STATE_0001 snapshot;
    QLDX12_NATIVE_GRAPHICS_REQUEST request;
    uint64_t device_cookie;

    if (!args) {
        return 0;
    }

    snapshot = *args;

    if (FAILED(graphics_inputs(device, &snapshot, &device_cookie, &request))) {
        return 0;
    }

    return ql_dx12_native_graphics_pipeline_size((uintptr_t)device.pDrvPrivate,
        device_cookie, &request);
}

static HRESULT APIENTRY graphics_pipeline_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    D3D12DDIARG_CREATE_PIPELINE_STATE_0001 snapshot;
    QLDX12_NATIVE_GRAPHICS_REQUEST request;
    uint64_t device_cookie, cookie;
    HRESULT status;

    if (!args) {
        return E_INVALIDARG;
    }

    snapshot = *args;

    if (!ql_dx12_native_storage_disjoint(snapshot.hDrvPipelineState.pDrvPrivate,
            QLDX12_NATIVE_STORAGE_BYTES, args, sizeof(*args))) {
        return E_INVALIDARG;
    }

    status = graphics_inputs(device, &snapshot, &device_cookie, &request);

    if (SUCCEEDED(status)) {
        status = ql_dx12_native_graphics_pipeline_create_owned(
            (uintptr_t)device.pDrvPrivate, device_cookie,
            (uintptr_t)snapshot.hDrvPipelineState.pDrvPrivate, &request, &cookie);
    }

    if (SUCCEEDED(status)) {
        ql_dx12_native_write_cookie(snapshot.hDrvPipelineState.pDrvPrivate, cookie);
    }

    return status;
}

HRESULT ql_dx12_native_graphics_pipeline_functions(UINT version, UINT bytes,
    QLDX12_NATIVE_GRAPHICS_PIPELINE_FUNCTIONS *output)
{
    QLDX12_NATIVE_GRAPHICS_PIPELINE_FUNCTIONS functions;

    if (version != QLDX12_NP_GRAPHICS_BUNDLE_VERSION || bytes != sizeof(functions) ||
        !ql_dx12_native_output_available((uintptr_t)output, sizeof(functions))) {
        return E_INVALIDARG;
    }

    memset(&functions, 0, sizeof(functions));
    functions.version = QLDX12_NP_GRAPHICS_BUNDLE_VERSION;
    functions.bytes = sizeof(functions);
    functions.CalcPrivatePipelineStateSize = graphics_pipeline_size;
    functions.CreatePipelineState = graphics_pipeline_create;
    functions.DestroyPipelineState = pipeline_destroy;
    functions.RetirePipelineState = pipeline_retire;
    memcpy(output, &functions, sizeof(functions));
    return S_OK;
}


static SIZE_T APIENTRY r0_pipeline_size(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    if (args && args->hComputeShader.pDrvPrivate) {
        return pipeline_size(device, args);
    }
    return graphics_pipeline_size(device, args);
}

static HRESULT APIENTRY r0_pipeline_create(D3D12DDI_HDEVICE device,
    const D3D12DDIARG_CREATE_PIPELINE_STATE_0001 *args)
{
    if (args && args->hComputeShader.pDrvPrivate) {
        return pipeline_create(device, args);
    }
    return graphics_pipeline_create(device, args);
}

static HRESULT APIENTRY retrieve_shader_comment(D3D12DDI_HDEVICE device,D3D12DDI_HPIPELINESTATE pipeline,WCHAR *buffer,SIZE_T *characters){
    if(!characters || (uintptr_t)characters%sizeof(SIZE_T) || !ql_dx12_native_u32_range_available((uintptr_t)characters,sizeof(*characters)))return E_INVALIDARG;
    if(buffer && *characters && (*characters>SIZE_MAX/sizeof(WCHAR) || !ql_dx12_native_utf16_range_available((uintptr_t)buffer,*characters*sizeof(WCHAR)) || !ql_dx12_native_storage_disjoint(buffer,*characters*sizeof(WCHAR),characters,sizeof(*characters))))return E_INVALIDARG;
    uint64_t device_cookie,pipeline_cookie;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&device_cookie);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(pipeline.pDrvPrivate,QLDX12_NATIVE_KIND_PIPELINE_STATE,&pipeline_cookie);
    return SUCCEEDED(status)?ql_dx12_native_pipeline_comment((uintptr_t)device.pDrvPrivate,device_cookie,(uintptr_t)pipeline.pDrvPrivate,pipeline_cookie,buffer,characters):status;
}

static HRESULT APIENTRY serialize_object(D3D12DDI_HDEVICE,D3D12DDI_HANDLETYPE,HANDLE,SIZE_T*,const UINT**);
static void APIENTRY destroy_serialization(D3D12DDI_HDEVICE,SIZE_T,const UINT*);
static SIZE_T APIENTRY deserialized_size(D3D12DDI_HDEVICE,D3D12DDI_HANDLETYPE,SIZE_T,const UINT*);
static HRESULT APIENTRY create_deserialized(D3D12DDI_HDEVICE,D3D12DDI_HANDLETYPE,SIZE_T,const UINT*,void*,void*);
void ql_dx12_native_r0_core_pipelines(D3D12DDI_DEVICE_FUNCS_CORE_0003 *table)
{
    table->pfnCalcPrivatePipelineStateSize = r0_pipeline_size;
    table->pfnCreatePipelineState = r0_pipeline_create;
    table->pfnDestroyPipelineState = pipeline_destroy;
    table->pfnRetrieveShaderComment = retrieve_shader_comment;
    table->pfnSerializeObject=serialize_object;
    table->pfnDestroyObjectSerialization=destroy_serialization;
    table->pfnCalcPrivateDeserializedObjectSize=deserialized_size;
    table->pfnCreateDeserializedObject=create_deserialized;
}

__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalSaveNativePipelineRecipe(D3D12DDI_HDEVICE device,D3D12DDI_HPIPELINESTATE pipeline,UINT *buffer,SIZE_T *bytes){
    if(!bytes || (uintptr_t)bytes%sizeof(SIZE_T) || !ql_dx12_native_u32_range_available((uintptr_t)bytes,sizeof(*bytes)))return E_INVALIDARG;
    if(buffer && *bytes && (!ql_dx12_native_u32_range_available((uintptr_t)buffer,*bytes) || !ql_dx12_native_storage_disjoint(buffer,*bytes,bytes,sizeof(*bytes))))return E_INVALIDARG;
    uint64_t dc,pc;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(pipeline.pDrvPrivate,QLDX12_NATIVE_KIND_PIPELINE_STATE,&pc);
    return SUCCEEDED(status)?ql_dx12_native_pipeline_recipe_write((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)pipeline.pDrvPrivate,pc,buffer,bytes):status;
}
__declspec(dllexport) HRESULT APIENTRY QemuLightningInternalRestoreNativePipelineRecipe(D3D12DDI_HDEVICE device,D3D12DDI_HROOTSIGNATURE root,D3D12DDI_HPIPELINESTATE pipeline,const D3D12DDI_HSHADER stage_handles[6],const UINT *buffer,SIZE_T bytes){
    if(!buffer || bytes<32 || !stage_handles || !ql_dx12_native_u32_range_available((uintptr_t)buffer,bytes) || !ql_dx12_native_storage_disjoint(pipeline.pDrvPrivate,QLDX12_NATIVE_STORAGE_BYTES,buffer,bytes))return E_INVALIDARG;
    const UINT stages=buffer[4];uintptr_t keys[6]={0};uint64_t cookies[6]={0},dc,rc,cookie;
    HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(root.pDrvPrivate,QLDX12_NATIVE_KIND_ROOT_SIGNATURE,&rc);
    for(UINT i=0;i<6 && SUCCEEDED(status);++i)if(stages&(1u<<i)){keys[i]=(uintptr_t)stage_handles[i].pDrvPrivate;status=ql_dx12_native_cookie_for(stage_handles[i].pDrvPrivate,QLDX12_NATIVE_KIND_SHADER,&cookies[i]);}
    if(SUCCEEDED(status))status=ql_dx12_native_pipeline_recipe_restore((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)root.pDrvPrivate,rc,(uintptr_t)pipeline.pDrvPrivate,buffer,bytes,keys,cookies,&cookie);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(pipeline.pDrvPrivate,cookie);return status;
}

static HRESULT APIENTRY serialize_object(D3D12DDI_HDEVICE device,D3D12DDI_HANDLETYPE type,HANDLE object,SIZE_T *bytes,const UINT **blob){
    if(type!=D3D12DDI_HT_PIPELINE_STATE || !bytes || !blob || (uintptr_t)bytes%sizeof(SIZE_T) || (uintptr_t)blob%sizeof(void*) || !ql_dx12_native_u32_range_available((uintptr_t)bytes,sizeof(*bytes)) || !ql_dx12_native_u32_range_available((uintptr_t)blob,sizeof(*blob)) || !ql_dx12_native_storage_disjoint(bytes,sizeof(*bytes),blob,sizeof(*blob)))return E_INVALIDARG;
    uint64_t dc,pc;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(SUCCEEDED(status))status=ql_dx12_native_cookie_for(object,QLDX12_NATIVE_KIND_PIPELINE_STATE,&pc);
    return SUCCEEDED(status)?ql_dx12_native_pipeline_blob_export((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)object,pc,(const void**)blob,bytes):status;
}
static void APIENTRY destroy_serialization(D3D12DDI_HDEVICE device,SIZE_T bytes,const UINT *blob){
    uint64_t dc;QLDX12_NATIVE_CALLBACK_LEASE lease={0};HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(FAILED(status) || FAILED(ql_dx12_native_callback_begin((uintptr_t)device.pDrvPrivate,dc,&lease)))return;
    status=ql_dx12_native_pipeline_blob_destroy((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)blob,bytes);
    if(FAILED(status))ql_dx12_native_error_with_lease(&lease,status);else ql_dx12_native_callback_end(&lease);
}
static SIZE_T APIENTRY deserialized_size(D3D12DDI_HDEVICE device,D3D12DDI_HANDLETYPE type,SIZE_T bytes,const UINT *blob){
    uint64_t dc;if(type!=D3D12DDI_HT_PIPELINE_STATE || !blob || !ql_dx12_native_u32_range_available((uintptr_t)blob,bytes) || FAILED(ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc)))return 0;
    return ql_dx12_native_pipeline_blob_size((uintptr_t)device.pDrvPrivate,dc,blob,bytes);
}
static HRESULT APIENTRY create_deserialized(D3D12DDI_HDEVICE device,D3D12DDI_HANDLETYPE type,SIZE_T bytes,const UINT *blob,void *object,void *runtime){
    (void)runtime;if(type!=D3D12DDI_HT_PIPELINE_STATE || !blob || !ql_dx12_native_u32_range_available((uintptr_t)blob,bytes) || !ql_dx12_native_storage_disjoint(object,QLDX12_NATIVE_STORAGE_BYTES,blob,bytes))return E_INVALIDARG;
    uint64_t dc,cookie;HRESULT status=ql_dx12_native_cookie_for(device.pDrvPrivate,QLDX12_NATIVE_KIND_DEVICE,&dc);
    if(SUCCEEDED(status))status=ql_dx12_native_pipeline_blob_import((uintptr_t)device.pDrvPrivate,dc,(uintptr_t)object,blob,bytes,&cookie);
    if(SUCCEEDED(status))ql_dx12_native_write_cookie(object,cookie);return status;
}
