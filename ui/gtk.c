/*
 * GTK UI
 *
 * Copyright IBM, Corp. 2012
 *
 * Authors:
 *  Anthony Liguori   <aliguori@us.ibm.com>
 *
 * This program is free software; you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation; either version 2 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the GNU
 * General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License
 * along with this program; if not, see <http://www.gnu.org/licenses/>.
 *
 * Portions from gtk-vnc (originally licensed under the LGPL v2+):
 *
 * GTK VNC Widget
 *
 * Copyright (C) 2006  Anthony Liguori <anthony@codemonkey.ws>
 * Copyright (C) 2009-2010 Daniel P. Berrange <dan@berrange.com>
 */

#define GETTEXT_PACKAGE "qemu"
#define LOCALEDIR "po"

#include "qemu/osdep.h"
#include "qapi/error.h"
#include "qapi/qapi-commands-control.h"
#include "qapi/qapi-commands-machine.h"
#include "qapi/qapi-commands-misc.h"
#include "qemu/cutils.h"
#include "qemu/error-report.h"
#include "qemu/main-loop.h"
#include "qemu-main.h"

#include "ui/console.h"
#include "ui/gtk.h"
#ifdef CONFIG_X11
#include <X11/extensions/XInput2.h>
#endif
#if defined(CONFIG_LIGHTNING)
#include "hw/misc/lightning-display-host.h"
#include "hw/misc/lightning-gtk-damage.h"
#if defined(CONFIG_OPENGL)
#include "hw/misc/lightning-cursor-gpu.h"
#include "hw/misc/lightning-gl-area-bridge.h"
#endif
#endif
#ifdef G_OS_WIN32
#include <gdk/gdkwin32.h>
#endif
#include "ui/win32-kbd-hook.h"

#include <glib/gi18n.h>
#include <locale.h>
#if defined(CONFIG_VTE)
#include <vte/vte.h>
#endif
#include <math.h>

#include "trace.h"
#include "standard-headers/linux/input-event-codes.h"
#include "ui/input.h"
#include "system/runstate.h"
#include "system/system.h"
#include "keymaps.h"
#include "chardev/char.h"
#include "qom/object.h"

#define VC_WINDOW_X_MIN  320
#define VC_WINDOW_Y_MIN  240
#define VC_TERM_X_MIN     80
#define VC_TERM_Y_MIN     25
#define VC_SCALE_MIN    0.25
#define VC_SCALE_MAX       4
#define VC_SCALE_STEP   0.25

#ifdef GDK_WINDOWING_X11
#include "x_keymap.h"

/* Gtk2 compat */
#ifndef GDK_IS_X11_DISPLAY
#define GDK_IS_X11_DISPLAY(dpy) (dpy != NULL)
#endif
#endif


#ifdef GDK_WINDOWING_WAYLAND
/* Gtk2 compat */
#ifndef GDK_IS_WAYLAND_DISPLAY
#define GDK_IS_WAYLAND_DISPLAY(dpy) (dpy != NULL)
#endif
#endif


#ifdef GDK_WINDOWING_WIN32
/* Gtk2 compat */
#ifndef GDK_IS_WIN32_DISPLAY
#define GDK_IS_WIN32_DISPLAY(dpy) (dpy != NULL)
#endif
#endif


#ifdef GDK_WINDOWING_BROADWAY
/* Gtk2 compat */
#ifndef GDK_IS_BROADWAY_DISPLAY
#define GDK_IS_BROADWAY_DISPLAY(dpy) (dpy != NULL)
#endif
#endif


#ifdef GDK_WINDOWING_QUARTZ
/* Gtk2 compat */
#ifndef GDK_IS_QUARTZ_DISPLAY
#define GDK_IS_QUARTZ_DISPLAY(dpy) (dpy != NULL)
#endif
#endif


#if !defined(CONFIG_VTE)
# define VTE_CHECK_VERSION(a, b, c) 0
#endif

#define HOTKEY_MODIFIERS        (GDK_CONTROL_MASK | GDK_MOD1_MASK)

static const guint16 *keycode_map;
static size_t keycode_maplen;
static bool keycode_xorgevdev;

struct VCChardev {
    Chardev parent;
    VirtualConsole *console;
    bool echo;
};
typedef struct VCChardev VCChardev;

#define TYPE_CHARDEV_VC "chardev-vc"
DECLARE_INSTANCE_CHECKER(VCChardev, VC_CHARDEV,
                         TYPE_CHARDEV_VC)

static struct touch_slot touch_slots[INPUT_EVENT_SLOTS_MAX];

bool gtk_use_gl_area;

static void gd_grab_pointer(VirtualConsole *vc, const char *reason);
static void gd_ungrab_pointer(GtkDisplayState *s);

static bool gd_display_is_wayland(GdkDisplay *display)
{
#ifdef GDK_WINDOWING_WAYLAND
    return GDK_IS_WAYLAND_DISPLAY(display);
#else
    return false;
#endif
}
static void gd_grab_keyboard(VirtualConsole *vc, const char *reason);
static void gd_ungrab_keyboard(GtkDisplayState *s);
static void gd_rebuild_vc_menu(GtkDisplayState *s);
static void gd_capture_focused_keyboard(VirtualConsole *vc);
static void gd_window_focus_changed(GObject *object, GParamSpec *pspec,
                                    gpointer opaque);

/** Utility Functions **/

static VirtualConsole *gd_vc_find_by_menu(GtkDisplayState *s)
{
    VirtualConsole *vc;
    gint i;

    for (i = 0; i < s->vcs->len; i++) {
        vc = g_ptr_array_index(s->vcs, i);
        if (gtk_check_menu_item_get_active
            (GTK_CHECK_MENU_ITEM(vc->menu_item))) {
            return vc;
        }
    }
    return NULL;
}

static VirtualConsole *gd_vc_find_by_page(GtkDisplayState *s, gint page)
{
    VirtualConsole *vc;
    gint i, p;

    if (!s->vcs) {
        return NULL;
    }
    for (i = 0; i < s->vcs->len; i++) {
        vc = g_ptr_array_index(s->vcs, i);
        p = gtk_notebook_page_num(GTK_NOTEBOOK(s->notebook), vc->tab_item);
        if (p == page) {
            return vc;
        }
    }
    return NULL;
}

static VirtualConsole *gd_vc_find_current(GtkDisplayState *s)
{
    gint page;

    page = gtk_notebook_get_current_page(GTK_NOTEBOOK(s->notebook));
    return gd_vc_find_by_page(s, page);
}

static bool gd_is_grab_active(GtkDisplayState *s)
{
    return gtk_check_menu_item_get_active(GTK_CHECK_MENU_ITEM(s->grab_item));
}

static bool gd_grab_on_hover(GtkDisplayState *s)
{
    return gtk_check_menu_item_get_active(GTK_CHECK_MENU_ITEM(s->grab_on_hover_item));
}

static bool gd_grab_on_focus(GtkDisplayState *s)
{
    return s->opts->u.gtk.has_grab_on_focus && s->opts->u.gtk.grab_on_focus;
}

static bool gd_display_has_keyboard_focus(VirtualConsole *vc)
{
    GtkWidget *toplevel = gtk_widget_get_toplevel(vc->gfx.drawing_area);

    if (!GTK_IS_WINDOW(toplevel) ||
        !gtk_window_is_active(GTK_WINDOW(toplevel)) ||
        !gtk_window_has_toplevel_focus(GTK_WINDOW(toplevel)) ||
        !gtk_widget_has_focus(vc->gfx.drawing_area) ||
        !gtk_widget_get_mapped(vc->gfx.drawing_area)) {
        return false;
    }
#ifdef CONFIG_X11
    if (GDK_IS_X11_DISPLAY(gtk_widget_get_display(toplevel))) {
        GdkDisplay *display = gtk_widget_get_display(toplevel);
        GdkWindow *focused_window;
        Window focus;
        int revert;

        /* GTK ignores some FocusOut events while a native grab is active.
         * Confirm the server's real focus before taking keyboard ownership.
         */
        XGetInputFocus(gdk_x11_display_get_xdisplay(display), &focus, &revert);
        focused_window = gdk_x11_window_lookup_for_display(display, focus);
        return focused_window &&
               gdk_window_get_toplevel(focused_window) ==
               gtk_widget_get_window(toplevel);
    }
#endif
    return true;
}

static void gd_update_cursor(VirtualConsole *vc)
{
    GtkDisplayState *s = vc->s;
    GdkWindow *window;

    if (vc->type != GD_VC_GFX ||
        !qemu_console_is_graphic(vc->gfx.dcl.con)) {
        return;
    }

    if (!gtk_widget_get_realized(vc->gfx.drawing_area)) {
        return;
    }

    window = gtk_widget_get_window(GTK_WIDGET(vc->gfx.drawing_area));
#if defined(CONFIG_LIGHTNING)
    if (qemu_console_cursor_retry(vc->gfx.dcl.con)) {
        return;
    }
#endif
    if (s->full_screen || qemu_input_is_absolute(vc->gfx.dcl.con) || s->ptr_owner == vc) {
        gdk_window_set_cursor(window, s->null_cursor);
    } else {
        gdk_window_set_cursor(window, NULL);
    }
}

static void gd_update_caption(GtkDisplayState *s)
{
    const char *status = "";
    gchar *prefix;
    gchar *title;
    const char *grab = "";
    bool is_paused = !runstate_is_running();
    int i;

    if (qemu_name) {
        prefix = g_strdup_printf("QEMU (%s)", qemu_name);
    } else {
        prefix = g_strdup_printf("QEMU");
    }

    if (s->ptr_owner != NULL &&
        s->ptr_owner->window == NULL) {
        grab = _(" - Press Ctrl+Alt+G to release grab");
    }

    if (is_paused) {
        status = _(" [Paused]");
    }
    s->external_pause_update = true;
    gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->pause_item),
                                   is_paused);
    s->external_pause_update = false;

    title = g_strdup_printf("%s%s%s", prefix, status, grab);
    gtk_window_set_title(GTK_WINDOW(s->window), title);
    g_free(title);

    for (i = 0; i < s->vcs->len; i++) {
        VirtualConsole *vc = g_ptr_array_index(s->vcs, i);

        if (!vc->window) {
            continue;
        }
        title = g_strdup_printf("%s: %s%s%s", prefix, vc->label,
                                vc == s->kbd_owner ? " +kbd" : "",
                                vc == s->ptr_owner ? " +ptr" : "");
        gtk_window_set_title(GTK_WINDOW(vc->window), title);
        g_free(title);
    }

    g_free(prefix);
}

int gd_guest_width(VirtualConsole *vc)
{
    return qemu_console_get_width(vc->gfx.dcl.con,
                                   vc->gfx.ds ? surface_width(vc->gfx.ds) : 0);
}

int gd_guest_height(VirtualConsole *vc)
{
    return qemu_console_get_height(vc->gfx.dcl.con,
                                    vc->gfx.ds ? surface_height(vc->gfx.ds) : 0);
}

static void gd_update_geometry_hints(VirtualConsole *vc)
{
    GtkDisplayState *s = vc->s;
    GdkWindowHints mask = 0;
    GdkGeometry geo = {};
    GtkWidget *geo_widget = NULL;
    GtkWindow *geo_window;

    if (vc->type == GD_VC_GFX) {
        if (!vc->gfx.ds) {
            return;
        }
        double scale_x = s->free_scale ? VC_SCALE_MIN : vc->gfx.scale_x;
        double scale_y = s->free_scale ? VC_SCALE_MIN : vc->gfx.scale_y;
        geo.min_width  = gd_guest_width(vc) * scale_x;
        geo.min_height = gd_guest_height(vc) * scale_y;
        mask |= GDK_HINT_MIN_SIZE;
        geo_widget = vc->gfx.drawing_area;
        gtk_widget_set_size_request(geo_widget, geo.min_width, geo.min_height);

#if defined(CONFIG_VTE)
    } else if (vc->type == GD_VC_VTE) {
        VteTerminal *term = VTE_TERMINAL(vc->vte.terminal);
        GtkBorder padding = { 0 };

#if VTE_CHECK_VERSION(0, 37, 0)
        gtk_style_context_get_padding(
                gtk_widget_get_style_context(vc->vte.terminal),
                gtk_widget_get_state_flags(vc->vte.terminal),
                &padding);
#else
        {
            GtkBorder *ib = NULL;
            gtk_widget_style_get(vc->vte.terminal, "inner-border", &ib, NULL);
            if (ib) {
                padding = *ib;
                gtk_border_free(ib);
            }
        }
#endif

        geo.width_inc  = vte_terminal_get_char_width(term);
        geo.height_inc = vte_terminal_get_char_height(term);
        mask |= GDK_HINT_RESIZE_INC;
        geo.base_width  = geo.width_inc;
        geo.base_height = geo.height_inc;
        mask |= GDK_HINT_BASE_SIZE;
        geo.min_width  = geo.width_inc * VC_TERM_X_MIN;
        geo.min_height = geo.height_inc * VC_TERM_Y_MIN;
        mask |= GDK_HINT_MIN_SIZE;

        geo.base_width  += padding.left + padding.right;
        geo.base_height += padding.top + padding.bottom;
        geo.min_width   += padding.left + padding.right;
        geo.min_height  += padding.top + padding.bottom;
        geo_widget = vc->vte.terminal;
#endif
    }

    geo_window = GTK_WINDOW(vc->window ? vc->window : s->window);
    gtk_window_set_geometry_hints(geo_window, geo_widget, &geo, mask);
}

void gd_update_windowsize(VirtualConsole *vc)
{
    GtkDisplayState *s = vc->s;

    gd_update_geometry_hints(vc);

    if (vc->type == GD_VC_GFX && !s->full_screen && !s->free_scale) {
        gtk_window_resize(GTK_WINDOW(vc->window ? vc->window : s->window),
                          VC_WINDOW_X_MIN, VC_WINDOW_Y_MIN);
    }
}

static void gd_update_full_redraw(VirtualConsole *vc)
{
    GtkWidget *area = vc->gfx.drawing_area;
    int ww, wh;
    ww = gdk_window_get_width(gtk_widget_get_window(area));
    wh = gdk_window_get_height(gtk_widget_get_window(area));
#if defined(CONFIG_OPENGL)
#if defined(CONFIG_LIGHTNING)
    if (vc->gfx.gls) {
        /* Both GL consumers repaint, swap and invalidate the whole widget. */
        gd_gl_damage_queue_full(vc);
        return;
    }
#endif
    if (vc->gfx.gls && gtk_use_gl_area) {
        gtk_gl_area_queue_render(GTK_GL_AREA(vc->gfx.drawing_area));
        return;
    }
#endif
    gtk_widget_queue_draw_area(area, 0, 0, ww, wh);
}

static void gtk_release_modifiers(GtkDisplayState *s)
{
    VirtualConsole *vc = gd_vc_find_current(s);

    if (!vc || vc->type != GD_VC_GFX ||
        !qemu_console_is_graphic(vc->gfx.dcl.con)) {
        return;
    }
    qkbd_state_lift_all_keys(vc->gfx.kbd);
}

static void gd_widget_reparent(VirtualConsole *vc, GtkWidget *from, GtkWidget *to)
{
    GtkWidget *widget = vc->tab_item;

    g_object_ref(G_OBJECT(widget));
    gtk_container_remove(GTK_CONTAINER(from), widget);
    gtk_container_add(GTK_CONTAINER(to), widget);
    g_object_unref(G_OBJECT(widget));
}

static void *gd_win32_get_hwnd(VirtualConsole *vc)
{
#ifdef G_OS_WIN32
    return gdk_win32_window_get_impl_hwnd(
        gtk_widget_get_window(vc->window ? vc->window : vc->s->window));
#else
    return NULL;
#endif
}

/** DisplayState Callbacks **/

static void gd_update(DisplayChangeListener *dcl,
                      int fbx, int fby, int fbw, int fbh)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);
    GdkWindow *win;
    int wx1, wx2, wy1, wy2;
    int wx_offset, wy_offset;
    int ww_surface, wh_surface;
    int ww_widget, wh_widget;

    trace_gd_update(vc->label, fbx, fby, fbw, fbh);

    if (!gtk_widget_get_realized(vc->gfx.drawing_area)) {
        return;
    }

    if (vc->gfx.convert) {
        pixman_image_composite(PIXMAN_OP_SRC, vc->gfx.ds->image,
                               NULL, vc->gfx.convert,
                               fbx, fby, 0, 0, fbx, fby, fbw, fbh);
    }

    wx1 = floor(fbx * vc->gfx.scale_x);
    wy1 = floor(fby * vc->gfx.scale_y);

    wx2 = ceil(fbx * vc->gfx.scale_x + fbw * vc->gfx.scale_x);
    wy2 = ceil(fby * vc->gfx.scale_y + fbh * vc->gfx.scale_y);

    ww_surface = surface_width(vc->gfx.ds) * vc->gfx.scale_x;
    wh_surface = surface_height(vc->gfx.ds) * vc->gfx.scale_y;

    win = gtk_widget_get_window(vc->gfx.drawing_area);
    if (!win) {
        return;
    }
    ww_widget = gdk_window_get_width(win);
    wh_widget = gdk_window_get_height(win);

    wx_offset = wy_offset = 0;
    if (ww_widget > ww_surface) {
        wx_offset = (ww_widget - ww_surface) / 2;
    }
    if (wh_widget > wh_surface) {
        wy_offset = (wh_widget - wh_surface) / 2;
    }

    gtk_widget_queue_draw_area(vc->gfx.drawing_area,
                               wx_offset + wx1, wy_offset + wy1,
                               (wx2 - wx1), (wy2 - wy1));
}

static void gd_refresh(DisplayChangeListener *dcl)
{
    qemu_console_hw_update(dcl->con);
}

static GdkDevice *gd_get_pointer(GdkDisplay *dpy)
{
    return gdk_seat_get_pointer(gdk_display_get_default_seat(dpy));
}

