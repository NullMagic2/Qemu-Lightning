/*
 * Module: lightning.direct3d12_umd.backend_graphics
 * Purpose: Create real typed VS/PS graphics pipelines with exact1..8-target state.
 * Created: 2026-10-24
 * Architecture: Genuine Vulkan structures stay in C. Rust retains normalized
 * state/shader/root owners and the selected device across creation and cleanup.
 */
#include "backend_graphics.h"
#include "backend_pipeline_cache.h"
#include "backend_image.h"
#include <stdatomic.h>

_Static_assert(VK_HEADER_VERSION == 335, "pinned official Vulkan headers");
_Static_assert((VK_COLOR_COMPONENT_R_BIT | VK_COLOR_COMPONENT_G_BIT |
    VK_COLOR_COMPONENT_B_BIT | VK_COLOR_COMPONENT_A_BIT) == QLDX12_NF_RGBA_WRITE_MASK,
    "normalized RGBA write mask");

struct capture_recipe {
 PFN_vkGetDeviceProcAddr get;VkPhysicalDevice physical;PFN_vkGetPhysicalDeviceFormatProperties2 format;
 uintptr_t layout,shaders[5];UINT points,render_format,depth,samples,maximum,coverage,sample_mask,topology;BOOL independent;
 QLDX12_VERTEX_DIVISOR_CAPS divisors;QLDX12_NATIVE_FIXED_PLAN fixed;QLDX12_NATIVE_BLEND_PLAN blend;QLDX12_NATIVE_INPUT_LAYOUT input;VkPhysicalDeviceLimits limits;QLDX12_NATIVE_MRT_PLAN mrt;
};
struct graphics_owner {
    struct ql_pipeline_cache cache;
    uintptr_t shader_comments[5];
    BOOL rasterizer_discard;
    VkDevice device;
    VkPipeline pipeline;
    uint32_t color_count;
    uint32_t blend_mask;
    VkFormat color_formats[8];
    VkFormat depth_format;
    uint32_t samples;
    uint32_t topology_class;
    VkPrimitiveTopology input_topology;
    BOOL geometry;
    UINT stream_output_mask;
    struct capture_recipe *capture_recipe;
    atomic_uintptr_t capture_variants[16];
    UINT patch_points;
    VkPipelineLayout root_layout;
    VkDescriptorSet static_sampler_set;
    uintptr_t null_cbv;
    VkDescriptorSetLayout uniform_layout,bounds_layout;
    uint64_t bounds_mask,counter_bindings;
    uint32_t uniform_bindings,descriptor_counts[4],storage_image_count,texel_count,storage_texel_count;
    UINT array_counts[64];
    QLDX12_DESCRIPTOR_WINDOW windows[256];
    uint32_t root_words;
    uintptr_t sampled_layout;
    QLDX12_GRAPHICS_VERTEX_INPUTS vertices;
    PFN_vkDestroyPipeline destroy;
};

static HRESULT pipeline_result(VkResult status)
{
    switch (status) {
    case VK_ERROR_DEVICE_LOST: return DXGI_ERROR_DEVICE_REMOVED;
    case VK_ERROR_OUT_OF_HOST_MEMORY:
    case VK_ERROR_OUT_OF_DEVICE_MEMORY: return E_OUTOFMEMORY;
    default: return E_FAIL;
    }
}

static BOOL blend_factor(uint32_t d3d, BOOL alpha, VkBlendFactor *output)
{
    // D3D encodings are deliberately not Vulkan encodings.
    static const VkBlendFactor factors[] = {
        VK_BLEND_FACTOR_ZERO, VK_BLEND_FACTOR_ONE, VK_BLEND_FACTOR_SRC_COLOR, VK_BLEND_FACTOR_ONE_MINUS_SRC_COLOR,
        VK_BLEND_FACTOR_SRC_ALPHA, VK_BLEND_FACTOR_ONE_MINUS_SRC_ALPHA, VK_BLEND_FACTOR_DST_ALPHA,
        VK_BLEND_FACTOR_ONE_MINUS_DST_ALPHA, VK_BLEND_FACTOR_DST_COLOR, VK_BLEND_FACTOR_ONE_MINUS_DST_COLOR,
        VK_BLEND_FACTOR_SRC_ALPHA_SATURATE,
    };
    if(d3d>=16 && d3d<=19){
        const VkBlendFactor secondary[]={VK_BLEND_FACTOR_SRC1_COLOR,VK_BLEND_FACTOR_ONE_MINUS_SRC1_COLOR,
            VK_BLEND_FACTOR_SRC1_ALPHA,VK_BLEND_FACTOR_ONE_MINUS_SRC1_ALPHA};
        *output=secondary[d3d-16];return TRUE;
    }
    if (d3d == 14 || d3d == 15) {
        *output = alpha ? (d3d == 14 ? VK_BLEND_FACTOR_CONSTANT_ALPHA : VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_ALPHA) :
            (d3d == 14 ? VK_BLEND_FACTOR_CONSTANT_COLOR : VK_BLEND_FACTOR_ONE_MINUS_CONSTANT_COLOR);
        return TRUE;
    }
    if (!d3d || d3d > ARRAYSIZE(factors) || (alpha && (d3d == 3 || d3d == 4 || d3d == 9 || d3d == 10))) return FALSE;
    *output = factors[d3d - 1];
    return TRUE;
}

