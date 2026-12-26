/* Module: lightning.direct3d12_umd.backend_image
 * Purpose: Create, query and bind an actual standalone optimal color image.
 * Created: 2026-10-24
 * Architecture: Thin genuine Vulkan boundary. Rust owns allocation admission,
 * memory-type choice, quotas, registry tokens and GPU-use retention.
 */
#include "backend_image.h"
#include "backend_buffer.h"
#include <vulkan/vulkan_win32.h>
#include <stdatomic.h>
_Static_assert(VK_HEADER_VERSION == 335, "pinned official Vulkan headers");

VkFormat ql_dx12_vk_color_format(uint32_t format)
{
    switch(format){
#define QL_COLOR_FORMAT_CASE(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case dxgi:return vk;
        QLDX12_NATIVE_COLOR_FORMATS(QL_COLOR_FORMAT_CASE)
        QLDX12_NATIVE_BGRX_FORMATS(QL_COLOR_FORMAT_CASE)
#undef QL_COLOR_FORMAT_CASE
        default:return VK_FORMAT_UNDEFINED;
    }
}
/* Core uncompressed compatibility classes retain their full texel bit size. */
VkFormat ql_dx12_vk_uint_clear_format(VkFormat format){
    uint32_t bytes=0;switch(format){
#define QL_UINT_CLEAR_BYTES(dxgi,vk,size,scalar,group,channels,bits,encoding) case vk:if(encoding!=5 && dxgi!=65 && dxgi!=67 && dxgi!=85 && dxgi!=86)bytes=size;break;
        QLDX12_NATIVE_COLOR_FORMATS(QL_UINT_CLEAR_BYTES)
#undef QL_UINT_CLEAR_BYTES
        default:break;
    }
    switch(bytes){case 1:return VK_FORMAT_R8_UINT;case 2:return VK_FORMAT_R16_UINT;case 4:return VK_FORMAT_R32_UINT;case 8:return VK_FORMAT_R32G32_UINT;case 16:return VK_FORMAT_R32G32B32A32_UINT;default:return VK_FORMAT_UNDEFINED;}
}
uint32_t ql_dx12_vk_color_scalar(VkFormat format)
{
    switch(format){
#define QL_COLOR_SCALAR_CASE(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return scalar;
        QLDX12_NATIVE_COLOR_FORMATS(QL_COLOR_SCALAR_CASE)
#undef QL_COLOR_SCALAR_CASE
        default:return 3;
    }
}

uint32_t ql_dx12_vk_color_component_bits(VkFormat format,uint32_t component)
{
    switch(format){
#define QL_COLOR_BITS_CASE(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return dxgi==85&&component==1?6:dxgi==86&&component==3?1:dxgi==26&&component==2?10:bits==10&&component==3?2:bits;
        QLDX12_NATIVE_COLOR_FORMATS(QL_COLOR_BITS_CASE)
#undef QL_COLOR_BITS_CASE
        default:return 32;
    }
}

VkFormat ql_dx12_vk_image_format(uint32_t format)
{
    if(ql_dx12_packed_rgb(format))return VK_FORMAT_R8G8B8A8_UNORM;
    if(ql_dx12_rgb32(format))return format==7?VK_FORMAT_R32G32B32A32_UINT:format==8?VK_FORMAT_R32G32B32A32_SINT:VK_FORMAT_R32G32B32A32_SFLOAT;
    if (format == 39 || format == QLDX12_NI_IMAGE_FORMAT_D32) return VK_FORMAT_D32_SFLOAT;
    if (format == 53 || format == QLDX12_NI_IMAGE_FORMAT_D16) return VK_FORMAT_D16_UNORM;
    if (format == 44 || format == QLDX12_NI_IMAGE_FORMAT_D24S8) return VK_FORMAT_D24_UNORM_S8_UINT;
    if (format == 19 || format == QLDX12_NI_IMAGE_FORMAT_D32S8) return VK_FORMAT_D32_SFLOAT_S8_UINT;
    switch(format){
#define QL_BLOCK_IMAGE_CASE(dxgi,vk,bytes,group) case dxgi:return vk;
        QLDX12_NATIVE_BLOCK_FORMATS(QL_BLOCK_IMAGE_CASE)
        QLDX12_NATIVE_TYPELESS_BLOCK_FORMATS(QL_BLOCK_IMAGE_CASE)
        QLDX12_NATIVE_TYPELESS_COLOR_FORMATS(QL_BLOCK_IMAGE_CASE)
#undef QL_BLOCK_IMAGE_CASE
        default:return ql_dx12_vk_color_format(format);
    }
}

VkFormat ql_dx12_vk_image_request_format(uint32_t format,uint32_t usage){
    if(usage!=QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER){
        if(format==39)return VK_FORMAT_R32_SFLOAT;
        if(format==53)return VK_FORMAT_R16_SFLOAT;
    }
    return ql_dx12_vk_image_format(format);
}

VkFormat ql_dx12_vk_uint_copy_format(VkFormat format){if(format==VK_FORMAT_A8_UNORM_KHR)return VK_FORMAT_UNDEFINED;switch(ql_dx12_vk_copy_element_bytes(format)){case 1:return VK_FORMAT_R8_UINT;case 2:return VK_FORMAT_R16_UINT;case 4:return VK_FORMAT_R32_UINT;case 8:return VK_FORMAT_R32G32_UINT;case 16:return VK_FORMAT_R32G32B32A32_UINT;default:return VK_FORMAT_UNDEFINED;}}

struct image_owner {
    atomic_uint references;
    QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION shared;
    BOOL external,bound,requires_dedicated,inherited_heap,sparse;
    VkExtent3D sparse_granularity;uint64_t sparse_tiles;
    uintptr_t heap_owner;uint64_t heap_offset,alignment;uint32_t memory_type_bits;
    enum {IMAGE_NEW,IMAGE_RELEASED,IMAGE_UNCERTAIN} external_state;
    VkDevice device;
    VkImage image;
    VkDeviceMemory memory;
    VkDeviceSize required_size;
    VkExtent2D extent;
    VkFormat format;
    VkImageViewType view_type;
    uint32_t array_layers;
    uint32_t depth;
    uint32_t samples;
    uint32_t mip_levels;
    BOOL is_volume;
    BOOL cube_compatible;
    BOOL blendable;
    BOOL sampled,storage,mutable_bc,mutable_color,rgb32,bgrx;
    VkImageTiling tiling;VkImageUsageFlags usage;
    VkPhysicalDevice physical;
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties;
    VkImageAspectFlags aspect;
    PFN_vkDestroyImage destroy;
    PFN_vkFreeMemory free_memory;
    PFN_vkAllocateMemory allocate;
    PFN_vkBindImageMemory bind;
    PFN_vkGetMemoryWin32HandleKHR export_memory;
};

static HRESULT result(VkResult status)
{
    if (status == VK_SUCCESS) {
        return S_OK;
    }
    if (status == VK_ERROR_DEVICE_LOST) {
        return DXGI_ERROR_DEVICE_REMOVED;
    }
    if (status == VK_ERROR_OUT_OF_HOST_MEMORY || status == VK_ERROR_OUT_OF_DEVICE_MEMORY) {
        return E_OUTOFMEMORY;
    }
    return status == VK_ERROR_FORMAT_NOT_SUPPORTED ? E_NOINTERFACE : E_FAIL;
}

void ql_dx12_image_destroy(uintptr_t handle)
{
    struct image_owner *owner = (void *)handle;

    if (!owner) {
        return;
    }
    if(atomic_fetch_sub_explicit(&owner->references,1,memory_order_acq_rel)!=1)return;
    if (owner->image != VK_NULL_HANDLE) {
        owner->destroy(owner->device, owner->image, NULL);
    }
    if(owner->heap_owner)ql_dx12_buffer_destroy(owner->heap_owner);
    else if (owner->memory != VK_NULL_HANDLE) {
        owner->free_memory(owner->device, owner->memory, NULL);
    }
    HeapFree(GetProcessHeap(), 0, owner);
}

enum external_image_mode {IMAGE_LOCAL,IMAGE_EXPORT,IMAGE_IMPORT,IMAGE_HEAP,IMAGE_SHARED_HEAP,IMAGE_SPARSE,IMAGE_SHARED_SPARSE};
static HRESULT prepare_image_mode(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,
    PFN_vkGetPhysicalDeviceFormatProperties2,PFN_vkGetPhysicalDeviceImageFormatProperties2,
    const QLDX12_NATIVE_IMAGE_REQUEST *,uint32_t,enum external_image_mode,
    const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *,uintptr_t *,QLDX12_BUFFER_REQUIREMENTS *,uint64_t[4]);
HRESULT ql_dx12_image_prepare(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties,const QLDX12_NATIVE_IMAGE_REQUEST *request,BOOL shared,uintptr_t *output,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4]) {
    return ql_dx12_image_prepare_mips(device,get,physical,format_properties,image_properties,request,1,shared,output,requirements,linear);
}
uint32_t ql_dx12_image_mip_levels(uintptr_t handle){return ((const struct image_owner*)handle)->mip_levels;}
HRESULT ql_dx12_image_prepare_mips(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties,
    const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mip_levels, BOOL shared, uintptr_t *output,
    QLDX12_BUFFER_REQUIREMENTS *requirements, uint64_t linear[4])
{ return prepare_image_mode(device,get,physical,format_properties,image_properties,request,mip_levels,
    shared?IMAGE_EXPORT:IMAGE_LOCAL,NULL,output,requirements,linear); }
