/*
 * Module: lightning.qemu.gpu
 * Purpose: Thin QEMU QemuDmaBuf, EGL/GL copy, and GDI UI-ops shim backed by Rust slot policy.
 * Created: 2026-12-24
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#include "lightning-internal.h"
#include "qapi/error.h"
#include "qapi/visitor.h"
#include "qemu/error-report.h"

#if defined(CONFIG_OPENGL)
QEMU_BUILD_BUG_ON(QL_DRM_FORMAT_XRGB8888 != DRM_FORMAT_XRGB8888);
QEMU_BUILD_BUG_ON(QL_DRM_FORMAT_XBGR8888 != DRM_FORMAT_XBGR8888);

void lightning_gpu_release_retired(LightningState *s)
{
    for (guint i = 0; i < s->retired_images->len; i++) {
        QemuDmaBuf *dmabuf = g_ptr_array_index(s->retired_images, i);

        egl_dmabuf_release_texture(dmabuf);
        qemu_dmabuf_close(dmabuf);
        qemu_dmabuf_free(dmabuf);
    }
    s->policy.gpu.gpu_released_imports += s->retired_images->len;
    g_ptr_array_set_size(s->retired_images, 0);
}
#endif

void lightning_gpu_release(void *opaque)
{
#if defined(CONFIG_OPENGL)
    LightningState *s = opaque;

    if (!s->gpu_copy_fence && s->retired_images->len && s->gl_context &&
        !qemu_console_gl_ctx_make_current(s->console, s->gl_context)) {
        lightning_gpu_release_retired(s);
    }
#endif
}

void lightning_gpu_revoke(void *opaque, uint64_t context, uint64_t resource)
{
    LightningState *s = opaque;
    uint32_t revoked[QL_GPU_IMAGE_SLOTS];
    size_t count = ql_device_gpu_revoke(&s->policy, context, resource,
                                        revoked, QL_GPU_IMAGE_SLOTS);

    for (size_t i = 0; i < count; i++) {
        uint32_t slot = revoked[i];
        QemuDmaBuf *dmabuf = s->gpu_dmabufs[slot];
        if (!dmabuf) {
            continue;
        }
        if (s->active_dmabuf == dmabuf) {
            s->active_dmabuf = NULL;
            if (s->console) {
                qemu_console_gl_scanout_disable(s->console);
            }
        }
        if (qemu_dmabuf_get_texture(dmabuf)) {
            g_ptr_array_add(s->retired_images, g_steal_pointer(&s->gpu_dmabufs[slot]));
            s->policy.gpu.gpu_retired_imports++;
            qemu_bh_schedule(s->gpu_release);
        } else {
            qemu_dmabuf_close(dmabuf);
            g_clear_pointer(&s->gpu_dmabufs[slot], qemu_dmabuf_free);
        }
    }
}

bool lightning_gpu_register(void *opaque, uint64_t context, uint64_t resource,
                            uint32_t width, uint32_t height, uint32_t stride,
                            uint32_t offset, uint32_t format, int fd)
{
    LightningState *s = opaque;
#if defined(CONFIG_OPENGL)
    struct stat metadata;
    QlGpuRegisterPlan plan;
    int duplicate;

    if ((!s->gpu_scanout && !s->gdi_offload) ||
        (!qemu_console_has_gl(s->console) && !qemu_console_has_dmabuf(s->console)) ||
        fstat(fd, &metadata) || metadata.st_size <= 0) {
        return false;
    }
    plan = ql_device_gpu_plan_register(&s->policy, context, resource,
                                       width, height, stride, offset,
                                       format, (uint64_t)metadata.st_size);
    if (plan.decision == QL_GPU_REG_ALREADY_MATCHING) {
        return s->gpu_dmabufs[plan.slot_index] != NULL;
    }
    if (plan.decision != QL_GPU_REG_ALLOCATE_SLOT) {
        return false;
    }
    duplicate = fcntl(fd, F_DUPFD_CLOEXEC, 0);
    if (duplicate < 0) {
        return false;
    }
    s->gpu_dmabufs[plan.slot_index] = qemu_dmabuf_new(
        width, height, &offset, &stride, 0, 0,
        width, height, plan.fourcc, DRM_FORMAT_MOD_LINEAR,
        &duplicate, 1, false, true);
    ql_device_gpu_commit_register(&s->policy, plan.slot_index, context, resource,
                                  width, height, stride, offset, plan.fourcc);
    return true;
#else
    return false;
#endif
}

#if defined(CONFIG_OPENGL)
static GLsync lightning_gpu_fence_current(void)
{
    if (eglGetCurrentContext() == EGL_NO_CONTEXT) {
        return NULL;
    }
    if (epoxy_gl_version() >= (epoxy_is_desktop_gl() ? 32 : 30) ||
        epoxy_has_gl_extension("GL_ARB_sync")) {
        GLsync fence = glFenceSync(GL_SYNC_GPU_COMMANDS_COMPLETE, 0);
        if (fence) {
            glFlush();
            return fence;
        }
    }
    glFinish();
    return NULL;
}
#endif

void lightning_gpu_complete(LightningState *s, uint32_t status)
{
    uint64_t elapsed = qemu_clock_get_ns(QEMU_CLOCK_REALTIME) - s->gpu_read_start_ns;
    bool active = status == LIGHTNING_SCANOUT_ACTIVE;

    if (active) {
        lightning_cursor_canvas(s, true);
    }
    ql_device_gpu_record_completion(&s->policy, elapsed, active);
    s->policy.display_status = status;
    s->policy.irq.gpu_irq = true;
    lightning_update_irq(s, false);
}

#if defined(CONFIG_OPENGL)
static void lightning_gpu_copy_done(LightningState *s)
{
    lightning_gpu_release_retired(s);
    if (s->gpu_copy_cancelled) {
        s->gpu_copy_cancelled = false;
        return;
    }
    lightning_display_native(s, s->pending_width, s->pending_height);
    qemu_console_resize(s->console, s->pending_width, s->pending_height);
    qemu_console_gl_scanout_texture(s->console, s->gpu_frame.texture, false,
                                     s->pending_width, s->pending_height,
                                     0, 0, s->pending_width, s->pending_height, NULL);
    ql_device_post_new_frame(&s->policy, QL_FRAME_OWNER_GPU_COPY,
                             s->pending_width, s->pending_height);
    qemu_console_gl_update(s->console, 0, 0, s->pending_width, s->pending_height);
    lightning_gpu_complete(s, LIGHTNING_SCANOUT_ACTIVE);
}

void lightning_gpu_copy_poll(void *opaque)
{
    LightningState *s = opaque;
    GLenum result;

    if (!s->gpu_copy_fence) {
        return;
    }
    if (!s->gl_context || qemu_console_gl_ctx_make_current(s->console, s->gl_context)) {
        timer_mod_ns(s->gpu_copy_timer,
                     qemu_clock_get_ns(QEMU_CLOCK_REALTIME) + LIGHTNING_GPU_FENCE_POLL_NS);
        return;
    }
    result = glClientWaitSync(s->gpu_copy_fence, 0, 0);
    if (result == GL_TIMEOUT_EXPIRED) {
        timer_mod_ns(s->gpu_copy_timer,
                     qemu_clock_get_ns(QEMU_CLOCK_REALTIME) + LIGHTNING_GPU_FENCE_POLL_NS);
        return;
    }
    if (result == GL_WAIT_FAILED) {
        glFinish();
    }
    glDeleteSync(s->gpu_copy_fence);
    s->gpu_copy_fence = NULL;
    lightning_gpu_copy_done(s);
}
#endif

void lightning_gpu_present(void *opaque)
{
    LightningState *s = opaque;
#if defined(CONFIG_OPENGL)
    QemuDmaBuf *buffer = NULL;
    egl_fb source = EGL_FB_INIT;
    QEMUGLParams params = {.major_ver = 3, .minor_ver = 0};
    uint32_t slot = 0, error = QL_GPU_ERR_NO_IMAGE;
    GLsync display_reads;

    if (s->gpu_copy_fence) {
        goto invalid;
    }
    if (!ql_device_gpu_lookup_present(&s->policy, s->pending_resource,
                                      s->pending_width, s->pending_height,
                                      &slot, &error)) {
        goto invalid;
    }
    buffer = s->gpu_dmabufs[slot];
    if (!buffer) {
        error = QL_GPU_ERR_NO_IMAGE;
        goto invalid;
    }
    if (!qemu_console_has_gl(s->console) && qemu_console_has_dmabuf(s->console)) {
        lightning_display_native(s, s->pending_width, s->pending_height);
        qemu_console_resize(s->console, s->pending_width, s->pending_height);
        s->active_dmabuf = buffer;
        qemu_console_gl_scanout_dmabuf(s->console, buffer);
        ql_device_post_new_frame(&s->policy, QL_FRAME_OWNER_NONE,
                                 s->pending_width, s->pending_height);
        qemu_console_gl_update(s->console, 0, 0, s->pending_width, s->pending_height);
        lightning_gpu_complete(s, LIGHTNING_SCANOUT_ACTIVE);
        return;
    }
    if (!s->gl_context) {
        s->gl_context = qemu_console_gl_ctx_create(s->console, &params);
    }
    display_reads = lightning_gpu_fence_current();
    error = QL_GPU_ERR_NO_CONTEXT;
    if (!s->gl_context || qemu_console_gl_ctx_make_current(s->console, s->gl_context)) {
        if (display_reads) {
            glDeleteSync(display_reads);
        }
        goto invalid;
    }
    if (display_reads) {
        glWaitSync(display_reads, 0, GL_TIMEOUT_IGNORED);
        glDeleteSync(display_reads);
    }
    lightning_gpu_release_retired(s);
    egl_dmabuf_import_texture(buffer);
    error = QL_GPU_ERR_NO_TEXTURE;
    if (!qemu_dmabuf_get_texture(buffer)) {
        goto invalid;
    }
    egl_fb_setup_for_tex(&source, s->pending_width, s->pending_height,
                          qemu_dmabuf_get_texture(buffer), false);
    if (s->gpu_frame.width != s->pending_width || s->gpu_frame.height != s->pending_height) {
        if (!ql_device_post_active(&s->policy)) {
            qemu_console_gl_scanout_disable(s->console);
        }
        if (s->policy.post.frame_owner == QL_FRAME_OWNER_GPU_COPY) {
            s->policy.post.frame_owner = QL_FRAME_OWNER_NONE;
        }
        if (eglGetCurrentContext() != EGL_NO_CONTEXT) {
            glFinish();
        }
        error = QL_GPU_ERR_NO_CONTEXT;
        if (qemu_console_gl_ctx_make_current(s->console, s->gl_context)) {
            goto invalid;
        }
        egl_fb_destroy(&s->gpu_frame);
        egl_fb_setup_new_tex(&s->gpu_frame, s->pending_width, s->pending_height);
    }
    error = QL_GPU_ERR_BAD_FRAMEBUFFER;
    if (glCheckFramebufferStatus(GL_FRAMEBUFFER) != GL_FRAMEBUFFER_COMPLETE) {
        egl_fb_destroy(&source);
        egl_dmabuf_release_texture(buffer);
        goto invalid;
    }
    egl_fb_blit(&s->gpu_frame, &source, false);
    egl_fb_destroy(&source);
    s->gpu_copy_cancelled = false;
    s->gpu_copy_fence = lightning_gpu_fence_current();
    if (s->gpu_copy_fence) {
        timer_mod_ns(s->gpu_copy_timer,
                     qemu_clock_get_ns(QEMU_CLOCK_REALTIME) + LIGHTNING_GPU_FENCE_POLL_NS);
    } else {
        lightning_gpu_copy_done(s);
    }
    return;
invalid:
    ql_device_gpu_record_invalid(&s->policy, error);
#endif
    lightning_gpu_complete(s, LIGHTNING_SCANOUT_INVALID);
}

#if defined(CONFIG_OPENGL)
bool lightning_post_read_gpu(LightningState *s, DisplaySurface *target)
{
    GLint previous_read, pack_buffer, row_length, skip_rows, skip_pixels, alignment;
    bool complete;

    if (!s->gl_context || !s->gpu_frame.framebuffer ||
        qemu_console_gl_ctx_make_current(s->console, s->gl_context) ||
        glGetError() != GL_NO_ERROR) {
        return false;
    }
    glGetIntegerv(GL_READ_FRAMEBUFFER_BINDING, &previous_read);
    glGetIntegerv(GL_PIXEL_PACK_BUFFER_BINDING, &pack_buffer);
    glGetIntegerv(GL_PACK_ROW_LENGTH, &row_length);
    glGetIntegerv(GL_PACK_SKIP_ROWS, &skip_rows);
    glGetIntegerv(GL_PACK_SKIP_PIXELS, &skip_pixels);
    glGetIntegerv(GL_PACK_ALIGNMENT, &alignment);
    glBindFramebuffer(GL_READ_FRAMEBUFFER, s->gpu_frame.framebuffer);
    complete = glCheckFramebufferStatus(GL_READ_FRAMEBUFFER) == GL_FRAMEBUFFER_COMPLETE;
    if (complete) {
        glBindBuffer(GL_PIXEL_PACK_BUFFER, 0);
        glPixelStorei(GL_PACK_ROW_LENGTH, surface_stride(target) / LIGHTNING_SCANOUT_PIXEL_BYTES);
        glPixelStorei(GL_PACK_SKIP_ROWS, 0);
        glPixelStorei(GL_PACK_SKIP_PIXELS, 0);
        glPixelStorei(GL_PACK_ALIGNMENT, LIGHTNING_SCANOUT_PIXEL_BYTES);
        egl_fb_read(target, &s->gpu_frame);
        complete = glGetError() == GL_NO_ERROR;
        glPixelStorei(GL_PACK_ALIGNMENT, alignment);
        glPixelStorei(GL_PACK_SKIP_PIXELS, skip_pixels);
        glPixelStorei(GL_PACK_SKIP_ROWS, skip_rows);
        glPixelStorei(GL_PACK_ROW_LENGTH, row_length);
        glBindBuffer(GL_PIXEL_PACK_BUFFER, pack_buffer);
    }
    glBindFramebuffer(GL_READ_FRAMEBUFFER, previous_read);
    return complete;
}

static bool lightning_gdi_supported(void *opaque)
{
    LightningState *s = opaque;
    return s->console && qemu_console_has_gl(s->console) &&
           qemu_console_gl_retirement_supported(s->console);
}

static bool lightning_gdi_sharing(void *opaque, void *producer_fence)
{
    LightningState *s = opaque;
    return qemu_console_gl_sharing_supported(s->console, producer_fence);
}

static bool lightning_gdi_make_current(void *opaque)
{
    LightningState *s = opaque;
    QEMUGLParams params = {.major_ver = 3, .minor_ver = 3};

    if (!s->console || !qemu_console_has_gl(s->console)) {
        return false;
    }
    if (!s->gl_context) {
        s->gl_context = qemu_console_gl_ctx_create(s->console, &params);
    }
    return s->gl_context &&
           !qemu_console_gl_ctx_make_current(s->console, s->gl_context);
}

static bool lightning_gdi_external_lookup(void *opaque, const LightningGdiExternalImage *source,
                                          uint32_t *texture)
{
    LightningState *s = opaque;
    uint32_t slot = 0;
    QemuDmaBuf *image;

    if (!texture) {
        return false;
    }
    *texture = 0;
    if (!source || !source->context || !source->resource || !source->lease ||
        source->size != LIGHTNING_GDI_EXTERNAL_IMAGE_BYTES ||
        source->version != LIGHTNING_GDI_EXTERNAL_IMAGE_VERSION || !s->gdi_offload) {
        return false;
    }
    if (!ql_device_gpu_lookup_gdi(&s->policy, source->context, source->resource,
                                  source->width, source->height, source->stride,
                                  source->offset, &slot)) {
        return false;
    }
    image = s->gpu_dmabufs[slot];
    if (!image || qemu_dmabuf_get_modifier(image) != DRM_FORMAT_MOD_LINEAR) {
        return false;
    }
    egl_dmabuf_import_texture(image);
    *texture = qemu_dmabuf_get_texture(image);
    return *texture != 0;
}

static bool lightning_gdi_publish(void *opaque, const LightningGdiGpuImage *image,
                                  const LightningGdiFrame *frame, void *producer_fence,
                                  void **fences, size_t capacity, size_t *count,
                                  uint64_t presentation_serial)
{
    LightningState *s = opaque;
    bool success;

    lightning_display_native(s, image->width, image->height);
    if (!ql_device_post_active(&s->policy)) {
        qemu_console_resize(s->console, image->width, image->height);
    }
    if (presentation_serial && !qemu_console_gl_frame_begin(s->console, presentation_serial)) {
        return false;
    }
    success = qemu_console_gl_scanout_texture_retire(s->console, image->texture,
        image->y_0_top, image->width, image->height, producer_fence, fences, capacity, count);
    if (success) {
        ql_device_post_new_frame(&s->policy, QL_FRAME_OWNER_GDI, image->width, image->height);
        qemu_console_gl_update(s->console, frame->damage.x, frame->damage.y,
            frame->damage.width, frame->damage.height);
    }
    if (presentation_serial && !qemu_console_gl_frame_commit(s->console, presentation_serial, success)) {
        return false;
    }
    return success;
}

static bool lightning_gdi_presentation_supported(void *opaque)
{
    return qemu_console_gl_presentation_supported(((LightningState *)opaque)->console);
}

static bool lightning_gdi_consumer_paced(void *opaque)
{
    return qemu_console_gl_consumer_paced(((LightningState *)opaque)->console);
}

static void lightning_gdi_cancel_presentation(void *opaque)
{
    qemu_console_gl_frame_cancel(((LightningState *)opaque)->console);
}

static bool lightning_gdi_detach(void *opaque, void **fences, size_t capacity, size_t *count)
{
    LightningState *s = opaque;
    bool success = qemu_console_gl_scanout_disable_retire(s->console, fences, capacity, count);

    if (success && s->policy.post.frame_owner == QL_FRAME_OWNER_GDI) {
        s->policy.post.frame_owner = QL_FRAME_OWNER_NONE;
    }
    return success;
}

static void lightning_gdi_failure(void *opaque, const char *stage, uint32_t result,
                                  uint32_t pool_stage, uint32_t pool_gl_error)
{
    LightningState *s = opaque;
    LightningGdiGpuDiagnostics diagnostics = {0};
    uint64_t published = 0;
    uint32_t accepted = 0, completed = 0, flags = 0;

    lightning_gdi_runtime_diagnostics(s->gdi_runtime, &diagnostics, &published);
    lightning_gdi_runtime_read(s->gdi_runtime, LIGHTNING_GDI_REG_ACCEPTED_SEQUENCE, &accepted);
    lightning_gdi_runtime_read(s->gdi_runtime, LIGHTNING_GDI_REG_COMPLETED_SEQUENCE, &completed);
    lightning_gdi_runtime_read(s->gdi_runtime, LIGHTNING_GDI_REG_FLAGS, &flags);
    warn_report("Lightning GDI first failure stage=%s result=%u pool-stage=%u pool-gl=0x%x "
                "backend-gl=0x%x accepted=%u completed=%u flags=0x%x published=%" PRIu64,
                stage, result, pool_stage, pool_gl_error, diagnostics.gl_error,
                accepted, completed, flags, published);
}

static void lightning_gdi_interrupt(void *opaque, bool asserted, bool retrigger)
{
    LightningState *s = opaque;
    s->policy.irq.gdi_irq = asserted;
    lightning_update_irq(s, retrigger);
}

uint32_t lightning_gdi_refresh_millihz(LightningState *s)
{
    const QemuUIInfo *info = qemu_console_ui_info_supported(s->console) ?
        qemu_console_get_ui_info(s->console) : NULL;
    return info ? info->refresh_rate : 0;
}

void lightning_gdi_pump(void *opaque)
{
    LightningState *s = opaque;
    uint64_t next = lightning_gdi_runtime_pump(s->gdi_runtime,
        qemu_clock_get_ns(QEMU_CLOCK_REALTIME), lightning_gdi_refresh_millihz(s),
        memory_region_get_ram_ptr(&s->graphics_ram), memory_region_size(&s->graphics_ram));
    if (next) {
        timer_mod_ns(s->gdi_timer, next);
    }
}

void lightning_gdi_cancel(LightningState *s)
{
    if (s->gdi_runtime) {
        lightning_gdi_runtime_cancel(s->gdi_runtime);
        timer_mod_ns(s->gdi_timer, qemu_clock_get_ns(QEMU_CLOCK_REALTIME));
    }
}

void lightning_gdi_realize(LightningState *s, Error **errp)
{
    static const LightningGdiUiOps ops = {
        .supported = lightning_gdi_supported,
        .make_current = lightning_gdi_make_current,
        .sharing = lightning_gdi_sharing,
        .publish = lightning_gdi_publish,
        .detach = lightning_gdi_detach,
        .failure = lightning_gdi_failure,
        .interrupt = lightning_gdi_interrupt,
        .presentation_supported = lightning_gdi_presentation_supported,
        .consumer_paced = lightning_gdi_consumer_paced,
        .cancel_presentation = lightning_gdi_cancel_presentation,
    };
    s->gdi_runtime = lightning_gdi_runtime_new(&ops, s);
    if (!s->gdi_runtime) {
        error_setg(errp, "Lightning GDI runtime allocation failed");
        return;
    }
    lightning_gdi_runtime_set_external_lookup(s->gdi_runtime, lightning_gdi_external_lookup, s);
    lightning_gdi_runtime_set_mailbox(s->gdi_runtime, s->gdi_present_mailbox);
    s->gdi_timer = timer_new_ns(QEMU_CLOCK_REALTIME, lightning_gdi_pump, s);
}

static void lightning_get_gdi_metric(Object *obj, Visitor *v, const char *name,
                                     void *opaque, Error **errp)
{
    LightningGdiGpuDiagnostics diagnostics = {0};
    uint64_t published = 0, value = 0;

    lightning_gdi_runtime_diagnostics(LIGHTNING(obj)->gdi_runtime, &diagnostics, &published);
    switch (GPOINTER_TO_UINT(opaque)) {
    case 0: value = diagnostics.fill_batches; break;
    case 1: value = diagnostics.copy_batches; break;
    case 2: value = diagnostics.upload_batches; break;
    case 3: value = diagnostics.blend_batches; break;
    case 4: value = diagnostics.uploaded_bytes; break;
    case 5: value = diagnostics.readback_bytes; break;
    case 6: value = diagnostics.observed_fence; break;
    case 7: value = diagnostics.gl_error; break;
    case 8: value = published; break;
    case 9: value = diagnostics.publication_copied_pixels; break;
    case 10: value = diagnostics.publication_copied_bytes; break;
    case 11: value = diagnostics.publication_full_snapshots; break;
    case 12: value = diagnostics.publication_partial_snapshots; break;
    case 13: value = diagnostics.upload_staging_busy; break;
    case 14: value = diagnostics.rop3_batches; break;
    case 15: value = diagnostics.raster_batches; break;
    case 16: value = diagnostics.glyph_batches; break;
    case 17: value = diagnostics.gradient_batches; break;
    case 18: value = diagnostics.external_image_batches; break;
    case 19: case 20: case 21: case 22: {
        uint32_t observed = 0;
        uint32_t address = LIGHTNING_GDI_REG_CONSUMED_SEQUENCE +
            (GPOINTER_TO_UINT(opaque) - 19) * sizeof(uint32_t);
        lightning_gdi_runtime_read(LIGHTNING(obj)->gdi_runtime, address, &observed);
        value = observed;
        break;
    }
    case 23: value = diagnostics.surface_creates; break;
    case 24: value = diagnostics.surface_destroys; break;
    case 25: value = diagnostics.surface_live; break;
    case 26: value = diagnostics.surface_bytes; break;
    case 27: value = diagnostics.surface_batches; break;
    case 28: value = diagnostics.publication_damage_pixels; break;
    case 29: value = diagnostics.external_image_missing; break;
    }
    visit_type_uint64(v, name, &value, errp);
}

static char *lightning_get_gdi_renderer(Object *obj, Error **errp)
{
    LightningGdiGpuDiagnostics diagnostics = {0};
    uint64_t published = 0;
    lightning_gdi_runtime_diagnostics(LIGHTNING(obj)->gdi_runtime, &diagnostics, &published);
    return g_strdup(diagnostics.renderer);
}

static char *lightning_get_gdi_node(Object *obj, Error **errp)
{
    LightningGdiGpuDiagnostics diagnostics = {0};
    uint64_t published = 0;
    lightning_gdi_runtime_diagnostics(LIGHTNING(obj)->gdi_runtime, &diagnostics, &published);
    return g_strdup(diagnostics.render_node);
}

static void lightning_get_gdi_present_metric(Object *obj, Visitor *v, const char *name,
                                             void *opaque, Error **errp)
{
    LightningGdiPresentDiagnostics diagnostics = {0};
    uint64_t value = 0;

    lightning_gdi_runtime_present_diagnostics(LIGHTNING(obj)->gdi_runtime, &diagnostics);
    switch (GPOINTER_TO_UINT(opaque)) {
    case 0: value = diagnostics.replaceable; break;
    case 1: value = diagnostics.superseded; break;
    case 2: value = diagnostics.hold_expired; break;
    case 3: value = diagnostics.flush_requests; break;
    case 4: value = diagnostics.deferred_wakes; break;
    }
    visit_type_uint64(v, name, &value, errp);
}

void lightning_add_gdi_diagnostics(LightningState *s)
{
    static const char *const names[] = {
        "gdi-fill-batches", "gdi-copy-batches", "gdi-upload-batches", "gdi-blend-batches",
        "gdi-upload-bytes", "gdi-readback-bytes", "gdi-observed-fence", "gdi-gl-error",
        "gdi-published-frames", "gdi-publication-copied-pixels", "gdi-publication-copied-bytes",
        "gdi-publication-full-snapshots", "gdi-publication-partial-snapshots",
        "gdi-upload-staging-busy", "gdi-rop3-batches", "gdi-raster-batches", "gdi-glyph-batches",
        "gdi-gradient-batches", "gdi-external-image-batches",
        "gdi-consumed-sequence", "gdi-consumed-epoch", "gdi-consumed-mode-generation",
        "gdi-presentation-flags", "gdi-surface-creates", "gdi-surface-destroys",
        "gdi-surface-live", "gdi-surface-bytes", "gdi-surface-batches",
        "gdi-publication-damage-pixels", "gdi-external-image-missing",
    };
    static const char *const present_names[] = {
        "gdi-present-replaceable", "gdi-present-superseded", "gdi-present-hold-expired",
        "gdi-present-flushes", "gdi-present-deferred-wakes",
    };
    for (size_t i = 0; i < G_N_ELEMENTS(names); ++i) {
        object_property_add(OBJECT(s), names[i], "uint64", lightning_get_gdi_metric,
                            NULL, NULL, GUINT_TO_POINTER(i));
    }
    object_property_add_str(OBJECT(s), "gdi-renderer", lightning_get_gdi_renderer, NULL);
    object_property_add_str(OBJECT(s), "gdi-render-node", lightning_get_gdi_node, NULL);
    for (size_t i = 0; i < G_N_ELEMENTS(present_names); ++i) {
        object_property_add(OBJECT(s), present_names[i], "uint64",
                            lightning_get_gdi_present_metric, NULL, NULL, GUINT_TO_POINTER(i));
    }
}
#else
void lightning_gdi_cancel(LightningState *s) { (void)s; }
#endif
