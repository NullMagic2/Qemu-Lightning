/* Private GPU predicate snapshots. Every SetPredication gets distinct storage;
 * replay creates fresh snapshots and retirement follows the command receipt. */
#pragma once
#include "backend_predicate_code.h"
struct ms_copy;
struct predicate_entry {uintptr_t owner;VkBuffer buffer;VkDescriptorSet set;uintptr_t copy_owner;VkBuffer copy_buffer;VkDeviceAddress copy_address;uint64_t copy_span;struct ms_copy *multisample;};
struct query_split_batch;
struct predicate_batch {
    struct query_split_batch *query_splits;
    VkDevice device;PFN_vkGetDeviceProcAddr get;
    VkDescriptorSetLayout set_layout;VkPipelineLayout layout,buffer_layout;VkPipeline pipeline,buffer_pipeline;VkDescriptorPool pool;
    PFN_vkCmdPushConstants push;
    uint32_t count;struct predicate_entry *entries;
    PFN_vkCmdBeginConditionalRenderingEXT begin;PFN_vkCmdEndConditionalRenderingEXT end;
    PFN_vkCmdBindPipeline bind;PFN_vkCmdBindDescriptorSets sets;PFN_vkCmdDispatch dispatch;
    PFN_vkCmdCopyBuffer copy;PFN_vkCmdPipelineBarrier2 barrier;
};
#include "backend_predicated_buffers.h"
#include "backend_predicated_textures.h"
#include "backend_predicated_images.h"
#include "backend_predicated_ms_images.h"
#include "backend_query_splits.h"
static void predicate_destroy(struct predicate_batch *batch){
    if(!batch)return;
    VkDevice d=batch->device;
    query_splits_destroy(batch);
    if(batch->pool)((PFN_vkDestroyDescriptorPool)(uintptr_t)batch->get(d,"vkDestroyDescriptorPool"))(d,batch->pool,NULL);
    if(batch->buffer_pipeline)((PFN_vkDestroyPipeline)(uintptr_t)batch->get(d,"vkDestroyPipeline"))(d,batch->buffer_pipeline,NULL);
    if(batch->buffer_layout)((PFN_vkDestroyPipelineLayout)(uintptr_t)batch->get(d,"vkDestroyPipelineLayout"))(d,batch->buffer_layout,NULL);
    if(batch->pipeline)((PFN_vkDestroyPipeline)(uintptr_t)batch->get(d,"vkDestroyPipeline"))(d,batch->pipeline,NULL);
    if(batch->layout)((PFN_vkDestroyPipelineLayout)(uintptr_t)batch->get(d,"vkDestroyPipelineLayout"))(d,batch->layout,NULL);
    if(batch->set_layout)((PFN_vkDestroyDescriptorSetLayout)(uintptr_t)batch->get(d,"vkDestroyDescriptorSetLayout"))(d,batch->set_layout,NULL);
    if(batch->entries){for(UINT i=0;i<batch->count;++i){if(batch->entries[i].multisample)multisample_copy_destroy(batch,batch->entries[i].multisample);if(batch->entries[i].owner)ql_dx12_buffer_destroy(batch->entries[i].owner);if(batch->entries[i].copy_owner)ql_dx12_buffer_destroy(batch->entries[i].copy_owner);}HeapFree(GetProcessHeap(),0,batch->entries);}
    HeapFree(GetProcessHeap(),0,batch);
}
static HRESULT predicate_prepare(VkDevice device,PFN_vkGetDeviceProcAddr get,UINT count,const QLDX12_GRAPHICS_STEP *steps,struct predicate_batch **output){
    UINT snapshots=0;for(UINT i=0;i<count;++i)if(steps[i].work.kind==QLDX12_NC_PREDICATE_SET&&steps[i].predicate_source)++snapshots;
    *output=NULL;BOOL buffer_helpers=FALSE;for(UINT i=0;i<count;++i)buffer_helpers|=predicate_buffer_step(&steps[i])||predicate_texture_step(&steps[i])||predicate_image_step(&steps[i]);if(!snapshots&&!buffer_helpers&&!query_virtual_required(count,steps))return S_OK;
    struct predicate_batch *b=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*b));if(!b)return E_OUTOFMEMORY;
    b->device=device;b->get=get;b->count=count;HRESULT status=E_NOINTERFACE;VkShaderModule module=VK_NULL_HANDLE;
    if(!snapshots){
        b->bind=(PFN_vkCmdBindPipeline)(uintptr_t)get(device,"vkCmdBindPipeline");b->dispatch=(PFN_vkCmdDispatch)(uintptr_t)get(device,"vkCmdDispatch");b->copy=(PFN_vkCmdCopyBuffer)(uintptr_t)get(device,"vkCmdCopyBuffer");b->barrier=(PFN_vkCmdPipelineBarrier2)(uintptr_t)get(device,"vkCmdPipelineBarrier2");
        b->entries=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)count*sizeof(*b->entries));
        if(!b->entries){predicate_destroy(b);return E_OUTOFMEMORY;}
        if(b->bind&&b->dispatch&&b->copy&&b->barrier){status=predicate_buffers_prepare(b,count,steps);if(SUCCEEDED(status))status=predicate_textures_prepare(b,count,steps);if(SUCCEEDED(status))status=predicate_images_prepare(b,count,steps);if(SUCCEEDED(status))status=multisample_copies_prepare(b,count,steps);if(SUCCEEDED(status))status=query_splits_prepare(b,count,steps);}
        if(FAILED(status)){predicate_destroy(b);return status;}*output=b;return S_OK;
    }
