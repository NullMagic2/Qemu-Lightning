/*
 * Module: lightning.qemu.venus_ops
 * Purpose: Thin QEMU PCI DMA, MemoryRegionCache, EventNotifier, IOThread, and QOM host-ops
 *          callback table for pure-Rust `lightning/venus-device`.
 * Created: 2026-12-24
 * SPDX-License-Identifier: GPL-2.0-or-later
 */
#include "lightning-internal.h"
#include "qapi/error.h"
#include "qapi/visitor.h"
#include "qemu/atomic.h"
#include "qemu/error-report.h"
#include "qemu/event_notifier.h"
#include "qemu/rcu.h"
#include "qemu/uuid.h"
#include "system/dma.h"
#include "system/iothread.h"
#include "system/memory_cached.h"
#include "system/runstate.h"

enum {
    VENUS_DOORBELL_PRIORITY = 2,
    VENUS_DOORBELL_BYTES = QLV_MMIO_REG_WORKER_STATE - QLV_MMIO_REG_DOORBELL,
    VENUS_RING_WINDOWS = 3,
};

typedef struct VenusQemuProp {
    LightningVenusU32Getter u32_getter;
    LightningVenusBoolGetter bool_getter;
    LightningVenusCallback release_cb;
    void *opaque;
} VenusQemuProp;

typedef struct VenusQemuHost {
    PCIDevice *device;
    MemoryRegion aperture;
    MemoryRegion *mappings;
    uint32_t max_mappings;
    MemoryRegionCache ring_cache[VENUS_RING_WINDOWS];
    MemoryRegion doorbell;
    EventNotifier doorbell_notifier;
    bool doorbell_installed, doorbell_eventfd, doorbell_main;
    LightningVenusCallback doorbell_mmio_cb;
    LightningVenusCallback doorbell_event_cb;
    void *doorbell_opaque;
    IOThread *iothread;
    AioContext *ctx;
    QEMUBH *io_bh, *main_bh, *irq_bh;
    QEMUTimer *timer, *reconnect;
    VMChangeStateEntry *vm_state;
    LightningVenusVmStateCb vm_state_cb;
    void *vm_state_opaque;
    VenusQemuProp worker_state_prop;
    VenusQemuProp ring_iothread_prop;
} VenusQemuHost;

static bool vq_bql_locked(void) { return bql_locked(); }
static int64_t vq_now_ms(void) { return qemu_clock_get_ms(QEMU_CLOCK_REALTIME); }

static void vq_uuid_generate(uint8_t *out)
{
    QemuUUID uuid;
    qemu_uuid_generate(&uuid);
    memcpy(out, uuid.data, sizeof(uuid.data));
}

static void vq_report_info(const char *msg) { info_report("%s", msg); }
static void vq_report_warn(const char *msg) { warn_report("%s", msg); }
static void vq_report_error(const char *msg) { error_report("%s", msg); }

static void vq_set_err(void *errp, int errno_val, const char *msg)
{
    if (errno_val) {
        error_setg_errno((Error **)errp, errno_val, "%s", msg);
    } else {
        error_setg((Error **)errp, "%s", msg);
    }
}

static void *vq_host_alloc(void *pci_device, uint32_t max_mappings)
{
    VenusQemuHost *h = g_new0(VenusQemuHost, 1);
    h->device = (PCIDevice *)pci_device;
    h->max_mappings = max_mappings;
    h->mappings = g_new0(MemoryRegion, max_mappings);
    for (unsigned i = 0; i < VENUS_RING_WINDOWS; i++) {
        address_space_cache_init_empty(&h->ring_cache[i]);
    }
    return h;
}

static void vq_host_free(void *opaque)
{
    VenusQemuHost *h = opaque;
    g_free(h->mappings);
    g_free(h);
}

static bool vq_pci_dma_read(void *opaque, uint64_t addr, uint8_t *buf, uint32_t bytes)
{
    VenusQemuHost *h = opaque;
    return pci_dma_read(h->device, addr, buf, bytes) == MEMTX_OK;
}

