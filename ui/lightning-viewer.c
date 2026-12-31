/*
 * Module: lightning.qemu.viewer_export
 * Purpose: Thin QEMU display backend exporting DMA-BUF/SHM scanouts, cursors, input, and DnD
 *          over a UNIX socket to the out-of-process Rust HexTk Wayland viewer.
 * Created: 2026-12-24
 * Architecture: Zero GTK/GDK/Wayland inside qemu-system-x86_64; killing or restarting the
 *               viewer reconnects live to the running guest with zero interruption.
 * SPDX-License-Identifier: GPL-2.0-or-later
 */

#include "qemu/osdep.h"
#include <fcntl.h>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/un.h>
#include "qapi/error.h"
#include "qemu/error-report.h"
#include "qemu/main-loop.h"
#include "qemu/module.h"
#include "ui/console.h"
#include "ui/dmabuf.h"
#include "ui/input.h"
#include "hw/lightning/lightning-viewer.h"

#define DRM_FORMAT_XRGB8888 0x34325258u
#define DRM_FORMAT_ARGB8888 0x34325241u

typedef struct LightningViewerState {
    DisplayChangeListener dcl;
    QemuConsole *con;
    char *socket_path;
    int listen_fd;
    int client_fd;

    /* Cached live scanout state for instant viewer reconnect replay */
    QemuDmaBuf *current_dmabuf;
    bool dmabuf_sent;
    DisplaySurface *current_surface;
    bool announced_text;
    bool shm_sent;
    int shm_fd;
    void *shm_map;
    uint32_t shm_width;
    uint32_t shm_height;
    uint32_t shm_stride;
    size_t shm_size;
    size_t shm_alloc_size;

    /* Cached cursor state */
    QemuDmaBuf *cursor_dmabuf;
    int cursor_shm_fd;
    void *cursor_shm_map;
    size_t cursor_shm_size;
    uint32_t cursor_w;
    uint32_t cursor_h;
    uint32_t cursor_hot_x;
    uint32_t cursor_hot_y;
    int32_t cursor_x;
    int32_t cursor_y;
    bool cursor_visible;

    /* Frame receipt tracking */
    uint64_t next_serial;
    uint64_t pending_serial;
    bool has_pending_serial;

    /* Out-of-process DnD state reported by the viewer */
    bool drag_armed;
    uint32_t drop_x;
    uint32_t drop_y;
    GPtrArray *pending_drops;

    /* Non-blocking incoming frame assembly */
    uint8_t rx_hdr[sizeof(QlViewerHeader)];
    size_t rx_hdr_len;
    uint8_t *rx_body;
    size_t rx_body_len;
    size_t rx_body_cap;
    QlViewerHeader rx_current;
    bool rx_reading_body;
} LightningViewerState;

static LightningViewerState *viewer_state;

static void viewer_disconnect_client(LightningViewerState *s);

static bool viewer_send_msg(LightningViewerState *s, uint16_t msg_type,
                            const void *payload, uint32_t payload_len,
                            const int *fds, uint32_t fd_count)
{
    QlViewerHeader hdr;
    struct iovec iov[2];
    struct msghdr msg;
    char cmsg_buf[CMSG_SPACE(sizeof(int) * QL_VIEWER_MAX_FDS)];
    size_t iov_cnt = 1;

    if (s->client_fd < 0) {
        return false;
    }
    if (payload_len > QL_VIEWER_MAX_PAYLOAD || fd_count > QL_VIEWER_MAX_FDS) {
        return false;
    }

    hdr.magic = QL_VIEWER_MAGIC;
    hdr.version = QL_VIEWER_VERSION;
    hdr.msg_type = msg_type;
    hdr.payload_len = payload_len;
    hdr.fd_count = fd_count;

    iov[0].iov_base = &hdr;
    iov[0].iov_len = sizeof(hdr);
    if (payload && payload_len > 0) {
        iov[1].iov_base = (void *)payload;
        iov[1].iov_len = payload_len;
        iov_cnt = 2;
    }

    memset(&msg, 0, sizeof(msg));
    msg.msg_iov = iov;
    msg.msg_iovlen = iov_cnt;

    if (fds && fd_count > 0) {
        struct cmsghdr *cmsg;
        memset(cmsg_buf, 0, sizeof(cmsg_buf));
        msg.msg_control = cmsg_buf;
        msg.msg_controllen = CMSG_SPACE(sizeof(int) * fd_count);
        cmsg = CMSG_FIRSTHDR(&msg);
        cmsg->cmsg_level = SOL_SOCKET;
        cmsg->cmsg_type = SCM_RIGHTS;
        cmsg->cmsg_len = CMSG_LEN(sizeof(int) * fd_count);
        memcpy(CMSG_DATA(cmsg), fds, sizeof(int) * fd_count);
    }

    ssize_t rc;
    do {
        rc = sendmsg(s->client_fd, &msg, MSG_NOSIGNAL);
    } while (rc < 0 && errno == EINTR);

    if (rc < 0 || (size_t)rc < sizeof(hdr) + payload_len) {
        if (rc < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) {
            return false;
        }
        viewer_disconnect_client(s);
        return false;
    }
    return true;
}