static HRESULT prepare_image_mode(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties,
    const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mip_levels,enum external_image_mode mode,
    const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *import,uintptr_t *output,
    QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4])
{
    const BOOL shared=mode==IMAGE_EXPORT || mode==IMAGE_IMPORT || mode==IMAGE_SHARED_HEAP || mode==IMAGE_SHARED_SPARSE;
    const BOOL sparse=mode==IMAGE_SPARSE || mode==IMAGE_SHARED_SPARSE;
    const BOOL heap_image=mode==IMAGE_HEAP || mode==IMAGE_SHARED_HEAP || sparse;
    struct image_owner *owner;
    PFN_vkCreateImage create;
    PFN_vkGetImageMemoryRequirements2 get_requirements;
    VkFormatProperties2 format = {0};
    VkPhysicalDeviceImageFormatInfo2 query = {0};
    VkImageFormatProperties2 supported = {0};
    VkImageCreateInfo info = {0};
    VkPhysicalDeviceExternalImageFormatInfo share_query = {0};
    VkExternalImageFormatProperties share_properties = {0};
    VkExternalMemoryImageCreateInfo share_create = {0};
    VkImage image = VK_NULL_HANDLE;
    VkImageMemoryRequirementsInfo2 memory_query = {0};
    VkMemoryDedicatedRequirements dedicated = {0};
    VkMemoryRequirements2 memory = {0};
    QLDX12_BUFFER_REQUIREMENTS observed = {0};
    VkResult status;
    VkFormatFeatureFlags required = VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT |
        VK_FORMAT_FEATURE_TRANSFER_SRC_BIT | VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
    VkImageUsageFlags usage = VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT |
        VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;

    if (device == VK_NULL_HANDLE || !get || physical == VK_NULL_HANDLE || !request ||
        !output || !requirements || !linear || !mip_levels || !request->width || !request->height ||
        !request->depth || !request->array_layers || !request->sample_count ||
        (request->sample_count&(request->sample_count-1)) || request->sample_count>VK_SAMPLE_COUNT_64_BIT ||
        (request->resource_type!=QLDX12_NI_IMAGE_RESOURCE_TEXTURE2D && request->sample_count!=1)) {
        return E_INVALIDARG;
    }
    UINT dimension=request->width;if(request->height>dimension)dimension=request->height;if(request->depth>dimension)dimension=request->depth;
    UINT maximum_mips=1;while(dimension>1){dimension>>=1;++maximum_mips;}if(mip_levels>maximum_mips)return E_INVALIDARG;
    const VkFormat color_format = ql_dx12_vk_image_request_format(request->format,request->usage);
    if(ql_dx12_converted_texture(request->format) && request->linear_layout)return E_NOINTERFACE;
    if(ql_dx12_packed_rgb(request->format) && (request->width%2 || request->sample_count!=1 || request->usage!=QLDX12_NI_IMAGE_USAGE_SAMPLED_TRANSFER))return E_INVALIDARG;
    const BOOL compressed=ql_dx12_block_bytes(request->format)!=0;
    if(compressed && (request->usage!=QLDX12_NI_IMAGE_USAGE_SAMPLED_TRANSFER || request->resource_type==QLDX12_NI_IMAGE_RESOURCE_TEXTURE1D || request->sample_count!=1 || request->linear_layout || request->width%4 || request->height%4))return E_INVALIDARG;
    const BOOL stencil = request->format == 19 || request->format == 44 || request->format == QLDX12_NI_IMAGE_FORMAT_D24S8 || request->format == QLDX12_NI_IMAGE_FORMAT_D32S8;
    const BOOL depth = stencil || ((request->format==53 || request->format==39) && request->usage==QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER) || request->format == QLDX12_NI_IMAGE_FORMAT_D32 || request->format == QLDX12_NI_IMAGE_FORMAT_D16;
    BOOL storage=FALSE;
    if (request->usage==QLDX12_NI_IMAGE_USAGE_SAMPLED_TRANSFER && !depth) {
        required=VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT|VK_FORMAT_FEATURE_TRANSFER_SRC_BIT|VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
        usage=VK_IMAGE_USAGE_SAMPLED_BIT|VK_IMAGE_USAGE_TRANSFER_SRC_BIT|VK_IMAGE_USAGE_TRANSFER_DST_BIT;
        // Converted RGBA8 backing uses the established native color idle layout;
        // logical packed formats still admit no application RTV or UAV.
        if(ql_dx12_packed_rgb(request->format)){usage|=VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;required|=VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT;}
    }else if (request->usage != (depth ? QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER : QLDX12_NI_IMAGE_USAGE_RENDER_TARGET_TRANSFER)) return E_INVALIDARG;
    if (depth) {
        required = VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_FORMAT_FEATURE_TRANSFER_SRC_BIT | VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
        usage = VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT | VK_IMAGE_USAGE_TRANSFER_DST_BIT;
    }
    if ((request->linear_layout && mip_levels!=1) || (mip_levels!=1 && request->sample_count!=1)) return E_NOINTERFACE;
    if (request->linear_layout && (request->sample_count != 1 || stencil)) return E_NOINTERFACE;
    const VkImageTiling tiling = request->linear_layout ? VK_IMAGE_TILING_LINEAR : VK_IMAGE_TILING_OPTIMAL;
    VkImageType image_type;
    VkImageViewType view_type;
    VkImageCreateFlags flags = 0;

    switch (request->resource_type) {
    case QLDX12_NI_IMAGE_RESOURCE_TEXTURE1D:
        if (request->height != 1) {
            return E_INVALIDARG;
        }
        image_type = VK_IMAGE_TYPE_1D;
        view_type = VK_IMAGE_VIEW_TYPE_1D;
        break;
    case QLDX12_NI_IMAGE_RESOURCE_TEXTURE2D:
        image_type = VK_IMAGE_TYPE_2D;
        view_type = VK_IMAGE_VIEW_TYPE_2D;
        if(request->sample_count==1 && !request->linear_layout && request->width==request->height && request->array_layers>=6)
            flags=VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT;
        break;
    case QLDX12_NI_IMAGE_RESOURCE_TEXTURE3D:
        if (request->array_layers != 1 || depth) {
            return E_INVALIDARG;
        }
        image_type = VK_IMAGE_TYPE_3D;
        view_type = VK_IMAGE_VIEW_TYPE_2D;
        flags = compressed ? 0 : VK_IMAGE_CREATE_2D_ARRAY_COMPATIBLE_BIT;
        break;
    default:
        return E_INVALIDARG;
    }

    if(sparse){
        if((image_type!=VK_IMAGE_TYPE_2D&&image_type!=VK_IMAGE_TYPE_3D) || request->sample_count!=1 || request->linear_layout || stencil || ql_dx12_converted_texture(request->format))return E_NOINTERFACE;
        flags|=VK_IMAGE_CREATE_SPARSE_BINDING_BIT|VK_IMAGE_CREATE_SPARSE_RESIDENCY_BIT|VK_IMAGE_CREATE_SPARSE_ALIASED_BIT;
    }else if(heap_image)flags|=VK_IMAGE_CREATE_ALIAS_BIT;
    if(ql_dx12_block_typeless(request->format)||(!depth && ql_dx12_color_typeless(request->format)))flags|=VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    if (color_format == VK_FORMAT_UNDEFINED || !request->depth ||
        (image_type != VK_IMAGE_TYPE_3D && request->depth != 1)) {
        return E_INVALIDARG;
    }
    if (!format_properties || !image_properties) {
        return E_NOINTERFACE;
    }
    format.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2;
    format_properties(physical, color_format, &format);

    VkFormatFeatureFlags features = request->linear_layout ? format.formatProperties.linearTilingFeatures :
        format.formatProperties.optimalTilingFeatures;
    if ((features & required) != required) {
        return E_NOINTERFACE;
    }
    const VkImageUsageFlags base_usage=usage;
    const VkImageCreateFlags base_flags=flags;
    if (features & VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT)
        usage |= VK_IMAGE_USAGE_SAMPLED_BIT;
    if(!depth && !compressed && !ql_dx12_packed_rgb(request->format) && !ql_dx12_bgrx(request->format) && color_format!=VK_FORMAT_E5B9G9R9_UFLOAT_PACK32 && request->sample_count==1 && (features&VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT)){storage=TRUE;usage|=VK_IMAGE_USAGE_STORAGE_BIT;}
    if(storage)flags|=VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    if(!depth && !compressed && request->sample_count>1 && (features&VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT)){
        usage|=VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;flags|=VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
    }
    if(import){
        VkImageUsageFlags allowed=base_usage|VK_IMAGE_USAGE_SAMPLED_BIT;
        if(!depth && !compressed && !ql_dx12_packed_rgb(request->format) && !ql_dx12_bgrx(request->format) && color_format!=VK_FORMAT_E5B9G9R9_UFLOAT_PACK32 && request->sample_count==1)allowed|=VK_IMAGE_USAGE_STORAGE_BIT;
        if(!depth && !compressed && request->sample_count>1)allowed|=VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
        if(import->vk_format!=(UINT)color_format || (import->vk_usage&base_usage)!=base_usage || (import->vk_usage&~allowed))return E_INVALIDARG;
        usage=import->vk_usage;storage=(usage&VK_IMAGE_USAGE_STORAGE_BIT)!=0;
        flags=base_flags;
        if(storage || (!depth && !compressed && request->sample_count>1 && (usage&VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)))flags|=VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT;
        if(import->vk_flags!=flags)return E_INVALIDARG;
        VkFormatFeatureFlags needed=VK_FORMAT_FEATURE_TRANSFER_SRC_BIT|VK_FORMAT_FEATURE_TRANSFER_DST_BIT;
        if(usage&VK_IMAGE_USAGE_SAMPLED_BIT)needed|=VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT;
        if(usage&VK_IMAGE_USAGE_STORAGE_BIT)needed|=VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT;
        if(usage&VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT)needed|=VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT;
        if(usage&VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT)needed|=VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT;
        if((features&needed)!=needed)return E_NOINTERFACE;
    }
    query.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2;
    query.format = color_format;
    query.type = image_type;
    query.tiling = tiling;
    query.usage = usage;
    query.flags = flags;
    supported.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2;
    if (shared) {
        share_query.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_EXTERNAL_IMAGE_FORMAT_INFO;
        share_query.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
        query.pNext = &share_query;
        share_properties.sType = VK_STRUCTURE_TYPE_EXTERNAL_IMAGE_FORMAT_PROPERTIES;
        supported.pNext = &share_properties;
    }
    status = image_properties(physical, &query, &supported);

    if (status != VK_SUCCESS) {
        return result(status);
    }
    if (shared &&
        (!(share_properties.externalMemoryProperties.externalMemoryFeatures & (mode==IMAGE_IMPORT?VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT:VK_EXTERNAL_MEMORY_FEATURE_EXPORTABLE_BIT)) ||
         !(share_properties.externalMemoryProperties.compatibleHandleTypes & VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT))) {
        return E_NOINTERFACE;
    }
    if (heap_image && shared &&
        ((share_properties.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_DEDICATED_ONLY_BIT) ||
         !(share_properties.externalMemoryProperties.externalMemoryFeatures & VK_EXTERNAL_MEMORY_FEATURE_IMPORTABLE_BIT))) return E_NOINTERFACE;
    if (supported.imageFormatProperties.maxExtent.width < request->width ||
        supported.imageFormatProperties.maxExtent.height < request->height ||
        supported.imageFormatProperties.maxExtent.depth < request->depth ||
        supported.imageFormatProperties.maxMipLevels < mip_levels ||
        !request->array_layers || supported.imageFormatProperties.maxArrayLayers < request->array_layers ||
        !(supported.imageFormatProperties.sampleCounts & request->sample_count) ||
        supported.imageFormatProperties.maxResourceSize == 0) {
        return E_NOINTERFACE;
    }
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));

    if (!owner) {
        return E_OUTOFMEMORY;
    }
    atomic_init(&owner->references,1);
    owner->device = device;
    owner->external=shared;owner->sparse=sparse;
    owner->destroy = (PFN_vkDestroyImage)(uintptr_t)get(device, "vkDestroyImage");
    owner->free_memory = (PFN_vkFreeMemory)(uintptr_t)get(device, "vkFreeMemory");
    owner->allocate = (PFN_vkAllocateMemory)(uintptr_t)get(device, "vkAllocateMemory");
    owner->bind = (PFN_vkBindImageMemory)(uintptr_t)get(device, "vkBindImageMemory");
    create = (PFN_vkCreateImage)(uintptr_t)get(device, "vkCreateImage");
    get_requirements = (PFN_vkGetImageMemoryRequirements2)(uintptr_t)get(device,
        "vkGetImageMemoryRequirements2");

    if (!owner->destroy || !owner->free_memory || !owner->allocate || !owner->bind ||
        !create || !get_requirements) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_NOINTERFACE;
    }
    info.sType = VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO;
    info.imageType = image_type;
    info.flags = flags;
    info.format = color_format;
    info.extent.width = request->width;
    info.extent.height = request->height;
    info.extent.depth = request->depth;
    info.mipLevels = mip_levels;
    info.arrayLayers = request->array_layers;
    info.samples = (VkSampleCountFlagBits)request->sample_count;
    info.tiling = tiling;
    info.usage = usage;
    info.sharingMode = VK_SHARING_MODE_EXCLUSIVE;
    info.initialLayout = VK_IMAGE_LAYOUT_UNDEFINED;
    if (shared) {
        if(mode==IMAGE_EXPORT){
        owner->export_memory = (PFN_vkGetMemoryWin32HandleKHR)(uintptr_t)get(device, "vkGetMemoryWin32HandleKHR");
        if (!owner->export_memory) {
            HeapFree(GetProcessHeap(), 0, owner);
            return E_NOINTERFACE;
        }
        }
        share_create.sType = VK_STRUCTURE_TYPE_EXTERNAL_MEMORY_IMAGE_CREATE_INFO;
        share_create.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
        info.pNext = &share_create;
    }
    status = create(device, &info, NULL, &image);

    /* Ordinary Vulkan failure outputs are undefined; only a successful create
     * commits ownership, even if a failing implementation writes nonnull bits. */
    if (status != VK_SUCCESS) {
        HeapFree(GetProcessHeap(), 0, owner);
        return result(status);
    }
    if (image == VK_NULL_HANDLE) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_FAIL;
    }
    owner->image = image;
    owner->extent = (VkExtent2D){request->width, request->height};
    owner->format = color_format;
    owner->mutable_bc=ql_dx12_block_typeless(request->format);owner->rgb32=ql_dx12_converted_texture(request->format);owner->bgrx=ql_dx12_bgrx(request->format);
    owner->mutable_color=!compressed && !!(flags&VK_IMAGE_CREATE_MUTABLE_FORMAT_BIT);owner->tiling=tiling;owner->usage=usage;
    owner->physical=physical;owner->format_properties=format_properties;
    owner->blendable = (features & VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT) != 0;
    owner->sampled = (usage & VK_IMAGE_USAGE_SAMPLED_BIT) != 0;
    owner->storage=storage;
    owner->view_type = view_type;
    owner->cube_compatible=!!(flags&VK_IMAGE_CREATE_CUBE_COMPATIBLE_BIT);
    owner->array_layers = request->array_layers;
    owner->depth = request->depth;
    owner->samples = request->sample_count;owner->mip_levels=mip_levels;
    owner->aspect = depth ? (VK_IMAGE_ASPECT_DEPTH_BIT | (stencil ? VK_IMAGE_ASPECT_STENCIL_BIT : 0)) : VK_IMAGE_ASPECT_COLOR_BIT;
    owner->is_volume = image_type == VK_IMAGE_TYPE_3D;
    memory_query.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_REQUIREMENTS_INFO_2;
    memory_query.image = image;
    dedicated.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_REQUIREMENTS;
    memory.sType = VK_STRUCTURE_TYPE_MEMORY_REQUIREMENTS_2;
    memory.pNext = &dedicated;
    get_requirements(device, &memory_query, &memory);
    owner->required_size = memory.memoryRequirements.size;
    owner->requires_dedicated=dedicated.requiresDedicatedAllocation;
    owner->alignment=memory.memoryRequirements.alignment;owner->memory_type_bits=memory.memoryRequirements.memoryTypeBits;

    if (owner->required_size > supported.imageFormatProperties.maxResourceSize) {
        ql_dx12_image_destroy((uintptr_t)owner);
        return E_NOINTERFACE;
    }
    if(sparse){
        PFN_vkGetImageSparseMemoryRequirements get_sparse=(PFN_vkGetImageSparseMemoryRequirements)(uintptr_t)get(device,"vkGetImageSparseMemoryRequirements");
        UINT count=0;if(get_sparse)get_sparse(device,image,&count,NULL);
        /* No packed tail or metadata plane is inferred from the opaque byte
         * requirement. This path represents actual standard 64KiB tiles. */
        if(!get_sparse || count!=1 || owner->requires_dedicated || owner->alignment!=65536){ql_dx12_image_destroy((uintptr_t)owner);return E_NOINTERFACE;}
        VkSparseImageMemoryRequirements sparse_memory={0};get_sparse(device,image,&count,&sparse_memory);
        const VkSparseImageFormatProperties f=sparse_memory.formatProperties;
        const UINT block=ql_dx12_block_bytes(request->format),texel=depth?(color_format==VK_FORMAT_D16_UNORM?2:4):ql_dx12_native_color_texel_bytes(request->format);
        uint64_t tile_bytes=(block?((uint64_t)f.imageGranularity.width/4)*((uint64_t)f.imageGranularity.height/4)*block:(uint64_t)f.imageGranularity.width*f.imageGranularity.height*texel)*f.imageGranularity.depth;
        VkExtent3D standard={0};switch(block?block:texel){case 1:standard=(VkExtent3D){256,256,1};break;case 2:standard=(VkExtent3D){256,128,1};break;case 4:standard=(VkExtent3D){128,128,1};break;case 8:standard=block?(VkExtent3D){512,256,1}:(VkExtent3D){128,64,1};break;case 16:standard=block?(VkExtent3D){256,256,1}:(VkExtent3D){64,64,1};break;default:break;}
        if(image_type==VK_IMAGE_TYPE_3D){switch(block?block:texel){case 1:standard=(VkExtent3D){64,32,32};break;case 2:standard=(VkExtent3D){32,32,32};break;case 4:standard=(VkExtent3D){32,32,16};break;case 8:standard=block?(VkExtent3D){128,64,16}:(VkExtent3D){32,16,16};break;case 16:standard=block?(VkExtent3D){64,64,16}:(VkExtent3D){16,16,16};break;default:standard=(VkExtent3D){0};break;}}
        if(f.imageGranularity.width!=standard.width || f.imageGranularity.height!=standard.height || f.imageGranularity.depth!=standard.depth){ql_dx12_image_destroy((uintptr_t)owner);return E_NOINTERFACE;}
        if(count!=1 || f.aspectMask!=owner->aspect || !f.imageGranularity.width || !f.imageGranularity.height || !f.imageGranularity.depth || tile_bytes!=65536 || sparse_memory.imageMipTailFirstLod<mip_levels){ql_dx12_image_destroy((uintptr_t)owner);return E_NOINTERFACE;}
        uint64_t tiles=0;UINT width=request->width,height=request->height,volume=request->depth;
        for(UINT mip=0;mip<mip_levels;++mip){uint64_t x=width/f.imageGranularity.width+(width%f.imageGranularity.width!=0),y=height/f.imageGranularity.height+(height%f.imageGranularity.height!=0),z=volume/f.imageGranularity.depth+(volume%f.imageGranularity.depth!=0);if(x && y>UINT64_MAX/x){ql_dx12_image_destroy((uintptr_t)owner);return E_OUTOFMEMORY;}uint64_t n=x*y;if(n && z>UINT64_MAX/n){ql_dx12_image_destroy((uintptr_t)owner);return E_OUTOFMEMORY;}n*=z;if(n>UINT64_MAX/request->array_layers || n*request->array_layers>UINT64_MAX-tiles){ql_dx12_image_destroy((uintptr_t)owner);return E_OUTOFMEMORY;}tiles+=n*request->array_layers;width=width>1?width>>1:1;height=height>1?height>>1:1;volume=volume>1?volume>>1:1;}
        owner->sparse_granularity=f.imageGranularity;owner->sparse_tiles=tiles;
    }
    uint64_t observed_layout[4] = {0};
    if (request->linear_layout) {
        PFN_vkGetImageSubresourceLayout get_layout = (PFN_vkGetImageSubresourceLayout)(uintptr_t)get(device, "vkGetImageSubresourceLayout");
        VkImageSubresource subresource = {owner->aspect, 0, 0};
        VkSubresourceLayout layout = {0};
        const uint64_t texel = depth ? (color_format == VK_FORMAT_D16_UNORM ? 2 : 4) :
            ql_dx12_native_color_texel_bytes(request->format);
        if (!get_layout) { ql_dx12_image_destroy((uintptr_t)owner); return E_NOINTERFACE; }
        get_layout(device, image, &subresource, &layout);
        const uint64_t bytes = memory.memoryRequirements.size;
        const uint64_t active_row = (uint64_t)request->width * texel;
        if (!texel || layout.rowPitch < active_row || layout.offset > bytes || active_row > bytes - layout.offset ||
            layout.rowPitch > UINT64_MAX / request->height ||
            (request->height > 1 && layout.rowPitch > (bytes - layout.offset - active_row) / (request->height - 1))) {
            ql_dx12_image_destroy((uintptr_t)owner); return E_NOINTERFACE;
        }
        const uint64_t slice = (request->height - 1) * layout.rowPitch + active_row;
        const uint64_t depth_pitch = request->resource_type == QLDX12_NI_IMAGE_RESOURCE_TEXTURE3D ? layout.depthPitch : layout.rowPitch * request->height;
        if (request->depth > 1 && (depth_pitch < slice || depth_pitch > (bytes - layout.offset - slice) / (request->depth - 1))) {
            ql_dx12_image_destroy((uintptr_t)owner); return E_NOINTERFACE;
        }
        if (request->array_layers > 1) {
            if (layout.arrayPitch < slice || layout.arrayPitch > (bytes - layout.offset - slice) / (request->array_layers - 1)) {
                ql_dx12_image_destroy((uintptr_t)owner); return E_NOINTERFACE;
            }
            observed_layout[3] = layout.arrayPitch;
        }
        observed_layout[0] = layout.offset;
        observed_layout[1] = layout.rowPitch;
        observed_layout[2] = depth_pitch;
    }
    owner->shared=(QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION){
        .version=QLDX12_NI_IMAGE_VERSION,.size=sizeof(owner->shared),.width=request->width,.height=request->height,
        .format=request->format,.usage=request->usage,.node_mask=request->node_mask,.resource_type=request->resource_type,
        .array_layers=request->array_layers,.depth=request->depth,.sample_count=request->sample_count,.linear_layout=request->linear_layout,
        .mip_levels=mip_levels,.vk_format=color_format,.vk_flags=flags,.vk_usage=usage,
        .linear_offset=observed_layout[0],.row_pitch=observed_layout[1],.depth_pitch=observed_layout[2],.array_pitch=observed_layout[3]};
    CopyMemory(linear, observed_layout, sizeof(observed_layout));
    observed.allocation_size = memory.memoryRequirements.size;
    observed.alignment = memory.memoryRequirements.alignment;
    observed.memory_type_bits = memory.memoryRequirements.memoryTypeBits;
    *requirements = observed;
    *output = (uintptr_t)owner;
    return S_OK;
}