VkFormat ql_dx12_vk_vertex_format(uint32_t format)
{
    switch(format) {
    case 6:return VK_FORMAT_R32G32B32_SFLOAT;
    case 7:return VK_FORMAT_R32G32B32_UINT;
    case 8:return VK_FORMAT_R32G32B32_SINT;
    case 29:case 65:case 67:case 87:case 88:case 91:case 93:return VK_FORMAT_UNDEFINED;
    default:return ql_dx12_vk_color_format(format);
    }
}
static uint32_t vertex_format_bytes(uint32_t format)
{
    switch(format){
    case 6:case 7:case 8:return 12;
#define QL_VERTEX_BYTES(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case dxgi:return bytes;
    QLDX12_NATIVE_COLOR_FORMATS(QL_VERTEX_BYTES)
#undef QL_VERTEX_BYTES
    default:return 0;
    }
}
static uint32_t vertex_alignment(uint32_t bytes){return bytes==1?1:bytes==2?2:4;}
static HRESULT graphics_pipeline_create_impl(VkDevice device,VkPipelineCache cache, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    uintptr_t layout_handle, uintptr_t vertex_handle, uintptr_t pixel_handle,uintptr_t geometry_handle,uintptr_t hull_handle,uintptr_t domain_handle,UINT patch_points,
    uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count, const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, const VkPhysicalDeviceLimits *limits, const QLDX12_NATIVE_MRT_PLAN *mrt, uint32_t maximum_targets, BOOL independent_blend, BOOL coverage, uint32_t sample_bits, uint32_t topology_class,BOOL cache_capture,const QLDX12_VERTEX_DIVISOR_CAPS *divisors,uintptr_t *output)
{
    struct graphics_owner *owner;
    PFN_vkCreateGraphicsPipelines create;
    VkPipelineShaderStageCreateInfo stages[5] = {{0}};
    VkPipelineTessellationStateCreateInfo tessellation={0};
    const BOOL discard=ql_dx12_vk_shader_rasterizer_discard(geometry_handle);
    if(discard){pixel_handle=0;coverage=FALSE;}
    if(mrt && !mrt->count)coverage=FALSE;
    const UINT forced=plan?(plan->raster_flags&QLDX12_NF_RASTER_FORCED_SAMPLE_MASK)>>QLDX12_NF_RASTER_FORCED_SAMPLE_SHIFT:0;
    const UINT raster_samples=forced?forced:sample_count;
    if(forced!=0 && forced!=1 && forced!=4 && forced!=8 && forced!=16)return E_INVALIDARG;
    if(forced && (sample_count!=1 || depth_format || (plan && plan->depth_stencil_flags) ||
        ql_dx12_vk_shader_output_depth(pixel_handle,device) || ql_dx12_vk_shader_sample_frequency(pixel_handle,device)))return E_INVALIDARG;
    if(forced>1 && mrt && mrt->count)return E_NOINTERFACE; // Target-independent color rendering is a separate optional contract.
    if(mrt && !mrt->count && !depth_format && (!limits || !(limits->framebufferNoAttachmentsSampleCounts&raster_samples)))return E_NOINTERFACE;
    const BOOL alpha_coverage=coverage && pixel_handle && !ql_dx12_vk_shader_output_coverage(pixel_handle,device);
    UINT stage_count=2+(geometry_handle?1:0)+(hull_handle?2:0);
    const UINT hull_slot=2+(geometry_handle?1:0),domain_slot=hull_slot+1;
    const VkBool32 guard_enabled=VK_TRUE;
    const VkSpecializationMapEntry guard_map={QL_SHADER_ALPHA_COVERAGE_SPEC_ID,0,sizeof(guard_enabled)};
    const VkSpecializationInfo guard_specialization={1,&guard_map,sizeof(guard_enabled),&guard_enabled};
    const VkSpecializationMapEntry sample_map={QL_SHADER_RASTERIZER_SAMPLE_COUNT_SPEC_ID,0,sizeof(raster_samples)};
    const VkSpecializationInfo sample_specialization={1,&sample_map,sizeof(raster_samples),&raster_samples};
    const UINT both_values[2]={VK_TRUE,raster_samples};
    const VkSpecializationMapEntry both_maps[2]={{QL_SHADER_ALPHA_COVERAGE_SPEC_ID,0,sizeof(UINT)},{QL_SHADER_RASTERIZER_SAMPLE_COUNT_SPEC_ID,sizeof(UINT),sizeof(UINT)}};
    const VkSpecializationInfo both_specialization={2,both_maps,sizeof(both_values),both_values};
    VkPipelineVertexInputStateCreateInfo vertex = {0};
    VkPipelineInputAssemblyStateCreateInfo assembly = {0};
    VkPipelineViewportStateCreateInfo viewport = {0};
    VkPipelineRasterizationStateCreateInfo raster = {0};
    VkPipelineMultisampleStateCreateInfo multisample = {0};
    VkPipelineDepthStencilStateCreateInfo depth = {0};
    VkPipelineColorBlendAttachmentState colors[8] = {{0}};
    VkFormat color_formats[8]={0};
    VkPipelineColorBlendStateCreateInfo blend = {0};
    VkPipelineDynamicStateCreateInfo dynamic = {0};
    VkPipelineRenderingCreateInfo rendering = {0};
    VkGraphicsPipelineCreateInfo info = {0};
    VkPipeline pipeline = VK_NULL_HANDLE;
    const VkDynamicState dynamic_states[] = {VK_DYNAMIC_STATE_VIEWPORT_WITH_COUNT, VK_DYNAMIC_STATE_SCISSOR_WITH_COUNT, VK_DYNAMIC_STATE_STENCIL_REFERENCE, VK_DYNAMIC_STATE_BLEND_CONSTANTS,VK_DYNAMIC_STATE_PRIMITIVE_TOPOLOGY,VK_DYNAMIC_STATE_VERTEX_INPUT_BINDING_STRIDE};
    const VkFormat color_format = ql_dx12_vk_color_format(render_target_format);
    const VkFormat depth_format_vk = depth_format ? ql_dx12_vk_image_format(depth_format) : VK_FORMAT_UNDEFINED;
    const uint64_t depth_flags = plan ? plan->depth_stencil_flags : 0;
    const uint32_t comparison = (uint32_t)((depth_flags & QLDX12_NF_DEPTH_COMPARE_MASK) >> QLDX12_NF_DEPTH_COMPARE_SHIFT);
    /* UAV-only rasterization ignores the output-merger sample mask. */
    const VkSampleMask sample_mask = mrt && !mrt->count && !depth_format ? UINT32_MAX : sample_bits;
    VkVertexInputAttributeDescription attributes[QLDX12_NF_VERTEX_ELEMENT_LIMIT];
    VkVertexInputBindingDescription bindings[QLDX12_NF_VERTEX_SLOT_LIMIT];
    uint32_t binding_mask=0,registers=0,binding_count=0;
    VkVertexInputBindingDivisorDescription binding_divisors[QLDX12_NF_VERTEX_SLOT_LIMIT];UINT divisor_count=0;
    VkPipelineVertexInputDivisorStateCreateInfo divisor_info={.sType=VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_DIVISOR_STATE_CREATE_INFO};
    HRESULT checked;
    VkResult status;

    if(topology_class<1 || topology_class>4 || (hull_handle!=0)!=(domain_handle!=0) || (hull_handle!=0)!=(topology_class==4) || (hull_handle==0 && patch_points!=0))return E_INVALIDARG;
    if(!geometry_handle && topology_class==1 && !ql_dx12_vk_shader_point_size_one(vertex_handle,device))return E_NOINTERFACE;
    if(!mrt || mrt->count>8 || mrt->formats[0]!=render_target_format)return E_INVALIDARG;
    if(alpha_coverage && !ql_dx12_vk_shader_alpha_guard(pixel_handle,device))return E_NOINTERFACE;
    if(mrt->count>maximum_targets)return E_NOINTERFACE;
    BOOL dual_source=FALSE;
    for(UINT i=0;i<mrt->count;++i){const QLDX12_NATIVE_BLEND_PLAN *b=&mrt->blends[i];
        if(b->enabled && ((b->source_color>=16&&b->source_color<=19)||(b->destination_color>=16&&b->destination_color<=19)||
            (b->source_alpha>=16&&b->source_alpha<=19)||(b->destination_alpha>=16&&b->destination_alpha<=19)))dual_source=TRUE;
    }
    if(dual_source && (mrt->count!=1 || !pixel_handle))return E_INVALIDARG;
    if(dual_source && (!limits || limits->maxFragmentDualSrcAttachments<1))return E_NOINTERFACE;
    for(UINT i=0;i<mrt->count;++i){
        const QLDX12_NATIVE_BLEND_PLAN *b=&mrt->blends[i];VkPipelineColorBlendAttachmentState *color=&colors[i];
        color_formats[i]=ql_dx12_vk_color_format(mrt->formats[i]);
        if(color_formats[i]==VK_FORMAT_UNDEFINED || b->enabled>1 || (b->write_mask&~QLDX12_NF_RGBA_WRITE_MASK))return E_INVALIDARG;
        if(ql_dx12_vk_color_scalar(color_formats[i])!=3 && (b->enabled || (i==0 && alpha_coverage)))return E_INVALIDARG;
        if(i && !independent_blend && memcmp(b,&mrt->blends[0],sizeof(*b)))return E_NOINTERFACE;
        if(!blend_factor(b->source_color,FALSE,&color->srcColorBlendFactor) || !blend_factor(b->destination_color,FALSE,&color->dstColorBlendFactor) ||
            !blend_factor(b->source_alpha,TRUE,&color->srcAlphaBlendFactor) || !blend_factor(b->destination_alpha,TRUE,&color->dstAlphaBlendFactor) ||
            b->color_operation<1 || b->color_operation>5 || b->alpha_operation<1 || b->alpha_operation>5)return E_INVALIDARG;
        color->blendEnable=b->enabled;color->colorBlendOp=(VkBlendOp)(b->color_operation-1);color->alphaBlendOp=(VkBlendOp)(b->alpha_operation-1);color->colorWriteMask=b->write_mask;
    }
    if (device == VK_NULL_HANDLE || physical == VK_NULL_HANDLE || !get || !output || !plan || !blend_plan || !input || !limits ||
        (mrt->count && color_format == VK_FORMAT_UNDEFINED) ||
        (plan->rgba_write_mask & ~QLDX12_NF_RGBA_WRITE_MASK) ||
        blend_plan->write_mask != plan->rgba_write_mask || blend_plan->enabled > 1 ||
        !(plan->raster_flags & QLDX12_NF_RASTER_SCISSOR) ||
        (plan->raster_flags & ~QLDX12_NF_RASTER_ALLOWED_FLAGS) ||
        (plan->raster_flags & QLDX12_NF_RASTER_CULL_MASK) == QLDX12_NF_RASTER_CULL_MASK ||
        (depth_format && (depth_format_vk == VK_FORMAT_UNDEFINED || ql_dx12_vk_color_format(depth_format) != VK_FORMAT_UNDEFINED)) ||
        (depth_flags & (UINT64_C(0xc) | ~((UINT64_C(1)<<QLDX12_NF_STENCIL_BITS)-1))) ||
        ((depth_flags & QLDX12_NF_DEPTH_ENABLE) && (!depth_format || comparison < 1 || comparison > 8)) ||
        ((depth_flags & QLDX12_NF_STENCIL_ENABLE) && depth_format!=QLDX12_NI_IMAGE_FORMAT_D24S8 && depth_format!=QLDX12_NI_IMAGE_FORMAT_D32S8) ||
        input->count>QLDX12_NF_VERTEX_ELEMENT_LIMIT || plan->input_elements!=input->count) {
        return E_INVALIDARG;
    }
    if (!format_properties) {
        return E_NOINTERFACE;
    }
    if(input->count>limits->maxVertexInputAttributes)return E_NOINTERFACE;
    for(uint32_t i=0;i<input->count;++i) {
        const QLDX12_NATIVE_VERTEX_ELEMENT *element=&input->elements[i];const VkFormat value=ql_dx12_vk_vertex_format(element->format);
        if(element->slot>=32 || element->reg>=32 || element->input_class>1 || (!element->input_class && element->step!=0) || registers&(1u<<element->reg) || value==VK_FORMAT_UNDEFINED)return E_INVALIDARG;
        if(element->offset%vertex_alignment(vertex_format_bytes(element->format)))return E_INVALIDARG;
        if(element->slot>=limits->maxVertexInputBindings || element->reg>=limits->maxVertexInputAttributes || element->offset>limits->maxVertexInputAttributeOffset)return E_NOINTERFACE;
        VkFormatProperties2 properties={0};properties.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2;format_properties(physical,value,&properties);
        if(!(properties.formatProperties.bufferFeatures&VK_FORMAT_FEATURE_VERTEX_BUFFER_BIT))return E_NOINTERFACE;
        // A native PSO must support nonzero firstInstance for every permitted draw path.
        if(element->input_class && element->step!=1 && (!divisors || !divisors->supported || !divisors->nonzero_first_instance || (!element->step && !divisors->zero) || element->step>divisors->maximum))return E_NOINTERFACE;
        attributes[i]=(VkVertexInputAttributeDescription){element->reg,element->slot,value,element->offset};registers|=1u<<element->reg;
        if(!(binding_mask&(1u<<element->slot))) {
            if(element->input_class && element->step!=1)binding_divisors[divisor_count++]=(VkVertexInputBindingDivisorDescription){element->slot,element->step};
            bindings[binding_count++]=(VkVertexInputBindingDescription){element->slot,0,element->input_class?VK_VERTEX_INPUT_RATE_INSTANCE:VK_VERTEX_INPUT_RATE_VERTEX};binding_mask|=1u<<element->slot;
        } else {
            for(uint32_t b=0;b<binding_count;++b)if(bindings[b].binding==element->slot && bindings[b].inputRate!=(element->input_class?VK_VERTEX_INPUT_RATE_INSTANCE:VK_VERTEX_INPUT_RATE_VERTEX))return E_INVALIDARG;
            for(UINT previous=0;previous<i;++previous)if(input->elements[previous].slot==element->slot && input->elements[previous].step!=element->step)return E_INVALIDARG;
        }
    }
    checked = ql_dx12_vk_layout_view(layout_handle, device, &info.layout);

    if (FAILED(checked)) {
        return checked;
    }

    checked = ql_dx12_vk_shader_view(vertex_handle, device, &stages[0].module);

    if (FAILED(checked)) {
        return checked;
    }

    checked = pixel_handle?ql_dx12_vk_shader_view(pixel_handle, device, &stages[1].module):S_OK;

    if (FAILED(checked)) {
        return checked;
    }

    VkPrimitiveTopology input_topology=topology_class==1?VK_PRIMITIVE_TOPOLOGY_POINT_LIST:topology_class==2?VK_PRIMITIVE_TOPOLOGY_LINE_LIST:VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST;
    UINT geometry_class=topology_class;
    if(hull_handle){
        checked=ql_dx12_vk_shader_view(hull_handle,device,&stages[hull_slot].module);
        if(SUCCEEDED(checked))checked=ql_dx12_vk_shader_view(domain_handle,device,&stages[domain_slot].module);
        if(SUCCEEDED(checked))checked=ql_dx12_vk_shader_tessellation_limits(hull_handle,domain_handle,device,limits,patch_points,&geometry_class);
        if(FAILED(checked))return checked;
        input_topology=VK_PRIMITIVE_TOPOLOGY_PATCH_LIST;
    }
    if(geometry_handle){
        checked=ql_dx12_vk_shader_view(geometry_handle,device,&stages[2].module);
        if(SUCCEEDED(checked))checked=ql_dx12_vk_shader_geometry_limits(geometry_handle,device,limits,geometry_class);
        if(SUCCEEDED(checked) && !hull_handle)checked=ql_dx12_vk_shader_geometry_topology(geometry_handle,device,&input_topology);
        if(FAILED(checked))return checked;
    }
    create = (PFN_vkCreateGraphicsPipelines)(uintptr_t)get(device, "vkCreateGraphicsPipelines");
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));

    if (!owner) {
        return E_OUTOFMEMORY;
    }
    owner->rasterizer_discard=discard;
    for(UINT mask=0;mask<16;++mask)atomic_init(&owner->capture_variants[mask],0);
    owner->destroy = (PFN_vkDestroyPipeline)(uintptr_t)get(device, "vkDestroyPipeline");

    if (!create || !owner->destroy) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_NOINTERFACE;
    }

    uintptr_t stage_handles[5]={vertex_handle,pixel_handle,geometry_handle,0,0};
    if(hull_handle){stage_handles[hull_slot]=hull_handle;stage_handles[domain_slot]=domain_handle;}
    for (UINT index = 0; index < stage_count; ++index) {
        stages[index].sType = VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO;
        stages[index].stage = index == 0 ? VK_SHADER_STAGE_VERTEX_BIT : index==1?VK_SHADER_STAGE_FRAGMENT_BIT:hull_handle && index==hull_slot?VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT:hull_handle && index==domain_slot?VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT:VK_SHADER_STAGE_GEOMETRY_BIT;
        stages[index].pName = index==0 && topology_class==1 && !geometry_handle ? QL_SHADER_POINT_ENTRY_NAME : "main";
        const BOOL sample_query=ql_dx12_vk_shader_raster_sample_query(stage_handles[index],device);
        stages[index].pSpecializationInfo=index==1 && alpha_coverage
            ? (sample_query?&both_specialization:&guard_specialization)
            : (sample_query?&sample_specialization:NULL);
    }

    if(!pixel_handle){for(UINT i=1;i+1<stage_count;++i)stages[i]=stages[i+1];--stage_count;}
    vertex.sType = VK_STRUCTURE_TYPE_PIPELINE_VERTEX_INPUT_STATE_CREATE_INFO;
    if(divisor_count){divisor_info.vertexBindingDivisorCount=divisor_count;divisor_info.pVertexBindingDivisors=binding_divisors;vertex.pNext=&divisor_info;}
    vertex.vertexAttributeDescriptionCount = input->count;
    vertex.pVertexAttributeDescriptions=input->count?attributes:NULL;
    vertex.vertexBindingDescriptionCount=binding_count;vertex.pVertexBindingDescriptions=binding_count?bindings:NULL;
    assembly.sType = VK_STRUCTURE_TYPE_PIPELINE_INPUT_ASSEMBLY_STATE_CREATE_INFO;
    assembly.topology = input_topology;
    if(hull_handle){tessellation.sType=VK_STRUCTURE_TYPE_PIPELINE_TESSELLATION_STATE_CREATE_INFO;tessellation.patchControlPoints=patch_points;info.pTessellationState=&tessellation;}
    viewport.sType = VK_STRUCTURE_TYPE_PIPELINE_VIEWPORT_STATE_CREATE_INFO;
    viewport.viewportCount = 0;
    viewport.scissorCount = 0;
    raster.sType = VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_STATE_CREATE_INFO;
    raster.rasterizerDiscardEnable=discard;
    raster.depthClampEnable = (plan->raster_flags & QLDX12_NF_RASTER_DEPTH_CLIP) ? VK_FALSE : VK_TRUE;
    raster.polygonMode = (topology_class>=3 && (plan->raster_flags & QLDX12_NF_RASTER_WIREFRAME)) ? VK_POLYGON_MODE_LINE : VK_POLYGON_MODE_FILL;
    raster.cullMode = (plan->raster_flags & QLDX12_NF_RASTER_CULL_FRONT) ? VK_CULL_MODE_FRONT_BIT :
        (plan->raster_flags & QLDX12_NF_RASTER_CULL_BACK) ? VK_CULL_MODE_BACK_BIT : VK_CULL_MODE_NONE;
    raster.frontFace = (plan->raster_flags & QLDX12_NF_RASTER_FRONT_CCW) ? VK_FRONT_FACE_COUNTER_CLOCKWISE : VK_FRONT_FACE_CLOCKWISE;
    const BOOL polygon=!discard && (geometry_handle?ql_dx12_vk_shader_polygon_output(geometry_handle,device):domain_handle?ql_dx12_vk_shader_polygon_output(domain_handle,device):topology_class==3);
    VkPipelineRasterizationDepthClipStateCreateInfoEXT depth_clip={.sType=VK_STRUCTURE_TYPE_PIPELINE_RASTERIZATION_DEPTH_CLIP_STATE_CREATE_INFO_EXT,.depthClipEnable=!!(plan->raster_flags & QLDX12_NF_RASTER_DEPTH_CLIP)};
    if(depth_format && (depth_flags & QLDX12_NF_DEPTH_ENABLE) && ql_dx12_vk_shader_output_depth(pixel_handle,device)){raster.depthClampEnable=VK_TRUE;raster.pNext=&depth_clip;}
    raster.depthBiasEnable=polygon && (plan->depth_bias!=0 || plan->slope_scaled_depth_bias!=0.0f);
    VkDepthBiasRepresentationInfoEXT bias_representation={.sType=VK_STRUCTURE_TYPE_DEPTH_BIAS_REPRESENTATION_INFO_EXT,.depthBiasRepresentation=VK_DEPTH_BIAS_REPRESENTATION_FLOAT_EXT};
    if(raster.depthBiasEnable){
        if(!depth_format && plan->depth_bias){HeapFree(GetProcessHeap(),0,owner);return E_NOINTERFACE;}
        raster.depthBiasConstantFactor=(float)plan->depth_bias;raster.depthBiasSlopeFactor=plan->slope_scaled_depth_bias;raster.depthBiasClamp=plan->depth_bias_clamp;
        if(!depth_format || (plan->depth_bias && (depth_format==QLDX12_NI_IMAGE_FORMAT_D16 || depth_format==QLDX12_NI_IMAGE_FORMAT_D24S8))){
            bias_representation.pNext=raster.pNext;raster.pNext=&bias_representation;
            if(depth_format)raster.depthBiasConstantFactor*=depth_format==QLDX12_NI_IMAGE_FORMAT_D16?(1.0f/65535.0f):(1.0f/16777215.0f);
        }
    }
    raster.lineWidth = 1.0f;
    multisample.sType = VK_STRUCTURE_TYPE_PIPELINE_MULTISAMPLE_STATE_CREATE_INFO;
    multisample.rasterizationSamples = (VkSampleCountFlagBits)raster_samples;
    multisample.pSampleMask = &sample_mask;
    multisample.alphaToCoverageEnable = alpha_coverage;
    depth.sType = VK_STRUCTURE_TYPE_PIPELINE_DEPTH_STENCIL_STATE_CREATE_INFO;
    depth.depthTestEnable = !!(depth_flags & QLDX12_NF_DEPTH_ENABLE);
    depth.depthWriteEnable = !!(depth_flags & QLDX12_NF_DEPTH_WRITE);
    depth.depthCompareOp = depth_flags & QLDX12_NF_DEPTH_ENABLE ? (VkCompareOp)(comparison - 1) : VK_COMPARE_OP_ALWAYS;
    depth.maxDepthBounds = 1.0f;
    depth.stencilTestEnable=!!(depth_flags & QLDX12_NF_STENCIL_ENABLE);
    VkStencilOpState *faces[]={&depth.front,&depth.back};
    const uint32_t shifts[]={QLDX12_NF_STENCIL_FRONT_SHIFT,QLDX12_NF_STENCIL_BACK_SHIFT};
    const uint64_t enables[]={QLDX12_NF_STENCIL_FRONT_ENABLE,QLDX12_NF_STENCIL_BACK_ENABLE};
    for(uint32_t index=0;index<2;++index) {
        VkStencilOpState *face=faces[index];const uint64_t value=depth_flags>>shifts[index];
        if(depth.stencilTestEnable && (depth_flags & enables[index])) {
            face->compareOp=(VkCompareOp)(value&7);face->failOp=(VkStencilOp)((value>>3)&7);
            face->depthFailOp=(VkStencilOp)((value>>6)&7);face->passOp=(VkStencilOp)((value>>9)&7);
            face->compareMask=(uint32_t)(depth_flags>>QLDX12_NF_STENCIL_READ_SHIFT)&255;
            face->writeMask=(uint32_t)(depth_flags>>QLDX12_NF_STENCIL_WRITE_SHIFT)&255;
        } else {face->compareOp=VK_COMPARE_OP_ALWAYS;face->compareMask=255;}
    }
    blend.sType = VK_STRUCTURE_TYPE_PIPELINE_COLOR_BLEND_STATE_CREATE_INFO;
    blend.logicOp = VK_LOGIC_OP_COPY;
    blend.attachmentCount = mrt->count;
    blend.pAttachments = colors;
    dynamic.sType = VK_STRUCTURE_TYPE_PIPELINE_DYNAMIC_STATE_CREATE_INFO;
    dynamic.dynamicStateCount = input->count?ARRAYSIZE(dynamic_states):ARRAYSIZE(dynamic_states)-1;
    dynamic.pDynamicStates = dynamic_states;
    rendering.sType = VK_STRUCTURE_TYPE_PIPELINE_RENDERING_CREATE_INFO;
    rendering.colorAttachmentCount = mrt->count;
    rendering.pColorAttachmentFormats = color_formats;
    rendering.depthAttachmentFormat = depth_format_vk;
    rendering.stencilAttachmentFormat = depth_format == QLDX12_NI_IMAGE_FORMAT_D24S8 || depth_format == QLDX12_NI_IMAGE_FORMAT_D32S8 ? depth_format_vk : VK_FORMAT_UNDEFINED;
    info.sType = VK_STRUCTURE_TYPE_GRAPHICS_PIPELINE_CREATE_INFO;
    info.pNext = &rendering;
    info.stageCount = stage_count;
    info.pStages = stages;
    info.pVertexInputState = &vertex;
    info.pInputAssemblyState = &assembly;
    info.pViewportState = &viewport;
    info.pRasterizationState = &raster;
    info.pMultisampleState = &multisample;
    info.pDepthStencilState = &depth;
    info.pColorBlendState = &blend;
    info.pDynamicState = &dynamic;
    info.basePipelineIndex = -1;
    const uintptr_t original_shader_handles[5]={vertex_handle,pixel_handle,geometry_handle,hull_handle,domain_handle};
    uintptr_t rebound[5]={0},shader_handles[5];
    for(UINT stage=0;stage<5;++stage){shader_handles[stage]=original_shader_handles[stage];if(shader_handles[stage]&&SUCCEEDED(checked)){
        checked=ql_dx12_vk_shader_for_layout(shader_handles[stage],layout_handle,stage,device,get,&rebound[stage]);
        if(SUCCEEDED(checked)&&rebound[stage])shader_handles[stage]=rebound[stage];
    }}
    uint64_t vertex_usage[6]={0},pixel_usage[6]={0},geometry_usage[6]={0};
    if(SUCCEEDED(checked))checked=ql_dx12_vk_shader_compute_bindings(shader_handles[0],device,vertex_usage);
    if(SUCCEEDED(checked) && pixel_handle)checked=ql_dx12_vk_shader_compute_bindings(shader_handles[1],device,pixel_usage);
    if(SUCCEEDED(checked) && geometry_handle)checked=ql_dx12_vk_shader_compute_bindings(shader_handles[2],device,geometry_usage);
    uint64_t hull_usage[6]={0},domain_usage[6]={0};
    if(SUCCEEDED(checked) && hull_handle)checked=ql_dx12_vk_shader_compute_bindings(shader_handles[3],device,hull_usage);
    if(SUCCEEDED(checked) && domain_handle)checked=ql_dx12_vk_shader_compute_bindings(shader_handles[4],device,domain_usage);
    uint64_t storage_images[5]={0},counters[5]={0};UINT array_counts[64]={0};
    for(UINT stage=0;stage<5 && SUCCEEDED(checked);++stage)if(shader_handles[stage]){UINT counts[64]={0};checked=ql_dx12_vk_shader_counter_bindings(shader_handles[stage],&counters[stage]);if(FAILED(checked))break;checked=ql_dx12_vk_shader_storage_images(shader_handles[stage],device,&storage_images[stage]);if(FAILED(checked))break;checked=ql_dx12_vk_shader_descriptor_arrays(shader_handles[stage],device,counts);for(UINT binding=0;binding<64;++binding)if(counts[binding]>array_counts[binding])array_counts[binding]=counts[binding];}
    uint64_t buffer_namespaces=0;for(UINT stage=0;stage<5 && SUCCEEDED(checked);++stage)if(shader_handles[stage]){uint64_t actual=0;checked=ql_dx12_vk_shader_buffer_namespaces(shader_handles[stage],device,&actual);buffer_namespaces|=actual;}
    const uint64_t all_images=vertex_usage[0]|pixel_usage[0]|geometry_usage[0]|hull_usage[0]|domain_usage[0],all_buffers=vertex_usage[3]|pixel_usage[3]|geometry_usage[3]|hull_usage[3]|domain_usage[3];
    buffer_namespaces|=all_images&all_buffers;
    QLDX12_DESCRIPTOR_WINDOW *windows=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,256*sizeof(*windows));if(!windows)checked=E_OUTOFMEMORY;
    for(UINT stage=0;stage<5 && SUCCEEDED(checked);++stage)if(shader_handles[stage]){checked=ql_dx12_vk_shader_descriptor_windows(shader_handles[stage],device,buffer_namespaces,windows);if(FAILED(checked))break;for(UINT i=0;i<256;++i)if(windows[i].count){ql_dx12_window_merge(&owner->windows[i],&windows[i]);}}
    if(windows)HeapFree(GetProcessHeap(),0,windows);
    CopyMemory(owner->array_counts,array_counts,sizeof(array_counts));
    owner->bounds_mask=vertex_usage[5]|pixel_usage[5]|geometry_usage[5]|hull_usage[5]|domain_usage[5];for(UINT stage=0;stage<5;++stage)owner->counter_bindings|=counters[stage];
    if(SUCCEEDED(checked) && (ql_dx12_vk_layout_static_sampler_count(layout_handle,device) || hull_handle || geometry_handle || storage_images[0]|storage_images[1]|vertex_usage[3]|vertex_usage[4]|pixel_usage[3]|pixel_usage[4]|vertex_usage[0]|vertex_usage[1]|vertex_usage[2]|pixel_usage[0]|pixel_usage[1]|pixel_usage[2])){
        checked=ql_dx12_vk_layout_add_shader_windows_counters(layout_handle,device,get,limits,vertex_usage,pixel_usage,geometry_usage,hull_usage,domain_usage,array_counts,storage_images,buffer_namespaces,owner->windows,counters,&owner->sampled_layout);
        if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_view(owner->sampled_layout,device,&info.layout);
    }
    if(FAILED(checked)){for(UINT stage=0;stage<5;++stage)if(rebound[stage])ql_dx12_vk_shader_destroy(rebound[stage]);if(owner->sampled_layout)ql_dx12_vk_layout_destroy(owner->sampled_layout);HeapFree(GetProcessHeap(),0,owner);return checked;}
    uintptr_t stage_views[5]={0};const VkShaderStageFlagBits stage_flags[5]={VK_SHADER_STAGE_VERTEX_BIT,VK_SHADER_STAGE_FRAGMENT_BIT,VK_SHADER_STAGE_GEOMETRY_BIT,VK_SHADER_STAGE_TESSELLATION_CONTROL_BIT,VK_SHADER_STAGE_TESSELLATION_EVALUATION_BIT};
    for(UINT stage=0;stage<5 && SUCCEEDED(checked);++stage)if(shader_handles[stage]){
        checked=ql_dx12_vk_shader_with_descriptor_windows(shader_handles[stage],device,get,buffer_namespaces,owner->windows,&stage_views[stage]);
        if(SUCCEEDED(checked))for(UINT slot=0;slot<stage_count;++slot)if(stages[slot].stage==stage_flags[stage]){checked=ql_dx12_vk_shader_view(stage_views[stage],device,&stages[slot].module);break;}
    }
    /* Link the physical register class at each actual stage edge. Keep source
     * modules immutable; every replacement follows the existing temporary view
     * lifetime through constructor success and rollback. */
    const UINT io_chain[5]={0,3,4,2,1};
    for(UINT edge=0;edge<4 && SUCCEEDED(checked);++edge){
        const UINT source=io_chain[edge];if(!stage_views[source])continue;
        UINT next=edge+1;while(next<5 && !stage_views[io_chain[next]])++next;if(next==5)continue;
        uintptr_t linked=0;checked=ql_dx12_vk_shader_link_outputs(stage_views[source],stage_views[io_chain[next]],device,get,&linked);
        if(SUCCEEDED(checked) && linked){ql_dx12_vk_shader_destroy(stage_views[source]);stage_views[source]=linked;
            for(UINT slot=0;slot<stage_count;++slot)if(stages[slot].stage==stage_flags[source]){checked=ql_dx12_vk_shader_view(linked,device,&stages[slot].module);break;}}
        const UINT target=io_chain[next];linked=0;
        if(SUCCEEDED(checked))checked=ql_dx12_vk_shader_link_inputs(stage_views[source],stage_views[target],device,get,&linked);
        if(SUCCEEDED(checked) && linked){ql_dx12_vk_shader_destroy(stage_views[target]);stage_views[target]=linked;
            for(UINT slot=0;slot<stage_count;++slot)if(stages[slot].stage==stage_flags[target]){checked=ql_dx12_vk_shader_view(linked,device,&stages[slot].module);break;}}
    }
    if(SUCCEEDED(checked) && dual_source){
        uintptr_t secondary=0;checked=ql_dx12_vk_shader_dual_source(stage_views[1],device,get,&secondary);
        if(SUCCEEDED(checked)){ql_dx12_vk_shader_destroy(stage_views[1]);stage_views[1]=secondary;
            for(UINT slot=0;slot<stage_count;++slot)if(stages[slot].stage==VK_SHADER_STAGE_FRAGMENT_BIT){checked=ql_dx12_vk_shader_view(secondary,device,&stages[slot].module);break;}}
    }
    if(SUCCEEDED(checked))status = create(device, cache, 1, &info, NULL, &pipeline);
    for(UINT stage=0;stage<5;++stage)if(stage_views[stage])ql_dx12_vk_shader_destroy(stage_views[stage]);
    for(UINT stage=0;stage<5;++stage)if(rebound[stage])ql_dx12_vk_shader_destroy(rebound[stage]);
    if(FAILED(checked)){if(owner->sampled_layout)ql_dx12_vk_layout_destroy(owner->sampled_layout);HeapFree(GetProcessHeap(),0,owner);return checked;}

    /* Graphics creation, like compute, may return valid partial pipelines on a
     * negative result. Destroy every nonnull partial output before releasing
     * construction references; no pipeline output escapes on failure. */
    if (status != VK_SUCCESS) {
        if (pipeline != VK_NULL_HANDLE) {
            owner->destroy(device, pipeline, NULL);
        }
        if(owner->sampled_layout)ql_dx12_vk_layout_destroy(owner->sampled_layout);
        HeapFree(GetProcessHeap(), 0, owner);
        return pipeline_result(status);
    }
    if (pipeline == VK_NULL_HANDLE) {
        if(owner->sampled_layout)ql_dx12_vk_layout_destroy(owner->sampled_layout);
        HeapFree(GetProcessHeap(), 0, owner);
        return E_FAIL;
    }
    owner->vertices.bindings=binding_mask;
    for(uint32_t i=0;i<input->count;++i) {
        const QLDX12_NATIVE_VERTEX_ELEMENT *element=&input->elements[i];uint32_t bytes;
        bytes=vertex_format_bytes(element->format);
        const uint32_t alignment=vertex_alignment(bytes);if(owner->vertices.alignment[element->slot]<alignment)owner->vertices.alignment[element->slot]=alignment;
        const uint32_t end=element->offset+bytes;if(owner->vertices.bytes[element->slot]<end)owner->vertices.bytes[element->slot]=end;
        if(element->input_class)owner->vertices.instances|=1u<<element->slot;
    }
    // The unique Rust pipeline root lease retains this exact layout owner.
    const uintptr_t effective_layout=owner->sampled_layout?owner->sampled_layout:layout_handle;
    checked=ql_dx12_vk_layout_constants(effective_layout,device,&owner->root_layout,&owner->root_words);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_null_cbv(layout_handle,device,&owner->null_cbv);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_uniform_set(effective_layout,device,&owner->uniform_layout,&owner->uniform_bindings);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_resource_counts(effective_layout,device,owner->descriptor_counts);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_storage_image_count(effective_layout,device,&owner->storage_image_count);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_texel_count(effective_layout,device,&owner->texel_count);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_storage_texel_count(effective_layout,device,&owner->storage_texel_count);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_bounds(effective_layout,device,&owner->bounds_layout);
    if(SUCCEEDED(checked))checked=ql_dx12_vk_layout_static_sampler_set(effective_layout,device,&owner->static_sampler_set);
    if(FAILED(checked)){owner->destroy(device,pipeline,NULL);if(owner->sampled_layout)ql_dx12_vk_layout_destroy(owner->sampled_layout);HeapFree(GetProcessHeap(),0,owner);return checked;}
    owner->device = device;
    owner->pipeline = pipeline;
    if(geometry_handle)ql_dx12_vk_shader_stream_output(geometry_handle,device,&owner->stream_output_mask);
    owner->depth_format=depth_format_vk;owner->samples=sample_count;owner->topology_class=topology_class;owner->input_topology=input_topology;owner->geometry=geometry_handle!=0;owner->patch_points=patch_points;
    for (UINT i = 0; i < mrt->count; ++i)
        if (mrt->blends[i].enabled) owner->blend_mask |= 1u << i;
    owner->color_count=mrt->count;memcpy(owner->color_formats,color_formats,mrt->count*sizeof(*color_formats));
    for(UINT stage=0;stage<5;++stage)if(shader_handles[stage])owner->shader_comments[stage]=ql_dx12_vk_shader_comment_retain(original_shader_handles[stage],device);
    if(cache_capture && owner->stream_output_mask){
        struct capture_recipe *recipe=HeapAlloc(GetProcessHeap(),HEAP_ZERO_MEMORY,sizeof(*recipe));
        if(!recipe){ql_dx12_vk_graphics_pipeline_destroy((uintptr_t)owner);return E_OUTOFMEMORY;}
        recipe->get=get;recipe->physical=physical;recipe->format=format_properties;recipe->layout=layout_handle;
        recipe->shaders[0]=vertex_handle;recipe->shaders[1]=pixel_handle;recipe->shaders[2]=geometry_handle;recipe->shaders[3]=hull_handle;recipe->shaders[4]=domain_handle;
        recipe->points=patch_points;recipe->render_format=render_target_format;recipe->depth=depth_format;recipe->samples=sample_count;recipe->maximum=maximum_targets;recipe->coverage=coverage;recipe->sample_mask=sample_bits;recipe->topology=topology_class;recipe->independent=independent_blend;
        if(divisors)recipe->divisors=*divisors;
        recipe->fixed=*plan;recipe->blend=*blend_plan;recipe->input=*input;recipe->limits=*limits;recipe->mrt=*mrt;
        for(UINT i=0;i<5;++i)if(recipe->shaders[i])ql_dx12_vk_shader_retain(recipe->shaders[i]);owner->capture_recipe=recipe;
    }
    *output = (uintptr_t)owner;
    return S_OK;
}