static bool viewer_send_dmabuf(LightningViewerState *s, QemuDmaBuf *dmabuf)
{
    QlViewerScanoutDmabuf p;
    int nfds = 0;
    int noff = 0;
    int nstr = 0;
    const int *fds;
    const uint32_t *offsets;
    const uint32_t *strides;
    uint32_t planes;

    if (!dmabuf || s->client_fd < 0) {
        return false;
    }
    fds = qemu_dmabuf_get_fds(dmabuf, &nfds);
    offsets = qemu_dmabuf_get_offsets(dmabuf, &noff);
    strides = qemu_dmabuf_get_strides(dmabuf, &nstr);
    planes = qemu_dmabuf_get_num_planes(dmabuf);
    if (planes == 0 || planes > QL_VIEWER_MAX_PLANES ||
        (int)planes > nfds || (int)planes > noff || (int)planes > nstr) {
        return false;
    }

    memset(&p, 0, sizeof(p));
    p.width = qemu_dmabuf_get_width(dmabuf);
    p.height = qemu_dmabuf_get_height(dmabuf);
    p.backing_width = qemu_dmabuf_get_backing_width(dmabuf);
    p.backing_height = qemu_dmabuf_get_backing_height(dmabuf);
    p.x = qemu_dmabuf_get_x(dmabuf);
    p.y = qemu_dmabuf_get_y(dmabuf);
    p.fourcc = qemu_dmabuf_get_fourcc(dmabuf);
    p.num_planes = planes;
    p.modifier = qemu_dmabuf_get_modifier(dmabuf);
    p.y0_top = qemu_dmabuf_get_y0_top(dmabuf) ? 1u : 0u;
    for (uint32_t i = 0; i < planes; i++) {
        p.offsets[i] = offsets[i];
        p.strides[i] = strides[i];
    }
    return viewer_send_msg(s, QL_VIEWER_MSG_SCANOUT_DMABUF, &p, sizeof(p), fds, planes);
}

static void viewer_release_shm(LightningViewerState *s)
{
    if (s->shm_map) {
        munmap(s->shm_map, s->shm_alloc_size);
        s->shm_map = NULL;
    }
    if (s->shm_fd >= 0) {
        close(s->shm_fd);
        s->shm_fd = -1;
    }
    s->shm_size = 0;
    s->shm_alloc_size = 0;
    s->shm_sent = false;
}

static bool viewer_sync_shm_rect(LightningViewerState *s, DisplaySurface *ds,
                                 int x, int y, int rw, int rh, bool full)
{
    uint32_t w, h, src_stride, dst_stride;
    size_t size, alloc_size, align;
    long ps;

    if (!ds || s->client_fd < 0) {
        return false;
    }
    w = surface_width(ds);
    h = surface_height(ds);
    src_stride = surface_stride(ds);
    if (w == 0 || h == 0 || src_stride == 0) {
        return false;
    }
    /* 256-byte pitch + >=64 KiB backing alignment match AMD/Intel linear DMA-BUF import. */
    dst_stride = (src_stride + 255u) & ~255u;
    size = (size_t)dst_stride * (size_t)h;
    ps = sysconf(_SC_PAGESIZE);
    align = ps > 0 ? (size_t)ps : 4096u;
    if (align < 65536u) {
        align = 65536u;
    }
    alloc_size = (size + align - 1u) & ~(align - 1u);

    if (s->shm_fd < 0 || !s->shm_map || s->shm_alloc_size != alloc_size) {
        viewer_release_shm(s);
#ifdef MFD_ALLOW_SEALING
        s->shm_fd = memfd_create("ql-viewer-shm", MFD_CLOEXEC | MFD_ALLOW_SEALING);
        if (s->shm_fd < 0)
#endif
        {
            s->shm_fd = memfd_create("ql-viewer-shm", MFD_CLOEXEC);
        }
        if (s->shm_fd < 0 || ftruncate(s->shm_fd, (off_t)alloc_size) != 0) {
            viewer_release_shm(s);
            return false;
        }
#if defined(F_ADD_SEALS) && defined(F_SEAL_SHRINK)
        /* F_SEAL_SHRINK allows Linux /dev/udmabuf zero-copy GPU import. */
        (void)fcntl(s->shm_fd, F_ADD_SEALS, F_SEAL_SHRINK);
#endif
        s->shm_map = mmap(NULL, alloc_size, PROT_WRITE, MAP_SHARED, s->shm_fd, 0);
        if (s->shm_map == MAP_FAILED) {
            s->shm_map = NULL;
            viewer_release_shm(s);
            return false;
        }
        s->shm_alloc_size = alloc_size;
        full = true;
    }
    if (s->shm_width != w || s->shm_height != h || s->shm_stride != dst_stride) {
        full = true;
    }

    const uint8_t *src = (const uint8_t *)surface_data(ds);
    uint8_t *dst = (uint8_t *)s->shm_map;
    if (full) {
        if (src_stride == dst_stride) {
            memcpy(dst, src, size);
        } else {
            for (uint32_t row = 0; row < h; row++) {
                memcpy(dst + (size_t)row * dst_stride,
                       src + (size_t)row * src_stride, src_stride);
            }
        }
    } else {
        int x0 = MAX(x, 0);
        int y0 = MAX(y, 0);
        int x1 = MIN(x + rw, (int)w);
        int y1 = MIN(y + rh, (int)h);
        if (x1 <= x0 || y1 <= y0) {
            return false;
        }
        uint32_t cx = (uint32_t)x0;
        uint32_t cy = (uint32_t)y0;
        uint32_t cw = (uint32_t)(x1 - x0);
        uint32_t ch = (uint32_t)(y1 - y0);
        if (cx == 0 && cw == w && src_stride == dst_stride) {
            size_t off = (size_t)cy * (size_t)dst_stride;
            memcpy(dst + off, src + off, (size_t)ch * (size_t)dst_stride);
        } else {
            size_t bpp = surface_bytes_per_pixel(ds);
            size_t row_bytes;
            size_t x_off;
            if (bpp == 0) {
                bpp = 4u;
            }
            x_off = (size_t)cx * bpp;
            row_bytes = (size_t)cw * bpp;
            for (uint32_t row = cy; row < cy + ch; row++) {
                memcpy(dst + (size_t)row * dst_stride + x_off,
                       src + (size_t)row * src_stride + x_off, row_bytes);
            }
        }
    }

    s->shm_size = size;
    s->shm_width = w;
    s->shm_height = h;
    s->shm_stride = dst_stride;
    return true;
}

