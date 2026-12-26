/* Per-sample copies preserve color bits through UINT views. Maintenance8
 * carries D24/D32 depth bits through two owned UINT images, avoiding normalized
 * floating conversion. Stencil uses masked REPLACE draws without shader export. */
#pragma once
#include "backend_ms_copy_code.h"
#include "backend_ms_copy_depth_code.h"
struct ms_copy_view {VkImageView source[2],destination;VkDescriptorSet set;};
struct ms_copy {
    VkDescriptorSetLayout set_layout;VkPipelineLayout layout;VkPipeline pipeline,stencil_pipeline;VkDescriptorPool pool;
    UINT count;VkImageAspectFlags aspects;struct ms_copy_view *views;
    struct ms_copy *raw_depth;uintptr_t raw_owners[2];VkImage raw_images[2];
    void (*destroy_raw)(uintptr_t);
    PFN_vkCmdBeginRendering begin;PFN_vkCmdEndRendering end;PFN_vkCmdSetViewport viewport;PFN_vkCmdSetScissor scissor;PFN_vkCmdDraw draw;
    PFN_vkCmdSetStencilWriteMask stencil_mask;PFN_vkCmdSetStencilReference stencil_reference;
};
static BOOL predicate_multisample_step(const QLDX12_GRAPHICS_STEP *s)
{return (s->predicate_index || (s->packed_plane_staging && s->work.kind==QLDX12_NC_IMAGE_REGION_COPY)) && s->image_copy_samples>1 && (s->work.kind==QLDX12_NC_IMAGE_COPY || s->work.kind==QLDX12_NC_IMAGE_REGION_COPY);}
static VkImageAspectFlags multisample_copy_aspects(const QLDX12_GRAPHICS_STEP *s)
{return s->work.kind==QLDX12_NC_IMAGE_REGION_COPY?s->image_region.srcSubresource.aspectMask:s->image_copy_aspects?s->image_copy_aspects:VK_IMAGE_ASPECT_COLOR_BIT;}
static void multisample_copy_destroy(struct predicate_batch *b,struct ms_copy *m){
    if(!m)return;VkDevice d=b->device;
    if(m->raw_depth)multisample_copy_destroy(b,m->raw_depth);
    PFN_vkDestroyPipeline destroy_pipeline=(PFN_vkDestroyPipeline)(uintptr_t)b->get(d,"vkDestroyPipeline");
    if(m->pipeline)destroy_pipeline(d,m->pipeline,NULL);if(m->stencil_pipeline)destroy_pipeline(d,m->stencil_pipeline,NULL);
    if(m->layout)((PFN_vkDestroyPipelineLayout)(uintptr_t)b->get(d,"vkDestroyPipelineLayout"))(d,m->layout,NULL);
    if(m->pool)((PFN_vkDestroyDescriptorPool)(uintptr_t)b->get(d,"vkDestroyDescriptorPool"))(d,m->pool,NULL);
    if(m->set_layout)((PFN_vkDestroyDescriptorSetLayout)(uintptr_t)b->get(d,"vkDestroyDescriptorSetLayout"))(d,m->set_layout,NULL);
    if(m->views){PFN_vkDestroyImageView destroy=(PFN_vkDestroyImageView)(uintptr_t)b->get(d,"vkDestroyImageView");for(UINT i=0;i<m->count;++i){for(UINT p=0;p<2;++p)if(m->views[i].source[p])destroy(d,m->views[i].source[p],NULL);if(m->views[i].destination)destroy(d,m->views[i].destination,NULL);}HeapFree(GetProcessHeap(),0,m->views);}
    for(UINT i=0;i<2;++i)if(m->raw_owners[i])m->destroy_raw(m->raw_owners[i]);
    HeapFree(GetProcessHeap(),0,m);
}
static HRESULT multisample_copy_prepare(struct predicate_batch *b,const QLDX12_GRAPHICS_STEP *s,struct ms_copy *m){
    const VkDevice d=b->device;
#define MGET(type,name) type name=(type)(uintptr_t)b->get(d,#name);if(!name)return E_NOINTERFACE;(void)name
    MGET(PFN_vkCreateImageView,vkCreateImageView);MGET(PFN_vkDestroyImageView,vkDestroyImageView);
    MGET(PFN_vkCreateDescriptorSetLayout,vkCreateDescriptorSetLayout);MGET(PFN_vkDestroyDescriptorSetLayout,vkDestroyDescriptorSetLayout);
    MGET(PFN_vkCreatePipelineLayout,vkCreatePipelineLayout);MGET(PFN_vkDestroyPipelineLayout,vkDestroyPipelineLayout);
    MGET(PFN_vkCreateShaderModule,vkCreateShaderModule);MGET(PFN_vkDestroyShaderModule,vkDestroyShaderModule);
    MGET(PFN_vkCreateGraphicsPipelines,vkCreateGraphicsPipelines);MGET(PFN_vkDestroyPipeline,vkDestroyPipeline);
    MGET(PFN_vkCreateDescriptorPool,vkCreateDescriptorPool);MGET(PFN_vkDestroyDescriptorPool,vkDestroyDescriptorPool);
    MGET(PFN_vkAllocateDescriptorSets,vkAllocateDescriptorSets);MGET(PFN_vkUpdateDescriptorSets,vkUpdateDescriptorSets);
#undef MGET
#define MCMD(field,type,name) m->field=(type)(uintptr_t)b->get(d,name);if(!m->field)return E_NOINTERFACE
    MCMD(begin,PFN_vkCmdBeginRendering,"vkCmdBeginRendering");MCMD(end,PFN_vkCmdEndRendering,"vkCmdEndRendering");
    MCMD(viewport,PFN_vkCmdSetViewport,"vkCmdSetViewport");MCMD(scissor,PFN_vkCmdSetScissor,"vkCmdSetScissor");MCMD(draw,PFN_vkCmdDraw,"vkCmdDraw");
    const BOOL raw=m->raw_images[0]!=VK_NULL_HANDLE;
    const BOOL cross=cross_aspect_copy(s);
    const VkFormat view_format=raw?(s->image_copy_view_format==VK_FORMAT_R16_UINT?VK_FORMAT_R16_UINT:VK_FORMAT_R32_UINT):s->image_copy_view_format;
    m->aspects=raw?VK_IMAGE_ASPECT_COLOR_BIT:multisample_copy_aspects(s);
    m->count=raw?1:s->work.kind==QLDX12_NC_IMAGE_COPY?s->image_copy_layers:1;
    if(!m->count)return E_INVALIDARG;
    if(!raw && (cross || ((m->aspects&VK_IMAGE_ASPECT_DEPTH_BIT) && view_format!=VK_FORMAT_D16_UNORM))){
        if(!s->depth_color_copy || !s->create_image_scratch || !s->destroy_image_scratch ||
           (!cross && view_format!=VK_FORMAT_D24_UNORM_S8_UINT && view_format!=VK_FORMAT_D32_SFLOAT && view_format!=VK_FORMAT_D32_SFLOAT_S8_UINT))return E_NOINTERFACE;
        const VkExtent3D extent=s->work.kind==QLDX12_NC_IMAGE_COPY?s->image_copy_extent:s->image_region.extent;
        struct ms_copy *child=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*child));if(!child)return E_OUTOFMEMORY;m->raw_depth=child;child->destroy_raw=s->destroy_image_scratch;
        for(UINT i=0;i<2;++i){HRESULT status=s->create_image_scratch(s->cbvs.scratch_context,extent.width,extent.height,s->image_copy_samples,&child->raw_owners[i],&child->raw_images[i]);if(FAILED(status))return status;}
        HRESULT status=multisample_copy_prepare(b,s,child);if(FAILED(status))return status;
        m->aspects=cross?0:m->aspects&~VK_IMAGE_ASPECT_DEPTH_BIT;if(!m->aspects)return S_OK;
    }
    const BOOL color=m->aspects==VK_IMAGE_ASPECT_COLOR_BIT,depth=(m->aspects&VK_IMAGE_ASPECT_DEPTH_BIT)!=0,stencil=(m->aspects&VK_IMAGE_ASPECT_STENCIL_BIT)!=0;
    if(stencil){MCMD(stencil_mask,PFN_vkCmdSetStencilWriteMask,"vkCmdSetStencilWriteMask");MCMD(stencil_reference,PFN_vkCmdSetStencilReference,"vkCmdSetStencilReference");}