static HRESULT allocate_image(struct image_owner *owner,uint64_t bytes,uint32_t type,uint32_t blob)
{
    VkMemoryDedicatedAllocateInfo dedicated = {0};
    VkMemoryAllocateInfo info = {0};
    VkExportMemoryAllocateInfo export = {0};
    VkImportMemoryWin32HandleInfoKHR import={0};
    VkDeviceMemory memory = VK_NULL_HANDLE;
    VkResult status;

    if (!owner || owner->memory != VK_NULL_HANDLE || bytes < owner->required_size || !bytes) {
        return E_INVALIDARG;
    }
    dedicated.sType = VK_STRUCTURE_TYPE_MEMORY_DEDICATED_ALLOCATE_INFO;
    dedicated.image = owner->image;
    if(blob){
        import.sType=VK_STRUCTURE_TYPE_IMPORT_MEMORY_WIN32_HANDLE_INFO_KHR;
        import.handleType=VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;import.handle=(HANDLE)(uintptr_t)blob;
        dedicated.pNext=&import;
    }else if (owner->export_memory) {
        export.sType = VK_STRUCTURE_TYPE_EXPORT_MEMORY_ALLOCATE_INFO;
        export.handleTypes = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
        dedicated.pNext = &export;
    }
    info.sType = VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO;
    info.pNext = &dedicated;
    info.allocationSize = bytes;
    info.memoryTypeIndex = type;
    status = owner->allocate(owner->device, &info, NULL, &memory);

    if (status != VK_SUCCESS) {
        return result(status);
    }
    if (memory == VK_NULL_HANDLE) {
        return E_FAIL;
    }
    status=owner->bind(owner->device,owner->image,memory,0);
    if(status==VK_SUCCESS){
        owner->memory=memory;owner->bound=TRUE;
        owner->shared.allocation_size=bytes;owner->shared.memory_type_index=type;
    }else{
        // No image backing is published until the single-resource bind succeeds.
        owner->free_memory(owner->device,memory,NULL);
    }
    return result(status);
}
HRESULT ql_dx12_image_allocate(uintptr_t handle,uint64_t bytes,uint32_t type)
{ return allocate_image((void*)handle,bytes,type,0); }