static bool viewer_sync_shm_surface(LightningViewerState *s, DisplaySurface *ds)
{
    return viewer_sync_shm_rect(s, ds, 0, 0, 0, 0, true);
}

static bool viewer_send_shm(LightningViewerState *s)
{
    QlViewerScanoutShm p;

    if (s->client_fd < 0 || s->shm_fd < 0 || s->shm_size == 0) {
        return false;
    }
    p.width = s->shm_width;
    p.height = s->shm_height;
    p.stride = s->shm_stride;
    p.format = DRM_FORMAT_XRGB8888;
    p.size = (uint64_t)s->shm_size;
    return viewer_send_msg(s, QL_VIEWER_MSG_SCANOUT_SHM, &p, sizeof(p), &s->shm_fd, 1);
}

static void viewer_send_cursor_pos(LightningViewerState *s)
{
    QlViewerCursorPos p;

    memset(&p, 0, sizeof(p));
    p.x = s->cursor_x;
    p.y = s->cursor_y;
    p.visible = s->cursor_visible ? 1u : 0u;
    viewer_send_msg(s, QL_VIEWER_MSG_CURSOR_POS, &p, sizeof(p), NULL, 0);
}

static bool viewer_send_mode(LightningViewerState *s, bool replay)
{
    QlViewerHello hello;
    bool text = !s->current_dmabuf && s->current_surface &&
                (s->current_surface->flags & QEMU_VGA_TEXT_FLAG);

    if (!replay && text == s->announced_text) {
        return true;
    }
    memset(&hello, 0, sizeof(hello));
    if (s->current_dmabuf) {
        hello.width = qemu_dmabuf_get_width(s->current_dmabuf);
        hello.height = qemu_dmabuf_get_height(s->current_dmabuf);
    } else if (s->current_surface) {
        hello.width = surface_width(s->current_surface);
        hello.height = surface_height(s->current_surface);
    } else if (s->shm_width > 0 && s->shm_height > 0) {
        hello.width = s->shm_width;
        hello.height = s->shm_height;
    }
    hello.console_count = 1;
    hello.flags = QL_VIEWER_HELLO_GL | QL_VIEWER_HELLO_DMABUF |
                  QL_VIEWER_HELLO_MODE_KNOWN |
                  (text ? QL_VIEWER_HELLO_VGA_TEXT : 0);
    if (!viewer_send_msg(s, QL_VIEWER_MSG_HELLO, &hello, sizeof(hello), NULL, 0)) {
        return false;
    }
    s->announced_text = text;
    return true;
}

