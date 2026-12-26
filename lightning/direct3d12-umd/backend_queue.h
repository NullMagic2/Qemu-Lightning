#include "backend_descriptor_windows.h"
/* Module: lightning.direct3d12_umd.backend_queue
 * Purpose: Own one private Vulkan queue timeline behind generated Rust policy.
 * Created: 2026-10-24
 * Architecture: Genuine Vulkan/Win32 types stay here. Rust serializes commands
 * and pins the device. No Vulkan handle, native D3D12 queue or OS fence escapes.
 */
#pragma once
#include <windows.h>
#define VK_NO_PROTOTYPES
#include <vulkan/vulkan.h>
#include "queue_contract.h"
#include "transfer_contract.h"
#include "resource_contract.h"
#include "native_command_contract.h"
#include "native_transfer_contract.h"
#include "backend_blit.h"
#include "backend_image.h"
#include "backend_buffer.h"
#include "native_image_contract.h"

typedef VkResult (*QLDX12_SCOPED_QUEUE_SUBMIT)(void*,VkQueue,uint32_t,const VkSubmitInfo2*,VkFence);
typedef struct QLDX12_QUEUE_SUBMIT_SCOPE {
    QLDX12_SCOPED_QUEUE_SUBMIT submit;
    HRESULT (*drain)(void*);
    void *cookie;
    HRESULT (*history_prepare)(void*,UINT,uint64_t,UINT*,uintptr_t*);
    HRESULT (*history_release)(uintptr_t,BOOL);
    VkResult (*sparse)(void*,VkQueue,uint32_t,const VkBindSparseInfo*,VkFence);
} QLDX12_QUEUE_SUBMIT_SCOPE;
typedef BOOL (*QLDX12_QUEUE_SCOPE_RESOLVER)(QLDX12_QUEUE_SUBMIT_SCOPE*);
HRESULT ql_dx12_queue_set_scope_resolver(QLDX12_QUEUE_SCOPE_RESOLVER resolver);
typedef HRESULT (*QLDX12_HISTORY_STORAGE)(uintptr_t,uint64_t,uintptr_t*,VkBuffer*);
HRESULT ql_dx12_queue_history_storage(uintptr_t queue,uintptr_t context,QLDX12_HISTORY_STORAGE create,UINT precision);


/* Inputs must remain live until successful destroy. Resolve official loader
 * destruction before creating the VkDevice and pass that fallback here. Create
 * publishes only an initialized timeline with counter0; failures preserve output. */
HRESULT ql_dx12_queue_create(VkDevice device, VkQueue queue, PFN_vkGetDeviceProcAddr get,
    PFN_vkDestroySemaphore destroy_fallback, uintptr_t *owner);
/* Failed drain retains every queue/semaphore reference for a close retry. Device
 * loss permits Vulkan cleanup; successful teardown does not imply work succeeded.
 * The caller must exclude operations and retain the parent VkDevice throughout. */
HRESULT ql_dx12_queue_destroy(uintptr_t owner);
/* The private plan and completion storage are valid/aligned/nonoverlapping.
 * The parent owns one exclusive operation lease. Completion is internal staged
 * output, including accepted signals whose subsequent counter probe failed.
 * Only the public Rust boundary decides whether to publish an outer report. */
HRESULT ql_dx12_queue_execute(uintptr_t owner, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion);

/* Real recorded copy, serialized by the parent device lease. attempted is set
 * immediately before vkQueueSubmit2; every such attempt retains resource refs. */
HRESULT ql_dx12_queue_transfer(uintptr_t owner,uint32_t family,VkBuffer source,VkBuffer destination,
    const QLDX12_TRANSFER_PLAN *transfer,const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted);

/* Successful idle or confirmed loss sets complete1; ordinary failure retains
 * pending command/resource references. This does not destroy the queue owner. */
HRESULT ql_dx12_queue_drain_pending(uintptr_t owner, uint32_t *complete);
/* The caller retains the actual native allocator pool until observed completion
 * or complete1 drain; no reset/destroy may race this borrowed command storage. */
