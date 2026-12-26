/* Private native D3D12 submission boundary. All pointers are borrowed only
 * during the callback; an accepted scheduler must own a complete payload copy.
 * The callback must schedule actual execution,including the supplied syncs.
 * Returning success for an unscheduled marker violates this contract. */
#ifndef QLV_NATIVE_QUEUE_SUBMIT_H
#define QLV_NATIVE_QUEUE_SUBMIT_H
#include <vulkan/vulkan_core.h>
#include "windows_platform.h"
#include "native_context.h"
/* Borrows only identity from a live queue. This does not submit GPU work. */
VKAPI_ATTR VkResult VKAPI_CALL QemuLightningVulkanGetQueueBinding(
    VkQueue queue,uint32_t bytes,QLV_NATIVE_CONTEXT *binding);
typedef struct QLV_NATIVE_QUEUE_BATCH {
    uint32_t version, bytes;
    QLV_NATIVE_SESSION *session;
    uint32_t ring_index, command_bytes, sync_count, reserved;
    const void *commands;
    const QLV_SYNC_POINT *syncs;
} QLV_NATIVE_QUEUE_BATCH;
/* Stage/cancel own only the immutable native job. The scheduler callback must
 * still submit its resident DMA ticket to Windows before returning success. */
VKAPI_ATTR VkResult VKAPI_CALL QemuLightningVulkanStageQueueBatch(
    const QLV_NATIVE_QUEUE_BATCH *batch,uint64_t queue_key,uint64_t *job);
VKAPI_ATTR VkResult VKAPI_CALL QemuLightningVulkanCancelQueueBatch(
    QLV_NATIVE_SESSION *session,uint64_t queue_key,uint64_t job);
typedef VkResult (*QLV_NATIVE_QUEUE_SCHEDULE)(void *cookie,const QLV_NATIVE_QUEUE_BATCH *batch);
VKAPI_ATTR VkResult VKAPI_CALL QemuLightningVulkanQueueSubmit2Scheduled(
    VkQueue queue,uint32_t count,const VkSubmitInfo2 *submits,VkFence fence,
    QLV_NATIVE_QUEUE_SCHEDULE schedule,void *cookie);
VKAPI_ATTR VkResult VKAPI_CALL QemuLightningVulkanQueueBindSparseScheduled(
    VkQueue queue,uint32_t count,const VkBindSparseInfo *binds,VkFence fence,
    QLV_NATIVE_QUEUE_SCHEDULE schedule,void *cookie);
struct vn_renderer;struct vn_ring;struct vn_renderer_sync;
/* Returns false for every ordinary Vulkan submission. A true result means
 * the native scope handled or refused this submission before ring publication. */
int qlv_dependency_schedule_queue(struct vn_renderer*,struct vn_ring*,VkQueue,
    VkStructureType,const void*,VkFence,uint32_t,struct vn_renderer_sync*const*,
    const uint64_t*,uint32_t,VkResult*);
#endif