static void viewer_replay_snapshot(LightningViewerState *s)
{
    QlViewerFrameUpdate upd;

    if (!viewer_send_mode(s, true)) {
        return;
    }
    if (s->current_dmabuf) {
        s->dmabuf_sent = viewer_send_dmabuf(s, s->current_dmabuf);
    } else if (s->current_surface && viewer_sync_shm_surface(s, s->current_surface)) {
        s->shm_sent = viewer_send_shm(s);
    }

    if (s->cursor_visible && s->cursor_dmabuf) {
        int nfds = 0, nstr = 0;
        const int *fds = qemu_dmabuf_get_fds(s->cursor_dmabuf, &nfds);
        const uint32_t *strides = qemu_dmabuf_get_strides(s->cursor_dmabuf, &nstr);
        if (nfds >= 1 && nstr >= 1) {
            QlViewerCursorImage cur;
            memset(&cur, 0, sizeof(cur));
            cur.width = qemu_dmabuf_get_width(s->cursor_dmabuf);
            cur.height = qemu_dmabuf_get_height(s->cursor_dmabuf);
            cur.hot_x = s->cursor_hot_x;
            cur.hot_y = s->cursor_hot_y;
            cur.stride = strides[0];
            cur.format = qemu_dmabuf_get_fourcc(s->cursor_dmabuf);
            cur.is_dmabuf = 1;
            cur.visible = 1;
            cur.modifier = qemu_dmabuf_get_modifier(s->cursor_dmabuf);
            viewer_send_msg(s, QL_VIEWER_MSG_CURSOR_IMAGE, &cur, sizeof(cur),
                            fds, 1);
        }
    } else if (s->cursor_visible && s->cursor_shm_fd >= 0 && s->cursor_w > 0 && s->cursor_h > 0) {
        QlViewerCursorImage cur;
        memset(&cur, 0, sizeof(cur));
        cur.width = s->cursor_w;
        cur.height = s->cursor_h;
        cur.hot_x = s->cursor_hot_x;
        cur.hot_y = s->cursor_hot_y;
        cur.stride = s->cursor_w * 4u;
        cur.format = DRM_FORMAT_ARGB8888;
        cur.is_dmabuf = 0;
        cur.visible = 1;
        viewer_send_msg(s, QL_VIEWER_MSG_CURSOR_IMAGE, &cur, sizeof(cur),
                        &s->cursor_shm_fd, 1);
    }
    viewer_send_cursor_pos(s);

    memset(&upd, 0, sizeof(upd));
    upd.serial = ++s->next_serial;
    upd.w = s->current_dmabuf ? qemu_dmabuf_get_width(s->current_dmabuf) : s->shm_width;
    upd.h = s->current_dmabuf ? qemu_dmabuf_get_height(s->current_dmabuf) : s->shm_height;
    viewer_send_msg(s, QL_VIEWER_MSG_FRAME_UPDATE, &upd, sizeof(upd), NULL, 0);
}

static void viewer_handle_message(LightningViewerState *s, const QlViewerHeader *hdr,
                                  const uint8_t *body)
{
    switch (hdr->msg_type) {
    case QL_VIEWER_MSG_FRAME_DONE:
        if (hdr->payload_len == sizeof(QlViewerFrameDone)) {
            QlViewerFrameDone done;
            memcpy(&done, body, sizeof(done));
            if (s->has_pending_serial && done.serial == s->pending_serial) {
                s->has_pending_serial = false;
                qemu_console_gl_frame_consumed(&s->dcl, done.serial, done.ok != 0);
            }
        }
        break;
    case QL_VIEWER_MSG_KEY_EVENT:
        if (hdr->payload_len == sizeof(QlViewerKeyEvent)) {
            QlViewerKeyEvent ev;
            memcpy(&ev, body, sizeof(ev));
            qemu_input_event_send_key_linux(s->con, ev.linux_keycode, ev.down != 0);
        }
        break;
    case QL_VIEWER_MSG_POINTER_ABS:
        if (hdr->payload_len == sizeof(QlViewerPointerAbs)) {
            QlViewerPointerAbs ev;
            memcpy(&ev, body, sizeof(ev));
            qemu_input_queue_abs(s->con, INPUT_AXIS_X, (int)ev.x,
                                 INPUT_EVENT_ABS_MIN, INPUT_EVENT_ABS_MAX);
            qemu_input_queue_abs(s->con, INPUT_AXIS_Y, (int)ev.y,
                                 INPUT_EVENT_ABS_MIN, INPUT_EVENT_ABS_MAX);
            qemu_input_event_sync();
        }
        break;
    case QL_VIEWER_MSG_POINTER_REL:
        if (hdr->payload_len == sizeof(QlViewerPointerRel)) {
            QlViewerPointerRel ev;
            memcpy(&ev, body, sizeof(ev));
            qemu_input_queue_rel(s->con, INPUT_AXIS_X, ev.dx);
            qemu_input_queue_rel(s->con, INPUT_AXIS_Y, ev.dy);
            qemu_input_event_sync();
        }
        break;
    case QL_VIEWER_MSG_POINTER_BTN:
        if (hdr->payload_len == sizeof(QlViewerPointerBtn)) {
            QlViewerPointerBtn ev;
            InputButton btn = INPUT_BUTTON_LEFT;
            memcpy(&ev, body, sizeof(ev));
            switch (ev.button) {
            case 0: btn = INPUT_BUTTON_LEFT; break;
            case 1: btn = INPUT_BUTTON_MIDDLE; break;
            case 2: btn = INPUT_BUTTON_RIGHT; break;
            case 3: btn = INPUT_BUTTON_SIDE; break;
            case 4: btn = INPUT_BUTTON_EXTRA; break;
            default: return;
            }
            qemu_input_queue_btn(s->con, btn, ev.down != 0);
            qemu_input_event_sync();
        }
        break;
    case QL_VIEWER_MSG_POINTER_WHEEL:
        if (hdr->payload_len == sizeof(QlViewerPointerWheel)) {
            QlViewerPointerWheel ev;
            InputButton btn;
            int steps;
            memcpy(&ev, body, sizeof(ev));
            if (ev.delta == 0) {
                break;
            }
            if (ev.axis == 0) {
                btn = ev.delta > 0 ? INPUT_BUTTON_WHEEL_DOWN : INPUT_BUTTON_WHEEL_UP;
            } else {
                btn = ev.delta > 0 ? INPUT_BUTTON_WHEEL_RIGHT : INPUT_BUTTON_WHEEL_LEFT;
            }
            steps = ev.delta > 0 ? ev.delta : -ev.delta;
            if (steps > 64) {
                steps = 64;
            }
            for (int i = 0; i < steps; i++) {
                qemu_input_queue_btn(s->con, btn, true);
                qemu_input_event_sync();
                qemu_input_queue_btn(s->con, btn, false);
                qemu_input_event_sync();
            }
        }
        break;
    case QL_VIEWER_MSG_RESIZE_HINT:
        if (hdr->payload_len == sizeof(QlViewerResizeHint)) {
            QlViewerResizeHint hint;
            QemuUIInfo info;
            memcpy(&hint, body, sizeof(hint));
            if (hint.width > 0 && hint.height > 0 && qemu_console_ui_info_supported(s->con)) {
                memset(&info, 0, sizeof(info));
                info.width = hint.width;
                info.height = hint.height;
                info.refresh_rate = hint.refresh_mhz;
                qemu_console_set_ui_info(s->con, &info, false);
            }
        }
        break;
    case QL_VIEWER_MSG_DRAG_STATE:
        if (hdr->payload_len >= sizeof(QlViewerDragStateHeader)) {
            QlViewerDragStateHeader dh;
            memcpy(&dh, body, sizeof(dh));
            s->drag_armed = dh.armed != 0;
            if (dh.path_bytes > 0 &&
                sizeof(dh) + dh.path_bytes == hdr->payload_len) {
                const char *cur = (const char *)(body + sizeof(dh));
                const char *end = cur + dh.path_bytes;
                g_ptr_array_set_size(s->pending_drops, 0);
                s->drop_x = dh.drop_x;
                s->drop_y = dh.drop_y;
                while (cur < end) {
                    const char *nul = memchr(cur, 0, (size_t)(end - cur));
                    if (!nul) {
                        break;
                    }
                    if (nul > cur && *cur == '/') {
                        g_ptr_array_add(s->pending_drops, g_strndup(cur, (gsize)(nul - cur)));
                    }
                    cur = nul + 1;
                }
            }
        }
        break;
    default:
        break;
    }
}