#undef MCMD
    if(!b->push)b->push=(PFN_vkCmdPushConstants)(uintptr_t)b->get(d,"vkCmdPushConstants");if(!b->sets)b->sets=(PFN_vkCmdBindDescriptorSets)(uintptr_t)b->get(d,"vkCmdBindDescriptorSets");if(!b->push||!b->sets)return E_NOINTERFACE;
    const BOOL whole=s->work.kind==QLDX12_NC_IMAGE_COPY;
    if(!m->aspects || (!color && (m->aspects&~(VK_IMAGE_ASPECT_DEPTH_BIT|VK_IMAGE_ASPECT_STENCIL_BIT))) ||
       (depth && view_format!=VK_FORMAT_D16_UNORM) ||
       view_format==VK_FORMAT_UNDEFINED || (whole?s->image_copy_mips!=1:s->image_region.extent.depth!=1))return E_NOINTERFACE;
    /* The raw child reuses one scratch layer for every original layer. */
    if(!m->count || m->count>UINT32_MAX/2 || (SIZE_T)m->count>SIZE_MAX/sizeof(*m->views))return E_INVALIDARG;
    m->views=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)m->count*sizeof(*m->views));if(!m->views)return E_OUTOFMEMORY;
    HRESULT status=S_OK;VkShaderModule modules[3]={0};