#if defined(CONFIG_LIGHTNING)
static void gd_cursor_gpu_queue(VirtualConsole *vc)
{
    if (gtk_widget_get_mapped(vc->gfx.drawing_area)) {
#if defined(CONFIG_OPENGL)
        if (vc->gfx.gls) {
            /*
             * Queue only the old/current cursor bounds; the request keeps
             * one frame scheduled for cursor and presentation receipts.
             */
            gd_gl_damage_queue_cursor(vc);
        } else if (gtk_use_gl_area) {
            gtk_gl_area_queue_render(GTK_GL_AREA(vc->gfx.drawing_area));
        } else
#endif
        {
            gtk_widget_queue_draw(vc->gfx.drawing_area);
        }
    }
}
#endif

static void gd_mouse_set(DisplayChangeListener *dcl,
                         int x, int y, bool visible)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);
    GdkDisplay *dpy;
    gint x_root, y_root;
#if defined(CONFIG_LIGHTNING)
    if (qemu_console_cursor_managed(dcl->con)) {
        vc->gfx.cursor_hotspot_x = x;
        vc->gfx.cursor_hotspot_y = y;
#if defined(CONFIG_OPENGL)
        lightning_cursor_gpu_move(vc->gfx.cursor_gpu, x, y);
#endif
        gd_cursor_gpu_queue(vc);
        return;
    }
#endif

    if (!gtk_widget_get_realized(vc->gfx.drawing_area) ||
        qemu_input_is_absolute(dcl->con)) {
        return;
    }

    dpy = gtk_widget_get_display(vc->gfx.drawing_area);
    if (gd_display_is_wayland(dpy)) {
        return;
    }
    gdk_window_get_root_coords(gtk_widget_get_window(vc->gfx.drawing_area),
                               x, y, &x_root, &y_root);
    gdk_device_warp(gd_get_pointer(dpy),
                    gtk_widget_get_screen(vc->gfx.drawing_area),
                    x_root, y_root);
    vc->s->last_x = x;
    vc->s->last_y = y;
}

static void gd_cursor_pixels_free(guchar *pixels, gpointer data)
{
    g_free(pixels);
}

static void gd_cursor_define(DisplayChangeListener *dcl,
                             QEMUCursor *c)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);
    GdkPixbuf *pixbuf;
    GdkCursor *cursor;
    guchar *rgba;
    size_t i, count = (size_t)c->width * c->height;

    if (!gtk_widget_get_realized(vc->gfx.drawing_area)) {
        return;
    }

    /* Qemu Lightning: QEMUCursor pixels are host-order 0xAARRGGBB words, as
     * cursor_set_mono, SDL and VNC read them. GdkPixbuf wants R, G, B, A
     * bytes; passing the words directly swaps red and blue on little-endian
     * hosts (a blue busy cursor shows orange). */
    rgba = g_malloc(count * 4);
    for (i = 0; i < count; i++) {
        uint32_t pixel = c->data[i];

        rgba[i * 4] = pixel >> 16;
        rgba[i * 4 + 1] = pixel >> 8;
        rgba[i * 4 + 2] = pixel;
        rgba[i * 4 + 3] = pixel >> 24;
    }
    pixbuf = gdk_pixbuf_new_from_data(rgba, GDK_COLORSPACE_RGB, true, 8,
                                      c->width, c->height, c->width * 4,
                                      gd_cursor_pixels_free, NULL);
    cursor = gdk_cursor_new_from_pixbuf
        (gtk_widget_get_display(vc->gfx.drawing_area),
         pixbuf, c->hot_x, c->hot_y);
    gdk_window_set_cursor(gtk_widget_get_window(vc->gfx.drawing_area), cursor);
    g_object_unref(pixbuf);
    g_object_unref(cursor);
}

#if defined(CONFIG_LIGHTNING)
#if defined(CONFIG_OPENGL)
static bool gd_cursor_gpu_current(VirtualConsole *vc)
{
    if (!vc->gfx.gls || vc->gfx.cursor_gpu_quarantined) {
        uint32_t bit = vc->gfx.cursor_gpu_quarantined ? 2 : 1;
        if (!(vc->gfx.cursor_context_failures & bit)) {
            vc->gfx.cursor_context_failures |= bit;
            warn_report("Lightning cursor context unavailable: gl-area=%d shader=%d quarantined=%d realized=%d mapped=%d",
                gtk_use_gl_area, vc->gfx.gls != NULL, vc->gfx.cursor_gpu_quarantined,
                gtk_widget_get_realized(vc->gfx.drawing_area), gtk_widget_get_mapped(vc->gfx.drawing_area));
        }
        return false;
    }
    if (gtk_use_gl_area) {
        GError *error;
        gtk_gl_area_make_current(GTK_GL_AREA(vc->gfx.drawing_area));
        error = gtk_gl_area_get_error(GTK_GL_AREA(vc->gfx.drawing_area));
        if (error && !(vc->gfx.cursor_context_failures & 4)) {
            vc->gfx.cursor_context_failures |= 4;
            warn_report("Lightning cursor GtkGLArea make-current failed: %s", error->message);
        }
        return error == NULL;
    }
    if (vc->gfx.ectx && eglMakeCurrent(qemu_egl_display, vc->gfx.esurface,
                                      vc->gfx.esurface, vc->gfx.ectx)) {
        return true;
    }
    if (!(vc->gfx.cursor_context_failures & 8)) {
        vc->gfx.cursor_context_failures |= 8;
        warn_report("Lightning cursor EGL make-current failed: context=%d error=0x%x",
            vc->gfx.ectx != NULL, eglGetError());
    }
    return false;
}

static gboolean gd_cursor_gpu_poll(gpointer opaque)
{
    VirtualConsole *vc = opaque;

    vc->gfx.cursor_gpu_poll = 0;
    qemu_console_cursor_retry(vc->gfx.dcl.con);
    return G_SOURCE_REMOVE;
}

static void gd_cursor_gpu_clock_clear(VirtualConsole *vc)
{
    vc->gfx.cursor_render_pending = false;
    vc->gfx.gl_frame_serial = vc->gfx.gl_rendered_serial = 0;
    if (vc->gfx.cursor_frame_clock) {
        g_signal_handler_disconnect(vc->gfx.cursor_frame_clock, vc->gfx.cursor_after_paint);
        g_object_unref(vc->gfx.cursor_frame_clock);
        vc->gfx.cursor_frame_clock = NULL;
        vc->gfx.cursor_after_paint = 0;
    }
}

static void gd_cursor_gpu_after_paint(GdkFrameClock *clock, gpointer opaque)
{
    VirtualConsole *vc = opaque;

    if (vc->gfx.cursor_render_pending) {
        vc->gfx.cursor_render_pending = false;
        gd_cursor_gpu_published(vc, vc->gfx.cursor_render_success);
    }
    if (vc->gfx.gl_rendered_serial) {
        uint64_t serial = vc->gfx.gl_rendered_serial;
        vc->gfx.gl_rendered_serial = 0;
        qemu_console_gl_frame_consumed(&vc->gfx.dcl, serial, vc->gfx.gl_rendered_success);
    }
}

static bool gd_gpu_frame_clock_install(VirtualConsole *vc)
{
    GdkFrameClock *clock;

    if (!gtk_use_gl_area || vc->gfx.cursor_frame_clock) {
        return true;
    }
    clock = gtk_widget_get_frame_clock(vc->gfx.drawing_area);
    if (!clock) {
        return false;
    }
    vc->gfx.cursor_frame_clock = g_object_ref(clock);
    vc->gfx.cursor_after_paint = g_signal_connect(clock, "after-paint",
                                    G_CALLBACK(gd_cursor_gpu_after_paint), vc);
    return true;
}

void gd_gl_frame_begin(DisplayChangeListener *dcl, uint64_t serial)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);

    vc->gfx.gl_frame_serial = serial;
    if (!serial) {
        vc->gfx.gl_rendered_serial = 0;
        return;
    }
    if (!gd_gpu_frame_clock_install(vc)) {
        /* Realize/map replays this retained token when GTK supplies its clock.
         * Temporary widget readiness is neither consumption nor GPU failure. */
        return;
    }
    gd_cursor_gpu_queue(vc);
}

bool gd_gl_frame_clock(DisplayChangeListener *dcl)
{
    return gtk_use_gl_area;
}

bool gd_gl_frame_visible(DisplayChangeListener *dcl)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);
    return gtk_widget_get_mapped(vc->gfx.drawing_area);
}

static void gd_gl_frame_unmap(GtkWidget *widget, gpointer opaque)
{
    VirtualConsole *vc = opaque;
    qemu_console_gl_frame_listener_retiring(&vc->gfx.dcl);
    qemu_console_gl_frame_replay(vc->gfx.dcl.con);
}

void gd_gl_frame_rendered(VirtualConsole *vc, bool success)
{
    if (vc->gfx.gl_frame_serial) {
        vc->gfx.gl_rendered_serial = vc->gfx.gl_frame_serial;
        vc->gfx.gl_rendered_success = success;
    }
}

void gd_gl_frame_published(VirtualConsole *vc, bool success)
{
    if (vc->gfx.gl_frame_serial) {
        qemu_console_gl_frame_consumed(&vc->gfx.dcl, vc->gfx.gl_frame_serial, success);
    }
}

void gd_cursor_gpu_rendered(VirtualConsole *vc, bool success)
{
    if (vc->gfx.cursor_gpu) {
        vc->gfx.cursor_render_pending = true;
        vc->gfx.cursor_render_success = success;
    }
}

static void gd_cursor_gpu_unrealize(GtkWidget *widget, gpointer opaque)
{
    VirtualConsole *vc = opaque;

    qemu_console_gl_frame_listener_retiring(&vc->gfx.dcl);
    gd_cursor_gpu_clock_clear(vc);
    if (vc->gfx.cursor_gpu_poll) {
        g_source_remove(vc->gfx.cursor_gpu_poll);
        vc->gfx.cursor_gpu_poll = 0;
    }
    if (vc->gfx.cursor_gpu) {
        if (gtk_use_gl_area) {
            /* GtkGLArea's documented unrealize cleanup runs while its OLD
             * context still exists. Never delete names in the next context. */
            if (gd_cursor_gpu_current(vc) && lightning_cursor_gpu_release(vc->gfx.cursor_gpu)) {
                vc->gfx.cursor_gpu = NULL;
                vc->gfx.cursor_fb.texture = 0;
            } else {
                vc->gfx.cursor_gpu_quarantined = true;
                lightning_cursor_gpu_detached(vc->gfx.cursor_gpu);
                qemu_console_cursor_failed(vc->gfx.dcl.con);
                return;
            }
        } else {
            /* EGL reparenting retains the existing shared context. */
            lightning_cursor_gpu_detached(vc->gfx.cursor_gpu);
        }
    }
    qemu_console_cursor_detached(vc->gfx.dcl.con);
    qemu_console_cursor_presented(vc->gfx.dcl.con, 0, 0, false, false);
}

bool gd_cursor_gpu_draw(VirtualConsole *vc, uint32_t framebuffer)
{
    if (vc->gfx.cursor_gpu_quarantined) {
        return false;
    }
    LightningCursorGpuViewport viewport = {
        .canvas_width = gd_guest_width(vc),
        .canvas_height = gd_guest_height(vc),
        .widget_width = gtk_widget_get_allocated_width(vc->gfx.drawing_area),
        .widget_height = gtk_widget_get_allocated_height(vc->gfx.drawing_area),
        .device_scale = gtk_widget_get_scale_factor(vc->gfx.drawing_area),
        .scale_x = vc->gfx.scale_x,
        .scale_y = vc->gfx.scale_y,
    };

    return lightning_cursor_gpu_draw(vc->gfx.cursor_gpu, framebuffer, &viewport);
}

void gd_cursor_gpu_published(VirtualConsole *vc, bool success)
{
    LightningCursorGpuPublication publication;

    if (lightning_cursor_gpu_published(vc->gfx.cursor_gpu, success, &publication)) {
        qemu_console_cursor_presented(vc->gfx.dcl.con, publication.hotspot_x,
            publication.hotspot_y, publication.enabled, publication.moved);
    }
    if (!success || vc->gfx.cursor_gpu_poll) {
        qemu_console_cursor_retry(vc->gfx.dcl.con);
    }
}
#endif

/* Native cursor placement is not guaranteed by XWayland/Wayland. The checked
 * Lightning path always hides that cursor and uses its existing GL consumer
 * context/retained primary for the independently positioned GPU plane. */
static QemuCursorResult gd_cursor_define_checked(DisplayChangeListener *dcl,
                                                QEMUCursor *c, bool visible, uint64_t receipt)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);
    GdkWindow *win = gtk_widget_get_window(vc->gfx.drawing_area);
    GdkDisplay *dpy = gtk_widget_get_display(vc->gfx.drawing_area);
    GdkCursor *cursor;
    int factor = gtk_widget_get_scale_factor(vc->gfx.drawing_area);
#if defined(CONFIG_OPENGL)
    LightningCursorGpuResult result;
#endif

    if (!gtk_widget_get_realized(vc->gfx.drawing_area) || !win || gdk_window_is_destroyed(win)) {
#if defined(CONFIG_OPENGL)
        lightning_cursor_gpu_detached(vc->gfx.cursor_gpu);
        if (!visible && vc->gfx.cursor_gpu) {
            lightning_cursor_gpu_prepare(vc->gfx.cursor_gpu, receipt, false, 0, 0, 0, 0, NULL, 0);
        }
#endif
        if (!visible) {
            qemu_console_cursor_presented(dcl->con, 0, 0, false, false);
        }
        return visible ? QEMU_CURSOR_PENDING : QEMU_CURSOR_READY;
    }
    cursor = gdk_cursor_new_for_display(dpy, GDK_BLANK_CURSOR);
    if (!cursor) {
        return QEMU_CURSOR_REJECTED;
    }
    gdk_window_set_cursor(win, cursor);
    g_object_unref(cursor);
    vc->gfx.cursor_window = win;
    vc->gfx.cursor_scale_x = vc->gfx.scale_x;
    vc->gfx.cursor_scale_y = vc->gfx.scale_y;
    vc->gfx.cursor_device_scale = factor;
#if defined(CONFIG_OPENGL)
    if (!visible && !vc->gfx.cursor_gpu) {
        return QEMU_CURSOR_READY;
    }
    if (!gtk_widget_get_mapped(vc->gfx.drawing_area)) {
        lightning_cursor_gpu_detached(vc->gfx.cursor_gpu);
        qemu_console_cursor_presented(dcl->con, 0, 0, false, false);
    }
    if (!gd_cursor_gpu_current(vc)) {
        return visible ? QEMU_CURSOR_REJECTED : QEMU_CURSOR_PENDING;
    }
    if (!vc->gfx.cursor_gpu) {
        vc->gfx.cursor_gpu = lightning_cursor_gpu_new();
        if (!vc->gfx.cursor_gpu) {
            return QEMU_CURSOR_REJECTED;
        }
    }
    if (!gd_gpu_frame_clock_install(vc)) {
        return QEMU_CURSOR_PENDING;
    }
    lightning_cursor_gpu_move(vc->gfx.cursor_gpu, vc->gfx.cursor_hotspot_x, vc->gfx.cursor_hotspot_y);
    result = lightning_cursor_gpu_prepare(vc->gfx.cursor_gpu, receipt, visible,
                c->width, c->height, c->hot_x, c->hot_y, c->data, (size_t)c->width * c->height);
    LightningCursorGpuDiagnostics diagnostics;
    if (lightning_cursor_gpu_diagnostics(vc->gfx.cursor_gpu, &diagnostics)) {
        if (diagnostics.preexisting_gl_error && !vc->gfx.cursor_incoming_error_reported) {
            vc->gfx.cursor_incoming_error_reported = true;
            warn_report("Lightning cursor incoming GL error=0x%x before initialization; own-error=0x%x version=%u desktop=%d renderer=%s",
                diagnostics.preexisting_gl_error, diagnostics.gl_error, diagnostics.gl_version,
                diagnostics.desktop_gl, diagnostics.renderer);
        }
        if (result != LIGHTNING_CURSOR_GPU_READY && result != LIGHTNING_CURSOR_GPU_PENDING &&
            !vc->gfx.cursor_backend_reported) {
            vc->gfx.cursor_backend_reported = true;
            warn_report("Lightning cursor GPU failure: result=%d stage=%u gl-area=%d version=%u desktop=%d egl-context=%d incoming=0x%x own-error=0x%x egl-error=0x%x renderer=%s",
                result, diagnostics.failure_stage, gtk_use_gl_area, diagnostics.gl_version,
                diagnostics.desktop_gl, diagnostics.egl_context, diagnostics.preexisting_gl_error,
                diagnostics.gl_error, diagnostics.egl_error, diagnostics.renderer);
        }
    }
    vc->gfx.cursor_fb.texture = lightning_cursor_gpu_texture(vc->gfx.cursor_gpu);
    vc->gfx.cursor_fb.delete_texture = false;
    if (result == LIGHTNING_CURSOR_GPU_PENDING) {
        gd_cursor_gpu_queue(vc);
        if (!vc->gfx.cursor_gpu_poll && gtk_widget_get_mapped(vc->gfx.drawing_area)) {
            vc->gfx.cursor_gpu_poll = g_timeout_add(16, gd_cursor_gpu_poll, vc);
        }
        return QEMU_CURSOR_PENDING;
    }
    if (vc->gfx.cursor_gpu_poll) {
        g_source_remove(vc->gfx.cursor_gpu_poll);
        vc->gfx.cursor_gpu_poll = 0;
    }
    return result == LIGHTNING_CURSOR_GPU_READY ? QEMU_CURSOR_READY : QEMU_CURSOR_REJECTED;
#else
    return visible ? QEMU_CURSOR_REJECTED : QEMU_CURSOR_READY;
#endif
}

static void gd_cursor_replay(GtkWidget *widget, gpointer opaque)
{
    VirtualConsole *vc = opaque;

    if (!vc->gfx.dcl.con) {
        return;
    }
    if (gtk_widget_get_mapped(widget)) {
        if (vc->gfx.gl_frame_serial) {
            gd_gl_frame_begin(&vc->gfx.dcl, vc->gfx.gl_frame_serial);
        } else {
            qemu_console_gl_frame_replay(vc->gfx.dcl.con);
        }
    }
    if (!qemu_console_cursor_retry(vc->gfx.dcl.con)) {
        QEMUCursor *cursor = qemu_console_get_cursor(vc->gfx.dcl.con);

        if (cursor) {
            gd_cursor_define(&vc->gfx.dcl, cursor);
        }
    }
}

