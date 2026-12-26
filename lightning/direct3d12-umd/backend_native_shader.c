/* Module: lightning.direct3d12_umd.backend_native_shader
 * Purpose: Create/destroy genuine Vulkan layout/shader objects with exact ownership.
 * Created: 2026-10-24
 * Architecture: Thin Vulkan ABI calls implement Rust-owned native object policy.
 * No Vulkan handle escapes this internal C boundary; owned compiled input supports diagnostics.
 */
#include "backend_native_shader.h"
#include <stdatomic.h>
#include <limits.h>

_Static_assert(VK_HEADER_VERSION == 335, "pinned official Vulkan headers");
_Static_assert(sizeof(uint32_t) == 4, "official SPIR-V word size");

struct layout_owner {
    VkDevice device;
    VkPipelineLayout layout;
    VkDescriptorSetLayout uniform_layout,bounds_layout;
    UINT static_count;
    VkSampler static_samplers[QLDX12_STATIC_SAMPLER_BANK_CAPACITY];
    VkShaderStageFlags static_stages[QLDX12_STATIC_SAMPLER_BANK_CAPACITY];
    uint64_t static_metadata[QLDX12_STATIC_SAMPLER_BANK_CAPACITY];
    VkDescriptorSetLayout static_layout;
    VkDescriptorPool static_pool;
    VkDescriptorSet static_set;
    PFN_vkDestroyDescriptorPool destroy_static_pool;
    uint32_t uniform_bindings;
    UINT array_counts[64];
    QLDX12_DESCRIPTOR_WINDOW windows[256];
    uint64_t uniform_mask,uniform_stages[6],sampled_images,samplers,storage_srvs,storage_images,shadow_srvs,counters,texel_srvs,texel_uavs;
    PFN_vkDestroyDescriptorSetLayout destroy_uniform_layout;
    uint32_t words;
    BOOL stage_remaps;
    QLDX12_STAGE_BINDING_REMAP remaps[5];
    QLDX12_STAGE_ARRAY_REMAP arrays[5];
    uintptr_t null_cbv;
    void (*destroy_cbv)(uintptr_t);
    PFN_vkDestroyPipelineLayout destroy;
};

HRESULT ql_dx12_vk_layout_stage_remaps(uintptr_t handle,const QLDX12_STAGE_BINDING_REMAP maps[5])
{
    struct layout_owner *owner=(void*)handle;
    if(!owner || !maps)return E_INVALIDARG;
    CopyMemory(owner->remaps,maps,sizeof(owner->remaps));owner->stage_remaps=TRUE;return S_OK;
}

HRESULT ql_dx12_vk_layout_stage_array_remaps(uintptr_t handle,const QLDX12_STAGE_ARRAY_REMAP maps[5])
{
    struct layout_owner *owner=(void*)handle;if(!owner || !maps)return E_INVALIDARG;
    for(UINT stage=0;stage<5;++stage)for(UINT i=0;i<64;++i)if(maps[stage].counts[i]>128 || (maps[stage].counts[i]?maps[stage].first[i]>=maps[stage].counts[i]:maps[stage].first[i]!=0))return E_INVALIDARG;
    CopyMemory(owner->arrays,maps,sizeof(owner->arrays));return S_OK;
}

struct shader_owner {
    atomic_uint references;
    uint32_t *capture_code;SIZE_T capture_bytes;
    struct shader_comment *comment;
    VkDevice device;
    VkShaderModule module;
    uint64_t storage_images,counters,shareable_images;
    BOOL alpha_guard,output_coverage,output_depth,sample_frequency,raster_sample_query;
    BOOL point_size_one;
    BOOL point_output;
    uint64_t ordinary_budget,point_budget,input_budget;
    UINT geometry_vertices,geometry_invocations,geometry_input,geometry_output,execution_model;BOOL geometry;
    uint64_t patch_budget;
    UINT stream_output_mask;
    UINT array_counts[64];
    uint64_t shadow_srvs,texel_srvs,texel_uavs;
    uint16_t image_shapes[64],storage_image_formats[64];
    uint32_t storage_shape_types[64];
    uint64_t sampler_modes[2];
    PFN_vkDestroyShaderModule destroy;
};

#include "backend_shader_comments.inc"

static HRESULT result(VkResult status)
{
    switch (status) {
    case VK_SUCCESS: return S_OK;
    case VK_ERROR_DEVICE_LOST: return DXGI_ERROR_DEVICE_REMOVED;
    case VK_ERROR_OUT_OF_HOST_MEMORY:
    case VK_ERROR_OUT_OF_DEVICE_MEMORY: return E_OUTOFMEMORY;
    default: return E_FAIL;
    }
}

HRESULT ql_dx12_vk_empty_layout_create(VkDevice device,
    PFN_vkGetDeviceProcAddr get, uintptr_t *output)
{
    return ql_dx12_vk_root_layout_create(device,get,0,output);
}
HRESULT ql_dx12_vk_root_layout_create(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uintptr_t *output)
{return ql_dx12_vk_root_descriptor_layout_create(device,get,words,0,0,0,0,output);}
VkDevice ql_dx12_vk_layout_device(uintptr_t handle){const struct layout_owner *o=(void*)handle;return o?o->device:VK_NULL_HANDLE;}
HRESULT ql_dx12_vk_layout_static_samplers(uintptr_t handle,VkDevice device,UINT count,
    const VkSampler *samplers,const VkShaderStageFlags *stages,const uint64_t *metadata)
{
    struct layout_owner *o=(void*)handle;
    const VkShaderStageFlags graphics=VK_SHADER_STAGE_VERTEX_BIT|VK_SHADER_STAGE_FRAGMENT_BIT|VK_SHADER_STAGE_GEOMETRY_BIT|VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT|VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT;
    if(!o || o->device!=device || o->static_count || !count || count>QLDX12_STATIC_SAMPLER_BANK_CAPACITY || !samplers || !stages || !metadata)return E_INVALIDARG;
    for(UINT i=0;i<count;++i)if(!samplers[i] || !stages[i] || (stages[i]&~graphics))return E_INVALIDARG;
    CopyMemory(o->static_samplers,samplers,count*sizeof(*samplers));
    CopyMemory(o->static_stages,stages,count*sizeof(*stages));CopyMemory(o->static_metadata,metadata,count*sizeof(*metadata));o->static_count=count;return S_OK;
}
UINT ql_dx12_vk_layout_static_sampler_count(uintptr_t handle,VkDevice device){const struct layout_owner *o=(void*)handle;return o&&o->device==device?o->static_count:0;}
HRESULT ql_dx12_vk_layout_static_sampler_set(uintptr_t handle,VkDevice device,VkDescriptorSet *set){const struct layout_owner *o=(void*)handle;if(!o||o->device!=device||!set)return E_INVALIDARG;*set=o->static_set;return S_OK;}

/* The specialized PSO layout owns the set and pool. Sampler objects remain
 * borrowed from its independently retained logical root,including replay. */
static HRESULT create_static_bank(struct layout_owner *o,PFN_vkGetDeviceProcAddr get,
    UINT count,const VkSampler *samplers,const VkShaderStageFlags *stages,const uint64_t *metadata)
{
    HRESULT checked=ql_dx12_vk_layout_static_samplers((uintptr_t)o,o->device,count,samplers,stages,metadata);
    if(FAILED(checked))return checked;
    PFN_vkCreateDescriptorSetLayout make=(PFN_vkCreateDescriptorSetLayout)(uintptr_t)get(o->device,"vkCreateDescriptorSetLayout");
    PFN_vkCreateDescriptorPool pool=(PFN_vkCreateDescriptorPool)(uintptr_t)get(o->device,"vkCreateDescriptorPool");
    PFN_vkAllocateDescriptorSets allocate=(PFN_vkAllocateDescriptorSets)(uintptr_t)get(o->device,"vkAllocateDescriptorSets");
    o->destroy_uniform_layout=(PFN_vkDestroyDescriptorSetLayout)(uintptr_t)get(o->device,"vkDestroyDescriptorSetLayout");
    o->destroy_static_pool=(PFN_vkDestroyDescriptorPool)(uintptr_t)get(o->device,"vkDestroyDescriptorPool");
    if(!make||!pool||!allocate||!o->destroy_uniform_layout||!o->destroy_static_pool)return E_NOINTERFACE;
    VkDescriptorSetLayoutCreateInfo info={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO};
    VkDescriptorSetLayout *placeholders[2]={&o->uniform_layout,&o->bounds_layout};
    for(UINT i=0;i<2;++i)if(!*placeholders[i]){
        VkDescriptorSetLayout layout=VK_NULL_HANDLE;VkResult vk=make(o->device,&info,NULL,&layout);
        if(vk!=VK_SUCCESS)return result(vk);if(!layout)return E_FAIL;*placeholders[i]=layout;
    }
    VkDescriptorSetLayoutBinding *bindings=HeapAlloc(GetProcessHeap(),0,count*sizeof(*bindings));
    if(!bindings)return E_OUTOFMEMORY;
    for(UINT i=0;i<count;++i)bindings[i]=(VkDescriptorSetLayoutBinding){i,VK_DESCRIPTOR_TYPE_SAMPLER,1,stages[i],&o->static_samplers[i]};
    info.bindingCount=count;info.pBindings=bindings;
    VkDescriptorSetLayout layout=VK_NULL_HANDLE;VkResult vk=make(o->device,&info,NULL,&layout);
    HeapFree(GetProcessHeap(),0,bindings);
    if(vk!=VK_SUCCESS)return result(vk);if(!layout)return E_FAIL;o->static_layout=layout;
    VkDescriptorPoolSize size={VK_DESCRIPTOR_TYPE_SAMPLER,count};
    VkDescriptorPoolCreateInfo pool_info={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,.maxSets=1,.poolSizeCount=1,.pPoolSizes=&size};
    VkDescriptorPool storage=VK_NULL_HANDLE;vk=pool(o->device,&pool_info,NULL,&storage);
    if(vk!=VK_SUCCESS)return result(vk);if(!storage)return E_FAIL;o->static_pool=storage;
    VkDescriptorSetAllocateInfo allocation={.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,.descriptorPool=storage,.descriptorSetCount=1,.pSetLayouts=&o->static_layout};
    VkDescriptorSet set=VK_NULL_HANDLE;vk=allocate(o->device,&allocation,&set);
    if(vk!=VK_SUCCESS)return result(vk);if(!set)return E_FAIL;o->static_set=set;return S_OK;
}

static uint64_t texel_window_mask(const QLDX12_DESCRIPTOR_WINDOW *windows){uint64_t mask=0;if(windows)for(UINT i=0;i<64;++i)if(windows[192+i].count)mask|=UINT64_C(1)<<i;return mask;}
/* The 64 plane is either a shadow raw SRV or a typed UAV. Root projection
 * assigns distinct logical slots to SRV and UAV register classes. */
