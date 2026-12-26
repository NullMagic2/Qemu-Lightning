/*
Module: qemu_lightning.opengl.windows_runtime_lifecycle_shim
Purpose: Minimal plain-C Mesa struct-accessor glue delegating lifecycle state to Rust.
Created: 2026-12-25
Architecture: Zero C++. Only dereferences Mesa's private C structs (stw_dev, stw_tls_data,
stw_framebuffer); all admission atomics, generation counters, and hook storage live in Rust.
*/
#include "windows_runtime_lifecycle.hpp"
#include "windows_runtime_mesa.hpp"
#include "stw_device.h"
#include "stw_context.h"
#include "stw_winsys.h"
#include "stw_tls.h"
#include "stw_framebuffer.h"

extern BOOLEAN NTAPI RtlIsThreadWithinLoaderCallout(void);
extern GLenum APIENTRY _mesa_GetGraphicsResetStatusARB(void);

/* Pure-Rust state machine exports (lightning_opengl staticlib) */
extern int ql_rust_lifecycle_enter(void);
extern void ql_rust_lifecycle_leave(void);
extern DWORD ql_rust_lifecycle_begin_control(DWORD thread_id);
extern void ql_rust_lifecycle_end_control(int bump_generation);
extern int ql_rust_lifecycle_allow_tls(DWORD thread_id);
extern DWORD ql_rust_lifecycle_register_hook(DWORD thread_id, void *ptr);
extern int ql_rust_lifecycle_unregister_hook(void *ptr);
extern void *ql_rust_lifecycle_pop_hook(void);
extern DWORD ql_rust_lifecycle_hook_count(void);
extern DWORD ql_rust_lifecycle_generation(void);
extern DWORD ql_rust_lifecycle_validate_status_header(const struct QemuLightningOpenGLStatus *output);

static const struct stw_winsys *ql_registered_winsys = NULL;
static WGLCALLBACKS ql_saved_callbacks;

static int ql_outside_loader_callout(void) {
    if (RtlIsThreadWithinLoaderCallout()) {
        SetLastError(ERROR_LOCK_VIOLATION);
        return 0;
    }
    return 1;
}

static int ql_has_contexts(void) {
    int present;
    if (!stw_dev) return 0;
    stw_lock_contexts(stw_dev);
    present = handle_table_get_first_handle(stw_dev->ctx_table) != 0;
    stw_unlock_contexts(stw_dev);
    return present;
}

static void ql_retire_hooks(void) {
    struct stw_tls_data *data;
    while ((data = (struct stw_tls_data *)ql_rust_lifecycle_pop_hook()) != NULL) {
        if (data->hCallWndProcHook) {
            UnhookWindowsHookEx(data->hCallWndProcHook);
            data->hCallWndProcHook = NULL;
        }
        ql_mesa_tls_data_destroy(data);
    }
}

static DWORD ql_control(int recreate) {
    DWORD rc, result = ERROR_SUCCESS;
    if (!ql_outside_loader_callout()) return ERROR_LOCK_VIOLATION;
    rc = ql_rust_lifecycle_begin_control(GetCurrentThreadId());
    if (rc != ERROR_SUCCESS) return rc;
    if (ql_has_contexts()) {
        ql_rust_lifecycle_end_control(0);
        return ERROR_BUSY;
    }
    if (stw_dev) {
        ql_saved_callbacks = stw_dev->callbacks;
        stw_cleanup_thread();
        stw_cleanup();
    }
    ql_retire_hooks();
    if (recreate) {
        if (!ql_registered_winsys || !stw_init(ql_registered_winsys) || !stw_init_thread()) {
            if (stw_dev) { stw_cleanup_thread(); stw_cleanup(); }
            ql_retire_hooks();
            result = ERROR_NOT_ENOUGH_MEMORY;
        } else {
            stw_dev->callbacks = ql_saved_callbacks;
        }
    }
    ql_rust_lifecycle_end_control(recreate && result == ERROR_SUCCESS);
    return result;
}

void ql_windows_runtime_register_winsys(const struct stw_winsys *winsys) {
    ql_registered_winsys = winsys;
}