static bool vq_pci_dma_write(void *opaque, uint64_t addr, const uint8_t *buf, uint32_t bytes)
{
    VenusQemuHost *h = opaque;
    return pci_dma_write(h->device, addr, buf, bytes) == MEMTX_OK;
}

static bool vq_pci_dma_zero(void *opaque, uint64_t addr, uint32_t bytes)
{
    VenusQemuHost *h = opaque;
    return dma_memory_set(pci_get_address_space(h->device), addr, 0, bytes,
                          MEMTXATTRS_UNSPECIFIED) == MEMTX_OK;
}

static void vq_ring_cache_destroy(void *opaque)
{
    VenusQemuHost *h = opaque;
    for (unsigned i = 0; i < VENUS_RING_WINDOWS; i++) {
        address_space_cache_destroy(&h->ring_cache[i]);
        address_space_cache_init_empty(&h->ring_cache[i]);
    }
}

static bool vq_ring_cache_init(void *opaque, uint64_t control, uint64_t control_bytes,
                               uint64_t data, uint64_t data_bytes,
                               uint64_t response, uint32_t response_bytes)
{
    VenusQemuHost *h = opaque;
    const struct { uint64_t base, bytes; bool write; } wins[VENUS_RING_WINDOWS] = {
        {control, control_bytes, true},
        {data, data_bytes, false},
        {response, response_bytes, true},
    };
    for (unsigned i = 0; i < VENUS_RING_WINDOWS; i++) {
        int64_t mapped = address_space_cache_init(&h->ring_cache[i],
                                                  pci_get_address_space(h->device),
                                                  wins[i].base, wins[i].bytes, wins[i].write);
        if (mapped < 0 || (uint64_t)mapped != wins[i].bytes || !h->ring_cache[i].ptr) {
            vq_ring_cache_destroy(h);
            return false;
        }
    }
    return true;
}

static bool vq_ring_read(void *opaque, bool cached, uint32_t window, uint64_t base,
                         uint64_t offset, uint8_t *buf, uint32_t bytes)
{
    VenusQemuHost *h = opaque;
    if (!cached) {
        return pci_dma_read(h->device, base + offset, buf, bytes) == MEMTX_OK;
    }
    smp_mb();
    RCU_READ_LOCK_GUARD();
    return address_space_read_cached(&h->ring_cache[window], offset, buf, bytes) == MEMTX_OK;
}

static bool vq_ring_write(void *opaque, bool cached, uint32_t window, uint64_t base,
                          uint64_t offset, const uint8_t *buf, uint32_t bytes)
{
    VenusQemuHost *h = opaque;
    if (!cached) {
        return pci_dma_write(h->device, base + offset, buf, bytes) == MEMTX_OK;
    }
    smp_mb();
    RCU_READ_LOCK_GUARD();
    if (address_space_write_cached(&h->ring_cache[window], offset, buf, bytes) != MEMTX_OK) {
        return false;
    }
    address_space_cache_invalidate(&h->ring_cache[window], offset, bytes);
    return true;
}

static bool vq_ring_load32(void *opaque, bool cached, uint64_t base, uint32_t offset,
                           uint32_t *out)
{
    VenusQemuHost *h = opaque;
    MemTxResult res = MEMTX_OK;
    if (!cached) {
        return ldl_le_pci_dma(h->device, base + offset, out, MEMTXATTRS_UNSPECIFIED) == MEMTX_OK;
    }
    smp_mb();
    RCU_READ_LOCK_GUARD();
    *out = address_space_ldl_le_cached(&h->ring_cache[0], offset, MEMTXATTRS_UNSPECIFIED, &res);
    return res == MEMTX_OK;
}

static bool vq_ring_store32(void *opaque, bool cached, uint64_t base, uint32_t offset,
                            uint32_t value)
{
    VenusQemuHost *h = opaque;
    MemTxResult res = MEMTX_OK;
    if (!cached) {
        return stl_le_pci_dma(h->device, base + offset, value, MEMTXATTRS_UNSPECIFIED) == MEMTX_OK;
    }
    smp_mb();
    RCU_READ_LOCK_GUARD();
    address_space_stl_le_cached(&h->ring_cache[0], offset, value, MEMTXATTRS_UNSPECIFIED, &res);
    address_space_cache_invalidate(&h->ring_cache[0], offset, sizeof(value));
    return res == MEMTX_OK;
}