static void viewer_client_read(void *opaque)
{
    LightningViewerState *s = opaque;

    for (;;) {
        if (!s->rx_reading_body) {
            ssize_t n = recv(s->client_fd, s->rx_hdr + s->rx_hdr_len,
                             sizeof(s->rx_hdr) - s->rx_hdr_len, MSG_DONTWAIT);
            if (n < 0) {
                if (errno == EINTR) {
                    continue;
                }
                if (errno == EAGAIN || errno == EWOULDBLOCK) {
                    return;
                }
                viewer_disconnect_client(s);
                return;
            }
            if (n == 0) {
                viewer_disconnect_client(s);
                return;
            }
            s->rx_hdr_len += (size_t)n;
            if (s->rx_hdr_len < sizeof(s->rx_hdr)) {
                return;
            }
            memcpy(&s->rx_current, s->rx_hdr, sizeof(s->rx_current));
            s->rx_hdr_len = 0;
            if (s->rx_current.magic != QL_VIEWER_MAGIC ||
                s->rx_current.version != QL_VIEWER_VERSION ||
                s->rx_current.payload_len > QL_VIEWER_MAX_PAYLOAD) {
                viewer_disconnect_client(s);
                return;
            }
            if (s->rx_current.payload_len == 0) {
                viewer_handle_message(s, &s->rx_current, NULL);
                continue;
            }
            if (s->rx_current.payload_len > s->rx_body_cap) {
                s->rx_body = g_realloc(s->rx_body, s->rx_current.payload_len);
                s->rx_body_cap = s->rx_current.payload_len;
            }
            s->rx_body_len = 0;
            s->rx_reading_body = true;
        } else {
            ssize_t n = recv(s->client_fd, s->rx_body + s->rx_body_len,
                             s->rx_current.payload_len - s->rx_body_len, MSG_DONTWAIT);
            if (n < 0) {
                if (errno == EINTR) {
                    continue;
                }
                if (errno == EAGAIN || errno == EWOULDBLOCK) {
                    return;
                }
                viewer_disconnect_client(s);
                return;
            }
            if (n == 0) {
                viewer_disconnect_client(s);
                return;
            }
            s->rx_body_len += (size_t)n;
            if (s->rx_body_len < s->rx_current.payload_len) {
                return;
            }
            s->rx_reading_body = false;
            viewer_handle_message(s, &s->rx_current, s->rx_body);
        }
    }
}