#define MVK(call) do{VkResult result=(call);if(result!=VK_SUCCESS){status=result==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:result==VK_ERROR_OUT_OF_HOST_MEMORY||result==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:E_FAIL;goto done;}}while(0)
    VkDescriptorSetLayoutBinding bindings[2];UINT binding_count=0;
    if(color||depth)bindings[binding_count++]=(VkDescriptorSetLayoutBinding){.binding=0,.descriptorType=VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,.descriptorCount=1,.stageFlags=VK_SHADER_STAGE_FRAGMENT_BIT};
    if(stencil)bindings[binding_count++]=(VkDescriptorSetLayoutBinding){.binding=1,.descriptorType=VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,.descriptorCount=1,.stageFlags=VK_SHADER_STAGE_FRAGMENT_BIT};
    VkDescriptorSetLayoutCreateInfo set={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,.bindingCount=binding_count,.pBindings=bindings};VkDescriptorSetLayout set_handle=VK_NULL_HANDLE;MVK(vkCreateDescriptorSetLayout(d,&set,NULL,&set_handle));m->set_layout=set_handle;
    VkPushConstantRange push={VK_SHADER_STAGE_FRAGMENT_BIT,0,color?8u:12u};VkPipelineLayoutCreateInfo layout={.sType=VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,.setLayoutCount=1,.pSetLayouts=&m->set_layout,.pushConstantRangeCount=1,.pPushConstantRanges=&push};VkPipelineLayout layout_handle=VK_NULL_HANDLE;MVK(vkCreatePipelineLayout(d,&layout,NULL,&layout_handle));m->layout=layout_handle;
    VkShaderModuleCreateInfo shader={.sType=VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,.codeSize=sizeof(ms_copy_vert_code),.pCode=ms_copy_vert_code};VkShaderModule module=VK_NULL_HANDLE;MVK(vkCreateShaderModule(d,&shader,NULL,&module));modules[0]=module;
    if(color||depth){shader.codeSize=depth?sizeof(ms_copy_depth_frag_code):s->image_copy_view_format==VK_FORMAT_A8_UNORM_KHR?sizeof(ms_copy_float_frag_code):sizeof(ms_copy_frag_code);shader.pCode=depth?ms_copy_depth_frag_code:s->image_copy_view_format==VK_FORMAT_A8_UNORM_KHR?ms_copy_float_frag_code:ms_copy_frag_code;MVK(vkCreateShaderModule(d,&shader,NULL,&module));modules[1]=module;}
    if(stencil){shader.codeSize=sizeof(ms_copy_stencil_frag_code);shader.pCode=ms_copy_stencil_frag_code;MVK(vkCreateShaderModule(d,&shader,NULL,&module));modules[2]=module;}
    VkPipelineShaderStageCreateInfo stages[2]={{.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_VERTEX_BIT,.module=modules[0],.pName="main"},{.sType=VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,.stage=VK_SHADER_STAGE_FRAGMENT_BIT,.module=modules[1],.pName="main"}};
    VkPipelineVertexInputStateCreateInfo vertex={.sType=VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO};
    VkPipelineInputAssemblyStateCreateInfo assembly={.sType=VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO,.topology=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST};
    VkPipelineViewportStateCreateInfo viewport={.sType=VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO,.viewportCount=1,.scissorCount=1};
    VkPipelineRasterizationStateCreateInfo raster={.sType=VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO,.polygonMode=VK_POLYGON_MODE_FILL,.cullMode=VK_CULL_MODE_NONE,.frontFace=VK_FRONT_FACE_COUNTER_CLOCKWISE,.lineWidth=1};
    VkPipelineMultisampleStateCreateInfo multisample={.sType=VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO,.rasterizationSamples=s->image_copy_samples,.sampleShadingEnable=VK_TRUE,.minSampleShading=1};
    VkPipelineColorBlendAttachmentState color_state={.colorWriteMask=15};VkPipelineColorBlendStateCreateInfo blend={.sType=VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO,.attachmentCount=color?1u:0u,.pAttachments=color?&color_state:NULL};
    const VkDynamicState dynamic_states[]={VK_DYNAMIC_STATE_VIEWPORT,VK_DYNAMIC_STATE_SCISSOR,VK_DYNAMIC_STATE_STENCIL_WRITE_MASK,VK_DYNAMIC_STATE_STENCIL_REFERENCE};VkPipelineDynamicStateCreateInfo dynamic={.sType=VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO,.dynamicStateCount=2,.pDynamicStates=dynamic_states};
    VkPipelineDepthStencilStateCreateInfo depth_state={.sType=VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO,.depthTestEnable=depth,.depthWriteEnable=depth,.depthCompareOp=VK_COMPARE_OP_ALWAYS};
    VkPipelineRenderingCreateInfo rendering={.sType=VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO,.colorAttachmentCount=color?1u:0u,.pColorAttachmentFormats=color?&view_format:NULL,.depthAttachmentFormat=depth?view_format:VK_FORMAT_UNDEFINED,.stencilAttachmentFormat=stencil?view_format:VK_FORMAT_UNDEFINED};
    VkGraphicsPipelineCreateInfo pipeline={.sType=VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO,.pNext=&rendering,.stageCount=2,.pStages=stages,.pVertexInputState=&vertex,.pInputAssemblyState=&assembly,.pViewportState=&viewport,.pRasterizationState=&raster,.pMultisampleState=&multisample,.pDepthStencilState=color?NULL:&depth_state,.pColorBlendState=&blend,.pDynamicState=&dynamic,.layout=m->layout};
    VkPipeline created_pipeline=VK_NULL_HANDLE;
    if(color||depth){MVK(vkCreateGraphicsPipelines(d,VK_NULL_HANDLE,1,&pipeline,NULL,&created_pipeline));m->pipeline=created_pipeline;}
    if(stencil){stages[1].module=modules[2];dynamic.dynamicStateCount=4;depth_state.depthTestEnable=depth_state.depthWriteEnable=VK_FALSE;depth_state.stencilTestEnable=VK_TRUE;depth_state.front=depth_state.back=(VkStencilOpState){.failOp=VK_STENCIL_OP_KEEP,.passOp=VK_STENCIL_OP_REPLACE,.depthFailOp=VK_STENCIL_OP_KEEP,.compareOp=VK_COMPARE_OP_ALWAYS,.compareMask=255,.writeMask=255,.reference=255};created_pipeline=VK_NULL_HANDLE;MVK(vkCreateGraphicsPipelines(d,VK_NULL_HANDLE,1,&pipeline,NULL,&created_pipeline));m->stencil_pipeline=created_pipeline;}
    VkDescriptorPoolSize pool_size={VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,m->count*binding_count};VkDescriptorPoolCreateInfo pool={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,.maxSets=m->count,.poolSizeCount=1,.pPoolSizes=&pool_size};VkDescriptorPool pool_handle=VK_NULL_HANDLE;MVK(vkCreateDescriptorPool(d,&pool,NULL,&pool_handle));m->pool=pool_handle;
    for(UINT i=0;i<m->count;++i){
        const UINT source_layer=raw?0:whole?i:s->image_region.srcSubresource.baseArrayLayer,destination_layer=raw?0:whole?i:s->image_region.dstSubresource.baseArrayLayer;
        VkDescriptorSetAllocateInfo allocate={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,.descriptorPool=m->pool,.descriptorSetCount=1,.pSetLayouts=&m->set_layout};MVK(vkAllocateDescriptorSets(d,&allocate,&m->views[i].set));
        for(UINT p=0;p<2;++p){const VkImageAspectFlags aspect=p?VK_IMAGE_ASPECT_STENCIL_BIT:color?VK_IMAGE_ASPECT_COLOR_BIT:VK_IMAGE_ASPECT_DEPTH_BIT;if(!(m->aspects&aspect))continue;
            VkImageViewUsageCreateInfo usage={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO,.usage=VK_IMAGE_USAGE_SAMPLED_BIT};VkImageViewCreateInfo view={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,.pNext=&usage,.image=raw?m->raw_images[0]:s->image,.viewType=VK_IMAGE_VIEW_TYPE_2D,.format=view_format,.subresourceRange={aspect,0,1,source_layer,1}};VkImageView view_handle=VK_NULL_HANDLE;MVK(vkCreateImageView(d,&view,NULL,&view_handle));m->views[i].source[p]=view_handle;
            VkDescriptorImageInfo image={.imageView=view_handle,.imageLayout=color?VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL:VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL};VkWriteDescriptorSet write={.sType=VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,.dstSet=m->views[i].set,.dstBinding=p,.descriptorCount=1,.descriptorType=VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE,.pImageInfo=&image};vkUpdateDescriptorSets(d,1,&write,0,NULL);
        }
        VkImageViewUsageCreateInfo usage={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO,.usage=color?VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT:VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT};VkImageViewCreateInfo view={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO,.pNext=&usage,.image=raw?m->raw_images[1]:s->depth_image,.viewType=VK_IMAGE_VIEW_TYPE_2D,.format=view_format,.subresourceRange={m->aspects,0,1,destination_layer,1}};VkImageView view_handle=VK_NULL_HANDLE;MVK(vkCreateImageView(d,&view,NULL,&view_handle));m->views[i].destination=view_handle;
    }