static bool vq_ring_store64(void *opaque, bool cached, uint64_t base, uint32_t offset,
                            uint64_t value)
{
    VenusQemuHost *h = opaque;
    MemTxResult res = MEMTX_OK;
    if (!cached) {
        return stq_le_pci_dma(h->device, base + offset, value, MEMTXATTRS_UNSPECIFIED) == MEMTX_OK;
    }
    smp_mb();
    RCU_READ_LOCK_GUARD();
    address_space_stq_le_cached(&h->ring_cache[0], offset, value, MEMTXATTRS_UNSPECIFIED, &res);
    address_space_cache_invalidate(&h->ring_cache[0], offset, sizeof(value));
    return res == MEMTX_OK;
}

static void vq_aperture_init(void *opaque, uint64_t aperture_bytes, uint32_t bar_index,
                             bool is_64bit)
{
    VenusQemuHost *h = opaque;
    memory_region_init(&h->aperture, OBJECT(h->device), "lightning-venus-aperture", aperture_bytes);
    pci_register_bar(h->device, bar_index,
                     PCI_BASE_ADDRESS_SPACE_MEMORY |
                         (is_64bit ? PCI_BASE_ADDRESS_MEM_TYPE_64 : 0) |
                         PCI_BASE_ADDRESS_MEM_PREFETCH,
                     &h->aperture);
}

static void vq_aperture_unparent(void *opaque)
{
    VenusQemuHost *h = opaque;
    object_unparent(OBJECT(&h->aperture));
}

static bool vq_mapping_create(void *opaque, uint32_t slot, uint64_t offset, uint64_t span, int fd)
{
    VenusQemuHost *h = opaque;
    Error *err = NULL;
    if (slot >= h->max_mappings) {
        return false;
    }
    if (!memory_region_init_ram_from_fd(&h->mappings[slot], OBJECT(h->device),
                                        "lightning-venus-blob", span, RAM_SHARED, fd, 0, &err)) {
        if (err) {
            error_report_err(err);
        }
        object_unparent(OBJECT(&h->mappings[slot]));
        return false;
    }
    memory_region_add_subregion(&h->aperture, offset, &h->mappings[slot]);
    return true;
}

static void vq_mapping_tx_begin(void *opaque) { memory_region_transaction_begin(); }

static void vq_mapping_detach(void *opaque, uint32_t slot)
{
    VenusQemuHost *h = opaque;
    memory_region_del_subregion(&h->aperture, &h->mappings[slot]);
}

static void vq_mapping_tx_commit(void *opaque) { memory_region_transaction_commit(); }

static void vq_mapping_unparent(void *opaque, uint32_t slot)
{
    VenusQemuHost *h = opaque;
    object_unparent(OBJECT(&h->mappings[slot]));
    memset(&h->mappings[slot], 0, sizeof(h->mappings[slot]));
}

static void vq_doorbell_event(EventNotifier *notifier)
{
    VenusQemuHost *h = container_of(notifier, VenusQemuHost, doorbell_notifier);
    if (event_notifier_test_and_clear(notifier) && h->doorbell_event_cb) {
        h->doorbell_event_cb(h->doorbell_opaque);
    }
}

static uint64_t vq_doorbell_read(void *opaque, hwaddr address, unsigned size) { return 0; }

static void vq_doorbell_write(void *opaque, hwaddr address, uint64_t value, unsigned size)
{
    VenusQemuHost *h = opaque;
    if (h->doorbell_mmio_cb) {
        h->doorbell_mmio_cb(h->doorbell_opaque);
    }
}

static const MemoryRegionOps vq_doorbell_ops = {
    .read = vq_doorbell_read,
    .write = vq_doorbell_write,
    .endianness = DEVICE_LITTLE_ENDIAN,
    .valid = {.min_access_size = 4, .max_access_size = 4},
    .impl = {.min_access_size = 4, .max_access_size = 4},
};

