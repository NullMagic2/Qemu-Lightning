/*
 * GTK UI -- clipboard support
 *
 * Copyright (C) 2021 Gerd Hoffmann <kraxel@redhat.com>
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
 */

#include "qemu/osdep.h"
#include "qemu/error-report.h"
#include "qemu/main-loop.h"

#include "ui/gtk.h"

static QemuClipboardSelection gd_find_selection(GtkDisplayState *gd,
                                                GtkClipboard *clipboard)
{
    QemuClipboardSelection s;

    for (s = 0; s < QEMU_CLIPBOARD_SELECTION__COUNT; s++) {
        if (gd->gtkcb[s] == clipboard) {
            return s;
        }
    }
    return QEMU_CLIPBOARD_SELECTION_CLIPBOARD;
}

typedef struct GtkClipboardTargets {
    GtkDisplayState *display;
    QemuClipboardSelection selection;
} GtkClipboardTargets;

/* GTK owns the callback data until delivery. Detach it before replacing
 * the query or destroying the display. */
static void gd_clipboard_invalidate_targets(GtkDisplayState *gd,
                                            QemuClipboardSelection selection)
{
    GtkClipboardTargets *query = gd->cbquery[selection];

    if (query) {
        query->display = NULL;
        gd->cbquery[selection] = NULL;
    }
}

static void gd_clipboard_get_data(GtkClipboard     *clipboard,
                                  GtkSelectionData *selection_data,
                                  guint             selection_info,
                                  gpointer          data)
{
    GtkDisplayState *gd = data;
    QemuClipboardSelection s = gd_find_selection(gd, clipboard);
    QemuClipboardType type = selection_info;
    g_autoptr(QemuClipboardInfo) info = NULL;

    info = qemu_clipboard_info(s);
    if (!info) {
        return;
    }
    qemu_clipboard_info_ref(info);

    qemu_clipboard_request(info, type);
    while (info == qemu_clipboard_info(s) &&
           info->types[type].available &&
           info->types[type].data == NULL) {
        main_loop_wait(false);
    }

    if (info == qemu_clipboard_info(s) && gd->cbowner[s] &&
        info->types[type].data) {
        QemuClipboardContent *item = &info->types[type];
        if (type == QEMU_CLIPBOARD_TYPE_PNG && gtk_selection_data_get_target(selection_data) !=
            gdk_atom_intern_static_string("image/png")) {
            g_autoptr(GInputStream) in = g_memory_input_stream_new_from_data(item->data, item->size, NULL);
            g_autoptr(GdkPixbuf) image = gdk_pixbuf_new_from_stream(in, NULL, NULL);
            if (image && gdk_pixbuf_get_has_alpha(image) &&
                gtk_selection_data_get_target(selection_data) == gdk_atom_intern_static_string("image/jpeg")) {
                int w = gdk_pixbuf_get_width(image), h = gdk_pixbuf_get_height(image);
                GdkPixbuf *rgb = gdk_pixbuf_new(GDK_COLORSPACE_RGB, FALSE, 8, w, h);
                if (!rgb) {
                    return;
                }
                gdk_pixbuf_fill(rgb, 0xffffffff);
                gdk_pixbuf_composite(image, rgb, 0, 0, w, h, 0, 0, 1, 1,
                                     GDK_INTERP_NEAREST, 255);
                g_object_unref(image);
                image = rgb;
            }
            if (image) {
                gtk_selection_data_set_pixbuf(selection_data, image);
            }
        } else if (type == QEMU_CLIPBOARD_TYPE_TEXT) {
            gtk_selection_data_set_text(selection_data, item->data, item->size);
        } else {
            gtk_selection_data_set(selection_data, gtk_selection_data_get_target(selection_data),
                                   8, item->data, item->size);
        }
    } else {
        /* clipboard owner changed while waiting for the data */
    }
}

static void gd_clipboard_clear(GtkClipboard *clipboard,
                               gpointer data)
{
    GtkDisplayState *gd = data;
    QemuClipboardSelection s = gd_find_selection(gd, clipboard);

    gd->cbowner[s] = false;
}

