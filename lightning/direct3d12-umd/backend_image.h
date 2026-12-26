/* Module: lightning.direct3d12_umd.backend_image
 * Purpose: Own a genuine dedicated optimal color image behind Rust policy.
 * Created: 2026-10-24
 * Architecture: Official Vulkan types and partial-object cleanup only; no native
 * heap tiling, GPUVA, row pitch or CPU mapping contract is invented here.
 */
#pragma once
#include "backend_buffer.h"
#include "native_image_contract.h"

enum { QLDX12_IMAGE_VIEW_UINT_CLEAR = 256 };
VkFormat ql_dx12_vk_uint_clear_format(VkFormat format);
VkFormat ql_dx12_vk_uint_copy_format(VkFormat format);
HRESULT ql_dx12_image_copy_uint_format(uintptr_t,VkDevice,BOOL,VkFormat*);
enum { QLDX12_FORMAT_VERTEX = 1, QLDX12_FORMAT_BLEND = 2, QLDX12_FORMAT_SAMPLED = 4, QLDX12_FORMAT_BUFFER = 8, QLDX12_FORMAT_GATHER = 16, QLDX12_FORMAT_UAV_READ = 32, QLDX12_FORMAT_UAV_WRITE = 64 };

static inline BOOL ql_dx12_rgb32(uint32_t format){return format>=5 && format<=8;}
static inline BOOL ql_dx12_packed_rgb(uint32_t format){return format==68 || format==69;}
static inline BOOL ql_dx12_converted_texture(uint32_t format){return ql_dx12_rgb32(format)||ql_dx12_packed_rgb(format);}
VkFormat ql_dx12_vk_color_format(uint32_t format);
BOOL ql_dx12_vk_color_copy_compatible(VkFormat source,VkFormat destination);
BOOL ql_dx12_image_opaque_alpha(uintptr_t);
static inline BOOL ql_dx12_bgrx(uint32_t format){return format==88||format==92||format==93;}
BOOL ql_dx12_vk_depth_color_copy_compatible(VkFormat,VkFormat);
BOOL ql_dx12_vk_reinterpret_copy_compatible(VkFormat source,VkFormat destination);
VkImageType ql_dx12_image_type(uintptr_t owner);
VkFormat ql_dx12_vk_image_format(uint32_t format);
VkFormat ql_dx12_vk_image_request_format(uint32_t format,uint32_t usage);
static inline uint32_t ql_dx12_vk_block_bytes(VkFormat format);
static inline VkImageLayout ql_dx12_vk_color_idle_layout(VkFormat format){return format==VK_FORMAT_E5B9G9R9_UFLOAT_PACK32||ql_dx12_vk_block_bytes(format)?VK_IMAGE_LAYOUT_GENERAL:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;}
static inline VkImageAspectFlags ql_dx12_vk_depth_aspects(VkFormat format){switch(format){case VK_FORMAT_D16_UNORM:case VK_FORMAT_D32_SFLOAT:return VK_IMAGE_ASPECT_DEPTH_BIT;case VK_FORMAT_D24_UNORM_S8_UINT:case VK_FORMAT_D32_SFLOAT_S8_UINT:return VK_IMAGE_ASPECT_DEPTH_BIT|VK_IMAGE_ASPECT_STENCIL_BIT;default:return 0;}}
static inline VkImageLayout ql_dx12_vk_image_idle_layout(VkFormat format){return ql_dx12_vk_depth_aspects(format)?VK_IMAGE_LAYOUT_DEPTH_STENCIL_ATTACHMENT_OPTIMAL:ql_dx12_vk_color_idle_layout(format);}
uint32_t ql_dx12_vk_color_scalar(VkFormat format);
uint32_t ql_dx12_vk_color_component_bits(VkFormat format,uint32_t component);
BOOL ql_dx12_image_blendable(uintptr_t owner);
VkImageAspectFlags ql_dx12_image_aspect(uintptr_t owner);

/* Rust retains the selected device and admits the exact scalar request. Query
 * creates the image but no memory; the caller destroys that owned image after
 * inspecting requirements, or allocates it before registry publication. */
HRESULT ql_dx12_image_prepare(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties,
    const QLDX12_NATIVE_IMAGE_REQUEST *request, BOOL shared, uintptr_t *output,
    QLDX12_BUFFER_REQUIREMENTS *requirements, uint64_t linear[4]);