done:
    for(UINT i=0;i<3;++i)if(modules[i])vkDestroyShaderModule(d,modules[i],NULL);return status;
#undef MVK
}
static HRESULT multisample_copies_prepare(struct predicate_batch *b,UINT count,const QLDX12_GRAPHICS_STEP *steps){
    for(UINT i=0;i<count;++i)if(predicate_multisample_step(&steps[i])){
        struct ms_copy *m=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*m));if(!m)return E_OUTOFMEMORY;b->entries[i].multisample=m;
        HRESULT status=multisample_copy_prepare(b,&steps[i],m);if(FAILED(status))return status;
    }
    return S_OK;
}
static void multisample_copy_draw(struct predicate_batch *b,VkCommandBuffer command,struct ms_copy *m,const QLDX12_GRAPHICS_STEP *s,UINT operation){
    const BOOL raw=m->raw_images[0]!=VK_NULL_HANDLE,whole=s->work.kind==QLDX12_NC_IMAGE_COPY,color=m->aspects==VK_IMAGE_ASPECT_COLOR_BIT;
    for(UINT i=0;i<m->count;++i){
        const VkImageCopy region=raw?(VkImageCopy){.srcSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,0,1},.dstSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,0,1},.extent=whole?s->image_copy_extent:s->image_region.extent}:whole?(VkImageCopy){.srcSubresource={m->aspects,0,i,1},.dstSubresource={m->aspects,0,i,1},.extent=s->image_copy_extent}:s->image_region;
        const VkImageLayout source_layout=color?VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL:VK_IMAGE_LAYOUT_DEPTH_STENCIL_READ_ONLY_OPTIMAL,destination_layout=color?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
        VkImageMemoryBarrier2 images[2]={{0}};const VkImageLayout idle=raw?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:s->image_idle_layout?s->image_idle_layout:destination_layout;const VkImageAspectFlags barrier_aspects=raw?VK_IMAGE_ASPECT_COLOR_BIT:s->image_copy_aspects?s->image_copy_aspects:m->aspects;
        for(UINT target=0;target<2;++target)images[target]=(VkImageMemoryBarrier2){.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,.dstStageMask=target?(color?VK_PIPELINE_STAGE_2_COLOR_ATTACHMENT_OUTPUT_BIT:VK_PIPELINE_STAGE_2_EARLY_FRAGMENT_TESTS_BIT|VK_PIPELINE_STAGE_2_LATE_FRAGMENT_TESTS_BIT):VK_PIPELINE_STAGE_2_FRAGMENT_SHADER_BIT,.dstAccessMask=target?(color?VK_ACCESS_2_COLOR_ATTACHMENT_READ_BIT|VK_ACCESS_2_COLOR_ATTACHMENT_WRITE_BIT:VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_READ_BIT|VK_ACCESS_2_DEPTH_STENCIL_ATTACHMENT_WRITE_BIT):VK_ACCESS_2_SHADER_SAMPLED_READ_BIT,.oldLayout=idle,.newLayout=target?destination_layout:source_layout,.srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=raw?m->raw_images[target]:target?s->depth_image:s->image,.subresourceRange={barrier_aspects,0,1,target?region.dstSubresource.baseArrayLayer:region.srcSubresource.baseArrayLayer,1}};
        VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=2,.pImageMemoryBarriers=images};b->barrier(command,&dependency);
        VkRenderingAttachmentInfo attachment={.sType=VK_STRUCTURE_TYPE_RENDERING_ATTACHMENT_INFO,.imageView=m->views[i].destination,.imageLayout=destination_layout,.loadOp=VK_ATTACHMENT_LOAD_OP_LOAD,.storeOp=VK_ATTACHMENT_STORE_OP_STORE};
        const VkRect2D area={{region.dstOffset.x,region.dstOffset.y},{region.extent.width,region.extent.height}};
        VkRenderingInfo rendering={.sType=VK_STRUCTURE_TYPE_RENDERING_INFO,.renderArea=area,.layerCount=1,.colorAttachmentCount=color?1u:0u,.pColorAttachments=color?&attachment:NULL,.pDepthAttachment=m->aspects&VK_IMAGE_ASPECT_DEPTH_BIT?&attachment:NULL,.pStencilAttachment=m->aspects&VK_IMAGE_ASPECT_STENCIL_BIT?&attachment:NULL};
        if(s->predicate_index){VkConditionalRenderingBeginInfoEXT condition={.sType=VK_STRUCTURE_TYPE_CONDITIONAL_RENDERING_BEGIN_INFO_EXT,.buffer=b->entries[s->predicate_index-1].buffer,.offset=8,.flags=operation?VK_CONDITIONAL_RENDERING_INVERTED_BIT_EXT:0};b->begin(command,&condition);}
        m->begin(command,&rendering);b->sets(command,VK_PIPELINE_BIND_POINT_GRAPHICS,m->layout,0,1,&m->views[i].set,0,NULL);
        VkViewport viewport={(float)area.offset.x,(float)area.offset.y,(float)area.extent.width,(float)area.extent.height,0,1};m->viewport(command,0,1,&viewport);m->scissor(command,0,1,&area);
        struct {int32_t delta[2];UINT mask;} push={{region.srcOffset.x-region.dstOffset.x,region.srcOffset.y-region.dstOffset.y},0};b->push(command,m->layout,VK_SHADER_STAGE_FRAGMENT_BIT,0,color?8u:(UINT)sizeof(push),&push);
        if(m->pipeline){b->bind(command,VK_PIPELINE_BIND_POINT_GRAPHICS,m->pipeline);m->draw(command,3,1,0,0);}
        if(m->stencil_pipeline){b->bind(command,VK_PIPELINE_BIND_POINT_GRAPHICS,m->stencil_pipeline);m->stencil_mask(command,VK_STENCIL_FACE_FRONT_AND_BACK,255);m->stencil_reference(command,VK_STENCIL_FACE_FRONT_AND_BACK,0);m->draw(command,3,1,0,0);m->stencil_reference(command,VK_STENCIL_FACE_FRONT_AND_BACK,255);
            for(UINT bit=1;bit<=128;bit<<=1){push.mask=bit;b->push(command,m->layout,VK_SHADER_STAGE_FRAGMENT_BIT,0,color?8u:(UINT)sizeof(push),&push);m->stencil_mask(command,VK_STENCIL_FACE_FRONT_AND_BACK,bit);m->draw(command,3,1,0,0);}}
        m->end(command);if(s->predicate_index)b->end(command);
        for(UINT target=0;target<2;++target){images[target].srcStageMask=images[target].dstStageMask;images[target].srcAccessMask=images[target].dstAccessMask;images[target].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;images[target].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;images[target].oldLayout=images[target].newLayout;images[target].newLayout=idle;}b->barrier(command,&dependency);
    }
}
/* Maintenance8 depth/color transfers preserve the per-sample representation.
 * Snapshot both original planes, conditionally merge UINT samples, then copy
 * the selected result back. Only the draw is conditional; transfers remain
 * unconditional and preserve the original destination when disabled. */
