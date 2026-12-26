/*
 * GTK pointer capture on Wayland
 *
 * SPDX-License-Identifier: GPL-2.0-or-later
 */

#include "qemu/osdep.h"
#include "ui/gtk.h"
#include "ui/input.h"
#include "pointer-constraints-unstable-v1-client.h"
#include "relative-pointer-unstable-v1-client.h"

struct GtkWaylandPointer {
    GdkDisplay *display;
    struct zwp_pointer_constraints_v1 *constraints;
    struct zwp_relative_pointer_manager_v1 *relative_manager;
    struct zwp_confined_pointer_v1 *confined;
    struct zwp_locked_pointer_v1 *locked;
    struct zwp_relative_pointer_v1 *relative;
    bool lock_active;
    double remainder_x;
    double remainder_y;
};

static void pointer_global(void *opaque, struct wl_registry *registry,
                           uint32_t id, const char *interface, uint32_t version)
{
    GtkWaylandPointer *p = opaque;

    if (g_str_equal(interface, zwp_pointer_constraints_v1_interface.name)) {
        p->constraints = wl_registry_bind(registry, id,
                                          &zwp_pointer_constraints_v1_interface,
                                          1);
    } else if (g_str_equal(interface,
                           zwp_relative_pointer_manager_v1_interface.name)) {
        p->relative_manager = wl_registry_bind(registry, id,
                                    &zwp_relative_pointer_manager_v1_interface,
                                    1);
    }
}

static void pointer_global_remove(void *opaque, struct wl_registry *registry,
                                  uint32_t id)
{
}

static const struct wl_registry_listener pointer_registry_listener = {
    .global = pointer_global,
    .global_remove = pointer_global_remove,
};

GtkWaylandPointer *gd_wayland_pointer_new(GdkDisplay *display)
{
    GtkWaylandPointer *p;
    struct wl_display *wl_display;
    struct wl_registry *registry;

    if (!GDK_IS_WAYLAND_DISPLAY(display)) {
        return NULL;
    }

    p = g_new0(GtkWaylandPointer, 1);
    p->display = display;
    wl_display = gdk_wayland_display_get_wl_display(display);
    registry = wl_display_get_registry(wl_display);
    wl_registry_add_listener(registry, &pointer_registry_listener, p);
    wl_display_roundtrip(wl_display);
    wl_registry_destroy(registry);

    return p;
}

static void pointer_locked(void *opaque, struct zwp_locked_pointer_v1 *lock)
{
    GtkWaylandPointer *p = opaque;

    p->lock_active = true;
}

static void pointer_unlocked(void *opaque, struct zwp_locked_pointer_v1 *lock)
{
    GtkWaylandPointer *p = opaque;

    p->lock_active = false;
    p->remainder_x = 0;
    p->remainder_y = 0;
}

static const struct zwp_locked_pointer_v1_listener lock_listener = {
    .locked = pointer_locked,
    .unlocked = pointer_unlocked,
};

static void relative_motion(void *opaque, struct zwp_relative_pointer_v1 *rel,
                            uint32_t time_hi, uint32_t time_lo,
                            wl_fixed_t dx, wl_fixed_t dy,
                            wl_fixed_t dx_raw, wl_fixed_t dy_raw)
{
    VirtualConsole *vc = opaque;
    GtkWaylandPointer *p = vc->s->wayland_pointer;
    QemuConsole *con = vc->gfx.dcl.con;
    int x, y;

    if (!p->lock_active || vc->s->ptr_owner != vc || qemu_input_is_absolute(con)) {
        return;
    }

    p->remainder_x += wl_fixed_to_double(dx) / vc->gfx.scale_x;
    p->remainder_y += wl_fixed_to_double(dy) / vc->gfx.scale_y;
    x = (int)p->remainder_x;
    y = (int)p->remainder_y;

    if (x || y) {
        p->remainder_x -= x;
        p->remainder_y -= y;
        qemu_input_queue_rel(con, INPUT_AXIS_X, x);
        qemu_input_queue_rel(con, INPUT_AXIS_Y, y);
        qemu_input_event_sync();
    }
}

