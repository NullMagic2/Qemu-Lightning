//! Module: lightning.venus_device.host_ops
//! Purpose: Opaque QEMU host-operations vtable keeping all QEMU struct layouts out of Rust.
//! Created: 2026-12-24
//! Architecture: Mirrors `LightningGdiUiOps` in `hw/misc/lightning.c`: Rust owns 100% of the
//! Venus PCI device state machine, socket I/O, ring protocol, supervision, and aperture table,
//! while `hw/misc/lightning.c` supplies the thin QEMU inline/macro callbacks.

use core::ffi::{c_char, c_int, c_void};

pub const RING_WINDOW_CONTROL: u32 = 0;
pub const RING_WINDOW_DATA: u32 = 1;
pub const RING_WINDOW_RESPONSE: u32 = 2;

pub type VenusIrqFn = unsafe extern "C" fn(opaque: *mut c_void, asserted: bool, retrigger: bool);
pub type VenusScanoutFn = unsafe extern "C" fn(
    opaque: *mut c_void,
    context: u64,
    resource: u64,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    format: u32,
    fd: c_int,
) -> bool;
pub type VenusRevokeFn = unsafe extern "C" fn(opaque: *mut c_void, context: u64, resource: u64);
pub type VenusCallbackFn = unsafe extern "C" fn(opaque: *mut c_void);
pub type VenusVmStateFn = unsafe extern "C" fn(opaque: *mut c_void, running: bool);
pub type VenusU32GetterFn = unsafe extern "C" fn(opaque: *mut c_void) -> u32;
pub type VenusBoolGetterFn = unsafe extern "C" fn(opaque: *mut c_void) -> bool;