#define PGET(type,name) type name=(type)(uintptr_t)get(device,#name);if(!name)goto done
    PGET(PFN_vkCreateDescriptorSetLayout,vkCreateDescriptorSetLayout);PGET(PFN_vkDestroyDescriptorSetLayout,vkDestroyDescriptorSetLayout);
    PGET(PFN_vkCreatePipelineLayout,vkCreatePipelineLayout);PGET(PFN_vkDestroyPipelineLayout,vkDestroyPipelineLayout);
    PGET(PFN_vkCreateShaderModule,vkCreateShaderModule);PGET(PFN_vkDestroyShaderModule,vkDestroyShaderModule);
    PGET(PFN_vkCreateComputePipelines,vkCreateComputePipelines);PGET(PFN_vkDestroyPipeline,vkDestroyPipeline);
    PGET(PFN_vkCreateDescriptorPool,vkCreateDescriptorPool);PGET(PFN_vkDestroyDescriptorPool,vkDestroyDescriptorPool);
    PGET(PFN_vkAllocateDescriptorSets,vkAllocateDescriptorSets);PGET(PFN_vkUpdateDescriptorSets,vkUpdateDescriptorSets);
#undef PGET
#define PCMD(field,type,name) b->field=(type)(uintptr_t)get(device,name);if(!b->field)goto done
    PCMD(begin,PFN_vkCmdBeginConditionalRenderingEXT,"vkCmdBeginConditionalRenderingEXT");PCMD(end,PFN_vkCmdEndConditionalRenderingEXT,"vkCmdEndConditionalRenderingEXT");
    PCMD(bind,PFN_vkCmdBindPipeline,"vkCmdBindPipeline");PCMD(sets,PFN_vkCmdBindDescriptorSets,"vkCmdBindDescriptorSets");PCMD(dispatch,PFN_vkCmdDispatch,"vkCmdDispatch");PCMD(copy,PFN_vkCmdCopyBuffer,"vkCmdCopyBuffer");PCMD(barrier,PFN_vkCmdPipelineBarrier2,"vkCmdPipelineBarrier2");
#undef PCMD
    b->entries=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)count*sizeof(*b->entries));if(!b->entries){status=E_OUTOFMEMORY;goto done;}