static uint64_t storage_texel_window_mask(const QLDX12_DESCRIPTOR_WINDOW *windows,uint64_t shadow){uint64_t mask=0;if(windows)for(UINT i=0;i<64;++i)if(windows[64+i].count && !(shadow&(UINT64_C(1)<<i)))mask|=UINT64_C(1)<<i;return mask;}
static UINT storage_texel_window_count(const QLDX12_DESCRIPTOR_WINDOW *windows,uint64_t mask){UINT count=0;if(windows)for(UINT i=0;i<64;++i)if(mask&(UINT64_C(1)<<i))count+=windows[64+i].count;return count;}
static uint64_t raw_window_mask(uint64_t storage,const QLDX12_DESCRIPTOR_WINDOW *windows,uint64_t shadow){const uint64_t texels=texel_window_mask(windows)|storage_texel_window_mask(windows,shadow);for(UINT i=0;i<64;++i)if((texels&storage&(UINT64_C(1)<<i)) && !windows[i+((shadow&(UINT64_C(1)<<i))?64:0)].count)storage&=~(UINT64_C(1)<<i);return storage;}
static UINT texel_window_count_mask(const QLDX12_DESCRIPTOR_WINDOW *windows,uint64_t mask){UINT count=0;if(windows)for(UINT i=0;i<64;++i)if(mask&(UINT64_C(1)<<i))count+=windows[192+i].count;return count;}
static UINT texel_window_count(const QLDX12_DESCRIPTOR_WINDOW *windows){return texel_window_count_mask(windows,UINT64_MAX);}
static HRESULT descriptor_layout_create_stages_bank(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uint64_t uniforms,uint64_t images,uint64_t samplers,uint64_t storage,uint64_t vertex,uint64_t pixel,uint64_t compute,uint64_t geometry,uint64_t hull,uint64_t domain,VkShaderStageFlags bounds,const UINT array_counts[64],uint64_t storage_images,uint64_t shadow,const VkShaderStageFlags (*classes)[64],const QLDX12_DESCRIPTOR_WINDOW windows[256],const uint64_t counter_stages[6],UINT static_count,const VkSampler *static_samplers,const VkShaderStageFlags *static_stages,const uint64_t *static_metadata,uintptr_t *output)
{
    uint64_t counters=0;for(UINT stage=0;stage<6;++stage)if(counter_stages)counters|=counter_stages[stage];
    const uint64_t texels=texel_window_mask(windows),uav_texels=storage_texel_window_mask(windows,shadow);storage=raw_window_mask(storage,windows,shadow);
    const uint64_t mask=uniforms|images|samplers|storage|storage_images|texels|uav_texels;
    if((storage_images&(uniforms|images|samplers|storage)) || (storage&(uniforms|samplers)) || (uniforms&images) || ((uniforms|images)&samplers) || (vertex|pixel|compute|geometry|hull|domain)!=mask)return E_INVALIDARG;
    if((shadow&~storage) || ((storage&images)&~shadow))return E_INVALIDARG;
    if(counters&(~storage|images|samplers|storage_images|shadow))return E_INVALIDARG;
    for(UINT i=0;i<64;++i)if((shadow&(UINT64_C(1)<<i)) && (!array_counts || !array_counts[i]))return E_INVALIDARG;
    VkPushConstantRange push={VK_SHADER_STAGE_VERTEX_BIT|VK_SHADER_STAGE_FRAGMENT_BIT|VK_SHADER_STAGE_COMPUTE_BIT|VK_SHADER_STAGE_GEOMETRY_BIT|VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT|VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT,0,words*4};
    if(words>64)return E_INVALIDARG;
    struct layout_owner *owner;
    PFN_vkCreatePipelineLayout create;
    VkPipelineLayoutCreateInfo info = {0};
    VkPipelineLayout layout = VK_NULL_HANDLE;
    VkResult status;

    if (device == VK_NULL_HANDLE || !get || !output) {
        return E_INVALIDARG;
    }
    create = (PFN_vkCreatePipelineLayout)(uintptr_t)get(device, "vkCreatePipelineLayout");
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));
    if (!owner) {
        return E_OUTOFMEMORY;
    }
    owner->destroy = (PFN_vkDestroyPipelineLayout)(uintptr_t)get(device, "vkDestroyPipelineLayout");
    if (!create || !owner->destroy) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_NOINTERFACE;
    }
    owner->device=device;
    if(mask){
        PFN_vkCreateDescriptorSetLayout make=(PFN_vkCreateDescriptorSetLayout)(uintptr_t)get(device,"vkCreateDescriptorSetLayout");
        owner->destroy_uniform_layout=(PFN_vkDestroyDescriptorSetLayout)(uintptr_t)get(device,"vkDestroyDescriptorSetLayout");
        if(!make || !owner->destroy_uniform_layout){HeapFree(GetProcessHeap(),0,owner);return E_NOINTERFACE;}
        VkDescriptorSetLayoutBinding *bindings=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,256*sizeof(*bindings));if(!bindings){HeapFree(GetProcessHeap(),0,owner);return E_OUTOFMEMORY;}UINT count=0;
        for(UINT i=0;i<64;++i)if((mask&~((texels|uav_texels)&~(uniforms|images|samplers|storage|storage_images)))&(UINT64_C(1)<<i)){
            VkDescriptorSetLayoutBinding *binding=&bindings[count++];binding->binding=i+(((shadow&(UINT64_C(1)<<i)) && !(images&(UINT64_C(1)<<i)))?64:0);binding->descriptorType=(images&(UINT64_C(1)<<i))?VK_DESCRIPTOR_TYPE_SAMPLED_IMAGE:(samplers&(UINT64_C(1)<<i))?VK_DESCRIPTOR_TYPE_SAMPLER:(storage_images&(UINT64_C(1)<<i))?VK_DESCRIPTOR_TYPE_STORAGE_IMAGE:(storage&(UINT64_C(1)<<i))?VK_DESCRIPTOR_TYPE_STORAGE_BUFFER:VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER;const UINT logical_count=array_counts && array_counts[i]?array_counts[i]:1;binding->descriptorCount=ql_dx12_window_count(windows,binding->binding,logical_count);owner->array_counts[i]=logical_count;owner->uniform_bindings+=logical_count;
            if(vertex&(UINT64_C(1)<<i))binding->stageFlags|=VK_SHADER_STAGE_VERTEX_BIT;
            if(pixel&(UINT64_C(1)<<i))binding->stageFlags|=VK_SHADER_STAGE_FRAGMENT_BIT;
            if(compute&(UINT64_C(1)<<i))binding->stageFlags|=VK_SHADER_STAGE_COMPUTE_BIT;
            if(geometry&(UINT64_C(1)<<i))binding->stageFlags|=VK_SHADER_STAGE_GEOMETRY_BIT;
            if(hull&(UINT64_C(1)<<i))binding->stageFlags|=VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT;
            if(domain&(UINT64_C(1)<<i))binding->stageFlags|=VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT;
            if(classes){
                if(images&(UINT64_C(1)<<i))binding->stageFlags=classes[0][i];
                else if(storage&(UINT64_C(1)<<i))binding->stageFlags=classes[1][i];
            }
            if(shadow&images&(UINT64_C(1)<<i)){
                VkDescriptorSetLayoutBinding *buffer=&bindings[count++];*buffer=*binding;
                buffer->binding=i+64;buffer->descriptorType=VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;buffer->descriptorCount=ql_dx12_window_count(windows,i+64,logical_count);
                if(classes)buffer->stageFlags=classes[1][i];
                owner->uniform_bindings+=logical_count;
            }
        }
        for(UINT i=0;i<64;++i)if(texels&(UINT64_C(1)<<i)){
            VkDescriptorSetLayoutBinding *binding=&bindings[count++];binding->binding=192+i;binding->descriptorType=VK_DESCRIPTOR_TYPE_UNIFORM_TEXEL_BUFFER;binding->descriptorCount=windows[192+i].count;
            const VkShaderStageFlags bits[6]={VK_SHADER_STAGE_VERTEX_BIT,VK_SHADER_STAGE_FRAGMENT_BIT,VK_SHADER_STAGE_COMPUTE_BIT,VK_SHADER_STAGE_GEOMETRY_BIT,VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
            const uint64_t stages[6]={vertex,pixel,compute,geometry,hull,domain};for(UINT stage=0;stage<6;++stage)if(stages[stage]&(UINT64_C(1)<<i))binding->stageFlags|=bits[stage];
            const UINT logical_count=array_counts&&array_counts[i]?array_counts[i]:1;owner->array_counts[i]=logical_count;owner->uniform_bindings+=logical_count;
        }
        for(UINT i=0;i<64;++i)if(uav_texels&(UINT64_C(1)<<i)){
            VkDescriptorSetLayoutBinding *binding=&bindings[count++];binding->binding=64+i;binding->descriptorType=VK_DESCRIPTOR_TYPE_STORAGE_TEXEL_BUFFER;binding->descriptorCount=windows[64+i].count;
            const VkShaderStageFlags bits[6]={VK_SHADER_STAGE_VERTEX_BIT,VK_SHADER_STAGE_FRAGMENT_BIT,VK_SHADER_STAGE_COMPUTE_BIT,VK_SHADER_STAGE_GEOMETRY_BIT,VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
            const uint64_t stages[6]={vertex,pixel,compute,geometry,hull,domain};for(UINT stage=0;stage<6;++stage)if(stages[stage]&(UINT64_C(1)<<i))binding->stageFlags|=bits[stage];
            const UINT logical_count=array_counts&&array_counts[i]?array_counts[i]:1;owner->array_counts[i]=logical_count;owner->uniform_bindings+=logical_count;
        }
        for(UINT i=0;i<64;++i)if(counters&(UINT64_C(1)<<i)){
            const VkShaderStageFlags stage_bits[6]={VK_SHADER_STAGE_VERTEX_BIT,VK_SHADER_STAGE_FRAGMENT_BIT,VK_SHADER_STAGE_COMPUTE_BIT,VK_SHADER_STAGE_GEOMETRY_BIT,VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
            VkDescriptorSetLayoutBinding *binding=&bindings[count++];binding->binding=128+i;binding->descriptorType=VK_DESCRIPTOR_TYPE_STORAGE_BUFFER;binding->descriptorCount=array_counts&&array_counts[i]?array_counts[i]:1;
            for(UINT stage=0;stage<6;++stage)if(counter_stages[stage]&(UINT64_C(1)<<i))binding->stageFlags|=stage_bits[stage];
            owner->uniform_bindings+=binding->descriptorCount;
        }
        owner->counters=counters;
        VkDescriptorSetLayoutCreateInfo set_info={0};set_info.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO;set_info.bindingCount=count;set_info.pBindings=bindings;
        VkDescriptorSetLayout set=VK_NULL_HANDLE;status=make(device,&set_info,NULL,&set);HeapFree(GetProcessHeap(),0,bindings);
        if(status!=VK_SUCCESS){HeapFree(GetProcessHeap(),0,owner);return result(status);}
        if(set==VK_NULL_HANDLE){HeapFree(GetProcessHeap(),0,owner);return E_FAIL;}
        owner->uniform_layout=set;info.setLayoutCount=1;info.pSetLayouts=&owner->uniform_layout;
    }
    VkDescriptorSetLayout set_layouts[2]={owner->uniform_layout,0};
    if(bounds){
        PFN_vkCreateDescriptorSetLayout make=(PFN_vkCreateDescriptorSetLayout)(uintptr_t)get(device,"vkCreateDescriptorSetLayout");
        VkDescriptorSetLayoutBinding binding={0,VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,1,bounds,NULL};
        VkDescriptorSetLayoutCreateInfo set_info={0};set_info.sType=VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO;set_info.bindingCount=1;set_info.pBindings=&binding;
        status=make(device,&set_info,NULL,&owner->bounds_layout);
        if(status!=VK_SUCCESS || !owner->bounds_layout){owner->destroy_uniform_layout(device,owner->uniform_layout,NULL);HeapFree(GetProcessHeap(),0,owner);return status!=VK_SUCCESS?result(status):E_FAIL;}
        set_layouts[1]=owner->bounds_layout;info.setLayoutCount=2;info.pSetLayouts=set_layouts;
    }
    VkDescriptorSetLayout bank_layouts[3];
    if(static_count){
        HRESULT bank=create_static_bank(owner,get,static_count,static_samplers,static_stages,static_metadata);
        if(FAILED(bank)){ql_dx12_vk_layout_destroy((uintptr_t)owner);return bank;}
        bank_layouts[0]=owner->uniform_layout;bank_layouts[1]=owner->bounds_layout;bank_layouts[2]=owner->static_layout;
        info.setLayoutCount=3;info.pSetLayouts=bank_layouts;
    }
    info.sType = VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO;
    info.pushConstantRangeCount=words?1:0;info.pPushConstantRanges=words?&push:NULL;
    status = create(device, &info, NULL, &layout);
    /* Failure outputs are undefined; status establishes ownership first. */
    if (status != VK_SUCCESS) {
        ql_dx12_vk_layout_destroy((uintptr_t)owner);
        return result(status);
    }
    if (layout == VK_NULL_HANDLE) {
        ql_dx12_vk_layout_destroy((uintptr_t)owner);
        return E_FAIL;
    }
    owner->device = device;
    owner->layout = layout;
    owner->words=words;
    owner->uniform_mask=uniforms;owner->sampled_images=images;owner->samplers=samplers;owner->storage_srvs=storage;owner->storage_images=storage_images;
    owner->uniform_stages[0]=vertex&uniforms;owner->uniform_stages[1]=pixel&uniforms;owner->uniform_stages[2]=compute&uniforms;owner->uniform_stages[3]=geometry&uniforms;owner->uniform_stages[4]=hull&uniforms;owner->uniform_stages[5]=domain&uniforms;
    owner->texel_srvs=texels;owner->texel_uavs=uav_texels;owner->shadow_srvs=shadow;if(windows)CopyMemory(owner->windows,windows,sizeof(owner->windows));
    *output = (uintptr_t)owner;
    return S_OK;
}

static HRESULT descriptor_layout_create_stages(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uint64_t uniforms,uint64_t images,uint64_t samplers,uint64_t storage,uint64_t vertex,uint64_t pixel,uint64_t compute,uint64_t geometry,uint64_t hull,uint64_t domain,VkShaderStageFlags bounds,const UINT array_counts[64],uint64_t storage_images,uint64_t shadow,const VkShaderStageFlags (*classes)[64],const QLDX12_DESCRIPTOR_WINDOW windows[256],const uint64_t counter_stages[6],uintptr_t *output)
{return descriptor_layout_create_stages_bank(device,get,words,uniforms,images,samplers,storage,vertex,pixel,compute,geometry,hull,domain,bounds,array_counts,storage_images,shadow,classes,windows,counter_stages,0,NULL,NULL,NULL,output);}

static HRESULT descriptor_layout_create(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uint64_t uniforms,uint64_t images,uint64_t samplers,uint64_t storage,uint64_t vertex,uint64_t pixel,uint64_t compute,uint64_t geometry,VkShaderStageFlags bounds,uintptr_t *output)
{return descriptor_layout_create_stages(device,get,words,uniforms,images,samplers,storage,vertex,pixel,compute,geometry,0,0,bounds,NULL,0,0,NULL,NULL,NULL,output);}

HRESULT ql_dx12_vk_root_descriptor_layout_create(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uint64_t mask,uint64_t vertex,uint64_t pixel,uint64_t compute,uintptr_t *output)
{return descriptor_layout_create(device,get,words,mask,0,0,0,vertex,pixel,compute,0,FALSE,output);}

HRESULT ql_dx12_vk_root_descriptor_layout_create_geometry(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uint64_t mask,uint64_t vertex,uint64_t pixel,uint64_t compute,uint64_t geometry,uintptr_t *output)
{return descriptor_layout_create(device,get,words,mask,0,0,0,vertex,pixel,compute,geometry,FALSE,output);}

static UINT binding_count(uint64_t mask){UINT n=0;while(mask){mask&=mask-1;n++;}return n;}
/* The pipeline owns this specialized set layout. Its root lease retains the
 * original push constants and null-buffer backing until pipeline destruction. */
HRESULT ql_dx12_vk_layout_add_storage(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
    const VkPhysicalDeviceLimits *limits,const uint64_t vs[4],const uint64_t ps[4],uintptr_t *output)
{
    const struct layout_owner *source=(const void*)root;
    if(!source || source->device!=device || !get || !limits || !vs || !ps || !output)return E_INVALIDARG;
    const uint64_t images=vs[0]|ps[0],samplers=vs[1]|ps[1],uniforms=source->uniform_mask|vs[2]|ps[2],storage=vs[3]|ps[3];
    const uint64_t uniform_stages[2]={source->uniform_stages[0]|vs[2],source->uniform_stages[1]|ps[2]};
    if((storage&(images|samplers|uniforms)) || (images&samplers) || ((images|samplers)&uniforms))return E_INVALIDARG;
    if(!limits->maxBoundDescriptorSets || binding_count(images)>limits->maxDescriptorSetSampledImages || binding_count(samplers)>limits->maxDescriptorSetSamplers || binding_count(uniforms)>limits->maxDescriptorSetUniformBuffers || binding_count(storage)>limits->maxDescriptorSetStorageBuffers)return E_NOINTERFACE;
    for(UINT stage=0;stage<2;++stage){const uint64_t *usage=stage?ps:vs;
        if(binding_count(usage[0])>limits->maxPerStageDescriptorSampledImages || binding_count(usage[1])>limits->maxPerStageDescriptorSamplers || binding_count(uniform_stages[stage])>limits->maxPerStageDescriptorUniformBuffers || binding_count(usage[3])>limits->maxPerStageDescriptorStorageBuffers || binding_count(usage[0]|uniform_stages[stage]|usage[3])>limits->maxPerStageResources)return E_NOINTERFACE;
    }
    uintptr_t owner=0;HRESULT status=descriptor_layout_create(device,get,source->words,uniforms,images,samplers,storage,
        uniform_stages[0]|vs[0]|vs[1]|vs[3],uniform_stages[1]|ps[0]|ps[1]|ps[3],source->uniform_stages[2],source->uniform_stages[3],FALSE,&owner);
    if(FAILED(status))return status;
    ((struct layout_owner*)owner)->null_cbv=source->null_cbv;
    *output=owner;return S_OK;
}

HRESULT ql_dx12_vk_layout_add_resources(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
    const VkPhysicalDeviceLimits *limits,const uint64_t vs[3],const uint64_t ps[3],uintptr_t *output)
{
    if(!vs || !ps)return E_INVALIDARG;
    const uint64_t vertex[4]={vs[0],vs[1],vs[2],0},pixel[4]={ps[0],ps[1],ps[2],0};
    return ql_dx12_vk_layout_add_storage(root,device,get,limits,vertex,pixel,output);
}

HRESULT ql_dx12_vk_layout_add_sampling(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
    const VkPhysicalDeviceLimits *limits,const uint64_t vs[2],const uint64_t ps[2],uintptr_t *output)
{
    if(!vs || !ps)return E_INVALIDARG;
    const uint64_t vertex[3]={vs[0],vs[1],0},pixel[3]={ps[0],ps[1],0};
    return ql_dx12_vk_layout_add_resources(root,device,get,limits,vertex,pixel,output);
}

static const UINT *shader_definition(const UINT *words,SIZE_T count,UINT id,UINT opcode,UINT result){
 for(SIZE_T at=5;at<count;){UINT n=words[at]>>16;if(!n || n>count-at)return NULL;if((words[at]&65535)==opcode && n>result && words[at+result]==id)return words+at;at+=n;}return NULL;
}
static BOOL shader_array_counts(const UINT *words,SIZE_T count,UINT counts[64],uint64_t *shadow,uint64_t *counters,uint64_t *texels,uint64_t *uav_texels){
 UINT counter_counts[64]={0};
 for(SIZE_T at=5;at<count;){UINT n=words[at]>>16,op=words[at]&65535;if(!n||n>count-at)return FALSE;
  if(op==59 && n>=4){UINT binding=UINT_MAX,set=UINT_MAX;for(SIZE_T d=5;d<count;){UINT dn=words[d]>>16;if(!dn||dn>count-d)return FALSE;if(dn==4 && (words[d]&65535)==71 && words[d+1]==words[at+2]){if(words[d+2]==33)binding=words[d+3];if(words[d+2]==34)set=words[d+3];}d+=dn;}
   if(set==2){
    const UINT *ptr=shader_definition(words,count,words[at+1],32,1);
    if(binding>=QLDX12_STATIC_SAMPLER_BANK_CAPACITY || words[at+3]!=0 || !ptr || ptr[0]>>16!=4 || ptr[2]!=0)return FALSE;
    const UINT *sampler=shader_definition(words,count,ptr[3],26,1);if(!sampler || sampler[0]>>16!=2)return FALSE;
    at+=n;continue;
   }
   if(binding!=UINT_MAX){if(binding>=256)return FALSE;
    if(binding>=192){
        const UINT logical=binding-192;const UINT *ptr=shader_definition(words,count,words[at+1],32,1);if(set!=0 || words[at+3]!=0 || !ptr || ptr[0]>>16!=4 || ptr[2]!=0)return FALSE;
        UINT type=ptr[3],elements=1;const UINT *array=shader_definition(words,count,type,28,1);if(array){if(array[0]>>16!=4)return FALSE;const UINT *length=shader_definition(words,count,array[3],43,2);if(!length || length[0]>>16!=4 || !length[3] || length[3]>128)return FALSE;elements=length[3];type=array[2];}
        const UINT *image=shader_definition(words,count,type,25,1);if(!image || image[0]>>16!=9 || image[3]!=5 || image[4] || image[5] || image[6] || image[7]!=1 || image[8])return FALSE;
        if(elements>counts[logical])counts[logical]=elements;*texels|=UINT64_C(1)<<logical;at+=n;continue;
    }
    if(binding>=64 && binding<128 && words[at+3]==0){
        const UINT logical=binding-64;const UINT *ptr=shader_definition(words,count,words[at+1],32,1);if(set!=0 || !ptr || ptr[0]>>16!=4 || ptr[2]!=0)return FALSE;
        UINT type=ptr[3],elements=1;const UINT *array=shader_definition(words,count,type,28,1);if(array){if(array[0]>>16!=4)return FALSE;const UINT *length=shader_definition(words,count,array[3],43,2);if(!length || length[0]>>16!=4 || !length[3] || length[3]>128)return FALSE;elements=length[3];type=array[2];}
        const UINT *image=shader_definition(words,count,type,25,1);if(!image || image[0]>>16!=9 || image[3]!=5 || image[4] || image[5] || image[6] || image[7]!=2 || (image[8]!=0 && image[8]!=24 && image[8]!=33))return FALSE;
        if(elements>counts[logical])counts[logical]=elements;*uav_texels|=UINT64_C(1)<<logical;at+=n;continue;
    }
    if(binding>=128){
        const UINT *ptr=shader_definition(words,count,words[at+1],32,1);if(set!=0 || words[at+3]!=2 || !ptr || ptr[0]>>16!=4 || ptr[2]!=2)return FALSE;
        UINT block_id=ptr[3];counter_counts[binding-128]=1;const UINT *descriptors=shader_definition(words,count,block_id,28,1);
        if(descriptors){if(descriptors[0]>>16!=4)return FALSE;const UINT *length=shader_definition(words,count,descriptors[3],43,2);if(!length || length[0]>>16!=4 || !length[3] || length[3]>128)return FALSE;const UINT *integer=shader_definition(words,count,length[1],21,1);if(!integer || integer[0]>>16!=4 || integer[2]!=32 || integer[3])return FALSE;counter_counts[binding-128]=length[3];block_id=descriptors[2];}
        const UINT *block=shader_definition(words,count,block_id,30,1);if(!block || block[0]>>16!=3)return FALSE;
        const UINT *array=shader_definition(words,count,block[2],29,1);if(!array || array[0]>>16!=3)return FALSE;
        const UINT *scalar=shader_definition(words,count,array[2],21,1);if(!scalar || scalar[0]>>16!=4 || scalar[2]!=32 || scalar[3])return FALSE;
        BOOL stride=FALSE,offset=FALSE,buffer_block=FALSE;
        for(SIZE_T d=5;d<count;){const UINT dn=words[d]>>16,operation=words[d]&65535;
            if(operation==71 && dn==4 && words[d+1]==array[1] && words[d+2]==6){if(words[d+3]!=4)return FALSE;stride=TRUE;}
            if(operation==71 && dn==3 && words[d+1]==block[1] && words[d+2]==3)buffer_block=TRUE;
            if(operation==72 && dn==5 && words[d+1]==block[1] && words[d+2]==0 && words[d+3]==35){if(words[d+4]!=0)return FALSE;offset=TRUE;}
            d+=dn;
        }
        if(!stride || !offset || !buffer_block)return FALSE;
        const uint64_t bit=UINT64_C(1)<<(binding-128);if(*counters&bit)return FALSE;*counters|=bit;at+=n;continue;
    }
    const UINT logical=binding%64;const UINT *ptr=shader_definition(words,count,words[at+1],32,1);if(!ptr || ptr[0]>>16!=4)return FALSE;const UINT *array=shader_definition(words,count,ptr[3],28,1);
    if(!array && words[at+3]==0){const UINT *image=shader_definition(words,count,ptr[3],25,1);if(image && image[0]>>16==9 && image[7]==2 && image[3]<=2 && counts[logical]==0)counts[logical]=1;}
    if(array){if(array[0]>>16!=4)return FALSE;const UINT *length=shader_definition(words,count,array[3],43,2);if(!length || length[0]>>16!=4 || !length[3] || length[3]>128)return FALSE;if(length[3]>counts[logical])counts[logical]=length[3];if(binding>=64){if(words[at+3]!=2)return FALSE;*shadow|=UINT64_C(1)<<logical;}}else if(binding>=64)return FALSE;
    else if(words[at+3]==2 && ptr[2]==2){const UINT *block=shader_definition(words,count,ptr[3],30,1);if(block && block[0]>>16==3 && shader_definition(words,count,block[2],29,1) && counts[logical]==0)counts[logical]=1;}
   }
  }at+=n;
 }for(UINT i=0;i<64;++i)if(*counters&(UINT64_C(1)<<i)){if(counter_counts[i]<counts[i])return FALSE;/* Counter arrays retain full logical indices when data banks compact. */counts[i]=counter_counts[i];}return TRUE;
}
/* Low byte: Dim+1, Arrayed0x10, MS0x20; high byte: uint1/sint2/float3. */
/* Track the actual sampler operand of each image operation. Arrays and SSA
 * copies retain the physical binding; comparison state is not guessed from
 * the presence of an unrelated depth image in the same shader. */
static BOOL shader_sampler_modes(const UINT *words,SIZE_T count,uint64_t modes[2],uint64_t *depth_images) {
    if(count<5 || !words[3] || words[3]>0x3fffffu)return FALSE;const UINT bound=words[3];
    uint64_t *origin=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,(SIZE_T)bound*2*sizeof(*origin));if(!origin)return FALSE;uint64_t *images=origin+bound;BOOL valid=TRUE;
    for(SIZE_T at=5;at<count;){UINT n=words[at]>>16,op=words[at]&65535;if(!n || n>count-at){valid=FALSE;break;}if(op==71 && n==4 && words[at+2]==33){
        UINT set=UINT_MAX;for(SIZE_T d=5;d<count;){UINT dn=words[d]>>16;if(!dn||dn>count-d){valid=FALSE;break;}if(dn==4&&(words[d]&65535)==71&&words[d+1]==words[at+1]&&words[d+2]==34)set=words[d+3];d+=dn;}
        if(!valid)break;if(set==0){if(words[at+1]>=bound || words[at+3]>=256){valid=FALSE;break;}if(words[at+3]<64)origin[words[at+1]]=images[words[at+1]]=UINT64_C(1)<<words[at+3];}
    }at+=n;}
    for(SIZE_T at=5;valid && at<count;){UINT n=words[at]>>16,op=words[at]&65535;if(!n || n>count-at){valid=FALSE;break;}
        if((op==61||op==65||op==66||op==83||op==100) && n>=4){if(words[at+2]>=bound || words[at+3]>=bound){valid=FALSE;break;}origin[words[at+2]]=origin[words[at+3]];images[words[at+2]]=images[words[at+3]];}
        else if(op==86 && n==5){if(words[at+2]>=bound || words[at+4]>=bound || words[at+3]>=bound){valid=FALSE;break;}origin[words[at+2]]=origin[words[at+4]];images[words[at+2]]=images[words[at+3]];}
        else if(op==169 && n==6){if(words[at+2]>=bound || words[at+4]>=bound || words[at+5]>=bound){valid=FALSE;break;}origin[words[at+2]]=origin[words[at+4]]|origin[words[at+5]];images[words[at+2]]=images[words[at+4]]|images[words[at+5]];}
        else if(op==245 && n>=5){if(words[at+2]>=bound){valid=FALSE;break;}for(UINT i=3;i<n;i+=2){if(words[at+i]>=bound){valid=FALSE;break;}origin[words[at+2]]|=origin[words[at+i]];images[words[at+2]]|=images[words[at+i]];}}
        if(op==87||op==88||op==89||op==90||op==91||op==92||op==93||op==94||op==96||op==97||op==105){if(n<4 || words[at+3]>=bound){valid=FALSE;break;}const BOOL comparison=op==89||op==90||op==93||op==94||op==97;modes[comparison?0:1]|=origin[words[at+3]];if(comparison)*depth_images|=images[words[at+3]];}
        at+=n;
    }
    HeapFree(GetProcessHeap(),0,origin);return valid;
}
HRESULT ql_dx12_vk_shader_sampler_modes(uintptr_t handle,uint64_t modes[2]){const struct shader_owner *owner=(void*)handle;if(!owner||!modes)return E_INVALIDARG;CopyMemory(modes,owner->sampler_modes,sizeof(owner->sampler_modes));return S_OK;}
static UINT storage_shape_bit(UINT shape){
 const UINT kind=shape>>8,low=shape&255;if(kind<1 || kind>3 || (low!=1 && low!=2 && low!=3 && low!=0x11 && low!=0x12))return 0;
 return 1u<<((kind-1)*6+((low&15)-1)*2+((low&16)!=0));
}
static BOOL shader_image_shapes(const UINT *words,SIZE_T count,uint16_t shapes[64],uint64_t *storage_images,uint16_t storage_formats[64],UINT storage_types[64],uint64_t *shareable_images){
 uint64_t sampled_seen=0;*shareable_images=0;
 for(SIZE_T at=5;at<count;){const UINT n=words[at]>>16,op=words[at]&65535;if(!n||n>count-at)return FALSE;
  if(op==59 && n>=4 && words[at+3]==0){UINT binding=UINT_MAX,set=UINT_MAX;
   for(SIZE_T d=5;d<count;){const UINT dn=words[d]>>16;if(!dn||dn>count-d)return FALSE;if(dn==4&&(words[d]&65535)==71&&words[d+1]==words[at+2]){if(words[d+2]==33)binding=words[d+3];if(words[d+2]==34)set=words[d+3];}d+=dn;}
   if(set==0 && binding!=UINT_MAX){if(binding>=256)return FALSE;if(binding>=64){at+=n;continue;}
    const UINT *ptr=shader_definition(words,count,words[at+1],32,1);if(!ptr||ptr[0]>>16!=4)return FALSE;UINT type=ptr[3];
    const UINT *array=shader_definition(words,count,type,28,1);if(array){if(array[0]>>16!=4)return FALSE;type=array[2];}
    const UINT *image=shader_definition(words,count,type,25,1);
    if(image && image[0]>>16==9 && image[3]<=3 && (image[7]==1 || image[7]==2)){
     const BOOL storage=image[7]==2,seen=(*storage_images&(UINT64_C(1)<<binding))!=0;
     if(image[5]>1 || image[6]>1 || (storage && (image[6]!=0 || image[3]==3)))return FALSE;
     const UINT *scalar=shader_definition(words,count,image[2],22,1);UINT kind=0;
     if(scalar && scalar[0]>>16==3 && scalar[2]==32)kind=3;
     else{scalar=shader_definition(words,count,image[2],21,1);if(scalar && scalar[0]>>16==4 && scalar[2]==32 && scalar[3]<=1)kind=scalar[3]?2:1;}
     if(!kind)return FALSE;
     const UINT shape=(kind<<8)|(image[3]+1)|(image[5]?16:0)|(image[6]?32:0)|(image[4]==1?64:0);
     if(storage){
      const UINT bit=storage_shape_bit(shape);if(!bit)return FALSE;
      const UINT format=image[8]==0?0:image[8]==3?41:image[8]==24?43:image[8]==33?42:UINT_MAX;if(format==UINT_MAX)return FALSE;
      storage_types[binding]|=bit;*storage_images|=UINT64_C(1)<<binding;
      if(!seen){shapes[binding]=(uint16_t)shape;storage_formats[binding]=(uint16_t)format;}
      else{if(shapes[binding]!=shape)shapes[binding]=0;if(storage_formats[binding]!=format)storage_formats[binding]=0;}
     }else{const uint64_t bit=UINT64_C(1)<<binding;if(!(sampled_seen&bit))*shareable_images|=bit;else if((shapes[binding]&~64u)!=(shape&~64u))*shareable_images&=~bit;sampled_seen|=bit;shapes[binding]=(uint16_t)shape;}
    }
   }
  }at+=n;
 }return TRUE;
}
BOOL ql_dx12_vk_shader_storage_shape_matches(uintptr_t handle,UINT binding,uint16_t shape){
 const struct shader_owner *owner=(void*)handle;const UINT bit=storage_shape_bit(shape);
 return owner && binding<64 && bit && (owner->storage_images&(UINT64_C(1)<<binding)) && (owner->storage_shape_types[binding]&bit)!=0;
}
HRESULT ql_dx12_vk_shader_image_shapes(uintptr_t handle,uint16_t shapes[64]){const struct shader_owner *owner=(void*)handle;if(!owner||!shapes)return E_INVALIDARG;CopyMemory(shapes,owner->image_shapes,sizeof(owner->image_shapes));return S_OK;}
HRESULT ql_dx12_vk_shader_shareable_images(uintptr_t handle,uint64_t *mask){const struct shader_owner *owner=(void*)handle;if(!owner||!mask)return E_INVALIDARG;*mask=owner->shareable_images&~owner->storage_images;return S_OK;}
HRESULT ql_dx12_vk_shader_shareable_srvs(uintptr_t handle,uint16_t keys[64]){
 const struct shader_owner *owner=(void*)handle;if(!owner || !keys)return E_INVALIDARG;
 for(UINT i=0;i<64;++i)keys[i]=(owner->shareable_images&~owner->storage_images&(UINT64_C(1)<<i))?owner->image_shapes[i]:0;
 if(!owner->capture_code)return S_OK;
 const UINT *words=owner->capture_code;const SIZE_T count=owner->capture_bytes/4;uint64_t seen=0,conflicts=0;
 for(SIZE_T at=5;at<count;){const UINT n=words[at]>>16,op=words[at]&65535;if(!n || n>count-at)return E_INVALIDARG;
  if(op==59 && n>=4 && words[at+3]==0){UINT binding=UINT_MAX,set=UINT_MAX;
   for(SIZE_T d=5;d<count;){const UINT dn=words[d]>>16;if(!dn || dn>count-d)return E_INVALIDARG;if(dn==4 && (words[d]&65535)==71 && words[d+1]==words[at+2]){if(words[d+2]==33)binding=words[d+3];if(words[d+2]==34)set=words[d+3];}d+=dn;}
   if(set==0 && binding>=192 && binding<256){const UINT logical=binding-192;const uint64_t bit=UINT64_C(1)<<logical;
    if(owner->shadow_srvs&bit){keys[logical]=0;conflicts|=bit;at+=n;continue;}
    const UINT *pointer=shader_definition(words,count,words[at+1],32,1);if(!pointer || pointer[0]>>16!=4)return E_INVALIDARG;
    const UINT *array=shader_definition(words,count,pointer[3],28,1);if(!array || array[0]>>16!=4){at+=n;continue;}
    const UINT *image=shader_definition(words,count,array[2],25,1);if(!image || image[0]>>16!=9 || image[3]!=5 || image[7]!=1){at+=n;continue;}
    const UINT *scalar=shader_definition(words,count,image[2],22,1);UINT kind=0;
    if(scalar && scalar[0]>>16==3 && scalar[2]==32)kind=3;
    else{scalar=shader_definition(words,count,image[2],21,1);if(scalar && scalar[0]>>16==4 && scalar[2]==32 && scalar[3]<=1)kind=scalar[3]?2:1;}
    if(!kind)return E_INVALIDARG;const uint16_t key=(uint16_t)(0x8000u|kind);
    if((seen&bit) && keys[logical]!=key)conflicts|=bit;seen|=bit;keys[logical]=(conflicts&bit)?0:key;
   }
  }at+=n;
 }return S_OK;
}
HRESULT ql_dx12_vk_shader_counter_bindings(uintptr_t handle,uint64_t *mask){const struct shader_owner *owner=(void*)handle;if(!owner||!mask)return E_INVALIDARG;*mask=owner->counters;return S_OK;}
HRESULT ql_dx12_vk_shader_storage_images(uintptr_t handle,VkDevice device,uint64_t *mask){const struct shader_owner *owner=(void*)handle;if(!owner||owner->device!=device||!mask)return E_INVALIDARG;*mask=owner->storage_images;return S_OK;}
HRESULT ql_dx12_vk_layout_storage_image_count(uintptr_t handle,VkDevice device,UINT *count){const struct layout_owner *owner=(void*)handle;if(!owner||owner->device!=device||!count)return E_INVALIDARG;UINT total=0;for(UINT i=0;i<64;++i)if(owner->storage_images&(UINT64_C(1)<<i))total+=ql_dx12_window_count(owner->windows,i,owner->array_counts[i]?owner->array_counts[i]:1);*count=total;return S_OK;}
HRESULT ql_dx12_vk_layout_texel_count(uintptr_t handle,VkDevice device,UINT *count){const struct layout_owner *owner=(void*)handle;if(!owner||owner->device!=device||!count)return E_INVALIDARG;*count=texel_window_count(owner->windows);return S_OK;}
HRESULT ql_dx12_vk_layout_storage_texel_count(uintptr_t handle,VkDevice device,UINT *count){const struct layout_owner *owner=(void*)handle;if(!owner||owner->device!=device||!count)return E_INVALIDARG;*count=storage_texel_window_count(owner->windows,owner->texel_uavs);return S_OK;}
extern HRESULT ql_dx12_native_pack_descriptor_arrays(const UINT*,SIZE_T,uint64_t,const QLDX12_DESCRIPTOR_WINDOW*,UINT*,SIZE_T,SIZE_T*);
HRESULT ql_dx12_vk_shader_set_descriptor_windows(uintptr_t handle,const QLDX12_DESCRIPTOR_WINDOW windows[256]){
    struct shader_owner *owner=(void*)handle;if(!owner || !windows)return E_INVALIDARG;
    QLDX12_DESCRIPTOR_WINDOW *normalized=HeapAlloc(GetProcessHeap(),0,256*sizeof(*normalized));if(!normalized)return E_OUTOFMEMORY;CopyMemory(normalized,windows,256*sizeof(*normalized));HRESULT status=S_OK;
    for(UINT i=0;i<256;++i){QLDX12_DESCRIPTOR_WINDOW *w=&normalized[i];const UINT n=owner->array_counts[i%64];
        if(w->count && !(w->bits[0]|w->bits[1])){if(!n || w->first+w->count>n){status=E_INVALIDARG;break;}ql_dx12_window_add(w,w->first,w->count);}
        if(w->count){if((i>=128 && i<192) || !n || w->count>n || w->first>=n || (n<64 && (w->bits[1] || (w->bits[0]>>n))) || (n==64 && w->bits[1]) || (n>64 && n<128 && (w->bits[1]>>(n-64)))){status=E_INVALIDARG;break;}
            QLDX12_DESCRIPTOR_WINDOW expected=*w;ql_dx12_window_refresh(&expected);if(expected.count!=w->count || expected.first!=w->first){status=E_INVALIDARG;break;}
        }else if(w->first || w->bits[0] || w->bits[1]){status=E_INVALIDARG;break;}
    }
    if(SUCCEEDED(status))CopyMemory(owner->comment->windows,normalized,256*sizeof(*normalized));HeapFree(GetProcessHeap(),0,normalized);return status;
}
HRESULT ql_dx12_vk_shader_descriptor_windows(uintptr_t handle,VkDevice device,uint64_t shadow,QLDX12_DESCRIPTOR_WINDOW output[256]){
    const struct shader_owner *owner=(void*)handle;if(!owner || owner->device!=device || !output)return E_INVALIDARG;
    ZeroMemory(output,256*sizeof(*output));
    for(UINT i=0;i<64;++i)if(owner->array_counts[i]){
        if((owner->comment->sampled_images|owner->storage_images)&(UINT64_C(1)<<i)){QLDX12_DESCRIPTOR_WINDOW w=owner->comment->windows[i];if(!w.count)ql_dx12_window_add(&w,0,owner->array_counts[i]);output[i]=w;}
        if((owner->comment->storage_srvs&~owner->texel_srvs)&(UINT64_C(1)<<i) || ((owner->comment->storage_srvs&owner->texel_srvs)&(UINT64_C(1)<<i) && (owner->comment->windows[i+((owner->shadow_srvs&(UINT64_C(1)<<i))?64:0)].count))){const UINT original=i+((owner->shadow_srvs&(UINT64_C(1)<<i))?64:0),target=i+((shadow&(UINT64_C(1)<<i))?64:0);QLDX12_DESCRIPTOR_WINDOW w=owner->comment->windows[original];if(!w.count)ql_dx12_window_add(&w,0,owner->array_counts[i]);output[target]=w;}
    }
    for(UINT i=0;i<64;++i)if(owner->comment->storage_uavs&(UINT64_C(1)<<i)){
        if(!(owner->texel_uavs&(UINT64_C(1)<<i)) || owner->comment->windows[i].count){QLDX12_DESCRIPTOR_WINDOW w=owner->comment->windows[i];if(!w.count)ql_dx12_window_add(&w,0,owner->array_counts[i]?owner->array_counts[i]:1);output[i]=w;}
        if(owner->texel_uavs&(UINT64_C(1)<<i)){QLDX12_DESCRIPTOR_WINDOW w=owner->comment->windows[64+i];if(!w.count)ql_dx12_window_add(&w,0,owner->array_counts[i]?owner->array_counts[i]:1);output[64+i]=w;}
    }
    for(UINT i=0;i<64;++i)if(owner->texel_srvs&(UINT64_C(1)<<i)){QLDX12_DESCRIPTOR_WINDOW w=owner->comment->windows[192+i];if(!w.count)ql_dx12_window_add(&w,0,owner->array_counts[i]?owner->array_counts[i]:1);output[192+i]=w;}
    return S_OK;
}
HRESULT ql_dx12_vk_shader_with_descriptor_windows(uintptr_t handle,VkDevice device,PFN_vkGetDeviceProcAddr get,uint64_t shadow,const QLDX12_DESCRIPTOR_WINDOW windows[256],uintptr_t *output){
    const struct shader_owner *source=(void*)handle;if(!source || source->device!=device || !get || !output)return E_INVALIDARG;
    BOOL changed=(shadow&source->comment->storage_srvs&~source->shadow_srvs)!=0;
    if(windows)for(UINT i=0;i<256;++i){const UINT logical=i%64;const BOOL used=i>=192?(source->texel_srvs&(UINT64_C(1)<<logical))!=0:i>=128?FALSE:i<64?(((source->comment->sampled_images|source->storage_images)&(UINT64_C(1)<<i)) || ((source->comment->storage_srvs&(UINT64_C(1)<<i)) && !(shadow&(UINT64_C(1)<<i))) || (source->comment->storage_uavs&(UINT64_C(1)<<i))):(((source->comment->storage_srvs&(UINT64_C(1)<<logical)) && (shadow&(UINT64_C(1)<<logical))) || (source->texel_uavs&(UINT64_C(1)<<logical)));
        if(used && windows[i].count && (windows[i].first || windows[i].count!=source->array_counts[logical]))changed=TRUE;}
    if(!changed){ql_dx12_vk_shader_retain(handle);*output=handle;return S_OK;}
    if(!source->capture_code)return E_NOINTERFACE;
    const SIZE_T capacity=source->capture_bytes>(QL_SHADER_MAX_OUTPUT-65536)/8?QL_SHADER_MAX_OUTPUT:source->capture_bytes*8+65536;
    const SIZE_T bounded=capacity>QL_SHADER_MAX_OUTPUT?QL_SHADER_MAX_OUTPUT:capacity;
    UINT *words=HeapAlloc(GetProcessHeap(),0,bounded);if(!words)return E_OUTOFMEMORY;
    QLDX12_DESCRIPTOR_WINDOW *empty=windows?NULL:HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,256*sizeof(*empty));if(!windows && !empty){HeapFree(GetProcessHeap(),0,words);return E_OUTOFMEMORY;}SIZE_T bytes=0;HRESULT status=ql_dx12_native_pack_descriptor_arrays(source->capture_code,source->capture_bytes,shadow,windows?windows:empty,words,bounded,&bytes);if(empty)HeapFree(GetProcessHeap(),0,empty);
    uintptr_t owner=0;if(SUCCEEDED(status))status=ql_dx12_vk_shader_create(device,get,words,bytes,&owner);HeapFree(GetProcessHeap(),0,words);if(FAILED(status))return status;
    struct shader_owner *target=(void*)owner;target->comment->sampled_images=source->comment->sampled_images;target->comment->samplers=source->comment->samplers;target->comment->root_uniforms=source->comment->root_uniforms;target->comment->storage_srvs=source->comment->storage_srvs;target->comment->storage_uavs=source->comment->storage_uavs;target->comment->buffer_bounds=source->comment->buffer_bounds;target->comment->rasterizer_discard=source->comment->rasterizer_discard;
    *output=owner;return S_OK;
}
HRESULT ql_dx12_vk_shader_with_buffer_namespaces(uintptr_t handle,VkDevice device,PFN_vkGetDeviceProcAddr get,uint64_t shadow,uintptr_t *output){return ql_dx12_vk_shader_with_descriptor_windows(handle,device,get,shadow,NULL,output);}
extern HRESULT ql_dx12_native_rebind_shader(const UINT*,SIZE_T,const QLDX12_STAGE_BINDING_REMAP*,UINT*,SIZE_T,SIZE_T*);
static uint64_t remap_usage(uint64_t source,const QLDX12_STAGE_BINDING_REMAP *map)
{
    uint64_t result=0;
    for(UINT i=0;i<64;++i)if((source&(UINT64_C(1)<<i)) && map->bindings[i]<64)result|=UINT64_C(1)<<map->bindings[i];
    return result;
}
extern HRESULT ql_dx12_native_rebase_descriptor_arrays(const UINT*,SIZE_T,const QLDX12_STAGE_ARRAY_REMAP*,UINT*,SIZE_T,SIZE_T*);
extern HRESULT ql_dx12_native_rebind_static_shader(const UINT*,SIZE_T,const QLDX12_STAGE_BINDING_REMAP*,const uint64_t*,UINT,UINT*,SIZE_T,SIZE_T*);
HRESULT ql_dx12_vk_shader_for_layout(uintptr_t source_handle,uintptr_t layout_handle,
    UINT stage,VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t *output)
{
    const struct layout_owner *layout=(void*)layout_handle;
    const struct shader_owner *source=(void*)source_handle;
    if(!layout || !source || layout->device!=device || source->device!=device || stage>=5 || !output)return E_INVALIDARG;
    if(!layout->stage_remaps){*output=0;return S_OK;}
    if(!source->capture_code || source->capture_bytes>QL_SHADER_MAX_OUTPUT-1024)return E_NOINTERFACE;
    const QLDX12_STAGE_BINDING_REMAP *map=&layout->remaps[stage];
    const SIZE_T capacity=layout->static_count?(source->capture_bytes>(QL_SHADER_MAX_OUTPUT-1024)/2?QL_SHADER_MAX_OUTPUT:source->capture_bytes*2+1024):source->capture_bytes+1024;
    UINT *words=HeapAlloc(GetProcessHeap(),0,capacity);if(!words)return E_OUTOFMEMORY;
    SIZE_T bytes=0;uintptr_t owner=0;
    HRESULT status=layout->static_count?ql_dx12_native_rebind_static_shader(source->capture_code,source->capture_bytes,map,layout->static_metadata,layout->static_count,words,capacity,&bytes):ql_dx12_native_rebind_shader(source->capture_code,source->capture_bytes,map,words,capacity,&bytes);
    BOOL arrays=FALSE;for(UINT i=0;i<64;++i)if(layout->arrays[stage].counts[i])arrays=TRUE;
    if(SUCCEEDED(status) && arrays){
        const SIZE_T available=bytes>(QL_SHADER_MAX_OUTPUT-65536)/4?QL_SHADER_MAX_OUTPUT:bytes*4+65536;
        UINT *rebased=HeapAlloc(GetProcessHeap(),0,available);if(!rebased)status=E_OUTOFMEMORY;
        else{SIZE_T rebased_bytes=0;status=ql_dx12_native_rebase_descriptor_arrays(words,bytes,&layout->arrays[stage],rebased,available,&rebased_bytes);
            if(SUCCEEDED(status))status=ql_dx12_vk_shader_create(device,get,rebased,rebased_bytes,&owner);HeapFree(GetProcessHeap(),0,rebased);}
    }else if(SUCCEEDED(status))status=ql_dx12_vk_shader_create(device,get,words,bytes,&owner);
    HeapFree(GetProcessHeap(),0,words);if(FAILED(status))return status;
    struct shader_comment *target=((struct shader_owner*)owner)->comment;
    target->sampled_images=remap_usage(source->comment->sampled_images,map);
    target->samplers=remap_usage(source->comment->samplers,map);
    target->root_uniforms=remap_usage(source->comment->root_uniforms,map);
    target->storage_srvs=remap_usage(source->comment->storage_srvs,map);
    target->storage_uavs=remap_usage(source->comment->storage_uavs,map);
    target->buffer_bounds=remap_usage(source->comment->buffer_bounds,map);
    target->rasterizer_discard=source->comment->rasterizer_discard;
    for(UINT i=0;i<256;++i)if(map->bindings[i%64]<64){
        const UINT binding=map->bindings[i%64],first=layout->arrays[stage].first[binding];QLDX12_DESCRIPTOR_WINDOW *window=&target->windows[binding+(i/64)*64];
        if(layout->arrays[stage].counts[binding]){
            const QLDX12_DESCRIPTOR_WINDOW *old=&source->comment->windows[i];
            for(UINT element=0;element<128;++element)if(ql_dx12_window_has(old,element))ql_dx12_window_add(window,first+element,1);
        }else *window=source->comment->windows[i];
    }
    *output=owner;return S_OK;
}
extern HRESULT ql_dx12_native_stage_output_types(const UINT*,SIZE_T,const UINT*,SIZE_T,UINT*);
extern HRESULT ql_dx12_native_retype_stage_outputs(const UINT*,SIZE_T,const UINT*,UINT*,SIZE_T,SIZE_T*);
/* This temporary module belongs only to one pipeline construction. Original
 * shader code/comments remain the cache source; reconstruction relinks it. */