static void gd_clipboard_update_info(GtkDisplayState *gd,
                                     QemuClipboardInfo *info)
{
    QemuClipboardSelection s = info->selection;
    bool self_update = info->owner == &gd->cbpeer;

    g_autoptr(GtkTargetList) list = NULL;
    GtkTargetEntry *targets;
    gint n_targets;

    /* The same owner delivered data requested by gd_clipboard_get_data(). */
    if (self_update || info == qemu_clipboard_info(s)) {
        return;
    }

    gd_clipboard_invalidate_targets(gd, s);
    if (s == QEMU_CLIPBOARD_SELECTION_CLIPBOARD) {
        qemu_clipboard_lightning_pending(&gd->cbpeer, false);
    }
    list = gtk_target_list_new(NULL, 0);
    if (info->types[QEMU_CLIPBOARD_TYPE_TEXT].available) {
        gtk_target_list_add_text_targets(list, 0);
    }
    if (info->types[QEMU_CLIPBOARD_TYPE_HTML].available) {
        gtk_target_list_add(list, gdk_atom_intern_static_string("text/html"), 0,
                            QEMU_CLIPBOARD_TYPE_HTML);
    }
    if (info->types[QEMU_CLIPBOARD_TYPE_PNG].available) {
        gtk_target_list_add_image_targets(list, QEMU_CLIPBOARD_TYPE_PNG, TRUE);
    }
    targets = gtk_target_table_new_from_list(list, &n_targets);

    gtk_clipboard_clear(gd->gtkcb[s]);
    if (targets) {
        gd->cbowner[s] = true;
        if (!gtk_clipboard_set_with_data(gd->gtkcb[s], targets, n_targets,
                                         gd_clipboard_get_data,
                                         gd_clipboard_clear, gd)) {
            gd->cbowner[s] = false;
            warn_report("Failed to set GTK clipboard");
        }
        gtk_target_table_free(targets, n_targets);
    }
    if (s == QEMU_CLIPBOARD_SELECTION_CLIPBOARD) {
        qemu_clipboard_lightning_published(&gd->cbpeer, gd->cbowner[s]);
    }
}

static void gd_clipboard_notify(Notifier *notifier, void *data)
{
    GtkDisplayState *gd =
        container_of(notifier, GtkDisplayState, cbpeer.notifier);
    QemuClipboardNotify *notify = data;

    switch (notify->type) {
    case QEMU_CLIPBOARD_UPDATE_INFO:
        gd_clipboard_update_info(gd, notify->info);
        return;
    case QEMU_CLIPBOARD_RESET_SERIAL:
        /* ignore */
        return;
    }
}

static void
gd_clipboard_request_text_received_callback(GtkClipboard *clipboard,
                                            const gchar *text,
                                            gpointer data)
{
    QemuClipboardInfo *info = (QemuClipboardInfo *)data;

    if (info == qemu_clipboard_info(info->selection)) {
        qemu_clipboard_set_text(info->owner, info, text);
    }
    qemu_clipboard_info_unref(info);
}

typedef struct GtkPhotoRead {
    GBytes *bytes;
    GFile *file;
} GtkPhotoRead;

static void gd_photo_free(gpointer data)
{
    GtkPhotoRead *photo = data;
    g_clear_pointer(&photo->bytes, g_bytes_unref);
    g_clear_object(&photo->file);
    g_free(photo);
}

static void gd_photo_dimensions(GdkPixbufLoader *loader, int w, int h, gpointer data)
{
    if (w <= 0 || h <= 0 || w > QL_CLIPBOARD_MAX_DIMENSION ||
        h > QL_CLIPBOARD_MAX_DIMENSION || (uint64_t)w * h > QL_CLIPBOARD_MAX_PIXELS) {
        *(bool *)data = true;
        gdk_pixbuf_loader_set_size(loader, 1, 1);
    }
}

