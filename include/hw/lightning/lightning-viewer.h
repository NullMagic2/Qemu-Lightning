/*
 * Module: lightning.qemu.viewer_wire
 * Purpose: C11 IPC wire contract shared between QEMU ui/lightning-viewer.c and Rust lightning/viewer/.
 * Created: 2026-12-24
 * Architecture: Fixed 16-byte header + exact #[repr(C)] POD payloads + SCM_RIGHTS FDs.
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#ifndef LIGHTNING_VIEWER_H
#define LIGHTNING_VIEWER_H

#include <stdint.h>

#define QL_VIEWER_MAGIC 0x57564C51u /* "QLVW" */
#define QL_VIEWER_VERSION 1u
#define QL_VIEWER_MAX_PAYLOAD (1024u * 1024u)
#define QL_VIEWER_MAX_PLANES 4u
#define QL_VIEWER_MAX_FDS 4u

enum {
    /* QEMU -> Viewer */
    QL_VIEWER_MSG_HELLO = 1,
    QL_VIEWER_MSG_SCANOUT_DMABUF = 2,
    QL_VIEWER_MSG_SCANOUT_SHM = 3,
    QL_VIEWER_MSG_SCANOUT_DISABLE = 4,
    QL_VIEWER_MSG_FRAME_UPDATE = 5,
    QL_VIEWER_MSG_CURSOR_IMAGE = 6,
    QL_VIEWER_MSG_CURSOR_POS = 7,
    QL_VIEWER_MSG_DRAG_OFFER = 8,

    /* Viewer -> QEMU */
    QL_VIEWER_MSG_FRAME_DONE = 101,
    QL_VIEWER_MSG_KEY_EVENT = 102,
    QL_VIEWER_MSG_POINTER_ABS = 103,
    QL_VIEWER_MSG_POINTER_REL = 104,
    QL_VIEWER_MSG_POINTER_BTN = 105,
    QL_VIEWER_MSG_POINTER_WHEEL = 106,
    QL_VIEWER_MSG_RESIZE_HINT = 107,
    QL_VIEWER_MSG_DRAG_STATE = 108,

    QL_VIEWER_HELLO_GL = 1u << 0,
    QL_VIEWER_HELLO_DMABUF = 1u << 1,
    /* HELLO is replayed on mode changes. Old clients ignore these bits. */
    QL_VIEWER_HELLO_MODE_KNOWN = 1u << 2,
    QL_VIEWER_HELLO_VGA_TEXT = 1u << 3,
};

typedef struct QlViewerHeader {
    uint32_t magic;
    uint16_t version;
    uint16_t msg_type;
    uint32_t payload_len;
    uint32_t fd_count;
} QlViewerHeader;

typedef struct QlViewerHello {
    uint32_t width;
    uint32_t height;
    uint32_t console_count;
    uint32_t flags;
} QlViewerHello;

typedef struct QlViewerScanoutDmabuf {
    uint32_t width;
    uint32_t height;
    uint32_t backing_width;
    uint32_t backing_height;
    uint32_t x;
    uint32_t y;
    uint32_t fourcc;
    uint32_t num_planes;
    uint64_t modifier;
    uint32_t y0_top;
    uint32_t pad;
    uint32_t offsets[QL_VIEWER_MAX_PLANES];
    uint32_t strides[QL_VIEWER_MAX_PLANES];
} QlViewerScanoutDmabuf;

typedef struct QlViewerScanoutShm {
    uint32_t width;
    uint32_t height;
    uint32_t stride;
    uint32_t format;
    uint64_t size;
} QlViewerScanoutShm;

typedef struct QlViewerFrameUpdate {
    uint64_t serial;
    uint32_t x;
    uint32_t y;
    uint32_t w;
    uint32_t h;
} QlViewerFrameUpdate;

typedef struct QlViewerCursorImage {
    uint32_t width;
    uint32_t height;
    uint32_t hot_x;
    uint32_t hot_y;
    uint32_t stride;
    uint32_t format;
    uint32_t is_dmabuf;
    uint32_t visible;
    uint64_t modifier;
} QlViewerCursorImage;

typedef struct QlViewerCursorPos {
    int32_t x;
    int32_t y;
    uint32_t visible;
    uint32_t pad;
} QlViewerCursorPos;

typedef struct QlViewerFrameDone {
    uint64_t serial;
    uint32_t ok;
    uint32_t pad;
} QlViewerFrameDone;

typedef struct QlViewerKeyEvent {
    uint32_t linux_keycode;
    uint32_t down;
} QlViewerKeyEvent;

typedef struct QlViewerPointerAbs {
    uint32_t x;
    uint32_t y;
} QlViewerPointerAbs;

typedef struct QlViewerPointerRel {
    int32_t dx;
    int32_t dy;
} QlViewerPointerRel;

typedef struct QlViewerPointerBtn {
    uint32_t button;
    uint32_t down;
} QlViewerPointerBtn;

typedef struct QlViewerPointerWheel {
    uint32_t axis;
    int32_t delta;
} QlViewerPointerWheel;

typedef struct QlViewerResizeHint {
    uint32_t width;
    uint32_t height;
    uint32_t refresh_mhz;
    uint32_t pad;
} QlViewerResizeHint;

typedef struct QlViewerDragStateHeader {
    uint32_t armed;
    uint32_t drop_x;
    uint32_t drop_y;
    uint32_t path_bytes;
} QlViewerDragStateHeader;

#endif /* LIGHTNING_VIEWER_H */
