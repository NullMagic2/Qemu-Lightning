/*
 * Module: lightning.qemu.internal
 * Purpose: Shared LightningState and cross-shim declarations for the 4 thin QEMU C shims.
 * Created: 2026-12-24
 * Architecture: All deterministic state machines (IRQ, POST, GPU slots, BAR0 scanout regs,
 * cursor tracking) live in `#![no_std]` Rust (`QlDevicePolicy`); C owns QEMU handles only.
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#ifndef HW_MISC_LIGHTNING_INTERNAL_H
#define HW_MISC_LIGHTNING_INTERNAL_H

#include "qemu/osdep.h"
#include "hw/pci/pci_device.h"
#include "hw/pci/msix.h"
#include "hw/display/ramfb.h"
#include "hw/lightning/lightning-device-policy.h"
#include "hw/lightning/lightning-memory.h"
#include "hw/lightning/lightning-display-host.h"
#include "hw/lightning/lightning-venus.h"
#include "ui/console.h"
#include "ui/dmabuf.h"
#include "qemu/main-loop.h"
#include "qemu/timer.h"
#include "../../lightning/guest-vulkan/transport.h"
#if defined(CONFIG_OPENGL)
#include "ui/egl-helpers.h"
#include "hw/lightning/lightning-gdi-runtime.h"
#include "standard-headers/drm/drm_fourcc.h"
#endif

#define TYPE_LIGHTNING "lightning-pci"
OBJECT_DECLARE_SIMPLE_TYPE(LightningState, LIGHTNING)

enum {
    LIGHTNING_CONTROL_BAR = 0,
    LIGHTNING_CONTROL_BAR_BYTES = 16384,
    LIGHTNING_REGISTER_BYTES = 4,
    LIGHTNING_INTERRUPT_PIN = 1,
    LIGHTNING_GPU_FENCE_POLL_NS = 250000,
    LIGHTNING_MSIX_VECTORS = 1,
    LIGHTNING_MSIX_VECTOR = 0,
    LIGHTNING_MSIX_BAR = 2,
    LIGHTNING_MSIX_BAR_LARGE_APERTURE = 3,
    LIGHTNING_APERTURE_DEFAULT_MIB = QLV_APERTURE_BYTES >> QLV_MIB_SHIFT,
};

struct LightningState {
    PCIDevice parent_obj;
    /* `#![no_std]` Rust policy state (IRQ, POST, GPU slot metadata, BAR0 regs, cursor). */
    QlDevicePolicy policy;
    char *venus_socket;
    LightningVenus *venus;
    MemoryRegion control_bar, control, cursor_window, damage_window;
    MemoryRegion graphics_ram;
    bool scanout;
    bool boot_display;
    RAMFBState *ramfb;
    QemuConsole *console;
    QEMUBH *post_capture;
    bool gpu_scanout;
    uint32_t aperture_mib;
    bool low_mmio;
    /* QEMU DMA-BUF handles indexed 1:1 with `policy.gpu.slots[i]`. */
    QemuDmaBuf *gpu_dmabufs[QL_GPU_IMAGE_SLOTS];
    QemuDmaBuf *active_dmabuf;
    GPtrArray *retired_images;
#if defined(CONFIG_OPENGL)
    QEMUGLContext gl_context;
    egl_fb gpu_frame;
    GLsync gpu_copy_fence;
    QEMUTimer *gpu_copy_timer;
    bool gpu_copy_cancelled;
    LightningGdiRuntime *gdi_runtime;
    QEMUTimer *gdi_timer;
    bool gdi_offload;
    bool gdi_present_mailbox;
#endif
    QEMUBH *gpu_present, *gpu_release;
    QEMUBH *cpu_present, *display_blank;
    LightningDisplayHost *cpu_damage;
    QEMUTimer *cpu_pace;
    uint8_t *cpu_frame;
    uint32_t cpu_frame_width, cpu_frame_height;
    bool cpu_frame_pending;
    uint32_t pending_width, pending_height;
    uint64_t pending_resource;
    int64_t gpu_read_start_ns;
    LightningCursorHost *cursor_host;
    QEMUCursor *cursor, *hidden_cursor;
    QEMUBH *cursor_update;
    bool ring_iothread;
    bool venus_supervise;
};

/* Core PCI/IRQ shim (`lightning.c`) */
void lightning_update_irq(LightningState *s, bool retrigger);

/* Display/POST/Cursor shim (`lightning-display.c`) */
extern const GraphicHwOps lightning_display_ops;
void lightning_display_native(LightningState *s, uint32_t width, uint32_t height);
void lightning_cursor_canvas(LightningState *s, bool enabled);
void lightning_display_blank(void *opaque);
void lightning_display_disable(LightningState *s);
void lightning_cpu_present(void *opaque);
void lightning_post_capture(void *opaque);
void lightning_cpu_paced_present(void *opaque);
void lightning_cpu_damage_submit(LightningState *s, uint32_t command);
void lightning_display_present(LightningState *s);
void lightning_cursor_update(void *opaque);
bool lightning_cursor_write(LightningState *s, uint32_t address, uint32_t value);
void lightning_cursor_reset(LightningState *s);
void lightning_add_display_diagnostics(LightningState *s);

/* GPU/EGL/GDI shim (`lightning-gpu.c`) */
bool lightning_gpu_register(void *opaque, uint64_t context, uint64_t resource,
                            uint32_t width, uint32_t height, uint32_t stride,
                            uint32_t offset, uint32_t format, int fd);
void lightning_gpu_revoke(void *opaque, uint64_t context, uint64_t resource);
void lightning_gpu_release(void *opaque);
void lightning_gpu_complete(LightningState *s, uint32_t status);
void lightning_gpu_present(void *opaque);
void lightning_gdi_cancel(LightningState *s);
#if defined(CONFIG_OPENGL)
void lightning_gpu_release_retired(LightningState *s);
void lightning_gpu_copy_poll(void *opaque);
bool lightning_post_read_gpu(LightningState *s, DisplaySurface *target);
uint32_t lightning_gdi_refresh_millihz(LightningState *s);
void lightning_gdi_pump(void *opaque);
void lightning_gdi_realize(LightningState *s, Error **errp);
void lightning_add_gdi_diagnostics(LightningState *s);
#endif

/* Venus QEMU host-ops shim (`lightning-venus-ops.c`) */
extern const LightningVenusHostOps lightning_venus_qemu_ops;

#endif
