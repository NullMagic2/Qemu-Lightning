/* Module: lightning.direct3d12_umd.backend_blit
 * Purpose: Execute native scale/convert/rotate/resolve blits on the selected GPU.
 * Architecture: Helpers are private per-submission objects;the normal queue
 * receipt retains them until completion or a confirmed safe drain. */
#include "backend_blit.h"
#include "backend_blit_spirv.h"
#include "native_image_contract.h"
#include <string.h>
struct QLDX12_BLIT {
 QLDX12_BLIT *next;
 VkDevice device;PFN_vkGetDeviceProcAddr get;
 QLDX12_BLIT_INFO info;
 VkImageView source_view,destination_view;
 VkSampler sampler;
 VkDescriptorSetLayout descriptors;
 VkPipelineLayout layout;
 VkPipeline pipeline;
 VkDescriptorPool pool;
 VkDescriptorSet set;
};
#define PROC(owner,name) ((PFN_##name)(uintptr_t)(owner)->get((owner)->device,#name))
enum {BLIT_PRESERVE_SRGB=1,BLIT_DECODE_GAMMA=2,BLIT_ENCODE_GAMMA=4};
static BOOL blit_srgb(VkFormat format){return format==VK_FORMAT_R8G8B8A8_SRGB||format==VK_FORMAT_B8G8R8A8_SRGB;}
static BOOL blit_float(VkFormat format){switch(format){
#define BLIT_FLOAT(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return encoding==1||encoding==8||encoding==9;
 QLDX12_NATIVE_COLOR_FORMATS(BLIT_FLOAT)
#undef BLIT_FLOAT
 default:return FALSE;}}
static BOOL blit_display_unorm(VkFormat format){switch(format){
 case VK_FORMAT_R8G8B8A8_UNORM:case VK_FORMAT_B8G8R8A8_UNORM:case VK_FORMAT_A2B10G10R10_UNORM_PACK32:
 case VK_FORMAT_R5G6B5_UNORM_PACK16:case VK_FORMAT_A1R5G5B5_UNORM_PACK16:return TRUE;
 default:return FALSE;}}
static UINT blit_color_transfer(VkFormat source,VkFormat destination){
 /* DXGI preserves encoded sRGB source content when the destination is not
  * sRGB. Other display-code/float conversions use implicit gamma conversion. */
 if(blit_srgb(source)&&!blit_srgb(destination))return BLIT_PRESERVE_SRGB;
 if(blit_display_unorm(source)&&(blit_float(destination)||blit_srgb(destination)))return BLIT_DECODE_GAMMA;
 if(blit_float(source)&&blit_display_unorm(destination))return BLIT_ENCODE_GAMMA;
 return 0;
}
static HRESULT vk_status(VkResult r){return r==VK_SUCCESS?S_OK:r==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:(r==VK_ERROR_OUT_OF_HOST_MEMORY||r==VK_ERROR_OUT_OF_DEVICE_MEMORY)?E_OUTOFMEMORY:E_FAIL;}
static void release_one(QLDX12_BLIT *b){
 if(b->pool)PROC(b,vkDestroyDescriptorPool)(b->device,b->pool,NULL);
 if(b->pipeline)PROC(b,vkDestroyPipeline)(b->device,b->pipeline,NULL);
 if(b->layout)PROC(b,vkDestroyPipelineLayout)(b->device,b->layout,NULL);
 if(b->descriptors)PROC(b,vkDestroyDescriptorSetLayout)(b->device,b->descriptors,NULL);
 if(b->sampler)PROC(b,vkDestroySampler)(b->device,b->sampler,NULL);
 if(b->destination_view)PROC(b,vkDestroyImageView)(b->device,b->destination_view,NULL);
 if(b->source_view)PROC(b,vkDestroyImageView)(b->device,b->source_view,NULL);
 HeapFree(GetProcessHeap(),0,b);
}
void ql_dx12_blit_release(QLDX12_BLIT **head){while(*head){QLDX12_BLIT *next=(*head)->next;release_one(*head);*head=next;}}
HRESULT ql_dx12_blit_prepare(VkDevice device,PFN_vkGetDeviceProcAddr get,const QLDX12_BLIT_INFO *info,QLDX12_BLIT **head){
 if(!device||!get||!info||!head||!info->source||!info->destination || info->source_part.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT||info->destination_part.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT||info->source_part.layerCount!=1||info->destination_part.layerCount!=1)return E_INVALIDARG;
 const QLDX12_NC_IMAGE_BLIT_INPUT *r=&info->input;
 if(!info->source_samples || r->rotation>4||r->flags&~15u||r->source_left>=r->source_right||r->source_top>=r->source_bottom||r->source_right>info->source_extent.width||r->source_bottom>info->source_extent.height||r->destination_left>=r->destination_right||r->destination_top>=r->destination_bottom||r->destination_right>info->destination_extent.width||r->destination_bottom>info->destination_extent.height)return E_INVALIDARG;
 const BOOL clipped=r->clip_left|r->clip_top|r->clip_right|r->clip_bottom;
 if(clipped && (r->clip_left>=r->clip_right || r->clip_top>=r->clip_bottom || r->clip_left<r->destination_left || r->clip_top<r->destination_top || r->clip_right>r->destination_right || r->clip_bottom>r->destination_bottom))return E_INVALIDARG;
 const char *required[]={"vkCreateImageView","vkDestroyImageView","vkCreateSampler","vkDestroySampler","vkCreateDescriptorSetLayout","vkDestroyDescriptorSetLayout","vkCreatePipelineLayout","vkDestroyPipelineLayout","vkCreateShaderModule","vkDestroyShaderModule","vkCreateGraphicsPipelines","vkDestroyPipeline","vkCreateDescriptorPool","vkDestroyDescriptorPool","vkAllocateDescriptorSets","vkUpdateDescriptorSets","vkCmdPipelineBarrier2","vkCmdBeginRendering","vkCmdEndRendering","vkCmdBindPipeline","vkCmdBindDescriptorSets","vkCmdPushConstants","vkCmdSetViewport","vkCmdSetScissor","vkCmdDraw"};
 for(UINT i=0;i<sizeof(required)/sizeof(required[0]);++i)if(!get(device,required[i]))return E_NOINTERFACE;
 QLDX12_BLIT *b=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*b));if(!b)return E_OUTOFMEMORY;b->device=device;b->get=get;b->info=*info;
 VkShaderModule modules[2]={0};HRESULT status=E_FAIL;