HRESULT ql_dx12_vk_graphics_pipeline_create_cached(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    uintptr_t layout_handle, uintptr_t vertex_handle, uintptr_t pixel_handle,uintptr_t geometry_handle,uintptr_t hull_handle,uintptr_t domain_handle,UINT patch_points,
    uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count, const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, const VkPhysicalDeviceLimits *limits, const QLDX12_NATIVE_MRT_PLAN *mrt, uint32_t maximum_targets, BOOL independent_blend, BOOL coverage, uint32_t sample_bits, uint32_t topology_class,BOOL cache_capture,const QLDX12_VERTEX_DIVISOR_CAPS *divisors,const void *initial,SIZE_T bytes,uintptr_t *output){
    if(!output)return E_INVALIDARG;
    struct ql_pipeline_cache cache={0};HRESULT status=ql_pipeline_cache_prepare(device,get,initial,bytes,&cache);
    if(FAILED(status))return status;
    status=graphics_pipeline_create_impl(device,cache.value,get,physical,format_properties,layout_handle,vertex_handle,pixel_handle,geometry_handle,hull_handle,domain_handle,patch_points,render_target_format,depth_format,sample_count,plan,blend_plan,input,limits,mrt,maximum_targets,independent_blend,coverage,sample_bits,topology_class,cache_capture,divisors,output);
    if(SUCCEEDED(status))((struct graphics_owner*)*output)->cache=cache;else ql_pipeline_cache_destroy(&cache);
    return status;
}
static HRESULT graphics_pipeline_create(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    uintptr_t layout_handle, uintptr_t vertex_handle, uintptr_t pixel_handle,uintptr_t geometry_handle,uintptr_t hull_handle,uintptr_t domain_handle,UINT patch_points,
    uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count, const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, const VkPhysicalDeviceLimits *limits, const QLDX12_NATIVE_MRT_PLAN *mrt, uint32_t maximum_targets, BOOL independent_blend, BOOL coverage, uint32_t sample_bits, uint32_t topology_class,BOOL cache_capture,const QLDX12_VERTEX_DIVISOR_CAPS *divisors,uintptr_t *output){return ql_dx12_vk_graphics_pipeline_create_cached(device,get,physical,format_properties,layout_handle,vertex_handle,pixel_handle,geometry_handle,hull_handle,domain_handle,patch_points,render_target_format,depth_format,sample_count,plan,blend_plan,input,limits,mrt,maximum_targets,independent_blend,coverage,sample_bits,topology_class,cache_capture,divisors,NULL,0,output);}