static void gd_cursor_size_changed(GtkWidget *widget, GtkAllocation *allocation, gpointer opaque)
{
    VirtualConsole *vc = opaque;

    if (vc->gfx.cursor_window != gtk_widget_get_window(widget) ||
        vc->gfx.cursor_scale_x != vc->gfx.scale_x ||
        vc->gfx.cursor_scale_y != vc->gfx.scale_y ||
        vc->gfx.cursor_device_scale != gtk_widget_get_scale_factor(widget)) {
        gd_cursor_replay(widget, opaque);
    }
}

static void gd_cursor_scale_changed(GtkWidget *widget, GParamSpec *property, gpointer opaque)
{
    gd_cursor_replay(widget, opaque);
}
#endif

static void gd_switch(DisplayChangeListener *dcl,
                      DisplaySurface *surface)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);
    bool resized = true;

    trace_gd_switch(vc->label, surface_width(surface), surface_height(surface));

    if (vc->gfx.surface) {
        cairo_surface_destroy(vc->gfx.surface);
        vc->gfx.surface = NULL;
    }
    if (vc->gfx.convert) {
        pixman_image_unref(vc->gfx.convert);
        vc->gfx.convert = NULL;
    }

    if (vc->gfx.ds &&
        surface_width(vc->gfx.ds) == surface_width(surface) &&
        surface_height(vc->gfx.ds) == surface_height(surface)) {
        resized = false;
    }
    vc->gfx.ds = surface;

    if (surface_format(surface) == PIXMAN_x8r8g8b8) {
        /*
         * PIXMAN_x8r8g8b8 == CAIRO_FORMAT_RGB24
         *
         * No need to convert, use surface directly.  Should be the
         * common case as this is qemu_default_pixelformat(32) too.
         */
        vc->gfx.surface = cairo_image_surface_create_for_data
            (surface_data(surface),
             CAIRO_FORMAT_RGB24,
             surface_width(surface),
             surface_height(surface),
             surface_stride(surface));
    } else {
        /* Must convert surface, use pixman to do it. */
        vc->gfx.convert = pixman_image_create_bits(PIXMAN_x8r8g8b8,
                                                   surface_width(surface),
                                                   surface_height(surface),
                                                   NULL, 0);
        vc->gfx.surface = cairo_image_surface_create_for_data
            ((void *)pixman_image_get_data(vc->gfx.convert),
             CAIRO_FORMAT_RGB24,
             pixman_image_get_width(vc->gfx.convert),
             pixman_image_get_height(vc->gfx.convert),
             pixman_image_get_stride(vc->gfx.convert));
        pixman_image_composite(PIXMAN_OP_SRC, vc->gfx.ds->image,
                               NULL, vc->gfx.convert,
                               0, 0, 0, 0, 0, 0,
                               pixman_image_get_width(vc->gfx.convert),
                               pixman_image_get_height(vc->gfx.convert));
    }

    if (resized) {
        gd_update_windowsize(vc);
    } else {
        gd_update_full_redraw(vc);
    }
}

static const DisplayChangeListenerOps dcl_ops = {
    .dpy_name             = "gtk",
    .dpy_gfx_update       = gd_update,
    .dpy_gfx_switch       = gd_switch,
    .dpy_gfx_check_format = qemu_pixman_check_format,
    .dpy_refresh          = gd_refresh,
    .dpy_mouse_set        = gd_mouse_set,
    .dpy_cursor_define    = gd_cursor_define,
#if defined(CONFIG_LIGHTNING)
    .dpy_cursor_define_checked = gd_cursor_define_checked,
#endif
};


#if defined(CONFIG_OPENGL)

static bool gd_has_dmabuf(DisplayChangeListener *dcl)
{
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);

    if (gtk_use_gl_area && !gtk_widget_get_realized(vc->gfx.drawing_area)) {
        /* FIXME: Assume it will work, actual check done after realize */
        /* fixing this would require delaying listener registration */
        return true;
    }

    return vc->gfx.has_dmabuf;
}

static void gd_gl_release_dmabuf(DisplayChangeListener *dcl,
                                 QemuDmaBuf *dmabuf)
{
#ifdef CONFIG_GBM
    VirtualConsole *vc = container_of(dcl, VirtualConsole, gfx.dcl);

    egl_dmabuf_release_texture(dmabuf);
    if (vc->gfx.guest_fb.dmabuf == dmabuf) {
        vc->gfx.guest_fb.dmabuf = NULL;
    }
#endif
}

void gd_hw_gl_flushed(void *vcon)
{
    VirtualConsole *vc = vcon;
    QemuDmaBuf *dmabuf = vc->gfx.guest_fb.dmabuf;
    int fence_fd;

    fence_fd = qemu_dmabuf_get_fence_fd(dmabuf);
    if (fence_fd >= 0) {
        qemu_set_fd_handler(fence_fd, NULL, NULL, NULL);
        close(fence_fd);
        qemu_dmabuf_set_fence_fd(dmabuf, -1);
        qemu_console_hw_gl_block(vc->gfx.dcl.con, false);
    }
}

/** DisplayState Callbacks (opengl version) **/

static const DisplayChangeListenerOps dcl_gl_area_ops = {
    .dpy_name             = "gtk-egl",
    .dpy_gfx_update       = gd_gl_area_update,
    .dpy_gfx_switch       = gd_gl_area_switch,
    .dpy_gfx_check_format = console_gl_check_format,
    .dpy_refresh          = gd_gl_area_refresh,
    .dpy_mouse_set        = gd_mouse_set,
    .dpy_cursor_define    = gd_cursor_define,
#if defined(CONFIG_LIGHTNING)
    .dpy_cursor_define_checked = gd_cursor_define_checked,
    .dpy_gl_frame_begin      = gd_gl_frame_begin,
    .dpy_gl_frame_clock      = gd_gl_frame_clock,
    .dpy_gl_frame_visible    = gd_gl_frame_visible,
#endif

    .dpy_gl_scanout_texture  = gd_gl_area_scanout_texture,
    .dpy_gl_texture_shared   = gd_gl_area_texture_shared,
    .dpy_gl_texture_retire   = gd_gl_area_texture_retire,
    .dpy_gl_scanout_disable  = gd_gl_area_scanout_disable,
    .dpy_gl_update           = gd_gl_area_scanout_flush,
    .dpy_gl_scanout_dmabuf   = gd_gl_area_scanout_dmabuf,
    .dpy_gl_release_dmabuf   = gd_gl_release_dmabuf,
    .dpy_has_dmabuf          = gd_has_dmabuf,
};

static bool
gd_gl_area_is_compatible_dcl(DisplayGLCtx *dgc,
                             DisplayChangeListener *dcl)
{
    return dcl->ops == &dcl_gl_area_ops;
}

static const DisplayGLCtxOps gl_area_ctx_ops = {
    .dpy_gl_ctx_is_compatible_dcl = gd_gl_area_is_compatible_dcl,
    .dpy_gl_ctx_create       = gd_gl_area_create_context,
    .dpy_gl_ctx_destroy      = gd_gl_area_destroy_context,
    .dpy_gl_ctx_make_current = gd_gl_area_make_current,
};

#ifdef CONFIG_X11
static const DisplayChangeListenerOps dcl_egl_ops = {
    .dpy_name             = "gtk-egl",
    .dpy_gfx_update       = gd_egl_update,
    .dpy_gfx_switch       = gd_egl_switch,
    .dpy_gfx_check_format = console_gl_check_format,
    .dpy_refresh          = gd_egl_refresh,
    .dpy_mouse_set        = gd_mouse_set,
    .dpy_cursor_define    = gd_cursor_define,
#if defined(CONFIG_LIGHTNING)
    .dpy_cursor_define_checked = gd_cursor_define_checked,
    .dpy_gl_frame_begin      = gd_gl_frame_begin,
    .dpy_gl_frame_clock      = gd_gl_frame_clock,
    .dpy_gl_frame_visible    = gd_gl_frame_visible,
#endif

    .dpy_gl_scanout_disable  = gd_egl_scanout_disable,
    .dpy_gl_scanout_texture  = gd_egl_scanout_texture,
    .dpy_gl_texture_shared   = gd_egl_texture_shared,
    .dpy_gl_texture_retire   = gd_egl_texture_retire,
    .dpy_gl_scanout_dmabuf   = gd_egl_scanout_dmabuf,
    .dpy_gl_cursor_dmabuf    = gd_egl_cursor_dmabuf,
    .dpy_gl_cursor_position  = gd_egl_cursor_position,
    .dpy_gl_update           = gd_egl_flush,
    .dpy_gl_release_dmabuf   = gd_gl_release_dmabuf,
    .dpy_has_dmabuf          = gd_has_dmabuf,
};

static bool
gd_egl_is_compatible_dcl(DisplayGLCtx *dgc,
                         DisplayChangeListener *dcl)
{
    return dcl->ops == &dcl_egl_ops;
}

static const DisplayGLCtxOps egl_ctx_ops = {
    .dpy_gl_ctx_is_compatible_dcl = gd_egl_is_compatible_dcl,
    .dpy_gl_ctx_create       = gd_egl_create_context,
    .dpy_gl_ctx_destroy      = qemu_egl_destroy_context,
    .dpy_gl_ctx_make_current = gd_egl_make_current,
};
#endif

#endif /* CONFIG_OPENGL */

/** QEMU Events **/

static void gd_change_runstate(void *opaque, bool running, RunState state)
{
    GtkDisplayState *s = opaque;

    gd_update_caption(s);
}

static void gd_release_pointer(GtkDisplayState *s)
{
    if (!s->ptr_owner->window && gd_is_grab_active(s)) {
        gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->grab_item),
                                       FALSE);
    } else {
        gd_ungrab_pointer(s);
    }
}

static void gd_mouse_mode_change(Notifier *notify, void *data)
{
    GtkDisplayState *s;
    int i;

    s = container_of(notify, GtkDisplayState, mouse_mode_notifier);
    s->last_set = FALSE;
    /* A Wayland capture is specific to the pointer mode. */
    if (s->ptr_owner &&
        (qemu_input_is_absolute(s->ptr_owner->gfx.dcl.con) ||
         gd_display_is_wayland(
             gtk_widget_get_display(s->ptr_owner->gfx.drawing_area)))) {
        gd_release_pointer(s);
    }
    for (i = 0; i < s->vcs->len; i++) {
        VirtualConsole *vc = g_ptr_array_index(s->vcs, i);
        gd_update_cursor(vc);
    }
}

/** GTK Events **/

static gboolean gd_window_close(GtkWidget *widget, GdkEvent *event,
                                void *opaque)
{
    GtkDisplayState *s = opaque;
    bool allow_close = true;

    if (s->opts->has_window_close && !s->opts->window_close) {
        allow_close = false;
    }

    if (allow_close) {
        qmp_quit(NULL);
    }

    return TRUE;
}

static void gd_set_ui_refresh_rate(VirtualConsole *vc, int refresh_rate)
{
    QemuUIInfo info;

    if (!qemu_console_ui_info_supported(vc->gfx.dcl.con)) {
        return;
    }

    info = *qemu_console_get_ui_info(vc->gfx.dcl.con);
    info.refresh_rate = refresh_rate;
    qemu_console_set_ui_info(vc->gfx.dcl.con, &info, true);
}

static void gd_set_ui_size(VirtualConsole *vc, gint width, gint height)
{
    QemuUIInfo info;

    if (!qemu_console_ui_info_supported(vc->gfx.dcl.con)) {
        return;
    }

    info = *qemu_console_get_ui_info(vc->gfx.dcl.con);
    info.width = width;
    info.height = height;
    qemu_console_set_ui_info(vc->gfx.dcl.con, &info, true);
}

#if defined(CONFIG_OPENGL)

static gboolean gd_render_event(GtkGLArea *area, GdkGLContext *context,
                                void *opaque)
{
    VirtualConsole *vc = opaque;

    if (vc->gfx.gls) {
        gd_gl_area_draw(vc);
    }
    return TRUE;
}

static void gd_resize_event(GtkGLArea *area,
                            gint width, gint height, gpointer opaque)
{
    VirtualConsole *vc = opaque;
    double pw = width, ph = height;
    double sx = vc->gfx.scale_x, sy = vc->gfx.scale_y;
    GdkWindow *window = gtk_widget_get_window(GTK_WIDGET(area));
    const int gs = gdk_window_get_scale_factor(window);

    if (!vc->s->free_scale && !vc->s->full_screen) {
        pw /= sx;
        ph /= sy;
    }

    /**
     * width and height here are in pixel coordinate, so we must divide it
     * by global window scale (gs)
     */
    gd_set_ui_size(vc, pw / gs, ph / gs);
}

#endif

void gd_update_monitor_refresh_rate(VirtualConsole *vc, GtkWidget *widget)
{
#ifdef GDK_VERSION_3_22
    GdkWindow *win = gtk_widget_get_window(widget);
    int refresh_rate;

    if (win) {
        GdkDisplay *dpy = gtk_widget_get_display(widget);
        GdkMonitor *monitor = gdk_display_get_monitor_at_window(dpy, win);
        refresh_rate = gdk_monitor_get_refresh_rate(monitor); /* [mHz] */
    } else {
        refresh_rate = 0;
    }

    gd_set_ui_refresh_rate(vc, refresh_rate);

    /* T = 1 / f = 1 [s*Hz] / f = 1000*1000 [ms*mHz] / f */
    vc->gfx.dcl.update_interval = refresh_rate ?
        MIN(1000 * 1000 / refresh_rate, GUI_REFRESH_INTERVAL_DEFAULT) :
        GUI_REFRESH_INTERVAL_DEFAULT;
#endif
}

void gd_update_scale(VirtualConsole *vc, int ww, int wh, int fbw, int fbh)
{
#if defined(CONFIG_LIGHTNING)
    double previous_x, previous_y;
#endif
    if (!vc) {
        return;
    }
#if defined(CONFIG_LIGHTNING)
    previous_x = vc->gfx.scale_x;
    previous_y = vc->gfx.scale_y;
#endif

    if (vc->s->full_screen) {
        vc->gfx.scale_x = (double)ww / fbw;
        vc->gfx.scale_y = (double)wh / fbh;
    } else if (vc->s->free_scale) {
        double sx, sy;

        sx = (double)ww / fbw;
        sy = (double)wh / fbh;
        if (vc->s->keep_aspect_ratio) {
            vc->gfx.scale_x = vc->gfx.scale_y = MIN(sx, sy);
        } else {
            vc->gfx.scale_x = sx;
            vc->gfx.scale_y = sy;
        }
    }
#if defined(CONFIG_LIGHTNING)
    if (previous_x != vc->gfx.scale_x || previous_y != vc->gfx.scale_y) {
        gd_cursor_replay(vc->gfx.drawing_area, vc);
    }
#endif
}
/**
 * DOC: Coordinate handling.
 *
 * We are coping with sizes and positions in various coordinates and the
 * handling of these coordinates is somewhat confusing. It would benefit us
 * all if we define these coordinates explicitly and clearly. Besides, it's
 * also helpful to follow the same naming convention for variables
 * representing values in different coordinates.
 *
 * I. Definitions
 *
 * - (guest) buffer coordinate: this is the coordinates that the guest will
 *   see. The x/y offsets and width/height specified in commands sent by
 *   guest is basically in buffer coordinate.
 *
 * - (host) pixel coordinate: this is the coordinate in pixel level on the
 *   host destop. A window/widget of width 300 in pixel coordinate means it
 *   occupies 300 pixels horizontally.
 *
 * - (host) logical window coordinate: the existence of global scaling
 *   factor in desktop level makes this kind of coordinate play a role. It
 *   always holds that (logical window size) * (global scale factor) =
 *   (pixel size).
 *
 * - global scale factor: this is specified in desktop level and is
 *   typically invariant during the life cycle of the process. Users with
 *   high-DPI monitors might set this scale, for example, to 2, in order to
 *   make the UI look larger.
 *
 * - zooming scale: this can be freely controlled by the QEMU user to zoom
 *   in/out the guest content.
 *
 * II. Representation
 *
 * We'd like to use consistent representation for variables in different
 * coordinates:
 * - buffer coordinate: prefix fb
 * - pixel coordinate: prefix p
 * - logical window coordinate: prefix w
 *
 * For scales:
 * - global scale factor: prefix gs
 * - zooming scale: prefix scale/s
 *
 * Example: fbw, pw, ww for width in different coordinates
 *
 * III. Equation
 *
 * - fbw * gs * scale_x = pw
 * - pw = gs * ww
 *
 * Consequently we have
 *
 * - fbw * scale_x = ww
 *
 * Example: assuming we are running QEMU on a 3840x2160 screen and have set
 * global scaling factor to 2, if the guest buffer size is 1920x1080 and the
 * zooming scale is 0.5, then we have:
 * - fbw = 1920, fbh = 1080
 * - pw  = 1920, ph  = 1080
 * - ww  = 960,  wh  = 540
 * A bonus of this configuration is that we can achieve pixel to pixel
 * presentation of the guest content.
 */

static gboolean gd_draw_event(GtkWidget *widget, cairo_t *cr, void *opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;
    int wx_offset, wy_offset;
    int ww_widget, wh_widget, ww_surface, wh_surface;
    int fbw, fbh;

#if defined(CONFIG_OPENGL)
    if (vc->gfx.gls) {
        if (gtk_use_gl_area) {
            /* invoke render callback please */
            return FALSE;
        } else {
#ifdef CONFIG_X11
            gd_egl_draw(vc);
            return TRUE;
#else
            abort();
#endif
        }
    }
#endif

    if (!gtk_widget_get_realized(widget)) {
        return FALSE;
    }
    if (!vc->gfx.ds) {
        return FALSE;
    }
    if (!vc->gfx.surface) {
        return FALSE;
    }

    gd_update_monitor_refresh_rate(vc, vc->window ? vc->window : s->window);

    fbw = surface_width(vc->gfx.ds);
    fbh = surface_height(vc->gfx.ds);

    ww_widget = gdk_window_get_width(gtk_widget_get_window(widget));
    wh_widget = gdk_window_get_height(gtk_widget_get_window(widget));

    gd_update_scale(vc, ww_widget, wh_widget, fbw, fbh);

    ww_surface = fbw * vc->gfx.scale_x;
    wh_surface = fbh * vc->gfx.scale_y;

    wx_offset = wy_offset = 0;
    if (ww_widget > ww_surface) {
        wx_offset = (ww_widget - ww_surface) / 2;
    }
    if (wh_widget > wh_surface) {
        wy_offset = (wh_widget - wh_surface) / 2;
    }

    cairo_rectangle(cr, 0, 0, ww_widget, wh_widget);

    /* Optionally cut out the inner area where the pixmap
       will be drawn. This avoids 'flashing' since we're
       not double-buffering. Note we're using the undocumented
       behaviour of drawing the rectangle from right to left
       to cut out the whole */
    cairo_rectangle(cr, wx_offset + ww_surface, wy_offset,
                    -1 * ww_surface, wh_surface);
    cairo_fill(cr);

    cairo_scale(cr, vc->gfx.scale_x, vc->gfx.scale_y);
    cairo_set_source_surface(cr, vc->gfx.surface,
                             wx_offset / vc->gfx.scale_x,
                             wy_offset / vc->gfx.scale_y);
    cairo_paint(cr);

    return TRUE;
}

