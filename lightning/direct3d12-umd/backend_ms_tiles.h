/* Receipt-owned raw per-sample tile transfers;no public descriptor interface. */
#pragma once
#include "backend_ms_tiles_code.h"
struct ms_tiles {struct ms_tiles *next;VkDevice device;PFN_vkGetDeviceProcAddr get;uintptr_t raw_owner;VkImage raw_image;void(*destroy_raw)(uintptr_t);VkImageView view;VkDescriptorSetLayout descriptors;VkDescriptorPool pool;VkDescriptorSet set;VkPipelineLayout layout;VkPipeline pipeline;};
static BOOL ms_tile_step(const QLDX12_GRAPHICS_STEP *s){return s->work.kind==QLDX12_NC_TEXTURE_TRANSFER && s->image_copy_samples>1 && s->work.texture.region>=3;}
#define TPROC(m,name) ((PFN_##name)(uintptr_t)(m)->get((m)->device,#name))
static void ms_tiles_release(struct ms_tiles **head){
 while(*head){struct ms_tiles *m=*head;*head=m->next;
  if(m->pipeline)TPROC(m,vkDestroyPipeline)(m->device,m->pipeline,NULL);
  if(m->layout)TPROC(m,vkDestroyPipelineLayout)(m->device,m->layout,NULL);
  if(m->pool)TPROC(m,vkDestroyDescriptorPool)(m->device,m->pool,NULL);
  if(m->descriptors)TPROC(m,vkDestroyDescriptorSetLayout)(m->device,m->descriptors,NULL);
  if(m->view)TPROC(m,vkDestroyImageView)(m->device,m->view,NULL);
  if(m->raw_owner)m->destroy_raw(m->raw_owner);
  HeapFree(GetProcessHeap(),0,m);
 }
}
static HRESULT ms_tiles_status(VkResult r){return r==VK_SUCCESS?S_OK:r==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:r==VK_ERROR_OUT_OF_HOST_MEMORY||r==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:E_FAIL;}
static HRESULT ms_tiles_prepare(VkDevice d,PFN_vkGetDeviceProcAddr get,const QLDX12_GRAPHICS_STEP *s,struct ms_tiles **head){
 const BOOL upload=s->work.texture.upload!=0;
 const char *required[]={"vkCreateImageView","vkDestroyImageView","vkCreateDescriptorSetLayout","vkDestroyDescriptorSetLayout","vkCreateDescriptorPool","vkDestroyDescriptorPool","vkAllocateDescriptorSets","vkUpdateDescriptorSets","vkCreatePipelineLayout","vkDestroyPipelineLayout","vkCreateShaderModule","vkDestroyShaderModule","vkCreateGraphicsPipelines","vkDestroyPipeline","vkCmdBeginRendering","vkCmdEndRendering","vkCmdSetViewport","vkCmdSetScissor","vkCmdBindPipeline","vkCmdBindDescriptorSets","vkCmdPushConstants","vkCmdDraw","vkCmdPipelineBarrier2"};
 for(UINT i=0;i<ARRAYSIZE(required);++i)if(!get(d,required[i]))return E_NOINTERFACE;
 if(s->image_copy_view_format!=VK_FORMAT_A8_UNORM_KHR && s->image_copy_view_format!=VK_FORMAT_R8_UINT && s->image_copy_view_format!=VK_FORMAT_R16_UINT && s->image_copy_view_format!=VK_FORMAT_R32_UINT && s->image_copy_view_format!=VK_FORMAT_R32G32_UINT && s->image_copy_view_format!=VK_FORMAT_R32G32B32A32_UINT)return E_NOINTERFACE;
 if(!(upload?s->buffer_source_address:s->buffer_destination_address))return E_INVALIDARG;
 struct ms_tiles *m=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*m));if(!m)return E_OUTOFMEMORY;m->device=d;m->get=get;m->next=*head;*head=m;
 if(s->texture_region.imageSubresource.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT){
  if(!s->depth_color_copy || !s->create_image_scratch || !s->destroy_image_scratch || !get(d,"vkCmdCopyImage"))return E_NOINTERFACE;
  m->destroy_raw=s->destroy_image_scratch;HRESULT status=s->create_image_scratch(s->cbvs.scratch_context,s->work.texture.footprint.width,s->work.texture.footprint.height,s->image_copy_samples,&m->raw_owner,&m->raw_image);if(FAILED(status))return status;
 }