HRESULT ql_dx12_vk_graphics_pipeline_create(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    uintptr_t layout_handle, uintptr_t vertex_handle, uintptr_t pixel_handle,
    uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count, const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, const VkPhysicalDeviceLimits *limits, uintptr_t *output)
{
    if(!blend_plan)return E_INVALIDARG;
    QLDX12_NATIVE_MRT_PLAN mrt={0};mrt.count=1;mrt.formats[0]=render_target_format;mrt.blends[0]=*blend_plan;
    return graphics_pipeline_create(device,get,physical,format_properties,layout_handle,vertex_handle,pixel_handle,0,0,0,0,
        render_target_format,depth_format,sample_count,plan,blend_plan,input,limits,&mrt,1,FALSE,FALSE,UINT32_MAX,3,TRUE,NULL,output);
}
HRESULT ql_dx12_vk_mrt_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,uintptr_t layout_handle,uintptr_t vertex_handle,uintptr_t pixel_handle,
    uint32_t depth_format,uint32_t sample_count,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
    const QLDX12_NATIVE_INPUT_LAYOUT *input,const VkPhysicalDeviceLimits *limits,uint32_t maximum_targets,BOOL independent_blend,uintptr_t *output)
{
    if(!mrt || mrt->count<2 || mrt->count>8)return E_INVALIDARG;
    return graphics_pipeline_create(device,get,physical,format_properties,layout_handle,vertex_handle,pixel_handle,0,0,0,0,
        mrt->formats[0],depth_format,sample_count,plan,&mrt->blends[0],input,limits,mrt,maximum_targets,independent_blend,FALSE,UINT32_MAX,3,TRUE,NULL,output);
}