static gboolean gd_motion_event(GtkWidget *widget, GdkEventMotion *motion,
                                void *opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;
    int fbx, fby;
    int wx_offset, wy_offset;
    int wh_surface, ww_surface;
    int ww_widget, wh_widget;
    int canvas_width = gd_guest_width(vc);
    int canvas_height = gd_guest_height(vc);
    bool absolute = qemu_input_is_absolute(vc->gfx.dcl.con);
    bool wayland = gd_display_is_wayland(gtk_widget_get_display(widget));

    /* Captured relative motion arrives directly from the Wayland seat. */
    if ((!absolute && wayland) || canvas_width <= 0 || canvas_height <= 0) {
        return TRUE;
    }

    ww_surface = canvas_width * vc->gfx.scale_x;
    wh_surface = canvas_height * vc->gfx.scale_y;
    ww_widget = gtk_widget_get_allocated_width(widget);
    wh_widget = gtk_widget_get_allocated_height(widget);

    /*
     * `widget` may not have the same size with the frame buffer.
     * In such cases, some paddings are needed around the `vc`.
     * To achieve that, `vc` will be displayed at (mx, my)
     * so that it is displayed at the center of the widget.
     */
    wx_offset = wy_offset = 0;
    if (ww_widget > ww_surface) {
        wx_offset = (ww_widget - ww_surface) / 2;
    }
    if (wh_widget > wh_surface) {
        wy_offset = (wh_widget - wh_surface) / 2;
    }

    /*
     * `motion` is reported in `widget` coordinates
     * so translating it to the coordinates in `vc`.
     */
#if defined(CONFIG_LIGHTNING)
    if (qemu_console_cursor_managed(vc->gfx.dcl.con)) {
        if (!lightning_cursor_canvas_point(motion->x, motion->y, canvas_width, canvas_height,
                ww_widget, wh_widget, vc->gfx.scale_x, vc->gfx.scale_y, &fbx, &fby)) {
            return TRUE;
        }
    } else
#endif
    {
        fbx = (motion->x - wx_offset) / vc->gfx.scale_x;
        fby = (motion->y - wy_offset) / vc->gfx.scale_y;
    }

    trace_gd_motion_event(ww_widget, wh_widget,
                          gtk_widget_get_scale_factor(widget), fbx, fby);

    if (absolute) {
        if (wayland && s->ptr_owner == vc) {
            /* The captured pointer can reach the letterbox around the guest. */
            fbx = CLAMP(fbx, 0, canvas_width - 1);
            fby = CLAMP(fby, 0, canvas_height - 1);
        } else if (fbx < 0 || fby < 0 ||
                   fbx >= canvas_width || fby >= canvas_height) {
            return TRUE;
        }
        qemu_input_queue_abs(vc->gfx.dcl.con, INPUT_AXIS_X, fbx,
                             0, canvas_width);
        qemu_input_queue_abs(vc->gfx.dcl.con, INPUT_AXIS_Y, fby,
                             0, canvas_height);
        qemu_input_event_sync();
    } else if (s->last_set && s->ptr_owner == vc) {
        qemu_input_queue_rel(vc->gfx.dcl.con, INPUT_AXIS_X, fbx - s->last_x);
        qemu_input_queue_rel(vc->gfx.dcl.con, INPUT_AXIS_Y, fby - s->last_y);
        qemu_input_event_sync();
    }
    s->last_x = fbx;
    s->last_y = fby;
    s->last_set = TRUE;

    if (!absolute && s->ptr_owner == vc) {
        GdkScreen *screen = gtk_widget_get_screen(vc->gfx.drawing_area);
        GdkDisplay *dpy = gtk_widget_get_display(widget);
        GdkWindow *win = gtk_widget_get_window(widget);
        GdkMonitor *monitor = gdk_display_get_monitor_at_window(dpy, win);
        GdkRectangle geometry;

        int xr = (int)motion->x_root;
        int yr = (int)motion->y_root;

        gdk_monitor_get_geometry(monitor, &geometry);

        /* In relative mode check to see if client pointer hit
         * one of the monitor edges, and if so move it back to the
         * center of the monitor. This is important because the pointer
         * in the server doesn't correspond 1-for-1, and so
         * may still be only half way across the screen. Without
         * this warp, the server pointer would thus appear to hit
         * an invisible wall */
        if (xr <= geometry.x || xr - geometry.x >= geometry.width - 1 ||
            yr <= geometry.y || yr - geometry.y >= geometry.height - 1) {
            GdkDevice *dev = gdk_event_get_device((GdkEvent *)motion);
            xr = geometry.x + geometry.width / 2;
            yr = geometry.y + geometry.height / 2;

            gdk_device_warp(dev, screen, xr, yr);
            s->last_set = FALSE;
            return FALSE;
        }
    }
    return TRUE;
}

static GtkDisplayState *gtk_display_state;

/* The guest helper polls this state over the manager's local QMP connection.
 * Paths originate only from a GTK file drop or from the manager's received files. */
typedef struct GtkFileDrag {
    VirtualConsole *vc;
    GdkEvent *press;
    char **export_uris;
    GQueue drops;
    gint64 last_poll;
} GtkFileDrag;

static const GtkTargetEntry file_target = { (gchar *)"text/uri-list", 0, 0 };

static void gd_file_drag_free(gpointer data)
{
    GtkFileDrag *d = data;
    g_clear_pointer(&d->press, gdk_event_free);
    g_strfreev(d->export_uris);
    g_queue_clear_full(&d->drops, (GDestroyNotify)qapi_free_LightningFileDrag);
    g_free(d);
}

static gboolean gd_file_drop(GtkWidget *w, GdkDragContext *ctx, gint x, gint y,
                             guint time, gpointer opaque)
{
    GtkFileDrag *d = opaque;
    GdkAtom type = gtk_drag_dest_find_target(w, ctx, NULL);
    if (type == GDK_NONE || g_get_monotonic_time() - d->last_poll > 5 * G_USEC_PER_SEC) {
        gtk_drag_finish(ctx, FALSE, FALSE, time);
    } else {
        gtk_drag_get_data(w, ctx, type, time);
    }
    return TRUE;
}

static void gd_file_received(GtkWidget *w, GdkDragContext *ctx, gint x, gint y,
                             GtkSelectionData *sel, guint info, guint time, gpointer opaque)
{
    GtkFileDrag *d = opaque;
    VirtualConsole *vc = d->vc;
    int width = gd_guest_width(vc), height = gd_guest_height(vc);
    double sx = vc->gfx.scale_x, sy = vc->gfx.scale_y;
    double px = x - MAX(0.0, (gtk_widget_get_allocated_width(w) - width * sx) / 2);
    double py = y - MAX(0.0, (gtk_widget_get_allocated_height(w) - height * sy) / 2);
    g_auto(GStrv) uris = gtk_selection_data_get_uris(sel);
    g_autoptr(LightningFileDrag) drop = g_new0(LightningFileDrag, 1);
    strList **tail = &drop->paths;
    bool ok = uris && uris[0] && g_strv_length(uris) <= 128 && d->drops.length < 128 &&
              g_get_monotonic_time() - d->last_poll <= 5 * G_USEC_PER_SEC &&
              px >= 0 && py >= 0 && px < width * sx && py < height * sy;
    for (int i = 0; ok && uris[i]; i++) {
        g_autoptr(GFile) file = g_file_new_for_uri(uris[i]);
        g_autofree char *path = g_file_get_path(file);
        ok = path && g_utf8_validate(path, -1, NULL) && g_file_test(path, G_FILE_TEST_IS_REGULAR);
        if (ok) {
            QAPI_LIST_APPEND(tail, g_steal_pointer(&path));
        }
    }
    if (ok) {
        drop->x = MIN(65535.0, px / sx * 65535 / MAX(1, width - 1));
        drop->y = MIN(65535.0, py / sy * 65535 / MAX(1, height - 1));
        g_queue_push_tail(&d->drops, g_steal_pointer(&drop));
    }
    gtk_drag_finish(ctx, ok, FALSE, time);
}

static void gd_file_export(GtkWidget *w, GdkDragContext *ctx, GtkSelectionData *sel,
                           guint info, guint time, gpointer opaque)
{
    GtkFileDrag *d = opaque;
    if (d->export_uris) {
        gtk_selection_data_set_uris(sel, d->export_uris);
    }
}

static void gd_file_export_end(GtkWidget *w, GdkDragContext *ctx, gpointer opaque)
{
    GtkFileDrag *d = opaque;
    g_clear_pointer(&d->export_uris, g_strfreev);
}

static LightningFileDrag *gd_file_drag_poll(strList *offer)
{
    VirtualConsole *vc = gd_vc_find_current(gtk_display_state);
    if (!vc || vc->type != GD_VC_GFX) {
        return g_new0(LightningFileDrag, 1);
    }
    GtkWidget *w = vc->gfx.drawing_area;
    GtkFileDrag *d = g_object_get_data(G_OBJECT(w), "lightning-file-drag");
    if (!d) {
        d = g_new0(GtkFileDrag, 1);
        d->vc = vc;
        g_object_set_data_full(G_OBJECT(w), "lightning-file-drag", d, gd_file_drag_free);
        gtk_drag_dest_set(w, GTK_DEST_DEFAULT_MOTION | GTK_DEST_DEFAULT_HIGHLIGHT,
                          &file_target, 1, GDK_ACTION_COPY);
        g_signal_connect(w, "drag-drop", G_CALLBACK(gd_file_drop), d);
        g_signal_connect(w, "drag-data-received", G_CALLBACK(gd_file_received), d);
        g_signal_connect(w, "drag-data-get", G_CALLBACK(gd_file_export), d);
        g_signal_connect(w, "drag-end", G_CALLBACK(gd_file_export_end), d);
    }
    d->last_poll = g_get_monotonic_time();
    LightningFileDrag *reply = g_queue_pop_head(&d->drops);
    if (!reply) {
        reply = g_new0(LightningFileDrag, 1);
    }
    if (d->press && gtk_widget_get_window(w)) {
        GdkModifierType buttons = 0;
        GdkDevice *pointer = gdk_event_get_device(d->press);
        if (pointer) {
            gdk_window_get_device_position(gtk_widget_get_window(w), pointer, NULL, NULL, &buttons);
        }
        if (!(buttons & GDK_BUTTON1_MASK)) {
            g_clear_pointer(&d->press, gdk_event_free);
        }
    }
    reply->armed = d->press != NULL;
    if (reply->armed && offer && !d->export_uris) {
        g_autoptr(GPtrArray) uris = g_ptr_array_new_with_free_func(g_free);
        for (; offer; offer = offer->next) {
            char *uri = g_filename_to_uri(offer->value, NULL, NULL);
            if (!uri || uris->len == 128) {
                g_free(uri);
                return reply;
            }
            g_ptr_array_add(uris, uri);
        }
        g_ptr_array_add(uris, NULL);
        d->export_uris = (char **)g_ptr_array_free(g_steal_pointer(&uris), FALSE);
        GtkTargetList *targets = gtk_target_list_new(&file_target, 1);
        qemu_input_queue_btn(vc->gfx.dcl.con, INPUT_BUTTON_LEFT, false);
        qemu_input_event_sync();
        if (vc->s->ptr_owner == vc) {
            gd_ungrab_pointer(vc->s);
        }
        if (vc->s->kbd_owner == vc) {
            gd_ungrab_keyboard(vc->s);
        }
        if (!gtk_drag_begin_with_coordinates(w, targets, GDK_ACTION_COPY, 1, d->press, -1, -1)) {
            g_clear_pointer(&d->export_uris, g_strfreev);
        }
        gtk_target_list_unref(targets);
        g_clear_pointer(&d->press, gdk_event_free);
        reply->armed = false;
    }
    return reply;
}

static gboolean gd_button_event(GtkWidget *widget, GdkEventButton *button,
                                void *opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;
    InputButton btn;

    GtkFileDrag *drag = g_object_get_data(G_OBJECT(widget), "lightning-file-drag");
    if (drag && button->button == 1) {
        g_clear_pointer(&drag->press, gdk_event_free);
        if (button->type == GDK_BUTTON_PRESS) {
            drag->press = gdk_event_copy((GdkEvent *)button);
        }
    }

    if (button->button == 1 && button->type == GDK_BUTTON_PRESS &&
        gd_grab_on_focus(s)) {
        vc->focus_grab_suspended = false;
        gtk_widget_grab_focus(widget);
    }
    if (button->button == 1 && button->type == GDK_BUTTON_RELEASE) {
        /* Retry if a temporary GTK/menu grab prevented focus-time capture. */
        gd_capture_focused_keyboard(vc);
    }

    /* implicitly grab the input at the first click in the relative mode */
    if (button->button == 1 && button->type == GDK_BUTTON_PRESS &&
        !qemu_input_is_absolute(vc->gfx.dcl.con) && s->ptr_owner != vc) {
        if (!vc->window) {
            gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->grab_item),
                                           TRUE);
        } else {
            gd_grab_pointer(vc, "relative-mode-click");
        }
        return TRUE;
    }

    if (button->button == 1) {
        btn = INPUT_BUTTON_LEFT;
    } else if (button->button == 2) {
        btn = INPUT_BUTTON_MIDDLE;
    } else if (button->button == 3) {
        btn = INPUT_BUTTON_RIGHT;
    } else if (button->button == 8) {
        btn = INPUT_BUTTON_SIDE;
    } else if (button->button == 9) {
        btn = INPUT_BUTTON_EXTRA;
    } else {
        return TRUE;
    }

    if (button->type == GDK_2BUTTON_PRESS || button->type == GDK_3BUTTON_PRESS) {
        return TRUE;
    }

    qemu_input_queue_btn(vc->gfx.dcl.con, btn,
                         button->type == GDK_BUTTON_PRESS);
    qemu_input_event_sync();
    return TRUE;
}

static gboolean gd_scroll_event(GtkWidget *widget, GdkEventScroll *scroll,
                                void *opaque)
{
    VirtualConsole *vc = opaque;
    InputButton btn_vertical;
    InputButton btn_horizontal;
    bool has_vertical = false;
    bool has_horizontal = false;

    if (scroll->direction == GDK_SCROLL_UP) {
        btn_vertical = INPUT_BUTTON_WHEEL_UP;
        has_vertical = true;
    } else if (scroll->direction == GDK_SCROLL_DOWN) {
        btn_vertical = INPUT_BUTTON_WHEEL_DOWN;
        has_vertical = true;
    } else if (scroll->direction == GDK_SCROLL_LEFT) {
        btn_horizontal = INPUT_BUTTON_WHEEL_LEFT;
        has_horizontal = true;
    } else if (scroll->direction == GDK_SCROLL_RIGHT) {
        btn_horizontal = INPUT_BUTTON_WHEEL_RIGHT;
        has_horizontal = true;
    } else if (scroll->direction == GDK_SCROLL_SMOOTH) {
        gdouble delta_x, delta_y;
        if (!gdk_event_get_scroll_deltas((GdkEvent *)scroll,
                                         &delta_x, &delta_y)) {
            return TRUE;
        }

        if (delta_y > 0) {
            btn_vertical = INPUT_BUTTON_WHEEL_DOWN;
            has_vertical = true;
        } else if (delta_y < 0) {
            btn_vertical = INPUT_BUTTON_WHEEL_UP;
            has_vertical = true;
        } else if (delta_x > 0) {
            btn_horizontal = INPUT_BUTTON_WHEEL_RIGHT;
            has_horizontal = true;
        } else if (delta_x < 0) {
            btn_horizontal = INPUT_BUTTON_WHEEL_LEFT;
            has_horizontal = true;
        } else {
            return TRUE;
        }
    } else {
        return TRUE;
    }

    if (has_vertical) {
        qemu_input_queue_btn(vc->gfx.dcl.con, btn_vertical, true);
        qemu_input_event_sync();
        qemu_input_queue_btn(vc->gfx.dcl.con, btn_vertical, false);
        qemu_input_event_sync();
    }

    if (has_horizontal) {
        qemu_input_queue_btn(vc->gfx.dcl.con, btn_horizontal, true);
        qemu_input_event_sync();
        qemu_input_queue_btn(vc->gfx.dcl.con, btn_horizontal, false);
        qemu_input_event_sync();
    }

    return TRUE;
}


static gboolean gd_touch_event(GtkWidget *widget, GdkEventTouch *touch,
                               void *opaque)
{
    VirtualConsole *vc = opaque;
    Error *err = NULL;
    uint64_t num_slot = GPOINTER_TO_UINT(touch->sequence);
    int type = -1;

    switch (touch->type) {
    case GDK_TOUCH_BEGIN:
        type = INPUT_MULTI_TOUCH_TYPE_BEGIN;
        break;
    case GDK_TOUCH_UPDATE:
        type = INPUT_MULTI_TOUCH_TYPE_UPDATE;
        break;
    case GDK_TOUCH_END:
    case GDK_TOUCH_CANCEL:
        type = INPUT_MULTI_TOUCH_TYPE_END;
        break;
    default:
        warn_report("gtk: unexpected touch event type");
        return FALSE;
    }

    qemu_input_touch_event(vc->gfx.dcl.con, touch_slots,
                           num_slot, gd_guest_width(vc),
                           gd_guest_height(vc), touch->x,
                           touch->y, type, &err);
    if (err) {
        warn_report_err(err);
    }
    return TRUE;
}