static void gd_photo_encode(GTask *task, gpointer source, gpointer data, GCancellable *cancel)
{
    GtkPhotoRead *photo = data;
    g_autoptr(GInputStream) stream = NULL;
    g_autoptr(GdkPixbufLoader) loader = NULL;
    g_autoptr(GdkPixbuf) oriented = NULL;
    g_autoptr(GError) error = NULL;
    g_autofree uint8_t *chunk = g_malloc(65536);
    bool oversized = false;
    size_t total = 0;
    char *png = NULL;
    gsize length = 0;

    if (photo->file) {
        g_autoptr(GFileInfo) fsinfo = g_file_query_filesystem_info(photo->file,
            G_FILE_ATTRIBUTE_FILESYSTEM_REMOTE, NULL, NULL);
        g_autoptr(GFileInfo) info = g_file_query_info(photo->file,
            "standard::type,standard::size", G_FILE_QUERY_INFO_NOFOLLOW_SYMLINKS, NULL, NULL);
        if (!fsinfo || g_file_info_get_attribute_boolean(fsinfo, G_FILE_ATTRIBUTE_FILESYSTEM_REMOTE) ||
            !info || g_file_info_get_file_type(info) != G_FILE_TYPE_REGULAR ||
            g_file_info_get_size(info) > QL_CLIPBOARD_PNG_LIMIT) {
            goto done;
        }
        stream = G_INPUT_STREAM(g_file_read(photo->file, NULL, NULL));
    } else {
        stream = g_memory_input_stream_new_from_bytes(photo->bytes);
    }
    if (!stream) {
        goto done;
    }
    /* The decoder reads content, not a filename or an extension. Use a
     * worker so loading a large photograph does not stall guest display. */
    for (;;) {
        gssize n = g_input_stream_read(stream, chunk, 65536, NULL, &error);
        if (n <= 0) {
            break;
        }
        if (!loader) {
            /* A private codec directory is used by portable installations.
             * The desktop sandbox only sees system-installed HEVC plugins. */
            if (g_getenv("LIBHEIF_PLUGIN_PATH") && n >= 12 && !memcmp(chunk + 4, "ftyp", 4) &&
                (!memcmp(chunk + 8, "heic", 4) || !memcmp(chunk + 8, "heix", 4) ||
                 !memcmp(chunk + 8, "hevc", 4) || !memcmp(chunk + 8, "hevx", 4) ||
                 !memcmp(chunk + 8, "mif1", 4))) {
                loader = gdk_pixbuf_loader_new_with_type("heif/avif", NULL);
            }
            if (!loader) {
                loader = gdk_pixbuf_loader_new();
            }
            g_signal_connect(loader, "size-prepared", G_CALLBACK(gd_photo_dimensions), &oversized);
        }
        total += n;
        if (total > QL_CLIPBOARD_PNG_LIMIT ||
            !gdk_pixbuf_loader_write(loader, chunk, n, &error) || oversized) {
            oversized = true;
            break;
        }
    }
    if (!loader || !gdk_pixbuf_loader_close(loader, NULL) || error ||
        oversized || !gdk_pixbuf_loader_get_pixbuf(loader)) {
        goto done;
    }
    if (photo->bytes && qemu_clipboard_png_size_ok(g_bytes_get_data(photo->bytes, NULL),
                                                   g_bytes_get_size(photo->bytes))) {
        g_task_return_pointer(task, g_bytes_ref(photo->bytes), (GDestroyNotify)g_bytes_unref);
        return;
    }
    oriented = gdk_pixbuf_apply_embedded_orientation(gdk_pixbuf_loader_get_pixbuf(loader));
    if (oriented) {
        const char *icc = gdk_pixbuf_get_option(oriented, "icc-profile");
        if (gdk_pixbuf_save_to_buffer(oriented, &png, &length, "png", NULL,
                                      "compression", "1", icc ? "icc-profile" : NULL, icc, NULL) &&
            length <= QL_CLIPBOARD_PNG_LIMIT) {
            g_task_return_pointer(task, g_bytes_new_take(png, length), (GDestroyNotify)g_bytes_unref);
            return;
        }
    }
    g_free(png);
done:
    g_task_return_pointer(task, NULL, NULL);
}

static void gd_photo_received(GtkClipboard *cb, GtkSelectionData *sel, gpointer data);