HRESULT ql_dx12_image_prepare_mips(VkDevice device,PFN_vkGetDeviceProcAddr get,VkPhysicalDevice physical,PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,PFN_vkGetPhysicalDeviceImageFormatProperties2 image_properties,const QLDX12_NATIVE_IMAGE_REQUEST *request,uint32_t mip_levels,BOOL shared,uintptr_t *output,QLDX12_BUFFER_REQUIREMENTS *requirements,uint64_t linear[4]);
uint32_t ql_dx12_image_mip_levels(uintptr_t owner);
HRESULT ql_dx12_vk_image_view_create_mips(VkDevice device,PFN_vkGetDeviceProcAddr get,uintptr_t image,uint32_t layer,uint32_t layers,uint32_t flags,uint32_t base_mip,uint32_t mip_levels,uintptr_t *output);
HRESULT ql_dx12_image_allocate(uintptr_t owner, uint64_t bytes, uint32_t type);
HRESULT ql_dx12_image_export_blob(uintptr_t owner, uint32_t *output);
void ql_dx12_image_destroy(uintptr_t owner);
/* Synchronous internal borrow; Rust excludes destruction and pins the image
 * through every actual initialization submission until completion/safe drain. */
BOOL ql_dx12_image_handle(uintptr_t owner, VkDevice expected, VkImage *image, VkFormat *format);

/* A native typed initialized-image lease retains the image and selected device
 * across construction, failed-publication cleanup and the complete view lifetime.
 * Only an opaque owner crosses Rust; this is never a descriptor CPU/GPU address. */
uint32_t ql_dx12_image_array_layers(uintptr_t owner);
BOOL ql_dx12_image_subresource(uintptr_t owner,uint64_t index,VkImageSubresourceLayers *output);
uint32_t ql_dx12_image_depth(uintptr_t owner);
uint32_t ql_dx12_image_samples(uintptr_t owner);
HRESULT ql_dx12_vk_image_view_storage_access(uintptr_t,VkDevice,UINT);

typedef struct QLDX12_ATTACHMENT_RANGE {
    VkImageSubresourceRange barrier;
    uint32_t framebuffer_layers;
    uint32_t read_only_flags;
    BOOL blendable;
    VkFormat format;
} QLDX12_ATTACHMENT_RANGE;

HRESULT ql_dx12_vk_image_view_create(VkDevice expected, PFN_vkGetDeviceProcAddr get,
    uintptr_t image_owner, uint32_t layer, uint32_t layer_count, uint32_t read_only_flags, uintptr_t *output);
HRESULT ql_dx12_vk_image_storage_view_create_typed_slices(VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t,uint32_t,uint32_t,uint32_t,BOOL,uint32_t,uintptr_t*);
HRESULT ql_dx12_vk_image_storage_view_create_slices(VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t,uint32_t,uint32_t,uint32_t,BOOL,uintptr_t*);
HRESULT ql_dx12_vk_image_view_create_typed_mips(VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uintptr_t*);
void ql_dx12_vk_image_view_destroy(uintptr_t owner);

/* Caller retains the exact typed descriptor/image lease across every submission
 * attempt; these genuine handles remain inside the official Vulkan C boundary. */
HRESULT ql_dx12_vk_image_view_borrow(uintptr_t owner, VkDevice expected,
    VkImage *image, VkImageView *view, VkExtent2D *extent, QLDX12_ATTACHMENT_RANGE *range);

BOOL ql_dx12_image_resolve_pair(uintptr_t source, uintptr_t destination, VkDevice device,
    uint32_t source_layer, uint32_t destination_layer, VkImage *src, VkImage *dst, VkExtent2D *extent);

BOOL ql_dx12_image_copy_pair(uintptr_t source, uintptr_t destination, VkDevice device,
    VkImage *src, VkImage *dst, VkExtent3D *extent, uint32_t *layers);

HRESULT ql_dx12_vk_image_view_format(uintptr_t owner,VkDevice expected,VkFormat *format,uint32_t *samples);

uint32_t ql_dx12_native_color_texel_bytes(uint32_t format);

static inline BOOL ql_dx12_color_typeless(uint32_t format){switch(format){
#define QL_TYPELESS_COLOR(dxgi,vk,bytes,group) case dxgi:return TRUE;
 QLDX12_NATIVE_TYPELESS_COLOR_FORMATS(QL_TYPELESS_COLOR)
#undef QL_TYPELESS_COLOR
 default:return FALSE;}}