HRESULT ql_dx12_vk_shader_link_outputs(uintptr_t producer,uintptr_t consumer,
    VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t *output)
{
    const struct shader_owner *source=(void*)producer,*next=(void*)consumer;
    if(!source || !next || !output || source->device!=device || next->device!=device || !get)return E_INVALIDARG;
    if(!source->capture_code || !next->capture_code)return E_NOINTERFACE;
    UINT kinds[32]={0};HRESULT status=ql_dx12_native_stage_output_types(source->capture_code,source->capture_bytes,next->capture_code,next->capture_bytes,kinds);
    if(status==S_FALSE){*output=0;return S_OK;}if(FAILED(status))return status;
    const SIZE_T capacity=source->capture_bytes>(QL_SHADER_MAX_OUTPUT-65536)/8?QL_SHADER_MAX_OUTPUT:source->capture_bytes*8+65536;UINT *words=HeapAlloc(GetProcessHeap(),0,capacity);if(!words)return E_OUTOFMEMORY;
    SIZE_T bytes=0;uintptr_t owner=0;status=ql_dx12_native_retype_stage_outputs(source->capture_code,source->capture_bytes,kinds,words,capacity,&bytes);
    if(SUCCEEDED(status))status=ql_dx12_vk_shader_create(device,get,words,bytes,&owner);HeapFree(GetProcessHeap(),0,words);if(FAILED(status))return status;
    struct shader_comment *target=((struct shader_owner*)owner)->comment;
    target->sampled_images=source->comment->sampled_images;target->samplers=source->comment->samplers;target->root_uniforms=source->comment->root_uniforms;
    target->storage_srvs=source->comment->storage_srvs;target->storage_uavs=source->comment->storage_uavs;target->buffer_bounds=source->comment->buffer_bounds;target->rasterizer_discard=source->comment->rasterizer_discard;
    CopyMemory(target->windows,source->comment->windows,sizeof(target->windows));*output=owner;return S_OK;
}
extern HRESULT ql_dx12_native_stage_input_widths(const UINT*,SIZE_T,const UINT*,SIZE_T,UINT*);
extern HRESULT ql_dx12_native_resize_stage_inputs(const UINT*,SIZE_T,const UINT*,UINT*,SIZE_T,SIZE_T*);
HRESULT ql_dx12_vk_shader_link_inputs(uintptr_t producer,uintptr_t consumer,
    VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t *output)
{
    const struct shader_owner *previous=(void*)producer,*source=(void*)consumer;
    if(!source || !previous || !output || source->device!=device || previous->device!=device || !get)return E_INVALIDARG;
    if(!source->capture_code || !previous->capture_code)return E_NOINTERFACE;
    UINT kinds[32]={0};HRESULT status=ql_dx12_native_stage_input_widths(previous->capture_code,previous->capture_bytes,source->capture_code,source->capture_bytes,kinds);
    if(status==S_FALSE){*output=0;return S_OK;}if(FAILED(status))return status;
    const SIZE_T capacity=source->capture_bytes>(QL_SHADER_MAX_OUTPUT-65536)/8?QL_SHADER_MAX_OUTPUT:source->capture_bytes*8+65536;UINT *words=HeapAlloc(GetProcessHeap(),0,capacity);if(!words)return E_OUTOFMEMORY;
    SIZE_T bytes=0;uintptr_t owner=0;status=ql_dx12_native_resize_stage_inputs(source->capture_code,source->capture_bytes,kinds,words,capacity,&bytes);
    if(SUCCEEDED(status))status=ql_dx12_vk_shader_create(device,get,words,bytes,&owner);HeapFree(GetProcessHeap(),0,words);if(FAILED(status))return status;
    struct shader_comment *target=((struct shader_owner*)owner)->comment;
    target->sampled_images=source->comment->sampled_images;target->samplers=source->comment->samplers;target->root_uniforms=source->comment->root_uniforms;
    target->storage_srvs=source->comment->storage_srvs;target->storage_uavs=source->comment->storage_uavs;target->buffer_bounds=source->comment->buffer_bounds;target->rasterizer_discard=source->comment->rasterizer_discard;
    CopyMemory(target->windows,source->comment->windows,sizeof(target->windows));*output=owner;return S_OK;
}
HRESULT ql_dx12_vk_shader_buffer_namespaces(uintptr_t handle,VkDevice device,uint64_t *shadow){const struct shader_owner *owner=(void*)handle;if(!owner||owner->device!=device||!shadow)return E_INVALIDARG;*shadow=owner->shadow_srvs&owner->comment->storage_srvs;return S_OK;}
HRESULT ql_dx12_vk_shader_descriptor_arrays(uintptr_t handle,VkDevice device,UINT counts[64]){const struct shader_owner *owner=(void*)handle;if(!owner||owner->device!=device||!counts)return E_INVALIDARG;CopyMemory(counts,owner->array_counts,sizeof(owner->array_counts));return S_OK;}
HRESULT ql_dx12_vk_shader_create(VkDevice device, PFN_vkGetDeviceProcAddr get,
    const uint32_t *words, SIZE_T bytes, uintptr_t *output)
{
    struct shader_owner *owner;
    PFN_vkCreateShaderModule create;
    VkShaderModuleCreateInfo info = {0};
    VkShaderModule module = VK_NULL_HANDLE;
    VkResult status;

    if (device == VK_NULL_HANDLE || !get || !words || !output || !bytes ||
        bytes % sizeof(*words) != 0 || (uintptr_t)words % _Alignof(uint32_t) != 0) {
        return E_INVALIDARG;
    }
    create = (PFN_vkCreateShaderModule)(uintptr_t)get(device, "vkCreateShaderModule");
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));
    if (!owner) {
        return E_OUTOFMEMORY;
    }
    atomic_init(&owner->references,1);
    owner->destroy = (PFN_vkDestroyShaderModule)(uintptr_t)get(device, "vkDestroyShaderModule");
    if (!create || !owner->destroy) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_NOINTERFACE;
    }
    info.sType = VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO;
    info.codeSize = bytes;
    info.pCode = words;
    status = create(device, &info, NULL, &module);
    if (status != VK_SUCCESS) {
        HeapFree(GetProcessHeap(), 0, owner);
        return result(status);
    }
    if (module == VK_NULL_HANDLE) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_FAIL;
    }
    owner->device = device;
    owner->module = module;
    owner->alpha_guard=ql_dx12_native_alpha_guarded_spirv(words,bytes)!=0;
    owner->point_size_one=ql_dx12_native_point_size_one_spirv(words,bytes)!=0;
    owner->ordinary_budget=ql_dx12_native_shader_output_budget(words,bytes,0);
    owner->patch_budget=ql_dx12_native_tessellation_patch_budget(words,bytes);
    owner->input_budget=ql_dx12_native_shader_input_budget(words,bytes);owner->geometry_invocations=1;
    for(SIZE_T at=5;at<bytes/4;){UINT n=words[at]>>16,op=words[at]&65535;if(!n || n>bytes/4-at)break;
        if(op==71 && n==4 && words[at+2]==1 && words[at+3]==QL_SHADER_RASTERIZER_SAMPLE_COUNT_SPEC_ID)owner->raster_sample_query=TRUE;
        if(op==71 && n==4 && words[at+2]==11 && words[at+3]==22){const UINT *variable=shader_definition(words,bytes/4,words[at+1],59,2);if(variable && variable[0]>>16>=4 && variable[3]==3)owner->output_depth=TRUE;}
        if(op==71 && ((n==3 && words[at+2]==17) || (n==4 && words[at+2]==11 && (words[at+3]==18 || words[at+3]==19)))){
            const UINT *variable=shader_definition(words,bytes/4,words[at+1],59,2);
            if(variable && variable[0]>>16>=4 && variable[3]==1)owner->sample_frequency=TRUE;
        }
        if(op==71 && n==4 && words[at+2]==11 && words[at+3]==20){const UINT *variable=shader_definition(words,bytes/4,words[at+1],59,2);if(variable && variable[0]>>16>=4 && variable[3]==3)owner->output_coverage=TRUE;}
        if(op==71 && n==4 && words[at+2]==36 && words[at+3]<4)owner->stream_output_mask|=1u<<words[at+3];
        if(op==15 && n>=4){owner->execution_model=words[at+1];if(words[at+1]==3)owner->geometry=TRUE;}
        if(op==16 && n>=3){UINT mode=words[at+2];
            if(mode==10)owner->point_output=TRUE;
            if(mode==26 && n==4)owner->geometry_vertices=words[at+3];
            if(mode==0 && n==4)owner->geometry_invocations=words[at+3];
            if(mode>=19 && mode<=25)owner->geometry_input=mode;
            if(mode>=27 && mode<=29)owner->geometry_output=mode;
        }
        at+=n;
    }
    uint64_t comparison_images=0;
    if(!shader_array_counts(words,bytes/4,owner->array_counts,&owner->shadow_srvs,&owner->counters,&owner->texel_srvs,&owner->texel_uavs)||!shader_image_shapes(words,bytes/4,owner->image_shapes,&owner->storage_images,owner->storage_image_formats,owner->storage_shape_types,&owner->shareable_images)||!shader_sampler_modes(words,bytes/4,owner->sampler_modes,&comparison_images)){owner->destroy(device,module,NULL);HeapFree(GetProcessHeap(),0,owner);return E_NOINTERFACE;}
    owner->comment=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*owner->comment)+bytes);
    if(!owner->comment){owner->destroy(device,module,NULL);HeapFree(GetProcessHeap(),0,owner);return E_OUTOFMEMORY;}
    atomic_init(&owner->comment->references,1);owner->comment->bytes=bytes;owner->comment->execution_model=owner->execution_model;
    owner->capture_code=owner->comment->words;owner->capture_bytes=bytes;CopyMemory(owner->capture_code,words,bytes);
    owner->point_budget=ql_dx12_native_shader_output_budget(words,bytes,1);
    for(UINT i=0;i<64;++i)if(comparison_images&(UINT64_C(1)<<i))owner->image_shapes[i]|=64;
    *output = (uintptr_t)owner;
    return S_OK;
}