HRESULT ql_dx12_image_export_blob(uintptr_t handle, uint32_t *output)
{
    const struct image_owner *owner = (const void *)handle;
    VkMemoryGetWin32HandleInfoKHR info = {0};
    HANDLE token = NULL;
    VkResult status;

    if (!owner || !owner->export_memory || !owner->bound || owner->memory == VK_NULL_HANDLE) {
        return E_NOINTERFACE;
    }
    info.sType = VK_STRUCTURE_TYPE_MEMORY_GET_WIN32_HANDLE_INFO_KHR;
    info.memory = owner->memory;
    info.handleType = VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT;
    status = owner->export_memory(owner->device, &info, &token);
    if (status != VK_SUCCESS) {
        return result(status);
    }
    /* The exact Lightning Venus ICD encodes its renderer blob ID here. */
    if (!token || (uintptr_t)token > INT32_MAX) {
        return E_FAIL;
    }
    *output = (uint32_t)(uintptr_t)token;
    return S_OK;
}

HRESULT ql_dx12_image_shared_allocation(uintptr_t handle,QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *output)
{
    const struct image_owner *owner=(const void*)handle;
    if(!owner || !output || !owner->external || !owner->bound)return E_INVALIDARG;
    *output=owner->shared;return S_OK;
}
HRESULT ql_dx12_image_export_allocation(uintptr_t owner,uint32_t *blob,QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *output)
{
    if(!blob || !output)return E_INVALIDARG;
    QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION allocation;UINT id=0;
    HRESULT status=ql_dx12_image_shared_allocation(owner,&allocation);
    if(SUCCEEDED(status))status=ql_dx12_image_export_blob(owner,&id);
    if(SUCCEEDED(status)){*blob=id;*output=allocation;}return status;
}
HRESULT ql_dx12_image_import_shared(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
    PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties,
    const VkPhysicalDeviceMemoryProperties *memory,uint32_t blob,const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *input,
    uintptr_t *output,QLDX12_BUFFER_REQUIREMENTS *out_requirements,uint64_t out_linear[4])
{
    if(!input || !output || !memory || !blob || blob>INT32_MAX)return E_INVALIDARG;
    const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION allocation=*input;
    if(allocation.version!=QLDX12_NI_IMAGE_VERSION || allocation.size!=sizeof(allocation) || allocation.reserved ||
        !allocation.allocation_size || allocation.memory_type_index>=memory->memoryTypeCount || allocation.memory_type_index>=32 ||
        allocation.node_mask!=QLDX12_NI_IMAGE_NODE_MASK)return E_INVALIDARG;
    QLDX12_NATIVE_IMAGE_REQUEST request={QLDX12_NI_IMAGE_VERSION,sizeof(request),allocation.width,allocation.height,
        allocation.format,allocation.usage,allocation.node_mask,allocation.resource_type,allocation.array_layers,
        allocation.depth,allocation.sample_count,allocation.linear_layout};
    uintptr_t handle=0;QLDX12_BUFFER_REQUIREMENTS requirements={0};uint64_t linear[4]={0};
    HRESULT status=prepare_image_mode(device,get,physical,format_properties,image_properties,&request,
        allocation.mip_levels,IMAGE_IMPORT,&allocation,&handle,&requirements,linear);
    if(FAILED(status))return status;
    const uint64_t original_linear[4]={allocation.linear_offset,allocation.row_pitch,allocation.depth_pitch,allocation.array_pitch};
    if(requirements.allocation_size>allocation.allocation_size || !(requirements.memory_type_bits&(UINT32_C(1)<<allocation.memory_type_index)) || memcmp(linear,original_linear,sizeof(linear))){
        ql_dx12_image_destroy(handle);return E_INVALIDARG;
    }
    status=allocate_image((void*)handle,allocation.allocation_size,allocation.memory_type_index,blob);
    if(FAILED(status)){ql_dx12_image_destroy(handle);return status;}
    ((struct image_owner*)handle)->external_state=IMAGE_RELEASED;
    requirements.allocation_size=allocation.allocation_size;
    *output=handle;if(out_requirements)*out_requirements=requirements;if(out_linear)CopyMemory(out_linear,linear,sizeof(linear));
    return S_OK;
}

BOOL ql_dx12_image_handle(uintptr_t handle, VkDevice expected, VkImage *image, VkFormat *format)
{
    const struct image_owner *owner = (const void *)handle;

    if (!owner || !image || owner->device != expected || owner->image == VK_NULL_HANDLE ||
        (owner->memory == VK_NULL_HANDLE && !owner->sparse)) {
        return FALSE;
    }
    *image = owner->image;
    if (format) {
        *format = owner->format;
    }
    return TRUE;
}

/* VkImageView has no independent image ownership. The Rust descriptor slot owns
 * a typed image lease until after this real view is destroyed. No rendering or
 * GPU use exists yet, so slot overwrite/retire excludes every view consumer. */
uint32_t ql_dx12_image_array_layers(uintptr_t handle)
{
    const struct image_owner *owner = (const void *)handle;
    return owner->array_layers;
}

uint32_t ql_dx12_image_depth(uintptr_t handle)
{
    const struct image_owner *owner = (const void *)handle;
    return owner->depth;
}

uint32_t ql_dx12_image_samples(uintptr_t handle)
{
    const struct image_owner *owner = (const void *)handle;
    return owner->samples;
}

BOOL ql_dx12_image_blendable(uintptr_t handle)
{
    const struct image_owner *owner = (const void *)handle;
    return owner->blendable;
}

VkImageAspectFlags ql_dx12_image_aspect(uintptr_t handle)
{
    const struct image_owner *owner = (const void *)handle;
    return owner->aspect;
}

struct image_view_owner {
    uintptr_t backing,comparison_source;
    QLDX12_COMPARISON_COPY comparison_copy;
    VkDevice device;
    VkImage image;
    VkImageView view;
    VkFormat format;
    uint32_t samples;
    VkImageAspectFlags sampled_aspect;
    VkExtent2D extent;
    QLDX12_ATTACHMENT_RANGE range;
    PFN_vkDestroyImageView destroy;
};

void ql_dx12_vk_image_view_destroy(uintptr_t handle)
{
    struct image_view_owner *owner = (void *)handle;

    if (!owner) {
        return;
    }
    owner->destroy(owner->device, owner->view, NULL);
    if(owner->comparison_source){ql_dx12_image_destroy(owner->backing);ql_dx12_image_destroy(owner->comparison_source);}
    HeapFree(GetProcessHeap(), 0, owner);
}