static void viewer_disconnect_client(LightningViewerState *s)
{
    if (s->client_fd >= 0) {
        qemu_set_fd_handler(s->client_fd, NULL, NULL, NULL);
        close(s->client_fd);
        s->client_fd = -1;
    }
    s->rx_hdr_len = 0;
    s->rx_body_len = 0;
    s->rx_reading_body = false;
    s->drag_armed = false;
    s->dmabuf_sent = false;
    s->shm_sent = false;
    /* Never leave guest frame pacing stalled while no viewer is attached. */
    if (s->has_pending_serial) {
        uint64_t serial = s->pending_serial;
        s->has_pending_serial = false;
        qemu_console_gl_frame_consumed(&s->dcl, serial, true);
    }
}

static void viewer_accept_client(void *opaque)
{
    LightningViewerState *s = opaque;
    int fd = accept4(s->listen_fd, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);

    if (fd < 0) {
        return;
    }
    viewer_disconnect_client(s);
    s->client_fd = fd;
    qemu_set_fd_handler(s->client_fd, viewer_client_read, NULL, s);
    viewer_replay_snapshot(s);
}

static LightningFileDrag *viewer_file_drag_poll(strList *offer)
{
    LightningViewerState *s = viewer_state;
    LightningFileDrag *reply = g_new0(LightningFileDrag, 1);

    if (!s) {
        return reply;
    }
    if (offer && s->client_fd >= 0) {
        g_autoptr(GByteArray) buf = g_byte_array_new();
        for (const strList *it = offer; it; it = it->next) {
            if (it->value && *it->value == '/') {
                g_byte_array_append(buf, (const guint8 *)it->value,
                                    (guint)(strlen(it->value) + 1));
            }
        }
        if (buf->len > 0) {
            viewer_send_msg(s, QL_VIEWER_MSG_DRAG_OFFER, buf->data, buf->len, NULL, 0);
        }
    }
    reply->armed = s->drag_armed;
    reply->x = s->drop_x;
    reply->y = s->drop_y;
    strList **tail = &reply->paths;
    for (guint i = 0; i < s->pending_drops->len; i++) {
        QAPI_LIST_APPEND(tail, g_strdup(g_ptr_array_index(s->pending_drops, i)));
    }
    g_ptr_array_set_size(s->pending_drops, 0);
    return reply;
}

static void lv_refresh(DisplayChangeListener *dcl)
{
    qemu_console_hw_update(dcl->con);
}

static void lv_gfx_update(DisplayChangeListener *dcl, int x, int y, int w, int h)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);
    QlViewerFrameUpdate upd;
    int prev_fd;
    uint32_t prev_w, prev_h, prev_stride;

    if (s->current_dmabuf || !s->current_surface || s->client_fd < 0) {
        return;
    }
    if (!viewer_send_mode(s, false)) {
        return;
    }
    prev_fd = s->shm_fd;
    prev_w = s->shm_width;
    prev_h = s->shm_height;
    prev_stride = s->shm_stride;
    if (!viewer_sync_shm_rect(s, s->current_surface, x, y, w, h, false)) {
        return;
    }
    if (!s->shm_sent || s->shm_fd != prev_fd || s->shm_width != prev_w ||
        s->shm_height != prev_h || s->shm_stride != prev_stride) {
        s->shm_sent = viewer_send_shm(s);
    }
    memset(&upd, 0, sizeof(upd));
    upd.serial = ++s->next_serial;
    upd.x = (uint32_t)MAX(x, 0);
    upd.y = (uint32_t)MAX(y, 0);
    upd.w = (uint32_t)MAX(w, 0);
    upd.h = (uint32_t)MAX(h, 0);
    viewer_send_msg(s, QL_VIEWER_MSG_FRAME_UPDATE, &upd, sizeof(upd), NULL, 0);
}

static void lv_gfx_switch(DisplayChangeListener *dcl, DisplaySurface *ds)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    s->current_surface = ds;
    if (!s->current_dmabuf && ds) {
        viewer_send_mode(s, false);
        if (viewer_sync_shm_surface(s, ds)) {
            s->shm_sent = viewer_send_shm(s);
        }
    }
}

static void lv_mouse_set(DisplayChangeListener *dcl, int x, int y, bool on)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    if (s->cursor_x == x && s->cursor_y == y && s->cursor_visible == on) {
        return;
    }
    s->cursor_x = x;
    s->cursor_y = y;
    s->cursor_visible = on;
    viewer_send_cursor_pos(s);
}