static void multisample_raw_depth_record(struct predicate_batch *b,VkCommandBuffer command,struct ms_copy *m,const QLDX12_GRAPHICS_STEP *s,UINT operation){
    struct ms_copy *raw=m->raw_depth;
    PFN_vkCmdCopyImage copy=(PFN_vkCmdCopyImage)(uintptr_t)b->get(b->device,"vkCmdCopyImage");
    const BOOL whole=s->work.kind==QLDX12_NC_IMAGE_COPY;
    const VkImage originals[2]={s->image,s->depth_image};
    const VkImageLayout idle=s->image_idle_layout?s->image_idle_layout:VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
    const VkImageLayout destination_idle=s->image_destination_idle_layout?s->image_destination_idle_layout:idle;
    const BOOL cross=cross_aspect_copy(s);
    const VkImageAspectFlags aspects=s->image_copy_aspects?s->image_copy_aspects:multisample_copy_aspects(s);
    for(UINT layer=0;layer<m->count;++layer){
        VkImageCopy region=whole?(VkImageCopy){.srcSubresource={VK_IMAGE_ASPECT_DEPTH_BIT,0,layer,1},.dstSubresource={VK_IMAGE_ASPECT_DEPTH_BIT,0,layer,1},.extent=s->image_copy_extent}:s->image_region;
        region.srcSubresource.aspectMask=cross?s->image_copy_aspects:VK_IMAGE_ASPECT_DEPTH_BIT;region.dstSubresource.aspectMask=cross?s->image_copy_destination_aspects:VK_IMAGE_ASPECT_DEPTH_BIT;
        const VkImageSubresourceLayers original_parts[2]={region.srcSubresource,region.dstSubresource};
        const VkOffset3D offsets[2]={region.srcOffset,region.dstOffset};
        VkImageMemoryBarrier2 images[4]={{0}};
        for(UINT i=0;i<4;++i){const BOOL scratch=i>=2;const UINT at=i&1;
            images[i]=(VkImageMemoryBarrier2){.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,
                .srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
                .dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=scratch?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT,
                .oldLayout=scratch?VK_IMAGE_LAYOUT_UNDEFINED:at?destination_idle:idle,.newLayout=scratch?VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL:VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,
                .image=scratch?raw->raw_images[at]:originals[at],.subresourceRange={scratch?VK_IMAGE_ASPECT_COLOR_BIT:cross?original_parts[at].aspectMask:aspects,scratch?0:original_parts[at].mipLevel,1,scratch?0:original_parts[at].baseArrayLayer,1}};
        }
        VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=4,.pImageMemoryBarriers=images};b->barrier(command,&dependency);
        for(UINT at=0;at<2;++at){VkImageCopy snapshot={.srcSubresource=original_parts[at],.srcOffset=offsets[at],.dstSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,0,1},.extent=region.extent};copy(command,originals[at],VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,raw->raw_images[at],VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&snapshot);}
        for(UINT i=0;i<4;++i){images[i].srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;images[i].srcAccessMask=i>=2?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT;images[i].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;images[i].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;images[i].oldLayout=images[i].newLayout;images[i].newLayout=i>=2?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:i?destination_idle:idle;}
        b->barrier(command,&dependency);
        multisample_copy_draw(b,command,raw,s,operation);
        VkImageMemoryBarrier2 back[2]={images[1],images[3]};
        back[0].oldLayout=destination_idle;back[0].newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        back[1].oldLayout=VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;back[1].newLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
        for(UINT i=0;i<2;++i){back[i].srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;back[i].srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;back[i].dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;back[i].dstAccessMask=i?VK_ACCESS_2_TRANSFER_READ_BIT:VK_ACCESS_2_TRANSFER_WRITE_BIT;}
        VkDependencyInfo restore={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=2,.pImageMemoryBarriers=back};b->barrier(command,&restore);
        VkImageCopy result={.srcSubresource={VK_IMAGE_ASPECT_COLOR_BIT,0,0,1},.dstSubresource=region.dstSubresource,.dstOffset=region.dstOffset,.extent=region.extent};copy(command,raw->raw_images[1],VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,s->depth_image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&result);
        for(UINT i=0;i<2;++i){back[i].srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;back[i].srcAccessMask=back[i].dstAccessMask;back[i].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;back[i].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;back[i].oldLayout=back[i].newLayout;back[i].newLayout=i?VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL:destination_idle;}
        b->barrier(command,&restore);
    }
}
static void multisample_copy_record(struct predicate_batch *b,VkCommandBuffer command,UINT index,const QLDX12_GRAPHICS_STEP *s,UINT operation){
    struct ms_copy *m=b->entries[index].multisample;
    if(m->raw_depth)multisample_raw_depth_record(b,command,m,s,operation);
    if(m->aspects)multisample_copy_draw(b,command,m,s,operation);
}
