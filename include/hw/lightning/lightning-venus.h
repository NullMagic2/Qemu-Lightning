/* Module: lightning.qemu.venus
 * Purpose: Own the native Vulkan DMA mailbox and real exported-FD aperture in Rust.
 * Created: 2026-10-09. Architecture: Rust (`lightning/venus-device`) owns the Venus
 * state machine, MMIO, shared ring, supervision, POSIX socket I/O and aperture table;
 * QEMU supplies opaque host callbacks via `LightningVenusHostOps`.
 * SPDX-License-Identifier: GPL-2.0-or-later */
#ifndef HW_MISC_LIGHTNING_VENUS_H
#define HW_MISC_LIGHTNING_VENUS_H
#include "hw/pci/pci_device.h"
#include "../../../lightning/guest-vulkan/transport.h"
typedef struct LightningVenus LightningVenus;
enum {
    LIGHTNING_VENUS_REG_BASE = 0x200,
    LIGHTNING_VENUS_REG_MAGIC = QLV_MMIO_REG_MAGIC,
    LIGHTNING_VENUS_REG_CAPABILITIES = QLV_MMIO_REG_CAPABILITIES,
    LIGHTNING_VENUS_REG_REQUEST_LO = QLV_MMIO_REG_REQUEST_LO,
    LIGHTNING_VENUS_REG_REQUEST_HI = QLV_MMIO_REG_REQUEST_HI,
    LIGHTNING_VENUS_REG_REQUEST_BYTES = QLV_MMIO_REG_REQUEST_BYTES,
    LIGHTNING_VENUS_REG_RESPONSE_LO = QLV_MMIO_REG_RESPONSE_LO,
    LIGHTNING_VENUS_REG_RESPONSE_HI = QLV_MMIO_REG_RESPONSE_HI,
    LIGHTNING_VENUS_REG_RESPONSE_CAPACITY = QLV_MMIO_REG_RESPONSE_CAPACITY,
    LIGHTNING_VENUS_REG_RESPONSE_BYTES = QLV_MMIO_REG_RESPONSE_BYTES,
    LIGHTNING_VENUS_REG_STATUS = QLV_MMIO_REG_STATUS,
    LIGHTNING_VENUS_REG_COMMAND = QLV_MMIO_REG_COMMAND,
    LIGHTNING_VENUS_REG_IRQ = QLV_MMIO_REG_IRQ,
    LIGHTNING_VENUS_REG_IRQ_ENABLE = QLV_MMIO_REG_IRQ_ENABLE,
    LIGHTNING_VENUS_REG_EVENT = QLV_MMIO_REG_EVENT,
    LIGHTNING_VENUS_REG_EVENT_STATUS = QLV_MMIO_REG_EVENT_STATUS,
    LIGHTNING_VENUS_REG_APERTURE_BAR = QLV_MMIO_REG_APERTURE_BAR,
    LIGHTNING_VENUS_REG_APERTURE_MIB = QLV_MMIO_REG_APERTURE_MIB,
    LIGHTNING_VENUS_REG_RING_LO = QLV_MMIO_REG_RING_LO,
    LIGHTNING_VENUS_REG_RING_HI = QLV_MMIO_REG_RING_HI,
    LIGHTNING_VENUS_REG_RING_DATA_LO = QLV_MMIO_REG_RING_DATA_LO,
    LIGHTNING_VENUS_REG_RING_DATA_HI = QLV_MMIO_REG_RING_DATA_HI,
    LIGHTNING_VENUS_REG_RING_STATUS = QLV_MMIO_REG_RING_STATUS,
    LIGHTNING_VENUS_REG_DOORBELL = QLV_MMIO_REG_DOORBELL,
    LIGHTNING_VENUS_REG_WORKER_STATE = QLV_MMIO_REG_WORKER_STATE,
    LIGHTNING_VENUS_REG_WORKER_EPOCH = QLV_MMIO_REG_WORKER_EPOCH,
    LIGHTNING_VENUS_REG_END = QLV_MMIO_REG_END,
    LIGHTNING_VENUS_IDLE = QLV_MMIO_IDLE,
    LIGHTNING_VENUS_PENDING = QLV_MMIO_PENDING,
    LIGHTNING_VENUS_COMPLETE = QLV_MMIO_COMPLETE,
    LIGHTNING_VENUS_ERROR = QLV_MMIO_ERROR,
    LIGHTNING_VENUS_SUBMIT = QLV_MMIO_SUBMIT,
    LIGHTNING_VENUS_RESET = QLV_MMIO_RESET,
};
typedef void (*LightningVenusIrq)(void *opaque, bool asserted, bool retrigger);
typedef bool (*LightningVenusScanout)(void *opaque, uint64_t context, uint64_t resource,
                                     uint32_t width, uint32_t height, uint32_t stride,
                                     uint32_t offset, uint32_t format, int fd);
typedef void (*LightningVenusRevoke)(void *opaque, uint64_t context, uint64_t resource);
typedef void (*LightningVenusCallback)(void *opaque);
typedef void (*LightningVenusVmStateCb)(void *opaque, bool running);
typedef uint32_t (*LightningVenusU32Getter)(void *opaque);
typedef bool (*LightningVenusBoolGetter)(void *opaque);