HRESULT ql_dx12_queue_transfer_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkBuffer source, VkBuffer destination,
    const QLDX12_TRANSFER_PLAN *transfer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* Exactly one resource-free workgroup; typed native policy retains compute PSO
 * and actual allocator pool. Completion/attempt facts share the COPY contract. */
typedef struct QLDX12_ROOT_CBV_STEP {VkBuffer buffer;VkDeviceSize offset,bytes;uint32_t kind;} QLDX12_ROOT_CBV_STEP;
/* Image metadata shares the unused buffer-offset storage for kind1: low32
 * flags(bit0 empty mip intersection),high32 is the post-component-mapping one mask.
 * With bit63 set, bits1..14/15..28 store width/height minus1, bits29..31
 * log2(samples), bits36..46/47..57 depth/layers minus1 and bits58..61 mips minus1.
 * The existing default mask remains in bits32..35. Bit62 is reserved.
 * For kind2, bits0..3 store comparison (zero for ordinary),bits4..8 max anisotropy,
 * bit31 marks sampler facts and high32 is the exact float LOD bias. */
typedef struct QLDX12_UNIFORM_STEP {VkBuffer buffer;union {VkDeviceSize offset;uint64_t image_metadata;};VkDeviceSize bytes;uint32_t binding,kind,array_element;VkFormat texel_format;uint32_t mapping;VkImage image;VkImageView view;VkSampler sampler;VkImageSubresourceRange range;VkImageLayout idle_layout;uintptr_t counter_fault_context;QLDX12_COMPARISON_COPY comparison_copy;VkImageAspectFlags sampled_aspect;VkImageSubresourceRange allocation_range;VkImageLayout shader_layout;} QLDX12_UNIFORM_STEP;
typedef HRESULT (*QLDX12_STORAGE_SCRATCH)(uintptr_t,uint64_t,uintptr_t *,VkBuffer *);
typedef struct QLDX12_ROOT_CBV_BATCH {uint32_t count;QLDX12_ROOT_CBV_STEP entries[32];uint32_t uniform_count,uniform_bindings,descriptor_counts[4];VkDeviceSize storage_alignment;uintptr_t scratch_context;QLDX12_STORAGE_SCRATCH create_scratch;VkDescriptorSetLayout uniform_layout,bounds_layout;uint64_t bounds_mask,counter_bindings;HRESULT (*create_metadata)(uintptr_t,const uint32_t*,uint32_t,uintptr_t*,VkBuffer*);QLDX12_UNIFORM_STEP uniforms[64];QLDX12_UNIFORM_STEP *array_uniforms;UINT array_capacity;UINT array_counts[64];QLDX12_DESCRIPTOR_WINDOW windows[256];UINT storage_image_count,texel_count,storage_texel_count;HRESULT (*create_counter_fault)(uintptr_t,uintptr_t*,VkBuffer*);HRESULT (*read_counter_fault)(uintptr_t,UINT*);void (*report_counter_fault)(uintptr_t);} QLDX12_ROOT_CBV_BATCH;
#define QLDX12_UNIFORM_STEPS(batch) ((batch)->array_uniforms?(batch)->array_uniforms:(batch)->uniforms)
#define QLDX12_UNIFORM_CAPACITY(batch) ((batch)->array_uniforms?(batch)->array_capacity:64u)
HRESULT ql_dx12_queue_compute_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, uint32_t count, const VkPipeline *pipelines, const QLDX12_NC_DISPATCH_ARGUMENTS *arguments,const VkPipelineLayout *layouts,const QLDX12_NC_ROOT_CONSTANTS *constants,const QLDX12_ROOT_CBV_BATCH *cbvs,const VkBuffer *indirect_buffers,const QLDX12_NC_INDIRECT_WORK *indirect,const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* Fill the entire checked buffer span with zero using the shared construction
 * pool. Rust registry ownership and pins survive every actual submit attempt. */