void ql_dx12_vk_layout_destroy(uintptr_t handle)
{
    struct layout_owner *owner = (void *)handle;

    if (owner) {
        if(owner->layout)owner->destroy(owner->device, owner->layout, NULL);
        if(owner->static_pool)owner->destroy_static_pool(owner->device,owner->static_pool,NULL);
        if(owner->static_layout)owner->destroy_uniform_layout(owner->device,owner->static_layout,NULL);
        if(owner->bounds_layout)owner->destroy_uniform_layout(owner->device,owner->bounds_layout,NULL);
        if(owner->uniform_layout)owner->destroy_uniform_layout(owner->device,owner->uniform_layout,NULL);
        if(owner->destroy_cbv)owner->destroy_cbv(owner->null_cbv);
        HeapFree(GetProcessHeap(), 0, owner);
    }
}

void ql_dx12_vk_shader_destroy(uintptr_t handle)
{
    struct shader_owner *owner = (void *)handle;

    if (owner && atomic_fetch_sub_explicit(&owner->references,1,memory_order_acq_rel)==1) {
        owner->destroy(owner->device, owner->module, NULL);
        ql_dx12_shader_comment_release((uintptr_t)owner->comment);
        HeapFree(GetProcessHeap(), 0, owner);
    }
}

HRESULT ql_dx12_vk_layout_view(uintptr_t handle, VkDevice expected, VkPipelineLayout *output)
{
    struct layout_owner *owner = (void *)handle;

    if (!owner || !output || expected == VK_NULL_HANDLE || owner->device != expected) {
        return E_INVALIDARG;
    }
    *output = owner->layout;
    return S_OK;
}

