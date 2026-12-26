/* SPDX-License-Identifier: MIT
 * Pointer-free compiled shader component for native pipeline serialization.
 * Callers pin an immutable CPU shader payload. Vulkan state is always rebuilt
 * on the selected device; no module handle or function pointer is persisted. */

#include "shader_native_contract.h"
enum { SHADER_CACHE_MAGIC=0x31435351, SHADER_CACHE_VERSION=QL_SHADER_NATIVE_CACHE_VERSION, SHADER_CACHE_MAX_NATIVE=65536,
    SHADER_CACHE_HEADER=8, SHADER_CACHE_META=12+1+QL_SHADER_NATIVE_DESCRIPTOR_WINDOW_COUNT*6,
    SHADER_CACHE_CODE=(SHADER_CACHE_HEADER+SHADER_CACHE_META)*4 };
static UINT shader_cache_read(const BYTE *p){return (UINT)p[0]|((UINT)p[1]<<8)|((UINT)p[2]<<16)|((UINT)p[3]<<24);}
static void shader_cache_write(BYTE *p,UINT n){p[0]=(BYTE)n;p[1]=(BYTE)(n>>8);p[2]=(BYTE)(n>>16);p[3]=(BYTE)(n>>24);}
static uint64_t shader_cache_read64(const BYTE *p){return shader_cache_read(p)|((uint64_t)shader_cache_read(p+4)<<32);}
static void shader_cache_write64(BYTE *p,uint64_t n){shader_cache_write(p,(UINT)n);shader_cache_write(p+4,(UINT)(n>>32));}
static UINT shader_cache_checksum(const BYTE *p,SIZE_T bytes){UINT value=2166136261u;for(SIZE_T i=0;i<bytes;++i)if(i<28 || i>=32)value=(value^p[i])*16777619u;return value;}
HRESULT ql_dx12_shader_cache_data(uintptr_t handle,SIZE_T *bytes,void *data){
    const struct shader_comment *source=(const void*)handle;
    if(!source || !bytes || source->bytes>QL_SHADER_MAX_OUTPUT)return E_INVALIDARG;
    const SIZE_T required=SHADER_CACHE_CODE+source->bytes+source->native_metadata_bytes;
    if(!data){*bytes=required;return S_OK;}
    if(*bytes<required){*bytes=required;return (HRESULT)0x887a0003u;}
    BYTE *p=data;const UINT header[8]={SHADER_CACHE_MAGIC,SHADER_CACHE_VERSION,(UINT)required,(UINT)source->bytes,source->execution_model,SHADER_CACHE_META,(UINT)source->native_metadata_bytes,0};
    for(UINT i=0;i<8;++i)shader_cache_write(p+4*i,header[i]);
    const uint64_t masks[]={source->sampled_images,source->samplers,source->root_uniforms,source->storage_srvs,source->storage_uavs,source->buffer_bounds};
    SIZE_T at=32;for(UINT i=0;i<6;++i,at+=8)shader_cache_write64(p+at,masks[i]);
    shader_cache_write(p+at,source->rasterizer_discard?1:0);at+=4;
    for(UINT i=0;i<QL_SHADER_NATIVE_DESCRIPTOR_WINDOW_COUNT;++i,at+=24){const QLDX12_DESCRIPTOR_WINDOW *window=&source->windows[i];shader_cache_write(p+at,window->first);shader_cache_write(p+at+4,window->count);shader_cache_write64(p+at+8,window->bits[0]);shader_cache_write64(p+at+16,window->bits[1]);}
    for(SIZE_T i=0;i<source->bytes/4;++i)shader_cache_write(p+at+4*i,source->words[i]);
    if(source->native_metadata_bytes)CopyMemory(p+at+source->bytes,source->native_metadata,source->native_metadata_bytes);
    shader_cache_write(p+28,shader_cache_checksum(p,required));*bytes=required;return S_OK;
}
static BOOL shader_cache_header(const void *data,SIZE_T bytes){
    if(!data || bytes<SHADER_CACHE_CODE+20 || bytes>SHADER_CACHE_CODE+QL_SHADER_MAX_OUTPUT+SHADER_CACHE_MAX_NATIVE || bytes%4)return FALSE;
    const BYTE *p=data;const UINT version=shader_cache_read(p+4),code=shader_cache_read(p+12),native=shader_cache_read(p+24);
    return shader_cache_read(p)==SHADER_CACHE_MAGIC && version==SHADER_CACHE_VERSION && shader_cache_read(p+8)==bytes && code>=20 && code<=QL_SHADER_MAX_OUTPUT && code%4==0 && native<=SHADER_CACHE_MAX_NATIVE && native%4==0 && code+native==bytes-SHADER_CACHE_CODE && shader_cache_read(p+16)<=5 && shader_cache_read(p+20)==SHADER_CACHE_META && shader_cache_read(p+28)==shader_cache_checksum(p,bytes);
}
HRESULT ql_dx12_shader_cache_native_data(const void *data,SIZE_T bytes,const void **output,SIZE_T *native_bytes){
    if(!output || !native_bytes || !shader_cache_header(data,bytes))return E_INVALIDARG;
    const BYTE *p=data;*native_bytes=shader_cache_read(p+24);*output=p+SHADER_CACHE_CODE+shader_cache_read(p+12);return S_OK;
}
HRESULT ql_dx12_vk_shader_set_native_metadata(uintptr_t handle,const void *data,SIZE_T bytes){
    struct shader_owner *owner=(void*)handle;if(!owner || !data || !bytes || bytes>SHADER_CACHE_MAX_NATIVE || bytes%4)return E_INVALIDARG;
    BYTE *copy=HeapAlloc(GetProcessHeap(),0,bytes);if(!copy)return E_OUTOFMEMORY;CopyMemory(copy,data,bytes);
    if(owner->comment->native_metadata)HeapFree(GetProcessHeap(),0,owner->comment->native_metadata);
    owner->comment->native_metadata=copy;owner->comment->native_metadata_bytes=bytes;return S_OK;
}
HRESULT ql_dx12_vk_shader_cache_data(uintptr_t handle,SIZE_T *bytes,void *data){
    const struct shader_owner *owner=(const void*)handle;return owner?ql_dx12_shader_cache_data((uintptr_t)owner->comment,bytes,data):E_INVALIDARG;
}
HRESULT ql_dx12_shader_cache_restore_using(QLDX12_SHADER_RESTORE_CREATE create,uintptr_t context,const void *data,SIZE_T bytes,uintptr_t *output){
    if(!create || !output || !shader_cache_header(data,bytes))return E_INVALIDARG;
    const BYTE *p=data;const UINT code_bytes=shader_cache_read(p+12),stage=shader_cache_read(p+16),native=shader_cache_read(p+24);
    const BYTE *code=p+SHADER_CACHE_CODE;BOOL entry=FALSE;
    if(shader_cache_read(code)!=0x07230203 || !shader_cache_read(code+12) || shader_cache_read(code+16))return E_INVALIDARG;
    for(SIZE_T at=5;at<code_bytes/4;){UINT word=shader_cache_read(code+at*4),count=word>>16,op=word&65535;
        if(!count || count>code_bytes/4-at)return E_INVALIDARG;
        if(op==15){if(count<4 || shader_cache_read(code+(at+1)*4)!=stage)return E_INVALIDARG;entry=TRUE;}
        at+=count;
    }
    if(!entry)return E_INVALIDARG;
    uint64_t masks[6];SIZE_T at=32;for(UINT i=0;i<6;++i,at+=8)masks[i]=shader_cache_read64(p+at);
    UINT discard=shader_cache_read(p+at);at+=4;if(discard>1)return E_INVALIDARG;
    for(UINT i=0;i<QL_SHADER_NATIVE_DESCRIPTOR_WINDOW_COUNT;++i){const BYTE *record=p+at+i*24;UINT first=shader_cache_read(record),count=shader_cache_read(record+4);if(first>=128 || count>128)return E_INVALIDARG;}
    const SIZE_T window_bytes=256*sizeof(QLDX12_DESCRIPTOR_WINDOW);
    QLDX12_DESCRIPTOR_WINDOW *windows=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,window_bytes+code_bytes);if(!windows)return E_OUTOFMEMORY;
    for(UINT i=0;i<QL_SHADER_NATIVE_DESCRIPTOR_WINDOW_COUNT;++i,at+=24){windows[i].first=(uint16_t)shader_cache_read(p+at);windows[i].count=(uint16_t)shader_cache_read(p+at+4);windows[i].bits[0]=shader_cache_read64(p+at+8);windows[i].bits[1]=shader_cache_read64(p+at+16);}
    UINT *words=(void*)((BYTE*)windows+window_bytes);
    for(UINT i=0;i<code_bytes/4;++i)words[i]=shader_cache_read(code+4*i);
    uintptr_t owner=0;HRESULT status=create(context,words,code_bytes,&owner);
    if(SUCCEEDED(status))status=ql_dx12_vk_shader_set_resource_bindings(owner,masks);
    if(SUCCEEDED(status))status=ql_dx12_vk_shader_set_compute_bindings(owner,masks+4);
    if(SUCCEEDED(status))status=ql_dx12_vk_shader_set_descriptor_windows(owner,windows);
    HeapFree(GetProcessHeap(),0,windows);
    if(SUCCEEDED(status) && discard)status=ql_dx12_vk_shader_set_rasterizer_discard(owner,TRUE);
    if(SUCCEEDED(status) && native)status=ql_dx12_vk_shader_set_native_metadata(owner,p+SHADER_CACHE_CODE+code_bytes,native);
    if(FAILED(status)){if(owner)ql_dx12_vk_shader_destroy(owner);return status;}
    *output=owner;return S_OK;
}