HRESULT ql_dx12_vk_coverage_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,uintptr_t layout_handle,uintptr_t vertex_handle,uintptr_t pixel_handle,
    uint32_t depth_format,uint32_t sample_count,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,
    const QLDX12_NATIVE_INPUT_LAYOUT *input,const VkPhysicalDeviceLimits *limits,uint32_t maximum_targets,BOOL independent_blend,uintptr_t *output)
{
    if(!mrt || (!mrt->count && !depth_format) || mrt->count>8)return E_INVALIDARG;
    return graphics_pipeline_create(device,get,physical,format_properties,layout_handle,vertex_handle,pixel_handle,0,0,0,0,
        mrt->formats[0],depth_format,sample_count,plan,&mrt->blends[0],input,limits,mrt,maximum_targets,independent_blend,TRUE,UINT32_MAX,3,TRUE,NULL,output);
}

void ql_dx12_vk_graphics_pipeline_destroy(uintptr_t handle)
{
    struct graphics_owner *owner = (void *)handle;

    if (owner) {
        ql_pipeline_cache_destroy(&owner->cache);
        for(UINT stage=0;stage<5;++stage)ql_dx12_shader_comment_release(owner->shader_comments[stage]);
        for(UINT mask=0;mask<16;++mask){uintptr_t child=atomic_load_explicit(&owner->capture_variants[mask],memory_order_acquire);if(child)ql_dx12_vk_graphics_pipeline_destroy(child);}
        if(owner->capture_recipe){for(UINT i=0;i<5;++i)if(owner->capture_recipe->shaders[i])ql_dx12_vk_shader_destroy(owner->capture_recipe->shaders[i]);HeapFree(GetProcessHeap(),0,owner->capture_recipe);}
        owner->destroy(owner->device, owner->pipeline, NULL);
        if(owner->sampled_layout)ql_dx12_vk_layout_destroy(owner->sampled_layout);
        HeapFree(GetProcessHeap(), 0, owner);
    }
}