static const guint16 *gd_get_keymap(size_t *maplen, bool *xorgevdev)
{
    GdkDisplay *dpy = gdk_display_get_default();

    *maplen = 0;
    *xorgevdev = false;

#ifdef GDK_WINDOWING_X11
    if (GDK_IS_X11_DISPLAY(dpy)) {
        trace_gd_keymap_windowing("x11");
        return qemu_xkeymap_mapping_table(
            gdk_x11_display_get_xdisplay(dpy), maplen, xorgevdev);
    }
#endif

#ifdef GDK_WINDOWING_WAYLAND
    if (GDK_IS_WAYLAND_DISPLAY(dpy)) {
        trace_gd_keymap_windowing("wayland");
        *xorgevdev = true;
        return NULL;
    }
#endif

#ifdef GDK_WINDOWING_WIN32
    if (GDK_IS_WIN32_DISPLAY(dpy)) {
        trace_gd_keymap_windowing("win32");
        *maplen = qemu_input_map_atset1_to_linux_len;
        return qemu_input_map_atset1_to_linux;
    }
#endif

#ifdef GDK_WINDOWING_QUARTZ
    if (GDK_IS_QUARTZ_DISPLAY(dpy)) {
        trace_gd_keymap_windowing("quartz");
        *maplen = qemu_input_map_osx_to_linux_len;
        return qemu_input_map_osx_to_linux;
    }
#endif

#ifdef GDK_WINDOWING_BROADWAY
    if (GDK_IS_BROADWAY_DISPLAY(dpy)) {
        trace_gd_keymap_windowing("broadway");
        g_warning("experimental: using broadway, x11 virtual keysym\n"
                  "mapping - with very limited support. See also\n"
                  "https://bugzilla.gnome.org/show_bug.cgi?id=700105");
        *maplen = qemu_input_map_x11_to_linux_len;
        return qemu_input_map_x11_to_linux;
    }
#endif

    g_warning("Unsupported GDK Windowing platform.\n"
              "Disabling extended keycode tables.\n"
              "Please report to qemu-devel@nongnu.org\n"
              "including the following information:\n"
              "\n"
              "  - Operating system\n"
              "  - GDK Windowing system build\n");
    return NULL;
}


static unsigned int gd_map_keycode(int scancode)
{
    if (keycode_xorgevdev) {
        return scancode < 8 ? KEY_RESERVED : scancode - 8;
    }
    if (!keycode_map) {
        return 0;
    }
    if (scancode > keycode_maplen) {
        return 0;
    }

    return keycode_map[scancode];
}

static int gd_get_keycode(GdkEventKey *key)
{
#ifdef G_OS_WIN32
    int scancode = gdk_event_get_scancode((GdkEvent *)key);

    /* translate Windows native scancodes to atset1 keycodes */
    switch (scancode & (KF_EXTENDED | 0xff)) {
    case 0x145:     /* NUMLOCK */
        return scancode & 0xff;
    }

    return scancode & KF_EXTENDED ?
        0xe000 | (scancode & 0xff) : scancode & 0xff;

#else
    return key->hardware_keycode;
#endif
}

static gboolean gd_text_key_down(GtkWidget *widget,
                                 GdkEventKey *key, void *opaque)
{
    VirtualConsole *vc = opaque;
    QemuTextConsole *con = QEMU_TEXT_CONSOLE(vc->gfx.dcl.con);

    if (key->keyval == GDK_KEY_Delete) {
        qemu_text_console_put_linux(con, KEY_DELETE, false);
    } else if (key->length) {
        qemu_text_console_put_string(con, key->string, key->length);
    } else {
        unsigned int lnx = gd_map_keycode(gd_get_keycode(key));
        qemu_text_console_put_linux(con, lnx, false);
    }
    return TRUE;
}

/* Keep numeric keypad semantics consistent for Windows Alt-code input.
 * A host Num Lock change while the VM is unfocused never reaches the guest.
 * Synchronize before left Alt goes down, so editors receive VK_NUMPAD digits
 * instead of navigation keys. Preserve AltGr/Ctrl+Alt and ordinary lock keys.
 */
typedef struct GtkNumLockSync {
    bool pending;
    bool target;
} GtkNumLockSync;

static void gd_sync_numlock(VirtualConsole *vc, GdkEventKey *key,
                            unsigned int lnx)
{
    GtkNumLockSync *sync;
    GdkKeymap *keymap;
    bool guest, host;

    if (key->type != GDK_KEY_PRESS) {
        return;
    }
    sync = g_object_get_data(G_OBJECT(vc->gfx.drawing_area),
                             "qemu-numlock-sync");
    if (!sync) {
        sync = g_new0(GtkNumLockSync, 1);
        g_object_set_data_full(G_OBJECT(vc->gfx.drawing_area),
                               "qemu-numlock-sync", sync, g_free);
    }
    guest = qemu_input_get_leds_mask(vc->gfx.dcl.con) & QEMU_NUM_LOCK_LED;
    if (!sync->pending || guest == sync->target) {
        sync->target = guest;
        sync->pending = false;
    }
    if (lnx == KEY_NUMLOCK &&
        !qkbd_state_key_get(vc->gfx.kbd, KEY_NUMLOCK)) {
        sync->target = !sync->target;
        sync->pending = true;
        return;
    }
    if (lnx != KEY_LEFTALT ||
        qkbd_state_key_get(vc->gfx.kbd, KEY_LEFTALT) ||
        qkbd_state_modifier_get(vc->gfx.kbd, QKBD_MOD_CTRL) ||
        qkbd_state_modifier_get(vc->gfx.kbd, QKBD_MOD_ALTGR)) {
        return;
    }
    keymap = gdk_keymap_get_for_display(
        gtk_widget_get_display(vc->gfx.drawing_area));
    host = gdk_keymap_get_num_lock_state(keymap);
    if (sync->target != host) {
        qkbd_state_key_event(vc->gfx.kbd, KEY_NUMLOCK, true);
        qkbd_state_key_event(vc->gfx.kbd, KEY_NUMLOCK, false);
        /* The LED acknowledgement is asynchronous. Do not inject another
         * toggle when a second Alt code arrives before the guest replies.
         */
        sync->target = host;
        sync->pending = true;
    }
}

static gboolean gd_key_event(GtkWidget *widget, GdkEventKey *key, void *opaque)
{
    VirtualConsole *vc = opaque;
    int keycode;
    unsigned int lnx;

#ifdef G_OS_WIN32
    /* on windows, we ought to ignore the reserved key event? */
    if (key->hardware_keycode == 0xff)
        return false;

    if (!vc->s->kbd_owner) {
        if (key->hardware_keycode == VK_LWIN ||
            key->hardware_keycode == VK_RWIN) {
            return FALSE;
        }
    }
#endif

    if (key->keyval == GDK_KEY_Pause
#ifdef G_OS_WIN32
        /* for some reason GDK does not fill keyval for VK_PAUSE
         * See https://bugzilla.gnome.org/show_bug.cgi?id=769214
         */
        || key->hardware_keycode == VK_PAUSE
#endif
        ) {
        qkbd_state_key_event(vc->gfx.kbd, KEY_PAUSE,
                             key->type == GDK_KEY_PRESS);
        return TRUE;
    }

    keycode = gd_get_keycode(key);
    lnx = gd_map_keycode(keycode);
    gd_sync_numlock(vc, key, lnx);

    trace_gd_key_event(vc->label, keycode, lnx,
                       (key->type == GDK_KEY_PRESS) ? "down" : "up");

    qkbd_state_key_event(vc->gfx.kbd, lnx, key->type == GDK_KEY_PRESS);

    return TRUE;
}

static gboolean gd_grab_broken_event(GtkWidget *widget,
                                     GdkEventGrabBroken *event, void *opaque)
{
#ifdef CONFIG_WIN32
    /*
     * On Windows the Ctrl-Alt-Del key combination can't be grabbed. This
     * key combination leaves all three keys in a stuck condition. We use
     * the grab-broken-event to release all keys.
     */
    if (event->keyboard) {
        VirtualConsole *vc = opaque;
        GtkDisplayState *s = vc->s;

        gtk_release_modifiers(s);
    }
#endif
    return TRUE;
}

static gboolean gd_event(GtkWidget *widget, GdkEvent *event, void *opaque)
{
    if (event->type == GDK_MOTION_NOTIFY) {
        return gd_motion_event(widget, &event->motion, opaque);
    }
    return FALSE;
}

/** Window Menu Actions **/

static void gd_menu_pause(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;

    if (s->external_pause_update) {
        return;
    }
    if (runstate_is_running()) {
        qmp_stop(NULL);
    } else {
        qmp_cont(NULL);
    }
}

static void gd_menu_reset(GtkMenuItem *item, void *opaque)
{
    qmp_system_reset(NULL);
}

static void gd_menu_powerdown(GtkMenuItem *item, void *opaque)
{
    qmp_system_powerdown(NULL);
}

static void gd_menu_quit(GtkMenuItem *item, void *opaque)
{
    qmp_quit(NULL);
}

static void gd_menu_switch_vc(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_by_menu(s);
    GtkNotebook *nb = GTK_NOTEBOOK(s->notebook);
    gint page;

    gtk_release_modifiers(s);
    if (vc) {
        page = gtk_notebook_page_num(nb, vc->tab_item);
        gtk_notebook_set_current_page(nb, page);
        gtk_widget_grab_focus(vc->focus);
    }
}

static void gd_accel_switch_vc(void *opaque)
{
    VirtualConsole *vc = opaque;

    gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(vc->menu_item), TRUE);
}

static void gd_menu_show_tabs(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    if (gtk_check_menu_item_get_active(GTK_CHECK_MENU_ITEM(s->show_tabs_item))) {
        gtk_notebook_set_show_tabs(GTK_NOTEBOOK(s->notebook), TRUE);
    } else {
        gtk_notebook_set_show_tabs(GTK_NOTEBOOK(s->notebook), FALSE);
    }
    gd_update_windowsize(vc);
}

static int gd_vc_notebook_pos(GtkDisplayState *s, VirtualConsole *target)
{
    int pos = 0;
    guint i;

    for (i = 0; i < s->vcs->len; i++) {
        VirtualConsole *vc = g_ptr_array_index(s->vcs, i);
        if (vc == target) {
            return pos;
        }
        if (!vc->window) {
            pos++;
        }
    }
    g_assert_not_reached();
}

static gboolean gd_tab_window_close(GtkWidget *widget, GdkEvent *event,
                                    void *opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;
    int page;

#if defined(CONFIG_OPENGL)
    if (vc->type == GD_VC_GFX) {
        if (vc->gfx.ectx) {
            gd_egl_retire_window(vc);
        } else if (gtk_use_gl_area) {
            qemu_console_gl_listener_retiring(&vc->gfx.dcl);
        }
    }
#endif
    page = gd_vc_notebook_pos(s, vc);
    gd_widget_reparent(vc, vc->window, s->notebook);
    gtk_notebook_set_tab_label(GTK_NOTEBOOK(s->notebook),
                               vc->tab_item, gtk_label_new(vc->label));
    gtk_notebook_reorder_child(GTK_NOTEBOOK(s->notebook), vc->tab_item, page);
    gtk_widget_destroy(vc->window);
    vc->window = NULL;

    gd_rebuild_vc_menu(s);

    if (vc == gd_vc_find_by_menu(s)) {
        gtk_widget_grab_focus(vc->focus);
    }

    return TRUE;
}

static gboolean gd_win_grab(void *opaque)
{
    VirtualConsole *vc = opaque;

    fprintf(stderr, "%s: %s\n", __func__, vc->label);
    if (gd_grab_on_focus(vc->s) && vc->s->kbd_owner == vc &&
        vc->s->ptr_owner != vc) {
        vc->focus_grab_suspended = true;
        gd_ungrab_keyboard(vc->s);
    } else if (vc->s->ptr_owner) {
        gd_ungrab_pointer(vc->s);
    } else {
        gd_grab_pointer(vc, "user-request-detached-tab");
    }
    return TRUE;
}

static void gd_menu_untabify(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    if (vc->type == GD_VC_GFX &&
        qemu_console_is_graphic(vc->gfx.dcl.con)) {
        gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->grab_item),
                                       FALSE);
    }
    if (!vc->window) {
        vc->window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
        g_signal_connect(vc->window, "notify::is-active",
                         G_CALLBACK(gd_window_focus_changed), s);
        g_signal_connect(vc->window, "notify::has-toplevel-focus",
                         G_CALLBACK(gd_window_focus_changed), s);
#if defined(CONFIG_OPENGL)
        if (vc->type == GD_VC_GFX) {
            if (vc->gfx.ectx) {
                gd_egl_retire_window(vc);
            } else if (gtk_use_gl_area) {
                qemu_console_gl_listener_retiring(&vc->gfx.dcl);
            }
        }
#endif
        gd_widget_reparent(vc, s->notebook, vc->window);

        g_signal_connect(vc->window, "delete-event",
                         G_CALLBACK(gd_tab_window_close), vc);
        gtk_widget_show_all(vc->window);

        if (qemu_console_is_graphic(vc->gfx.dcl.con)) {
            GtkAccelGroup *ag = gtk_accel_group_new();
            gtk_window_add_accel_group(GTK_WINDOW(vc->window), ag);

            GClosure *cb = g_cclosure_new_swap(G_CALLBACK(gd_win_grab),
                                               vc, NULL);
            gtk_accel_group_connect(ag, GDK_KEY_g, HOTKEY_MODIFIERS, 0, cb);
        }

        gd_rebuild_vc_menu(s);
        gd_update_geometry_hints(vc);
        gd_update_caption(s);
    }
}

static void gd_menu_show_menubar(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    if (s->full_screen) {
        return;
    }

    if (gtk_check_menu_item_get_active(
                GTK_CHECK_MENU_ITEM(s->show_menubar_item))) {
        gtk_widget_show(s->menu_bar);
    } else {
        gtk_widget_hide(s->menu_bar);
    }
    gd_update_windowsize(vc);
}

static void gd_accel_show_menubar(void *opaque)
{
    GtkDisplayState *s = opaque;
    gtk_menu_item_activate(GTK_MENU_ITEM(s->show_menubar_item));
}

static void gd_menu_full_screen(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    if (!s->full_screen) {
        gtk_notebook_set_show_tabs(GTK_NOTEBOOK(s->notebook), FALSE);
        gtk_widget_hide(s->menu_bar);
        if (vc->type == GD_VC_GFX) {
            gtk_widget_set_size_request(vc->gfx.drawing_area, -1, -1);
        }
        gtk_window_fullscreen(GTK_WINDOW(s->window));
        s->full_screen = TRUE;
    } else {
        gtk_window_unfullscreen(GTK_WINDOW(s->window));
        gd_menu_show_tabs(GTK_MENU_ITEM(s->show_tabs_item), s);
        if (gtk_check_menu_item_get_active(
                    GTK_CHECK_MENU_ITEM(s->show_menubar_item))) {
            gtk_widget_show(s->menu_bar);
        }
        s->full_screen = FALSE;
        if (vc->type == GD_VC_GFX) {
            vc->gfx.scale_x = vc->gfx.preferred_scale;
            vc->gfx.scale_y = vc->gfx.preferred_scale;
            gd_update_windowsize(vc);
        }
    }

    gd_update_cursor(vc);
}

static void gd_accel_full_screen(void *opaque)
{
    GtkDisplayState *s = opaque;
    gtk_menu_item_activate(GTK_MENU_ITEM(s->full_screen_item));
}

static void gd_menu_zoom_in(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->zoom_fit_item),
                                   FALSE);

    vc->gfx.scale_x += VC_SCALE_STEP;
    vc->gfx.scale_y += VC_SCALE_STEP;

    gd_update_windowsize(vc);
}

static void gd_accel_zoom_in(void *opaque)
{
    GtkDisplayState *s = opaque;
    gtk_menu_item_activate(GTK_MENU_ITEM(s->zoom_in_item));
}

static void gd_menu_zoom_out(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->zoom_fit_item),
                                   FALSE);

    vc->gfx.scale_x -= VC_SCALE_STEP;
    vc->gfx.scale_y -= VC_SCALE_STEP;

    vc->gfx.scale_x = MAX(vc->gfx.scale_x, VC_SCALE_MIN);
    vc->gfx.scale_y = MAX(vc->gfx.scale_y, VC_SCALE_MIN);

    gd_update_windowsize(vc);
}

static void gd_menu_zoom_fixed(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    vc->gfx.scale_x = vc->gfx.preferred_scale;
    vc->gfx.scale_y = vc->gfx.preferred_scale;

    gd_update_windowsize(vc);
}

static void gd_menu_zoom_fit(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    if (gtk_check_menu_item_get_active(GTK_CHECK_MENU_ITEM(s->zoom_fit_item))) {
        s->free_scale = TRUE;
    } else {
        s->free_scale = FALSE;
        vc->gfx.scale_x = vc->gfx.preferred_scale;
        vc->gfx.scale_y = vc->gfx.preferred_scale;
    }

    gd_update_windowsize(vc);
    gd_update_full_redraw(vc);
}

static bool gd_grab_update(VirtualConsole *vc, bool kbd, bool ptr)
{
    GdkDisplay *display = gtk_widget_get_display(vc->gfx.drawing_area);
    GdkSeat *seat = gdk_display_get_default_seat(display);
    GdkWindow *window = gtk_widget_get_window(vc->gfx.drawing_area);
    GdkSeatCapabilities caps = 0;
    GdkCursor *cursor = NULL;

    if (kbd) {
        caps |= GDK_SEAT_CAPABILITY_KEYBOARD;
    }
    /* GtkGLArea uses a separate event window on Wayland. Let GTK keep
     * routing pointer events normally inside the compositor constraint. */
    if (ptr && !gd_display_is_wayland(display)) {
        caps |= GDK_SEAT_CAPABILITY_ALL_POINTING;
        cursor = vc->s->null_cursor;
    }

    if (caps) {
        return gdk_seat_grab(seat, window, caps, false, cursor,
                             NULL, NULL, NULL) == GDK_GRAB_SUCCESS;
    }
    gdk_seat_ungrab(seat);
    return true;
}