DWORD WINAPI QemuLightningOpenGLGetStatus(struct QemuLightningOpenGLStatus *output) {
    struct QemuLightningOpenGLStatus res = {0};
    DWORD rc = ql_rust_lifecycle_validate_status_header(output);
    if (rc != ERROR_SUCCESS) return rc;
    if (!ql_outside_loader_callout()) return ERROR_LOCK_VIOLATION;
    if (!ql_rust_lifecycle_enter()) return ERROR_BUSY;
    res.size = sizeof(res);
    res.abi = QL_OPENGL_RUNTIME_ABI;
    res.generation = ql_rust_lifecycle_generation();
    res.tracked_thread_hooks = ql_rust_lifecycle_hook_count();
    if (stw_dev) {
        res.flags |= QL_OPENGL_RUNTIME_INITIALIZED;
        if (stw_dev->screen) res.flags |= QL_OPENGL_RUNTIME_SCREEN;
        if (ql_has_contexts()) res.flags |= QL_OPENGL_RUNTIME_CONTEXTS;
        if (stw_current_context()) {
            res.flags |= QL_OPENGL_RUNTIME_RESET_STATUS_VALID;
            res.graphics_reset_status = _mesa_GetGraphicsResetStatusARB();
        }
    }
    *output = res;
    ql_rust_lifecycle_leave();
    return ERROR_SUCCESS;
}

DWORD WINAPI QemuLightningOpenGLShutdown(void) { return ql_control(0); }
DWORD WINAPI QemuLightningOpenGLRecreate(void) { return ql_control(1); }

bool stw_init_screen(HDC dc) {
    bool ok;
    if (!ql_rust_lifecycle_enter()) return false;
    ok = ql_outside_loader_callout() && ql_mesa_init_screen(dc);
    ql_rust_lifecycle_leave();
    return ok;
}

struct stw_context *stw_create_context_attribs(HDC dc, INT layer, struct stw_context *shared,
    struct pipe_frontend_screen *screen, int major, int minor, int flags, int profile,
    const struct stw_pixelformat_info *format, int reset) {
    struct stw_context *ctx = NULL;
    if (!ql_rust_lifecycle_enter()) return NULL;
    if (ql_outside_loader_callout()) {
        ctx = ql_mesa_create_context_attribs(dc, layer, shared, screen, major, minor, flags, profile, format, reset);
    }
    ql_rust_lifecycle_leave();
    return ctx;
}

BOOL APIENTRY DrvDeleteContext(DHGLRC context) {
    BOOL ok = FALSE;
    if (!ql_rust_lifecycle_enter()) return FALSE;
    if (ql_outside_loader_callout()) ok = ql_mesa_delete_context(context);
    ql_rust_lifecycle_leave();
    return ok;
}

BOOL APIENTRY DrvSwapBuffers(HDC dc) {
    struct stw_framebuffer *fb;
    int win_surface;
    HWND hwnd;
    BOOL ok = FALSE;
    if (!ql_rust_lifecycle_enter()) return FALSE;
    if (!ql_outside_loader_callout() || !stw_dev || !dc) { ql_rust_lifecycle_leave(); return FALSE; }
    fb = stw_framebuffer_from_hdc(dc);
    if (!fb) { SetLastError(ERROR_INVALID_HANDLE); ql_rust_lifecycle_leave(); return FALSE; }
    win_surface = fb->owner == STW_FRAMEBUFFER_WGL_WINDOW;
    hwnd = fb->hWnd;
    stw_framebuffer_unlock(fb);
    if (win_surface && (!hwnd || !IsWindow(hwnd) || WindowFromDC(dc) != hwnd)) {
        SetLastError(ERROR_INVALID_WINDOW_HANDLE);
        ql_rust_lifecycle_leave();
        return FALSE;
    }
    ok = ql_mesa_swap_buffers(dc);
    if (win_surface && (!IsWindow(hwnd) || WindowFromDC(dc) != hwnd)) {
        SetLastError(ERROR_INVALID_WINDOW_HANDLE);
        ok = FALSE;
    }
    ql_rust_lifecycle_leave();
    return ok;
}

struct stw_tls_data *ql_windows_tls_data_create(DWORD thread) {
    DWORD tid = GetCurrentThreadId();
    struct stw_tls_data *data;
    if (!ql_rust_lifecycle_allow_tls(tid)) return NULL;
    data = ql_mesa_tls_data_create(thread);
    if (!data) return NULL;
    if (ql_rust_lifecycle_register_hook(tid, data) != ERROR_SUCCESS) {
        ql_mesa_tls_data_destroy(data);
        return NULL;
    }
    return data;
}

void ql_windows_tls_data_destroy(struct stw_tls_data *data) {
    if (ql_rust_lifecycle_unregister_hook(data)) ql_mesa_tls_data_destroy(data);
}
