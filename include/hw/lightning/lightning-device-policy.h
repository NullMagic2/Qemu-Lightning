/*
 * Module: lightning.qemu.device_policy
 * Purpose: C ABI for `#![no_std]` Rust `lightning_contracts::device_policy`.
 * Created: 2026-12-24
 * Architecture: Rust owns IRQ coalescing, POST takeover, GPU scanout slot table,
 * cursor state tracking, and BAR0 scanout register decoding; QEMU C shims supply
 * PCI/QOM/Console/EGL/IOThread callbacks only.
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#ifndef LIGHTNING_DEVICE_POLICY_H
#define LIGHTNING_DEVICE_POLICY_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum {
    QL_GPU_IMAGE_SLOTS = 64,
    QL_DRM_FORMAT_XRGB8888 = 0x34325258u,
    QL_DRM_FORMAT_XBGR8888 = 0x34324258u,

    QL_FRAME_OWNER_NONE = 0,
    QL_FRAME_OWNER_CPU = 1,
    QL_FRAME_OWNER_GPU_COPY = 2,
    QL_FRAME_OWNER_GDI = 3,

    QL_GPU_ERR_OK = 0,
    QL_GPU_ERR_NO_IMAGE = 1,
    QL_GPU_ERR_WRONG_SIZE = 2,
    QL_GPU_ERR_NO_CONTEXT = 3,
    QL_GPU_ERR_NO_TEXTURE = 4,
    QL_GPU_ERR_BAD_FRAMEBUFFER = 5,

    QL_GPU_REG_REJECT = 0,
    QL_GPU_REG_ALREADY_MATCHING = 1,
    QL_GPU_REG_ALLOCATE_SLOT = 2,

    QL_POST_DECISION_SKIP = 0,
    QL_POST_DECISION_RETRY = 1,
    QL_POST_DECISION_UNAVAILABLE = 2,
    QL_POST_DECISION_PROCEED = 3,

    QL_DEV_ACT_NONE = 0u,
    QL_DEV_ACT_CANCEL_GDI = 1u << 0,
    QL_DEV_ACT_CURSOR_CANVAS_OFF = 1u << 1,
    QL_DEV_ACT_PRESENT = 1u << 2,
    QL_DEV_ACT_DISABLE = 1u << 3,
    QL_DEV_ACT_POST_SCHEDULE = 1u << 4,
    QL_DEV_ACT_POST_CANCEL = 1u << 5,
    QL_DEV_ACT_UPDATE_IRQ = 1u << 6,
    QL_DEV_ACT_RETRIGGER_IRQ = 1u << 7,
};

typedef struct QlIrqAction {
    bool set_intx;
    bool fire_msix;
} QlIrqAction;

typedef struct QlIrqPolicy {
    bool venus_irq;
    bool gpu_irq;
    bool gpu_irq_enabled;
    bool gdi_irq;
    bool irq_level;
    uint64_t msix_messages;
} QlIrqPolicy;

typedef struct QlPostCapturePlan {
    uint32_t decision;
    uint32_t width;
    uint32_t height;
    uint32_t pitch;
    bool flip_gpu_copy;
    bool clear;
} QlPostCapturePlan;

typedef struct QlPostPolicy {
    bool native_display;
    bool post_clear;
    bool post_takeover;
    uint32_t post_status;
    uint32_t post_width;
    uint32_t post_height;
    uint32_t frame_owner;
    uint32_t frame_width;
    uint32_t frame_height;
} QlPostPolicy;

typedef struct QlGpuSlotMeta {
    bool occupied;
    uint64_t context;
    uint64_t resource;
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t offset;
    uint32_t fourcc;
} QlGpuSlotMeta;

typedef struct QlGpuRegisterPlan {
    uint32_t decision;
    uint32_t slot_index;
    uint32_t fourcc;
} QlGpuRegisterPlan;

typedef struct QlGpuSlotTable {
    QlGpuSlotMeta slots[QL_GPU_IMAGE_SLOTS];
    uint32_t live_count;
    uint64_t gpu_frames;
    uint64_t gpu_invalid_frames;
    uint64_t gpu_last_error;
    uint64_t gpu_retired_imports;
    uint64_t gpu_released_imports;
    uint64_t gpu_read_ns_last;
    uint64_t gpu_read_ns_max;
    uint64_t gpu_read_ns_total;
} QlGpuSlotTable;

typedef struct QlCursorTracking {
    bool shown;
    int32_t mouse_x;
    int32_t mouse_y;
    uint64_t defines;
    uint64_t rejects;
    uint64_t moves;
} QlCursorTracking;

typedef struct QlDevicePolicy {
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t offset;
    uint32_t display_status;
    uint64_t gpu_resource;
    uint64_t cpu_frames;
    QlIrqPolicy irq;
    QlPostPolicy post;
    QlGpuSlotTable gpu;
    QlCursorTracking cursor;
} QlDevicePolicy;

void ql_device_init(QlDevicePolicy *policy);
QlIrqAction ql_device_eval_irq(QlDevicePolicy *policy, bool msix_enabled, bool retrigger);
bool ql_device_post_active(const QlDevicePolicy *policy);
bool ql_device_post_blocks_native(const QlDevicePolicy *policy);
void ql_device_post_new_frame(QlDevicePolicy *policy, uint32_t owner,
                              uint32_t width, uint32_t height);
QlPostCapturePlan ql_device_post_capture_begin(QlDevicePolicy *policy,
                                               bool display_pending,
                                               bool gpu_copy_busy);
void ql_device_post_capture_complete(QlDevicePolicy *policy, uint32_t width, uint32_t height);
bool ql_device_post_disable(QlDevicePolicy *policy);
QlGpuRegisterPlan ql_device_gpu_plan_register(const QlDevicePolicy *policy,
                                              uint64_t context, uint64_t resource,
                                              uint32_t width, uint32_t height,
                                              uint32_t stride, uint32_t offset,
                                              uint32_t format, uint64_t file_size);
bool ql_device_gpu_commit_register(QlDevicePolicy *policy, uint32_t slot_index,
                                   uint64_t context, uint64_t resource,
                                   uint32_t width, uint32_t height,
                                   uint32_t stride, uint32_t offset, uint32_t fourcc);
size_t ql_device_gpu_revoke(QlDevicePolicy *policy, uint64_t context, uint64_t resource,
                            uint32_t *out_slots, size_t out_cap);
bool ql_device_gpu_lookup_present(const QlDevicePolicy *policy, uint64_t resource,
                                  uint32_t expected_width, uint32_t expected_height,
                                  uint32_t *slot_out, uint32_t *err_out);
bool ql_device_gpu_lookup_gdi(const QlDevicePolicy *policy, uint64_t context, uint64_t resource,
                              uint32_t width, uint32_t height, uint32_t stride, uint32_t offset,
                              uint32_t *slot_out);
void ql_device_gpu_record_completion(QlDevicePolicy *policy, uint64_t elapsed_ns, bool active);
void ql_device_gpu_record_invalid(QlDevicePolicy *policy, uint32_t error_code);
bool ql_device_read_scanout(const QlDevicePolicy *policy, uint32_t addr,
                            bool post_capture_supported, bool gpu_scanout_enabled,
                            uint32_t *out_val);
bool ql_device_write_scanout(QlDevicePolicy *policy, uint32_t addr, uint32_t val,
                             bool post_capture_supported, uint32_t *out_actions);
void ql_device_reset(QlDevicePolicy *policy);
void ql_device_cursor_presented(QlDevicePolicy *policy, int32_t x, int32_t y, bool enabled);
void ql_device_cursor_detached(QlDevicePolicy *policy);
void ql_device_cursor_sync_diag(QlDevicePolicy *policy, uint64_t defines,
                                uint64_t rejects, uint64_t moves);

#endif
