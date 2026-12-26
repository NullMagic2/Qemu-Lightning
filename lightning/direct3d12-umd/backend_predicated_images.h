/* Raw image copies use two GPU snapshots. Only the source-to-destination byte
 * merge is conditional; Vulkan image transfers themselves are unconditional.
 * One scratch pair is reused in order for every mip/layer of a whole copy. */
#pragma once
static BOOL cross_aspect_copy(const QLDX12_GRAPHICS_STEP *s){return s->image_copy_destination_aspects && s->image_copy_destination_aspects!=s->image_copy_aspects;}
static BOOL predicate_image_step(const QLDX12_GRAPHICS_STEP *s)
{return (s->predicate_index && (s->work.kind==QLDX12_NC_IMAGE_COPY || s->work.kind==QLDX12_NC_IMAGE_REGION_COPY || s->work.kind==QLDX12_NC_IMAGE_RESOLVE)) || (s->work.kind==QLDX12_NC_IMAGE_REGION_COPY && s->packed_plane_staging) || (cross_aspect_copy(s) && s->image_copy_samples==1 && (s->work.kind==QLDX12_NC_IMAGE_COPY || s->work.kind==QLDX12_NC_IMAGE_REGION_COPY));}

static uint64_t predicate_image_plane_bytes(const QLDX12_GRAPHICS_STEP *s,VkExtent3D extent,VkImageAspectFlags aspect)
{
    const UINT bytes=aspect==VK_IMAGE_ASPECT_STENCIL_BIT?1:aspect==VK_IMAGE_ASPECT_DEPTH_BIT?(s->image_copy_format==VK_FORMAT_D16_UNORM?2:4):ql_dx12_vk_copy_element_bytes(s->image_copy_format);
    const UINT block=ql_dx12_vk_block_bytes(s->image_copy_format)?4:1;
    const uint64_t columns=extent.width/block+(extent.width%block!=0),rows=extent.height/block+(extent.height%block!=0);
    if(!bytes || !columns || !rows || !extent.depth || columns>UINT64_MAX/bytes/rows/extent.depth)return 0;
    return columns*bytes*rows*extent.depth;
}

static uint64_t predicate_image_bytes(const QLDX12_GRAPHICS_STEP *s,VkExtent3D extent){return predicate_image_plane_bytes(s,extent,(s->image_copy_aspects&VK_IMAGE_ASPECT_DEPTH_BIT)?VK_IMAGE_ASPECT_DEPTH_BIT:VK_IMAGE_ASPECT_COLOR_BIT);}
static HRESULT predicate_images_prepare(struct predicate_batch *b,UINT count,const QLDX12_GRAPHICS_STEP *steps)
{
    PFN_vkGetBufferDeviceAddress address=(PFN_vkGetBufferDeviceAddress)(uintptr_t)b->get(b->device,"vkGetBufferDeviceAddress");
    for(UINT i=0;i<count;++i){
        const QLDX12_GRAPHICS_STEP *s=&steps[i];if(!predicate_image_step(s)||predicate_multisample_step(s))continue;
        if(s->work.kind==QLDX12_NC_IMAGE_RESOLVE?s->image_copy_samples<=1:s->image_copy_samples!=1)return E_NOINTERFACE;
        struct predicate_entry *e=&b->entries[i];
        const uint64_t bytes=predicate_image_bytes(s,s->work.kind==QLDX12_NC_IMAGE_COPY?s->image_copy_extent:s->work.kind==QLDX12_NC_IMAGE_RESOLVE?s->image_resolve_region.extent:s->image_region.extent);
        if(!bytes || bytes>(UINT64_MAX/2)-15)return E_INVALIDARG;
        if(!address || !s->cbvs.create_scratch)return E_NOINTERFACE;
        e->copy_span=(bytes+15)&~UINT64_C(15);
        HRESULT status=s->cbvs.create_scratch(s->cbvs.scratch_context,e->copy_span*2,&e->copy_owner,&e->copy_buffer);
        if(FAILED(status))return status;
        VkBufferDeviceAddressInfo info={.sType=VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO,.buffer=e->copy_buffer};
        e->copy_address=address(b->device,&info);if(!e->copy_address)return E_FAIL;
    }
    return S_OK;
}