static void gd_request_photo(QemuClipboardInfo *info)
{
    GtkDisplayState *gd = container_of(info->owner, GtkDisplayState, cbpeer);
    if (gd->photo_targets && gd->photo_index < gd->photo_targets->len) {
        GdkAtom target = g_array_index(gd->photo_targets, GdkAtom, gd->photo_index++);
        gtk_clipboard_request_contents(gd->gtkcb[info->selection], target,
                                       gd_photo_received, qemu_clipboard_info_ref(info));
    } else {
        qemu_clipboard_set_data(info->owner, info, QEMU_CLIPBOARD_TYPE_PNG, 0, NULL, true);
    }
}

static void gd_photo_done(GObject *source, GAsyncResult *result, gpointer data)
{
    g_autoptr(QemuClipboardInfo) info = data;
    g_autoptr(GBytes) png = g_task_propagate_pointer(G_TASK(result), NULL);
    if (info == qemu_clipboard_info(info->selection)) {
        if (!png) {
            gd_request_photo(info);
            return;
        }
        qemu_clipboard_set_data(info->owner, info, QEMU_CLIPBOARD_TYPE_PNG,
            g_bytes_get_size(png), g_bytes_get_data(png, NULL), true);
    }
}

static void gd_photo_received(GtkClipboard *cb, GtkSelectionData *sel, gpointer data)
{
    g_autoptr(QemuClipboardInfo) info = data;
    if (info != qemu_clipboard_info(info->selection)) {
        return;
    }
    GtkPhotoRead *photo = g_new0(GtkPhotoRead, 1);
    GdkAtom target = gtk_selection_data_get_target(sel);
    int n = gtk_selection_data_get_length(sel);
    const guchar *bytes = gtk_selection_data_get_data(sel);
    bool gnome_files = target == gdk_atom_intern_static_string("x-special/gnome-copied-files");
    bool uri_list = target == gdk_atom_intern_static_string("text/uri-list");
    if (gnome_files || uri_list) {
        if (n > 0 && n < 65536 && !memchr(bytes, 0, n)) {
            g_autofree char *list = g_strndup((const char *)bytes, n);
            const char *uris = list;
            if (gnome_files) {
                char *newline = strchr(list, '\n');
                if (newline) {
                    *newline = 0;
                }
                uris = newline && (!strcmp(list, "copy") || !strcmp(list, "cut")) ? newline + 1 : "";
            }
            g_auto(GStrv) entries = g_uri_list_extract_uris(uris);
            if (g_strv_length(entries) == 1) {
                g_autofree char *hostname = NULL;
                g_autofree char *path = g_filename_from_uri(entries[0], &hostname, NULL);
                if (path && (!hostname || !*hostname || !g_ascii_strcasecmp(hostname, "localhost"))) {
                    photo->file = g_file_new_for_path(path);
                }
            }
        }
    } else if (n > 0 && n <= QL_CLIPBOARD_PNG_LIMIT) {
        photo->bytes = g_bytes_new(bytes, n);
    }
    if (!photo->bytes && !photo->file) {
        gd_photo_free(photo);
        gd_request_photo(info);
        return;
    }
    g_autoptr(GTask) task = g_task_new(NULL, NULL, gd_photo_done, qemu_clipboard_info_ref(info));
    g_task_set_task_data(task, photo, gd_photo_free);
    g_task_run_in_thread(task, gd_photo_encode);
}

