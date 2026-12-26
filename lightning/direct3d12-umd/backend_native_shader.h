/* Module: lightning.direct3d12_umd.backend_native_shader
 * Purpose: Own real empty Vulkan layouts and shader modules for native objects.
 * Created: 2026-10-24
 * Architecture: Rust/native owners validate bytecode/stages and retain the
 * selected device. This shim uses official Vulkan layouts and returns opaque
 * internal owners; it never advertises a native device, pipeline or draw path.
 */
#pragma once
#include <windows.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "shader_contract.h"
#include "backend_descriptor_windows.h"
extern unsigned char ql_dx12_native_alpha_guarded_spirv(const uint32_t*,SIZE_T);
extern unsigned char ql_dx12_native_point_size_one_spirv(const uint32_t*,SIZE_T);
BOOL ql_dx12_vk_shader_point_size_one(uintptr_t,VkDevice);
extern uint64_t ql_dx12_native_shader_output_budget(const uint32_t*,SIZE_T,uint32_t);
HRESULT ql_dx12_vk_shader_output_budget(uintptr_t,VkDevice,BOOL,uint32_t*,uint32_t*);
BOOL ql_dx12_vk_shader_alpha_guard(uintptr_t,VkDevice);

/* Caller retains a live selected device and excludes object retirement through
 * this call. Constructors preserve output on failure. Native layouts contain
 * the requested push constants and an optional typed descriptor set at set0. */
HRESULT ql_dx12_vk_root_layout_create(VkDevice device,PFN_vkGetDeviceProcAddr get,uint32_t words,uintptr_t *owner);
HRESULT ql_dx12_vk_empty_layout_create(VkDevice device,
    PFN_vkGetDeviceProcAddr get, uintptr_t *owner);
/* Borrow a compiler-copied, four-byte-aligned valid SPIR-V array only during
 * create. The Rust/native owner checks bounded sizes, execution stage and
 * resource compatibility first. No compiler allocation/pCode survives return. */
HRESULT ql_dx12_vk_shader_create(VkDevice device, PFN_vkGetDeviceProcAddr get,
    const uint32_t *words, SIZE_T bytes, uintptr_t *owner);
/* Rust ensures unique live ownership, the selected device remains alive and
 * no pending command/pipeline operation can still require the layout object.
 * These cleanup calls remain valid after a terminal lost-device observation. */
void ql_dx12_vk_layout_destroy(uintptr_t owner);
void ql_dx12_vk_shader_destroy(uintptr_t owner);

/* Typed native claims pin these owners. Only this C boundary views Vulkan
 * handles; the expected device must match the selected device exactly. */
HRESULT ql_dx12_vk_layout_view(uintptr_t owner, VkDevice expected, VkPipelineLayout *layout);
HRESULT ql_dx12_vk_shader_view(uintptr_t owner, VkDevice expected, VkShaderModule *module);

HRESULT ql_dx12_vk_layout_constants(uintptr_t owner,VkDevice expected,VkPipelineLayout *layout,uint32_t *words);

void ql_dx12_vk_layout_attach_null_cbv(uintptr_t layout,uintptr_t buffer,void (*destroy)(uintptr_t));
HRESULT ql_dx12_vk_layout_null_cbv(uintptr_t layout,VkDevice expected,uintptr_t *buffer);

HRESULT ql_dx12_vk_root_descriptor_layout_create(VkDevice,PFN_vkGetDeviceProcAddr,uint32_t,uint64_t,uint64_t,uint64_t,uint64_t,uintptr_t *);
HRESULT ql_dx12_vk_layout_uniform_set(uintptr_t,VkDevice,VkDescriptorSetLayout *,uint32_t *);

HRESULT ql_dx12_vk_shader_set_sampled_bindings(uintptr_t,const uint64_t [2]);
HRESULT ql_dx12_vk_shader_sampled_bindings(uintptr_t,VkDevice,uint64_t [2]);