struct shader_restore_context {VkDevice device;PFN_vkGetDeviceProcAddr get;};
static HRESULT shader_restore_create(uintptr_t context,const uint32_t *words,SIZE_T bytes,uintptr_t *output){const struct shader_restore_context *ctx=(const void*)context;return ql_dx12_vk_shader_create(ctx->device,ctx->get,words,bytes,output);}
HRESULT ql_dx12_vk_shader_restore(VkDevice device,PFN_vkGetDeviceProcAddr get,const void *data,SIZE_T bytes,uintptr_t *output){
    const struct shader_restore_context ctx={device,get};return ql_dx12_shader_cache_restore_using(shader_restore_create,(uintptr_t)&ctx,data,bytes,output);
}

HRESULT ql_dx12_vk_shader_execution_info(uintptr_t handle,UINT info[2]){const struct shader_owner *owner=(const void*)handle;if(!owner || !info)return E_INVALIDARG;info[0]=owner->execution_model;info[1]=(owner->stream_output_mask?1u:0u)|(owner->comment->rasterizer_discard?2u:0u);return S_OK;}
HRESULT ql_dx12_vk_shader_cached_bindings(uintptr_t handle,uint64_t usage[6]){const struct shader_owner *owner=(const void*)handle;return owner?ql_dx12_vk_shader_compute_bindings(handle,owner->device,usage):E_INVALIDARG;}
