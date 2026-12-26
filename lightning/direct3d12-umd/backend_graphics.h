/*
 * Module: lightning.direct3d12_umd.backend_graphics
 * Purpose: Construct genuine bounded dynamic-rendering graphics pipelines.
 * Created: 2026-10-24
 * Architecture: Thin official Vulkan ABI. Native Rust owns typed same-device
 * shaders, root and fixed-state leases; no render image or draw is implied.
 */
#pragma once
#include "backend_native_shader.h"
#include "native_fixed_state_contract.h"

typedef struct QLDX12_VERTEX_DIVISOR_CAPS {UINT maximum;BOOL supported,zero,nonzero_first_instance;} QLDX12_VERTEX_DIVISOR_CAPS;
HRESULT ql_dx12_vk_graphics_pipeline_create(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    uintptr_t layout, uintptr_t vertex, uintptr_t pixel,
    uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count, const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, const VkPhysicalDeviceLimits *limits, uintptr_t *output);
void ql_dx12_vk_graphics_pipeline_destroy(uintptr_t owner);

/* The typed graphics lease keeps the owner live and excludes destruction while
 * the selected-device queue borrows this handle for actual state commands. */
HRESULT ql_dx12_vk_graphics_pipeline_view(uintptr_t owner, VkDevice expected, VkPipeline *pipeline);

typedef struct QLDX12_GRAPHICS_VERTEX_INPUTS {uint32_t bindings,instances,bytes[32],alignment[32];} QLDX12_GRAPHICS_VERTEX_INPUTS;
HRESULT ql_dx12_vk_graphics_pipeline_vertex_inputs(uintptr_t owner,VkDevice expected,QLDX12_GRAPHICS_VERTEX_INPUTS *inputs);

VkFormat ql_dx12_vk_vertex_format(uint32_t format);

HRESULT ql_dx12_vk_graphics_root_view(uintptr_t owner,VkDevice expected,VkPipelineLayout *layout,uint32_t *words);

HRESULT ql_dx12_vk_graphics_null_cbv(uintptr_t handle,VkDevice expected,uintptr_t *buffer);

HRESULT ql_dx12_vk_graphics_uniform_layout(uintptr_t,VkDevice,VkDescriptorSetLayout *,uint32_t *);

HRESULT ql_dx12_vk_mrt_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,uint32_t,uint32_t,const QLDX12_NATIVE_FIXED_PLAN *,const QLDX12_NATIVE_MRT_PLAN *,const QLDX12_NATIVE_INPUT_LAYOUT *,const VkPhysicalDeviceLimits *,uint32_t,BOOL,uintptr_t *);

BOOL ql_dx12_vk_graphics_requires_blend(uintptr_t pipeline, uint32_t target);
HRESULT ql_dx12_vk_graphics_attachments(uintptr_t owner,VkDevice device,uint32_t *count,VkFormat formats[8],VkFormat *depth,uint32_t *samples);

HRESULT ql_dx12_vk_coverage_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,uint32_t,uint32_t,const QLDX12_NATIVE_FIXED_PLAN *,const QLDX12_NATIVE_MRT_PLAN *,const QLDX12_NATIVE_INPUT_LAYOUT *,const VkPhysicalDeviceLimits *,uint32_t,BOOL,uintptr_t *);

HRESULT ql_dx12_vk_masked_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,UINT,UINT,const QLDX12_NATIVE_FIXED_PLAN *,const QLDX12_NATIVE_MRT_PLAN *,const QLDX12_NATIVE_INPUT_LAYOUT *,const VkPhysicalDeviceLimits *,UINT,BOOL,BOOL,UINT,uintptr_t *);

HRESULT ql_dx12_vk_primitive_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,UINT,UINT,const QLDX12_NATIVE_FIXED_PLAN *,const QLDX12_NATIVE_MRT_PLAN *,const QLDX12_NATIVE_INPUT_LAYOUT *,const VkPhysicalDeviceLimits *,UINT,BOOL,BOOL,UINT,UINT,uintptr_t *);
HRESULT ql_dx12_vk_graphics_topology_class(uintptr_t,VkDevice,UINT*);

HRESULT ql_dx12_vk_graphics_descriptor_counts(uintptr_t,VkDevice,uint32_t [4]);

HRESULT ql_dx12_vk_graphics_bounds(uintptr_t,VkDevice,VkDescriptorSetLayout*,uint64_t*);

HRESULT ql_dx12_vk_geometry_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,uintptr_t,UINT,UINT,const QLDX12_NATIVE_FIXED_PLAN*,const QLDX12_NATIVE_MRT_PLAN*,const QLDX12_NATIVE_INPUT_LAYOUT*,const VkPhysicalDeviceLimits*,UINT,BOOL,BOOL,UINT,UINT,uintptr_t*);