HRESULT ql_dx12_vk_layout_add_sampling(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits *,const uint64_t [2],const uint64_t [2],uintptr_t *);

HRESULT ql_dx12_vk_layout_descriptor_counts(uintptr_t,VkDevice,uint32_t [3]);

HRESULT ql_dx12_vk_shader_set_descriptor_bindings(uintptr_t,const uint64_t [3]);
HRESULT ql_dx12_vk_shader_descriptor_bindings(uintptr_t,VkDevice,uint64_t [3]);
HRESULT ql_dx12_vk_layout_add_resources(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits *,const uint64_t [3],const uint64_t [3],uintptr_t *);

HRESULT ql_dx12_vk_shader_set_resource_bindings(uintptr_t,const uint64_t [4]);
HRESULT ql_dx12_vk_shader_storage_bindings(uintptr_t,VkDevice,uint64_t *);
HRESULT ql_dx12_vk_layout_add_storage(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits *,const uint64_t [4],const uint64_t [4],uintptr_t *);
HRESULT ql_dx12_vk_layout_resource_counts(uintptr_t,VkDevice,uint32_t [4]);

HRESULT ql_dx12_vk_shader_compute_bindings(uintptr_t,VkDevice,uint64_t [6]);
HRESULT ql_dx12_vk_layout_add_compute(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t [6],uintptr_t*);
HRESULT ql_dx12_vk_layout_bounds(uintptr_t,VkDevice,VkDescriptorSetLayout*);

HRESULT ql_dx12_vk_shader_set_compute_bindings(uintptr_t,const uint64_t [2]);

HRESULT ql_dx12_vk_layout_add_graphics_resources(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t [6],const uint64_t [6],uintptr_t*);

HRESULT ql_dx12_vk_root_descriptor_layout_create_geometry(VkDevice,PFN_vkGetDeviceProcAddr,uint32_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uintptr_t*);
HRESULT ql_dx12_vk_layout_add_geometry_resources(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],uintptr_t*);

uint64_t ql_dx12_native_shader_input_budget(const uint32_t*,SIZE_T);
HRESULT ql_dx12_vk_shader_geometry_limits(uintptr_t,VkDevice,const VkPhysicalDeviceLimits*,uint32_t);

HRESULT ql_dx12_vk_shader_geometry_topology(uintptr_t,VkDevice,VkPrimitiveTopology*);

extern uint64_t ql_dx12_native_tessellation_patch_budget(const uint32_t*,SIZE_T);

HRESULT ql_dx12_vk_root_descriptor_layout_create_tessellation(VkDevice,PFN_vkGetDeviceProcAddr,uint32_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uint64_t,uintptr_t*);
HRESULT ql_dx12_vk_layout_add_shader_resources(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],uintptr_t*);

HRESULT ql_dx12_vk_shader_tessellation_limits(uintptr_t,uintptr_t,VkDevice,const VkPhysicalDeviceLimits*,UINT,UINT*);

HRESULT ql_dx12_vk_shader_stream_output(uintptr_t,VkDevice,UINT*);

extern uint8_t ql_dx12_native_stream_output_budget(const uint32_t*,SIZE_T,uint32_t*);

HRESULT ql_dx12_vk_shader_set_rasterizer_discard(uintptr_t handle,BOOL discard);
BOOL ql_dx12_vk_shader_rasterizer_discard(uintptr_t handle);
void ql_dx12_vk_shader_retain(uintptr_t);
HRESULT ql_dx12_vk_shader_capture_variant(uintptr_t,PFN_vkGetDeviceProcAddr,UINT,uintptr_t*);

HRESULT ql_dx12_vk_shader_descriptor_arrays(uintptr_t,VkDevice,UINT[64]);
HRESULT ql_dx12_vk_layout_add_shader_array_resources(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const UINT[64],uintptr_t*);

HRESULT ql_dx12_vk_layout_add_compute_arrays(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const UINT[64],uintptr_t*);