HRESULT ql_dx12_vk_graphics_pipeline_view(uintptr_t handle, VkDevice expected, VkPipeline *output)
{
    struct graphics_owner *owner = (void *)handle;

    if (!owner || !output || expected == VK_NULL_HANDLE || owner->device != expected) {
        return E_INVALIDARG;
    }
    *output = owner->pipeline;
    return S_OK;
}

HRESULT ql_dx12_vk_graphics_pipeline_vertex_inputs(uintptr_t handle,VkDevice device,QLDX12_GRAPHICS_VERTEX_INPUTS *inputs)
{
    const struct graphics_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !inputs)return E_INVALIDARG;
    *inputs=owner->vertices;return S_OK;
}

HRESULT ql_dx12_vk_graphics_root_view(uintptr_t handle,VkDevice expected,VkPipelineLayout *layout,uint32_t *words)
{
    struct graphics_owner *owner=(void*)handle;
    if(!owner || owner->device!=expected || !layout || !words)return E_INVALIDARG;
    *layout=owner->root_layout;*words=owner->root_words;return S_OK;
}

HRESULT ql_dx12_vk_graphics_null_cbv(uintptr_t handle,VkDevice expected,uintptr_t *buffer)
{struct graphics_owner *owner=(void*)handle;if(!owner || owner->device!=expected || !buffer)return E_INVALIDARG;*buffer=owner->null_cbv;return S_OK;}