static inline BOOL ql_dx12_block_typeless(uint32_t format){switch(format){
#define QL_TYPELESS_DXGI(dxgi,vk,bytes,group) case dxgi:return TRUE;
 QLDX12_NATIVE_TYPELESS_BLOCK_FORMATS(QL_TYPELESS_DXGI)
#undef QL_TYPELESS_DXGI
 default:return FALSE;}}
static inline uint32_t ql_dx12_block_bytes(uint32_t format){switch(format){
#define QL_BLOCK_DXGI(dxgi,vk,bytes,group) case dxgi:return bytes;
 QLDX12_NATIVE_BLOCK_FORMATS(QL_BLOCK_DXGI)
 QLDX12_NATIVE_TYPELESS_BLOCK_FORMATS(QL_BLOCK_DXGI)
#undef QL_BLOCK_DXGI
 default:return 0;}}
static inline uint32_t ql_dx12_vk_block_bytes(VkFormat format){switch(format){
#define QL_BLOCK_VK(dxgi,vk,bytes,group) case vk:return bytes;
 QLDX12_NATIVE_BLOCK_FORMATS(QL_BLOCK_VK)
#undef QL_BLOCK_VK
 default:return 0;}}
static inline uint32_t ql_dx12_vk_copy_element_bytes(VkFormat format){uint32_t block=ql_dx12_vk_block_bytes(format);if(block)return block;switch(format){
#define QL_COLOR_VK_BYTES(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case vk:return bytes;
 QLDX12_NATIVE_COLOR_FORMATS(QL_COLOR_VK_BYTES)
#undef QL_COLOR_VK_BYTES
 default:return 0;}}
static inline VkFormat ql_dx12_storage_image_format(uint32_t format){switch(format){
#define QL_STORAGE_IMAGE_FORMAT(dxgi,vk,bytes,scalar,group,channels,bits,encoding) case dxgi:return encoding!=5 && dxgi!=67 && dxgi!=85 && dxgi!=86?vk:VK_FORMAT_UNDEFINED;
 QLDX12_NATIVE_COLOR_FORMATS(QL_STORAGE_IMAGE_FORMAT)
#undef QL_STORAGE_IMAGE_FORMAT
 default:return VK_FORMAT_UNDEFINED;}}
static inline uint32_t ql_dx12_copy_element_bytes(uint32_t format){if(format==39||format==40)return 4;if(format==53||format==55)return 2;uint32_t block=ql_dx12_block_bytes(format);return block?block:ql_dx12_packed_rgb(format)?4:ql_dx12_native_color_texel_bytes(format);}
static inline BOOL ql_dx12_depth_footprint_format(VkFormat image,VkImageAspectFlags aspect,uint32_t footprint){
 if(aspect==VK_IMAGE_ASPECT_STENCIL_BIT)return (image==VK_FORMAT_D24_UNORM_S8_UINT||image==VK_FORMAT_D32_SFLOAT_S8_UINT)&&footprint>=60&&footprint<=64;
 if(aspect!=VK_IMAGE_ASPECT_DEPTH_BIT)return FALSE;
 if(image==VK_FORMAT_D16_UNORM)return footprint>=53&&footprint<=59;
 return (image==VK_FORMAT_D32_SFLOAT||image==VK_FORMAT_D24_UNORM_S8_UINT||image==VK_FORMAT_D32_SFLOAT_S8_UINT)&&footprint>=39&&footprint<=43;
}
static inline uint32_t ql_dx12_copy_block_width(uint32_t format){return ql_dx12_block_bytes(format)?4u:ql_dx12_packed_rgb(format)?2u:1u;}
static inline uint32_t ql_dx12_copy_block_height(uint32_t format){return ql_dx12_block_bytes(format)?4u:1u;}
static inline uint32_t ql_dx12_copy_block_extent(uint32_t format){return ql_dx12_copy_block_width(format);}

VkExtent3D ql_dx12_image_full_extent(uintptr_t owner);

static inline VkImageLayout ql_dx12_dxgi_idle_layout(uint32_t format){return format==67||ql_dx12_block_bytes(format)?VK_IMAGE_LAYOUT_GENERAL:VK_IMAGE_LAYOUT_COLOR_ATTACHMENT_OPTIMAL;}

/* Original dedicated-allocation facts. Blob IDs are paired-ICD handles, not
 * Windows shared resource handles. Import never clears or transitions content. */