static bool vq_doorbell_install(void *opaque, bool has_iothread,
                                LightningVenusCallback mmio_write_cb,
                                LightningVenusCallback eventfd_cb,
                                void *cb_opaque, bool *out_eventfd_active)
{
    VenusQemuHost *h = opaque;
    MemoryRegion *bar = h->device->io_regions[LIGHTNING_CONTROL_BAR].memory;
    *out_eventfd_active = false;
    if (!bar || memory_region_size(bar) != QLV_CONTROL_BAR_BYTES) {
        return false;
    }
    h->doorbell_mmio_cb = mmio_write_cb;
    h->doorbell_event_cb = eventfd_cb;
    h->doorbell_opaque = cb_opaque;
    memory_region_init_io(&h->doorbell, OBJECT(h->device), &vq_doorbell_ops, h,
                          "lightning-venus-doorbell", VENUS_DOORBELL_BYTES);
    memory_region_add_subregion_overlap(bar, QLV_MMIO_REG_DOORBELL, &h->doorbell,
                                        VENUS_DOORBELL_PRIORITY);
    h->doorbell_installed = true;
    if (event_notifier_init(&h->doorbell_notifier, 0) == 0) {
        h->doorbell_eventfd = true;
        *out_eventfd_active = true;
        if (!has_iothread) {
            event_notifier_set_handler(&h->doorbell_notifier, vq_doorbell_event);
            h->doorbell_main = true;
        }
        memory_region_add_eventfd(&h->doorbell, 0, VENUS_DOORBELL_BYTES, false, 0,
                                  &h->doorbell_notifier);
    }
    return true;
}

static void vq_doorbell_watch(void *opaque, bool attach,
                              LightningVenusCallback eventfd_cb, void *cb_opaque)
{
    VenusQemuHost *h = opaque;
    if (!h->ctx) {
        return;
    }
    h->doorbell_event_cb = eventfd_cb;
    h->doorbell_opaque = cb_opaque;
    aio_set_event_notifier(h->ctx, &h->doorbell_notifier, attach ? vq_doorbell_event : NULL,
                           NULL, NULL);
}

static void vq_doorbell_remove(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (!h->doorbell_installed) {
        return;
    }
    if (h->doorbell_eventfd) {
        memory_region_del_eventfd(&h->doorbell, 0, VENUS_DOORBELL_BYTES, false, 0,
                                  &h->doorbell_notifier);
        if (h->doorbell_main) {
            event_notifier_set_handler(&h->doorbell_notifier, NULL);
            h->doorbell_main = false;
        }
        event_notifier_cleanup(&h->doorbell_notifier);
        h->doorbell_eventfd = false;
    }
    memory_region_del_subregion(h->device->io_regions[LIGHTNING_CONTROL_BAR].memory, &h->doorbell);
    object_unparent(OBJECT(&h->doorbell));
    h->doorbell_installed = false;
}

static void vq_vm_state_dispatch(void *opaque, bool running, RunState state)
{
    VenusQemuHost *h = opaque;
    if (h->vm_state_cb) {
        h->vm_state_cb(h->vm_state_opaque, running);
    }
}

static bool vq_iothread_start(void *opaque, LightningVenusCallback io_bh_cb,
                              LightningVenusVmStateCb vm_state_cb,
                              void *cb_opaque, void *errp, bool *out_paused)
{
    static unsigned instances;
    VenusQemuHost *h = opaque;
    g_autofree char *id = g_strdup_printf("venus-ring%u", instances++);
    h->iothread = iothread_create(id, (Error **)errp);
    if (!h->iothread) {
        return false;
    }
    h->ctx = iothread_get_aio_context(h->iothread);
    h->io_bh = aio_bh_new(h->ctx, io_bh_cb, cb_opaque);
    h->vm_state_cb = vm_state_cb;
    h->vm_state_opaque = cb_opaque;
    *out_paused = !runstate_is_running();
    h->vm_state = qemu_add_vm_change_state_handler(vq_vm_state_dispatch, h);
    return true;
}