#define TCREATE(type,field,call) do{type created=VK_NULL_HANDLE;VkResult r=(call);if(r!=VK_SUCCESS)return ms_tiles_status(r);if(created==VK_NULL_HANDLE)return E_FAIL;m->field=created;}while(0)
 VkImageViewCreateInfo view={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,.image=m->raw_image?m->raw_image:s->image,.viewType=VK_IMAGE_VIEW_TYPE_2D,.format=s->image_copy_view_format,.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,m->raw_image?0:s->texture_region.imageSubresource.mipLevel,1,m->raw_image?0:s->texture_region.imageSubresource.baseArrayLayer,1}};
 TCREATE(VkImageView,view,TPROC(m,vkCreateImageView)(d,&view,NULL,&created));
 if(!upload){
  VkDescriptorSetLayoutBinding binding={.binding=0,.descriptorType=VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,.descriptorCount=1,.stageFlags=VK_SHADER_STAGE_FRAGMENT_BIT};VkDescriptorSetLayoutCreateInfo info={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,.bindingCount=1,.pBindings=&binding};
  TCREATE(VkDescriptorSetLayout,descriptors,TPROC(m,vkCreateDescriptorSetLayout)(d,&info,NULL,&created));
  VkDescriptorPoolSize size={VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,1};VkDescriptorPoolCreateInfo pool={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,.maxSets=1,.poolSizeCount=1,.pPoolSizes=&size};TCREATE(VkDescriptorPool,pool,TPROC(m,vkCreateDescriptorPool)(d,&pool,NULL,&created));
  VkDescriptorSetAllocateInfo alloc={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,.descriptorPool=m->pool,.descriptorSetCount=1,.pSetLayouts=&m->descriptors};TCREATE(VkDescriptorSet,set,TPROC(m,vkAllocateDescriptorSets)(d,&alloc,&created));
  VkDescriptorImageInfo image={.imageView=m->view,.imageLayout=VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};VkWriteDescriptorSet write={.sType=VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,.dstSet=m->set,.dstBinding=0,.descriptorCount=1,.descriptorType=VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,.pImageInfo=&image};TPROC(m,vkUpdateDescriptorSets)(d,1,&write,0,NULL);
 }
 VkPushConstantRange push={VK_SHADER_STAGE_FRAGMENT_BIT,0,32};VkPipelineLayoutCreateInfo li={.sType=VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,.setLayoutCount=upload?0u:1u,.pSetLayouts=upload?NULL:&m->descriptors,.pushConstantRangeCount=1,.pPushConstantRanges=&push};TCREATE(VkPipelineLayout,layout,TPROC(m,vkCreatePipelineLayout)(d,&li,NULL,&created));
 VkShaderModule modules[2]={0};HRESULT status=S_OK;
 const BOOL alpha=s->image_copy_view_format==VK_FORMAT_A8_UNORM_KHR;
 const uint32_t *fragment=alpha?(upload?ms_tiles_a8_upload_code:ms_tiles_a8_readback_code):(upload?ms_tiles_upload_code:ms_tiles_readback_code);const SIZE_T fragment_bytes=alpha?(upload?sizeof(ms_tiles_a8_upload_code):sizeof(ms_tiles_a8_readback_code)):(upload?sizeof(ms_tiles_upload_code):sizeof(ms_tiles_readback_code));
 for(UINT i=0;i<2;++i){VkShaderModuleCreateInfo code={.sType=VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,.codeSize=i?fragment_bytes:sizeof(ms_copy_vert_code),.pCode=i?fragment:ms_copy_vert_code};VkShaderModule module=VK_NULL_HANDLE;VkResult r=TPROC(m,vkCreateShaderModule)(d,&code,NULL,&module);if(r!=VK_SUCCESS){status=ms_tiles_status(r);goto done;}modules[i]=module;if(!module){status=E_FAIL;goto done;}}
 VkPipelineShaderStageCreateInfo stages[2]={{.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_VERTEX_BIT,.module=modules[0],.pName="main"},{.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_FRAGMENT_BIT,.module=modules[1],.pName="main"}};
 VkPipelineVertexInputStateCreateInfo vi={.sType=VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};VkPipelineInputAssemblyStateCreateInfo ia={.sType=VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,.topology=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};VkPipelineViewportStateCreateInfo vp={.sType=VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,.viewportCount=1,.scissorCount=1};VkPipelineRasterizationStateCreateInfo raster={.sType=VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,.polygonMode=VK_POLYGON_MODE_FILL,.cullMode=VK_CULL_MODE_NONE,.lineWidth=1};VkPipelineMultisampleStateCreateInfo ms={.sType=VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,.rasterizationSamples=s->image_copy_samples,.sampleShadingEnable=VK_TRUE,.minSampleShading=1};VkPipelineColorBlendAttachmentState color={.colorWriteMask=15};VkPipelineColorBlendStateCreateInfo blend={.sType=VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,.attachmentCount=upload?1u:0u,.pAttachments=upload?&color:NULL};VkDynamicState states[]={VK_DYNAMIC_STATE_VIEWPORT,VK_DYNAMIC_STATE_SCISSOR};VkPipelineDynamicStateCreateInfo dynamic={.sType=VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,.dynamicStateCount=2,.pDynamicStates=states};VkPipelineRenderingCreateInfo rendering={.sType=VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO,.colorAttachmentCount=upload?1u:0u,.pColorAttachmentFormats=upload?&s->image_copy_view_format:NULL};VkGraphicsPipelineCreateInfo pipeline={.sType=VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,.pNext=&rendering,.stageCount=2,.pStages=stages,.pVertexInputState=&vi,.pInputAssemblyState=&ia,.pViewportState=&vp,.pRasterizationState=&raster,.pMultisampleState=&ms,.pColorBlendState=&blend,.pDynamicState=&dynamic,.layout=m->layout};
 VkPipeline created=VK_NULL_HANDLE;status=ms_tiles_status(TPROC(m,vkCreateGraphicsPipelines)(d,VK_NULL_HANDLE,1,&pipeline,NULL,&created));m->pipeline=created;if(status==S_OK&&!created)status=E_FAIL;