#define PVK(call) do{VkResult r=(call);if(r!=VK_SUCCESS){status=r==VK_ERROR_OUT_OF_HOST_MEMORY||r==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:r==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:E_FAIL;goto done;}}while(0)
    VkDescriptorSetLayoutBinding binding={.binding=0,.descriptorType=VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,.descriptorCount=1,.stageFlags=VK_SHADER_STAGE_COMPUTE_BIT};
    VkDescriptorSetLayoutCreateInfo set_info={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,.bindingCount=1,.pBindings=&binding};PVK(vkCreateDescriptorSetLayout(device,&set_info,NULL,&b->set_layout));
    VkPipelineLayoutCreateInfo layout_info={.sType=VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,.setLayoutCount=1,.pSetLayouts=&b->set_layout};PVK(vkCreatePipelineLayout(device,&layout_info,NULL,&b->layout));
    VkShaderModuleCreateInfo shader={.sType=VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,.codeSize=sizeof(predicate_code),.pCode=predicate_code};PVK(vkCreateShaderModule(device,&shader,NULL,&module));
    VkComputePipelineCreateInfo pipeline={.sType=VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,.stage={.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_COMPUTE_BIT,.module=module,.pName="main"},.layout=b->layout};PVK(vkCreateComputePipelines(device,VK_NULL_HANDLE,1,&pipeline,NULL,&b->pipeline));
    vkDestroyShaderModule(device,module,NULL);module=VK_NULL_HANDLE;
    VkDescriptorPoolSize size={VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,snapshots};VkDescriptorPoolCreateInfo pool={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,.maxSets=snapshots,.poolSizeCount=1,.pPoolSizes=&size};PVK(vkCreateDescriptorPool(device,&pool,NULL,&b->pool));
    for(UINT i=0;i<count;++i)if(steps[i].work.kind==QLDX12_NC_PREDICATE_SET&&steps[i].predicate_source){
        struct predicate_entry *e=&b->entries[i];if(!steps[i].cbvs.create_scratch){status=E_INVALIDARG;goto done;}
        status=steps[i].cbvs.create_scratch(steps[i].cbvs.scratch_context,12,&e->owner,&e->buffer);if(FAILED(status))goto done;
        VkDescriptorSetAllocateInfo allocation={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,.descriptorPool=b->pool,.descriptorSetCount=1,.pSetLayouts=&b->set_layout};PVK(vkAllocateDescriptorSets(device,&allocation,&e->set));
        VkDescriptorBufferInfo info={e->buffer,0,12};VkWriteDescriptorSet write={.sType=VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,.dstSet=e->set,.descriptorCount=1,.descriptorType=VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,.pBufferInfo=&info};vkUpdateDescriptorSets(device,1,&write,0,NULL);
    }
    status=predicate_buffers_prepare(b,count,steps);if(FAILED(status))goto done;
    status=predicate_textures_prepare(b,count,steps);if(FAILED(status))goto done;
    status=predicate_images_prepare(b,count,steps);if(FAILED(status))goto done;
    status=multisample_copies_prepare(b,count,steps);if(FAILED(status))goto done;
    status=query_splits_prepare(b,count,steps);if(FAILED(status))goto done;
    *output=b;return S_OK;
done:
    if(module)((PFN_vkDestroyShaderModule)(uintptr_t)get(device,"vkDestroyShaderModule"))(device,module,NULL);
    predicate_destroy(b);return status;
#undef PVK
}
static void predicate_snapshot(struct predicate_batch *b,VkCommandBuffer command,UINT index,const QLDX12_GRAPHICS_STEP *step){
    const struct predicate_entry *e=&b->entries[index];
    VkMemoryBarrier2 memory={.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT,.dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT|VK_ACCESS_2_TRANSFER_WRITE_BIT};
    VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory};b->barrier(command,&dependency);
    VkBufferCopy copy={step->work.copy.source_offset,0,8};b->copy(command,step->predicate_source,e->buffer,1,&copy);
    memory.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;memory.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;memory.dstStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.dstAccessMask=VK_ACCESS_2_SHADER_READ_BIT|VK_ACCESS_2_SHADER_WRITE_BIT;b->barrier(command,&dependency);
    b->bind(command,VK_PIPELINE_BIND_POINT_COMPUTE,b->pipeline);b->sets(command,VK_PIPELINE_BIND_POINT_COMPUTE,b->layout,0,1,&e->set,0,NULL);b->dispatch(command,1,1,1);
    memory.srcStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.srcAccessMask=VK_ACCESS_2_SHADER_WRITE_BIT;memory.dstStageMask=VK_PIPELINE_STAGE_2_CONDITIONAL_RENDERING_BIT_EXT|VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;memory.dstAccessMask=VK_ACCESS_2_CONDITIONAL_RENDERING_READ_BIT_EXT|VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;b->barrier(command,&dependency);
}
static void predicate_begin(struct predicate_batch *b,VkCommandBuffer command,UINT index,UINT operation){
    VkConditionalRenderingBeginInfoEXT info={.sType=VK_STRUCTURE_TYPE_CONDITIONAL_RENDERING_BEGIN_INFO_EXT,.buffer=b->entries[index].buffer,.offset=8,.flags=operation?VK_CONDITIONAL_RENDERING_INVERTED_BIT_EXT:0};b->begin(command,&info);
}