HRESULT ql_dx12_vk_shader_view(uintptr_t handle, VkDevice expected, VkShaderModule *output)
{
    struct shader_owner *owner = (void *)handle;

    if (!owner || !output || expected == VK_NULL_HANDLE || owner->device != expected) {
        return E_INVALIDARG;
    }
    *output = owner->module;
    return S_OK;
}

HRESULT ql_dx12_vk_layout_constants(uintptr_t handle,VkDevice expected,VkPipelineLayout *layout,uint32_t *words)
{
    struct layout_owner *owner=(void*)handle;
    if(!owner || owner->device!=expected || !layout || !words)return E_INVALIDARG;
    *layout=owner->layout;*words=owner->words;return S_OK;
}

/* Ownership transfers only after the selected root and backing are complete. */
void ql_dx12_vk_layout_attach_null_cbv(uintptr_t layout,uintptr_t buffer,void (*destroy)(uintptr_t))
{struct layout_owner *owner=(void*)layout;owner->null_cbv=buffer;owner->destroy_cbv=destroy;}
HRESULT ql_dx12_vk_layout_null_cbv(uintptr_t layout,VkDevice expected,uintptr_t *buffer)
{
    struct layout_owner *owner=(void*)layout;if(!owner || owner->device!=expected || !buffer)return E_INVALIDARG;
    *buffer=owner->null_cbv;return S_OK;
}