HRESULT ql_dx12_vk_graphics_uniform_layout(uintptr_t handle,VkDevice expected,VkDescriptorSetLayout *output,uint32_t *bindings){
    struct graphics_owner *owner=(void*)handle;if(!owner || owner->device!=expected || !output || !bindings)return E_INVALIDARG;*output=owner->uniform_layout;*bindings=owner->uniform_bindings;return S_OK;
}

BOOL ql_dx12_vk_graphics_requires_blend(uintptr_t pipeline, uint32_t target)
{
    const struct graphics_owner *owner = (const void *)pipeline;
    return (owner->blend_mask & (1u << target)) != 0;
}

HRESULT ql_dx12_vk_graphics_attachments(uintptr_t handle,VkDevice expected,uint32_t *count,VkFormat formats[8],VkFormat *depth,uint32_t *samples)
{
    const struct graphics_owner *owner=(const void*)handle;
    if(!owner || owner->device!=expected || !count || !formats || !depth || !samples)return E_INVALIDARG;
    *count=owner->color_count;memcpy(formats,owner->color_formats,sizeof(owner->color_formats));*depth=owner->depth_format;*samples=owner->samples;return S_OK;
}

HRESULT ql_dx12_vk_masked_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
 PFN_vkGetPhysicalDeviceFormatProperties2 format,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,UINT depth,UINT samples,
 const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,
 const VkPhysicalDeviceLimits *limits,UINT maximum_targets,BOOL independent,BOOL coverage,UINT sample_mask,uintptr_t *output)
{if(!mrt || (!mrt->count && !depth) || mrt->count>8 || coverage<0 || coverage>1)return E_INVALIDARG;
 return graphics_pipeline_create(device,get,physical,format,layout,vertex,pixel,0,0,0,0,mrt->formats[0],depth,samples,plan,&mrt->blends[0],input,limits,mrt,maximum_targets,independent,coverage,sample_mask,3,TRUE,NULL,output);}

HRESULT ql_dx12_vk_primitive_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
 PFN_vkGetPhysicalDeviceFormatProperties2 format,uintptr_t layout,uintptr_t vertex,uintptr_t pixel,UINT depth,UINT samples,
 const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,
 const VkPhysicalDeviceLimits *limits,UINT maximum_targets,BOOL independent,BOOL coverage,UINT sample_mask,UINT topology_class,uintptr_t *output)
{if(!mrt || (!mrt->count && !depth) || mrt->count>8 || coverage<0 || coverage>1)return E_INVALIDARG;
 return graphics_pipeline_create(device,get,physical,format,layout,vertex,pixel,0,0,0,0,mrt->formats[0],depth,samples,plan,&mrt->blends[0],input,limits,mrt,maximum_targets,independent,coverage,sample_mask,topology_class,TRUE,NULL,output);}
HRESULT ql_dx12_vk_graphics_topology_class(uintptr_t handle,VkDevice device,UINT *output){
 const struct graphics_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !output)return E_INVALIDARG;*output=owner->topology_class;return S_OK;}

HRESULT ql_dx12_vk_graphics_descriptor_counts(uintptr_t handle,VkDevice device,uint32_t counts[4]){
    const struct graphics_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !counts)return E_INVALIDARG;
    CopyMemory(counts,owner->descriptor_counts,sizeof(owner->descriptor_counts));return S_OK;
}

HRESULT ql_dx12_vk_graphics_bounds(uintptr_t handle,VkDevice device,VkDescriptorSetLayout *layout,uint64_t *mask){
 struct graphics_owner *owner=(void*)handle;if(!owner || owner->device!=device || !layout || !mask)return E_INVALIDARG;*layout=owner->bounds_layout;*mask=owner->bounds_mask;return S_OK;
}

HRESULT ql_dx12_vk_geometry_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 format,
 uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,UINT depth,UINT samples,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,const VkPhysicalDeviceLimits *limits,UINT maximum,BOOL independent,BOOL coverage,UINT mask,UINT topology,uintptr_t *output){
 if(!geometry || !mrt || (!mrt->count && !ql_dx12_vk_shader_rasterizer_discard(geometry)))return E_INVALIDARG;
 return graphics_pipeline_create(device,get,physical,format,layout,vertex,pixel,geometry,0,0,0,mrt->formats[0],depth,samples,plan,&mrt->blends[0],input,limits,mrt,maximum,independent,coverage,mask,topology,TRUE,NULL,output);
}

HRESULT ql_dx12_vk_graphics_topology(uintptr_t handle,VkDevice device,UINT topology,VkPrimitiveTopology *output){
 const struct graphics_owner *owner=(void*)handle;if(!owner || owner->device!=device || !output)return E_INVALIDARG;
 if(owner->patch_points){if(topology!=32+owner->patch_points)return E_INVALIDARG;*output=VK_PRIMITIVE_TOPOLOGY_PATCH_LIST;return S_OK;}
 const BOOL adjacency=topology>=10 && topology<=13;
 if(!adjacency && (topology<1 || topology>5))return E_INVALIDARG;
 const UINT category=topology==1?1u:topology<=3 || topology==10 || topology==11?2u:3u;
 const BOOL expected_adjacency=owner->input_topology==VK_PRIMITIVE_TOPOLOGY_LINE_LIST_WITH_ADJACENCY || owner->input_topology==VK_PRIMITIVE_TOPOLOGY_TRIANGLE_LIST_WITH_ADJACENCY;
 if(category!=owner->topology_class || (adjacency && !owner->geometry) || (owner->geometry && adjacency!=expected_adjacency))return E_INVALIDARG;
 *output=(VkPrimitiveTopology)(adjacency?topology-4:topology-1);return S_OK;
}