static void predicate_image_region_record(struct predicate_batch *b,VkCommandBuffer command,UINT index,
    const QLDX12_GRAPHICS_STEP *step,UINT operation,const VkImageCopy *region,
    PFN_vkCmdCopyImageToBuffer read,PFN_vkCmdCopyBufferToImage write,PFN_vkCmdResolveImage resolve)
{
    const struct predicate_entry *e=&b->entries[index];
    const VkImageLayout idle=step->image_idle_layout?step->image_idle_layout:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;
    const VkImageLayout destination_idle=step->image_destination_idle_layout?step->image_destination_idle_layout:idle;
    VkImageMemoryBarrier2 images[2]={{0}};
    const VkImageSubresourceLayers layers[2]={region->srcSubresource,region->dstSubresource};
    for(UINT i=0;i<2;++i){
        images[i]=(VkImageMemoryBarrier2){.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,
            .srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
            .dstStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT,
            .oldLayout=i?destination_idle:idle,.newLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
            .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,
            .image=i?step->depth_image:step->image,
            .subresourceRange={i&&step->image_copy_destination_aspects?step->image_copy_destination_aspects:step->image_copy_aspects?step->image_copy_aspects:VK_IMAGE_ASPECT_COLOR_BIT,layers[i].mipLevel,1,layers[i].baseArrayLayer,1}};
    }
    VkMemoryBarrier2 memory={.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2,
        .srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
        .dstStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT|VK_ACCESS_2_TRANSFER_WRITE_BIT};
    VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory,
        .imageMemoryBarrierCount=2,.pImageMemoryBarriers=images};
    b->barrier(command,&dependency);
    VkBufferImageCopy source={.imageSubresource=region->srcSubresource,.imageOffset=region->srcOffset,.imageExtent=region->extent};
    VkBufferImageCopy destination={.bufferOffset=e->copy_span,.imageSubresource=region->dstSubresource,.imageOffset=region->dstOffset,.imageExtent=region->extent};
    if(step->image_copy_destination_extent.width){
        destination.imageExtent=step->image_copy_destination_extent;
        if(step->work.kind==QLDX12_NC_IMAGE_COPY){const UINT mip=region->dstSubresource.mipLevel;destination.imageExtent=(VkExtent3D){destination.imageExtent.width>>mip?destination.imageExtent.width>>mip:1,destination.imageExtent.height>>mip?destination.imageExtent.height>>mip:1,destination.imageExtent.depth>>mip?destination.imageExtent.depth>>mip:1};}
    }
    if(!step->predicate_index){
        /* Transfer representations also carry raw color/depth casts, without numeric conversion.
         * Packed depth/stencil staging preserves the untouched sibling plane. */
        source.bufferOffset=e->copy_span;
        read(command,step->image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,e->copy_buffer,1,&source);
        memory.srcStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;memory.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;
        memory.dstStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;memory.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;
        VkDependencyInfo visible={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory};b->barrier(command,&visible);
        goto write_plane;
    }
    read(command,step->depth_image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,e->copy_buffer,1,&destination);
    if(step->work.kind==QLDX12_NC_IMAGE_RESOLVE){
        /* Resolve is unconditional in Vulkan. Keep the original destination
         * snapshot and merge the resolved result only when the predicate passes. */
        images[1].srcStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;images[1].srcAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;
        images[1].oldLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;images[1].newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;images[1].dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;
        VkDependencyInfo to_resolve={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&images[1]};b->barrier(command,&to_resolve);
        resolve(command,step->image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,step->depth_image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&step->image_resolve_region);
        images[1].srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;images[1].oldLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;images[1].newLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;images[1].dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;b->barrier(command,&to_resolve);
        source.imageSubresource=destination.imageSubresource;source.imageOffset=destination.imageOffset;
        read(command,step->depth_image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,e->copy_buffer,1,&source);
    }else read(command,step->image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,e->copy_buffer,1,&source);
    memory.srcStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;memory.srcAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;
    memory.dstStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.dstAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT;
    VkDependencyInfo visible={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory};b->barrier(command,&visible);
    VkConditionalRenderingBeginInfoEXT condition={.sType=VK_STRUCTURE_TYPE_CONDITIONAL_RENDERING_BEGIN_INFO_EXT,
        .buffer=b->entries[step->predicate_index-1].buffer,.offset=8,.flags=operation?VK_CONDITIONAL_RENDERING_INVERTED_BIT_EXT:0};
    b->begin(command,&condition);
    predicate_buffer_dispatch(b,command,e->copy_address,e->copy_address+e->copy_span,predicate_image_plane_bytes(step,region->extent,region->srcSubresource.aspectMask),step->predicate_group_limit,(QLDX12_PREDICATE_BUFFER_ARGUMENTS){0});
    b->end(command);
    memory.srcStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.srcAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT;
    memory.dstStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;memory.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;b->barrier(command,&visible);
