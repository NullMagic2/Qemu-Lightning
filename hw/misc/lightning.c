/*
 * Module: lightning.qemu.pci
 * Purpose: Thin QEMU PCI/QOM/MMIO/Reset shim for `lightning-pci`.
 * Created: 2026-10-08
 * Architecture: All deterministic policy (IRQ coalescing, POST takeover, GPU slot ownership,
 * BAR0 scanout register decoding, cursor tracking) lives in `#![no_std]` Rust
 * (`lightning_contracts::device_policy`); Venus transport lives in `lightning/venus-device`.
 * Companion C shims: `lightning-display.c`, `lightning-gpu.c`, `lightning-venus-ops.c`.
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#include "lightning-internal.h"
#include "hw/core/qdev-properties.h"
#include "migration/vmstate.h"
#include "qapi/error.h"
#include "qapi/visitor.h"
#include "qemu/error-report.h"
#include "qemu/module.h"

QEMU_BUILD_BUG_ON(LIGHTNING_SCANOUT_END > LIGHTNING_SCANOUT_CURSOR_SHAPE_OFFSET);
QEMU_BUILD_BUG_ON(LIGHTNING_DISPLAY_END > LIGHTNING_DISPLAY_DAMAGE_OFFSET);
QEMU_BUILD_BUG_ON(LIGHTNING_DISPLAY_END > LIGHTNING_SCANOUT_POST_BASE);
QEMU_BUILD_BUG_ON(LIGHTNING_SCANOUT_POST_END > 0x400);
QEMU_BUILD_BUG_ON(LIGHTNING_DISPLAY_DAMAGE_OFFSET + LIGHTNING_DISPLAY_DAMAGE_BYTES >
                  LIGHTNING_SCANOUT_CURSOR_SHAPE_OFFSET);
QEMU_BUILD_BUG_ON(LIGHTNING_SCANOUT_CURSOR_SHAPE_OFFSET + LIGHTNING_SCANOUT_CURSOR_SHAPE_BYTES !=
                  LIGHTNING_CONTROL_BAR_BYTES);
QEMU_BUILD_BUG_ON(LIGHTNING_CONTROL_BAR_BYTES != QLV_CONTROL_BAR_BYTES);

void lightning_update_irq(LightningState *s, bool retrigger)
{
    PCIDevice *pdev = &s->parent_obj;
    bool msix = msix_enabled(pdev);
    QlIrqAction action = ql_device_eval_irq(&s->policy, msix, retrigger);

    if (msix) {
        pci_set_irq(pdev, 0);
        if (action.fire_msix) {
            if (!pdev->msix_entry_used[LIGHTNING_MSIX_VECTOR]) {
                msix_vector_use(pdev, LIGHTNING_MSIX_VECTOR);
            }
            msix_notify(pdev, LIGHTNING_MSIX_VECTOR);
        }
        return;
    }
    pci_set_irq(pdev, action.set_intx);
}

static void lightning_irq(void *opaque, bool asserted, bool retrigger)
{
    LightningState *s = LIGHTNING(opaque);
    s->policy.irq.venus_irq = asserted;
    lightning_update_irq(s, retrigger);
}

static uint64_t lightning_read(void *opaque, hwaddr addr, unsigned size)
{
    LightningState *s = opaque;

    if (s->console && size == LIGHTNING_SCANOUT_REGISTER_BYTES) {
        uint32_t value;
#if defined(CONFIG_OPENGL)
        if (lightning_gdi_runtime_read(s->gdi_runtime, addr, &value)) {
            return value;
        }
#endif
        if (lightning_display_host_read(s->cpu_damage, addr, &value)) {
            return value;
        }
        if (lightning_cursor_host_read(s->cursor_host, addr, &value)) {
            return value;
        }
        if (ql_device_read_scanout(&s->policy, (uint32_t)addr,
                                   s->post_capture != NULL,
                                   s->gpu_scanout &&
                                       (qemu_console_has_gl(s->console) ||
                                        qemu_console_has_dmabuf(s->console)),
                                   &value)) {
            return value;
        }
    }
    if (size == LIGHTNING_REGISTER_BYTES && addr >= LIGHTNING_VENUS_REG_BASE &&
        addr < LIGHTNING_VENUS_REG_END) {
        return lightning_venus_read(s->venus, addr);
    }
    return 0;
}

static void lightning_write(void *opaque, hwaddr addr, uint64_t val, unsigned size)
{
    LightningState *s = opaque;

    if (s->console && size == LIGHTNING_SCANOUT_REGISTER_BYTES) {
        uint32_t actions = QL_DEV_ACT_NONE;
#if defined(CONFIG_OPENGL)
        if (addr == LIGHTNING_GDI_REG_COMMAND && val == LIGHTNING_GDI_SUBMIT &&
            ql_device_post_blocks_native(&s->policy)) {
            return;
        }
        if (lightning_gdi_runtime_write(s->gdi_runtime, addr, val,
                memory_region_get_ram_ptr(&s->graphics_ram),
                memory_region_size(&s->graphics_ram),
                s->policy.width, s->policy.height)) {
            uint64_t wake = lightning_gdi_runtime_wake(s->gdi_runtime,
                qemu_clock_get_ns(QEMU_CLOCK_REALTIME), lightning_gdi_refresh_millihz(s));
            if (wake) {
                timer_mod_anticipate_ns(s->gdi_timer, wake);
            }
            return;
        }
#endif
        if (addr == LIGHTNING_DISPLAY_REG_COMMAND) {
            lightning_cpu_damage_submit(s, val);
            return;
        }
        if (lightning_display_host_write(s->cpu_damage, addr, val)) {
            return;
        }
        if (lightning_cursor_write(s, addr, val)) {
            return;
        }
        if (ql_device_write_scanout(&s->policy, (uint32_t)addr, (uint32_t)val,
                                    s->post_capture != NULL, &actions)) {
            if (actions & QL_DEV_ACT_CANCEL_GDI) {
                lightning_gdi_cancel(s);
            }
            if (actions & QL_DEV_ACT_CURSOR_CANVAS_OFF) {
                lightning_cursor_canvas(s, false);
            }
            if (actions & QL_DEV_ACT_POST_SCHEDULE) {
                qemu_bh_schedule(s->post_capture);
            }
            if (actions & QL_DEV_ACT_POST_CANCEL) {
                qemu_bh_cancel(s->post_capture);
            }
            if (actions & QL_DEV_ACT_PRESENT) {
                lightning_display_present(s);
            }
            if (actions & QL_DEV_ACT_DISABLE) {
                lightning_display_disable(s);
            }
            if (actions & QL_DEV_ACT_UPDATE_IRQ) {
                lightning_update_irq(s, (actions & QL_DEV_ACT_RETRIGGER_IRQ) != 0);
            }
            return;
        }
    }
    if (size == LIGHTNING_REGISTER_BYTES && addr >= LIGHTNING_VENUS_REG_BASE &&
        addr < LIGHTNING_VENUS_REG_END) {
        lightning_venus_write(s->venus, addr, val);
    }
}

static const MemoryRegionOps lightning_ops = {
    .read = lightning_read,
    .write = lightning_write,
    .endianness = DEVICE_LITTLE_ENDIAN,
    .valid = {.min_access_size = 4, .max_access_size = 4},
    .impl = {.min_access_size = 4, .max_access_size = 4},
};

static void lightning_get_int32(Object *obj, Visitor *v, const char *name, void *opaque,
                                Error **errp)
{
    int32_t value = *(int32_t *)opaque;
    visit_type_int32(v, name, &value, errp);
}

static void lightning_get_gpu_images_live(Object *obj, Visitor *v, const char *name,
                                          void *opaque, Error **errp)
{
    uint32_t live = ((LightningState *)opaque)->policy.gpu.live_count;
    visit_type_uint32(v, name, &live, errp);
}

static void lightning_get_cursor_faults(Object *obj, Visitor *v, const char *name,
                                        void *opaque, Error **errp)
{
    uint32_t value = lightning_cursor_host_faults(LIGHTNING(obj)->cursor_host);
    visit_type_uint32(v, name, &value, errp);
}

static void lightning_set_cursor_faults(Object *obj, Visitor *v, const char *name,
                                        void *opaque, Error **errp)
{
    uint32_t value;
    if (visit_type_uint32(v, name, &value, errp) &&
        !lightning_cursor_host_set_faults(LIGHTNING(obj)->cursor_host, value)) {
        error_setg(errp, "cursor-ui-rejections requires an active cursor plane and count 0..2");
    }
}

static bool lightning_get_cursor_shown(Object *obj, Error **errp)
{
    return LIGHTNING(obj)->policy.cursor.shown;
}

static void lightning_register_qom_metrics(LightningState *s)
{
    object_property_add_uint64_ptr(OBJECT(s), "gpu-frames", &s->policy.gpu.gpu_frames,
                                   OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "cpu-frames", &s->policy.cpu_frames,
                                   OBJ_PROP_FLAG_READ);
    lightning_add_display_diagnostics(s);
#if defined(CONFIG_OPENGL)
    lightning_add_gdi_diagnostics(s);
#endif
    object_property_add_uint64_ptr(OBJECT(s), "gpu-invalid-frames",
                                   &s->policy.gpu.gpu_invalid_frames, OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "gpu-last-error",
                                   &s->policy.gpu.gpu_last_error, OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "gpu-read-ns-last",
                                   &s->policy.gpu.gpu_read_ns_last, OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "gpu-read-ns-max",
                                   &s->policy.gpu.gpu_read_ns_max, OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "gpu-read-ns-total",
                                   &s->policy.gpu.gpu_read_ns_total, OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "gpu-retired-imports",
                                   &s->policy.gpu.gpu_retired_imports, OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "gpu-released-imports",
                                   &s->policy.gpu.gpu_released_imports, OBJ_PROP_FLAG_READ);
    object_property_add(OBJECT(s), "gpu-images-live", "uint32", lightning_get_gpu_images_live,
                        NULL, NULL, s);
    object_property_add_uint64_ptr(OBJECT(s), "cursor-defines", &s->policy.cursor.defines,
                                   OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "cursor-rejects", &s->policy.cursor.rejects,
                                   OBJ_PROP_FLAG_READ);
    object_property_add_uint64_ptr(OBJECT(s), "cursor-moves", &s->policy.cursor.moves,
                                   OBJ_PROP_FLAG_READ);
    object_property_add(OBJECT(s), "cursor-ui-rejections", "uint32",
                        lightning_get_cursor_faults, lightning_set_cursor_faults, NULL, NULL);
    object_property_add_bool(OBJECT(s), "cursor-shown", lightning_get_cursor_shown, NULL);
    object_property_add(OBJECT(s), "cursor-x", "int32", lightning_get_int32, NULL, NULL,
                        &s->policy.cursor.mouse_x);
    object_property_add(OBJECT(s), "cursor-y", "int32", lightning_get_int32, NULL, NULL,
                        &s->policy.cursor.mouse_y);
    object_property_add_uint64_ptr(OBJECT(s), "msix-messages", &s->policy.irq.msix_messages,
                                   OBJ_PROP_FLAG_READ);
}

static void lightning_realize(PCIDevice *pdev, Error **errp)
{
    LightningState *s = LIGHTNING(pdev);

    ql_device_init(&s->policy);
    if (s->boot_display && !s->scanout) {
        error_setg(errp, "Lightning boot-display requires scanout=on");
        return;
    }
    if (s->low_mmio && s->aperture_mib != 1024) {
        error_setg(errp, "Lightning low-mmio requires aperture-mib=1024");
        return;
    }
    lightning_register_qom_metrics(s);
#if defined(CONFIG_OPENGL)
    if (s->gdi_offload && (!s->scanout || s->gpu_scanout)) {
        error_setg(errp, "Lightning gdi-offload requires scanout=on,gpu-scanout=off");
        return;
    }
#endif
    if (!s->venus_socket || !*s->venus_socket) {
        error_setg(errp, "lightning-pci requires venus-socket");
        return;
    }
    if (!memory_region_init_ram(&s->graphics_ram, OBJECT(s), "lightning-graphics-memory",
                                s->low_mmio ? LIGHTNING_MEMORY_ARENA_BYTES / 2 :
                                              LIGHTNING_MEMORY_ARENA_BYTES, errp)) {
        return;
    }
    if (!memory_region_init_ram(&s->cursor_window, OBJECT(s), "lightning-cursor-shape",
                                LIGHTNING_SCANOUT_CURSOR_SHAPE_BYTES, errp)) {
        return;
    }
    if (!memory_region_init_ram(&s->damage_window, OBJECT(s), "lightning-display-damage",
                                LIGHTNING_DISPLAY_DAMAGE_BYTES, errp)) {
        return;
    }
    pdev->config[PCI_INTERRUPT_PIN] = LIGHTNING_INTERRUPT_PIN;
    memory_region_init(&s->control_bar, OBJECT(s), "lightning-control-bar",
                       LIGHTNING_CONTROL_BAR_BYTES);
    memory_region_init_io(&s->control, OBJECT(s), &lightning_ops, s, TYPE_LIGHTNING,
                          LIGHTNING_SCANOUT_CURSOR_SHAPE_OFFSET);
    memory_region_add_subregion(&s->control_bar, 0, &s->control);
    memory_region_add_subregion(&s->control_bar, LIGHTNING_SCANOUT_CURSOR_SHAPE_OFFSET,
                                &s->cursor_window);
    memory_region_add_subregion_overlap(&s->control_bar, LIGHTNING_DISPLAY_DAMAGE_OFFSET,
                                        &s->damage_window, 1);
    pci_register_bar(pdev, LIGHTNING_CONTROL_BAR, PCI_BASE_ADDRESS_SPACE_MEMORY, &s->control_bar);
    pci_register_bar(pdev, LIGHTNING_MEMORY_BAR_INDEX,
                     PCI_BASE_ADDRESS_SPACE_MEMORY |
                         (s->low_mmio ? 0 : PCI_BASE_ADDRESS_MEM_TYPE_64) |
                         PCI_BASE_ADDRESS_MEM_PREFETCH,
                     &s->graphics_ram);
    s->venus = lightning_venus_new(pdev, &lightning_venus_qemu_ops, s->venus_socket,
                                   lightning_irq, s,
                                   (uint64_t)s->aperture_mib << QLV_MIB_SHIFT,
                                   s->low_mmio, s->ring_iothread, s->venus_supervise, errp);
    if (!s->venus) {
        return;
    }
    if (msix_init_exclusive_bar(pdev, LIGHTNING_MSIX_VECTORS,
                                s->aperture_mib == LIGHTNING_APERTURE_DEFAULT_MIB
                                    ? LIGHTNING_MSIX_BAR
                                    : LIGHTNING_MSIX_BAR_LARGE_APERTURE,
                                errp)) {
        lightning_venus_free(s->venus);
        s->venus = NULL;
        return;
    }
    msix_vector_use(pdev, LIGHTNING_MSIX_VECTOR);
    if (s->venus && s->scanout) {
        s->cpu_damage = lightning_display_host_new();
        s->cursor_host = lightning_cursor_host_new();
        if (!s->cpu_damage || !s->cursor_host) {
            error_setg(errp, "Lightning display staging allocation failed");
            lightning_display_host_free(s->cpu_damage);
            s->cpu_damage = NULL;
            lightning_cursor_host_free(s->cursor_host);
            s->cursor_host = NULL;
            msix_uninit_exclusive_bar(pdev);
            lightning_venus_free(s->venus);
            s->venus = NULL;
            return;
        }
        s->console = qemu_graphic_console_create(DEVICE(pdev), 0, &lightning_display_ops, s);
        if (memory_region_size(&s->graphics_ram) == LIGHTNING_MEMORY_ARENA_BYTES) {
            s->post_capture = qemu_bh_new(lightning_post_capture, s);
        }
        s->cpu_pace = timer_new_ns(QEMU_CLOCK_REALTIME, lightning_cpu_paced_present, s);
        s->gpu_present = qemu_bh_new(lightning_gpu_present, s);
#if defined(CONFIG_OPENGL)
        s->gpu_copy_timer = timer_new_ns(QEMU_CLOCK_REALTIME, lightning_gpu_copy_poll, s);
#endif
        s->gpu_release = qemu_bh_new(lightning_gpu_release, s);
        s->retired_images = g_ptr_array_new();
        s->cpu_present = qemu_bh_new(lightning_cpu_present, s);
        s->display_blank = qemu_bh_new(lightning_display_blank, s);
        s->cursor_update = qemu_bh_new(lightning_cursor_update, s);
        s->hidden_cursor = cursor_builtin_hidden();
        lightning_venus_set_scanout(s->venus, lightning_gpu_register, lightning_gpu_revoke, s);
#if defined(CONFIG_OPENGL)
        if (s->gdi_offload) {
            lightning_gdi_realize(s, errp);
            if (!s->gdi_runtime) {
                return;
            }
        }
#endif
        lightning_display_disable(s);
        if (s->boot_display) {
            s->ramfb = ramfb_setup(true, errp);
            if (!s->ramfb) {
                return;
            }
        }
    }
}

static void lightning_exit(PCIDevice *pdev)
{
    LightningState *s = LIGHTNING(pdev);

    if (s->console) {
        if (s->post_capture) {
            qemu_bh_delete(s->post_capture);
            s->post_capture = NULL;
        }
        s->policy.post.post_status = LIGHTNING_SCANOUT_POST_IDLE;
        lightning_display_disable(s);
        lightning_cursor_update(s);
        qemu_bh_cancel(s->display_blank);
        lightning_display_blank(s);
        qemu_bh_delete(s->gpu_present);
        qemu_bh_delete(s->cpu_present);
        qemu_bh_delete(s->display_blank);
        qemu_bh_delete(s->cursor_update);
        timer_free(s->cpu_pace);
        s->cpu_pace = NULL;
#if defined(CONFIG_OPENGL)
        timer_free(s->gpu_copy_timer);
        s->gpu_copy_timer = NULL;
#endif
        lightning_display_host_free(s->cpu_damage);
        s->cpu_damage = NULL;
        lightning_cursor_host_free(s->cursor_host);
        s->cursor_host = NULL;
        g_clear_pointer(&s->cursor, cursor_unref);
        g_clear_pointer(&s->hidden_cursor, cursor_unref);
        lightning_gpu_revoke(s, 0, 0);
#if defined(CONFIG_OPENGL)
        if (s->gdi_timer) {
            timer_free(s->gdi_timer);
            s->gdi_timer = NULL;
        }
        if (s->gdi_runtime) {
            if (!lightning_gdi_runtime_release(s->gdi_runtime)) {
                warn_report("Lightning GDI teardown retained pending GPU/UI ownership");
            }
            s->gdi_runtime = NULL;
        }
        if (s->gl_context) {
            qemu_console_gl_ctx_make_current(s->console, s->gl_context);
            if (s->gpu_copy_fence) {
                glFinish();
                glDeleteSync(s->gpu_copy_fence);
                s->gpu_copy_fence = NULL;
            }
            lightning_gpu_release_retired(s);
            egl_fb_destroy(&s->gpu_frame);
            qemu_console_gl_ctx_destroy(s->console, s->gl_context);
        }
#endif
        qemu_bh_delete(s->gpu_release);
        g_ptr_array_free(s->retired_images, true);
        lightning_venus_set_scanout(s->venus, NULL, NULL, NULL);
        qemu_graphic_console_close(s->console);
        s->console = NULL;
        g_clear_pointer(&s->cpu_frame, g_free);
    }
    lightning_venus_free(s->venus);
    s->venus = NULL;
    if (msix_present(pdev)) {
        msix_uninit_exclusive_bar(pdev);
    }
    pci_set_irq(pdev, 0);
}

static void lightning_reset_hold(Object *obj, ResetType type)
{
    LightningState *s = LIGHTNING(obj);

    if (type == RESET_TYPE_WAKEUP) {
        return;
    }
    if (s->post_capture) {
        qemu_bh_cancel(s->post_capture);
    }
    lightning_gpu_revoke(s, 0, 0);
    ql_device_reset(&s->policy);
    if (s->ramfb) {
        ramfb_reset(s->ramfb);
    }
    lightning_display_disable(s);
    if (s->display_blank) {
        qemu_bh_cancel(s->display_blank);
    }
    if (s->console) {
        lightning_display_blank(s);
    }
#if defined(CONFIG_OPENGL)
    lightning_gdi_runtime_interrupt_reset(s->gdi_runtime);
#endif
    lightning_venus_reset(s->venus);
    memset(memory_region_get_ram_ptr(&s->graphics_ram), 0,
           memory_region_size(&s->graphics_ram));
    memset(memory_region_get_ram_ptr(&s->cursor_window), 0, LIGHTNING_SCANOUT_CURSOR_SHAPE_BYTES);
    memset(memory_region_get_ram_ptr(&s->damage_window), 0, LIGHTNING_DISPLAY_DAMAGE_BYTES);
    if (s->console) {
        lightning_cursor_reset(s);
    }
}

static void lightning_reset_exit(Object *obj, ResetType type)
{
    if (type == RESET_TYPE_WAKEUP) {
        lightning_update_irq(LIGHTNING(obj), false);
    }
}

static void lightning_write_config(PCIDevice *dev, uint32_t address,
                                   uint32_t value, int length)
{
    bool was_msix = msix_enabled(dev);

    pci_default_write_config(dev, address, value, length);
    if (was_msix != msix_enabled(dev)) {
        lightning_update_irq(LIGHTNING(dev), true);
    }
}

static const VMStateDescription lightning_vmstate = {
    .name = TYPE_LIGHTNING,
    .unmigratable = true,
};

static const Property lightning_properties[] = {
    DEFINE_PROP_STRING("venus-socket", LightningState, venus_socket),
    DEFINE_PROP_BOOL("scanout", LightningState, scanout, false),
    DEFINE_PROP_BOOL("boot-display", LightningState, boot_display, false),
    DEFINE_PROP_BOOL("gpu-scanout", LightningState, gpu_scanout, false),
#if defined(CONFIG_OPENGL)
    DEFINE_PROP_BOOL("gdi-offload", LightningState, gdi_offload, false),
    DEFINE_PROP_BOOL("gdi-present-mailbox", LightningState, gdi_present_mailbox, false),
#endif
    DEFINE_PROP_UINT32("aperture-mib", LightningState, aperture_mib,
                       LIGHTNING_APERTURE_DEFAULT_MIB),
    DEFINE_PROP_BOOL("low-mmio", LightningState, low_mmio, false),
    DEFINE_PROP_BOOL("ring-iothread", LightningState, ring_iothread, true),
    DEFINE_PROP_BOOL("venus-supervise", LightningState, venus_supervise, true),
};

static void lightning_class_init(ObjectClass *klass, const void *data)
{
    DeviceClass *dc = DEVICE_CLASS(klass);
    PCIDeviceClass *pc = PCI_DEVICE_CLASS(klass);
    ResettableClass *rc = RESETTABLE_CLASS(klass);

    pc->realize = lightning_realize;
    pc->exit = lightning_exit;
    pc->config_write = lightning_write_config;
    pc->vendor_id = LIGHTNING_MEMORY_VENDOR_ID;
    pc->device_id = LIGHTNING_MEMORY_DEVICE_ID;
    pc->class_id = PCI_CLASS_DISPLAY_OTHER;
    dc->vmsd = &lightning_vmstate;
    device_class_set_props(dc, lightning_properties);
    dc->desc = "Lightning render adapter (Venus transport to the host GPU)";
    rc->phases.hold = lightning_reset_hold;
    rc->phases.exit = lightning_reset_exit;
    set_bit(DEVICE_CATEGORY_DISPLAY, dc->categories);
}

static const TypeInfo lightning_info = {
    .name = TYPE_LIGHTNING,
    .parent = TYPE_PCI_DEVICE,
    .instance_size = sizeof(LightningState),
    .class_init = lightning_class_init,
    .interfaces = (const InterfaceInfo[]){{INTERFACE_CONVENTIONAL_PCI_DEVICE}, {}},
};

static void lightning_register_types(void)
{
    type_register_static(&lightning_info);
}

type_init(lightning_register_types)