HRESULT ql_dx12_vk_image_view_storage_access(uintptr_t handle,VkDevice device,UINT access){
    const struct image_view_owner *view=(const void*)handle;if(!view || view->device!=device || access&~0x0700u)return E_INVALIDARG;
    const struct image_owner *image=(const void*)view->backing;if(!image || !image->storage || image->samples!=1 || view->range.barrier.aspectMask!=VK_IMAGE_ASPECT_COLOR_BIT)return E_NOINTERFACE;
    VkFormatProperties3 extended={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_3};VkFormatProperties2 query={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2,.pNext=&extended};image->format_properties(image->physical,view->format,&query);
    const VkFormatFeatureFlags2 features=image->tiling==VK_IMAGE_TILING_LINEAR?extended.linearTilingFeatures:extended.optimalTilingFeatures;
    if(!(features&VK_FORMAT_FEATURE_2_STORAGE_IMAGE_BIT))return E_NOINTERFACE;
    if(access&0x0400u){if((view->format!=VK_FORMAT_R32_UINT && view->format!=VK_FORMAT_R32_SINT) || !(features&VK_FORMAT_FEATURE_2_STORAGE_IMAGE_ATOMIC_BIT))return E_NOINTERFACE;}
    else if(((access&0x0100u) && !(features&VK_FORMAT_FEATURE_2_STORAGE_READ_WITHOUT_FORMAT_BIT)) || ((access&0x0200u) && !(features&VK_FORMAT_FEATURE_2_STORAGE_WRITE_WITHOUT_FORMAT_BIT)))return E_NOINTERFACE;
    return S_OK;
}
HRESULT ql_dx12_vk_image_view_create(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,uint32_t layer,uint32_t layers,uint32_t flags,uintptr_t *output){return ql_dx12_vk_image_view_create_mips(device,get,image,layer,layers,flags,0,1,output);}
static HRESULT image_view_create_mips(VkDevice expected, PFN_vkGetDeviceProcAddr get,
    uintptr_t image_handle, uint32_t layer, uint32_t layer_count, uint32_t read_only_flags,uint32_t base_mip,uint32_t mip_levels,BOOL slice_range,BOOL slice_support,uint32_t requested_format,uint32_t mapping,uint32_t min_lod_bits,uintptr_t *output)
{
    struct image_view_owner *owner;
    PFN_vkCreateImageView create;
    PFN_vkDestroyImageView destroy;
    VkImage image = VK_NULL_HANDLE;
    VkImageView view = VK_NULL_HANDLE;
    VkImageViewUsageCreateInfo usage = {0};
    VkImageViewCreateInfo info = {0};
    const struct image_owner *source = (const void *)image_handle;
    VkResult status;

    if (expected == VK_NULL_HANDLE || !get || !output ||
        !ql_dx12_image_handle(image_handle, expected, &image, &info.format)) {
        return E_INVALIDARG;
    }
    if(base_mip>=source->mip_levels || !mip_levels || mip_levels>source->mip_levels-base_mip)return E_INVALIDARG;
    const BOOL uint_clear=read_only_flags==QLDX12_IMAGE_VIEW_UINT_CLEAR;
    const BOOL storage=read_only_flags==128 || read_only_flags==136 || read_only_flags==144;
    const uint32_t effective_depth=source->depth>>base_mip?source->depth>>base_mip:1;
    const BOOL sliced=slice_range && (layer!=0 || layer_count!=effective_depth);
    if(slice_range && (read_only_flags!=144 || !source->is_volume))return E_INVALIDARG;
    if(sliced && !slice_support)return E_NOINTERFACE;

    const UINT view_flags=uint_clear?0:storage?read_only_flags&127:read_only_flags;
    const BOOL sampled = read_only_flags == 4 || read_only_flags==8 || read_only_flags==16 || read_only_flags==32 || read_only_flags==64;
    float min_lod;memcpy(&min_lod,&min_lod_bits,sizeof(min_lod));
    if(!(min_lod>=0.0f) || !(min_lod<=(float)(base_mip+mip_levels-1)) || (!sampled && min_lod!=0.0f))return E_INVALIDARG;

    if(storage){if(!source->storage || source->is_volume!=(view_flags==16) || mip_levels!=1)return E_INVALIDARG;}
    else if (sampled) {
        if (!source->sampled || (source->is_volume!=(read_only_flags==16))) return E_NOINTERFACE;
    } else if (!uint_clear && ((read_only_flags & ~3u) || (read_only_flags && !(source->aspect & VK_IMAGE_ASPECT_DEPTH_BIT)))) return E_INVALIDARG;
    if(!sampled && mip_levels!=1)return E_INVALIDARG;
    if(mapping){
        if(!sampled || (mapping&~0x1fffu) || !(mapping&0x1000u))return E_INVALIDARG;
        for(UINT c=0;c<4;++c)if(((mapping>>(3*c))&7u)>5)return E_INVALIDARG;
    }
    if(source->mutable_bc && sampled && !requested_format)return E_INVALIDARG;
    const BOOL stencil_view=requested_format==22 || requested_format==47;
    if(stencil_view){
        if(!sampled || !(source->aspect&VK_IMAGE_ASPECT_STENCIL_BIT) || (requested_format==22?source->format!=VK_FORMAT_D32_SFLOAT_S8_UINT:source->format!=VK_FORMAT_D24_UNORM_S8_UINT))return E_INVALIDARG;
    }else if(requested_format){
        const VkFormat typed=ql_dx12_vk_image_format(requested_format);
        const BOOL block=ql_dx12_block_bytes(requested_format)!=0;
        if(typed==VK_FORMAT_UNDEFINED || ql_dx12_block_typeless(requested_format) || ql_dx12_color_typeless(requested_format) ||
           (block ? !sampled || (!source->mutable_bc && typed!=source->format) : source->aspect!=VK_IMAGE_ASPECT_COLOR_BIT || (!source->mutable_color && typed!=source->format)) ||
           !ql_dx12_vk_color_copy_compatible(source->format,typed))return E_INVALIDARG;
        VkFormatProperties2 properties={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};
        source->format_properties(source->physical,typed,&properties);
        const VkFormatFeatureFlags available=source->tiling==VK_IMAGE_TILING_LINEAR?properties.formatProperties.linearTilingFeatures:properties.formatProperties.optimalTilingFeatures;
        const VkFormatFeatureFlags needed=storage?VK_FORMAT_FEATURE_STORAGE_IMAGE_BIT:sampled?VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT:VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT;
        if(!(available&needed))return E_NOINTERFACE;
        info.format=typed;
    }
    if(uint_clear){
        if(!source->mutable_color || source->aspect!=VK_IMAGE_ASPECT_COLOR_BIT || source->samples!=1 || requested_format)return E_INVALIDARG;
        info.format=ql_dx12_vk_uint_clear_format(source->format);if(info.format==VK_FORMAT_UNDEFINED)return E_NOINTERFACE;
        VkFormatProperties2 properties={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};source->format_properties(source->physical,info.format,&properties);
        const VkFormatFeatureFlags available=source->tiling==VK_IMAGE_TILING_LINEAR?properties.formatProperties.linearTilingFeatures:properties.formatProperties.optimalTilingFeatures;
        if(!(available&VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT))return E_NOINTERFACE;
    }
    const BOOL cube=read_only_flags==32 || read_only_flags==64;
    if(cube && (!source->cube_compatible || source->view_type!=VK_IMAGE_VIEW_TYPE_2D || source->samples!=1 || source->extent.width!=source->extent.height || layer_count%6 || (read_only_flags==32 && layer_count!=6)))return E_INVALIDARG;
    const uint32_t slices = source->is_volume ? (source->depth>>base_mip?source->depth>>base_mip:1) : source->array_layers;
    if (!layer_count || layer >= slices || layer_count > slices - layer) {
        return E_INVALIDARG;
    }
    create = (PFN_vkCreateImageView)(uintptr_t)get(expected, "vkCreateImageView");
    destroy = (PFN_vkDestroyImageView)(uintptr_t)get(expected, "vkDestroyImageView");

    if (!create || !destroy) {
        return E_NOINTERFACE;
    }
    owner = HeapAlloc(GetProcessHeap(), HEAP_ZERO_MEMORY, sizeof(*owner));

    if (!owner) {
        return E_OUTOFMEMORY;
    }
    usage.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_USAGE_CREATE_INFO;
    usage.usage = storage?VK_IMAGE_USAGE_STORAGE_BIT:sampled ? VK_IMAGE_USAGE_SAMPLED_BIT : (source->aspect & VK_IMAGE_ASPECT_DEPTH_BIT) ? VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT : VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    info.sType = VK_STRUCTURE_TYPE_IMAGE_VIEW_CREATE_INFO;
    info.pNext = &usage;
    info.image = image;
    info.viewType = read_only_flags==32?VK_IMAGE_VIEW_TYPE_CUBE:read_only_flags==64?VK_IMAGE_VIEW_TYPE_CUBE_ARRAY:view_flags==16?VK_IMAGE_VIEW_TYPE_3D:(layer_count == 1 && view_flags!=8) ? source->view_type :
        (source->view_type == VK_IMAGE_VIEW_TYPE_1D ? VK_IMAGE_VIEW_TYPE_1D_ARRAY : VK_IMAGE_VIEW_TYPE_2D_ARRAY);
    info.components.r = VK_COMPONENT_SWIZZLE_IDENTITY;
    info.components.g = VK_COMPONENT_SWIZZLE_IDENTITY;
    info.components.b = VK_COMPONENT_SWIZZLE_IDENTITY;
    info.components.a = (source->rgb32 || source->bgrx) && sampled ? VK_COMPONENT_SWIZZLE_ONE : VK_COMPONENT_SWIZZLE_IDENTITY;
    if(stencil_view)info.components=(VkComponentMapping){VK_COMPONENT_SWIZZLE_ZERO,VK_COMPONENT_SWIZZLE_R,VK_COMPONENT_SWIZZLE_ZERO,VK_COMPONENT_SWIZZLE_ONE};
    if(mapping){
        const VkComponentSwizzle channels[4]={stencil_view?VK_COMPONENT_SWIZZLE_ZERO:VK_COMPONENT_SWIZZLE_R,stencil_view?VK_COMPONENT_SWIZZLE_R:VK_COMPONENT_SWIZZLE_G,stencil_view?VK_COMPONENT_SWIZZLE_ZERO:VK_COMPONENT_SWIZZLE_B,stencil_view || source->rgb32 || source->bgrx?VK_COMPONENT_SWIZZLE_ONE:VK_COMPONENT_SWIZZLE_A};
        VkComponentSwizzle swizzle[4];
        for(UINT c=0;c<4;++c){
            const UINT component=(mapping>>(3*c))&7u;
            swizzle[c]=component==4?VK_COMPONENT_SWIZZLE_ZERO:
                component==5?VK_COMPONENT_SWIZZLE_ONE:channels[component];
        }
        info.components=(VkComponentMapping){swizzle[0],swizzle[1],swizzle[2],swizzle[3]};
    }
    info.subresourceRange.aspectMask = stencil_view?VK_IMAGE_ASPECT_STENCIL_BIT:sampled && (source->aspect&VK_IMAGE_ASPECT_DEPTH_BIT)?VK_IMAGE_ASPECT_DEPTH_BIT:source->aspect;
    info.subresourceRange.baseMipLevel=base_mip;
    info.subresourceRange.levelCount = mip_levels;
    info.subresourceRange.baseArrayLayer = slice_range?0:layer;
    info.subresourceRange.layerCount = slice_range?1:layer_count;
    VkImageViewSlicedCreateInfoEXT slice_info={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_SLICED_CREATE_INFO_EXT,.sliceOffset=layer,.sliceCount=layer_count};
    if(sliced)usage.pNext=&slice_info;
    VkImageViewMinLodCreateInfoEXT min_lod_info={.sType=VK_STRUCTURE_TYPE_IMAGE_VIEW_MIN_LOD_CREATE_INFO_EXT,.minLod=min_lod};
    if(min_lod>(float)base_mip){min_lod_info.pNext=usage.pNext;usage.pNext=&min_lod_info;}

    status = create(expected, &info, NULL, &view);

    /* Failed ordinary Vulkan create outputs are undefined. A nonnull poison
     * value is never inspected, destroyed or committed as ownership. */
    if (status != VK_SUCCESS) {
        HeapFree(GetProcessHeap(), 0, owner);
        return result(status);
    }
    if (view == VK_NULL_HANDLE) {
        HeapFree(GetProcessHeap(), 0, owner);
        return E_FAIL;
    }
    owner->backing=(uintptr_t)source;
    owner->device = expected;
    owner->image = image;
    owner->format = info.format;owner->samples = source->samples;
    owner->extent = (VkExtent2D){source->extent.width>>base_mip?source->extent.width>>base_mip:1,source->extent.height>>base_mip?source->extent.height>>base_mip:1};
    owner->range.barrier = info.subresourceRange;owner->sampled_aspect=info.subresourceRange.aspectMask;
    /* The view samples depth only. Without separate depth/stencil layouts,
     * transition the paired aspects together and restore both after sampling. */
    if(sampled && (source->aspect&VK_IMAGE_ASPECT_DEPTH_BIT))owner->range.barrier.aspectMask=source->aspect;
    /* Barrier only potentially accessed mips; the actual view still retains
     * the original base for dimensions,integer fetch and implicit LOD. */
    if(sampled && min_lod>(float)base_mip){UINT first=(UINT)min_lod;owner->range.barrier.baseMipLevel=first;owner->range.barrier.levelCount=base_mip+mip_levels-first;}

    owner->range.framebuffer_layers = layer_count;
    owner->range.read_only_flags = uint_clear?0:read_only_flags;
    owner->range.blendable = !uint_clear && source->blendable;
    if(info.format!=source->format){
        VkFormatProperties2 selected={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};source->format_properties(source->physical,info.format,&selected);
        const VkFormatFeatureFlags available=source->tiling==VK_IMAGE_TILING_LINEAR?selected.formatProperties.linearTilingFeatures:selected.formatProperties.optimalTilingFeatures;
        owner->range.blendable=!uint_clear && !!(available&VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BLEND_BIT);
    }
    owner->range.format = info.format;
    /* A 3D W slice selects a view attachment, not a Vulkan array subresource.
     * The image stays one mip/subresource for barriers on the Vulkan 1.3 route. */
    if (source->is_volume) {
        owner->range.barrier.baseArrayLayer = 0;
        owner->range.barrier.layerCount = 1;
    }
    owner->view = view;
    owner->destroy = destroy;
    *output = (uintptr_t)owner;
    return S_OK;
}