static void gd_html_received(GtkClipboard *cb, GtkSelectionData *sel, gpointer data)
{
    g_autoptr(QemuClipboardInfo) info = data;
    int len = gtk_selection_data_get_length(sel);
    const gchar *raw = (const gchar *)gtk_selection_data_get_data(sel);
    g_autofree gchar *markup = NULL;
    if (info != qemu_clipboard_info(info->selection)) {
        return;
    }
    if (len > 0 && len <= QL_CLIPBOARD_HTML_LIMIT * 2) {
        if (len >= 2 && ((guchar)raw[0] == 0xff && (guchar)raw[1] == 0xfe)) {
            markup = g_convert(raw + 2, len - 2, "UTF-8", "UTF-16LE", NULL, NULL, NULL);
        } else if (len >= 2 && ((guchar)raw[0] == 0xfe && (guchar)raw[1] == 0xff)) {
            markup = g_convert(raw + 2, len - 2, "UTF-8", "UTF-16BE", NULL, NULL, NULL);
        } else {
            while (len && !raw[len-1]) {
                len--;
            }
            if (g_utf8_validate(raw, len, NULL)) {
                markup = g_strndup(raw, len);
            }
        }
    }
    gsize size = markup ? strlen(markup) : 0;
    qemu_clipboard_set_data(info->owner, info, QEMU_CLIPBOARD_TYPE_HTML,
                           size <= QL_CLIPBOARD_HTML_LIMIT ? size : 0, markup, true);
}

static void gd_files_received(GtkClipboard *cb, GtkSelectionData *sel, gpointer data)
{
    g_autoptr(QemuClipboardInfo) info = data;
    if (info != qemu_clipboard_info(info->selection)) {
        return;
    }
    GdkAtom target = gtk_selection_data_get_target(sel);
    int n = gtk_selection_data_get_length(sel);
    const guchar *bytes = gtk_selection_data_get_data(sel);
    bool gnome_files = target == gdk_atom_intern_static_string("x-special/gnome-copied-files");
    g_autoptr(GByteArray) out = g_byte_array_new();
    if (n > 0 && n < 262144 && !memchr(bytes, 0, n)) {
        g_autofree char *list = g_strndup((const char *)bytes, n);
        const char *uris = list;
        if (gnome_files) {
            char *newline = strchr(list, '\n');
            if (newline) {
                *newline = 0;
            }
            uris = newline && (!strcmp(list, "copy") || !strcmp(list, "cut")) ? newline + 1 : "";
        }
        g_auto(GStrv) entries = g_uri_list_extract_uris(uris);
        guint count = 0;
        for (guint i = 0; entries && entries[i] && count < QL_CLIPBOARD_MAX_FILES; i++) {
            g_autofree char *hostname = NULL;
            g_autofree char *local = g_filename_from_uri(entries[i], &hostname, NULL);
            if (!local || !*local ||
                (hostname && *hostname && g_ascii_strcasecmp(hostname, "localhost"))) {
                continue;
            }
            g_autoptr(GFile) file = g_file_new_for_path(local);
            g_autoptr(GFileInfo) fsinfo = g_file_query_filesystem_info(file,
                G_FILE_ATTRIBUTE_FILESYSTEM_REMOTE, NULL, NULL);
            g_autoptr(GFileInfo) finfo = g_file_query_info(file,
                "standard::type", G_FILE_QUERY_INFO_NOFOLLOW_SYMLINKS, NULL, NULL);
            if (!fsinfo ||
                g_file_info_get_attribute_boolean(fsinfo, G_FILE_ATTRIBUTE_FILESYSTEM_REMOTE) ||
                !finfo) {
                continue;
            }
            GFileType ftype = g_file_info_get_file_type(finfo);
            if (ftype != G_FILE_TYPE_REGULAR && ftype != G_FILE_TYPE_DIRECTORY) {
                continue;
            }
            if (!g_utf8_validate(local, -1, NULL)) {
                continue;
            }
            g_byte_array_append(out, (const guint8 *)local, strlen(local) + 1);
            count++;
        }
    }
    qemu_clipboard_set_data(info->owner, info, QEMU_CLIPBOARD_TYPE_FILES,
                            out->len, out->len ? out->data : NULL, true);
}