static void lv_cursor_define(DisplayChangeListener *dcl, QEMUCursor *c)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);
    QlViewerCursorImage cur;
    size_t size;

    if (!c || c->width == 0 || c->height == 0) {
        if (s->cursor_visible) {
            s->cursor_visible = false;
            viewer_send_cursor_pos(s);
        }
        return;
    }
    size = (size_t)c->width * (size_t)c->height * 4u;
    if (s->cursor_shm_fd < 0 || !s->cursor_shm_map || s->cursor_shm_size < size) {
        if (s->cursor_shm_map) {
            munmap(s->cursor_shm_map, s->cursor_shm_size);
            s->cursor_shm_map = NULL;
        }
        if (s->cursor_shm_fd >= 0) {
            close(s->cursor_shm_fd);
            s->cursor_shm_fd = -1;
        }
        s->cursor_shm_size = 0;
        s->cursor_shm_fd = memfd_create("ql-viewer-cursor", MFD_CLOEXEC);
        if (s->cursor_shm_fd < 0 || ftruncate(s->cursor_shm_fd, (off_t)size) != 0) {
            if (s->cursor_shm_fd >= 0) {
                close(s->cursor_shm_fd);
                s->cursor_shm_fd = -1;
            }
            return;
        }
        s->cursor_shm_map = mmap(NULL, size, PROT_WRITE, MAP_SHARED, s->cursor_shm_fd, 0);
        if (s->cursor_shm_map == MAP_FAILED) {
            s->cursor_shm_map = NULL;
            close(s->cursor_shm_fd);
            s->cursor_shm_fd = -1;
            return;
        }
        s->cursor_shm_size = size;
    }
    memcpy(s->cursor_shm_map, c->data, size);
    s->cursor_w = c->width;
    s->cursor_h = c->height;
    s->cursor_hot_x = c->hot_x;
    s->cursor_hot_y = c->hot_y;
    s->cursor_visible = true;

    memset(&cur, 0, sizeof(cur));
    cur.width = c->width;
    cur.height = c->height;
    cur.hot_x = c->hot_x;
    cur.hot_y = c->hot_y;
    cur.stride = c->width * 4u;
    cur.format = DRM_FORMAT_ARGB8888;
    cur.is_dmabuf = 0;
    cur.visible = 1;
    viewer_send_msg(s, QL_VIEWER_MSG_CURSOR_IMAGE, &cur, sizeof(cur), &s->cursor_shm_fd, 1);
}

static bool lv_has_dmabuf(DisplayChangeListener *dcl)
{
    return true;
}

static void lv_gl_scanout_disable(DisplayChangeListener *dcl)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    s->current_dmabuf = NULL;
    s->dmabuf_sent = false;
    s->shm_sent = false;
    viewer_send_msg(s, QL_VIEWER_MSG_SCANOUT_DISABLE, NULL, 0, NULL, 0);
}

static void lv_gl_scanout_dmabuf(DisplayChangeListener *dcl, QemuDmaBuf *dmabuf)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    if (s->current_dmabuf == dmabuf && s->dmabuf_sent) {
        return;
    }
    s->current_dmabuf = dmabuf;
    s->shm_sent = false;
    viewer_send_mode(s, false);
    s->dmabuf_sent = viewer_send_dmabuf(s, dmabuf);
}

static void lv_gl_cursor_dmabuf(DisplayChangeListener *dcl, QemuDmaBuf *dmabuf,
                                bool have_hot, uint32_t hot_x, uint32_t hot_y)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);
    QlViewerCursorImage cur;
    int nfds = 0;
    int nstr = 0;
    const int *fds;
    const uint32_t *strides;

    s->cursor_dmabuf = dmabuf;
    if (!dmabuf) {
        s->cursor_visible = false;
        viewer_send_cursor_pos(s);
        return;
    }
    fds = qemu_dmabuf_get_fds(dmabuf, &nfds);
    strides = qemu_dmabuf_get_strides(dmabuf, &nstr);
    if (nfds < 1 || nstr < 1) {
        return;
    }
    s->cursor_visible = true;
    s->cursor_hot_x = have_hot ? hot_x : 0;
    s->cursor_hot_y = have_hot ? hot_y : 0;
    memset(&cur, 0, sizeof(cur));
    cur.width = qemu_dmabuf_get_width(dmabuf);
    cur.height = qemu_dmabuf_get_height(dmabuf);
    cur.hot_x = s->cursor_hot_x;
    cur.hot_y = s->cursor_hot_y;
    cur.stride = strides[0];
    cur.format = qemu_dmabuf_get_fourcc(dmabuf);
    cur.is_dmabuf = 1;
    cur.visible = 1;
    cur.modifier = qemu_dmabuf_get_modifier(dmabuf);
    viewer_send_msg(s, QL_VIEWER_MSG_CURSOR_IMAGE, &cur, sizeof(cur), fds, 1);
}

static void lv_gl_cursor_position(DisplayChangeListener *dcl, uint32_t pos_x, uint32_t pos_y)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    if (s->cursor_x == (int32_t)pos_x && s->cursor_y == (int32_t)pos_y) {
        return;
    }
    s->cursor_x = (int32_t)pos_x;
    s->cursor_y = (int32_t)pos_y;
    viewer_send_cursor_pos(s);
}

static void lv_gl_frame_begin(DisplayChangeListener *dcl, uint64_t serial)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    s->pending_serial = serial;
    s->has_pending_serial = true;
}

static bool lv_gl_frame_clock(DisplayChangeListener *dcl)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    return s->client_fd >= 0;
}