HRESULT ql_dx12_vk_image_view_create_mips(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,uint32_t layer,uint32_t layers,uint32_t flags,uint32_t mip,uint32_t mips,uintptr_t *output)
{return image_view_create_mips(device,get,image,layer,layers,flags,mip,mips,FALSE,FALSE,0,0,0,output);}
HRESULT ql_dx12_vk_image_view_create_typed_mips(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,uint32_t layer,uint32_t layers,uint32_t flags,uint32_t mip,uint32_t mips,uint32_t format,uintptr_t *output)
{return image_view_create_mips(device,get,image,layer,layers,flags,mip,mips,FALSE,FALSE,format,0,0,output);}
HRESULT ql_dx12_vk_image_view_create_mapped_mips(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,
    uint32_t layer,uint32_t layers,uint32_t flags,uint32_t mip,uint32_t mips,uint32_t format,uint32_t mapping,uint32_t min_lod_bits,uintptr_t *output)
{return image_view_create_mips(device,get,image,layer,layers,flags,mip,mips,FALSE,FALSE,format,mapping,min_lod_bits,output);}
HRESULT ql_dx12_vk_image_storage_view_create_typed_slices(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,uint32_t first,uint32_t count,uint32_t mip,BOOL supported,uint32_t format,uintptr_t *output)
{return image_view_create_mips(device,get,image,first,count,144,mip,1,TRUE,supported,format,0,0,output);}
HRESULT ql_dx12_vk_image_storage_view_create_slices(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,uint32_t first,uint32_t count,uint32_t mip,BOOL supported,uintptr_t *output)
{return ql_dx12_vk_image_storage_view_create_typed_slices(device,get,image,first,count,mip,supported,0,output);}

/* Synchronous C-only borrow. A native RTV lease excludes descriptor overwrite
 * and retains the initialized image until observed completion or safe drain. */
HRESULT ql_dx12_vk_image_view_borrow(uintptr_t handle, VkDevice expected,
    VkImage *image, VkImageView *view, VkExtent2D *extent, QLDX12_ATTACHMENT_RANGE *range)
{
    struct image_view_owner *owner = (void *)handle;

    if (!owner || expected == VK_NULL_HANDLE || owner->device != expected || !image || !view || !extent || !range) {
        return E_INVALIDARG;
    }
    *image = owner->image;
    *view = owner->view;
    *extent = owner->extent;
    *range = owner->range;
    return S_OK;
}

BOOL ql_dx12_image_resolve_pair(uintptr_t source_handle, uintptr_t destination_handle, VkDevice device,
    uint32_t source_layer, uint32_t destination_layer, VkImage *src, VkImage *dst, VkExtent2D *extent)
{
    const struct image_owner *source = (const void *)source_handle;
    const struct image_owner *destination = (const void *)destination_handle;
    if (!ql_dx12_image_handle(source_handle, device, src, NULL) ||
        !ql_dx12_image_handle(destination_handle, device, dst, NULL) ||
        source == destination || source->aspect != VK_IMAGE_ASPECT_COLOR_BIT || destination->aspect != VK_IMAGE_ASPECT_COLOR_BIT || source->samples <= 1 || destination->samples != 1 ||
        source->view_type != VK_IMAGE_VIEW_TYPE_2D || destination->view_type != VK_IMAGE_VIEW_TYPE_2D ||
        source->is_volume || destination->is_volume || source->format != destination->format ||
        !source->mip_levels || !destination->mip_levels ||
        (uint64_t)source_layer >= (uint64_t)source->array_layers*source->mip_levels || (uint64_t)destination_layer >= (uint64_t)destination->array_layers*destination->mip_levels) {
        return FALSE;
    }
    const UINT sm=source_layer%source->mip_levels,dm=destination_layer%destination->mip_levels;
    const VkExtent2D src_extent={source->extent.width>>sm?source->extent.width>>sm:1,source->extent.height>>sm?source->extent.height>>sm:1};
    const VkExtent2D dst_extent={destination->extent.width>>dm?destination->extent.width>>dm:1,destination->extent.height>>dm?destination->extent.height>>dm:1};
    if(src_extent.width!=dst_extent.width||src_extent.height!=dst_extent.height)return FALSE;
    *extent=src_extent;return TRUE;
}

BOOL ql_dx12_image_subresource(uintptr_t handle,uint64_t index,VkImageSubresourceLayers *output){
    const struct image_owner *owner=(const void*)handle;
    if(!owner||!output||!owner->mip_levels||!owner->array_layers)return FALSE;
    const uint64_t per_plane=(uint64_t)owner->mip_levels*owner->array_layers;
    const UINT planes=(owner->aspect&VK_IMAGE_ASPECT_STENCIL_BIT)?2:1;
    if(index>=per_plane*planes)return FALSE;
    const VkImageAspectFlags aspect=owner->aspect==VK_IMAGE_ASPECT_COLOR_BIT?VK_IMAGE_ASPECT_COLOR_BIT:index/per_plane?VK_IMAGE_ASPECT_STENCIL_BIT:VK_IMAGE_ASPECT_DEPTH_BIT;
    *output=(VkImageSubresourceLayers){aspect,(UINT)(index%owner->mip_levels),(UINT)((index%per_plane)/owner->mip_levels),1};return TRUE;
}
static uint32_t color_copy_group(VkFormat format){switch(format){
#define QL_COPY_GROUP(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return group;
QLDX12_NATIVE_COLOR_FORMATS(QL_COPY_GROUP)
#undef QL_COPY_GROUP
#define QL_BC_COPY_GROUP(dxgi,vk,bytes,group) case vk:return group;
QLDX12_NATIVE_BLOCK_FORMATS(QL_BC_COPY_GROUP)
#undef QL_BC_COPY_GROUP
 default:return 0;}}
BOOL ql_dx12_vk_color_copy_compatible(VkFormat source,VkFormat destination){uint32_t group=color_copy_group(source);return group && group==color_copy_group(destination);}
static BOOL reinterpret_copy_direction(VkFormat raw,VkFormat packed){
 if(packed==VK_FORMAT_E5B9G9R9_UFLOAT_PACK32)return raw==VK_FORMAT_R32_UINT||raw==VK_FORMAT_R32_SINT;
 switch(color_copy_group(packed)){
 case 70:case 79:return raw==VK_FORMAT_R16G16B16A16_UINT||raw==VK_FORMAT_R16G16B16A16_SINT||raw==VK_FORMAT_R32G32_UINT||raw==VK_FORMAT_R32G32_SINT;
 case 73:case 76:case 82:return raw==VK_FORMAT_R32G32B32A32_UINT||raw==VK_FORMAT_R32G32B32A32_SINT;
 default:return FALSE;
 }
}
BOOL ql_dx12_vk_reinterpret_copy_compatible(VkFormat source,VkFormat destination){return reinterpret_copy_direction(source,destination)||reinterpret_copy_direction(destination,source);}

BOOL ql_dx12_image_opaque_alpha(uintptr_t handle){const struct image_owner *owner=(void*)handle;return owner&&(owner->rgb32||owner->bgrx);}

VkImageType ql_dx12_image_type(uintptr_t handle){const struct image_owner *owner=(const void*)handle;return owner?(owner->is_volume?VK_IMAGE_TYPE_3D:owner->view_type==VK_IMAGE_VIEW_TYPE_1D_ARRAY||owner->view_type==VK_IMAGE_VIEW_TYPE_1D?VK_IMAGE_TYPE_1D:VK_IMAGE_TYPE_2D):VK_IMAGE_TYPE_MAX_ENUM;}
BOOL ql_dx12_vk_depth_color_copy_compatible(VkFormat source,VkFormat destination){
 if(source==VK_FORMAT_D32_SFLOAT)return destination==VK_FORMAT_R32_SFLOAT||destination==VK_FORMAT_R32_UINT||destination==VK_FORMAT_R32_SINT;
 if(destination==VK_FORMAT_D32_SFLOAT)return source==VK_FORMAT_R32_SFLOAT||source==VK_FORMAT_R32_UINT||source==VK_FORMAT_R32_SINT;
 if(source==VK_FORMAT_D16_UNORM)return destination==VK_FORMAT_R16_SFLOAT||destination==VK_FORMAT_R16_UNORM||destination==VK_FORMAT_R16_SNORM||destination==VK_FORMAT_R16_UINT||destination==VK_FORMAT_R16_SINT;
 if(destination==VK_FORMAT_D16_UNORM)return source==VK_FORMAT_R16_SFLOAT||source==VK_FORMAT_R16_UNORM||source==VK_FORMAT_R16_SNORM||source==VK_FORMAT_R16_UINT||source==VK_FORMAT_R16_SINT;
 return FALSE;
}

BOOL ql_dx12_image_copy_pair(uintptr_t source_handle, uintptr_t destination_handle, VkDevice device,
    VkImage *src, VkImage *dst, VkExtent3D *extent, uint32_t *layers)
{
    const struct image_owner *source=(const void*)source_handle,*destination=(const void*)destination_handle;
    const BOOL reinterpret=source && destination && ql_dx12_vk_reinterpret_copy_compatible(source->format,destination->format);
    const BOOL cross=source && destination && ql_dx12_vk_depth_color_copy_compatible(source->format,destination->format);
    BOOL extents=source&&destination&&source->extent.width==destination->extent.width&&source->extent.height==destination->extent.height;
    if(reinterpret){
        const UINT sb=ql_dx12_vk_block_bytes(source->format)?4:1,db=ql_dx12_vk_block_bytes(destination->format)?4:1;extents=TRUE;
        for(UINT mip=0;mip<source->mip_levels;++mip){
            const UINT sw=source->extent.width>>mip?source->extent.width>>mip:1,sh=source->extent.height>>mip?source->extent.height>>mip:1;
            const UINT dw=destination->extent.width>>mip?destination->extent.width>>mip:1,dh=destination->extent.height>>mip?destination->extent.height>>mip:1;
            if(((sw+sb-1)/sb)*db!=dw || ((sh+sb-1)/sb)*db!=dh){extents=FALSE;break;}
        }
    }
    if(!ql_dx12_image_handle(source_handle,device,src,NULL) || !ql_dx12_image_handle(destination_handle,device,dst,NULL) ||
        source==destination || (source->aspect!=destination->aspect && !cross) ||
        source->mip_levels!=destination->mip_levels || !(cross || (source->aspect==VK_IMAGE_ASPECT_COLOR_BIT?(ql_dx12_vk_color_copy_compatible(source->format,destination->format)||reinterpret):source->format==destination->format)) || source->samples!=destination->samples || source->view_type!=destination->view_type ||
        source->is_volume!=destination->is_volume || source->array_layers!=destination->array_layers || source->depth!=destination->depth ||
        !extents) return FALSE;
    *extent=(VkExtent3D){source->extent.width,source->extent.height,source->depth};*layers=source->array_layers;return TRUE;
}