static void gd_grab_keyboard(VirtualConsole *vc, const char *reason)
{
    if (gd_grab_on_focus(vc->s) &&
        (vc->focus_grab_suspended || !gd_display_has_keyboard_focus(vc))) {
        return;
    }
    if (vc->s->kbd_owner) {
        if (vc->s->kbd_owner == vc) {
            return;
        } else {
            gd_ungrab_keyboard(vc->s);
        }
    }

    if (!gd_grab_update(vc, true, vc->s->ptr_owner == vc)) {
        return;
    }
    win32_kbd_set_grab(true);
    vc->s->kbd_owner = vc;
    gd_update_caption(vc->s);
    trace_gd_grab(vc->label, "kbd", reason);
}

static void gd_ungrab_keyboard(GtkDisplayState *s)
{
    VirtualConsole *vc = s->kbd_owner;

    if (vc == NULL) {
        return;
    }
    s->kbd_owner = NULL;

    win32_kbd_set_grab(false);
    gd_grab_update(vc, false, vc->s->ptr_owner == vc);
    gd_update_caption(s);
    trace_gd_ungrab(vc->label, "kbd");
}

static void gd_grab_pointer(VirtualConsole *vc, const char *reason)
{
    GdkDisplay *display = gtk_widget_get_display(vc->gfx.drawing_area);

    if (vc->s->ptr_owner) {
        if (vc->s->ptr_owner == vc) {
            return;
        } else {
            gd_ungrab_pointer(vc->s);
        }
    }

    if (!gd_grab_update(vc, vc->s->kbd_owner == vc, true)) {
        return;
    }
    if (gd_display_is_wayland(display)) {
        bool grabbed = false;

#ifdef CONFIG_GTK_WAYLAND_POINTER
        grabbed = gd_wayland_pointer_grab(vc);
#endif
        if (!grabbed) {
            gd_grab_update(vc, vc->s->kbd_owner == vc, false);
            warn_report("Wayland pointer capture is unavailable");
            return;
        }
    } else {
        gdk_device_get_position(gd_get_pointer(display), NULL,
                                &vc->s->grab_x_root, &vc->s->grab_y_root);
    }
    vc->s->ptr_owner = vc;
    vc->s->last_set = FALSE;
    if (gd_display_is_wayland(display)) {
        gd_update_cursor(vc);
    }
    gd_update_caption(vc->s);
    trace_gd_grab(vc->label, "ptr", reason);
}

static void gd_ungrab_pointer(GtkDisplayState *s)
{
    VirtualConsole *vc = s->ptr_owner;
    GdkDisplay *display;

    if (vc == NULL) {
        return;
    }
    s->ptr_owner = NULL;
    s->last_set = FALSE;

    display = gtk_widget_get_display(vc->gfx.drawing_area);
    gd_grab_update(vc, vc->s->kbd_owner == vc, false);
    if (gd_display_is_wayland(display)) {
#ifdef CONFIG_GTK_WAYLAND_POINTER
        gd_wayland_pointer_ungrab(s->wayland_pointer);
#endif
        gd_update_cursor(vc);
    } else {
        gdk_device_warp(gd_get_pointer(display),
                        gtk_widget_get_screen(vc->gfx.drawing_area),
                        s->grab_x_root, s->grab_y_root);
    }
    gd_update_caption(s);
    trace_gd_ungrab(vc->label, "ptr");
}

static void gd_menu_grab_input(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

    if (gd_grab_on_focus(s) && gd_is_grab_active(s) &&
        s->kbd_owner == vc && s->ptr_owner != vc &&
        qemu_input_is_absolute(vc->gfx.dcl.con)) {
        /* Keep manual release until a real refocus or guest click. */
        vc->focus_grab_suspended = true;
        gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->grab_item), FALSE);
        return;
    }
    if (gd_is_grab_active(s)) {
        gd_grab_keyboard(vc, "user-request-main-window");
        gd_grab_pointer(vc, "user-request-main-window");
    } else {
        gd_ungrab_keyboard(s);
        gd_ungrab_pointer(s);
    }

    gd_update_cursor(vc);
}

static void gd_change_page(GtkNotebook *nb, gpointer arg1, guint arg2,
                           gpointer data)
{
    GtkDisplayState *s = data;
    VirtualConsole *vc;
    gboolean on_vga;

    if (!gtk_widget_get_realized(s->notebook)) {
        return;
    }

    vc = gd_vc_find_by_page(s, arg2);
    if (!vc) {
        return;
    }
    gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(vc->menu_item),
                                   TRUE);
    on_vga = (vc->type == GD_VC_GFX &&
              qemu_console_is_graphic(vc->gfx.dcl.con));
    if (!on_vga) {
        gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->grab_item),
                                       FALSE);
    } else if (s->full_screen) {
        gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->grab_item),
                                       TRUE);
    }
    gtk_widget_set_sensitive(s->grab_item, on_vga);
#ifdef CONFIG_VTE
    gtk_widget_set_sensitive(s->copy_item, vc->type == GD_VC_VTE);
#endif

    gd_update_windowsize(vc);
    gd_update_cursor(vc);
}

static gboolean gd_enter_event(GtkWidget *widget, GdkEventCrossing *crossing,
                               gpointer opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;

    if (gd_grab_on_hover(s) && !gd_grab_on_focus(s)) {
        gd_grab_keyboard(vc, "grab-on-hover");
    }
    return TRUE;
}

static gboolean gd_leave_event(GtkWidget *widget, GdkEventCrossing *crossing,
                               gpointer opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;

    if (gd_grab_on_hover(s) && !gd_grab_on_focus(s)) {
        gd_ungrab_keyboard(s);
    }
    return TRUE;
}

/* GTK's active toplevel and actual drawing-area focus must both agree.
 * Pointer crossing alone never grants keyboard ownership in this mode.
 */
static void gd_capture_focused_keyboard(VirtualConsole *vc)
{
    GtkDisplayState *s = vc->s;

    if (!gd_grab_on_focus(s) || vc->type != GD_VC_GFX ||
        !qemu_console_is_graphic(vc->gfx.dcl.con)) {
        return;
    }
    if (gd_display_has_keyboard_focus(vc)) {
        gd_grab_keyboard(vc, "focused-display");
    } else if (s->kbd_owner == vc) {
        gd_ungrab_keyboard(s);
    }
}

static void gd_window_focus_changed(GObject *object, GParamSpec *pspec,
                                    gpointer opaque)
{
    GtkDisplayState *s = opaque;
    guint i;

    for (i = 0; i < s->vcs->len; i++) {
        VirtualConsole *vc = g_ptr_array_index(s->vcs, i);
        if (vc->type == GD_VC_GFX &&
            gtk_widget_get_toplevel(vc->gfx.drawing_area) == GTK_WIDGET(object)) {
            gd_capture_focused_keyboard(vc);
        }
    }
}

#ifdef CONFIG_X11
static GdkFilterReturn gd_native_focus_filter(GdkXEvent *native_event,
                                               GdkEvent *event, gpointer opaque)
{
    GtkDisplayState *s = opaque;
    XEvent *xevent = native_event;
    int type = xevent->type;
    int mode, detail;
    Window target;
    guint i;

    if (!gd_grab_on_focus(s)) {
        return GDK_FILTER_CONTINUE;
    }
    if (type == GenericEvent && xevent->xcookie.data &&
        (xevent->xcookie.evtype == XI_FocusIn ||
         xevent->xcookie.evtype == XI_FocusOut)) {
        int opcode, first_event, first_error;
        XIEnterEvent *focus = xevent->xcookie.data;

        if (!XQueryExtension(xevent->xcookie.display, "XInputExtension",
                             &opcode, &first_event, &first_error) ||
            xevent->xcookie.extension != opcode) {
            return GDK_FILTER_CONTINUE;
        }
        type = focus->evtype == XI_FocusIn ? FocusIn : FocusOut;
        mode = focus->mode;
        detail = focus->detail;
        target = focus->event;
    } else if (type == FocusIn || type == FocusOut) {
        mode = xevent->xfocus.mode;
        detail = xevent->xfocus.detail;
        target = xevent->xfocus.window;
    } else {
        return GDK_FILTER_CONTINUE;
    }
    if ((mode != NotifyNormal && mode != NotifyWhileGrabbed) ||
        detail == NotifyInferior) {
        return GDK_FILTER_CONTINUE;
    }
    for (i = 0; i < s->vcs->len; i++) {
        VirtualConsole *vc = g_ptr_array_index(s->vcs, i);
        GtkWidget *toplevel;
        GdkWindow *window;

        if (vc->type != GD_VC_GFX) {
            continue;
        }
        toplevel = gtk_widget_get_toplevel(vc->gfx.drawing_area);
        window = gtk_widget_get_window(toplevel);
        if (!window || gdk_x11_window_get_xid(window) != target) {
            continue;
        }
        /* XI2 is GTK3's normal X11 focus source. Ignore grab/ungrab focus
         * synthesis, so explicit release lasts until real refocus/click.
         */
        vc->focus_grab_suspended = false;
        if (type == FocusOut && s->kbd_owner == vc) {
            qkbd_state_lift_all_keys(vc->gfx.kbd);
            gd_ungrab_keyboard(s);
        }
    }
    return GDK_FILTER_CONTINUE;
}
#endif

static gboolean gd_focus_in_event(GtkWidget *widget,
                                  GdkEventFocus *event, gpointer opaque)
{
    VirtualConsole *vc = opaque;

    win32_kbd_set_window(gd_win32_get_hwnd(vc));
    gd_capture_focused_keyboard(vc);
    return TRUE;
}

static gboolean gd_focus_out_event(GtkWidget *widget,
                                   GdkEventFocus *event, gpointer opaque)
{
    VirtualConsole *vc = opaque;
    GtkDisplayState *s = vc->s;

    win32_kbd_set_window(NULL);
    if (s->ptr_owner == vc &&
        gd_display_is_wayland(gtk_widget_get_display(widget))) {
        gd_release_pointer(s);
    }
    if (gd_grab_on_focus(s) && s->kbd_owner == vc) {
        gd_ungrab_keyboard(s);
    }
    gtk_release_modifiers(s);
    return TRUE;
}

#ifdef CONFIG_GTK_WAYLAND_POINTER
static void gd_pointer_unmap(GtkWidget *widget, gpointer opaque)
{
    VirtualConsole *vc = opaque;

    if (vc->s->wayland_pointer && vc->s->ptr_owner == vc) {
        gd_release_pointer(vc->s);
    }
}

static void gd_pointer_size_allocate(GtkWidget *widget,
                                    GtkAllocation *allocation, gpointer opaque)
{
    gd_wayland_pointer_resize(opaque);
}
#endif

static gboolean gd_configure(GtkWidget *widget,
                             GdkEventConfigure *cfg, gpointer opaque)
{
    VirtualConsole *vc = opaque;
    const double sx = vc->gfx.scale_x, sy = vc->gfx.scale_y;
    double width = cfg->width, height = cfg->height;

    if (!vc->s->free_scale && !vc->s->full_screen) {
        width /= sx;
        height /= sy;
    }

    gd_set_ui_size(vc, width, height);

    return FALSE;
}

/** Virtual Console Callbacks **/

static void gd_rebuild_vc_menu(GtkDisplayState *s)
{
    GSList *group = NULL;
    VirtualConsole *vc;
    GList *children;
    gint insert_pos;
    int shortcut_idx = 0;
    guint i;

    for (i = 0; i < s->vcs->len; i++) {
        vc = g_ptr_array_index(s->vcs, i);
        if (vc->menu_item) {
            gtk_widget_destroy(vc->menu_item);
            vc->menu_item = NULL;
        }
    }

    for (i = 0; i < 9; i++) {
        gtk_accel_group_disconnect_key(s->accel_group,
                                       GDK_KEY_1 + i, HOTKEY_MODIFIERS);
    }

    /* find insertion position (just before vc_menu_separator) */
    children = gtk_container_get_children(GTK_CONTAINER(s->view_menu));
    insert_pos = g_list_index(children, s->vc_menu_separator);
    g_list_free(children);

    /* create new menu items for each console */
    for (i = 0; i < s->vcs->len; i++) {
        vc = g_ptr_array_index(s->vcs, i);

        vc->menu_item = gtk_radio_menu_item_new_with_mnemonic(group,
                                                               vc->label);
        group = gtk_radio_menu_item_get_group(
            GTK_RADIO_MENU_ITEM(vc->menu_item));

        if (vc->window) {
            gtk_widget_set_sensitive(vc->menu_item, false);
        } else if (shortcut_idx < 9) {
            guint key = GDK_KEY_1 + shortcut_idx;
            gtk_accel_group_connect(s->accel_group, key,
                    HOTKEY_MODIFIERS, 0,
                    g_cclosure_new_swap(G_CALLBACK(gd_accel_switch_vc),
                                        vc, NULL));
            gtk_accel_label_set_accel(
                    GTK_ACCEL_LABEL(gtk_bin_get_child(GTK_BIN(vc->menu_item))),
                    key, HOTKEY_MODIFIERS);
            shortcut_idx++;
        }

        g_signal_connect(vc->menu_item, "activate",
                         G_CALLBACK(gd_menu_switch_vc), s);
        gtk_menu_shell_insert(GTK_MENU_SHELL(s->view_menu),
                              vc->menu_item, insert_pos + i);
        gtk_widget_show(vc->menu_item);
    }

    /* sync active menu item with current notebook page */
    vc = gd_vc_find_current(s);
    if (vc && vc->menu_item) {
        g_signal_handlers_block_by_func(vc->menu_item,
                                        gd_menu_switch_vc, s);
        gtk_check_menu_item_set_active(
            GTK_CHECK_MENU_ITEM(vc->menu_item), TRUE);
        g_signal_handlers_unblock_by_func(vc->menu_item,
                                          gd_menu_switch_vc, s);
    }
}

#if defined(CONFIG_VTE)
static void gd_menu_copy(GtkMenuItem *item, void *opaque)
{
    GtkDisplayState *s = opaque;
    VirtualConsole *vc = gd_vc_find_current(s);

#if VTE_CHECK_VERSION(0, 50, 0)
    vte_terminal_copy_clipboard_format(VTE_TERMINAL(vc->vte.terminal),
                                       VTE_FORMAT_TEXT);
#else
    vte_terminal_copy_clipboard(VTE_TERMINAL(vc->vte.terminal));
#endif
}

static void gd_vc_adjustment_changed(GtkAdjustment *adjustment, void *opaque)
{
    VirtualConsole *vc = opaque;

    if (gtk_adjustment_get_upper(adjustment) >
        gtk_adjustment_get_page_size(adjustment)) {
        gtk_widget_show(vc->vte.scrollbar);
    } else {
        gtk_widget_hide(vc->vte.scrollbar);
    }
}

static void gd_vc_send_chars(VirtualConsole *vc)
{
    uint32_t len, avail;

    len = qemu_chr_be_can_write(vc->vte.chr);
    avail = fifo8_num_used(&vc->vte.out_fifo);
    while (len > 0 && avail > 0) {
        const uint8_t *buf;
        uint32_t size;

        buf = fifo8_pop_bufptr(&vc->vte.out_fifo, MIN(len, avail), &size);
        qemu_chr_be_write(vc->vte.chr, buf, size);
        len = qemu_chr_be_can_write(vc->vte.chr);
        avail -= size;
    }
}

static int gd_vc_chr_write(Chardev *chr, const uint8_t *buf, int len)
{
    VCChardev *vcd = VC_CHARDEV(chr);
    VirtualConsole *vc = vcd->console;

    vte_terminal_feed(VTE_TERMINAL(vc->vte.terminal), (const char *)buf, len);
    return len;
}

static void gd_vc_chr_accept_input(Chardev *chr)
{
    VCChardev *vcd = VC_CHARDEV(chr);
    VirtualConsole *vc = vcd->console;

    if (vc) {
        gd_vc_send_chars(vc);
    }
}

static void gd_vc_chr_set_echo(Chardev *chr, bool echo)
{
    VCChardev *vcd = VC_CHARDEV(chr);
    VirtualConsole *vc = vcd->console;

    if (vc) {
        vc->vte.echo = echo;
    } else {
        vcd->echo = echo;
    }
}

static int nb_vcs;
static Chardev *vcs[MAX_VCS];
static bool gd_vc_chr_open(Chardev *chr, ChardevBackend *backend, Error **errp)
{
    if (nb_vcs == MAX_VCS) {
        error_setg(errp, "Maximum number of consoles reached");
        return false;
    }

    vcs[nb_vcs++] = chr;

    /*
     * console/chardev init sometimes completes elsewhere in a 2nd
     * stage, so defer OPENED events until they are fully initialized
     */
    return true;
}

static void char_gd_vc_class_init(ObjectClass *oc, const void *data)
{
    ChardevClass *cc = CHARDEV_CLASS(oc);

    cc->chr_open = gd_vc_chr_open;
    cc->chr_write = gd_vc_chr_write;
    cc->chr_accept_input = gd_vc_chr_accept_input;
    cc->chr_set_echo = gd_vc_chr_set_echo;
}

static const TypeInfo char_gd_vc_type_info = {
    .name = TYPE_CHARDEV_VC,
    .parent = TYPE_CHARDEV,
    .instance_size = sizeof(VCChardev),
    .class_init = char_gd_vc_class_init,
};

static gboolean gd_vc_in(VteTerminal *terminal, gchar *text, guint size,
                         gpointer user_data)
{
    VirtualConsole *vc = user_data;
    uint32_t free;

    if (vc->vte.echo) {
        VteTerminal *term = VTE_TERMINAL(vc->vte.terminal);
        int i;
        for (i = 0; i < size; i++) {
            uint8_t c = text[i];
            if (c >= 128 || isprint(c)) {
                /* 8-bit characters are considered printable.  */
                vte_terminal_feed(term, &text[i], 1);
            } else if (c == '\r' || c == '\n') {
                vte_terminal_feed(term, "\r\n", 2);
            } else {
                char ctrl[2] = { '^', 0};
                ctrl[1] = text[i] ^ 64;
                vte_terminal_feed(term, ctrl, 2);
            }
        }
    }

    free = fifo8_num_free(&vc->vte.out_fifo);
    fifo8_push_all(&vc->vte.out_fifo, (uint8_t *)text, MIN(free, size));
    gd_vc_send_chars(vc);

    return TRUE;
}