HRESULT ql_dx12_vk_layout_uniform_set(uintptr_t handle,VkDevice expected,VkDescriptorSetLayout *output,uint32_t *bindings)
{
    const struct layout_owner *owner=(const void*)handle;
    if(!owner || owner->device!=expected || !output || !bindings)return E_INVALIDARG;
    *output=owner->uniform_layout;*bindings=owner->uniform_bindings;return S_OK;
}

BOOL ql_dx12_vk_shader_alpha_guard(uintptr_t handle,VkDevice expected) {
 const struct shader_owner *owner=(const void*)handle;
 return owner && expected!=VK_NULL_HANDLE && owner->device==expected && owner->alpha_guard;
}

BOOL ql_dx12_vk_shader_writes_coverage(uintptr_t handle){const struct shader_owner *owner=(const void*)handle;return owner && owner->output_coverage;}

BOOL ql_dx12_vk_shader_output_depth(uintptr_t handle,VkDevice device){const struct shader_owner *owner=(const void*)handle;return owner && device!=VK_NULL_HANDLE && owner->device==device && owner->output_depth;}

BOOL ql_dx12_vk_shader_output_coverage(uintptr_t handle,VkDevice device){const struct shader_owner *owner=(const void*)handle;return owner && device!=VK_NULL_HANDLE && owner->device==device && owner->output_coverage;}

BOOL ql_dx12_vk_shader_point_size_one(uintptr_t handle,VkDevice device){const struct shader_owner *owner=(const void*)handle;return owner && device!=VK_NULL_HANDLE && owner->device==device && owner->point_size_one;}

HRESULT ql_dx12_vk_shader_output_budget(uintptr_t handle,VkDevice device,BOOL point,uint32_t *count,uint32_t *extent){
 const struct shader_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !count || !extent || point<0 || point>1)return E_INVALIDARG;
 const uint64_t budget=point?owner->point_budget:owner->ordinary_budget;if(budget==UINT64_MAX || !(uint32_t)budget)return E_NOINTERFACE;
 *count=(uint32_t)budget;*extent=(uint32_t)(budget>>32);return S_OK;}

HRESULT ql_dx12_vk_shader_set_sampled_bindings(uintptr_t handle,const uint64_t usage[2])
{
    struct shader_owner *owner=(void*)handle;
    if(!owner || !usage || (usage[0]&usage[1]))return E_INVALIDARG;
    owner->comment->sampled_images=usage[0];owner->comment->samplers=usage[1];return S_OK;
}
HRESULT ql_dx12_vk_shader_sampled_bindings(uintptr_t handle,VkDevice device,uint64_t usage[2])
{
    const struct shader_owner *owner=(const void*)handle;
    if(!owner || owner->device!=device || !usage)return E_INVALIDARG;
    usage[0]=owner->comment->sampled_images;usage[1]=owner->comment->samplers;return S_OK;
}

HRESULT ql_dx12_vk_shader_set_descriptor_bindings(uintptr_t handle,const uint64_t usage[3])
{
    struct shader_owner *owner=(void*)handle;
    if(!owner || !usage || (usage[0]&usage[1]) || ((usage[0]|usage[1])&usage[2]))return E_INVALIDARG;
    owner->comment->sampled_images=usage[0];owner->comment->samplers=usage[1];owner->comment->root_uniforms=usage[2];return S_OK;
}
HRESULT ql_dx12_vk_shader_descriptor_bindings(uintptr_t handle,VkDevice device,uint64_t usage[3])
{
    const struct shader_owner *owner=(const void*)handle;
    if(!owner || owner->device!=device || !usage)return E_INVALIDARG;
    usage[0]=owner->comment->sampled_images;usage[1]=owner->comment->samplers;usage[2]=owner->comment->root_uniforms;return S_OK;
}

static UINT array_binding_count(uint64_t mask,const UINT counts[64]){UINT total=0;for(UINT i=0;i<64;++i)if(mask&(UINT64_C(1)<<i))total+=counts && counts[i]?counts[i]:1;return total;}
static UINT window_binding_count(uint64_t mask,const UINT counts[64],const QLDX12_DESCRIPTOR_WINDOW *windows,uint64_t shadow){UINT total=0;for(UINT i=0;i<64;++i)if(mask&(UINT64_C(1)<<i))total+=ql_dx12_window_count(windows,i+((shadow&(UINT64_C(1)<<i))?64:0),counts&&counts[i]?counts[i]:1);return total;}
HRESULT ql_dx12_vk_layout_descriptor_counts(uintptr_t handle,VkDevice device,uint32_t counts[3]){
    const struct layout_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !counts)return E_INVALIDARG;
    counts[0]=array_binding_count(owner->uniform_mask,owner->array_counts);counts[1]=window_binding_count(owner->sampled_images,owner->array_counts,owner->windows,0);counts[2]=array_binding_count(owner->samplers,owner->array_counts);return S_OK;
}