static bool lv_gl_frame_visible(DisplayChangeListener *dcl)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);

    return s->client_fd >= 0;
}

static void lv_gl_update(DisplayChangeListener *dcl, uint32_t x, uint32_t y,
                         uint32_t w, uint32_t h)
{
    LightningViewerState *s = container_of(dcl, LightningViewerState, dcl);
    QlViewerFrameUpdate upd;

    memset(&upd, 0, sizeof(upd));
    upd.serial = s->has_pending_serial ? s->pending_serial : ++s->next_serial;
    upd.x = x;
    upd.y = y;
    upd.w = w;
    upd.h = h;
    if (!viewer_send_msg(s, QL_VIEWER_MSG_FRAME_UPDATE, &upd, sizeof(upd), NULL, 0)) {
        if (s->has_pending_serial) {
            uint64_t serial = s->pending_serial;
            s->has_pending_serial = false;
            qemu_console_gl_frame_consumed(&s->dcl, serial, true);
        }
    }
}

static const DisplayChangeListenerOps lv_dcl_ops = {
    .dpy_name               = "lightning-viewer",
    .dpy_gfx_update         = lv_gfx_update,
    .dpy_gfx_switch         = lv_gfx_switch,
    .dpy_refresh            = lv_refresh,
    .dpy_mouse_set          = lv_mouse_set,
    .dpy_cursor_define      = lv_cursor_define,
    .dpy_has_dmabuf         = lv_has_dmabuf,
    .dpy_gl_scanout_disable = lv_gl_scanout_disable,
    .dpy_gl_scanout_dmabuf  = lv_gl_scanout_dmabuf,
    .dpy_gl_cursor_dmabuf   = lv_gl_cursor_dmabuf,
    .dpy_gl_cursor_position = lv_gl_cursor_position,
    .dpy_gl_frame_begin     = lv_gl_frame_begin,
    .dpy_gl_frame_clock     = lv_gl_frame_clock,
    .dpy_gl_frame_visible   = lv_gl_frame_visible,
    .dpy_gl_update          = lv_gl_update,
};

static void lightning_viewer_init(DisplayState *ds, DisplayOptions *opts)
{
    LightningViewerState *s;
    struct sockaddr_un addr;
    const char *path = opts->u.lightning.socket;

    assert(opts->type == DISPLAY_TYPE_LIGHTNING);
    if (!path || strlen(path) >= sizeof(addr.sun_path)) {
        error_report("lightning-viewer: invalid UNIX socket path");
        exit(1);
    }

    s = g_new0(LightningViewerState, 1);
    s->listen_fd = -1;
    s->client_fd = -1;
    s->shm_fd = -1;
    s->cursor_shm_fd = -1;
    s->socket_path = g_strdup(path);
    s->pending_drops = g_ptr_array_new_with_free_func(g_free);

    unlink(path);
    s->listen_fd = socket(AF_UNIX, SOCK_STREAM | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (s->listen_fd < 0) {
        error_report("lightning-viewer: socket() failed: %s", strerror(errno));
        exit(1);
    }
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    strncpy(addr.sun_path, path, sizeof(addr.sun_path) - 1);
    if (bind(s->listen_fd, (struct sockaddr *)&addr, sizeof(addr)) != 0 ||
        listen(s->listen_fd, 4) != 0) {
        error_report("lightning-viewer: bind/listen(%s) failed: %s", path, strerror(errno));
        exit(1);
    }

    s->con = qemu_console_lookup_by_index(0);
    qemu_console_register_listener(s->con, &s->dcl, &lv_dcl_ops);
    qemu_set_fd_handler(s->listen_fd, viewer_accept_client, NULL, s);
    viewer_state = s;
    qemu_set_file_drag_poll(viewer_file_drag_poll);
}

static void lightning_viewer_cleanup(void)
{
    LightningViewerState *s = viewer_state;

    if (!s) {
        return;
    }
    viewer_state = NULL;
    qemu_set_file_drag_poll(NULL);
    viewer_disconnect_client(s);
    if (s->listen_fd >= 0) {
        qemu_set_fd_handler(s->listen_fd, NULL, NULL, NULL);
        close(s->listen_fd);
    }
    viewer_release_shm(s);
    if (s->cursor_shm_map) {
        munmap(s->cursor_shm_map, s->cursor_shm_size);
        s->cursor_shm_map = NULL;
    }
    if (s->cursor_shm_fd >= 0) {
        close(s->cursor_shm_fd);
    }
    if (s->socket_path) {
        unlink(s->socket_path);
        g_free(s->socket_path);
    }
    g_free(s->rx_body);
    g_ptr_array_unref(s->pending_drops);
    qemu_console_unregister_listener(&s->dcl);
    g_free(s);
}

static QemuDisplay qemu_display_lightning = {
    .type    = DISPLAY_TYPE_LIGHTNING,
    .init    = lightning_viewer_init,
    .cleanup = lightning_viewer_cleanup,
};

static void register_lightning_viewer(void)
{
    qemu_display_register(&qemu_display_lightning);
}

type_init(register_lightning_viewer);