static void vq_iothread_stop(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (!h->iothread) {
        return;
    }
    qemu_del_vm_change_state_handler(h->vm_state);
    h->vm_state = NULL;
    qemu_bh_delete(h->io_bh);
    h->io_bh = NULL;
    if (h->timer) {
        timer_free(h->timer);
        h->timer = NULL;
    }
    iothread_destroy(h->iothread);
    h->iothread = NULL;
    h->ctx = NULL;
}

static void vq_main_handles_init(void *opaque, LightningVenusCallback main_bh_cb,
                                 LightningVenusCallback irq_bh_cb,
                                 LightningVenusCallback reconnect_cb, void *cb_opaque)
{
    VenusQemuHost *h = opaque;
    h->main_bh = qemu_bh_new(main_bh_cb, cb_opaque);
    h->irq_bh = qemu_bh_new(irq_bh_cb, cb_opaque);
    h->reconnect = timer_new_ms(QEMU_CLOCK_REALTIME, reconnect_cb, cb_opaque);
}

static void vq_request_timer_init(void *opaque, bool on_iothread,
                                  LightningVenusCallback timeout_cb, void *cb_opaque)
{
    VenusQemuHost *h = opaque;
    h->timer = on_iothread && h->ctx
                   ? aio_timer_new(h->ctx, QEMU_CLOCK_REALTIME, SCALE_MS, timeout_cb, cb_opaque)
                   : timer_new_ms(QEMU_CLOCK_REALTIME, timeout_cb, cb_opaque);
}

static void vq_main_handles_free(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (h->timer) {
        timer_free(h->timer);
        h->timer = NULL;
    }
    if (h->reconnect) {
        timer_free(h->reconnect);
        h->reconnect = NULL;
    }
    if (h->main_bh) {
        qemu_bh_delete(h->main_bh);
        h->main_bh = NULL;
    }
    if (h->irq_bh) {
        qemu_bh_delete(h->irq_bh);
        h->irq_bh = NULL;
    }
}

static void vq_bh_schedule_io(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (h->io_bh) {
        qemu_bh_schedule(h->io_bh);
    }
}

static void vq_bh_schedule_main(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (h->main_bh) {
        qemu_bh_schedule(h->main_bh);
    }
}

static void vq_bh_schedule_irq(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (h->irq_bh) {
        qemu_bh_schedule(h->irq_bh);
    }
}

static void vq_timer_mod_request(void *opaque, int64_t expire_ms)
{
    VenusQemuHost *h = opaque;
    if (h->timer) {
        timer_mod(h->timer, expire_ms);
    }
}

static void vq_timer_del_request(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (h->timer) {
        timer_del(h->timer);
    }
}

static void vq_timer_mod_reconnect(void *opaque, int64_t expire_ms)
{
    VenusQemuHost *h = opaque;
    if (h->reconnect) {
        timer_mod(h->reconnect, expire_ms);
    }
}

static void vq_timer_del_reconnect(void *opaque)
{
    VenusQemuHost *h = opaque;
    if (h->reconnect) {
        timer_del(h->reconnect);
    }
}

static void vq_fd_set_handlers(void *opaque, bool on_iothread, int fd,
                               LightningVenusCallback read_cb,
                               LightningVenusCallback write_cb, void *cb_opaque)
{
    VenusQemuHost *h = opaque;
    if (on_iothread && h->ctx) {
        aio_set_fd_handler(h->ctx, fd, read_cb, write_cb, NULL, NULL, cb_opaque);
    } else {
        qemu_set_fd_handler(fd, read_cb, write_cb, cb_opaque);
    }
}

static void vq_get_u64_prop(Object *obj, Visitor *v, const char *name, void *opaque, Error **errp)
{
    uint64_t val = qatomic_read((const uint64_t *)opaque);
    visit_type_uint64(v, name, &val, errp);
}

static void vq_add_u64_prop(void *opaque, const char *name, const uint64_t *counter)
{
    VenusQemuHost *h = opaque;
    object_property_add(OBJECT(h->device), name, "uint64", vq_get_u64_prop, NULL, NULL,
                        (void *)counter);
}