HRESULT ql_dx12_vk_image_view_format(uintptr_t handle,VkDevice expected,VkFormat *format,uint32_t *samples)
{
    const struct image_view_owner *owner=(const void*)handle;
    if(!owner || owner->device!=expected || !format || !samples)return E_INVALIDARG;
    *format=owner->format;*samples=owner->samples;return S_OK;
}

VkExtent3D ql_dx12_image_full_extent(uintptr_t handle){const struct image_owner *owner=(void*)handle;return (VkExtent3D){owner->extent.width,owner->extent.height,owner->depth};}

HRESULT ql_dx12_image_copy_view_format(uintptr_t handle,VkDevice device,BOOL sampled,VkImageAspectFlags aspects,VkFormat *output){
    const struct image_owner *owner=(const void*)handle;VkImage image;
    if(aspects==VK_IMAGE_ASPECT_COLOR_BIT)return ql_dx12_image_copy_uint_format(handle,device,sampled,output);
    if(!output || !ql_dx12_image_handle(handle,device,&image,NULL) || !aspects ||
       (aspects&~(VK_IMAGE_ASPECT_DEPTH_BIT|VK_IMAGE_ASPECT_STENCIL_BIT)) || (aspects&~owner->aspect) ||
       owner->samples<=1 || owner->is_volume || owner->view_type!=VK_IMAGE_VIEW_TYPE_2D ||
       ((aspects&VK_IMAGE_ASPECT_DEPTH_BIT) && owner->format!=VK_FORMAT_D16_UNORM))return E_NOINTERFACE;
    const VkImageUsageFlags usage=sampled?VK_IMAGE_USAGE_SAMPLED_BIT:VK_IMAGE_USAGE_DEPTH_STENCIL_ATTACHMENT_BIT;
    if(!(owner->usage&usage))return E_NOINTERFACE;
    VkFormatProperties2 properties={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};owner->format_properties(owner->physical,owner->format,&properties);
    const VkFormatFeatureFlags feature=sampled?VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT:VK_FORMAT_FEATURE_DEPTH_STENCIL_ATTACHMENT_BIT;
    if(!(properties.formatProperties.optimalTilingFeatures&feature))return E_NOINTERFACE;
    *output=owner->format;return S_OK;
}

HRESULT ql_dx12_image_copy_uint_format(uintptr_t handle,VkDevice device,BOOL sampled,VkFormat *output){
    const struct image_owner *owner=(const void*)handle;VkImage image;
    if(!output || !ql_dx12_image_handle(handle,device,&image,NULL) || !owner->mutable_color || owner->aspect!=VK_IMAGE_ASPECT_COLOR_BIT || owner->samples<=1 || owner->is_volume || owner->view_type!=VK_IMAGE_VIEW_TYPE_2D)return E_NOINTERFACE;
    const VkImageUsageFlags usage=sampled?VK_IMAGE_USAGE_SAMPLED_BIT:VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT;
    if(!(owner->usage&usage))return E_NOINTERFACE;
    const VkFormat format=owner->format==VK_FORMAT_A8_UNORM_KHR?owner->format:ql_dx12_vk_uint_copy_format(owner->format);if(format==VK_FORMAT_UNDEFINED)return E_NOINTERFACE;
    VkFormatProperties2 properties={.sType=VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2};owner->format_properties(owner->physical,format,&properties);
    const VkFormatFeatureFlags feature=sampled?VK_FORMAT_FEATURE_SAMPLED_IMAGE_BIT:VK_FORMAT_FEATURE_COLOR_ATTACHMENT_BIT;
    if(!(properties.formatProperties.optimalTilingFeatures&feature))return E_NOINTERFACE;
    *output=format;return S_OK;
}

HRESULT ql_dx12_image_view_backing(uintptr_t handle,VkDevice device,uintptr_t *output)
{
    const struct image_view_owner *view=(const void*)handle;
    if(!view || view->device!=device || !output || !view->backing)return E_INVALIDARG;
    *output=view->comparison_source?view->comparison_source:view->backing;return S_OK;
}
HRESULT ql_dx12_image_access_add(QLDX12_IMAGE_ACCESS_BATCH *batch,uintptr_t handle,VkDevice device)
{
    const struct image_owner *owner=(const void*)handle;
    if(!batch || !owner || owner->device!=device || !owner->image || (!owner->bound && !owner->sparse))return E_INVALIDARG;
    if(FAILED(batch->status))return batch->status;
    if(!owner->external)return S_OK;
    if(owner->external_state==IMAGE_UNCERTAIN)return batch->status=E_FAIL;
    for(UINT i=0;i<batch->count;++i)if(batch->owners[i]==handle)return S_OK;
    if(batch->count==QLDX12_NI_IMAGE_BACKING_CAPACITY)return batch->status=E_OUTOFMEMORY;
    batch->owners[batch->count++]=handle;return S_OK;
}
void ql_dx12_image_access_barrier(const QLDX12_IMAGE_ACCESS_BATCH *batch,uint32_t family,
    VkCommandBuffer command,PFN_vkCmdPipelineBarrier2 barrier,BOOL release)
{
    if(!batch || !batch->count)return;
    // External ownership always hands off GENERAL->GENERAL. Local layout
    // changes happen separately,so both sides describe the same transfer.
    for(UINT pass=0;pass<2;++pass){
        const BOOL ownership=release?pass==1:pass==0;
        // Flush fixed-size batches rather than growing the thread stack with the
        // allocation registry. Ownership and local-layout passes stay separate.
        enum { BARRIER_BATCH=32 };
        VkImageMemoryBarrier2 images[BARRIER_BATCH]={{0}};UINT count=0;
        for(UINT i=0;i<batch->count;++i){
            const struct image_owner *owner=(const void*)batch->owners[i];
            const VkImageLayout idle=ql_dx12_vk_image_idle_layout(owner->format);
            if((!release && owner->external_state==IMAGE_NEW) || (!ownership && idle==VK_IMAGE_LAYOUT_GENERAL))continue;
            VkImageMemoryBarrier2 *b=&images[count++];b->sType=VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER_2;
            b->oldLayout=ownership?VK_IMAGE_LAYOUT_GENERAL:release?idle:VK_IMAGE_LAYOUT_GENERAL;
            b->newLayout=ownership?VK_IMAGE_LAYOUT_GENERAL:release?VK_IMAGE_LAYOUT_GENERAL:idle;
            b->srcQueueFamilyIndex=ownership?(release?family:VK_QUEUE_FAMILY_EXTERNAL):VK_QUEUE_FAMILY_IGNORED;
            b->dstQueueFamilyIndex=ownership?(release?VK_QUEUE_FAMILY_EXTERNAL:family):VK_QUEUE_FAMILY_IGNORED;
            const VkPipelineStageFlags2 stages=VK_PIPELINE_STAGE_2_ALL_COMMANDS_BIT|VK_PIPELINE_STAGE_2_HOST_BIT;
            const VkAccessFlags2 access=VK_ACCESS_2_MEMORY_READ_BIT|VK_ACCESS_2_MEMORY_WRITE_BIT|VK_ACCESS_2_HOST_READ_BIT|VK_ACCESS_2_HOST_WRITE_BIT;
            b->srcStageMask=ownership&&!release?VK_PIPELINE_STAGE_2_NONE:stages;
            b->srcAccessMask=ownership&&!release?VK_ACCESS_2_NONE:access;
            b->dstStageMask=ownership&&release?VK_PIPELINE_STAGE_2_NONE:stages;
            b->dstAccessMask=ownership&&release?VK_ACCESS_2_NONE:access;
            b->image=owner->image;b->subresourceRange=(VkImageSubresourceRange){owner->aspect,0,owner->mip_levels,0,owner->array_layers};
            if(count==BARRIER_BATCH){VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
                dependency.imageMemoryBarrierCount=count;dependency.pImageMemoryBarriers=images;barrier(command,&dependency);count=0;}
        }
        if(count){VkDependencyInfo dependency={0};dependency.sType=VK_STRUCTURE_TYPE_DEPENDENCY_INFO;
            dependency.imageMemoryBarrierCount=count;dependency.pImageMemoryBarriers=images;barrier(command,&dependency);}
    }
}
void ql_dx12_image_access_submitted(const QLDX12_IMAGE_ACCESS_BATCH *batch,VkResult status)
{
    if(!batch)return;
    for(UINT i=0;i<batch->count;++i){struct image_owner *owner=(void*)batch->owners[i];
        owner->external_state=status==VK_SUCCESS?IMAGE_RELEASED:IMAGE_UNCERTAIN;}
}

HRESULT ql_dx12_image_prepare_heap_mips(VkDevice d,PFN_vkGetDeviceProcAddr g,VkPhysicalDevice p,PFN_vkGetPhysicalDeviceFormatProperties2 fp,PFN_vkGetPhysicalDeviceImageFormatProperties2 ip,const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mips,BOOL shared,uintptr_t *out,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4])
{return prepare_image_mode(d,g,p,fp,ip,request,mips,shared?IMAGE_SHARED_HEAP:IMAGE_HEAP,NULL,out,requirements,linear);}
HRESULT ql_dx12_image_bind_heap(uintptr_t image,uintptr_t heap,uint64_t offset)
{
 struct image_owner *owner=(void*)image;QLDX12_HEAP_MEMORY memory={0};
 if(!owner || owner->memory || !(owner->shared.vk_flags&VK_IMAGE_CREATE_ALIAS_BIT) || owner->requires_dedicated || !owner->alignment || offset%owner->alignment)return E_INVALIDARG;
 HRESULT status=ql_dx12_buffer_retain_heap_memory(heap,owner->device,&memory);if(FAILED(status))return status;
 if(owner->external!=memory.external || memory.memory_type>=32 || !(owner->memory_type_bits&(1u<<memory.memory_type)) || offset>memory.bytes || owner->required_size>memory.bytes-offset){ql_dx12_buffer_destroy(heap);return E_INVALIDARG;}
 owner->heap_owner=heap;owner->heap_offset=offset;owner->memory=memory.memory;owner->shared.allocation_size=memory.bytes;owner->shared.memory_type_index=memory.memory_type;
 VkResult result=owner->bind(owner->device,owner->image,memory.memory,offset);owner->bound=result==VK_SUCCESS;
 if(owner->bound && memory.external && memory.imported){
  // Imported heap contents already belong to the sharing application. A
  // compatible image alias inherits their released GENERAL layout; clearing
  // here would destroy the producer's data before the first consumer access.
  owner->inherited_heap=TRUE;owner->external_state=IMAGE_RELEASED;
 }
 return result==VK_SUCCESS?S_OK:result==VK_ERROR_DEVICE_LOST?DXGI_ERROR_DEVICE_REMOVED:result==VK_ERROR_OUT_OF_HOST_MEMORY||result==VK_ERROR_OUT_OF_DEVICE_MEMORY?E_OUTOFMEMORY:E_FAIL;
}
uint64_t ql_dx12_image_heap_offset(uintptr_t image){return ((const struct image_owner*)image)->heap_offset;}
BOOL ql_dx12_image_inherits_heap_contents(uintptr_t image){const struct image_owner *owner=(void*)image;return owner && owner->bound && owner->inherited_heap;}