static void gd_clipboard_request(QemuClipboardInfo *info,
                                 QemuClipboardType type)
{
    GtkDisplayState *gd = container_of(info->owner, GtkDisplayState, cbpeer);

    /* Do not restart an in-flight async GTK/GTask request on repeated polls. */
    if (gd->cb_requested_info != info) {
        gd->cb_requested_info = info;
        memset(gd->cb_requested, 0, sizeof(gd->cb_requested));
    }
    if (type >= QEMU_CLIPBOARD_TYPE__COUNT || gd->cb_requested[type]) {
        return;
    }
    gd->cb_requested[type] = true;

    switch (type) {
    case QEMU_CLIPBOARD_TYPE_TEXT:
        qemu_clipboard_info_ref(info);
        gtk_clipboard_request_text(gd->gtkcb[info->selection],
                                   gd_clipboard_request_text_received_callback,
                                   info);
        break;
    case QEMU_CLIPBOARD_TYPE_HTML:
        gtk_clipboard_request_contents(gd->gtkcb[info->selection], gd->html_target,
                                       gd_html_received, qemu_clipboard_info_ref(info));
        break;
    case QEMU_CLIPBOARD_TYPE_PNG:
        gd_request_photo(info);
        break;
    case QEMU_CLIPBOARD_TYPE_FILES:
        gtk_clipboard_request_contents(gd->gtkcb[info->selection], gd->files_target,
                                       gd_files_received, qemu_clipboard_info_ref(info));
        break;
    default:
        break;
    }
}

static void gd_clipboard_owner_change_targets_received_callback(
    GtkClipboard *clipboard,
    GdkAtom *targets,
    gint n_targets,
    gpointer data)
{
    g_autofree GtkClipboardTargets *query = data;
    g_autoptr(QemuClipboardInfo) info = NULL;
    GtkDisplayState *gd = query->display;
    QemuClipboardSelection selection = query->selection;

    /* A later owner or console cleanup wins over a delayed reply. */
    if (!gd) {
        return;
    }

    gd->cbquery[selection] = NULL;
    if (selection == QEMU_CLIPBOARD_SELECTION_CLIPBOARD) {
        qemu_clipboard_lightning_pending(&gd->cbpeer, false);
    }
    if (gd->cbowner[selection]) {
        return;
    }
    info = qemu_clipboard_info_new(&gd->cbpeer, selection);
    info->types[QEMU_CLIPBOARD_TYPE_TEXT].available =
        targets && n_targets > 0 && gtk_targets_include_text(targets, n_targets);
    if (selection == QEMU_CLIPBOARD_SELECTION_CLIPBOARD) {
        gd->html_target = GDK_NONE;
        gd->files_target = GDK_NONE;
        gd->cb_requested_info = NULL;
        memset(gd->cb_requested, 0, sizeof(gd->cb_requested));
        gd->cb_requested_info = NULL;
    g_clear_pointer(&gd->photo_targets, g_array_unref);
        gd->photo_targets = g_array_new(FALSE, FALSE, sizeof(GdkAtom));
        gd->photo_index = 0;
        GdkAtom files = GDK_NONE;
        for (int i = 0; i < n_targets; i++) {
            g_autofree char *name = gdk_atom_name(targets[i]);
            if (!g_ascii_strcasecmp(name, "text/html") ||
                !g_ascii_strcasecmp(name, "text/html;charset=utf-8")) {
                gd->html_target = targets[i];
            } else if (!g_ascii_strcasecmp(name, "image/png")) {
                g_array_prepend_val(gd->photo_targets, targets[i]);
            } else if (g_str_has_prefix(name, "image/")) {
                g_array_append_val(gd->photo_targets, targets[i]);
            } else if (!strcmp(name, "x-special/gnome-copied-files") ||
                       (files == GDK_NONE && !strcmp(name, "text/uri-list"))) {
                files = targets[i];
            }
        }
        if (files != GDK_NONE) {
            gd->files_target = files;
            g_array_append_val(gd->photo_targets, files);
        }
        info->types[QEMU_CLIPBOARD_TYPE_PNG].available = gd->photo_targets->len != 0;
        info->types[QEMU_CLIPBOARD_TYPE_HTML].available = gd->html_target != GDK_NONE;
        info->types[QEMU_CLIPBOARD_TYPE_FILES].available = gd->files_target != GDK_NONE;
    }
    qemu_clipboard_update(info);
}