static void vq_get_u32_prop(Object *obj, Visitor *v, const char *name, void *opaque, Error **errp)
{
    VenusQemuProp *p = opaque;
    uint32_t val = p->u32_getter(p->opaque);
    visit_type_uint32(v, name, &val, errp);
}

static void vq_add_u32_prop(void *opaque, const char *name,
                            LightningVenusU32Getter getter, void *cb_opaque)
{
    VenusQemuHost *h = opaque;
    h->worker_state_prop.u32_getter = getter;
    h->worker_state_prop.opaque = cb_opaque;
    object_property_add(OBJECT(h->device), name, "uint32", vq_get_u32_prop, NULL, NULL,
                        &h->worker_state_prop);
}

static void vq_get_bool_prop(Object *obj, Visitor *v, const char *name, void *opaque, Error **errp)
{
    VenusQemuProp *p = opaque;
    bool val = p->bool_getter(p->opaque);
    visit_type_bool(v, name, &val, errp);
}

static void vq_release_bool_prop(Object *obj, const char *name, void *opaque)
{
    VenusQemuProp *p = opaque;
    if (p->release_cb) {
        p->release_cb(p->opaque);
    }
}

static void vq_add_bool_release_prop(void *opaque, const char *name,
                                     LightningVenusBoolGetter getter,
                                     LightningVenusCallback release, void *cb_opaque)
{
    VenusQemuHost *h = opaque;
    h->ring_iothread_prop.bool_getter = getter;
    h->ring_iothread_prop.release_cb = release;
    h->ring_iothread_prop.opaque = cb_opaque;
    object_property_add(OBJECT(h->device), name, "bool", vq_get_bool_prop, NULL,
                        vq_release_bool_prop, &h->ring_iothread_prop);
}

const LightningVenusHostOps lightning_venus_qemu_ops = {
    .bql_locked = vq_bql_locked,
    .now_ms = vq_now_ms,
    .uuid_generate = vq_uuid_generate,
    .report_info = vq_report_info,
    .report_warn = vq_report_warn,
    .report_error = vq_report_error,
    .set_err = vq_set_err,
    .host_alloc = vq_host_alloc,
    .host_free = vq_host_free,
    .pci_dma_read = vq_pci_dma_read,
    .pci_dma_write = vq_pci_dma_write,
    .pci_dma_zero = vq_pci_dma_zero,
    .ring_cache_init = vq_ring_cache_init,
    .ring_cache_destroy = vq_ring_cache_destroy,
    .ring_read = vq_ring_read,
    .ring_write = vq_ring_write,
    .ring_load32 = vq_ring_load32,
    .ring_store32 = vq_ring_store32,
    .ring_store64 = vq_ring_store64,
    .aperture_init = vq_aperture_init,
    .aperture_unparent = vq_aperture_unparent,
    .mapping_create = vq_mapping_create,
    .mapping_tx_begin = vq_mapping_tx_begin,
    .mapping_detach = vq_mapping_detach,
    .mapping_tx_commit = vq_mapping_tx_commit,
    .mapping_unparent = vq_mapping_unparent,
    .doorbell_install = vq_doorbell_install,
    .doorbell_watch = vq_doorbell_watch,
    .doorbell_remove = vq_doorbell_remove,
    .iothread_start = vq_iothread_start,
    .iothread_stop = vq_iothread_stop,
    .main_handles_init = vq_main_handles_init,
    .request_timer_init = vq_request_timer_init,
    .main_handles_free = vq_main_handles_free,
    .bh_schedule_io = vq_bh_schedule_io,
    .bh_schedule_main = vq_bh_schedule_main,
    .bh_schedule_irq = vq_bh_schedule_irq,
    .timer_mod_request = vq_timer_mod_request,
    .timer_del_request = vq_timer_del_request,
    .timer_mod_reconnect = vq_timer_mod_reconnect,
    .timer_del_reconnect = vq_timer_del_reconnect,
    .fd_set_handlers = vq_fd_set_handlers,
    .add_u64_prop = vq_add_u64_prop,
    .add_u32_prop = vq_add_u32_prop,
    .add_bool_release_prop = vq_add_bool_release_prop,
};