/// Opaque QEMU host callbacks implemented in `hw/misc/lightning.c` (or mocked in unit tests).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct LightningVenusHostOps {
    pub bql_locked: unsafe extern "C" fn() -> bool,
    pub now_ms: unsafe extern "C" fn() -> i64,
    pub uuid_generate: unsafe extern "C" fn(out_16_bytes: *mut u8),
    pub report_info: unsafe extern "C" fn(message: *const c_char),
    pub report_warn: unsafe extern "C" fn(message: *const c_char),
    pub report_error: unsafe extern "C" fn(message: *const c_char),
    pub set_err: unsafe extern "C" fn(errp: *mut c_void, errno_val: c_int, message: *const c_char),

    pub host_alloc: unsafe extern "C" fn(pci_device: *mut c_void, max_mappings: u32) -> *mut c_void,
    pub host_free: unsafe extern "C" fn(host: *mut c_void),

    // PCI DMA (BQL-only mailbox and timeline zeroing)
    pub pci_dma_read: unsafe extern "C" fn(
        host: *mut c_void,
        address: u64,
        buffer: *mut u8,
        bytes: u32,
    ) -> bool,
    pub pci_dma_write: unsafe extern "C" fn(
        host: *mut c_void,
        address: u64,
        buffer: *const u8,
        bytes: u32,
    ) -> bool,
    pub pci_dma_zero: unsafe extern "C" fn(host: *mut c_void, address: u64, bytes: u32) -> bool,

    // Ring window caches (direct RAM for IOThread; falls back to PCI DMA if not cached)
    pub ring_cache_init: unsafe extern "C" fn(
        host: *mut c_void,
        control: u64,
        control_bytes: u64,
        data: u64,
        data_bytes: u64,
        response: u64,
        response_bytes: u32,
    ) -> bool,
    pub ring_cache_destroy: unsafe extern "C" fn(host: *mut c_void),
    pub ring_read: unsafe extern "C" fn(
        host: *mut c_void,
        cached: bool,
        window: u32,
        base: u64,
        offset: u64,
        buffer: *mut u8,
        bytes: u32,
    ) -> bool,
    pub ring_write: unsafe extern "C" fn(
        host: *mut c_void,
        cached: bool,
        window: u32,
        base: u64,
        offset: u64,
        buffer: *const u8,
        bytes: u32,
    ) -> bool,
    pub ring_load32: unsafe extern "C" fn(
        host: *mut c_void,
        cached: bool,
        control_base: u64,
        offset: u32,
        out_val: *mut u32,
    ) -> bool,
    pub ring_store32: unsafe extern "C" fn(
        host: *mut c_void,
        cached: bool,
        control_base: u64,
        offset: u32,
        value: u32,
    ) -> bool,
    pub ring_store64: unsafe extern "C" fn(
        host: *mut c_void,
        cached: bool,
        control_base: u64,
        offset: u32,
        value: u64,
    ) -> bool,

    // Aperture BAR and blob mappings
    pub aperture_init: unsafe extern "C" fn(
        host: *mut c_void,
        aperture_bytes: u64,
        bar_index: u32,
        is_64bit: bool,
    ),
    pub aperture_unparent: unsafe extern "C" fn(host: *mut c_void),
    pub mapping_create: unsafe extern "C" fn(
        host: *mut c_void,
        slot: u32,
        offset: u64,
        span: u64,
        fd: c_int,
    ) -> bool,
    pub mapping_tx_begin: unsafe extern "C" fn(host: *mut c_void),
    pub mapping_detach: unsafe extern "C" fn(host: *mut c_void, slot: u32),
    pub mapping_tx_commit: unsafe extern "C" fn(host: *mut c_void),
    pub mapping_unparent: unsafe extern "C" fn(host: *mut c_void, slot: u32),

    // Doorbell overlay + ioeventfd
    pub doorbell_install: unsafe extern "C" fn(
        host: *mut c_void,
        has_iothread: bool,
        mmio_write_cb: VenusCallbackFn,
        eventfd_cb: VenusCallbackFn,
        opaque: *mut c_void,
        out_eventfd_active: *mut bool,
    ) -> bool,
    pub doorbell_watch: unsafe extern "C" fn(
        host: *mut c_void,
        attach: bool,
        eventfd_cb: VenusCallbackFn,
        opaque: *mut c_void,
    ),
    pub doorbell_remove: unsafe extern "C" fn(host: *mut c_void),

    // IOThread, BHs, timers, FD handlers, VM runstate
    pub iothread_start: unsafe extern "C" fn(
        host: *mut c_void,
        io_bh_cb: VenusCallbackFn,
        vm_state_cb: VenusVmStateFn,
        opaque: *mut c_void,
        errp: *mut c_void,
        out_paused: *mut bool,
    ) -> bool,
    pub iothread_stop: unsafe extern "C" fn(host: *mut c_void),
    pub main_handles_init: unsafe extern "C" fn(
        host: *mut c_void,
        main_bh_cb: VenusCallbackFn,
        irq_bh_cb: VenusCallbackFn,
        reconnect_cb: VenusCallbackFn,
        opaque: *mut c_void,
    ),
    pub request_timer_init: unsafe extern "C" fn(
        host: *mut c_void,
        on_iothread: bool,
        timeout_cb: VenusCallbackFn,
        opaque: *mut c_void,
    ),
    pub main_handles_free: unsafe extern "C" fn(host: *mut c_void),
    pub bh_schedule_io: unsafe extern "C" fn(host: *mut c_void),
    pub bh_schedule_main: unsafe extern "C" fn(host: *mut c_void),
    pub bh_schedule_irq: unsafe extern "C" fn(host: *mut c_void),
    pub timer_mod_request: unsafe extern "C" fn(host: *mut c_void, expire_ms: i64),
    pub timer_del_request: unsafe extern "C" fn(host: *mut c_void),
    pub timer_mod_reconnect: unsafe extern "C" fn(host: *mut c_void, expire_ms: i64),
    pub timer_del_reconnect: unsafe extern "C" fn(host: *mut c_void),
    pub fd_set_handlers: unsafe extern "C" fn(
        host: *mut c_void,
        on_iothread: bool,
        fd: c_int,
        read_cb: Option<VenusCallbackFn>,
        write_cb: Option<VenusCallbackFn>,
        opaque: *mut c_void,
    ),

    // QOM diagnostic properties and release hook
    pub add_u64_prop:
        unsafe extern "C" fn(host: *mut c_void, name: *const c_char, counter: *const u64),
    pub add_u32_prop: unsafe extern "C" fn(
        host: *mut c_void,
        name: *const c_char,
        getter: VenusU32GetterFn,
        opaque: *mut c_void,
    ),
    pub add_bool_release_prop: unsafe extern "C" fn(
        host: *mut c_void,
        name: *const c_char,
        getter: VenusBoolGetterFn,
        release: VenusCallbackFn,
        opaque: *mut c_void,
    ),
}