HRESULT ql_dx12_image_retain_heap_alias(uintptr_t handle,uintptr_t heap,uint64_t offset,
    const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mips,uintptr_t *output)
{
    struct image_owner *owner=(void*)handle;
    if(!owner || !request || !output)return E_INVALIDARG;
    const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *d=&owner->shared;
    if(!heap || owner->heap_owner!=heap || owner->heap_offset!=offset || !owner->bound ||
        !(d->vk_flags&VK_IMAGE_CREATE_ALIAS_BIT) || d->width!=request->width || d->height!=request->height ||
        d->format!=request->format || d->usage!=request->usage || d->node_mask!=request->node_mask ||
        d->resource_type!=request->resource_type || d->array_layers!=request->array_layers ||
        d->depth!=request->depth || d->sample_count!=request->sample_count ||
        d->linear_layout!=request->linear_layout || d->mip_levels!=mips)return S_FALSE;
    unsigned refs=atomic_load_explicit(&owner->references,memory_order_relaxed);
    do{if(!refs || refs==UINT32_MAX)return E_OUTOFMEMORY;}
    while(!atomic_compare_exchange_weak_explicit(&owner->references,&refs,refs+1,memory_order_relaxed,memory_order_relaxed));
    *output=handle;return S_OK;
}

/* A comparison view of a typed color resource owns a private depth image.
 * GPU commands refresh it at consumption time through a bitwise buffer copy;
 * source data and application resource state are never changed by this view. */
HRESULT ql_dx12_vk_comparison_view_create(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,
 PFN_vkGetPhysicalDeviceFormatProperties2 formats,PFN_vkGetPhysicalDeviceImageFormatProperties2 images,
 const VkPhysicalDeviceMemoryProperties *memory,uintptr_t original,UINT layer,UINT layers,UINT flags,
 UINT base,UINT mips,UINT format,UINT mapping,UINT min_lod_bits,uintptr_t *output)
{
 struct image_owner *source=(void*)original;
 if(!source || source->device!=device || !source->bound || !memory || !output || source->aspect!=VK_IMAGE_ASPECT_COLOR_BIT ||
    source->samples!=1 || source->is_volume || (flags!=4 && flags!=8 && flags!=32 && flags!=64) ||
    (format!=41 && format!=56) || (format==41?source->format!=VK_FORMAT_R32_SFLOAT:source->format!=VK_FORMAT_R16_UNORM) ||
    base>=source->mip_levels || !mips || mips>source->mip_levels-base || !layers || layer>=source->array_layers || layers>source->array_layers-layer)return E_INVALIDARG;
 float min_lod;memcpy(&min_lod,&min_lod_bits,4);
 if(!(min_lod>=0) || min_lod>(float)(base+mips-1))return E_INVALIDARG;
 unsigned references=atomic_load_explicit(&source->references,memory_order_relaxed);
 do{if(!references || references==UINT32_MAX)return E_OUTOFMEMORY;}
 while(!atomic_compare_exchange_weak_explicit(&source->references,&references,references+1,memory_order_relaxed,memory_order_relaxed));
 QLDX12_NATIVE_IMAGE_REQUEST request={.version=QLDX12_NI_IMAGE_VERSION,.size=sizeof(request),
  .width=source->extent.width>>base?source->extent.width>>base:1,.height=source->extent.height>>base?source->extent.height>>base:1,
  .format=format==41?QLDX12_NI_IMAGE_FORMAT_D32:QLDX12_NI_IMAGE_FORMAT_D16,.usage=QLDX12_NI_IMAGE_USAGE_DEPTH_TRANSFER,
  .node_mask=QLDX12_NI_IMAGE_NODE_MASK,.resource_type=source->view_type==VK_IMAGE_VIEW_TYPE_1D?QLDX12_NI_IMAGE_RESOURCE_TEXTURE1D:QLDX12_NI_IMAGE_RESOURCE_TEXTURE2D,
  .array_layers=layers,.depth=1,.sample_count=1};
 uintptr_t backing=0,view=0;QLDX12_BUFFER_REQUIREMENTS requirements={0};uint64_t linear[4]={0};
 HRESULT status=ql_dx12_image_prepare_mips(device,get,physical,formats,images,&request,mips,FALSE,&backing,&requirements,linear);
 if(FAILED(status))goto done;
 UINT type=UINT32_MAX;for(UINT i=0;i<memory->memoryTypeCount;++i)if(requirements.memory_type_bits&(1u<<i)){if(type==UINT32_MAX)type=i;if(memory->memoryTypes[i].propertyFlags&VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT){type=i;break;}}
 if(type==UINT32_MAX){status=E_NOINTERFACE;goto done;}
 status=ql_dx12_image_allocate(backing,requirements.allocation_size,type);if(FAILED(status))goto done;
 min_lod=min_lod>(float)base?min_lod-(float)base:0;memcpy(&min_lod_bits,&min_lod,4);
 status=ql_dx12_vk_image_view_create_mapped_mips(device,get,backing,0,layers,flags,0,mips,0,mapping,min_lod_bits,&view);if(FAILED(status))goto done;
 struct image_view_owner *owner=(void*)view;owner->comparison_source=original;
 owner->comparison_copy=(QLDX12_COMPARISON_COPY){.source=source->image,.destination=owner->image,
  .source_range=owner->range.barrier,.destination_range=owner->range.barrier,
  .source_idle=ql_dx12_vk_image_idle_layout(source->format),.texel_bytes=format==41?4:2};
 owner->comparison_copy.source_range.aspectMask=VK_IMAGE_ASPECT_COLOR_BIT;
 owner->comparison_copy.source_range.baseMipLevel+=base;owner->comparison_copy.source_range.baseArrayLayer=layer;
 const UINT first=owner->comparison_copy.source_range.baseMipLevel;
 owner->comparison_copy.extent=(VkExtent2D){source->extent.width>>first?source->extent.width>>first:1,source->extent.height>>first?source->extent.height>>first:1};
 *output=view;return S_OK;
 done:if(backing)ql_dx12_image_destroy(backing);ql_dx12_image_destroy(original);return status;
}
HRESULT ql_dx12_vk_image_view_comparison_copy(uintptr_t handle,VkDevice device,QLDX12_COMPARISON_COPY *output)
{
 const struct image_view_owner *view=(const void*)handle;
 if(!view || view->device!=device || !output)return E_INVALIDARG;
 *output=view->comparison_copy;return S_OK;
}

HRESULT ql_dx12_vk_image_view_shader_ranges(uintptr_t handle,VkDevice device,VkImageAspectFlags *aspect,VkImageSubresourceRange *allocation)
{
 const struct image_view_owner *view=(const void*)handle;
 if(!view || view->device!=device || !view->backing || !aspect || !allocation)return E_INVALIDARG;
 const struct image_owner *image=(const void*)view->backing;
 *aspect=view->sampled_aspect;*allocation=(VkImageSubresourceRange){image->aspect,0,image->mip_levels,0,image->array_layers};return S_OK;
}

VkImageTiling ql_dx12_image_tiling(uintptr_t handle){const struct image_owner *owner=(void*)handle;return owner->tiling;}
VkImageUsageFlags ql_dx12_image_usage(uintptr_t handle){const struct image_owner *owner=(void*)handle;return owner->usage;}

BOOL ql_dx12_image_memory_allocation(uintptr_t handle,uint64_t *bytes,uint32_t *memory_type)
{
 const struct image_owner *owner=(const void*)handle;
 if(!owner || !owner->memory || owner->heap_owner || !owner->bound || !bytes || !memory_type)return FALSE;
 *bytes=owner->shared.allocation_size;*memory_type=owner->shared.memory_type_index;return *bytes!=0;
}

/* A sparse image owns address space only. Physical memory remains owned by
 * the exact retained heap leases until its bind receipt is acknowledged. */
BOOL ql_dx12_image_is_sparse(uintptr_t handle){const struct image_owner *o=(const void*)handle;return o&&o->sparse;}
HRESULT ql_dx12_image_prepare_sparse(VkDevice d,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 formats,PFN_vkGetPhysicalDeviceImageFormatProperties2 images,const QLDX12_NATIVE_IMAGE_REQUEST *request,UINT mips,BOOL shared,uintptr_t *output,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t facts[4]){
    uint64_t linear[4]={0};HRESULT status=prepare_image_mode(d,get,physical,formats,images,request,mips,shared?IMAGE_SHARED_SPARSE:IMAGE_SPARSE,NULL,output,requirements,linear);
    if(SUCCEEDED(status)){const struct image_owner *o=(const void*)*output;facts[0]=o->sparse_granularity.width;facts[1]=o->sparse_granularity.height;facts[2]=o->sparse_granularity.depth;facts[3]=o->sparse_tiles;}return status;
}
HRESULT ql_dx12_image_sparse_binding(uintptr_t handle,uintptr_t heap,VkDevice device,uint64_t tile,uint64_t heap_offset,VkSparseImageMemoryBind *output){
    const struct image_owner *o=(const void*)handle;
    if(!o||!o->sparse||o->device!=device||!output||tile>=o->sparse_tiles)return E_INVALIDARG;
    VkSparseImageMemoryBind bind={0};UINT width=o->extent.width,height=o->extent.height,volume=o->depth;
    /* D3D subresource order is mip within array layer. */
    uint64_t per_layer=o->sparse_tiles/o->array_layers;UINT layer=(UINT)(tile/per_layer);tile%=per_layer;
    for(UINT mip=0;mip<o->mip_levels;++mip){UINT x=width/o->sparse_granularity.width+(width%o->sparse_granularity.width!=0),y=height/o->sparse_granularity.height+(height%o->sparse_granularity.height!=0),z=volume/o->sparse_granularity.depth+(volume%o->sparse_granularity.depth!=0);uint64_t n=(uint64_t)x*y*z;if(tile<n){bind.subresource=(VkImageSubresource){o->aspect,mip,layer};bind.offset=(VkOffset3D){(int32_t)((tile%x)*o->sparse_granularity.width),(int32_t)(((tile/x)%y)*o->sparse_granularity.height),(int32_t)((tile/((uint64_t)x*y))*o->sparse_granularity.depth)};bind.extent=(VkExtent3D){width-(UINT)bind.offset.x,height-(UINT)bind.offset.y,volume-(UINT)bind.offset.z};if(bind.extent.width>o->sparse_granularity.width)bind.extent.width=o->sparse_granularity.width;if(bind.extent.height>o->sparse_granularity.height)bind.extent.height=o->sparse_granularity.height;if(bind.extent.depth>o->sparse_granularity.depth)bind.extent.depth=o->sparse_granularity.depth;break;}tile-=n;width=width>1?width>>1:1;height=height>1?height>>1:1;volume=volume>1?volume>>1:1;}
    if(heap){QLDX12_HEAP_MEMORY memory={0};HRESULT status=ql_dx12_buffer_retain_heap_memory(heap,device,&memory);if(FAILED(status))return status;
        BOOL valid=o->external==memory.external && memory.memory_type<32 && (o->memory_type_bits&(1u<<memory.memory_type)) && !(heap_offset%65536) && heap_offset<=memory.bytes && 65536<=memory.bytes-heap_offset;
        if(valid){bind.memory=memory.memory;bind.memoryOffset=heap_offset;}ql_dx12_buffer_destroy(heap);if(!valid)return E_NOINTERFACE;
    }else if(heap_offset)return E_INVALIDARG;
    *output=bind;return S_OK;
}