HRESULT ql_dx12_image_shared_allocation(uintptr_t,QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *);
HRESULT ql_dx12_image_export_allocation(uintptr_t,uint32_t *,QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *);
HRESULT ql_dx12_image_import_shared(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,
    PFN_vkGetPhysicalDeviceFormatProperties2,PFN_vkGetPhysicalDeviceImageFormatProperties2,
    const VkPhysicalDeviceMemoryProperties *,uint32_t,const QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION *,
    uintptr_t *,QLDX12_BUFFER_REQUIREMENTS *,uint64_t[4]);

/* The current native registry pins every consumed image/view through its receipt.
 * Batches reuse that registry's backing capacity; no process-global handle list. */
typedef struct QLDX12_IMAGE_ACCESS_BATCH {
    uintptr_t owners[QLDX12_NI_IMAGE_BACKING_CAPACITY];
    uint32_t count;
    HRESULT status;
} QLDX12_IMAGE_ACCESS_BATCH;
HRESULT ql_dx12_image_access_add(QLDX12_IMAGE_ACCESS_BATCH *,uintptr_t,VkDevice);
HRESULT ql_dx12_image_view_backing(uintptr_t,VkDevice,uintptr_t *);
void ql_dx12_image_access_barrier(const QLDX12_IMAGE_ACCESS_BATCH *,uint32_t,
    VkCommandBuffer,PFN_vkCmdPipelineBarrier2,BOOL);
void ql_dx12_image_access_submitted(const QLDX12_IMAGE_ACCESS_BATCH *,VkResult);

HRESULT ql_dx12_image_prepare_heap_mips(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,PFN_vkGetPhysicalDeviceImageFormatProperties2,const QLDX12_NATIVE_IMAGE_REQUEST*,uint32_t,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*,uint64_t[4]);
HRESULT ql_dx12_image_bind_heap(uintptr_t image,uintptr_t heap,uint64_t offset);
uint64_t ql_dx12_image_heap_offset(uintptr_t image);
BOOL ql_dx12_image_inherits_heap_contents(uintptr_t image);

HRESULT ql_dx12_image_retain_heap_alias(uintptr_t,uintptr_t,uint64_t,const QLDX12_NATIVE_IMAGE_REQUEST*,uint32_t,uintptr_t*);

HRESULT ql_dx12_vk_image_view_create_mapped_mips(VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uintptr_t*);

#define QLDX12_IMAGE_VIEW_COMPARISON_COPY 512u
typedef struct QLDX12_COMPARISON_COPY {
 VkImage source,destination;
 VkImageSubresourceRange source_range,destination_range;
 VkExtent2D extent;
 VkImageLayout source_idle;
 uint32_t texel_bytes;
} QLDX12_COMPARISON_COPY;
HRESULT ql_dx12_vk_comparison_view_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,PFN_vkGetPhysicalDeviceImageFormatProperties2,const VkPhysicalDeviceMemoryProperties*,uintptr_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uint32_t,uintptr_t*);
HRESULT ql_dx12_vk_image_view_comparison_copy(uintptr_t,VkDevice,QLDX12_COMPARISON_COPY*);

HRESULT ql_dx12_vk_image_view_shader_ranges(uintptr_t,VkDevice,VkImageAspectFlags*,VkImageSubresourceRange*);

VkImageTiling ql_dx12_image_tiling(uintptr_t);
VkImageUsageFlags ql_dx12_image_usage(uintptr_t);

HRESULT ql_dx12_image_copy_view_format(uintptr_t,VkDevice,BOOL,VkImageAspectFlags,VkFormat*);

/* Exact independent VkDeviceMemory only; placed images borrow an already counted heap. */
BOOL ql_dx12_image_memory_allocation(uintptr_t,uint64_t*,uint32_t*);

BOOL ql_dx12_image_is_sparse(uintptr_t);
HRESULT ql_dx12_image_prepare_sparse(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,PFN_vkGetPhysicalDeviceImageFormatProperties2,const QLDX12_NATIVE_IMAGE_REQUEST*,UINT,BOOL,uintptr_t*,QLDX12_BUFFER_REQUIREMENTS*,uint64_t[4]);
HRESULT ql_dx12_image_sparse_binding(uintptr_t,uintptr_t,VkDevice,uint64_t,uint64_t,VkSparseImageMemoryBind*);