HRESULT ql_dx12_queue_fill(uintptr_t owner, uint32_t family, VkBuffer buffer,
    VkDeviceSize bytes, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* Rust admits one finite viewport/scissor within the named 4096 Vulkan core floor
 * and retains this actual graphics pipeline/allocator until target observation
 * or explicit safe drain. No render-pass, attachment or draw command is issued. */
HRESULT ql_dx12_queue_empty_native(uintptr_t owner, uint32_t family, VkCommandPool pool,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

HRESULT ql_dx12_queue_direct_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkPipeline pipeline, const QLDX12_NC_DIRECT_STATE *state,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* Hidden registry-owned image only: no retry after any actual submission attempt.
 * Clear covers observable color texels, not opaque allocation padding/metadata. */
HRESULT ql_dx12_queue_image_initialize(uintptr_t owner, uint32_t family, VkImage image,
    uint32_t array_layers, VkImageAspectFlags aspect, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);
HRESULT ql_dx12_queue_image_initialize_mips(uintptr_t owner, uint32_t family, VkImage image,
    uint32_t array_layers,uint32_t mip_levels, VkImageAspectFlags aspect, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);
HRESULT ql_dx12_queue_image_initialize_layout_mips(uintptr_t owner, uint32_t family, VkImage image,
    uint32_t array_layers,uint32_t mip_levels, VkImageAspectFlags aspect,VkImageLayout idle_layout, const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* Independent OM and explicit clear targets; Rust admits one optional operation
 * of each kind and owns same-device initialized RTV references through retirement. */
HRESULT ql_dx12_queue_render_target_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage bound_image, VkImageView bound_view, VkExtent2D bound_extent, QLDX12_ATTACHMENT_RANGE bound_range,
    VkImage clear_image, VkImageView clear_view, VkExtent2D clear_extent, QLDX12_ATTACHMENT_RANGE clear_range, const QLDX12_NC_RENDER_TARGET_WORK *work,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

HRESULT ql_dx12_queue_image_transition_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);
HRESULT ql_dx12_queue_image_transition_native_subresources(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* Caller supplies the immutable Rust-validated logical footprint and retains
 * both actual selected-device owners. The active_bytes range is computed by
 * Rust from the last accessed texel, excluding final-row pitch padding.
 * No caller pointer or image CPU layout
 * survives recording; the buffer pitch is independent of image allocation. */
HRESULT ql_dx12_queue_image_readback_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer, VkBuffer buffer,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);
HRESULT ql_dx12_queue_image_readback_native_subresources(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, VkBuffer buffer,
    const QLDX12_NC_IMAGE_READBACK_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

HRESULT ql_dx12_queue_draw_native(uintptr_t owner, uint32_t family, VkCommandPool pool,
    VkPipeline pipeline, VkImage image, VkImageView view, VkExtent2D extent, QLDX12_ATTACHMENT_RANGE range, VkImage depth_image, VkImageView depth_view, QLDX12_ATTACHMENT_RANGE depth_range, const QLDX12_NC_DIRECT_STATE *state, const QLDX12_NC_DRAW_ARGUMENTS *arguments, const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

HRESULT ql_dx12_queue_image_upload_native(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer, VkBuffer buffer,
    const QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);
HRESULT ql_dx12_queue_image_upload_native_subresources(uintptr_t owner, uint32_t family,
    VkCommandPool pool, VkImage image, uint32_t layer,uint32_t mip_levels,uint32_t array_layers, VkBuffer buffer,
    const QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT *footprint, uint64_t active_bytes,
    const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

HRESULT ql_dx12_queue_color_resolve(uintptr_t owner, uint32_t family, VkCommandPool pool,
    VkImage source, VkImage destination, VkExtent2D extent, uint32_t source_layer, uint32_t destination_layer,
    const QLDX12_QUEUE_PLAN *plan, QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

/* A native list records every admitted copy in one actual command buffer and
 * submits one real timeline target. All buffer/pool owners stay retained. */
HRESULT ql_dx12_queue_transfer_native_many(uintptr_t owner, uint32_t family,
    VkCommandPool pool, UINT count, const VkBuffer *sources, const VkBuffer *destinations,
    const QLDX12_TRANSFER_PLAN *transfers, const QLDX12_QUEUE_PLAN *plan,
    QLDX12_QUEUE_COMPLETION *completion, uint32_t *attempted);

HRESULT ql_dx12_queue_image_copy(uintptr_t owner,uint32_t family,VkCommandPool pool,VkImage source,VkImage destination,VkExtent3D extent,uint32_t layers,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted);
HRESULT ql_dx12_queue_image_copy_mips(uintptr_t owner,uint32_t family,VkCommandPool pool,VkImage source,VkImage destination,VkExtent3D extent,uint32_t layers,uint32_t mip_levels,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted);
HRESULT ql_dx12_queue_image_copy_layout_mips(uintptr_t owner,uint32_t family,VkCommandPool pool,VkImage source,VkImage destination,VkExtent3D extent,uint32_t layers,uint32_t mip_levels,VkImageLayout idle_layout,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted);

HRESULT ql_dx12_queue_draw_indexed_native(uintptr_t owner,uint32_t family,VkCommandPool pool,VkPipeline pipeline,
    VkImage image,VkImageView view,VkExtent2D extent,QLDX12_ATTACHMENT_RANGE range,VkImage depth_image,VkImageView depth_view,QLDX12_ATTACHMENT_RANGE depth_range,
    const QLDX12_NC_DIRECT_STATE *state,VkBuffer buffer,const QLDX12_NC_INDEXED_WORK *indexed,const QLDX12_NC_BLEND_CONSTANTS *constants,
    const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted);

/* All steps are validated against one selected VkDevice before any recording.
 * The Rust node chain, not this borrowed scalar array, owns every operand. */
typedef struct QLDX12_GRAPHICS_STEP {
    VkBuffer predicate_source;
    uint32_t predicate_index;
    uint32_t predicate_group_limit;
    VkDeviceAddress buffer_source_address,buffer_destination_address;
    VkQueryPool query_pool;
    uintptr_t query_owner;
    VkBuffer query_cache;VkDeviceAddress query_cache_address;
    VkBuffer indirect_buffer;
    uint32_t indirect_limit;
    VkBuffer query_destination;
    VkBuffer fill_destination;
    VkBuffer copy_source,copy_destination;
    VkBufferImageCopy texture_region;uint64_t texture_bytes;
    VkExtent3D image_copy_extent;uint32_t image_copy_layers,image_copy_mips;
    VkFormat image_copy_format,image_copy_view_format;uint32_t image_copy_samples;VkImageAspectFlags image_copy_aspects,image_copy_destination_aspects;
    BOOL packed_plane_staging;
    BOOL depth_color_copy;
    HRESULT (*create_image_scratch)(uintptr_t,uint32_t,uint32_t,uint32_t,uintptr_t*,VkImage*);
    void (*destroy_image_scratch)(uintptr_t);
    VkImageResolve image_resolve_region;
    VkImageCopy image_region;VkImageLayout image_idle_layout,image_destination_idle_layout;
    VkExtent3D image_copy_destination_extent;
    QLDX12_BLIT_INFO blit;
    VkPipeline pipeline;
    VkPrimitiveTopology topology;
    VkPipelineLayout root_layout;
    VkDescriptorSet static_sampler_set;
    QLDX12_ROOT_CBV_BATCH cbvs;
    VkImage image, depth_image;
    VkImageView view, depth_view;
    VkBuffer buffer;
    VkExtent2D extent;
    QLDX12_ATTACHMENT_RANGE range, depth_range;
    VkImage extra_images[7];
    VkImageView extra_views[7];
    QLDX12_ATTACHMENT_RANGE extra_ranges[7];
    QLDX12_NC_GRAPHICS_WORK work;
    BOOL rasterizer_discard;
    uint32_t so_mask;
    VkBuffer so_buffers[4],so_counters[4];
    VkDeviceSize so_offsets[4],so_sizes[4],so_counter_offsets[4];
    uint32_t vertex_slots[32];
    VkBuffer vertex_buffers[32];
    VkDeviceSize vertex_offsets[32],vertex_sizes[32],vertex_strides[32];
} QLDX12_GRAPHICS_STEP;
HRESULT ql_dx12_queue_graphics_stream(uintptr_t owner,uint32_t family,VkCommandPool pool,uint32_t count,
    const QLDX12_GRAPHICS_STEP *steps,const QLDX12_QUEUE_PLAN *plan,QLDX12_QUEUE_COMPLETION *completion,uint32_t *attempted);

typedef HRESULT (*QLDX12_BLOCK_ZERO_CREATE)(uintptr_t,uint64_t,uintptr_t*,VkBuffer*);
HRESULT ql_dx12_queue_image_initialize_blocks(uintptr_t,uint32_t,VkImage,VkExtent3D,UINT,UINT,UINT,uintptr_t,QLDX12_BLOCK_ZERO_CREATE,const QLDX12_QUEUE_PLAN*,QLDX12_QUEUE_COMPLETION*,UINT*);

HRESULT ql_dx12_queue_image_copy_aspect_mips(uintptr_t,uint32_t,VkCommandPool,VkImage,VkImage,VkExtent3D,uint32_t,uint32_t,VkImageAspectFlags,VkImageLayout,const QLDX12_QUEUE_PLAN*,QLDX12_QUEUE_COMPLETION*,uint32_t*);

/* Borrowed only during one serialized backend call; never retained after return. */
HRESULT ql_dx12_queue_buffer_accesses(uintptr_t,QLDX12_BUFFER_ACCESS_BATCH *);

HRESULT ql_dx12_queue_release_external(uintptr_t,uint32_t,const QLDX12_QUEUE_PLAN *,QLDX12_QUEUE_COMPLETION *,uint32_t *);

struct QLDX12_IMAGE_ACCESS_BATCH;
HRESULT ql_dx12_queue_image_accesses(uintptr_t,struct QLDX12_IMAGE_ACCESS_BATCH *);

HRESULT ql_dx12_attachmentless_extent(const QLDX12_NC_GRAPHICS_WORK*,VkExtent2D,VkExtent2D*);

HRESULT ql_dx12_graphics_read_only_attachment(QLDX12_GRAPHICS_STEP*);

/* The device operation gate pins these existing receipt-owned allocations.
 * Opaque Vulkan pools/pipelines and borrowed resource/view owners are excluded. */
typedef HRESULT (*QLDX12_QUEUE_ALLOCATION_VISITOR)(void*,uintptr_t,BOOL);
HRESULT ql_dx12_queue_visit_allocations(uintptr_t,void*,QLDX12_QUEUE_ALLOCATION_VISITOR);

/* Raw selected-queue ticks for the last completed marked command stream. */
typedef struct QLDX12_GPU_HISTORY_RECORD {uint64_t marker,timestamp;} QLDX12_GPU_HISTORY_RECORD;
HRESULT ql_dx12_queue_history(uintptr_t owner,uint64_t target,uint32_t capacity,QLDX12_GPU_HISTORY_RECORD *markers,
    uint32_t *count,uint64_t *begin,uint64_t *end);

HRESULT ql_dx12_queue_sparse(uintptr_t,VkBuffer,UINT,const VkSparseMemoryBind*,const QLDX12_QUEUE_PLAN*,QLDX12_QUEUE_COMPLETION*,UINT*);

HRESULT ql_dx12_queue_sparse_image(uintptr_t,VkImage,UINT,const VkSparseImageMemoryBind*,const QLDX12_QUEUE_PLAN*,QLDX12_QUEUE_COMPLETION*,UINT*);
HRESULT ql_dx12_queue_image_initialize_sparse(uintptr_t,UINT,VkImage,UINT,UINT,VkImageAspectFlags,VkImageLayout,const QLDX12_QUEUE_PLAN*,QLDX12_QUEUE_COMPLETION*,UINT*);