write_plane:
    images[1].srcStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;images[1].srcAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;
    images[1].oldLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;images[1].newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;images[1].dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;
    VkDependencyInfo destination_transition={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&images[1]};b->barrier(command,&destination_transition);
    write(command,e->copy_buffer,step->depth_image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&destination);
    for(UINT i=0;i<2;++i){
        images[i].srcStageMask=VK_PIPELINE_STAGE_2_ALL_TRANSFER_BIT;images[i].srcAccessMask=images[i].dstAccessMask;
        images[i].dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;images[i].dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;
        images[i].oldLayout=images[i].newLayout;images[i].newLayout=i?destination_idle:idle;
    }
    dependency.memoryBarrierCount=0;b->barrier(command,&dependency);
}

static void predicate_image_record(struct predicate_batch *b,VkCommandBuffer command,UINT index,
    const QLDX12_GRAPHICS_STEP *step,UINT operation,PFN_vkCmdCopyImageToBuffer read,PFN_vkCmdCopyBufferToImage write,PFN_vkCmdResolveImage resolve)
{
    if(step->work.kind==QLDX12_NC_IMAGE_RESOLVE){const VkImageResolve *r=&step->image_resolve_region;VkImageCopy region={.srcSubresource=r->srcSubresource,.dstSubresource=r->dstSubresource,.srcOffset=r->srcOffset,.dstOffset=r->dstOffset,.extent=r->extent};predicate_image_region_record(b,command,index,step,operation,&region,read,write,resolve);return;}
    if(step->work.kind==QLDX12_NC_IMAGE_REGION_COPY){predicate_image_region_record(b,command,index,step,operation,&step->image_region,read,write,resolve);return;}
    for(UINT mip=0;mip<step->image_copy_mips;++mip)for(UINT layer=0;layer<step->image_copy_layers;++layer)for(VkImageAspectFlags aspect=VK_IMAGE_ASPECT_COLOR_BIT;aspect<=VK_IMAGE_ASPECT_STENCIL_BIT;aspect<<=1){
        if(!((step->image_copy_aspects?step->image_copy_aspects:VK_IMAGE_ASPECT_COLOR_BIT)&aspect))continue;
        VkImageCopy region={.srcSubresource={aspect,mip,layer,1},.dstSubresource={step->image_copy_destination_aspects?step->image_copy_destination_aspects:aspect,mip,layer,1},
            .extent={step->image_copy_extent.width>>mip?step->image_copy_extent.width>>mip:1,
                step->image_copy_extent.height>>mip?step->image_copy_extent.height>>mip:1,
                step->image_copy_extent.depth>>mip?step->image_copy_extent.depth>>mip:1}};
        predicate_image_region_record(b,command,index,step,operation,&region,read,write,resolve);
    }
}