HRESULT ql_dx12_vk_shader_image_shapes(uintptr_t,uint16_t[64]);
HRESULT ql_dx12_vk_shader_shareable_images(uintptr_t,uint64_t*);
HRESULT ql_dx12_vk_shader_shareable_srvs(uintptr_t,uint16_t[64]);
BOOL ql_dx12_vk_shader_storage_shape_matches(uintptr_t,UINT,uint16_t);

HRESULT ql_dx12_vk_shader_sampler_modes(uintptr_t,uint64_t [2]);

HRESULT ql_dx12_vk_shader_storage_images(uintptr_t,VkDevice,uint64_t*);
HRESULT ql_dx12_vk_layout_storage_image_count(uintptr_t,VkDevice,UINT*);
HRESULT ql_dx12_vk_layout_add_compute_storage_images(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const UINT[64],uint64_t,uintptr_t*);

HRESULT ql_dx12_vk_shader_storage_image_info(uintptr_t,uint64_t*,uint16_t[64]);

HRESULT ql_dx12_vk_layout_add_shader_storage_images(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const UINT[64],const uint64_t[5],uintptr_t*);

HRESULT ql_dx12_vk_shader_buffer_namespaces(uintptr_t,VkDevice,uint64_t*);
typedef struct QLDX12_STAGE_BINDING_REMAP {UINT bindings[64],words[64];} QLDX12_STAGE_BINDING_REMAP;
_Static_assert(sizeof(QLDX12_STAGE_BINDING_REMAP)==512,"Rust stage binding map ABI");
HRESULT ql_dx12_vk_layout_stage_remaps(uintptr_t,const QLDX12_STAGE_BINDING_REMAP[5]);
typedef struct QLDX12_STAGE_ARRAY_REMAP {UINT first[64],counts[64];} QLDX12_STAGE_ARRAY_REMAP;
_Static_assert(sizeof(QLDX12_STAGE_ARRAY_REMAP)==512,"Rust stage array map ABI");
HRESULT ql_dx12_vk_layout_stage_array_remaps(uintptr_t,const QLDX12_STAGE_ARRAY_REMAP[5]);
#define QLDX12_STATIC_SAMPLER_BANK_CAPACITY 320u
VkDevice ql_dx12_vk_layout_device(uintptr_t);
HRESULT ql_dx12_vk_layout_static_samplers(uintptr_t,VkDevice,UINT,const VkSampler*,const VkShaderStageFlags*,const uint64_t*);
UINT ql_dx12_vk_layout_static_sampler_count(uintptr_t,VkDevice);
HRESULT ql_dx12_vk_layout_static_sampler_set(uintptr_t,VkDevice,VkDescriptorSet*);
/* A zero result view borrows the already-retained source module. Nonzero views
 * are construction owners and must be destroyed on every outcome. */
HRESULT ql_dx12_vk_shader_for_layout(uintptr_t,uintptr_t,UINT,VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t*);
HRESULT ql_dx12_vk_layout_add_compute_namespaces(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const UINT[64],uint64_t,uint64_t,uintptr_t*);

HRESULT ql_dx12_vk_shader_with_buffer_namespaces(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,uint64_t,uintptr_t*);
HRESULT ql_dx12_vk_layout_add_shader_namespaces(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const UINT[64],const uint64_t[5],uint64_t,uintptr_t*);

HRESULT ql_dx12_vk_shader_set_descriptor_windows(uintptr_t,const QLDX12_DESCRIPTOR_WINDOW[256]);
HRESULT ql_dx12_vk_shader_descriptor_windows(uintptr_t,VkDevice,uint64_t,QLDX12_DESCRIPTOR_WINDOW[256]);
HRESULT ql_dx12_vk_shader_with_descriptor_windows(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,uint64_t,const QLDX12_DESCRIPTOR_WINDOW[256],uintptr_t*);
HRESULT ql_dx12_vk_layout_add_compute_windows(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const UINT[64],uint64_t,uint64_t,const QLDX12_DESCRIPTOR_WINDOW[256],uintptr_t*);
HRESULT ql_dx12_vk_layout_add_shader_windows(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const UINT[64],const uint64_t[5],uint64_t,const QLDX12_DESCRIPTOR_WINDOW[256],uintptr_t*);