static void gd_vc_vte_init(GtkDisplayState *s, VirtualConsole *vc,
                           Chardev *chr, int idx)
{
    char buffer[32];
    GtkWidget *box;
    GtkWidget *scrollbar;
    GtkAdjustment *vadjustment;
    VCChardev *vcd = VC_CHARDEV(chr);

    vc->s = s;
    vc->vte.echo = vcd->echo;
    vc->vte.chr = chr;
    fifo8_create(&vc->vte.out_fifo, 4096);
    vcd->console = vc;

    snprintf(buffer, sizeof(buffer), "vc%d", idx);
    vc->label = g_strdup(vc->vte.chr->label ? : buffer);

    vc->vte.terminal = vte_terminal_new();
    g_signal_connect(vc->vte.terminal, "commit", G_CALLBACK(gd_vc_in), vc);

    /* The documentation says that the default is UTF-8, but actually it is
     * 7-bit ASCII at least in VTE 0.38. The function is deprecated since
     * VTE 0.54 (only UTF-8 is supported now). */
#if !VTE_CHECK_VERSION(0, 54, 0)
#if VTE_CHECK_VERSION(0, 38, 0)
    vte_terminal_set_encoding(VTE_TERMINAL(vc->vte.terminal), "UTF-8", NULL);
#else
    vte_terminal_set_encoding(VTE_TERMINAL(vc->vte.terminal), "UTF-8");
#endif
#endif

    vte_terminal_set_scrollback_lines(VTE_TERMINAL(vc->vte.terminal), -1);
    vte_terminal_set_size(VTE_TERMINAL(vc->vte.terminal),
                          VC_TERM_X_MIN, VC_TERM_Y_MIN);

#if VTE_CHECK_VERSION(0, 28, 0)
    vadjustment = gtk_scrollable_get_vadjustment
        (GTK_SCROLLABLE(vc->vte.terminal));
#else
    vadjustment = vte_terminal_get_adjustment(VTE_TERMINAL(vc->vte.terminal));
#endif

    box = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 2);
    scrollbar = gtk_scrollbar_new(GTK_ORIENTATION_VERTICAL, vadjustment);

    gtk_box_pack_end(GTK_BOX(box), scrollbar, FALSE, FALSE, 0);
    gtk_box_pack_end(GTK_BOX(box), vc->vte.terminal, TRUE, TRUE, 0);

    vc->vte.box = box;
    vc->vte.scrollbar = scrollbar;

    g_signal_connect(vadjustment, "changed",
                     G_CALLBACK(gd_vc_adjustment_changed), vc);

    vc->type = GD_VC_VTE;
    vc->tab_item = box;
    vc->focus = vc->vte.terminal;
    gtk_notebook_append_page(GTK_NOTEBOOK(s->notebook), vc->tab_item,
                             gtk_label_new(vc->label));

    qemu_chr_be_event(vc->vte.chr, CHR_EVENT_OPENED);
}

static void gd_vcs_init(GtkDisplayState *s)
{
    int i;

    for (i = 0; i < nb_vcs; i++) {
        VirtualConsole *vc = g_new0(VirtualConsole, 1);
        g_ptr_array_add(s->vcs, vc);
        gd_vc_vte_init(s, vc, vcs[i], s->vcs->len - 1);
    }
}
#endif /* CONFIG_VTE */

/** Window Creation **/

static void gd_connect_vc_gfx_signals(VirtualConsole *vc)
{
    g_signal_connect(vc->gfx.drawing_area, "draw",
                     G_CALLBACK(gd_draw_event), vc);
#if defined(CONFIG_OPENGL)
    if (gtk_use_gl_area) {
        /* wire up GtkGlArea events */
        g_signal_connect(vc->gfx.drawing_area, "render",
                         G_CALLBACK(gd_render_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "resize",
                         G_CALLBACK(gd_resize_event), vc);
    }
#endif
    if (qemu_console_is_graphic(vc->gfx.dcl.con)) {
        g_signal_connect(vc->gfx.drawing_area, "event",
                         G_CALLBACK(gd_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "button-press-event",
                         G_CALLBACK(gd_button_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "button-release-event",
                         G_CALLBACK(gd_button_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "scroll-event",
                         G_CALLBACK(gd_scroll_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "key-press-event",
                         G_CALLBACK(gd_key_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "key-release-event",
                         G_CALLBACK(gd_key_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "touch-event",
                         G_CALLBACK(gd_touch_event), vc);

        g_signal_connect(vc->gfx.drawing_area, "enter-notify-event",
                         G_CALLBACK(gd_enter_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "leave-notify-event",
                         G_CALLBACK(gd_leave_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "focus-in-event",
                         G_CALLBACK(gd_focus_in_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "focus-out-event",
                         G_CALLBACK(gd_focus_out_event), vc);
        g_signal_connect(vc->gfx.drawing_area, "configure-event",
                         G_CALLBACK(gd_configure), vc);
        g_signal_connect(vc->gfx.drawing_area, "grab-broken-event",
                         G_CALLBACK(gd_grab_broken_event), vc);
#ifdef CONFIG_GTK_WAYLAND_POINTER
        g_signal_connect(vc->gfx.drawing_area, "unmap",
                         G_CALLBACK(gd_pointer_unmap), vc);
        g_signal_connect(vc->gfx.drawing_area, "size-allocate",
                         G_CALLBACK(gd_pointer_size_allocate), vc);
#endif
    } else {
        g_signal_connect(vc->gfx.drawing_area, "key-press-event",
                         G_CALLBACK(gd_text_key_down), vc);
    }
}

static void gd_connect_signals(GtkDisplayState *s)
{
    g_signal_connect(s->show_tabs_item, "activate",
                     G_CALLBACK(gd_menu_show_tabs), s);
    g_signal_connect(s->untabify_item, "activate",
                     G_CALLBACK(gd_menu_untabify), s);
    g_signal_connect(s->show_menubar_item, "activate",
                     G_CALLBACK(gd_menu_show_menubar), s);

    g_signal_connect(s->window, "delete-event",
                     G_CALLBACK(gd_window_close), s);
    g_signal_connect(s->window, "notify::is-active",
                     G_CALLBACK(gd_window_focus_changed), s);
    g_signal_connect(s->window, "notify::has-toplevel-focus",
                     G_CALLBACK(gd_window_focus_changed), s);

    g_signal_connect(s->pause_item, "activate",
                     G_CALLBACK(gd_menu_pause), s);
    g_signal_connect(s->reset_item, "activate",
                     G_CALLBACK(gd_menu_reset), s);
    g_signal_connect(s->powerdown_item, "activate",
                     G_CALLBACK(gd_menu_powerdown), s);
    g_signal_connect(s->quit_item, "activate",
                     G_CALLBACK(gd_menu_quit), s);
#if defined(CONFIG_VTE)
    g_signal_connect(s->copy_item, "activate",
                     G_CALLBACK(gd_menu_copy), s);
#endif
    g_signal_connect(s->full_screen_item, "activate",
                     G_CALLBACK(gd_menu_full_screen), s);
    g_signal_connect(s->zoom_in_item, "activate",
                     G_CALLBACK(gd_menu_zoom_in), s);
    g_signal_connect(s->zoom_out_item, "activate",
                     G_CALLBACK(gd_menu_zoom_out), s);
    g_signal_connect(s->zoom_fixed_item, "activate",
                     G_CALLBACK(gd_menu_zoom_fixed), s);
    g_signal_connect(s->zoom_fit_item, "activate",
                     G_CALLBACK(gd_menu_zoom_fit), s);
    g_signal_connect(s->grab_item, "activate",
                     G_CALLBACK(gd_menu_grab_input), s);
    g_signal_connect(s->notebook, "switch-page",
                     G_CALLBACK(gd_change_page), s);
}

static GtkWidget *gd_create_menu_machine(GtkDisplayState *s)
{
    GtkWidget *machine_menu;
    GtkWidget *separator;

    machine_menu = gtk_menu_new();
    gtk_menu_set_accel_group(GTK_MENU(machine_menu), s->accel_group);

    s->pause_item = gtk_check_menu_item_new_with_mnemonic(_("_Pause"));
    gtk_menu_shell_append(GTK_MENU_SHELL(machine_menu), s->pause_item);

    separator = gtk_separator_menu_item_new();
    gtk_menu_shell_append(GTK_MENU_SHELL(machine_menu), separator);

    s->reset_item = gtk_menu_item_new_with_mnemonic(_("_Reset"));
    gtk_menu_shell_append(GTK_MENU_SHELL(machine_menu), s->reset_item);

    s->powerdown_item = gtk_menu_item_new_with_mnemonic(_("Power _Down"));
    gtk_menu_shell_append(GTK_MENU_SHELL(machine_menu), s->powerdown_item);

    separator = gtk_separator_menu_item_new();
    gtk_menu_shell_append(GTK_MENU_SHELL(machine_menu), separator);

    s->quit_item = gtk_menu_item_new_with_mnemonic(_("_Quit"));
    gtk_menu_item_set_accel_path(GTK_MENU_ITEM(s->quit_item),
                                 "<QEMU>/Machine/Quit");
    gtk_accel_map_add_entry("<QEMU>/Machine/Quit",
                            GDK_KEY_q, HOTKEY_MODIFIERS);
    gtk_menu_shell_append(GTK_MENU_SHELL(machine_menu), s->quit_item);

    return machine_menu;
}

#if defined(CONFIG_OPENGL)
static void gl_area_realize(GtkGLArea *area, VirtualConsole *vc)
{
    gtk_gl_area_make_current(area);
    if (!gd_gl_area_prepare(vc)) {
        return;
    }
    qemu_egl_display = eglGetCurrentDisplay();
    vc->gfx.has_dmabuf = qemu_egl_has_dmabuf();
    if (!vc->gfx.has_dmabuf) {
        error_report("GtkGLArea console lacks DMABUF support.");
    }
}
#endif

static bool gd_scale_valid(double scale)
{
    return scale >= VC_SCALE_MIN && scale <= VC_SCALE_MAX;
}

static VirtualConsole *
add_gfx_console(GtkDisplayState *s, QemuConsole *con)
{
    VirtualConsole *vc = g_new0(VirtualConsole, 1);
    const DisplayChangeListenerOps *ops = &dcl_ops;

    g_ptr_array_add(s->vcs, vc);
    vc->label = qemu_console_get_label(con);
    vc->s = s;
    vc->gfx.preferred_scale = 1.0;
    if (s->opts->u.gtk.has_scale) {
        if (gd_scale_valid(s->opts->u.gtk.scale)) {
            vc->gfx.preferred_scale = s->opts->u.gtk.scale;
        } else {
            error_report("Invalid scale value %lf given, being ignored",
                         s->opts->u.gtk.scale);
            s->opts->u.gtk.has_scale = false;
        }
    }
    vc->gfx.scale_x = vc->gfx.preferred_scale;
    vc->gfx.scale_y = vc->gfx.preferred_scale;

#if defined(CONFIG_OPENGL)
    if (display_opengl) {
        if (gtk_use_gl_area) {
            vc->gfx.drawing_area = gtk_gl_area_new();
#if defined(CONFIG_LIGHTNING)
            /*
             * GTK retains the GLArea framebuffer until size/context change.
             * Auto-render lets GDK draw a queued sub-region without the
             * whole-widget invalidation of gtk_gl_area_queue_render;
             * gd_gl_area_draw skips draws nothing requested, keeping the
             * retained pixels exactly as a skipped render did before.
             */
            gtk_gl_area_set_auto_render(GTK_GL_AREA(vc->gfx.drawing_area),
                                        TRUE);
            vc->gfx.gl_damage = lightning_gtk_damage_new();
#endif
            g_signal_connect(vc->gfx.drawing_area, "realize",
                             G_CALLBACK(gl_area_realize), vc);
            ops = &dcl_gl_area_ops;
            vc->gfx.dgc.ops = &gl_area_ctx_ops;
        } else {
#ifdef CONFIG_X11
            vc->gfx.drawing_area = gtk_drawing_area_new();
            /*
             * gtk_widget_set_double_buffered() was deprecated in 3.14.
             * It is required for opengl rendering on X11 though.  A
             * proper replacement (native opengl support) is only
             * available in 3.16+.  Silence the warning if possible.
             */
#pragma GCC diagnostic push
#pragma GCC diagnostic ignored "-Wdeprecated-declarations"
            gtk_widget_set_double_buffered(vc->gfx.drawing_area, FALSE);
#pragma GCC diagnostic pop
#if defined(CONFIG_LIGHTNING)
            vc->gfx.gl_damage = lightning_gtk_damage_new();
#endif
            ops = &dcl_egl_ops;
            vc->gfx.dgc.ops = &egl_ctx_ops;
            vc->gfx.has_dmabuf = qemu_egl_has_dmabuf();
#else
            abort();
#endif
        }
    } else
#endif
    {
        vc->gfx.drawing_area = gtk_drawing_area_new();
    }

#if defined(CONFIG_LIGHTNING)
    g_signal_connect(vc->gfx.drawing_area, "realize", G_CALLBACK(gd_cursor_replay), vc);
    g_signal_connect(vc->gfx.drawing_area, "map", G_CALLBACK(gd_cursor_replay), vc);
    g_signal_connect(vc->gfx.drawing_area, "unmap", G_CALLBACK(gd_gl_frame_unmap), vc);
    g_signal_connect(vc->gfx.drawing_area, "size-allocate", G_CALLBACK(gd_cursor_size_changed), vc);
    g_signal_connect(vc->gfx.drawing_area, "notify::scale-factor", G_CALLBACK(gd_cursor_scale_changed), vc);
#if defined(CONFIG_OPENGL)
    g_signal_connect(vc->gfx.drawing_area, "unrealize", G_CALLBACK(gd_cursor_gpu_unrealize), vc);
    if (gtk_use_gl_area) {
        /* Cursor cleanup must run first, while gls and the old context exist. */
        g_signal_connect(vc->gfx.drawing_area, "unrealize", G_CALLBACK(gd_gl_area_unrealize), vc);
    }
#endif
#endif

    gtk_widget_add_events(vc->gfx.drawing_area,
                          GDK_POINTER_MOTION_MASK |
                          GDK_BUTTON_PRESS_MASK |
                          GDK_BUTTON_RELEASE_MASK |
                          GDK_BUTTON_MOTION_MASK |
                          GDK_TOUCH_MASK |
                          GDK_ENTER_NOTIFY_MASK |
                          GDK_LEAVE_NOTIFY_MASK |
                          GDK_SCROLL_MASK |
                          GDK_SMOOTH_SCROLL_MASK |
                          GDK_KEY_PRESS_MASK);
    gtk_widget_set_can_focus(vc->gfx.drawing_area, TRUE);

    vc->type = GD_VC_GFX;
    vc->tab_item = vc->gfx.drawing_area;
    vc->focus = vc->gfx.drawing_area;
    gtk_notebook_append_page(GTK_NOTEBOOK(s->notebook),
                             vc->tab_item, gtk_label_new(vc->label));

    vc->gfx.kbd = qkbd_state_init(con);
    if (display_opengl) {
        qemu_console_set_display_gl_ctx(con, &vc->gfx.dgc);
    }
    qemu_console_register_listener(con, &vc->gfx.dcl, ops);

    gd_connect_vc_gfx_signals(vc);
    return vc;
}

static void gd_vc_add_gfx(GtkDisplayState *s, QemuConsole *con)
{
    VirtualConsole *vc;
    int i;

    for (i = 0; i < (int)s->vcs->len; i++) {
        VirtualConsole *v = g_ptr_array_index(s->vcs, i);
        if (v->type == GD_VC_GFX && v->gfx.dcl.con == con) {
            return;
        }
    }

    vc = add_gfx_console(s, con);
    gtk_widget_show_all(vc->tab_item);
    gtk_widget_realize(vc->gfx.drawing_area);

    if (s->free_scale) {
        gd_update_windowsize(vc);
    }

    gd_update_caption(s);
    gd_rebuild_vc_menu(s);
}

static void gd_vc_remove_gfx(GtkDisplayState *s, QemuConsole *con)
{
    VirtualConsole *vc = NULL;
    guint idx;

    for (idx = 0; idx < s->vcs->len; idx++) {
        VirtualConsole *v = g_ptr_array_index(s->vcs, idx);
        if (v->type == GD_VC_GFX && v->gfx.dcl.con == con) {
            vc = v;
            break;
        }
    }
    if (!vc) {
        return;
    }

    if (s->kbd_owner == vc) {
        gd_ungrab_keyboard(s);
    }
    if (s->ptr_owner == vc) {
        gd_ungrab_pointer(s);
    }

    g_ptr_array_remove_index(s->vcs, idx);
    gd_rebuild_vc_menu(s);
    gd_update_caption(s);
}

static void gd_console_notify(Notifier *n, void *data)
{
    GtkDisplayState *s = container_of(n, GtkDisplayState, console_notifier);
    QemuConsoleEvent *event = data;

    switch (event->type) {
    case QEMU_CONSOLE_ADDED:
        gd_vc_add_gfx(s, event->con);
        break;
    case QEMU_CONSOLE_REMOVED:
        gd_vc_remove_gfx(s, event->con);
        break;
    }
}

static void gd_create_menu_view(GtkDisplayState *s, DisplayOptions *opts)
{
    GtkWidget *view_menu;
    GtkWidget *separator;
    QemuConsole *con;
    bool zoom_to_fit = false;
    int vc, i;

    view_menu = gtk_menu_new();
    s->view_menu = view_menu;
    gtk_menu_set_accel_group(GTK_MENU(view_menu), s->accel_group);

    s->full_screen_item = gtk_menu_item_new_with_mnemonic(_("_Fullscreen"));

#if defined(CONFIG_VTE)
    s->copy_item = gtk_menu_item_new_with_mnemonic(_("_Copy"));
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->copy_item);
#endif

    gtk_accel_group_connect(s->accel_group, GDK_KEY_f, HOTKEY_MODIFIERS, 0,
            g_cclosure_new_swap(G_CALLBACK(gd_accel_full_screen), s, NULL));
    gtk_accel_label_set_accel(
            GTK_ACCEL_LABEL(gtk_bin_get_child(GTK_BIN(s->full_screen_item))),
            GDK_KEY_f, HOTKEY_MODIFIERS);
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->full_screen_item);

    separator = gtk_separator_menu_item_new();
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), separator);

    s->zoom_in_item = gtk_menu_item_new_with_mnemonic(_("Zoom _In"));
    gtk_menu_item_set_accel_path(GTK_MENU_ITEM(s->zoom_in_item),
                                 "<QEMU>/View/Zoom In");
    gtk_accel_map_add_entry("<QEMU>/View/Zoom In", GDK_KEY_plus,
                            HOTKEY_MODIFIERS);
    gtk_accel_group_connect(s->accel_group, GDK_KEY_equal, HOTKEY_MODIFIERS, 0,
            g_cclosure_new_swap(G_CALLBACK(gd_accel_zoom_in), s, NULL));
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->zoom_in_item);

    s->zoom_out_item = gtk_menu_item_new_with_mnemonic(_("Zoom _Out"));
    gtk_menu_item_set_accel_path(GTK_MENU_ITEM(s->zoom_out_item),
                                 "<QEMU>/View/Zoom Out");
    gtk_accel_map_add_entry("<QEMU>/View/Zoom Out", GDK_KEY_minus,
                            HOTKEY_MODIFIERS);
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->zoom_out_item);

    s->zoom_fixed_item = gtk_menu_item_new_with_mnemonic(_("Best _Fit"));
    gtk_menu_item_set_accel_path(GTK_MENU_ITEM(s->zoom_fixed_item),
                                 "<QEMU>/View/Zoom Fixed");
    gtk_accel_map_add_entry("<QEMU>/View/Zoom Fixed", GDK_KEY_0,
                            HOTKEY_MODIFIERS);
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->zoom_fixed_item);

    s->zoom_fit_item = gtk_check_menu_item_new_with_mnemonic(_("Zoom To _Fit"));
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->zoom_fit_item);

    separator = gtk_separator_menu_item_new();
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), separator);

    s->grab_on_hover_item = gtk_check_menu_item_new_with_mnemonic(_("Grab On _Hover"));
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->grab_on_hover_item);

    s->grab_item = gtk_check_menu_item_new_with_mnemonic(_("_Grab Input"));
    gtk_menu_item_set_accel_path(GTK_MENU_ITEM(s->grab_item),
                                 "<QEMU>/View/Grab Input");
    gtk_accel_map_add_entry("<QEMU>/View/Grab Input", GDK_KEY_g,
                            HOTKEY_MODIFIERS);
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->grab_item);

    separator = gtk_separator_menu_item_new();
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), separator);

    /* gfx */
    for (vc = 0;; vc++) {
        con = qemu_console_lookup_by_index(vc);
        if (!con) {
            break;
        }
        add_gfx_console(s, con);
        if (qemu_console_ui_info_supported(con)) {
            zoom_to_fit = true;
        }
    }

    if (s->opts->u.gtk.has_zoom_to_fit) {
        zoom_to_fit = s->opts->u.gtk.zoom_to_fit;
    }
    if (zoom_to_fit) {
        gtk_menu_item_activate(GTK_MENU_ITEM(s->zoom_fit_item));
        s->free_scale = true;
    }

    s->keep_aspect_ratio = true;
    if (s->opts->u.gtk.has_keep_aspect_ratio) {
        s->keep_aspect_ratio = s->opts->u.gtk.keep_aspect_ratio;
    }

    for (i = 0; i < INPUT_EVENT_SLOTS_MAX; i++) {
        struct touch_slot *slot = &touch_slots[i];
        slot->tracking_id = -1;
    }