HRESULT ql_dx12_vk_tessellation_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 format,
 uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT input_points,UINT depth,UINT samples,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,const VkPhysicalDeviceLimits *limits,UINT maximum,BOOL independent,BOOL coverage,UINT mask,uintptr_t *output)
{
 if(!hull || !domain || !mrt || (!mrt->count && !ql_dx12_vk_shader_rasterizer_discard(geometry)))return E_INVALIDARG;
 return graphics_pipeline_create(device,get,physical,format,layout,vertex,pixel,geometry,hull,domain,input_points,mrt->formats[0],depth,samples,plan,&mrt->blends[0],input,limits,mrt,maximum,independent,coverage,mask,4,TRUE,NULL,output);
}

HRESULT ql_dx12_vk_graphics_stream_output(uintptr_t handle,VkDevice device,UINT *mask)
{const struct graphics_owner *owner=(const void*)handle;if(!owner || owner->device!=device || !mask)return E_INVALIDARG;*mask=owner->stream_output_mask;return S_OK;}

BOOL ql_dx12_vk_graphics_rasterizer_discard(uintptr_t handle){const struct graphics_owner *owner=(const void*)handle;return owner && owner->rasterizer_discard;}
UINT ql_dx12_vk_graphics_capture_mask(uintptr_t handle){const struct graphics_owner *owner=(const void*)handle;return owner->stream_output_mask;}

/* Lazily bake only masks that are consumed. The parent PSO and its native
 * lifetime retain every variant; equivalent descriptor layouts remain compatible. */
HRESULT ql_dx12_vk_graphics_capture_view(uintptr_t handle,VkDevice device,UINT mask,VkPipeline *output)
{
 struct graphics_owner *owner=(void*)handle;if(!owner || owner->device!=device || !output || (mask&~owner->stream_output_mask))return E_INVALIDARG;
 if(!mask || mask==owner->stream_output_mask){*output=owner->pipeline;return S_OK;}
 uintptr_t cached=atomic_load_explicit(&owner->capture_variants[mask],memory_order_acquire);
 if(!cached){const struct capture_recipe *r=owner->capture_recipe;if(!r)return E_NOINTERFACE;uintptr_t shader=0,created=0;
  HRESULT status=ql_dx12_vk_shader_capture_variant(r->shaders[2],r->get,mask,&shader);if(FAILED(status))return status;
  status=graphics_pipeline_create(device,r->get,r->physical,r->format,r->layout,r->shaders[0],r->shaders[1],shader,r->shaders[3],r->shaders[4],r->points,r->render_format,r->depth,r->samples,&r->fixed,&r->blend,&r->input,&r->limits,&r->mrt,r->maximum,r->independent,r->coverage,r->sample_mask,r->topology,FALSE,&r->divisors,&created);
  ql_dx12_vk_shader_destroy(shader);if(FAILED(status))return status;
  uintptr_t expected=0;if(atomic_compare_exchange_strong_explicit(&owner->capture_variants[mask],&expected,created,memory_order_release,memory_order_acquire))cached=created;
  else{ql_dx12_vk_graphics_pipeline_destroy(created);cached=expected;}
 }
 return ql_dx12_vk_graphics_pipeline_view(cached,device,output);
}

HRESULT ql_dx12_vk_graphics_descriptor_arrays(uintptr_t handle,VkDevice device,UINT counts[64]){const struct graphics_owner *owner=(void*)handle;if(!owner||owner->device!=device||!counts)return E_INVALIDARG;CopyMemory(counts,owner->array_counts,sizeof(owner->array_counts));return S_OK;}

HRESULT ql_dx12_vk_graphics_storage_image_count(uintptr_t handle,VkDevice device,UINT *count){const struct graphics_owner *owner=(void*)handle;if(!owner||owner->device!=device||!count)return E_INVALIDARG;*count=owner->storage_image_count;return S_OK;}

HRESULT ql_dx12_vk_selected_pipeline_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 format,
 uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT points,UINT depth,UINT samples,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,const VkPhysicalDeviceLimits *limits,UINT maximum,BOOL independent,BOOL coverage,UINT mask,UINT topology,const QLDX12_VERTEX_DIVISOR_CAPS *divisors,uintptr_t *output)
{
    if(!mrt)return E_INVALIDARG;
    return graphics_pipeline_create(device,get,physical,format,layout,vertex,pixel,geometry,hull,domain,points,mrt->formats[0],depth,samples,plan,&mrt->blends[0],input,limits,mrt,maximum,independent,coverage,mask,topology,TRUE,divisors,output);
}

HRESULT ql_dx12_vk_selected_pipeline_create_cached(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 format,
 uintptr_t layout,uintptr_t vertex,uintptr_t pixel,uintptr_t geometry,uintptr_t hull,uintptr_t domain,UINT points,UINT depth,UINT samples,const QLDX12_NATIVE_FIXED_PLAN *plan,const QLDX12_NATIVE_MRT_PLAN *mrt,const QLDX12_NATIVE_INPUT_LAYOUT *input,const VkPhysicalDeviceLimits *limits,UINT maximum,BOOL independent,BOOL coverage,UINT mask,UINT topology,const QLDX12_VERTEX_DIVISOR_CAPS *divisors,const void *initial,SIZE_T bytes,uintptr_t *output)
{
    if(!mrt)return E_INVALIDARG;
    return ql_dx12_vk_graphics_pipeline_create_cached(device,get,physical,format,layout,vertex,pixel,geometry,hull,domain,points,mrt->formats[0],depth,samples,plan,&mrt->blends[0],input,limits,mrt,maximum,independent,coverage,mask,topology,TRUE,divisors,initial,bytes,output);
}

HRESULT ql_dx12_vk_graphics_descriptor_windows(uintptr_t handle,VkDevice device,QLDX12_DESCRIPTOR_WINDOW output[256]){const struct graphics_owner *owner=(void*)handle;if(!owner||owner->device!=device||!output)return E_INVALIDARG;CopyMemory(output,owner->windows,sizeof(owner->windows));return S_OK;}

HRESULT ql_dx12_vk_graphics_pipeline_comment(uintptr_t handle,uint16_t *buffer,SIZE_T *characters){
    const struct graphics_owner *owner=(const void*)handle;
    return owner?ql_dx12_shader_comments(5,owner->shader_comments,buffer,characters):E_INVALIDARG;
}

HRESULT ql_dx12_vk_graphics_pipeline_cache_data(uintptr_t handle,SIZE_T *bytes,void *data){
    const struct graphics_owner *owner=(const void*)handle;return owner?ql_pipeline_cache_data(&owner->cache,bytes,data):E_INVALIDARG;
}

HRESULT ql_dx12_vk_graphics_shader_data(uintptr_t handle,UINT stage,SIZE_T *bytes,void *data){
    const struct graphics_owner *owner=(const void*)handle;const UINT slots[5]={0,3,4,2,1};
    return owner && stage<5 && owner->shader_comments[slots[stage]]?ql_dx12_shader_cache_data(owner->shader_comments[slots[stage]],bytes,data):E_INVALIDARG;
}

HRESULT ql_dx12_vk_graphics_counters(uintptr_t handle,VkDevice device,uint64_t *mask){const struct graphics_owner *owner=(void*)handle;if(!owner||owner->device!=device||!mask)return E_INVALIDARG;*mask=owner->counter_bindings;return S_OK;}

HRESULT ql_dx12_vk_graphics_static_sampler_set(uintptr_t handle,VkDevice device,VkDescriptorSet *set){const struct graphics_owner *o=(void*)handle;if(!o||o->device!=device||!set)return E_INVALIDARG;*set=o->static_sampler_set;return S_OK;}

HRESULT ql_dx12_vk_graphics_texel_count(uintptr_t handle,VkDevice device,UINT *count){const struct graphics_owner *owner=(void*)handle;if(!owner||owner->device!=device||!count)return E_INVALIDARG;*count=owner->texel_count;return S_OK;}
HRESULT ql_dx12_vk_graphics_storage_texel_count(uintptr_t handle,VkDevice device,UINT *count){const struct graphics_owner *owner=(void*)handle;if(!owner||owner->device!=device||!count)return E_INVALIDARG;*count=owner->storage_texel_count;return S_OK;}
