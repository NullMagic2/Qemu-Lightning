/* Transfer commands ignore Vulkan conditional rendering. Preserve the original
 * destination in GPU scratch and predicate only the payload byte writes. Each
 * row is copied separately so application row/slice padding stays untouched. */
#pragma once
static BOOL predicate_texture_step(const QLDX12_GRAPHICS_STEP *step)
{return step->work.kind==QLDX12_NC_TEXTURE_TRANSFER && !ms_tile_step(step) && (step->predicate_index || ql_dx12_converted_texture(step->work.texture.footprint.format) || (!step->work.texture.upload && step->image_copy_format==VK_FORMAT_D24_UNORM_S8_UINT && step->texture_region.imageSubresource.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT));}

static HRESULT predicate_textures_prepare(struct predicate_batch *b,UINT count,const QLDX12_GRAPHICS_STEP *steps)
{
    PFN_vkGetBufferDeviceAddress address=(PFN_vkGetBufferDeviceAddress)(uintptr_t)b->get(b->device,"vkGetBufferDeviceAddress");
    for(UINT i=0;i<count;++i){
        const QLDX12_GRAPHICS_STEP *s=&steps[i];if(!predicate_texture_step(s))continue;
        struct predicate_entry *e=&b->entries[i];
        if(!address || !s->cbvs.create_scratch)return E_NOINTERFACE;
        const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *f=&s->work.texture.footprint;
        uint64_t bytes=s->texture_bytes;
        if(ql_dx12_converted_texture(f->format)){const UINT backing=ql_dx12_packed_rgb(f->format)?4:16;if(!f->width || !f->height || !f->depth || (uint64_t)f->width*f->height>UINT64_MAX/f->depth/backing)return E_INVALIDARG;bytes=(uint64_t)f->width*f->height*f->depth*backing;}
        if(bytes>UINT64_MAX-3)return E_OUTOFMEMORY;
        HRESULT status=s->cbvs.create_scratch(s->cbvs.scratch_context,(bytes+3)&~UINT64_C(3),&e->copy_owner,&e->copy_buffer);
        if(FAILED(status))return status;
        VkBufferDeviceAddressInfo info={.sType=VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO,.buffer=e->copy_buffer};
        e->copy_address=address(b->device,&info);if(!e->copy_address)return E_FAIL;
    }
    return S_OK;
}

static void predicate_texture_record(struct predicate_batch *b,VkCommandBuffer command,UINT index,
    const QLDX12_GRAPHICS_STEP *step,UINT operation,PFN_vkCmdCopyImageToBuffer read,PFN_vkCmdCopyBufferToImage write)
{
    const BOOL upload=step->work.texture.upload!=0;
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *f=&step->work.texture.footprint;
    const UINT block_width=ql_dx12_copy_block_width(f->format),block_height=ql_dx12_copy_block_height(f->format),texel=ql_dx12_copy_element_bytes(f->format);
    const UINT rows=f->height/block_height+(f->height%block_height!=0),columns=f->width/block_width+(f->width%block_width!=0);
    const struct predicate_entry *e=&b->entries[index];
    const BOOL converted=ql_dx12_converted_texture(f->format);const UINT backing=ql_dx12_packed_rgb(f->format)?4:16;
    VkBufferImageCopy region=step->texture_region;region.bufferOffset=0;
    if(converted){region.bufferRowLength=f->width;region.bufferImageHeight=f->height;}
    VkImageMemoryBarrier2 image={.sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2,
        .srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT,.srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT,
        .dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT,.dstAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT,
        .oldLayout=(step->image_idle_layout?step->image_idle_layout:ql_dx12_dxgi_idle_layout(f->format)),.newLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
        .srcQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.dstQueueFamilyIndex=VK_QUEUE_FAMILY_IGNORED,.image=step->image,
        .subresourceRange={step->image_copy_aspects?step->image_copy_aspects:region.imageSubresource.aspectMask,region.imageSubresource.mipLevel,1,region.imageSubresource.baseArrayLayer,1}};
    VkDependencyInfo dependency={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.imageMemoryBarrierCount=1,.pImageMemoryBarriers=&image};
    b->barrier(command,&dependency);
    read(command,step->image,VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,e->copy_buffer,1,&region);
    /* Reading before every upload preserves disabled-predicate destination
     * texels. Readback uses the same scratch as the conditional source. */
    VkMemoryBarrier2 memory={.sType=VK_STRUCTURE_TYPE_MEMORY_BARRIER_2,.srcStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT,
        .srcAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_WRITE_BIT,.dstStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT,
        .dstAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT};
    VkDependencyInfo visible={.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO,.memoryBarrierCount=1,.pMemoryBarriers=&memory};
    b->barrier(command,&visible);
    if(step->predicate_index){VkConditionalRenderingBeginInfoEXT condition={.sType=VK_STRUCTURE_TYPE_CONDITIONAL_RENDERING_BEGIN_INFO_EXT,
        .buffer=b->entries[step->predicate_index-1].buffer,.offset=8,.flags=operation?VK_CONDITIONAL_RENDERING_INVERTED_BIT_EXT:0};b->begin(command,&condition);}
    for(UINT z=0;z<f->depth;++z)for(UINT y=0;y<rows;++y){
        const uint64_t offset=(uint64_t)z*f->slice_pitch+(uint64_t)y*f->row_pitch;
        const uint64_t physical=converted?((uint64_t)z*f->height+y)*f->width*backing:offset;
        const VkDeviceAddress source=upload?step->buffer_source_address+offset:e->copy_address+physical;
        const VkDeviceAddress destination=upload?e->copy_address+physical:step->buffer_destination_address+offset;
        if(converted)converted_texture_dispatch(b,command,source,destination,f->width,step->predicate_group_limit,upload,f->format);
        else predicate_buffer_dispatch(b,command,source,destination,(uint64_t)columns*texel,step->predicate_group_limit,(QLDX12_PREDICATE_BUFFER_ARGUMENTS){.mode=!upload && step->image_copy_format==VK_FORMAT_D24_UNORM_S8_UINT && region.imageSubresource.aspectMask==VK_IMAGE_ASPECT_DEPTH_BIT?8:0});
    }
    if(step->predicate_index)b->end(command);
    memory.srcStageMask=VK_PIPELINE_STAGE_2_COMPUTE_SHADER_BIT;memory.srcAccessMask=VK_ACCESS_2_SHADER_STORAGE_READ_BIT|VK_ACCESS_2_SHADER_STORAGE_WRITE_BIT;
    memory.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;memory.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
    b->barrier(command,&visible);
    if(upload){
        image.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;image.srcAccessMask=VK_ACCESS_2_TRANSFER_READ_BIT;
        image.dstStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;image.dstAccessMask=VK_ACCESS_2_TRANSFER_WRITE_BIT;
        image.oldLayout=VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;image.newLayout=VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
        b->barrier(command,&dependency);
        write(command,e->copy_buffer,step->image,VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,1,&region);
    }
    image.srcStageMask=VK_PIPELINE_STAGE_2_COPY_BIT;image.srcAccessMask=upload?VK_ACCESS_2_TRANSFER_WRITE_BIT:VK_ACCESS_2_TRANSFER_READ_BIT;
    image.dstStageMask=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT;image.dstAccessMask=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT;
    image.oldLayout=upload?VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL:VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
    image.newLayout=(step->image_idle_layout?step->image_idle_layout:ql_dx12_dxgi_idle_layout(f->format));b->barrier(command,&dependency);
}