static void gd_clipboard_read_targets(GtkDisplayState *gd,
                                     QemuClipboardSelection selection)
{
    GtkClipboardTargets *query = g_new(GtkClipboardTargets, 1);

    gd_clipboard_invalidate_targets(gd, selection);
    query->display = gd;
    query->selection = selection;
    gd->cbquery[selection] = query;
    if (selection == QEMU_CLIPBOARD_SELECTION_CLIPBOARD) {
        qemu_clipboard_lightning_pending(&gd->cbpeer, true);
    }
    gtk_clipboard_request_targets(gd->gtkcb[selection],
        gd_clipboard_owner_change_targets_received_callback, query);
}

static void gd_owner_change(GtkClipboard *clipboard,
                            GdkEvent *event,
                            gpointer data)
{
    GtkDisplayState *gd = data;
    QemuClipboardSelection s = gd_find_selection(gd, clipboard);

    bool released = event->owner_change.reason != GDK_OWNER_CHANGE_NEW_OWNER;

    if (gd->cbowner[s]) {
        return;
    }
#ifdef GDK_WINDOWING_X11
    if (GDK_IS_X11_DISPLAY(gtk_clipboard_get_display(clipboard)) &&
        !event->owner_change.owner) {
        released = true;
    }
#endif
    if (!released) {
        gd_clipboard_read_targets(gd, s);
    } else {
        gd_clipboard_invalidate_targets(gd, s);
        if (s == QEMU_CLIPBOARD_SELECTION_CLIPBOARD) {
            g_autoptr(QemuClipboardInfo) empty =
                qemu_clipboard_info_new(&gd->cbpeer, s);

            qemu_clipboard_lightning_pending(&gd->cbpeer, false);
            qemu_clipboard_set_text(&gd->cbpeer, empty, "");
        } else {
            qemu_clipboard_peer_release(&gd->cbpeer, s);
        }
    }
}

void gd_clipboard_init(GtkDisplayState *gd)
{
    gd->cbpeer.name = "gtk";
    gd->cbpeer.notifier.notify = gd_clipboard_notify;
    gd->cbpeer.request = gd_clipboard_request;
    qemu_clipboard_peer_register(&gd->cbpeer);

    gd->gtkcb[QEMU_CLIPBOARD_SELECTION_CLIPBOARD] =
        gtk_clipboard_get(GDK_SELECTION_CLIPBOARD);
    gd->gtkcb[QEMU_CLIPBOARD_SELECTION_PRIMARY] =
        gtk_clipboard_get(GDK_SELECTION_PRIMARY);
    gd->gtkcb[QEMU_CLIPBOARD_SELECTION_SECONDARY] =
        gtk_clipboard_get(GDK_SELECTION_SECONDARY);

    g_signal_connect(gd->gtkcb[QEMU_CLIPBOARD_SELECTION_CLIPBOARD],
                     "owner-change", G_CALLBACK(gd_owner_change), gd);
    g_signal_connect(gd->gtkcb[QEMU_CLIPBOARD_SELECTION_PRIMARY],
                     "owner-change", G_CALLBACK(gd_owner_change), gd);
    g_signal_connect(gd->gtkcb[QEMU_CLIPBOARD_SELECTION_SECONDARY],
                     "owner-change", G_CALLBACK(gd_owner_change), gd);
    qemu_clipboard_lightning_host(&gd->cbpeer);
    gd_clipboard_read_targets(gd, QEMU_CLIPBOARD_SELECTION_CLIPBOARD);
}

void gd_clipboard_cleanup(GtkDisplayState *gd)
{
    if (!gd->cbpeer.name) {
        return;
    }
    for (QemuClipboardSelection s = 0; s < QEMU_CLIPBOARD_SELECTION__COUNT; s++) {
        g_signal_handlers_disconnect_by_data(gd->gtkcb[s], gd);
        gd_clipboard_invalidate_targets(gd, s);
        if (gd->cbowner[s]) {
            gtk_clipboard_clear(gd->gtkcb[s]);
        }
    }
    qemu_clipboard_lightning_host(NULL);
    qemu_clipboard_peer_unregister(&gd->cbpeer);
    g_clear_pointer(&gd->photo_targets, g_array_unref);
    gd->cbpeer.name = NULL;
}
