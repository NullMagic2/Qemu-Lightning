/* SPDX-License-Identifier: MIT
 * Each baked pipeline owns its immutable Vulkan cache. Native full-object
 * serialization must additionally retain logical root/shader/state metadata. */
#pragma once
struct ql_pipeline_cache {
    VkDevice device;
    VkPipelineCache value;
    PFN_vkDestroyPipelineCache destroy;
    PFN_vkGetPipelineCacheData data;
};
static HRESULT ql_pipeline_cache_result(VkResult status){
    if(status==VK_ERROR_DEVICE_LOST)return DXGI_ERROR_DEVICE_REMOVED;
    if(status==VK_ERROR_OUT_OF_HOST_MEMORY||status==VK_ERROR_OUT_OF_DEVICE_MEMORY)return E_OUTOFMEMORY;
    return E_FAIL;
}
static HRESULT ql_pipeline_cache_prepare(VkDevice device,PFN_vkGetDeviceProcAddr get,const void *initial,SIZE_T bytes,struct ql_pipeline_cache *output){
    if(!device||!get||!output||(bytes&&!initial))return E_INVALIDARG;
    PFN_vkCreatePipelineCache create=(PFN_vkCreatePipelineCache)(uintptr_t)get(device,"vkCreatePipelineCache");
    PFN_vkDestroyPipelineCache destroy=(PFN_vkDestroyPipelineCache)(uintptr_t)get(device,"vkDestroyPipelineCache");
    PFN_vkGetPipelineCacheData data=(PFN_vkGetPipelineCacheData)(uintptr_t)get(device,"vkGetPipelineCacheData");
    if(!create||!destroy||!data)return E_NOINTERFACE;
    VkPipelineCacheCreateInfo info={.sType=VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO,.initialDataSize=bytes,.pInitialData=initial};VkPipelineCache cache=VK_NULL_HANDLE;
    VkResult status=create(device,&info,NULL,&cache);
    /* Vulkan cache output is undefined on failure; never destroy that value. */
    if(status!=VK_SUCCESS)return ql_pipeline_cache_result(status);
    if(!cache)return E_FAIL;
    *output=(struct ql_pipeline_cache){device,cache,destroy,data};return S_OK;
}
static void ql_pipeline_cache_destroy(struct ql_pipeline_cache *owner){
    if(owner->value){owner->destroy(owner->device,owner->value,NULL);owner->value=VK_NULL_HANDLE;}
}
/* The owner has no cache writers after pipeline construction. Short buffers
 * receive the required size without partial publication. */
static HRESULT ql_pipeline_cache_data(const struct ql_pipeline_cache *owner,SIZE_T *bytes,void *data){
    if(!owner||!owner->value||!bytes)return E_INVALIDARG;
    size_t required=0;VkResult status=owner->data(owner->device,owner->value,&required,NULL);
    if(status!=VK_SUCCESS)return ql_pipeline_cache_result(status);
    if(!data){*bytes=required;return S_OK;}
    if(*bytes<required){*bytes=required;return (HRESULT)0x887a0003u;}
    size_t actual=*bytes;status=owner->data(owner->device,owner->value,&actual,data);
    if(status!=VK_SUCCESS)return status==VK_INCOMPLETE?(HRESULT)0x887a0003u:ql_pipeline_cache_result(status);
    *bytes=actual;return S_OK;
}