HRESULT ql_dx12_vk_shader_set_resource_bindings(uintptr_t handle,const uint64_t usage[4])
{
    const struct shader_owner *owner=(void*)handle;
    if(!owner || !usage || (usage[3]&(usage[1]|usage[2])) || ((usage[3]&usage[0])&~(owner->shadow_srvs|owner->texel_srvs)))return E_INVALIDARG;
    HRESULT status=ql_dx12_vk_shader_set_descriptor_bindings(handle,usage);if(FAILED(status))return status;
    ((struct shader_owner*)handle)->comment->storage_srvs=usage[3];return S_OK;
}
HRESULT ql_dx12_vk_shader_storage_bindings(uintptr_t handle,VkDevice device,uint64_t *usage)
{
    const struct shader_owner *owner=(const void*)handle;
    if(!owner || owner->device!=device || !usage)return E_INVALIDARG;*usage=owner->comment->storage_srvs;return S_OK;
}
HRESULT ql_dx12_vk_layout_resource_counts(uintptr_t handle,VkDevice device,uint32_t counts[4])
{
    HRESULT status=ql_dx12_vk_layout_descriptor_counts(handle,device,counts);if(FAILED(status))return status;
    const struct layout_owner *owner=(const void*)handle;counts[3]=window_binding_count(owner->storage_srvs,owner->array_counts,owner->windows,owner->shadow_srvs)+array_binding_count(owner->counters,owner->array_counts);return S_OK;
}

HRESULT ql_dx12_vk_shader_set_compute_bindings(uintptr_t handle,const uint64_t usage[2]){
    if(!handle || !usage)return E_INVALIDARG;struct shader_owner *owner=(void*)handle;if(owner->counters&~usage[0])return E_INVALIDARG;owner->comment->storage_uavs=usage[0];owner->comment->buffer_bounds=usage[1];return S_OK;
}
HRESULT ql_dx12_vk_shader_compute_bindings(uintptr_t handle,VkDevice device,uint64_t usage[6]){
    const struct shader_owner *owner=(void*)handle;if(!owner || owner->device!=device || !usage)return E_INVALIDARG;
    usage[0]=owner->comment->sampled_images;usage[1]=owner->comment->samplers;usage[2]=owner->comment->root_uniforms;usage[3]=owner->comment->storage_srvs;usage[4]=owner->comment->storage_uavs;usage[5]=owner->comment->buffer_bounds;return S_OK;
}
HRESULT ql_dx12_vk_layout_add_compute_windows_counters(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t usage[6],const UINT arrays[64],uint64_t storage_images,uint64_t shadow,const QLDX12_DESCRIPTOR_WINDOW windows[256],uint64_t counters,uintptr_t *output){
    const struct layout_owner *source=(void*)root;
    if(!source || source->device!=device || !limits || !usage || !output)return E_INVALIDARG;
    const uint64_t uniforms=source->uniform_mask|usage[2],storage=raw_window_mask(usage[3]|usage[4],windows,shadow),images=usage[0],samplers=usage[1];const BOOL bounds=usage[5]!=0;
    const uint64_t uav_texels=storage_texel_window_mask(windows,shadow);
    const UINT storage_image_count=window_binding_count(storage_images,arrays,windows,0)+storage_texel_window_count(windows,uav_texels),storage_count=window_binding_count(storage,arrays,windows,shadow)+(bounds?1:0)+array_binding_count(counters,arrays),uniform_count=array_binding_count(uniforms,arrays),image_count=window_binding_count(images,arrays,windows,0)+texel_window_count(windows),sampler_count=array_binding_count(samplers,arrays);
    if(counters&~usage[4])return E_INVALIDARG;
    if((storage_images&(uniforms|storage|images|samplers)) || (uniforms&storage) || (usage[3]&usage[4]) || (usage[5]&~(storage|images|samplers|storage_images|texel_window_mask(windows)|uav_texels)) || (uniforms&(images|samplers)) || (storage&samplers) || (usage[4]&images) || (images&samplers))return E_INVALIDARG;
    if(storage_image_count>limits->maxPerStageDescriptorStorageImages || storage_image_count>limits->maxDescriptorSetStorageImages || limits->maxBoundDescriptorSets<(bounds?2u:1u) || storage_count>limits->maxDescriptorSetStorageBuffers || storage_count>limits->maxPerStageDescriptorStorageBuffers || uniform_count>limits->maxDescriptorSetUniformBuffers || uniform_count>limits->maxPerStageDescriptorUniformBuffers || image_count>limits->maxDescriptorSetSampledImages || image_count>limits->maxPerStageDescriptorSampledImages || sampler_count>limits->maxDescriptorSetSamplers || sampler_count>limits->maxPerStageDescriptorSamplers || storage_count+storage_image_count+uniform_count+image_count>limits->maxPerStageResources)return E_NOINTERFACE;
    const uint64_t counter_stages[6]={0,0,counters,0,0,0};
    uintptr_t owner=0;HRESULT status=descriptor_layout_create_stages(device,get,source->words,uniforms,images,samplers,storage,0,0,uniforms|storage|images|samplers|storage_images|texel_window_mask(windows)|uav_texels,0,0,0,bounds?VK_SHADER_STAGE_COMPUTE_BIT:0,arrays,storage_images,shadow,NULL,windows,counter_stages,&owner);
    if(FAILED(status))return status;((struct layout_owner*)owner)->null_cbv=source->null_cbv;*output=owner;return S_OK;
}
HRESULT ql_dx12_vk_layout_add_compute_windows(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t usage[6],const UINT arrays[64],uint64_t storage_images,uint64_t shadow,const QLDX12_DESCRIPTOR_WINDOW windows[256],uintptr_t *output){return ql_dx12_vk_layout_add_compute_windows_counters(root,device,get,limits,usage,arrays,storage_images,shadow,windows,0,output);}
HRESULT ql_dx12_vk_layout_add_compute_namespaces(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t usage[6],const UINT arrays[64],uint64_t storage_images,uint64_t shadow,uintptr_t *output){return ql_dx12_vk_layout_add_compute_windows(root,device,get,limits,usage,arrays,storage_images,shadow,NULL,output);}
HRESULT ql_dx12_vk_layout_add_compute_storage_images(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t usage[6],const UINT arrays[64],uint64_t storage_images,uintptr_t *output){if(!usage)return E_INVALIDARG;return ql_dx12_vk_layout_add_compute_namespaces(root,device,get,limits,usage,arrays,storage_images,usage[0]&usage[3],output);}
HRESULT ql_dx12_vk_layout_add_compute_arrays(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t usage[6],const UINT arrays[64],uintptr_t *output){return ql_dx12_vk_layout_add_compute_storage_images(root,device,get,limits,usage,arrays,0,output);}
HRESULT ql_dx12_vk_layout_add_compute(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t usage[6],uintptr_t *output){return ql_dx12_vk_layout_add_compute_arrays(root,device,get,limits,usage,NULL,output);}
HRESULT ql_dx12_vk_layout_bounds(uintptr_t handle,VkDevice device,VkDescriptorSetLayout *output){
    const struct layout_owner *owner=(void*)handle;if(!owner || owner->device!=device || !output)return E_INVALIDARG;*output=owner->bounds_layout;return S_OK;
}

HRESULT ql_dx12_vk_layout_add_shader_windows_counters(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
 const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],const uint64_t hs[6],const uint64_t ds[6],const UINT array_counts[64],const uint64_t storage_images[5],uint64_t shadow,const QLDX12_DESCRIPTOR_WINDOW windows[256],const uint64_t counters[5],uintptr_t *output)
{
 const struct layout_owner *source=(void*)root;
 if(!source || source->device!=device || !get || !limits || !vs || !ps || !gs || !hs || !ds || !storage_images || !counters || !output)return E_INVALIDARG;
 const uint64_t *resources[5]={vs,ps,gs,hs,ds};
 const UINT slots[5]={0,1,3,4,5};
 const VkShaderStageFlags flags[5]={VK_SHADER_STAGE_VERTEX_BIT,VK_SHADER_STAGE_FRAGMENT_BIT,VK_SHADER_STAGE_GEOMETRY_BIT,VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
 uint64_t images=0,samplers=0,uniforms=source->uniform_mask,storage=0,image_storage=0,masks[6],all_counters=0,counter_stages[6]={0};VkShaderStageFlags bounds=0;
 memcpy(masks,source->uniform_stages,sizeof(masks));
 VkShaderStageFlags classes[2][64]={{0}};
 for(UINT stage=0;stage<5;++stage){
  const uint64_t *usage=resources[stage];const uint64_t writable=storage_images[stage];image_storage|=writable;
  if(counters[stage]&~usage[4])return E_INVALIDARG;all_counters|=counters[stage];counter_stages[slots[stage]]=counters[stage];
  if(writable&(usage[0]|usage[1]|usage[2]|usage[3]|usage[4]))return E_INVALIDARG;
  images|=usage[0];samplers|=usage[1];uniforms|=usage[2];storage|=raw_window_mask(usage[3]|usage[4],windows,shadow);
  masks[slots[stage]]|=usage[0]|usage[1]|usage[2]|usage[3]|usage[4]|writable;
  if(usage[5])bounds|=flags[stage];
  if((usage[3]&usage[4]) || (usage[5]&~(usage[0]|usage[1]|usage[3]|usage[4]|writable)))return E_INVALIDARG;
  const UINT metadata=(usage[5]?1u:0u)+array_binding_count(counters[stage],array_counts);
  UINT static_samplers=0;for(UINT i=0;i<source->static_count;++i)if(source->static_stages[i]&flags[stage])++static_samplers;
  const uint64_t stage_uniforms=source->uniform_stages[slots[stage]]|usage[2];
  for(UINT i=0;i<64;++i){if(usage[0]&(UINT64_C(1)<<i))classes[0][i]|=flags[stage];if((usage[3]|usage[4])&(UINT64_C(1)<<i))classes[1][i]|=flags[stage];}
  if(window_binding_count(writable,array_counts,windows,0)+storage_texel_window_count(windows,storage_texel_window_mask(windows,shadow)&usage[4])>limits->maxPerStageDescriptorStorageImages || (window_binding_count(usage[0],array_counts,windows,0)+texel_window_count_mask(windows,usage[3]))>limits->maxPerStageDescriptorSampledImages || array_binding_count(usage[1],array_counts)+static_samplers>limits->maxPerStageDescriptorSamplers || array_binding_count(stage_uniforms,array_counts)>limits->maxPerStageDescriptorUniformBuffers || window_binding_count(raw_window_mask(usage[3]|usage[4],windows,shadow),array_counts,windows,shadow)+metadata>limits->maxPerStageDescriptorStorageBuffers || (window_binding_count(usage[0],array_counts,windows,0)+texel_window_count_mask(windows,usage[3]))+array_binding_count(stage_uniforms,array_counts)+window_binding_count(raw_window_mask(usage[3]|usage[4],windows,shadow),array_counts,windows,shadow)+window_binding_count(writable,array_counts,windows,0)+storage_texel_window_count(windows,storage_texel_window_mask(windows,shadow)&usage[4])+metadata>limits->maxPerStageResources)return E_NOINTERFACE;
 }
 if((image_storage&(storage|images|samplers|uniforms)) || (storage&(samplers|uniforms)) || (images&samplers) || ((images|samplers)&uniforms))return E_INVALIDARG;
 if(window_binding_count(image_storage,array_counts,windows,0)+storage_texel_window_count(windows,storage_texel_window_mask(windows,shadow))>limits->maxDescriptorSetStorageImages || limits->maxBoundDescriptorSets<(source->static_count?3u:(bounds?2u:1u)) || window_binding_count(images,array_counts,windows,0)+texel_window_count(windows)>limits->maxDescriptorSetSampledImages || array_binding_count(samplers,array_counts)+source->static_count>limits->maxDescriptorSetSamplers || array_binding_count(uniforms,array_counts)>limits->maxDescriptorSetUniformBuffers || window_binding_count(storage,array_counts,windows,shadow)+(bounds?1u:0u)+array_binding_count(all_counters,array_counts)>limits->maxDescriptorSetStorageBuffers)return E_NOINTERFACE;
 uintptr_t owner=0;HRESULT status=descriptor_layout_create_stages_bank(device,get,source->words,uniforms,images,samplers,storage,masks[0],masks[1],masks[2],masks[3],masks[4],masks[5],bounds,array_counts,image_storage,shadow,classes,windows,counter_stages,source->static_count,source->static_samplers,source->static_stages,source->static_metadata,&owner);
 if(FAILED(status))return status;
 ((struct layout_owner*)owner)->null_cbv=source->null_cbv;*output=owner;return S_OK;
}
HRESULT ql_dx12_vk_layout_add_shader_windows(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],const uint64_t hs[6],const uint64_t ds[6],const UINT arrays[64],const uint64_t images[5],uint64_t shadow,const QLDX12_DESCRIPTOR_WINDOW windows[256],uintptr_t *output){const uint64_t counters[5]={0};return ql_dx12_vk_layout_add_shader_windows_counters(root,device,get,limits,vs,ps,gs,hs,ds,arrays,images,shadow,windows,counters,output);}
HRESULT ql_dx12_vk_layout_add_shader_namespaces(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],const uint64_t hs[6],const uint64_t ds[6],const UINT arrays[64],const uint64_t images[5],uint64_t shadow,uintptr_t *output){return ql_dx12_vk_layout_add_shader_windows(root,device,get,limits,vs,ps,gs,hs,ds,arrays,images,shadow,NULL,output);}
HRESULT ql_dx12_vk_layout_add_shader_storage_images(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],const uint64_t hs[6],const uint64_t ds[6],const UINT arrays[64],const uint64_t images[5],uintptr_t *output){return ql_dx12_vk_layout_add_shader_namespaces(root,device,get,limits,vs,ps,gs,hs,ds,arrays,images,0,output);}
HRESULT ql_dx12_vk_layout_add_shader_array_resources(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
 const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],const uint64_t hs[6],const uint64_t ds[6],const UINT array_counts[64],uintptr_t *output)
{const uint64_t images[5]={0};return ql_dx12_vk_layout_add_shader_storage_images(root,device,get,limits,vs,ps,gs,hs,ds,array_counts,images,output);}
HRESULT ql_dx12_vk_layout_add_shader_resources(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],const uint64_t hs[6],const uint64_t ds[6],uintptr_t *output){return ql_dx12_vk_layout_add_shader_array_resources(root,device,get,limits,vs,ps,gs,hs,ds,NULL,output);}
HRESULT ql_dx12_vk_layout_add_geometry_resources(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
 const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],const uint64_t gs[6],uintptr_t *output){
 const uint64_t empty[6]={0};return ql_dx12_vk_layout_add_shader_resources(root,device,get,limits,vs,ps,gs,empty,empty,output);
}
HRESULT ql_dx12_vk_layout_add_graphics_resources(uintptr_t root,VkDevice device,PFN_vkGetDeviceProcAddr get,
 const VkPhysicalDeviceLimits *limits,const uint64_t vs[6],const uint64_t ps[6],uintptr_t *output){
 const uint64_t gs[6]={0};return ql_dx12_vk_layout_add_geometry_resources(root,device,get,limits,vs,ps,gs,output);
}