#if defined(CONFIG_VTE)
    /* vte */
    gd_vcs_init(s);
#endif

    s->vc_menu_separator = gtk_separator_menu_item_new();
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->vc_menu_separator);

    gd_rebuild_vc_menu(s);

    s->show_tabs_item = gtk_check_menu_item_new_with_mnemonic(_("Show _Tabs"));
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->show_tabs_item);

    s->untabify_item = gtk_menu_item_new_with_mnemonic(_("Detach Tab"));
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->untabify_item);

    s->show_menubar_item = gtk_check_menu_item_new_with_mnemonic(
            _("Show Menubar"));
    gtk_check_menu_item_set_active(GTK_CHECK_MENU_ITEM(s->show_menubar_item),
                                   !opts->u.gtk.has_show_menubar ||
                                   opts->u.gtk.show_menubar);
    gtk_accel_group_connect(s->accel_group, GDK_KEY_m, HOTKEY_MODIFIERS, 0,
            g_cclosure_new_swap(G_CALLBACK(gd_accel_show_menubar), s, NULL));
    gtk_accel_label_set_accel(
            GTK_ACCEL_LABEL(gtk_bin_get_child(GTK_BIN(s->show_menubar_item))),
            GDK_KEY_m, HOTKEY_MODIFIERS);
    gtk_menu_shell_append(GTK_MENU_SHELL(view_menu), s->show_menubar_item);
}

static void gd_create_menus(GtkDisplayState *s, DisplayOptions *opts)
{
    GtkSettings *settings;

    s->accel_group = gtk_accel_group_new();
    s->machine_menu = gd_create_menu_machine(s);
    gd_create_menu_view(s, opts);

    s->machine_menu_item = gtk_menu_item_new_with_mnemonic(_("_Machine"));
    gtk_menu_item_set_submenu(GTK_MENU_ITEM(s->machine_menu_item),
                              s->machine_menu);
    gtk_menu_shell_append(GTK_MENU_SHELL(s->menu_bar), s->machine_menu_item);

    s->view_menu_item = gtk_menu_item_new_with_mnemonic(_("_View"));
    gtk_menu_item_set_submenu(GTK_MENU_ITEM(s->view_menu_item), s->view_menu);
    gtk_menu_shell_append(GTK_MENU_SHELL(s->menu_bar), s->view_menu_item);

    g_object_set_data(G_OBJECT(s->window), "accel_group", s->accel_group);
    gtk_window_add_accel_group(GTK_WINDOW(s->window), s->accel_group);

    /* Disable the default "F10" menu shortcut. */
    settings = gtk_widget_get_settings(s->window);
    g_object_set(G_OBJECT(settings), "gtk-menu-bar-accel", "", NULL);
}


static void gd_vc_free(void *p)
{
    VirtualConsole *vc = p;

    switch (vc->type) {
    case GD_VC_GFX:
        g_signal_handlers_disconnect_by_data(vc->gfx.drawing_area, vc);
#if defined(CONFIG_LIGHTNING) && defined(CONFIG_OPENGL)
        gd_cursor_gpu_clock_clear(vc);
        if (vc->gfx.cursor_gpu_poll) {
            g_source_remove(vc->gfx.cursor_gpu_poll);
            vc->gfx.cursor_gpu_poll = 0;
        }
#endif
        qemu_console_unregister_listener(&vc->gfx.dcl);
#if defined(CONFIG_OPENGL)
        if (display_opengl) {
            qemu_console_set_display_gl_ctx(vc->gfx.dcl.con, NULL);
        }
        if (vc->gfx.ectx) {
            eglMakeCurrent(qemu_egl_display, vc->gfx.esurface,
                           vc->gfx.esurface, vc->gfx.ectx);
        } else if (gtk_use_gl_area) {
            gtk_gl_area_make_current(GTK_GL_AREA(vc->gfx.drawing_area));
        }
        if (vc->gfx.gls) {
            surface_gl_destroy_texture(vc->gfx.gls, vc->gfx.ds);
            qemu_gl_fini_shader(vc->gfx.gls);
        }
        egl_fb_destroy(&vc->gfx.guest_fb);
        egl_fb_destroy(&vc->gfx.win_fb);
        egl_fb_destroy(&vc->gfx.cursor_fb);
#if defined(CONFIG_LIGHTNING)
        if (vc->gfx.gl_area_bridge &&
            lightning_gl_area_bridge_release_consumer(vc->gfx.gl_area_bridge) &&
            lightning_gl_area_bridge_release(vc->gfx.gl_area_bridge)) {
            vc->gfx.gl_area_bridge = NULL;
        }
        lightning_gtk_damage_free(vc->gfx.gl_damage);
        vc->gfx.gl_damage = NULL;
        g_clear_object(&vc->gfx.gl_area_producer);
        if (!vc->gfx.cursor_gpu_quarantined && lightning_cursor_gpu_release(vc->gfx.cursor_gpu)) {
            vc->gfx.cursor_gpu = NULL;
        }
#endif
        if (vc->gfx.esurface) {
            eglDestroySurface(qemu_egl_display, vc->gfx.esurface);
        }
        if (vc->gfx.ectx) {
            eglDestroyContext(qemu_egl_display, vc->gfx.ectx);
#if defined(CONFIG_LIGHTNING)
            lightning_cursor_gpu_abandon_after_context_destroy(vc->gfx.cursor_gpu);
            vc->gfx.cursor_gpu = NULL;
#endif
        }
#endif
        qkbd_state_free(vc->gfx.kbd);
        if (vc->gfx.surface) {
            cairo_surface_destroy(vc->gfx.surface);
        }
        if (vc->gfx.convert) {
            pixman_image_unref(vc->gfx.convert);
        }
        break;
    case GD_VC_VTE:
#ifdef CONFIG_VTE
        fifo8_destroy(&vc->vte.out_fifo);
#endif
        break;
    }

    if (vc->window) {
        gtk_widget_destroy(vc->window);
    } else if (vc->tab_item) {
        gtk_widget_destroy(vc->tab_item);
    }
    if (vc->menu_item) {
        gtk_widget_destroy(vc->menu_item);
    }
    g_free(vc->label);
    g_free(vc);
}


static gboolean gtkinit;

static void gtk_display_init(DisplayState *ds, DisplayOptions *opts)
{
    VirtualConsole *vc;

    GtkDisplayState *s;
    GdkDisplay *window_display;
    GtkIconTheme *theme;
    char *dir;
    int idx;

    if (!gtkinit) {
        fprintf(stderr, "gtk initialization failed\n");
        exit(1);
    }
    assert(opts->type == DISPLAY_TYPE_GTK);
    s = g_malloc0(sizeof(*s));
    gtk_display_state = s;
    qemu_set_file_drag_poll(gd_file_drag_poll);
    s->vcs = g_ptr_array_new_with_free_func(gd_vc_free);
    s->opts = opts;
#ifdef CONFIG_X11
    if (GDK_IS_X11_DISPLAY(gdk_display_get_default())) {
        /* Native focus events must be seen before GTK suppresses them. */
        gdk_window_add_filter(NULL, gd_native_focus_filter, s);
    }
#endif

    theme = gtk_icon_theme_get_default();
    dir = get_relocated_path(CONFIG_QEMU_ICONDIR);
    gtk_icon_theme_prepend_search_path(theme, dir);
    g_free(dir);
    g_set_prgname("qemu");

    s->window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    s->vbox = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0);
    s->notebook = gtk_notebook_new();
    s->menu_bar = gtk_menu_bar_new();

    s->free_scale = FALSE;

    /* Mostly LC_MESSAGES only. See early_gtk_display_init() for details. For
     * LC_CTYPE, we need to make sure that non-ASCII characters are considered
     * printable, but without changing any of the character classes to make
     * sure that we don't accidentally break implicit assumptions.  */
    setlocale(LC_MESSAGES, "");
    setlocale(LC_CTYPE, "C.UTF-8");
    dir = get_relocated_path(CONFIG_QEMU_LOCALEDIR);
    bindtextdomain("qemu", dir);
    g_free(dir);
    bind_textdomain_codeset("qemu", "UTF-8");
    textdomain("qemu");

    window_display = gtk_widget_get_display(s->window);
#ifdef CONFIG_GTK_WAYLAND_POINTER
    s->wayland_pointer = gd_wayland_pointer_new(window_display);
#endif
    if (s->opts->has_show_cursor && s->opts->show_cursor) {
        s->null_cursor = NULL; /* default pointer */
    } else {
        s->null_cursor = gdk_cursor_new_for_display(window_display,
                                                    GDK_BLANK_CURSOR);
    }

    s->mouse_mode_notifier.notify = gd_mouse_mode_change;
    qemu_add_mouse_mode_change_notifier(&s->mouse_mode_notifier);
    s->vmse = qemu_add_vm_change_state_handler(gd_change_runstate, s);

    gtk_window_set_icon_name(GTK_WINDOW(s->window), "qemu");

    gd_create_menus(s, opts);

    s->console_notifier.notify = gd_console_notify;
    qemu_console_add_notifier(&s->console_notifier);

    gd_connect_signals(s);

    gtk_notebook_set_show_tabs(GTK_NOTEBOOK(s->notebook), FALSE);
    gtk_notebook_set_show_border(GTK_NOTEBOOK(s->notebook), FALSE);

    gd_update_caption(s);

    gtk_box_pack_start(GTK_BOX(s->vbox), s->menu_bar, FALSE, TRUE, 0);
    gtk_box_pack_start(GTK_BOX(s->vbox), s->notebook, TRUE, TRUE, 0);

    gtk_container_add(GTK_CONTAINER(s->window), s->vbox);

    gtk_widget_show_all(s->window);

    for (idx = 0; idx < s->vcs->len; idx++) {
        VirtualConsole *v = g_ptr_array_index(s->vcs, idx);
        if (v->type == GD_VC_GFX) {
            gtk_widget_realize(v->gfx.drawing_area);
        }
    }

    if (opts->u.gtk.has_show_menubar &&
        !opts->u.gtk.show_menubar) {
        gtk_widget_hide(s->menu_bar);
    }

    vc = gd_vc_find_current(s);
    gtk_widget_set_sensitive(s->view_menu, vc != NULL);
#ifdef CONFIG_VTE
    gtk_widget_set_sensitive(s->copy_item,
                             vc && vc->type == GD_VC_VTE);
#endif

    if (opts->has_full_screen &&
        opts->full_screen) {
        gtk_menu_item_activate(GTK_MENU_ITEM(s->full_screen_item));
    }
    if (opts->u.gtk.has_grab_on_hover &&
        opts->u.gtk.grab_on_hover) {
        gtk_menu_item_activate(GTK_MENU_ITEM(s->grab_on_hover_item));
    }
    if (opts->u.gtk.has_show_tabs &&
        opts->u.gtk.show_tabs) {
        gtk_menu_item_activate(GTK_MENU_ITEM(s->show_tabs_item));
    }

    if (opts->u.gtk.has_clipboard &&
        opts->u.gtk.clipboard) {
        gd_clipboard_init(s);
    }

    /* GTK's event polling must happen on the main thread. */
    qemu_main = NULL;
}

static void early_gtk_display_init(DisplayOptions *opts)
{
    /* The QEMU code relies on the assumption that it's always run in
     * the C locale. Therefore it is not prepared to deal with
     * operations that produce different results depending on the
     * locale, such as printf's formatting of decimal numbers, and
     * possibly others.
     *
     * Since GTK+ calls setlocale() by default -importing the locale
     * settings from the environment- we must prevent it from doing so
     * using gtk_disable_setlocale().
     *
     * QEMU's GTK+ UI, however, _does_ have translations for some of
     * the menu items. As a trade-off between a functionally correct
     * QEMU and a fully internationalized UI we support importing
     * LC_MESSAGES from the environment (see the setlocale() call
     * earlier in this file). This allows us to display translated
     * messages leaving everything else untouched.
     */
    gtk_disable_setlocale();
    gtkinit = gtk_init_check(NULL, NULL);
    if (!gtkinit) {
        /* don't exit yet, that'll break -help */
        return;
    }

    assert(opts->type == DISPLAY_TYPE_GTK);
    if (opts->has_gl && opts->gl != DISPLAY_GL_MODE_OFF) {
#if defined(CONFIG_OPENGL)
#if defined(GDK_WINDOWING_WAYLAND)
        if (GDK_IS_WAYLAND_DISPLAY(gdk_display_get_default())) {
            gtk_use_gl_area = true;
            gtk_gl_area_init();
        } else
#endif
#if defined(GDK_WINDOWING_WIN32)
        if (GDK_IS_WIN32_DISPLAY(gdk_display_get_default())) {
            gtk_use_gl_area = true;
            gtk_gl_area_init();
        } else
#endif
        {
#ifdef CONFIG_X11
            DisplayGLMode mode = opts->has_gl ? opts->gl : DISPLAY_GL_MODE_ON;
            gtk_egl_init(mode);
#endif
        }
#endif
    }

    keycode_map = gd_get_keymap(&keycode_maplen, &keycode_xorgevdev);

#if defined(CONFIG_VTE)
    type_register_static(&char_gd_vc_type_info);
#endif
}

static void gtk_display_cleanup(void)
{
    GtkDisplayState *s = gtk_display_state;

    if (!s) {
        return;
    }
#ifdef CONFIG_X11
    if (GDK_IS_X11_DISPLAY(gdk_display_get_default())) {
        gdk_window_remove_filter(NULL, gd_native_focus_filter, s);
    }
#endif
    qemu_del_vm_change_state_handler(s->vmse);
    qemu_console_remove_notifier(&s->console_notifier);
    qemu_remove_mouse_mode_change_notifier(&s->mouse_mode_notifier);
    qemu_set_file_drag_poll(NULL);
    gd_clipboard_cleanup(s);
#ifdef CONFIG_GTK_WAYLAND_POINTER
    g_clear_pointer(&s->wayland_pointer, gd_wayland_pointer_free);
    s->ptr_owner = NULL;
#endif
    g_signal_handlers_disconnect_by_func(s->notebook,
                                         G_CALLBACK(gd_change_page), s);
    g_clear_pointer(&s->vcs, g_ptr_array_unref);
    g_clear_pointer(&s->window, gtk_widget_destroy);
    g_clear_object(&s->null_cursor);
    g_clear_pointer(&gtk_display_state, g_free);
}

static QemuDisplay qemu_display_gtk = {
    .type       = DISPLAY_TYPE_GTK,
    .early_init = early_gtk_display_init,
    .init       = gtk_display_init,
    .cleanup    = gtk_display_cleanup,
    .vc         = "vc",
};

static void register_gtk(void)
{
    qemu_display_register(&qemu_display_gtk);
}

type_init(register_gtk);

#ifdef CONFIG_OPENGL
module_dep("ui-opengl");
#endif
