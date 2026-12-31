/* Module: qemu_lightning.direct3d_umd.native_device_loss
 * Purpose: Read native Zink loss flags at the Windows DDI boundary.
 * Created: 2026-11-07
 * Architecture: Thin pinned-backend ABI adapter; no waits, submits or reset
 * callbacks run under runtime error propagation or native object teardown.
 */
#include "NativeContext.h"
#include "pipe/p_context.h"
#include "zink_context.h"
#include "zink_resource.h"
#include "zink_screen.h"

bool
lightning_device_removed(struct pipe_context *pipe, struct pipe_context *native)
{
    if (!pipe)
        return false;

    if (native) {
        struct zink_context *ctx = zink_context(native);
        struct zink_screen *screen = zink_screen(native->screen);

        return ctx->is_device_lost || screen->device_lost;
    }

    return pipe->get_device_reset_status &&
           pipe->get_device_reset_status(pipe) != PIPE_NO_RESET;
}

bool
lightning_shared_resource_dirty(struct pipe_context *native, struct pipe_resource *pres)
{
    if (!pres)
        return false;
    if (!native)
        return true;

    struct zink_context *ctx = zink_context(native);
    struct zink_screen *screen = zink_screen(native->screen);
    struct zink_resource *res = zink_resource(pres);

    if (!res->obj || !res->obj->image || !res->obj->bo)
        return true;
    if (res->unflushed_transient || (ctx->clears_enabled & res->fb_binds))
        return true;
    if (res->queue != VK_QUEUE_FAMILY_EXTERNAL)
        return true;

    return !zink_resource_usage_check_completion_fast(screen, res, ZINK_RESOURCE_ACCESS_RW);
}

bool
lightning_context_has_work(struct pipe_context *native)
{
    if (!native)
        return true;

    struct zink_context *ctx = zink_context(native);

    return !ctx->bs || ctx->bs->has_work || ctx->bs->has_reordered_work ||
           ctx->bs->has_unsync || ctx->clears_enabled != 0;
}