HRESULT ql_dx12_vk_graphics_topology(uintptr_t,VkDevice,UINT,VkPrimitiveTopology*);

HRESULT ql_dx12_vk_tessellation_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,uintptr_t,uintptr_t,uintptr_t,UINT,UINT,UINT,const QLDX12_NATIVE_FIXED_PLAN*,const QLDX12_NATIVE_MRT_PLAN*,const QLDX12_NATIVE_INPUT_LAYOUT*,const VkPhysicalDeviceLimits*,UINT,BOOL,BOOL,UINT,uintptr_t*);

HRESULT ql_dx12_vk_graphics_stream_output(uintptr_t,VkDevice,UINT*);

HRESULT ql_dx12_vk_graphics_capture_view(uintptr_t,VkDevice,UINT,VkPipeline*);

BOOL ql_dx12_vk_graphics_rasterizer_discard(uintptr_t handle);
UINT ql_dx12_vk_graphics_capture_mask(uintptr_t);

HRESULT ql_dx12_vk_graphics_descriptor_arrays(uintptr_t,VkDevice,UINT[64]);

HRESULT ql_dx12_vk_graphics_storage_image_count(uintptr_t,VkDevice,UINT*);

HRESULT ql_dx12_vk_selected_pipeline_create(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,uintptr_t,uintptr_t,uintptr_t,UINT,UINT,UINT,const QLDX12_NATIVE_FIXED_PLAN*,const QLDX12_NATIVE_MRT_PLAN*,const QLDX12_NATIVE_INPUT_LAYOUT*,const VkPhysicalDeviceLimits*,UINT,BOOL,BOOL,UINT,UINT,const QLDX12_VERTEX_DIVISOR_CAPS*,uintptr_t*);

HRESULT ql_dx12_vk_graphics_descriptor_windows(uintptr_t,VkDevice,QLDX12_DESCRIPTOR_WINDOW[256]);

HRESULT ql_dx12_vk_graphics_pipeline_comment(uintptr_t,uint16_t*,SIZE_T*);

/* Full-stage cache import; logical root/state recreation remains in native ownership. */
HRESULT ql_dx12_vk_graphics_pipeline_create_cached(VkDevice device, PFN_vkGetDeviceProcAddr get,
    VkPhysicalDevice physical, PFN_vkGetPhysicalDeviceFormatProperties2 format_properties,
    uintptr_t layout_handle, uintptr_t vertex_handle, uintptr_t pixel_handle,uintptr_t geometry_handle,uintptr_t hull_handle,uintptr_t domain_handle,UINT patch_points,
    uint32_t render_target_format, uint32_t depth_format, uint32_t sample_count, const QLDX12_NATIVE_FIXED_PLAN *plan, const QLDX12_NATIVE_BLEND_PLAN *blend_plan, const QLDX12_NATIVE_INPUT_LAYOUT *input, const VkPhysicalDeviceLimits *limits, const QLDX12_NATIVE_MRT_PLAN *mrt, uint32_t maximum_targets, BOOL independent_blend, BOOL coverage, uint32_t sample_bits, uint32_t topology_class,BOOL cache_capture,const QLDX12_VERTEX_DIVISOR_CAPS *divisors,const void *initial,SIZE_T bytes,uintptr_t *output);
HRESULT ql_dx12_vk_graphics_pipeline_cache_data(uintptr_t,SIZE_T*,void*);

/* stage uses SPIR-V execution models: VS0, HS1, DS2, GS3, PS4. */
HRESULT ql_dx12_vk_graphics_shader_data(uintptr_t,UINT,SIZE_T*,void*);

HRESULT ql_dx12_vk_selected_pipeline_create_cached(VkDevice,PFN_vkGetDeviceProcAddr,VkPhysicalDevice,PFN_vkGetPhysicalDeviceFormatProperties2,uintptr_t,uintptr_t,uintptr_t,uintptr_t,uintptr_t,uintptr_t,UINT,UINT,UINT,const QLDX12_NATIVE_FIXED_PLAN*,const QLDX12_NATIVE_MRT_PLAN*,const QLDX12_NATIVE_INPUT_LAYOUT*,const VkPhysicalDeviceLimits*,UINT,BOOL,BOOL,UINT,UINT,const QLDX12_VERTEX_DIVISOR_CAPS*,const void*,SIZE_T,uintptr_t*);

HRESULT ql_dx12_vk_graphics_counters(uintptr_t,VkDevice,uint64_t*);

HRESULT ql_dx12_vk_graphics_static_sampler_set(uintptr_t,VkDevice,VkDescriptorSet*);

HRESULT ql_dx12_vk_graphics_texel_count(uintptr_t,VkDevice,UINT*);
HRESULT ql_dx12_vk_graphics_storage_texel_count(uintptr_t,VkDevice,UINT*);