typedef struct LightningVenusHostOps {
    bool (*bql_locked)(void);
    int64_t (*now_ms)(void);
    void (*uuid_generate)(uint8_t *out_16_bytes);
    void (*report_info)(const char *message);
    void (*report_warn)(const char *message);
    void (*report_error)(const char *message);
    void (*set_err)(void *errp, int errno_val, const char *message);

    void *(*host_alloc)(void *pci_device, uint32_t max_mappings);
    void (*host_free)(void *host);

    bool (*pci_dma_read)(void *host, uint64_t address, uint8_t *buffer, uint32_t bytes);
    bool (*pci_dma_write)(void *host, uint64_t address, const uint8_t *buffer, uint32_t bytes);
    bool (*pci_dma_zero)(void *host, uint64_t address, uint32_t bytes);

    bool (*ring_cache_init)(void *host, uint64_t control, uint64_t control_bytes,
                            uint64_t data, uint64_t data_bytes,
                            uint64_t response, uint32_t response_bytes);
    void (*ring_cache_destroy)(void *host);
    bool (*ring_read)(void *host, bool cached, uint32_t window, uint64_t base,
                      uint64_t offset, uint8_t *buffer, uint32_t bytes);
    bool (*ring_write)(void *host, bool cached, uint32_t window, uint64_t base,
                       uint64_t offset, const uint8_t *buffer, uint32_t bytes);
    bool (*ring_load32)(void *host, bool cached, uint64_t control_base,
                        uint32_t offset, uint32_t *out_val);
    bool (*ring_store32)(void *host, bool cached, uint64_t control_base,
                         uint32_t offset, uint32_t value);
    bool (*ring_store64)(void *host, bool cached, uint64_t control_base,
                         uint32_t offset, uint64_t value);

    void (*aperture_init)(void *host, uint64_t aperture_bytes, uint32_t bar_index, bool is_64bit);
    void (*aperture_unparent)(void *host);
    bool (*mapping_create)(void *host, uint32_t slot, uint64_t offset, uint64_t span, int fd);
    void (*mapping_tx_begin)(void *host);
    void (*mapping_detach)(void *host, uint32_t slot);
    void (*mapping_tx_commit)(void *host);
    void (*mapping_unparent)(void *host, uint32_t slot);

    bool (*doorbell_install)(void *host, bool has_iothread,
                             LightningVenusCallback mmio_write_cb,
                             LightningVenusCallback eventfd_cb,
                             void *opaque, bool *out_eventfd_active);
    void (*doorbell_watch)(void *host, bool attach,
                           LightningVenusCallback eventfd_cb, void *opaque);
    void (*doorbell_remove)(void *host);

    bool (*iothread_start)(void *host, LightningVenusCallback io_bh_cb,
                           LightningVenusVmStateCb vm_state_cb,
                           void *opaque, void *errp, bool *out_paused);
    void (*iothread_stop)(void *host);
    void (*main_handles_init)(void *host, LightningVenusCallback main_bh_cb,
                              LightningVenusCallback irq_bh_cb,
                              LightningVenusCallback reconnect_cb, void *opaque);
    void (*request_timer_init)(void *host, bool on_iothread,
                               LightningVenusCallback timeout_cb, void *opaque);
    void (*main_handles_free)(void *host);
    void (*bh_schedule_io)(void *host);
    void (*bh_schedule_main)(void *host);
    void (*bh_schedule_irq)(void *host);
    void (*timer_mod_request)(void *host, int64_t expire_ms);
    void (*timer_del_request)(void *host);
    void (*timer_mod_reconnect)(void *host, int64_t expire_ms);
    void (*timer_del_reconnect)(void *host);
    void (*fd_set_handlers)(void *host, bool on_iothread, int fd,
                            LightningVenusCallback read_cb,
                            LightningVenusCallback write_cb, void *opaque);

    void (*add_u64_prop)(void *host, const char *name, const uint64_t *counter);
    void (*add_u32_prop)(void *host, const char *name,
                         LightningVenusU32Getter getter, void *opaque);
    void (*add_bool_release_prop)(void *host, const char *name,
                                  LightningVenusBoolGetter getter,
                                  LightningVenusCallback release, void *opaque);
} LightningVenusHostOps;

void lightning_venus_set_scanout(LightningVenus *venus, LightningVenusScanout scanout,
                                 LightningVenusRevoke revoke, void *opaque);
LightningVenus *lightning_venus_new(PCIDevice *device, const LightningVenusHostOps *ops,
                                    const char *endpoint, LightningVenusIrq irq,
                                    void *irq_opaque, uint64_t aperture_bytes, bool low_mmio,
                                    bool ring_iothread, bool supervise, Error **errp);
void lightning_venus_free(LightningVenus *venus);
void lightning_venus_reset(LightningVenus *venus);
uint64_t lightning_venus_read(LightningVenus *venus, hwaddr address);
void lightning_venus_write(LightningVenus *venus, hwaddr address, uint32_t value);
#endif
