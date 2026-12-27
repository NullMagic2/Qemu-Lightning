/*
 * Module: lightning.qemu.display
 * Purpose: Thin QEMU QemuConsole, DisplaySurface, POST capture, and cursor BH shim
 *          delegating POST takeover and cursor tracking policy to `#![no_std]` Rust.
 * Created: 2026-12-24
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#include "lightning-internal.h"
#include "qapi/error.h"
#include "qapi/visitor.h"

static void lightning_post_refresh(LightningState *s);

void lightning_display_native(LightningState *s, uint32_t width, uint32_t height)
{
    if (s->ramfb && !s->policy.post.native_display) {
        qemu_console_gl_scanout_disable(s->console);
        qemu_console_set_surface(s->console, qemu_create_displaysurface(width, height));
    }
    s->policy.post.native_display = true;
}

static bool lightning_display_update(void *opaque)
{
    LightningState *s = opaque;

    if (s->ramfb && !s->policy.post.native_display) {
        ramfb_display_update(s->console, s->ramfb);
    } else if (ql_device_post_active(&s->policy)) {
        lightning_post_refresh(s);
    }
    return true;
}

void lightning_cursor_canvas(LightningState *s, bool enabled)
{
    lightning_cursor_host_canvas(s->cursor_host, enabled);
    if (s->cursor_update) {
        qemu_bh_schedule(s->cursor_update);
    }
}

void lightning_display_blank(void *opaque)
{
    LightningState *s = opaque;

    if (s->console) {
        s->policy.post.frame_owner = QL_FRAME_OWNER_NONE;
        s->active_dmabuf = NULL;
        qemu_console_gl_scanout_disable(s->console);
        DisplaySurface *surface = qemu_console_surface(s->console);

        if (!surface || (s->ramfb && !s->policy.post.native_display)) {
            surface = qemu_create_displaysurface(LIGHTNING_SCANOUT_MODE_0_WIDTH,
                                                 LIGHTNING_SCANOUT_MODE_0_HEIGHT);
            if (s->ramfb && !s->policy.post.native_display) {
                surface->flags |= QEMU_VGA_TEXT_FLAG;
            }
            qemu_console_set_surface(s->console, surface);
        }
        memset(surface_data(surface), 0, surface_stride(surface) * surface_height(surface));
        qemu_console_update_full(s->console);
    }
}

void lightning_display_disable(LightningState *s)
{
    lightning_gdi_cancel(s);
    lightning_cursor_canvas(s, false);
#if defined(CONFIG_OPENGL)
    if (s->gpu_copy_fence) {
        s->gpu_copy_cancelled = true;
    }
#endif
    s->policy.display_status = LIGHTNING_SCANOUT_IDLE;
    if (s->cpu_pace) {
        timer_del(s->cpu_pace);
        lightning_display_host_reset(s->cpu_damage);
    }
    if (s->gpu_present) {
        qemu_bh_cancel(s->gpu_present);
        qemu_bh_cancel(s->cpu_present);
        s->cpu_frame_pending = false;
        if (ql_device_post_disable(&s->policy)) {
            qemu_bh_schedule(s->display_blank);
        }
    }
}

void lightning_cpu_present(void *opaque)
{
    LightningState *s = opaque;
    uint32_t width = s->cpu_frame_width, height = s->cpu_frame_height;
    size_t row_bytes = (size_t)width * LIGHTNING_SCANOUT_PIXEL_BYTES;
    DisplaySurface *surface;
    int first = -1, last = -1;

    if (!s->cpu_frame_pending) {
        return;
    }
    s->cpu_frame_pending = false;
    lightning_display_native(s, width, height);
    surface = qemu_console_surface(s->console);

    if (!surface || surface_is_placeholder(surface) ||
        surface_width(surface) != width || surface_height(surface) != height ||
        surface_format(surface) != PIXMAN_x8r8g8b8) {
        surface = qemu_create_displaysurface(width, height);
        for (uint32_t row = 0; row < height; row++) {
            memcpy((uint8_t *)surface_data(surface) + (size_t)row * surface_stride(surface),
                   s->cpu_frame + row * row_bytes, row_bytes);
        }
        qemu_console_gl_scanout_disable(s->console);
        qemu_console_set_surface(s->console, surface);
        ql_device_post_new_frame(&s->policy, QL_FRAME_OWNER_CPU, width, height);
        qemu_console_update_full(s->console);
        s->policy.display_status = LIGHTNING_SCANOUT_ACTIVE;
        s->policy.cpu_frames++;
        return;
    }
    for (uint32_t row = 0; row < height; row++) {
        uint8_t *destination = (uint8_t *)surface_data(surface) +
                               (size_t)row * surface_stride(surface);
        const uint8_t *source = s->cpu_frame + row * row_bytes;
        if (memcmp(destination, source, row_bytes)) {
            memcpy(destination, source, row_bytes);
            first = first < 0 ? (int)row : first;
            last = row;
        }
    }
    if (first >= 0) {
        qemu_console_update(s->console, 0, first, width, last - first + 1);
    }
    ql_device_post_new_frame(&s->policy, QL_FRAME_OWNER_CPU, width, height);
    s->policy.display_status = LIGHTNING_SCANOUT_ACTIVE;
    s->policy.cpu_frames++;
}

static uint8_t *lightning_post_ram(LightningState *s)
{
    return (uint8_t *)memory_region_get_ram_ptr(&s->graphics_ram) +
           LIGHTNING_MEMORY_SEGMENT_BYTES;
}

static void lightning_post_refresh(LightningState *s)
{
    DisplaySurface *surface = qemu_console_surface(s->console);
    uint32_t post_w = s->policy.post.post_width;
    uint32_t post_h = s->policy.post.post_height;
    size_t pitch = (size_t)post_w * LIGHTNING_SCANOUT_PIXEL_BYTES;
    uint8_t *pixels = lightning_post_ram(s);
    int first = -1, last = -1;

    if (!surface || surface_width(surface) != post_w || surface_height(surface) != post_h) {
        return;
    }
    for (uint32_t row = 0; row < post_h; row++) {
        uint8_t *display_row = (uint8_t *)surface_data(surface) + row * surface_stride(surface);
        const uint8_t *post_row = pixels + row * pitch;
        if (memcmp(display_row, post_row, pitch)) {
            memcpy(display_row, post_row, pitch);
            first = first < 0 ? (int)row : first;
            last = row;
        }
    }
    if (first >= 0) {
        qemu_console_update(s->console, 0, first, post_w, last - first + 1);
    }
}

void lightning_post_capture(void *opaque)
{
    LightningState *s = opaque;
    DisplaySurface *shown, *owned = NULL;
    bool gpu_busy = false;
    QlPostCapturePlan plan;

#if defined(CONFIG_OPENGL)
    gpu_busy = s->gpu_copy_fence != NULL;
#endif
    plan = ql_device_post_capture_begin(&s->policy,
                                        s->policy.display_status == LIGHTNING_SCANOUT_PENDING,
                                        gpu_busy);
    if (plan.decision != QL_POST_DECISION_PROCEED) {
        return;
    }
    shown = qemu_console_surface(s->console);
    if (plan.clear) {
#if defined(CONFIG_OPENGL)
        if (s->policy.post.frame_owner == QL_FRAME_OWNER_GDI) {
            lightning_gdi_cancel(s);
            lightning_gdi_pump(s);
            if (s->policy.post.frame_owner == QL_FRAME_OWNER_GDI) {
                return;
            }
        }
#endif
        owned = qemu_create_displaysurface(plan.width, plan.height);
        memset(surface_data(owned), 0, (size_t)surface_stride(owned) * plan.height);
        shown = owned;
#if defined(CONFIG_OPENGL)
    } else if (plan.flip_gpu_copy) {
        if (s->gpu_frame.width != plan.width || s->gpu_frame.height != plan.height) {
            return;
        }
        owned = qemu_create_displaysurface(plan.width, plan.height);
        if (!lightning_post_read_gpu(s, owned)) {
            qemu_free_displaysurface(owned);
            return;
        }
        shown = owned;
#endif
    } else if (s->policy.post.frame_owner != QL_FRAME_OWNER_CPU || !shown ||
               surface_is_placeholder(shown) ||
               surface_format(shown) != PIXMAN_x8r8g8b8 ||
               surface_width(shown) != plan.width || surface_height(shown) != plan.height) {
        return;
    }
    if ((size_t)surface_stride(shown) < plan.pitch) {
        if (owned) {
            qemu_free_displaysurface(owned);
        }
        return;
    }
    for (uint32_t row = 0; row < plan.height; row++) {
        size_t source_row = plan.flip_gpu_copy ? plan.height - 1 - row : row;
        const uint8_t *source = (uint8_t *)surface_data(shown) +
                                source_row * surface_stride(shown);
        memcpy(lightning_post_ram(s) + (size_t)row * plan.pitch, source, plan.pitch);
    }
    memory_region_set_dirty(&s->graphics_ram, LIGHTNING_MEMORY_SEGMENT_BYTES,
                            (size_t)plan.pitch * plan.height);
    if (plan.flip_gpu_copy) {
        for (uint32_t row = 0; row < plan.height; row++) {
            memcpy((uint8_t *)surface_data(owned) + (size_t)row * surface_stride(owned),
                   lightning_post_ram(s) + (size_t)row * plan.pitch, plan.pitch);
        }
    }
    if (owned) {
        qemu_console_gl_scanout_disable(s->console);
        qemu_console_set_surface(s->console, owned);
        qemu_console_update_full(s->console);
    }
    lightning_gdi_cancel(s);
    lightning_cursor_canvas(s, false);
    ql_device_post_capture_complete(&s->policy, plan.width, plan.height);
}

void lightning_cpu_paced_present(void *opaque)
{
    LightningState *s = opaque;
    LightningDisplayView view;
    DisplaySurface *surface;
    LightningDisplayRect damage;
    uint32_t status;
    bool replace_surface;
    bool published = true;

    if (!lightning_display_host_view(s->cpu_damage, &view)) {
        return;
    }
    if (view.blank) {
        if (!ql_device_post_active(&s->policy)) {
            lightning_display_blank(s);
        }
    } else {
        lightning_display_native(s, view.width, view.height);
        surface = qemu_console_surface(s->console);
        replace_surface = !surface || surface_is_placeholder(surface) ||
            surface_width(surface) != view.width || surface_height(surface) != view.height ||
            surface_format(surface) != PIXMAN_x8r8g8b8;

        if (replace_surface) {
            surface = qemu_create_displaysurface(view.width, view.height);
        }
        published = lightning_display_host_copy(s->cpu_damage, surface_data(surface),
            (size_t)surface_stride(surface) * surface_height(surface),
            surface_width(surface), surface_height(surface), surface_stride(surface),
            replace_surface, &damage);
        if (!published) {
            if (replace_surface) {
                qemu_free_displaysurface(surface);
            }
            goto complete;
        }
        if (replace_surface) {
            qemu_console_gl_scanout_disable(s->console);
            qemu_console_set_surface(s->console, surface);
        }
        ql_device_post_new_frame(&s->policy, QL_FRAME_OWNER_CPU, view.width, view.height);
        qemu_console_update(s->console, damage.x, damage.y, damage.width, damage.height);
        s->policy.cpu_frames++;
    }
complete:
    lightning_display_host_complete(s->cpu_damage, published,
                                    qemu_clock_get_ns(QEMU_CLOCK_REALTIME));
    lightning_display_host_read(s->cpu_damage, LIGHTNING_DISPLAY_REG_STATUS, &status);
    s->policy.display_status = status;
}

void lightning_cpu_damage_submit(LightningState *s, uint32_t command)
{
    const QemuUIInfo *info = qemu_console_ui_info_supported(s->console) ?
        qemu_console_get_ui_info(s->console) : NULL;
    uint32_t result;

    if (command != LIGHTNING_DISPLAY_DISABLE && ql_device_post_blocks_native(&s->policy)) {
        lightning_display_host_reject(s->cpu_damage, LIGHTNING_DISPLAY_BUSY);
        return;
    }
    if (s->policy.gpu_resource ||
        (s->policy.display_status == LIGHTNING_SCANOUT_PENDING &&
         !lightning_display_host_pending(s->cpu_damage))) {
        lightning_display_host_reject(s->cpu_damage, LIGHTNING_DISPLAY_BUSY);
        return;
    }
    lightning_display_host_refresh(s->cpu_damage, info ? info->refresh_rate : 0);
    result = lightning_display_host_submit(s->cpu_damage, command,
        s->policy.width, s->policy.height, s->policy.stride, s->policy.offset,
        memory_region_get_ram_ptr(&s->graphics_ram), memory_region_size(&s->graphics_ram),
        memory_region_get_ram_ptr(&s->damage_window), LIGHTNING_DISPLAY_DAMAGE_BYTES,
        qemu_clock_get_ns(QEMU_CLOCK_REALTIME));
    if (result != LIGHTNING_DISPLAY_OK) {
        return;
    }
    lightning_cursor_canvas(s, command != LIGHTNING_DISPLAY_DISABLE);
    lightning_gdi_cancel(s);
    qemu_bh_cancel(s->display_blank);
    s->policy.display_status = LIGHTNING_SCANOUT_PENDING;
    timer_mod_ns(s->cpu_pace, lightning_display_host_deadline(s->cpu_damage));
}

void lightning_display_present(LightningState *s)
{
    const uint8_t *source;
    uint8_t *destination;
    uint32_t row_bytes;

    if (s->policy.display_status == LIGHTNING_SCANOUT_PENDING ||
        ql_device_post_blocks_native(&s->policy)) {
        return;
    }
    lightning_gdi_cancel(s);
    timer_del(s->cpu_pace);
    lightning_display_host_reset(s->cpu_damage);
    if (s->policy.gpu_resource) {
        s->gpu_read_start_ns = qemu_clock_get_ns(QEMU_CLOCK_REALTIME);
        if (!s->gpu_scanout) {
            lightning_gpu_complete(s, LIGHTNING_SCANOUT_INVALID);
            return;
        }
        s->pending_resource = s->policy.gpu_resource;
        s->pending_width = s->policy.width;
        s->pending_height = s->policy.height;
        s->policy.display_status = LIGHTNING_SCANOUT_PENDING;
        qemu_bh_cancel(s->display_blank);
        qemu_bh_cancel(s->cpu_present);
        s->cpu_frame_pending = false;
        qemu_bh_schedule(s->gpu_present);
        return;
    }
    if (!lightning_scanout_valid(s->policy.width, s->policy.height, s->policy.stride,
                                 s->policy.offset, memory_region_size(&s->graphics_ram))) {
        s->policy.display_status = LIGHTNING_SCANOUT_INVALID;
        return;
    }
    qemu_bh_cancel(s->display_blank);
    row_bytes = s->policy.width * LIGHTNING_SCANOUT_PIXEL_BYTES;
    lightning_cursor_canvas(s, true);
    if (s->cpu_frame_width != s->policy.width || s->cpu_frame_height != s->policy.height) {
        s->cpu_frame = g_realloc(s->cpu_frame, (size_t)row_bytes * s->policy.height);
        s->cpu_frame_width = s->policy.width;
        s->cpu_frame_height = s->policy.height;
    }
    destination = s->cpu_frame;
    source = (const uint8_t *)memory_region_get_ram_ptr(&s->graphics_ram) + s->policy.offset;
    for (uint32_t row = 0; row < s->policy.height; row++) {
        memcpy(destination + (size_t)row * row_bytes,
               source + (size_t)row * s->policy.stride, row_bytes);
    }
    s->policy.display_status = LIGHTNING_SCANOUT_PENDING;
    s->cpu_frame_pending = true;
    qemu_bh_schedule(s->cpu_present);
}

void lightning_cursor_update(void *opaque)
{
    LightningState *s = opaque;
    LightningCursorView view;
    LightningCursorDiagnostics diagnostics;

    if (!lightning_cursor_host_view(s->cursor_host, &view)) {
        return;
    }
    if (lightning_cursor_host_fault(s->cursor_host, view.serial)) {
        lightning_cursor_host_diagnostics(s->cursor_host, &diagnostics);
        ql_device_cursor_sync_diag(&s->policy, diagnostics.defines, diagnostics.rejects,
                                   diagnostics.moves);
        qemu_bh_schedule(s->cursor_update);
        return;
    }
    if (view.shape_changed) {
        QEMUCursor *cursor = NULL;
        QemuCursorResult result;

        if (view.visible) {
            cursor = cursor_alloc(view.width, view.height);
            if (!lightning_cursor_host_copy(s->cursor_host, view.serial,
                                           cursor->data, (size_t)view.width * view.height)) {
                cursor_unref(cursor);
                return;
            }
            cursor->hot_x = view.hot_x;
            cursor->hot_y = view.hot_y;
        }
        if (view.mouse_changed) {
            qemu_console_set_mouse(s->console, view.mouse_x, view.mouse_y, view.visible);
        }
        result = qemu_console_set_cursor_checked(s->console,
                    cursor ? cursor : s->hidden_cursor, view.visible, view.serial);
        if (result != QEMU_CURSOR_READY) {
            cursor_unref(cursor);
            if (result == QEMU_CURSOR_REJECTED && view.visible) {
                lightning_cursor_host_ui_rejected(s->cursor_host);
                lightning_cursor_host_diagnostics(s->cursor_host, &diagnostics);
                ql_device_cursor_sync_diag(&s->policy, diagnostics.defines, diagnostics.rejects,
                                           diagnostics.moves);
                qemu_bh_schedule(s->cursor_update);
            }
            return;
        }
        cursor_unref(s->cursor);
        s->cursor = cursor;
        lightning_display_host_cursor_published(s->cpu_damage, true, false);
    }
    if (view.mouse_changed && !view.shape_changed) {
        qemu_console_set_mouse(s->console, view.mouse_x, view.mouse_y, view.visible);
    }
    lightning_cursor_host_complete(s->cursor_host, view.serial);
}

bool lightning_cursor_write(LightningState *s, uint32_t address, uint32_t value)
{
    LightningCursorDiagnostics diagnostics;

    if (!lightning_cursor_host_write(s->cursor_host, address, value,
                                     memory_region_get_ram_ptr(&s->cursor_window),
                                     LIGHTNING_SCANOUT_CURSOR_SHAPE_BYTES)) {
        return false;
    }
    lightning_cursor_host_diagnostics(s->cursor_host, &diagnostics);
    ql_device_cursor_sync_diag(&s->policy, diagnostics.defines, diagnostics.rejects,
                               diagnostics.moves);
    qemu_bh_schedule(s->cursor_update);
    return true;
}

void lightning_cursor_reset(LightningState *s)
{
    lightning_cursor_host_reset(s->cursor_host);
    qemu_bh_schedule(s->cursor_update);
}

static void lightning_cursor_retry(void *opaque)
{
    LightningState *s = opaque;
    lightning_cursor_host_retry(s->cursor_host);
    if (s->cursor_update) {
        qemu_bh_schedule(s->cursor_update);
    }
}

static void lightning_cursor_presented(void *opaque, int x, int y, bool enabled, bool moved)
{
    LightningState *s = opaque;
    ql_device_cursor_presented(&s->policy, x, y, enabled);
    lightning_display_host_cursor_published(s->cpu_damage, false, moved);
}

static void lightning_cursor_failed(void *opaque)
{
    LightningState *s = opaque;
    LightningCursorDiagnostics diagnostics;

    lightning_cursor_host_ui_rejected(s->cursor_host);
    lightning_cursor_host_diagnostics(s->cursor_host, &diagnostics);
    ql_device_cursor_sync_diag(&s->policy, diagnostics.defines, diagnostics.rejects,
                               diagnostics.moves);
    if (s->cursor_update) {
        qemu_bh_schedule(s->cursor_update);
    }
}

static void lightning_cursor_detached(void *opaque)
{
    LightningState *s = opaque;
    lightning_cursor_host_detached(s->cursor_host);
    ql_device_cursor_detached(&s->policy);
}

static void lightning_gl_frame_presented(void *opaque, uint64_t serial, int result)
{
#if defined(CONFIG_OPENGL)
    LightningState *s = opaque;
    uint32_t receipt = result == QEMU_GL_FRAME_CONSUMED ? LIGHTNING_GDI_CONSUMER_SUCCESS :
        result == QEMU_GL_FRAME_REJECTED ? LIGHTNING_GDI_CONSUMER_REJECTED :
        result == QEMU_GL_FRAME_REPLAYED ? LIGHTNING_GDI_CONSUMER_REPLAYED :
        LIGHTNING_GDI_CONSUMER_CANCELLED;

    lightning_gdi_runtime_consumed(s->gdi_runtime, serial, receipt);
    if (s->gdi_timer) {
        timer_mod_ns(s->gdi_timer, qemu_clock_get_ns(QEMU_CLOCK_REALTIME));
    }
#endif
}

const GraphicHwOps lightning_display_ops = {
    .gfx_update = lightning_display_update,
    .gl_frame_presented = lightning_gl_frame_presented,
    .cursor_retry = lightning_cursor_retry,
    .cursor_presented = lightning_cursor_presented,
    .cursor_failed = lightning_cursor_failed,
    .cursor_detached = lightning_cursor_detached,
};

typedef enum LightningDisplayMetric {
    DISPLAY_UPDATES, DISPLAY_PARTIAL_UPDATES, DISPLAY_REJECTS,
    DISPLAY_SNAPSHOT_BYTES, DISPLAY_PUBLISHED_BYTES, DISPLAY_FRAMES,
    DISPLAY_REFRESH_NS, DISPLAY_CURSOR_PUBLICATIONS, DISPLAY_CURSOR_MOVES,
} LightningDisplayMetric;

static void lightning_get_display_metric(Object *obj, Visitor *v, const char *name,
                                         void *opaque, Error **errp)
{
    LightningDisplayDiagnostics diagnostics = {0};
    uint64_t value = 0;

    lightning_display_host_diagnostics(LIGHTNING(obj)->cpu_damage, &diagnostics);
    switch ((LightningDisplayMetric)GPOINTER_TO_UINT(opaque)) {
    case DISPLAY_UPDATES: value = diagnostics.accepted_submissions; break;
    case DISPLAY_PARTIAL_UPDATES: value = diagnostics.accepted_partial_submissions; break;
    case DISPLAY_REJECTS: value = diagnostics.rejected_submissions; break;
    case DISPLAY_SNAPSHOT_BYTES: value = diagnostics.bytes_snapshotted; break;
    case DISPLAY_PUBLISHED_BYTES: value = diagnostics.bytes_published; break;
    case DISPLAY_FRAMES: value = diagnostics.published_frames; break;
    case DISPLAY_REFRESH_NS: value = diagnostics.refresh_period_ns; break;
    case DISPLAY_CURSOR_PUBLICATIONS: value = diagnostics.cursor_publications; break;
    case DISPLAY_CURSOR_MOVES: value = diagnostics.cursor_move_publications; break;
    }
    visit_type_uint64(v, name, &value, errp);
}

void lightning_add_display_diagnostics(LightningState *s)
{
    static const struct {
        const char *name;
        LightningDisplayMetric metric;
    } properties[] = {
        {"cpu-damage-updates", DISPLAY_UPDATES},
        {"cpu-partial-updates", DISPLAY_PARTIAL_UPDATES},
        {"cpu-damage-rejects", DISPLAY_REJECTS},
        {"cpu-snapshot-bytes", DISPLAY_SNAPSHOT_BYTES},
        {"cpu-published-bytes", DISPLAY_PUBLISHED_BYTES},
        {"cpu-damage-frames", DISPLAY_FRAMES},
        {"cpu-refresh-ns", DISPLAY_REFRESH_NS},
        {"cursor-publishes", DISPLAY_CURSOR_PUBLICATIONS},
        {"cursor-published-moves", DISPLAY_CURSOR_MOVES},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(properties); i++) {
        object_property_add(OBJECT(s), properties[i].name, "uint64",
                            lightning_get_display_metric, NULL, NULL,
                            GUINT_TO_POINTER(properties[i].metric));
    }
}
