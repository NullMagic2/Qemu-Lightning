/* Internal compute copies/fills run inside the existing conditional scope.
 * Guest GPUVAs never enter this helper: native normalization supplies checked
 * addresses from retained Vulkan buffers and exact logical copy/fill spans. */
#pragma once
#include "backend_predicated_buffers_code.h"
typedef struct QLDX12_PREDICATE_BUFFER_ARGUMENTS {
    VkDeviceAddress source,destination;
    uint32_t source_bias,destination_bias,bytes,first_word,mode,value,value_y,value_z,value_w,pattern_bytes;
} QLDX12_PREDICATE_BUFFER_ARGUMENTS;
_Static_assert(sizeof(QLDX12_PREDICATE_BUFFER_ARGUMENTS)==56,"private GPU byte-copy and vector-clear arguments");
static BOOL predicate_texture_step(const QLDX12_GRAPHICS_STEP *step);
static BOOL predicate_image_step(const QLDX12_GRAPHICS_STEP *step);
static BOOL predicate_multisample_step(const QLDX12_GRAPHICS_STEP *step);
static BOOL predicate_buffer_step(const QLDX12_GRAPHICS_STEP *step){return (step->predicate_index && (step->work.kind==QLDX12_NC_BUFFER_COPY || step->work.kind==QLDX12_NC_BUFFER_UAV_CLEAR)) || (step->work.kind==QLDX12_NC_BUFFER_UAV_CLEAR && step->work.fill.reserved);}
static HRESULT predicate_buffers_prepare(struct predicate_batch *b,UINT count,const QLDX12_GRAPHICS_STEP *steps){
    BOOL used=FALSE;for(UINT i=0;i<count;++i)used|=predicate_buffer_step(&steps[i])||predicate_texture_step(&steps[i])||(steps[i].predicate_index&&predicate_image_step(&steps[i])&&!predicate_multisample_step(&steps[i]));if(!used)return S_OK;
    const VkDevice d=b->device;HRESULT status=E_NOINTERFACE;VkShaderModule module=VK_NULL_HANDLE;
    PFN_vkCreatePipelineLayout create_layout=(PFN_vkCreatePipelineLayout)(uintptr_t)b->get(d,"vkCreatePipelineLayout");
    PFN_vkCreateShaderModule create_shader=(PFN_vkCreateShaderModule)(uintptr_t)b->get(d,"vkCreateShaderModule");
    PFN_vkDestroyShaderModule destroy_shader=(PFN_vkDestroyShaderModule)(uintptr_t)b->get(d,"vkDestroyShaderModule");
    PFN_vkCreateComputePipelines create_pipeline=(PFN_vkCreateComputePipelines)(uintptr_t)b->get(d,"vkCreateComputePipelines");
    PFN_vkGetBufferDeviceAddress address=(PFN_vkGetBufferDeviceAddress)(uintptr_t)b->get(d,"vkGetBufferDeviceAddress");
    b->push=(PFN_vkCmdPushConstants)(uintptr_t)b->get(d,"vkCmdPushConstants");
    if(!create_layout||!create_shader||!destroy_shader||!create_pipeline||!address||!b->push)return E_NOINTERFACE;
#define BVK(call) do{VkResult r=(call);if(r!=VK_SUCCESS){status=r==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:r==VK_ERROR_OUT_OF_HOST_MEMORY||r==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:E_FAIL;goto done;}}while(0)
    VkPushConstantRange push={VK_SHADER_STAGE_COMPUTE_BIT,0,sizeof(QLDX12_PREDICATE_BUFFER_ARGUMENTS)};
    VkPipelineLayout created_layout=VK_NULL_HANDLE;
    VkPipelineLayoutCreateInfo layout={.sType=VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,.pushConstantRangeCount=1,.pPushConstantRanges=&push};BVK(create_layout(d,&layout,NULL,&created_layout));b->buffer_layout=created_layout;
    VkShaderModule created_shader=VK_NULL_HANDLE;
    VkShaderModuleCreateInfo shader={.sType=VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,.codeSize=sizeof(predicate_buffer_code),.pCode=predicate_buffer_code};BVK(create_shader(d,&shader,NULL,&created_shader));module=created_shader;
    VkComputePipelineCreateInfo pipeline={.sType=VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,.stage={.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_COMPUTE_BIT,.module=module,.pName="main"},.layout=b->buffer_layout,.basePipelineIndex=-1};BVK(create_pipeline(d,VK_NULL_HANDLE,1,&pipeline,NULL,&b->buffer_pipeline));
    destroy_shader(d,module,NULL);module=VK_NULL_HANDLE;
    for(UINT i=0;i<count;++i){const QLDX12_GRAPHICS_STEP *step=&steps[i];if(!predicate_buffer_step(step)||step->work.kind!=QLDX12_NC_BUFFER_COPY||step->copy_source!=step->copy_destination)continue;
        struct predicate_entry *e=&b->entries[i];const uint64_t bytes=((step->work.copy.source_offset&3)+step->work.copy.bytes+3)&~UINT64_C(3);
        if(!step->cbvs.create_scratch)return E_INVALIDARG;
        status=step->cbvs.create_scratch(step->cbvs.scratch_context,bytes,&e->copy_owner,&e->copy_buffer);if(FAILED(status))goto done;
        VkBufferDeviceAddressInfo info={.sType=VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO,.buffer=e->copy_buffer};e->copy_address=address(d,&info);if(!e->copy_address){status=E_FAIL;goto done;}
    }
    return S_OK;
done:
    if(module)destroy_shader(d,module,NULL);return status;
#undef BVK
}
static void predicate_buffer_dispatch(struct predicate_batch *b,VkCommandBuffer command,VkDeviceAddress source,
    VkDeviceAddress destination,uint64_t bytes,UINT group_limit,QLDX12_PREDICATE_BUFFER_ARGUMENTS args){
    b->bind(command,VK_PIPELINE_BIND_POINT_COMPUTE,b->buffer_pipeline);
    const UINT limit=group_limit<65535u?group_limit:65535u;
    while(bytes){
        const UINT bias=(UINT)(destination&3);const uint64_t capacity=(uint64_t)limit*256-bias;const UINT chunk=(UINT)(bytes<capacity?bytes:capacity);
        args.source=source&~UINT64_C(3);args.destination=destination&~UINT64_C(3);args.source_bias=(UINT)(source&3);args.destination_bias=bias;args.bytes=chunk;
        b->push(command,b->buffer_layout,VK_SHADER_STAGE_COMPUTE_BIT,0,sizeof(args),&args);b->dispatch(command,(bias+chunk+255)/256,1,1);
        bytes-=chunk;source+=chunk;destination+=chunk;
    }
}
static void converted_texture_dispatch(struct predicate_batch *b,VkCommandBuffer command,VkDeviceAddress source,VkDeviceAddress destination,UINT pixels,UINT limit,BOOL upload,UINT format){
 const BOOL packed=ql_dx12_packed_rgb(format);
 b->bind(command,VK_PIPELINE_BIND_POINT_COMPUTE,b->buffer_pipeline);
 while(pixels){const UINT chunk=pixels<(uint64_t)limit*64?pixels:limit*64;
  const UINT mode=packed?(format==68?4:6)+(upload?0:1):upload?2:3;
  QLDX12_PREDICATE_BUFFER_ARGUMENTS args={.source=source,.destination=destination,.bytes=chunk,.mode=mode};
  b->push(command,b->buffer_layout,VK_SHADER_STAGE_COMPUTE_BIT,0,sizeof(args),&args);b->dispatch(command,(chunk+63)/64,1,1);
  const uint64_t logical=packed?(uint64_t)(chunk/2+(chunk%2!=0))*4:(uint64_t)chunk*12,physical=(uint64_t)chunk*(packed?4:16);
  source+=upload?logical:physical;destination+=upload?physical:logical;pixels-=chunk;
 }
}
static void predicate_buffer_record(struct predicate_batch *b,VkCommandBuffer command,UINT index,const QLDX12_GRAPHICS_STEP *step){
    const BOOL fill=step->work.kind==QLDX12_NC_BUFFER_UAV_CLEAR;
    uint64_t bytes=fill?step->work.fill.bytes:step->work.copy.bytes;
    VkDeviceAddress source=step->buffer_source_address,destination=step->buffer_destination_address;
    VkMemoryBarrier2 memory={.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT,.dstStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT,.dstAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT};
    VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory};
    const struct predicate_entry *e=&b->entries[index];
    if(e->copy_buffer && step->copy_source==step->copy_destination){
        memory.dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;memory.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT|VK_ACCESS_2_TRANSFER_WRITE_BIT;b->barrier(command,&dependency);
        VkBufferCopy copy={step->work.copy.source_offset&~UINT64_C(3),0,((step->work.copy.source_offset&3)+bytes+3)&~UINT64_C(3)};b->copy(command,step->copy_source,e->copy_buffer,1,&copy);
        source=e->copy_address+(source&3);memory.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;memory.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;memory.dstStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.dstAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT;
    }
    b->barrier(command,&dependency);
    const QLDX12_PREDICATE_BUFFER_ARGUMENTS args={.mode=fill?1:0,.value=step->work.fill.value,.value_y=step->work.fill.value_y,.value_z=step->work.fill.value_z,.value_w=step->work.fill.value_w,.pattern_bytes=fill?(step->work.fill.reserved?step->work.fill.reserved:4):0};
    predicate_buffer_dispatch(b,command,source,destination,bytes,step->predicate_group_limit,args);
    memory.srcStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.srcAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT;memory.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;memory.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;b->barrier(command,&dependency);
}