HRESULT ql_dx12_vk_shader_geometry_limits(uintptr_t handle,VkDevice device,const VkPhysicalDeviceLimits *limits,uint32_t topology){
 const struct shader_owner *owner=(void*)handle;if(!owner || owner->device!=device || !limits)return E_INVALIDARG;
 if(!owner->geometry || !owner->geometry_vertices || !owner->geometry_invocations || owner->geometry_vertices>limits->maxGeometryOutputVertices || owner->geometry_invocations>limits->maxGeometryShaderInvocations || owner->input_budget==UINT64_MAX || owner->ordinary_budget==UINT64_MAX)return E_NOINTERFACE;
 const UINT input=(UINT)owner->input_budget,input_extent=(UINT)(owner->input_budget>>32),output=(UINT)owner->ordinary_budget,output_extent=(UINT)(owner->ordinary_budget>>32);
 if(input>limits->maxGeometryInputComponents || input_extent>limits->maxGeometryInputComponents || output>limits->maxGeometryOutputComponents || output_extent>limits->maxGeometryOutputComponents || (uint64_t)output*owner->geometry_vertices>limits->maxGeometryTotalOutputComponents)return E_NOINTERFACE;
 // GeometryPointSize stays disabled, giving fixed unit-size point output.
 UINT input_class=owner->geometry_input==19?1u:(owner->geometry_input==20 || owner->geometry_input==21)?2u:(owner->geometry_input==22 || owner->geometry_input==23)?3u:0u;
 if(input_class!=topology || (owner->geometry_output<27 || owner->geometry_output>29))return E_NOINTERFACE;
 return S_OK;
}

HRESULT ql_dx12_vk_shader_geometry_topology(uintptr_t handle,VkDevice device,VkPrimitiveTopology *output){
 const struct shader_owner *owner=(void*)handle;if(!owner || owner->device!=device || !owner->geometry || !output)return E_INVALIDARG;
 switch(owner->geometry_input){
  case 19:*output=VK_PRIMITIVE_TOPOLOGY_POINT_LIST;break;
  case 20:*output=VK_PRIMITIVE_TOPOLOGY_LINE_LIST;break;
  case 21:*output=VK_PRIMITIVE_TOPOLOGY_LINE_LIST_WITH_ADJACENCY;break;
  case 22:*output=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;break;
  case 23:*output=VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST_WITH_ADJACENCY;break;
  default:return E_NOINTERFACE;
 }return S_OK;
}

HRESULT ql_dx12_vk_root_descriptor_layout_create_tessellation(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uint64_t mask,uint64_t vertex,uint64_t pixel,uint64_t compute,uint64_t geometry,uint64_t hull,uint64_t domain,uintptr_t *output)
{return descriptor_layout_create_stages(device,get,words,mask,0,0,0,vertex,pixel,compute,geometry,hull,domain,FALSE,NULL,0,0,NULL,NULL,NULL,output);}

HRESULT ql_dx12_vk_shader_tessellation_limits(uintptr_t hull,uintptr_t domain,VkDevice device,const VkPhysicalDeviceLimits *limits,UINT input_points,UINT *primitive)
{
 const struct shader_owner *hs=(void*)hull,*ds=(void*)domain;
 if(!hs || !ds || hs->device!=device || ds->device!=device || !limits || !primitive || input_points<1 || input_points>32)return E_INVALIDARG;
 if(hs->execution_model!=1 || ds->execution_model!=2 || !hs->geometry_vertices || hs->geometry_vertices>limits->maxTessellationPatchSize || input_points>limits->maxTessellationPatchSize || limits->maxTessellationGenerationLevel<64)return E_NOINTERFACE;
 const uint64_t budgets[5]={hs->input_budget,hs->ordinary_budget,hs->patch_budget,ds->input_budget,ds->ordinary_budget};
 const UINT maximum[5]={limits->maxTessellationControlPerVertexInputComponents,limits->maxTessellationControlPerVertexOutputComponents,limits->maxTessellationControlPerPatchOutputComponents,limits->maxTessellationEvaluationInputComponents,limits->maxTessellationEvaluationOutputComponents};
 for(UINT i=0;i<5;++i)if(budgets[i]==UINT64_MAX || (UINT)budgets[i]>maximum[i] || (UINT)(budgets[i]>>32)>maximum[i])return E_NOINTERFACE;
 if((uint64_t)(UINT)hs->ordinary_budget*hs->geometry_vertices+(UINT)hs->patch_budget>limits->maxTessellationControlTotalOutputComponents)return E_NOINTERFACE;
 *primitive=hs->geometry_input==25?2u:3u;return S_OK;
}

HRESULT ql_dx12_vk_shader_stream_output(uintptr_t handle,VkDevice device,UINT *mask)
{const struct shader_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !mask)return E_INVALIDARG;*mask=owner->stream_output_mask;return S_OK;}

HRESULT ql_dx12_vk_shader_set_rasterizer_discard(uintptr_t handle,BOOL discard){struct shader_owner *owner=(void*)handle;if(!owner || !owner->geometry || !owner->stream_output_mask)return E_INVALIDARG;owner->comment->rasterizer_discard=discard;return S_OK;}
BOOL ql_dx12_vk_shader_rasterizer_discard(uintptr_t handle){const struct shader_owner *owner=(void*)handle;return owner && owner->comment->rasterizer_discard;}

void ql_dx12_vk_shader_retain(uintptr_t handle){struct shader_owner *owner=(void*)handle;atomic_fetch_add_explicit(&owner->references,1,memory_order_relaxed);}
/* The parent PSO pins this source while a requested target mask is baked. */
HRESULT ql_dx12_vk_shader_capture_variant(uintptr_t handle,PFN_vkGetDeviceProcAddr get,UINT mask,uintptr_t *output)
{
 const struct shader_owner *source=(const void*)handle;
 if(!source || !output || mask&~source->stream_output_mask || !source->capture_code)return E_INVALIDARG;
 const UINT *words=source->capture_code;SIZE_T count=source->capture_bytes/4;UINT disabled[32],disabled_count=0;
 for(SIZE_T at=5;at<count;){UINT n=words[at]>>16,op=words[at]&65535;if(!n || n>count-at)return E_INVALIDARG;
  if(op==71 && n==4 && words[at+2]==36 && words[at+3]>=4)return E_INVALIDARG;
  if(op==71 && n==4 && words[at+2]==36 && !(mask&(1u<<words[at+3]))){if(disabled_count==32)return E_NOINTERFACE;disabled[disabled_count++]=words[at+1];}at+=n;}
 UINT *filtered=HeapAlloc(GetProcessHeap(),0,source->capture_bytes);if(!filtered)return E_OUTOFMEMORY;CopyMemory(filtered,words,20);SIZE_T used=5;
 for(SIZE_T at=5;at<count;){UINT n=words[at]>>16,op=words[at]&65535;BOOL skip=FALSE;
  if(op==71 && n==4 && words[at+2]>=35 && words[at+2]<=37)for(UINT i=0;i<disabled_count;++i)if(words[at+1]==disabled[i])skip=TRUE;
  if(!skip){CopyMemory(filtered+used,words+at,n*4);used+=n;}at+=n;}
 uintptr_t result_owner=0;HRESULT status=ql_dx12_vk_shader_create(source->device,get,filtered,used*4,&result_owner);HeapFree(GetProcessHeap(),0,filtered);
 if(SUCCEEDED(status)){struct shader_owner *target=(void*)result_owner;target->comment->rasterizer_discard=source->comment->rasterizer_discard;target->comment->sampled_images=source->comment->sampled_images;target->comment->samplers=source->comment->samplers;target->comment->root_uniforms=source->comment->root_uniforms;target->comment->storage_srvs=source->comment->storage_srvs;target->comment->storage_uavs=source->comment->storage_uavs;target->comment->buffer_bounds=source->comment->buffer_bounds;CopyMemory(target->comment->windows,source->comment->windows,sizeof(target->comment->windows));*output=result_owner;}
 return status;
}

HRESULT ql_dx12_vk_shader_storage_image_info(uintptr_t handle,uint64_t *mask,uint16_t formats[64]){const struct shader_owner *owner=(void*)handle;if(!owner||!mask||!formats)return E_INVALIDARG;*mask=owner->storage_images;CopyMemory(formats,owner->storage_image_formats,sizeof(owner->storage_image_formats));return S_OK;}

#include "backend_shader_cache.inc"

extern HRESULT ql_dx12_native_dual_source_spirv(const UINT*,SIZE_T,UINT*,SIZE_T,SIZE_T*);
HRESULT ql_dx12_vk_shader_dual_source(uintptr_t handle,VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t *output)
{
    const struct shader_owner *source=(const void*)handle;
    if(!source || source->device!=device || source->execution_model!=4 || !output || !get)return E_INVALIDARG;
    if(!source->capture_code || source->capture_bytes>QL_SHADER_MAX_OUTPUT-512)return E_NOINTERFACE;
    const SIZE_T capacity=source->capture_bytes+512;UINT *words=HeapAlloc(GetProcessHeap(),0,capacity);
    if(!words)return E_OUTOFMEMORY;SIZE_T bytes=0;uintptr_t owner=0;
    HRESULT status=ql_dx12_native_dual_source_spirv(source->capture_code,source->capture_bytes,words,capacity,&bytes);
    if(SUCCEEDED(status))status=ql_dx12_vk_shader_create(device,get,words,bytes,&owner);
    HeapFree(GetProcessHeap(),0,words);if(FAILED(status))return status;
    struct shader_comment *target=((struct shader_owner*)owner)->comment;
    target->sampled_images=source->comment->sampled_images;target->samplers=source->comment->samplers;
    target->root_uniforms=source->comment->root_uniforms;target->storage_srvs=source->comment->storage_srvs;
    target->storage_uavs=source->comment->storage_uavs;target->buffer_bounds=source->comment->buffer_bounds;
    target->rasterizer_discard=source->comment->rasterizer_discard;
    CopyMemory(target->windows,source->comment->windows,sizeof(target->windows));*output=owner;return S_OK;
}

BOOL ql_dx12_vk_shader_polygon_output(uintptr_t handle,VkDevice device){
 const struct shader_owner *owner=(void*)handle;if(!owner || owner->device!=device)return FALSE;
 return owner->execution_model==3?owner->geometry_output==29:owner->execution_model==2 && !owner->point_output && (owner->geometry_input==22 || owner->geometry_input==24);
}

/* Fallible scratch storage shared with the no_std physical IO lowering. */
void *ql_dx12_stage_io_allocate(SIZE_T bytes){return bytes?HeapAlloc(GetProcessHeap(),0,bytes):NULL;}
void ql_dx12_stage_io_free(void *pointer){if(pointer)HeapFree(GetProcessHeap(),0,pointer);}

BOOL ql_dx12_vk_shader_sample_frequency(uintptr_t handle,VkDevice device){const struct shader_owner *o=(void*)handle;return o&&o->device==device&&o->sample_frequency;}
BOOL ql_dx12_vk_shader_raster_sample_query(uintptr_t handle,VkDevice device){const struct shader_owner *o=(void*)handle;return o&&o->device==device&&o->raster_sample_query;}

uintptr_t ql_dx12_vk_layout_owned_null_buffer(uintptr_t handle)
{
 const struct layout_owner *owner=(const void*)handle;
 return owner && owner->destroy_cbv ? owner->null_cbv : 0;
}