done:
 for(UINT i=0;i<2;++i)if(modules[i])TPROC(m,vkDestroyShaderModule)(d,modules[i],NULL);
 return status;
#undef TCREATE
}
static void ms_tiles_color_record(struct ms_tiles *m,VkCommandBuffer command,const QLDX12_GRAPHICS_STEP *s){
 const BOOL upload=s->work.texture.upload!=0;const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *f=&s->work.texture.footprint;
 VkBufferImageCopy region=s->texture_region;if(m->raw_image){region.imageSubresource=(VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT,0,0,1};region.imageOffset=(VkOffset3D){0,0,0};}const VkBufferImageCopy *r=&region;
 const VkImage image_handle=m->raw_image?m->raw_image:s->image;
 const VkImageLayout active=upload?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,idle=m->raw_image?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:s->image_idle_layout?s->image_idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
 VkImageMemoryBarrier2 image={.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,.dstStageMask=upload?VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT:VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT,.dstAccessMask=upload?VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT:VK_ACCESS_2_SHADER_SAMPLED_READ_BIT,.oldLayout=idle,.newLayout=active,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=image_handle,.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,r->imageSubresource.mipLevel,1,r->imageSubresource.baseArrayLayer,1}};
 VkBufferMemoryBarrier2 buffer={.sType=VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT,.dstStageMask=VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT,.dstAccessMask=upload?VK_ACCESS_2_SHADER_STORAGE_READ_BIT:VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.buffer=s->buffer,.offset=f->offset,.size=(s->texture_bytes+3)&~UINT64_C(3)};
 VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&image,.bufferMemoryBarrierCount=1,.pBufferMemoryBarriers=&buffer};TPROC(m,vkCmdPipelineBarrier2)(command,&dependency);
 VkRect2D area={{upload?r->imageOffset.x:0,upload?r->imageOffset.y:0},{f->width,f->height}};VkViewport viewport={(float)area.offset.x,(float)area.offset.y,(float)f->width,(float)f->height,0,1};VkRenderingAttachmentInfo target={.sType=VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,.imageView=m->view,.imageLayout=active,.loadOp=VK_ATTACHMENT_LOAD_OP_LOAD,.storeOp=VK_ATTACHMENT_STORE_OP_STORE};VkRenderingInfo rendering={.sType=VK_STRUCTURE_TYPE_RENDERING_INFO,.renderArea=area,.layerCount=1,.colorAttachmentCount=upload?1u:0u,.pColorAttachments=upload?&target:NULL};
 struct{VkDeviceAddress address;UINT row,samples,bytes,channels;int32_t x,y;}push={upload?s->buffer_source_address:s->buffer_destination_address,f->row_pitch,s->image_copy_samples,ql_dx12_copy_element_bytes(f->format),0,r->imageOffset.x,r->imageOffset.y};push.channels=push.bytes>=4?push.bytes/4:1;
 _Static_assert(sizeof(push)==32,"native MS tile push layout");
 TPROC(m,vkCmdBeginRendering)(command,&rendering);TPROC(m,vkCmdBindPipeline)(command,VK_PIPELINE_BIND_POINT_GRAPHICS,m->pipeline);TPROC(m,vkCmdSetViewport)(command,0,1,&viewport);TPROC(m,vkCmdSetScissor)(command,0,1,&area);TPROC(m,vkCmdPushConstants)(command,m->layout,VK_SHADER_STAGE_FRAGMENT_BIT,0,sizeof(push),&push);if(!upload)TPROC(m,vkCmdBindDescriptorSets)(command,VK_PIPELINE_BIND_POINT_GRAPHICS,m->layout,0,1,&m->set,0,NULL);TPROC(m,vkCmdDraw)(command,3,1,0,0);TPROC(m,vkCmdEndRendering)(command);
 image.srcStageMask=image.dstStageMask;image.srcAccessMask=image.dstAccessMask;image.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;image.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;image.oldLayout=active;image.newLayout=idle;
 buffer.srcStageMask=VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT;buffer.srcAccessMask=buffer.dstAccessMask;buffer.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;buffer.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT;TPROC(m,vkCmdPipelineBarrier2)(command,&dependency);
}
static void ms_tiles_depth_copy(struct ms_tiles *m,VkCommandBuffer command,const QLDX12_GRAPHICS_STEP *s,BOOL restore){
 const VkImageSubresourceLayers original=s->texture_region.imageSubresource;const VkOffset3D offset=s->texture_region.imageOffset;
 VkImageMemoryBarrier2 barriers[2];
 barriers[0]=(VkImageMemoryBarrier2){.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,.dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=restore?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT,.oldLayout=s->image_idle_layout,.newLayout=restore?VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL:VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=s->image,.subresourceRange={VK_IMAGE_ASPECT_DEPTH_BIT,original.mipLevel,1,original.baseArrayLayer,1}};
 barriers[1]=barriers[0];barriers[1].dstAccessMask=restore?VK_ACCESS_2_TRANSFER_READ_BIT:VK_ACCESS_2_TRANSFER_WRITE_BIT;barriers[1].oldLayout=restore?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_UNDEFINED;barriers[1].newLayout=restore?VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL:VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;barriers[1].image=m->raw_image;barriers[1].subresourceRange=(VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT,0,1,0,1};
 VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=2,.pImageMemoryBarriers=barriers};TPROC(m,vkCmdPipelineBarrier2)(command,&dependency);
 VkImageCopy region={.srcSubresource=restore?(VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT,0,0,1}:original,.dstSubresource=restore?original:(VkImageSubresourceLayers){VK_IMAGE_ASPECT_COLOR_BIT,0,0,1},.srcOffset=restore?(VkOffset3D){0,0,0}:offset,.dstOffset=restore?offset:(VkOffset3D){0,0,0},.extent=s->texture_region.imageExtent};
 TPROC(m,vkCmdCopyImage)(command,restore?m->raw_image:s->image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,restore?s->image:m->raw_image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&region);
 for(UINT i=0;i<2;++i){barriers[i].srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;barriers[i].srcAccessMask=barriers[i].dstAccessMask;barriers[i].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;barriers[i].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barriers[i].oldLayout=barriers[i].newLayout;barriers[i].newLayout=i?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:s->image_idle_layout;}TPROC(m,vkCmdPipelineBarrier2)(command,&dependency);
}
static void ms_tiles_record(struct ms_tiles *m,VkCommandBuffer command,const QLDX12_GRAPHICS_STEP *s){
 if(!m->raw_image){ms_tiles_color_record(m,command,s);return;}
 // Snapshot even for uploads: conditional rendering does not suppress copies.
 // A disabled upload therefore restores its original depth bits unchanged.
 ms_tiles_depth_copy(m,command,s,FALSE);
 ms_tiles_color_record(m,command,s);
 if(s->work.texture.upload)ms_tiles_depth_copy(m,command,s,TRUE);
}
#undef TPROC