#define VK_TRY(call) do{status=vk_status(call);if(FAILED(status))goto done;}while(0)
#define VK_HANDLE(type,target,call) do{type created=VK_NULL_HANDLE;VK_TRY(call);target=created;}while(0)
 VkImageViewCreateInfo view={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,.image=info->source,.viewType=VK_IMAGE_VIEW_TYPE_2D,.format=info->source_format,.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,info->source_part.mipLevel,1,info->source_part.baseArrayLayer,1}};
 if(info->source_opaque_alpha)view.components.a=VK_COMPONENT_SWIZZLE_ONE;
 VK_HANDLE(VkImageView,b->source_view,PROC(b,vkCreateImageView)(device,&view,NULL,&created));view.image=info->destination;view.format=info->destination_format;view.components=(VkComponentMapping){0};view.subresourceRange=(VkImageSubresourceRange){VK_IMAGE_ASPECT_COLOR_BIT,info->destination_part.mipLevel,1,info->destination_part.baseArrayLayer,1};VK_HANDLE(VkImageView,b->destination_view,PROC(b,vkCreateImageView)(device,&view,NULL,&created));
 VkSamplerCreateInfo sampler={.sType=VK_STRUCTURE_TYPE_SAMPLER_CREATE_INFO,.magFilter=VK_FILTER_LINEAR,.minFilter=VK_FILTER_LINEAR,.mipmapMode=VK_SAMPLER_MIPMAP_MODE_NEAREST,.addressModeU=VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,.addressModeV=VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,.addressModeW=VK_SAMPLER_ADDRESS_MODE_CLAMP_TO_EDGE,.maxLod=0};VK_HANDLE(VkSampler,b->sampler,PROC(b,vkCreateSampler)(device,&sampler,NULL,&created));
 VkDescriptorSetLayoutBinding binding={.binding=0,.descriptorType=VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,.descriptorCount=1,.stageFlags=VK_SHADER_STAGE_FRAGMENT_BIT};
 VkDescriptorSetLayoutCreateInfo descriptors={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,.bindingCount=1,.pBindings=&binding};VK_HANDLE(VkDescriptorSetLayout,b->descriptors,PROC(b,vkCreateDescriptorSetLayout)(device,&descriptors,NULL,&created));
 VkPushConstantRange push={.stageFlags=VK_SHADER_STAGE_FRAGMENT_BIT,.size=32};VkPipelineLayoutCreateInfo layout={.sType=VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,.setLayoutCount=1,.pSetLayouts=&b->descriptors,.pushConstantRangeCount=1,.pPushConstantRanges=&push};VK_HANDLE(VkPipelineLayout,b->layout,PROC(b,vkCreatePipelineLayout)(device,&layout,NULL,&created));
 const uint32_t *code[2]={ql_blit_vertex,info->source_samples>1?ql_blit_pixel_ms:ql_blit_pixel};const size_t sizes[2]={sizeof(ql_blit_vertex),info->source_samples>1?sizeof(ql_blit_pixel_ms):sizeof(ql_blit_pixel)};
 VkPipelineShaderStageCreateInfo stages[2]={{0}};for(UINT i=0;i<2;++i){VkShaderModuleCreateInfo shader={.sType=VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,.codeSize=sizes[i],.pCode=code[i]};VK_HANDLE(VkShaderModule,modules[i],PROC(b,vkCreateShaderModule)(device,&shader,NULL,&created));stages[i]=(VkPipelineShaderStageCreateInfo){.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=i?VK_SHADER_STAGE_FRAGMENT_BIT:VK_SHADER_STAGE_VERTEX_BIT,.module=modules[i],.pName="main"};}
 VkPipelineVertexInputStateCreateInfo vertices={.sType=VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};VkPipelineInputAssemblyStateCreateInfo assembly={.sType=VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,.topology=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
 VkPipelineViewportStateCreateInfo viewport={.sType=VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,.viewportCount=1,.scissorCount=1};VkPipelineRasterizationStateCreateInfo raster={.sType=VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,.polygonMode=VK_POLYGON_MODE_FILL,.cullMode=VK_CULL_MODE_NONE,.frontFace=VK_FRONT_FACE_COUNTER_CLOCKWISE,.lineWidth=1};
 VkPipelineMultisampleStateCreateInfo multisample={.sType=VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,.rasterizationSamples=VK_SAMPLE_COUNT_1_BIT};VkPipelineColorBlendAttachmentState target={.colorWriteMask=15};VkPipelineColorBlendStateCreateInfo blend={.sType=VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,.attachmentCount=1,.pAttachments=&target};
 const VkDynamicState dynamic_values[]={VK_DYNAMIC_STATE_VIEWPORT,VK_DYNAMIC_STATE_SCISSOR};VkPipelineDynamicStateCreateInfo dynamic={.sType=VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,.dynamicStateCount=2,.pDynamicStates=dynamic_values};VkPipelineRenderingCreateInfo rendering={.sType=VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO,.colorAttachmentCount=1,.pColorAttachmentFormats=&info->destination_format};
 VkGraphicsPipelineCreateInfo pipeline={.sType=VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,.pNext=&rendering,.stageCount=2,.pStages=stages,.pVertexInputState=&vertices,.pInputAssemblyState=&assembly,.pViewportState=&viewport,.pRasterizationState=&raster,.pMultisampleState=&multisample,.pColorBlendState=&blend,.pDynamicState=&dynamic,.layout=b->layout};VK_HANDLE(VkPipeline,b->pipeline,PROC(b,vkCreateGraphicsPipelines)(device,VK_NULL_HANDLE,1,&pipeline,NULL,&created));
 VkDescriptorPoolSize pool_size={VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,1};VkDescriptorPoolCreateInfo pool={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,.maxSets=1,.poolSizeCount=1,.pPoolSizes=&pool_size};VK_HANDLE(VkDescriptorPool,b->pool,PROC(b,vkCreateDescriptorPool)(device,&pool,NULL,&created));VkDescriptorSetAllocateInfo allocation={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,.descriptorPool=b->pool,.descriptorSetCount=1,.pSetLayouts=&b->descriptors};VK_TRY(PROC(b,vkAllocateDescriptorSets)(device,&allocation,&b->set));
 VkDescriptorImageInfo image={.sampler=b->sampler,.imageView=b->source_view,.imageLayout=VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL};VkWriteDescriptorSet write={.sType=VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,.dstSet=b->set,.dstBinding=0,.descriptorCount=1,.descriptorType=VK_DESCRIPTOR_TYPE_COMBINED_IMAGE_SAMPLER,.pImageInfo=&image};PROC(b,vkUpdateDescriptorSets)(device,1,&write,0,NULL);status=S_OK;
 done:for(UINT i=0;i<2;++i)if(modules[i])PROC(b,vkDestroyShaderModule)(device,modules[i],NULL);
 if(FAILED(status)){release_one(b);return status;}b->next=*head;*head=b;return S_OK;
#undef VK_HANDLE
#undef VK_TRY
}
void ql_dx12_blit_record(QLDX12_BLIT **cursor,VkCommandBuffer command){
 QLDX12_BLIT *b=*cursor;const QLDX12_BLIT_INFO *i=&b->info;const QLDX12_NC_IMAGE_BLIT_INPUT *r=&i->input;
 VkImageMemoryBarrier2 barriers[2]={{0}};for(UINT n=0;n<2;++n){barriers[n]=(VkImageMemoryBarrier2){.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,.dstStageMask=n?VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT:VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT,.dstAccessMask=n?VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT:VK_ACCESS_2_SHADER_SAMPLED_READ_BIT,.oldLayout=n?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:i->source_idle,.newLayout=n?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=n?i->destination:i->source,.subresourceRange={VK_IMAGE_ASPECT_COLOR_BIT,n?i->destination_part.mipLevel:i->source_part.mipLevel,1,n?i->destination_part.baseArrayLayer:i->source_part.baseArrayLayer,1}};}
 VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=2,.pImageMemoryBarriers=barriers};PROC(b,vkCmdPipelineBarrier2)(command,&dependency);
 VkRect2D box={{(int32_t)r->destination_left,(int32_t)r->destination_top},{r->destination_right-r->destination_left,r->destination_bottom-r->destination_top}};
 VkRect2D scissor=box;
 if(r->clip_left|r->clip_top|r->clip_right|r->clip_bottom)scissor=(VkRect2D){{(int32_t)r->clip_left,(int32_t)r->clip_top},{r->clip_right-r->clip_left,r->clip_bottom-r->clip_top}};
 VkRenderingAttachmentInfo target={.sType=VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,.imageView=b->destination_view,.imageLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL,.loadOp=VK_ATTACHMENT_LOAD_OP_LOAD,.storeOp=VK_ATTACHMENT_STORE_OP_STORE};VkRenderingInfo rendering={.sType=VK_STRUCTURE_TYPE_RENDERING_INFO,.renderArea=box,.layerCount=1,.colorAttachmentCount=1,.pColorAttachments=&target};PROC(b,vkCmdBeginRendering)(command,&rendering);
 VkViewport viewport={(float)r->destination_left,(float)r->destination_top,(float)box.extent.width,(float)box.extent.height,0,1};PROC(b,vkCmdSetViewport)(command,0,1,&viewport);PROC(b,vkCmdSetScissor)(command,0,1,&scissor);PROC(b,vkCmdBindPipeline)(command,VK_PIPELINE_BIND_POINT_GRAPHICS,b->pipeline);PROC(b,vkCmdBindDescriptorSets)(command,VK_PIPELINE_BIND_POINT_GRAPHICS,b->layout,0,1,&b->set,0,NULL);
 struct{float source[4];uint32_t mode[4];}push={{(float)r->source_left,(float)r->source_top,(float)r->source_right,(float)r->source_bottom},{r->rotation,blit_color_transfer(i->source_format,i->destination_format),0,0}};PROC(b,vkCmdPushConstants)(command,b->layout,VK_SHADER_STAGE_FRAGMENT_BIT,0,sizeof(push),&push);PROC(b,vkCmdDraw)(command,3,1,0,0);PROC(b,vkCmdEndRendering)(command);
 for(UINT n=0;n<2;++n){barriers[n].srcStageMask=barriers[n].dstStageMask;barriers[n].srcAccessMask=barriers[n].dstAccessMask;barriers[n].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;barriers[n].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;barriers[n].oldLayout=barriers[n].newLayout;barriers[n].newLayout=n?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:i->source_idle;}PROC(b,vkCmdPipelineBarrier2)(command,&dependency);*cursor=b->next;
}