static const struct zwp_relative_pointer_v1_listener relative_listener = {
    .relative_motion = relative_motion,
};

static struct wl_region *pointer_region(VirtualConsole *vc)
{
    GtkWidget *widget = vc->gfx.drawing_area;
    GtkWidget *toplevel = gtk_widget_get_toplevel(widget);
    struct wl_compositor *compositor = gdk_wayland_display_get_wl_compositor(
        gtk_widget_get_display(widget));
    struct wl_region *region;
    int x, y;

    if (!gtk_widget_translate_coordinates(widget, toplevel, 0, 0, &x, &y)) {
        return NULL;
    }

    region = wl_compositor_create_region(compositor);
    wl_region_add(region, x, y, gtk_widget_get_allocated_width(widget),
                  gtk_widget_get_allocated_height(widget));
    return region;
}

bool gd_wayland_pointer_grab(VirtualConsole *vc)
{
    GtkWaylandPointer *p = vc->s->wayland_pointer;
    GtkWidget *widget = vc->gfx.drawing_area;
    GdkWindow *window = gtk_widget_get_window(gtk_widget_get_toplevel(widget));
    GdkSeat *seat = gdk_display_get_default_seat(p->display);
    struct wl_surface *surface = gdk_wayland_window_get_wl_surface(window);
    struct wl_pointer *pointer = gdk_wayland_device_get_wl_pointer(
        gdk_seat_get_pointer(seat));
    struct wl_region *region;
    bool absolute = qemu_input_is_absolute(vc->gfx.dcl.con);

    if (!p->constraints || !surface || !pointer ||
        (!absolute && !p->relative_manager)) {
        return false;
    }

    region = pointer_region(vc);
    if (!region) {
        return false;
    }

    if (p->confined || p->locked || p->relative) {
        gd_wayland_pointer_ungrab(p);
    }

    if (absolute) {
        p->confined = zwp_pointer_constraints_v1_confine_pointer(
            p->constraints, surface, pointer, region,
            ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT);
    } else {
        p->locked = zwp_pointer_constraints_v1_lock_pointer(
            p->constraints, surface, pointer, region,
            ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT);
        zwp_locked_pointer_v1_add_listener(p->locked, &lock_listener, p);
        p->relative = zwp_relative_pointer_manager_v1_get_relative_pointer(
            p->relative_manager, pointer);
        zwp_relative_pointer_v1_add_listener(p->relative, &relative_listener, vc);
    }
    wl_region_destroy(region);
    wl_display_flush(gdk_wayland_display_get_wl_display(p->display));
    return true;
}

void gd_wayland_pointer_resize(VirtualConsole *vc)
{
    GtkWaylandPointer *p = vc->s->wayland_pointer;
    struct wl_region *region;

    if (!p || vc->s->ptr_owner != vc || !(p->confined || p->locked)) {
        return;
    }

    region = pointer_region(vc);
    if (!region) {
        return;
    }

    if (p->confined) {
        zwp_confined_pointer_v1_set_region(p->confined, region);
    } else {
        zwp_locked_pointer_v1_set_region(p->locked, region);
    }
    wl_region_destroy(region);
    gtk_widget_queue_draw(vc->gfx.drawing_area);
}

void gd_wayland_pointer_ungrab(GtkWaylandPointer *p)
{
    g_clear_pointer(&p->relative, zwp_relative_pointer_v1_destroy);
    g_clear_pointer(&p->locked, zwp_locked_pointer_v1_destroy);
    g_clear_pointer(&p->confined, zwp_confined_pointer_v1_destroy);
    p->lock_active = false;
    p->remainder_x = 0;
    p->remainder_y = 0;
    wl_display_flush(gdk_wayland_display_get_wl_display(p->display));
}

void gd_wayland_pointer_free(GtkWaylandPointer *p)
{
    gd_wayland_pointer_ungrab(p);
    g_clear_pointer(&p->relative_manager, zwp_relative_pointer_manager_v1_destroy);
    g_clear_pointer(&p->constraints, zwp_pointer_constraints_v1_destroy);
    g_free(p);
}