/* CPU-only immutable compiled input survives original shader retirement. */
uintptr_t ql_dx12_vk_shader_comment_retain(uintptr_t,VkDevice);
void ql_dx12_shader_comment_release(uintptr_t);
HRESULT ql_dx12_shader_comments(UINT,const uintptr_t*,uint16_t*,SIZE_T*);

/* Versioned little-endian compiled code and binding metadata. These internal
 * components are not complete PSO blobs. Source is immutable after publication. */
HRESULT ql_dx12_shader_cache_data(uintptr_t,SIZE_T*,void*);
HRESULT ql_dx12_vk_shader_restore(VkDevice,PFN_vkGetDeviceProcAddr,const void*,SIZE_T,uintptr_t*);

/* Native logical metadata is finalized before publication, then shared with
 * the compiled CPU payload through all PSO leases. Callers pin the live owner. */
HRESULT ql_dx12_vk_shader_set_native_metadata(uintptr_t,const void*,SIZE_T);
HRESULT ql_dx12_vk_shader_cache_data(uintptr_t,SIZE_T*,void*);
HRESULT ql_dx12_shader_cache_native_data(const void*,SIZE_T,const void**,SIZE_T*);
typedef HRESULT (*QLDX12_SHADER_RESTORE_CREATE)(uintptr_t,const uint32_t*,SIZE_T,uintptr_t*);
HRESULT ql_dx12_shader_cache_restore_using(QLDX12_SHADER_RESTORE_CREATE,uintptr_t,const void*,SIZE_T,uintptr_t*);
HRESULT ql_dx12_vk_shader_execution_info(uintptr_t,UINT[2]);
HRESULT ql_dx12_vk_shader_cached_bindings(uintptr_t,uint64_t[6]);

/* Auxiliary application counters are independent scalar storage descriptors. */
HRESULT ql_dx12_vk_shader_counter_bindings(uintptr_t,uint64_t*);
HRESULT ql_dx12_vk_layout_add_compute_windows_counters(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const UINT[64],uint64_t,uint64_t,const QLDX12_DESCRIPTOR_WINDOW[256],uint64_t,uintptr_t*);
HRESULT ql_dx12_vk_layout_add_shader_windows_counters(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,const VkPhysicalDeviceLimits*,const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const uint64_t[6],const UINT[64],const uint64_t[5],uint64_t,const QLDX12_DESCRIPTOR_WINDOW[256],const uint64_t[5],uintptr_t*);

HRESULT ql_dx12_vk_shader_dual_source(uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t *);

BOOL ql_dx12_vk_shader_polygon_output(uintptr_t,VkDevice);
BOOL ql_dx12_vk_shader_output_coverage(uintptr_t,VkDevice);
BOOL ql_dx12_vk_shader_output_depth(uintptr_t,VkDevice);

BOOL ql_dx12_vk_shader_writes_coverage(uintptr_t);

HRESULT ql_dx12_vk_shader_link_outputs(uintptr_t,uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t*);
HRESULT ql_dx12_vk_shader_link_inputs(uintptr_t,uintptr_t,VkDevice,PFN_vkGetDeviceProcAddr,uintptr_t*);

BOOL ql_dx12_vk_shader_sample_frequency(uintptr_t,VkDevice);
BOOL ql_dx12_vk_shader_raster_sample_query(uintptr_t,VkDevice);

HRESULT ql_dx12_vk_layout_texel_count(uintptr_t,VkDevice,UINT*);
HRESULT ql_dx12_vk_layout_storage_texel_count(uintptr_t,VkDevice,UINT*);

/* Only the layout whose destructor owns the allocation returns its null buffer. */
uintptr_t ql_dx12_vk_layout_owned_null_buffer(uintptr_t);
