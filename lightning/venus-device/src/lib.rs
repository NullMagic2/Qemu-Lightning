//! Module: lightning.venus_device
//! Purpose: Pure-Rust QEMU Lightning Venus PCI device implementation (replaces `hw/lightning/lightning-venus.c`).
//! Created: 2026-12-24
//! Architecture: Owns all MMIO register decoding, shared guest-RAM ring consumer/producer logic,
//! POSIX UNIX socket & SCM_RIGHTS FD passing, worker supervision/backoff, event FIFO, and
//! aperture mapping tracking. Delegates only QEMU-specific opaque operations (DMA, MemoryRegion,
//! IOThread/BH/Timer, QOM) to `LightningVenusHostOps`.

#![crate_name = "lightning_venus_device"]

pub mod host_ops;
pub mod socket;
#[cfg(test)]
mod tests;

use core::ffi::{CStr, c_char, c_int, c_void};
use core::sync::atomic::{AtomicU64, Ordering};
use host_ops::{
    LightningVenusHostOps, RING_WINDOW_CONTROL, RING_WINDOW_DATA, RING_WINDOW_RESPONSE,
    VenusCallbackFn, VenusIrqFn, VenusRevokeFn, VenusScanoutFn,
};
use lightning_contracts::transport as t;
use socket::{RecvOutcome, SendOutcome};
use std::ffi::CString;
use std::sync::Mutex;

const MAX_MAPPINGS: usize = t::KERNEL_MAX_MAPPINGS;
const IO_BUDGET: usize = 65536;
const TIMEOUT_MS: i64 = 5000;
const RECONNECT_MS: i64 = t::RECONNECT_MILLISECONDS as i64;
const SUPERVISE_MAX_MS: i64 = 1000;
const EVENT_ENTRIES: usize = t::EVENT_QUEUE_ENTRIES;
const IRQ_SOURCES: u32 = t::MMIO_COMPLETION_IRQ | t::MMIO_SYNC_EVENT_IRQ;
const RING_DATA_BYTES: u64 = (t::RING_ENTRIES as u64) * (t::RING_SLOT_BYTES as u64);
const RESPONSE_BUF_BYTES: usize = t::HEADER_BYTES + t::MAX_CAPSET_BYTES;

const VENUS_MAIN_START: u32 = 1 << 0;
const VENUS_MAIN_FINISH: u32 = 1 << 1;
const VENUS_MAIN_DISCONNECT: u32 = 1 << 2;

#[derive(Clone, Copy, Default)]
struct VenusMapping {
    context: u64,
    resource: u64,
    offset: u64,
    bytes: u64,
    live: bool,
}

#[repr(C)]
struct Counters {
    events_received: AtomicU64,
    events_dropped: AtomicU64,
    ring_doorbells: AtomicU64,
    ring_doorbell_writes: AtomicU64,
    ring_requests: AtomicU64,
    ring_posted_requests: AtomicU64,
    ring_faults: AtomicU64,
    sync_values: AtomicU64,
    ring_thread_retires: AtomicU64,
    ring_bql_bounces: AtomicU64,
    worker_epoch: AtomicU64,
    worker_losses: AtomicU64,
    worker_adoptions: AtomicU64,
    worker_probes: AtomicU64,
    worker_standby_drops: AtomicU64,
    ring_failed_entries: AtomicU64,
}

impl Counters {
    const fn new() -> Self {
        Self {
            events_received: AtomicU64::new(0),
            events_dropped: AtomicU64::new(0),
            ring_doorbells: AtomicU64::new(0),
            ring_doorbell_writes: AtomicU64::new(0),
            ring_requests: AtomicU64::new(0),
            ring_posted_requests: AtomicU64::new(0),
            ring_faults: AtomicU64::new(0),
            sync_values: AtomicU64::new(0),
            ring_thread_retires: AtomicU64::new(0),
            ring_bql_bounces: AtomicU64::new(0),
            worker_epoch: AtomicU64::new(0),
            worker_losses: AtomicU64::new(0),
            worker_adoptions: AtomicU64::new(0),
            worker_probes: AtomicU64::new(0),
            worker_standby_drops: AtomicU64::new(0),
            ring_failed_entries: AtomicU64::new(0),
        }
    }

    fn inc(&self, counter: &AtomicU64, amount: u64) {
        let cur = counter.load(Ordering::Relaxed);
        counter.store(cur.wrapping_add(amount), Ordering::Relaxed);
    }
}

struct VenusInner {
    instance_id: [u8; 16],
    irq: Option<VenusIrqFn>,
    irq_opaque: *mut c_void,
    scanout: Option<VenusScanoutFn>,
    revoke_scanout: Option<VenusRevokeFn>,
    scanout_opaque: *mut c_void,
    irq_pending: bool,
    irq_enabled: u32,
    socket: c_int,
    descriptor: c_int,
    aperture_bytes: u64,
    aperture_bar: u32,

    events: [u32; EVENT_ENTRIES],
    event_head: usize,
    event_count: usize,
    event_overflow: bool,

    frame: [u8; t::HEADER_BYTES],
    frame_received: usize,
    mappings: Vec<VenusMapping>,

    endpoint: Vec<u8>,
    reconnect_attempts: u32,
    request_address: u64,
    response_address: u64,
    request_bytes: u32,
    response_capacity: u32,
    response_bytes: u32,
    status: u32,
    request: Vec<u8>,
    sent: usize,
    received: usize,
    expected: usize,
    used: bool,
    response: Vec<u8>,

    reply_address: u64,
    reply_capacity: u32,
    ring_entry: bool,
    ring_posted: bool,
    ring_sequence: u32,
    ring_context: u64,
    host_publish: bool,

    ring_staged_control: u64,
    ring_staged_data: u64,
    ring_control: u64,
    ring_data: u64,
    ring_response: u64,
    ring_response_capacity: u32,
    ring_registered: bool,
    ring_idle: bool,
    ring_state: u32,
    ring_head: u32,
    ring_retired: u32,
    ring_posted_errors: u32,
    timeline_sequence: [u32; t::RING_TIMELINE_SLOTS as usize],

    doorbell_installed: bool,
    doorbell_eventfd: bool,
    doorbell_attached: bool,

    has_iothread: bool,
    main_work: u32,
    paused: bool,
    stopping: bool,
    read_held: bool,
    send_blocked: bool,
    socket_read: bool,
    socket_write: bool,
    ring_cached: bool,

    supervise: bool,
    acknowledged: bool,
    resetting: bool,
    lost_pending: bool,
    standby: c_int,
    supervise_ms: i64,
}

unsafe impl Send for VenusInner {}

/// Opaque device handle returned by `lightning_venus_new`.
pub struct LightningVenus {
    ops: LightningVenusHostOps,
    host: *mut c_void,
    counters: Counters,
    inner: Mutex<VenusInner>,
}

unsafe impl Send for LightningVenus {}
unsafe impl Sync for LightningVenus {}

#[inline]
fn read_u16_le(buf: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([buf[off], buf[off + 1]])
}

#[inline]
fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_i32_le(buf: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn read_u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

#[inline]
fn write_u32_le(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

#[inline]
fn ranges_overlap(a_start: u64, a_len: u64, b_start: u64, b_len: u64) -> bool {
    if a_len == 0 || b_len == 0 {
        return false;
    }
    let a_end = a_start.saturating_add(a_len);
    let b_end = b_start.saturating_add(b_len);
    a_start < b_end && b_start < a_end
}

fn mapping_matches(m: &VenusMapping, context: u64, resource: u64) -> bool {
    m.live && (context == 0 || m.context == context) && (resource == 0 || m.resource == resource)
}

fn revokes_operation(op: u16) -> bool {
    matches!(op, t::CLOSE | t::DESTROY_BLOB | t::UNMAP_BLOB)
}

fn report_cstr(cb: unsafe extern "C" fn(*const c_char), msg: &str) {
    if let Ok(c) = CString::new(msg) {
        unsafe { cb(c.as_ptr()) };
    }
}

fn set_err_cstr(ops: &LightningVenusHostOps, errp: *mut c_void, errno_val: c_int, msg: &str) {
    if let Ok(c) = CString::new(msg) {
        unsafe { (ops.set_err)(errp, errno_val, c.as_ptr()) };
    }
}

impl LightningVenus {
    fn as_opaque(&self) -> *mut c_void {
        (self as *const Self as *mut Self).cast()
    }

    fn is_ring_thread(&self, s: &VenusInner) -> bool {
        s.has_iothread && !unsafe { (self.ops.bql_locked)() }
    }

    fn io_active(s: &VenusInner) -> bool {
        !s.paused && !s.stopping
    }

    fn irq_sources(s: &VenusInner) -> u32 {
        (if s.irq_pending { t::MMIO_COMPLETION_IRQ } else { 0 })
            | (if s.event_count > 0 || s.event_overflow {
                t::MMIO_SYNC_EVENT_IRQ
            } else {
                0
            })
    }

    fn update_irq_retrigger(&self, s: &VenusInner, retrigger: bool) {
        if self.is_ring_thread(s) {
            unsafe { (self.ops.bh_schedule_irq)(self.host) };
            return;
        }
        if let Some(irq) = s.irq {
            let asserted = (s.irq_enabled & Self::irq_sources(s)) != 0;
            unsafe { irq(s.irq_opaque, asserted, retrigger) };
        }
    }

    fn update_irq(&self, s: &VenusInner) {
        self.update_irq_retrigger(s, false);
    }

    fn push_event(&self, s: &mut VenusInner, token: u32) {
        self.counters.inc(&self.counters.events_received, 1);
        if s.event_count == EVENT_ENTRIES {
            s.event_overflow = true;
            self.counters.inc(&self.counters.events_dropped, 1);
        } else {
            let idx = (s.event_head + s.event_count) % EVENT_ENTRIES;
            s.events[idx] = token;
            s.event_count += 1;
        }
        self.update_irq(s);
    }

    fn pop_event(&self, s: &mut VenusInner) -> u32 {
        if s.event_count == 0 {
            return 0;
        }
        let token = s.events[s.event_head];
        s.event_head = (s.event_head + 1) % EVENT_ENTRIES;
        s.event_count -= 1;
        self.update_irq(s);
        token
    }

    fn forget_events(s: &mut VenusInner) {
        s.event_head = 0;
        s.event_count = 0;
        s.event_overflow = true;
        s.frame_received = 0;
    }

    fn complete(&self, s: &mut VenusInner, status: u32) {
        debug_assert!(unsafe { (self.ops.bql_locked)() });
        s.status = status;
        s.irq_pending = true;
        self.update_irq(s);
    }

    fn defer(&self, s: &mut VenusInner, work: u32) {
        s.main_work |= work;
        self.counters.inc(&self.counters.ring_bql_bounces, 1);
        unsafe { (self.ops.bh_schedule_main)(self.host) };
    }

    fn ring_base(s: &VenusInner, window: u32) -> u64 {
        match window {
            RING_WINDOW_CONTROL => s.ring_control,
            RING_WINDOW_DATA => s.ring_data,
            _ => s.ring_response,
        }
    }

    fn ring_read(&self, s: &VenusInner, window: u32, offset: u64, buf: &mut [u8]) -> bool {
        unsafe {
            (self.ops.ring_read)(
                self.host,
                s.ring_cached,
                window,
                Self::ring_base(s, window),
                offset,
                buf.as_mut_ptr(),
                buf.len() as u32,
            )
        }
    }

    fn ring_write(&self, s: &VenusInner, window: u32, offset: u64, buf: &[u8]) -> bool {
        unsafe {
            (self.ops.ring_write)(
                self.host,
                s.ring_cached,
                window,
                Self::ring_base(s, window),
                offset,
                buf.as_ptr(),
                buf.len() as u32,
            )
        }
    }

    fn ring_load32(&self, s: &VenusInner, offset: usize) -> Option<u32> {
        let mut val = 0u32;
        let ok = unsafe {
            (self.ops.ring_load32)(
                self.host,
                s.ring_cached,
                s.ring_control,
                offset as u32,
                &mut val,
            )
        };
        if ok { Some(val) } else { None }
    }

    fn ring_store32(&self, s: &VenusInner, offset: usize, value: u32) -> bool {
        unsafe {
            (self.ops.ring_store32)(
                self.host,
                s.ring_cached,
                s.ring_control,
                offset as u32,
                value,
            )
        }
    }

    fn ring_store64(&self, s: &VenusInner, offset: usize, value: u64) -> bool {
        unsafe {
            (self.ops.ring_store64)(
                self.host,
                s.ring_cached,
                s.ring_control,
                offset as u32,
                value,
            )
        }
    }

    fn ring_uncache(&self, s: &mut VenusInner) {
        debug_assert!(unsafe { (self.ops.bql_locked)() });
        unsafe { (self.ops.ring_cache_destroy)(self.host) };
        s.ring_cached = false;
    }

    fn ring_set_state(&self, s: &mut VenusInner, state: u32) {
        s.ring_state = state;
        if s.ring_registered {
            let _ = self.ring_store32(s, t::RING_STATE_OFFSET, state);
        }
    }

    fn ring_fault(&self, s: &mut VenusInner) {
        self.counters.inc(&self.counters.ring_faults, 1);
        self.ring_set_state(s, t::RING_FAULT);
    }

    fn ring_unregister(&self, s: &mut VenusInner) {
        s.ring_registered = false;
        s.ring_state = t::RING_OFF;
        s.ring_entry = false;
        s.ring_posted = false;
        self.ring_uncache(s);
    }

    fn ring_retire(&self, s: &mut VenusInner, mmio_status: u32) {
        let posted = s.ring_posted;
        let failed = mmio_status != t::MMIO_COMPLETE
            || (s.response_bytes as usize) < t::HEADER_BYTES
            || read_i32_le(&s.response, t::STATUS_OFFSET) != t::STATUS_SUCCESS;
        let mut stored = true;

        s.ring_entry = false;
        s.ring_posted = false;
        if posted && failed {
            s.ring_posted_errors = s.ring_posted_errors.wrapping_add(1);
            stored = self.ring_store64(s, t::RING_POSTED_ERROR_CONTEXT_OFFSET, s.ring_context)
                && self.ring_store32(s, t::RING_POSTED_ERRORS_OFFSET, s.ring_posted_errors);
        }
        s.ring_retired = s.ring_sequence;
        if !stored
            || !self.ring_store32(s, t::RING_RESULT_STATUS_OFFSET, mmio_status)
            || !self.ring_store32(
                s,
                t::RING_RESULT_BYTES_OFFSET,
                if posted { 0 } else { s.response_bytes },
            )
            || !self.ring_store32(s, t::RING_RETIRED_OFFSET, s.ring_retired)
        {
            self.ring_fault(s);
        }
        if self.is_ring_thread(s) {
            self.counters.inc(&self.counters.ring_thread_retires, 1);
        }
    }

    fn ring_fail_queued(&self, s: &mut VenusInner) {
        let Some(tail) = self.ring_load32(s, t::RING_TAIL_OFFSET) else {
            self.ring_fault(s);
            return;
        };
        if tail.wrapping_sub(s.ring_head) > t::RING_ENTRIES {
            self.ring_fault(s);
            return;
        }
        while s.ring_head != tail {
            let sequence = s.ring_head.wrapping_add(1);
            let index = sequence.wrapping_sub(1) % t::RING_ENTRIES;
            let mut desc = [0u8; t::RING_DESCRIPTOR_BYTES];
            let desc_off =
                (t::RING_DESCRIPTORS_OFFSET + (index as usize) * t::RING_DESCRIPTOR_BYTES) as u64;
            if !self.ring_read(s, RING_WINDOW_CONTROL, desc_off, &mut desc)
                || read_u32_le(&desc, t::RING_DESCRIPTOR_SEQUENCE_OFFSET) != sequence
            {
                self.ring_fault(s);
                return;
            }
            s.ring_head = sequence;
            if (read_u32_le(&desc, t::RING_DESCRIPTOR_FLAGS_OFFSET) & t::RING_POSTED) != 0 {
                let mut hdr = [0u8; t::HEADER_BYTES];
                let slot_off = (index as u64) * (t::RING_SLOT_BYTES as u64);
                let ctx = if self.ring_read(s, RING_WINDOW_DATA, slot_off, &mut hdr) {
                    read_u64_le(&hdr, t::CONTEXT_OFFSET)
                } else {
                    0
                };
                s.ring_posted_errors = s.ring_posted_errors.wrapping_add(1);
                if !self.ring_store64(s, t::RING_POSTED_ERROR_CONTEXT_OFFSET, ctx)
                    || !self.ring_store32(s, t::RING_POSTED_ERRORS_OFFSET, s.ring_posted_errors)
                {
                    self.ring_fault(s);
                    return;
                }
            }
            s.ring_retired = sequence;
            if !self.ring_store32(s, t::RING_HEAD_OFFSET, sequence)
                || !self.ring_store32(s, t::RING_RESULT_STATUS_OFFSET, t::MMIO_ERROR)
                || !self.ring_store32(s, t::RING_RESULT_BYTES_OFFSET, 0)
                || !self.ring_store32(s, t::RING_RETIRED_OFFSET, sequence)
            {
                self.ring_fault(s);
                return;
            }
            self.counters.inc(&self.counters.ring_failed_entries, 1);
        }
    }

    fn revoke_mappings(&self, s: &mut VenusInner, context: u64, resource: u64) {
        debug_assert!(unsafe { (self.ops.bql_locked)() });
        unsafe { (self.ops.mapping_tx_begin)(self.host) };
        for (i, mapping) in s.mappings.iter_mut().enumerate() {
            if mapping_matches(mapping, context, resource) {
                unsafe { (self.ops.mapping_detach)(self.host, i as u32) };
                mapping.live = false;
            }
        }
        unsafe { (self.ops.mapping_tx_commit)(self.host) };
        for (i, mapping) in s.mappings.iter_mut().enumerate() {
            if !mapping.live && mapping.resource != 0 {
                unsafe { (self.ops.mapping_unparent)(self.host, i as u32) };
                *mapping = VenusMapping::default();
            }
        }
    }

    fn set_socket_handlers(&self, s: &mut VenusInner, read: bool, write: bool) {
        if s.socket < 0 || (read == s.socket_read && write == s.socket_write) {
            return;
        }
        let reader = if read { Some(cb_readable as VenusCallbackFn) } else { None };
        let writer = if write { Some(cb_writable as VenusCallbackFn) } else { None };
        unsafe {
            (self.ops.fd_set_handlers)(
                self.host,
                s.has_iothread,
                s.socket,
                reader,
                writer,
                self.as_opaque(),
            )
        };
        s.socket_read = read;
        s.socket_write = write;
    }

    fn watch_socket(&self, s: &mut VenusInner) {
        let active = Self::io_active(s);
        let read = active && !s.read_held;
        let write = active && s.send_blocked;
        self.set_socket_handlers(s, read, write);
    }

    fn watch_doorbell(&self, s: &mut VenusInner) {
        let attach = s.has_iothread && s.doorbell_eventfd && Self::io_active(s);
        if attach == s.doorbell_attached {
            return;
        }
        unsafe {
            (self.ops.doorbell_watch)(
                self.host,
                attach,
                cb_doorbell_event,
                self.as_opaque(),
            )
        };
        s.doorbell_attached = attach;
    }

    fn close_socket(&self, s: &mut VenusInner) {
        if s.socket >= 0 {
            self.set_socket_handlers(s, false, false);
            socket::close_fd(s.socket);
            s.socket = -1;
            s.lost_pending = !s.resetting && !s.stopping;
        }
        s.socket_read = false;
        s.socket_write = false;
        s.send_blocked = false;
        s.read_held = false;
        unsafe { (self.ops.timer_del_request)(self.host) };
    }

    fn standby_alive(&self, s: &mut VenusInner) -> bool {
        if s.standby < 0 {
            return false;
        }
        if socket::standby_is_alive(s.standby) {
            return true;
        }
        socket::close_fd(s.standby);
        s.standby = -1;
        self.counters.inc(&self.counters.worker_standby_drops, 1);
        false
    }

    fn worker_state(&self, s: &mut VenusInner) -> u32 {
        if s.socket >= 0 {
            return t::WORKER_CONNECTED;
        }
        self.standby_alive(s);
        if s.acknowledged {
            if s.standby >= 0 {
                t::WORKER_ADOPTING
            } else {
                t::WORKER_ABSENT
            }
        } else if s.standby >= 0 {
            t::WORKER_STANDBY
        } else {
            t::WORKER_LOST
        }
    }

    fn open_endpoint(&self, s: &VenusInner) -> Result<c_int, c_int> {
        self.counters.inc(&self.counters.worker_probes, 1);
        socket::open_unix_nonblocking(&s.endpoint)
    }

    fn adopt(&self, s: &mut VenusInner, fd: c_int, announce: bool) {
        s.socket = fd;
        s.socket_read = false;
        s.socket_write = false;
        s.status = t::MMIO_IDLE;
        s.used = false;
        s.acknowledged = false;
        s.supervise_ms = RECONNECT_MS;
        self.counters.inc(&self.counters.worker_epoch, 1);
        self.counters.inc(&self.counters.worker_adoptions, 1);
        if announce {
            let epoch = self.counters.worker_epoch.load(Ordering::Relaxed);
            report_cstr(
                self.ops.report_info,
                &format!("Lightning Venus: worker connected (epoch {epoch})"),
            );
        }
        self.watch_socket(s);
    }

    fn supervise_after(&self, ms: i64) {
        let now = unsafe { (self.ops.now_ms)() };
        unsafe { (self.ops.timer_mod_reconnect)(self.host, now + ms) };
    }

    fn worker_lost(&self, s: &mut VenusInner) {
        s.lost_pending = false;
        self.counters.inc(&self.counters.worker_losses, 1);
        let epoch = self.counters.worker_epoch.load(Ordering::Relaxed);
        let suffix = if s.supervise {
            " and a worker reconnects"
        } else {
            ""
        };
        report_cstr(
            self.ops.report_warn,
            &format!(
                "Lightning Venus: worker connection lost (epoch {epoch}); guest requests fail until it RESETs{suffix}"
            ),
        );
        if s.supervise {
            s.supervise_ms = RECONNECT_MS;
            self.supervise_after(RECONNECT_MS);
        }
    }

    fn disconnect(&self, s: &mut VenusInner) {
        if self.is_ring_thread(s) {
            self.close_socket(s);
            self.defer(s, VENUS_MAIN_DISCONNECT);
            return;
        }
        let pending = s.status == t::MMIO_PENDING;
        s.main_work = 0;
        if let Some(revoke) = s.revoke_scanout {
            unsafe { revoke(s.scanout_opaque, 0, 0) };
        }
        self.close_socket(s);
        if s.descriptor >= 0 {
            socket::close_fd(s.descriptor);
            s.descriptor = -1;
        }
        unsafe { (self.ops.timer_del_reconnect)(self.host) };
        s.request.clear();
        if !(s.supervise && s.lost_pending) {
            self.revoke_mappings(s, 0, 0);
        }
        s.response_bytes = 0;
        s.received = 0;
        s.status = t::MMIO_ERROR;
        s.host_publish = false;
        Self::forget_events(s);
        let ring_pending = pending && s.ring_entry;

        if s.ring_registered {
            if ring_pending {
                self.ring_retire(s, t::MMIO_ERROR);
            }
            if s.lost_pending && s.ring_state == t::RING_ACTIVE {
                self.ring_fail_queued(s);
            }
            self.ring_set_state(s, t::RING_LOST);
        }
        s.ring_entry = false;
        s.ring_posted = false;
        if pending && !ring_pending {
            self.complete(s, t::MMIO_ERROR);
        } else {
            self.update_irq(s);
        }
        if s.lost_pending {
            self.worker_lost(s);
        }
    }

    fn reset_connection(&self, s: &mut VenusInner) {
        s.resetting = true;
        self.disconnect(s);
        s.resetting = false;
        self.ring_unregister(s);
        s.event_overflow = false;
        s.irq_pending = false;
        self.update_irq(s);
        s.reconnect_attempts = 0;
        if s.supervise {
            s.acknowledged = true;
            s.supervise_ms = RECONNECT_MS;
            if !self.standby_alive(s) {
                s.standby = self.open_endpoint(s).unwrap_or(-1);
            }
        }
        self.supervise_after(RECONNECT_MS);
    }

    fn map_blob(&self, s: &mut VenusInner) -> bool {
        debug_assert!(unsafe { (self.ops.bql_locked)() });
        let context = read_u64_le(&s.response, t::CONTEXT_OFFSET);
        let resource = read_u64_le(&s.response, t::RESOURCE_OFFSET);
        let offset = read_u64_le(&s.response, t::OFFSET_OFFSET);
        let bytes = read_u64_le(&s.response, t::BYTES_OFFSET);

        if bytes == 0
            || bytes > t::APERTURE_BYTES
            || offset % t::PAGE_BYTES != 0
            || resource == 0
            || context == 0
            || s.descriptor < 0
        {
            return false;
        }
        let Some(span) = bytes
            .checked_add(t::PAGE_BYTES - 1)
            .map(|v| (v / t::PAGE_BYTES) * t::PAGE_BYTES)
        else {
            return false;
        };
        if span > s.aperture_bytes || offset > s.aperture_bytes - span {
            return false;
        }
        match socket::fd_byte_len(s.descriptor) {
            Some(fd_len) if fd_len >= span => {}
            _ => return false,
        }

        let mut free_slot = None;
        for (i, mapping) in s.mappings.iter().enumerate() {
            if !mapping.live {
                if free_slot.is_none() {
                    free_slot = Some(i);
                }
                continue;
            }
            if mapping.resource == resource {
                if mapping.context != context || mapping.offset != offset || mapping.bytes != bytes
                {
                    return false;
                }
                socket::close_fd(s.descriptor);
                s.descriptor = -1;
                return true;
            }
            if ranges_overlap(offset, span, mapping.offset, mapping.bytes) {
                return false;
            }
        }
        let Some(slot_idx) = free_slot else {
            report_cstr(
                self.ops.report_error,
                &format!("Lightning Venus mapping table exhausted ({MAX_MAPPINGS} entries)"),
            );
            return false;
        };
        if !unsafe {
            (self.ops.mapping_create)(self.host, slot_idx as u32, offset, span, s.descriptor)
        } {
            return false;
        }
        s.descriptor = -1;
        s.mappings[slot_idx] = VenusMapping {
            context,
            resource,
            offset,
            bytes: span,
            live: true,
        };
        true
    }

    fn handle_event(&self, s: &mut VenusInner) -> bool {
        let Some(token) = t::decode_sync_event_frame(&s.frame, s.descriptor >= 0) else {
            return false;
        };
        self.push_event(s, token);
        true
    }

    fn handle_sync_value(&self, s: &mut VenusInner) -> bool {
        let Some((sync, slot, value)) = t::decode_sync_value_frame(&s.frame, s.descriptor >= 0) else {
            return false;
        };
        self.counters.inc(&self.counters.sync_values, 1);
        if s.ring_registered && s.ring_state == t::RING_ACTIVE {
            let entry = t::RING_TIMELINE_OFFSET + (slot as usize) * t::RING_TIMELINE_SLOT_BYTES;
            let seq1 = s.timeline_sequence[slot as usize].wrapping_add(1);
            s.timeline_sequence[slot as usize] = seq1;
            let seq2 = seq1.wrapping_add(1);
            s.timeline_sequence[slot as usize] = seq2;
            if !self.ring_store32(s, entry + t::RING_TIMELINE_SEQUENCE_OFFSET, seq1)
                || !self.ring_store32(s, entry + t::RING_TIMELINE_NATIVE_OFFSET, sync)
                || !self.ring_store64(s, entry + t::RING_TIMELINE_VALUE_OFFSET, value)
                || !self.ring_store32(s, entry + t::RING_TIMELINE_SEQUENCE_OFFSET, seq2)
            {
                self.ring_fault(s);
            }
        }
        true
    }

    fn reply_write(&self, s: &VenusInner) -> bool {
        if s.ring_entry {
            return self.ring_write(s, RING_WINDOW_RESPONSE, 0, &s.response[..s.expected]);
        }
        debug_assert!(unsafe { (self.ops.bql_locked)() });
        unsafe {
            (self.ops.pci_dma_write)(
                self.host,
                s.reply_address,
                s.response.as_ptr(),
                s.expected as u32,
            )
        }
    }

    fn finish_needs_bql(s: &VenusInner) -> bool {
        let op = read_u16_le(&s.response, t::OPERATION_OFFSET);
        !s.ring_entry || s.descriptor >= 0 || op == t::MAP_BLOB || op == t::REGISTER_SCANOUT
    }

    fn finish_reply(&self, s: &mut VenusInner) -> bool {
        let op = read_u16_le(&s.response, t::OPERATION_OFFSET);
        let success = read_i32_le(&s.response, t::STATUS_OFFSET) == t::STATUS_SUCCESS;

        if success && op == t::OPEN {
            s.host_publish =
                (read_u32_le(&s.response, t::FLAGS_OFFSET) & t::HOST_SYNC_PUBLISH) != 0;
        }
        if success && op == t::MAP_BLOB {
            if !self.map_blob(s) {
                self.disconnect(s);
                return false;
            }
        } else if success && op == t::REGISTER_SCANOUT && s.descriptor >= 0 {
            let geometry = read_u64_le(&s.response, t::BYTES_OFFSET);
            let layout = read_u64_le(&s.response, t::OFFSET_OFFSET);
            let registered = match s.scanout {
                Some(cb) => unsafe {
                    cb(
                        s.scanout_opaque,
                        read_u64_le(&s.response, t::CONTEXT_OFFSET),
                        read_u64_le(&s.response, t::RESOURCE_OFFSET),
                        geometry as u32,
                        (geometry >> t::PACKED_WORD_SHIFT) as u32,
                        layout as u32,
                        (layout >> t::PACKED_WORD_SHIFT) as u32,
                        read_u32_le(&s.response, t::FLAGS_OFFSET),
                        s.descriptor,
                    )
                },
                None => false,
            };
            socket::close_fd(s.descriptor);
            s.descriptor = -1;
            if !registered {
                write_u32_le(&mut s.response, t::STATUS_OFFSET, t::STATUS_UNSUPPORTED as u32);
            }
        } else if s.descriptor >= 0 || (success && op == t::REGISTER_SCANOUT) {
            self.disconnect(s);
            return false;
        }
        if !s.ring_posted && !self.reply_write(s) {
            self.disconnect(s);
            return false;
        }
        s.response_bytes = s.expected as u32;
        s.received = 0;
        unsafe { (self.ops.timer_del_request)(self.host) };
        s.request.clear();
        if s.ring_entry {
            s.status = t::MMIO_IDLE;
            self.ring_retire(s, t::MMIO_COMPLETE);
        } else {
            self.complete(s, t::MMIO_COMPLETE);
        }
        true
    }

    fn receive(&self, s: &mut VenusInner) {
        let header = s.received == 0;
        let outcome = if header {
            let start = s.frame_received;
            socket::recv_frame_and_fd(s.socket, &mut s.frame[start..], &mut s.descriptor)
        } else {
            let start = s.received;
            let end = s.expected;
            socket::recv_frame_and_fd(s.socket, &mut s.response[start..end], &mut s.descriptor)
        };
        let mut count = match outcome {
            RecvOutcome::WouldBlock => return,
            RecvOutcome::Invalid => {
                self.disconnect(s);
                return;
            }
            RecvOutcome::Bytes(n) => n,
        };
        if header {
            s.frame_received += count;
            if s.frame_received < t::HEADER_BYTES {
                return;
            }
            s.frame_received = 0;
            let op = read_u16_le(&s.frame, t::OPERATION_OFFSET);
            if op == t::SYNC_EVENT {
                if !self.handle_event(s) {
                    self.disconnect(s);
                }
                return;
            }
            if op == t::SYNC_VALUE {
                if !self.handle_sync_value(s) {
                    self.disconnect(s);
                }
                return;
            }
            if s.status != t::MMIO_PENDING || (s.main_work & VENUS_MAIN_START) != 0 {
                self.disconnect(s);
                return;
            }
            s.response[..t::HEADER_BYTES].copy_from_slice(&s.frame);
            count = t::HEADER_BYTES;
        }
        s.received += count;
        if s.received < s.expected {
            return;
        }
        if s.expected == t::HEADER_BYTES {
            let Some(payload) = t::decode_proxy_reply_payload(
                &s.request,
                &s.response[..t::HEADER_BYTES],
                s.reply_capacity,
            ) else {
                self.disconnect(s);
                return;
            };
            s.expected += payload as usize;
            if payload > 0 {
                return;
            }
        }
        if self.is_ring_thread(s) && Self::finish_needs_bql(s) {
            unsafe { (self.ops.timer_del_request)(self.host) };
            s.read_held = true;
            self.watch_socket(s);
            self.defer(s, VENUS_MAIN_FINISH);
            return;
        }
        if self.finish_reply(s) {
            self.ring_consume(s);
        }
    }

    fn send_pending(&self, s: &mut VenusInner) {
        debug_assert!(!s.has_iothread || self.is_ring_thread(s));
        let total = s.request_bytes as usize;
        while s.sent < total {
            let remaining = (total - s.sent).min(IO_BUDGET);
            match socket::send_chunk(s.socket, &s.request[s.sent..s.sent + remaining]) {
                SendOutcome::Sent(n) => s.sent += n,
                SendOutcome::WouldBlock => {
                    s.send_blocked = true;
                    self.watch_socket(s);
                    return;
                }
                SendOutcome::Failed => {
                    self.disconnect(s);
                    return;
                }
            }
        }
        s.send_blocked = false;
        self.watch_socket(s);
    }

    fn transmit(&self, s: &mut VenusInner) {
        if s.has_iothread && !self.is_ring_thread(s) {
            unsafe { (self.ops.bh_schedule_io)(self.host) };
            return;
        }
        self.send_pending(s);
    }

    fn revoke_target(s: &VenusInner) -> (u16, u64, u64) {
        let op = read_u16_le(&s.request, t::OPERATION_OFFSET);
        let ctx = read_u64_le(&s.request, t::CONTEXT_OFFSET);
        let res = if op == t::CLOSE {
            0
        } else {
            read_u64_le(&s.request, t::RESOURCE_OFFSET)
        };
        (op, ctx, res)
    }

    fn revoke_request(&self, s: &mut VenusInner) {
        let (op, ctx, res) = Self::revoke_target(s);
        if op != t::UNMAP_BLOB {
            if let Some(revoke) = s.revoke_scanout {
                unsafe { revoke(s.scanout_opaque, ctx, res) };
            }
        }
        self.revoke_mappings(s, ctx, res);
    }

    fn revoke_needs_bql(s: &VenusInner) -> bool {
        let (op, ctx, res) = Self::revoke_target(s);
        if op != t::UNMAP_BLOB && s.revoke_scanout.is_some() {
            return true;
        }
        s.mappings.iter().any(|m| mapping_matches(m, ctx, res))
    }

    fn start_request(&self, s: &mut VenusInner) -> bool {
        if !t::valid_proxy_request(&s.request[..s.request_bytes as usize]) {
            return false;
        }
        let op = read_u16_le(&s.request, t::OPERATION_OFFSET);
        if op == t::CREATE_SYNC
            && !(s.host_publish && s.ring_registered && s.ring_state == t::RING_ACTIVE)
        {
            let flags = read_u32_le(&s.request, t::FLAGS_OFFSET) & !t::SYNC_PUBLISH;
            write_u32_le(&mut s.request, t::FLAGS_OFFSET, flags);
        }
        let mut deferred = false;
        if revokes_operation(op) {
            if !self.is_ring_thread(s) {
                self.revoke_request(s);
            } else {
                deferred = Self::revoke_needs_bql(s);
            }
        }
        s.used = true;
        s.sent = 0;
        s.received = 0;
        s.expected = t::HEADER_BYTES;
        s.response_bytes = 0;
        s.status = t::MMIO_PENDING;
        let now = unsafe { (self.ops.now_ms)() };
        unsafe { (self.ops.timer_mod_request)(self.host, now + TIMEOUT_MS) };
        if deferred {
            self.defer(s, VENUS_MAIN_START);
            return true;
        }
        self.transmit(s);
        true
    }

    fn ring_start(&self, s: &mut VenusInner, sequence: u32) {
        let index = sequence.wrapping_sub(1) % t::RING_ENTRIES;
        let mut desc = [0u8; t::RING_DESCRIPTOR_BYTES];
        let desc_off =
            (t::RING_DESCRIPTORS_OFFSET + (index as usize) * t::RING_DESCRIPTOR_BYTES) as u64;
        if !self.ring_read(s, RING_WINDOW_CONTROL, desc_off, &mut desc) {
            self.ring_fault(s);
            return;
        }
        let Some(t::RingDescriptor {
            bytes,
            capacity,
            posted,
        }) = t::decode_ring_descriptor(&desc, sequence, s.ring_response_capacity)
        else {
            self.ring_fault(s);
            return;
        };
        s.request.resize(bytes as usize, 0);
        let slot_off = (index as u64) * (t::RING_SLOT_BYTES as u64);
        let mut req = core::mem::take(&mut s.request);
        let read_ok = self.ring_read(s, RING_WINDOW_DATA, slot_off, &mut req);
        s.request = req;
        let op = if read_ok && s.request.len() >= t::HEADER_BYTES {
            read_u16_le(&s.request, t::OPERATION_OFFSET)
        } else {
            0
        };
        if !read_ok || (posted && op != t::SUBMIT && op != t::WRITE_SYNC) {
            s.request.clear();
            self.ring_fault(s);
            return;
        }
        s.ring_head = sequence;
        if !self.ring_store32(s, t::RING_HEAD_OFFSET, sequence) {
            s.request.clear();
            self.ring_fault(s);
            return;
        }
        self.counters.inc(&self.counters.ring_requests, 1);
        if posted {
            self.counters.inc(&self.counters.ring_posted_requests, 1);
        }
        s.ring_entry = true;
        s.ring_posted = posted;
        s.ring_sequence = sequence;
        s.ring_context = read_u64_le(&s.request, t::CONTEXT_OFFSET);
        s.request_bytes = bytes;
        s.reply_address = s.ring_response;
        s.reply_capacity = if posted {
            t::HEADER_BYTES as u32
        } else {
            capacity
        };
        if !self.start_request(s) {
            s.request.clear();
            s.response_bytes = 0;
            self.ring_retire(s, t::MMIO_ERROR);
        }
    }

    fn ring_consume(&self, s: &mut VenusInner) {
        debug_assert!(!s.has_iothread || self.is_ring_thread(s));
        while s.ring_registered
            && s.ring_state == t::RING_ACTIVE
            && s.status != t::MMIO_PENDING
            && s.socket >= 0
            && Self::io_active(s)
        {
            let Some(mut tail) = self.ring_load32(s, t::RING_TAIL_OFFSET) else {
                self.ring_fault(s);
                return;
            };
            if tail == s.ring_head {
                if s.ring_idle {
                    return;
                }
                s.ring_idle = true;
                if !self.ring_store32(s, t::RING_IDLE_OFFSET, 1) {
                    self.ring_fault(s);
                    return;
                }
                let Some(tail2) = self.ring_load32(s, t::RING_TAIL_OFFSET) else {
                    self.ring_fault(s);
                    return;
                };
                tail = tail2;
                if tail == s.ring_head {
                    return;
                }
            }
            if tail.wrapping_sub(s.ring_head) > t::RING_ENTRIES {
                self.ring_fault(s);
                return;
            }
            if s.ring_idle {
                s.ring_idle = false;
                if !self.ring_store32(s, t::RING_IDLE_OFFSET, 0) {
                    self.ring_fault(s);
                    return;
                }
            }
            let next_seq = s.ring_head.wrapping_add(1);
            self.ring_start(s, next_seq);
        }
    }

    fn ring_register(&self, s: &mut VenusInner) {
        let control = s.ring_staged_control;
        let data = s.ring_staged_data;
        let response = s.response_address;
        let capacity = s.response_capacity;

        self.ring_unregister(s);
        let bad_geom = !s.doorbell_installed
            || control % t::PAGE_BYTES != 0
            || data % t::PAGE_BYTES != 0
            || control > u64::MAX - t::RING_CONTROL_BYTES
            || data > u64::MAX - RING_DATA_BYTES
            || (capacity as usize) < t::HEADER_BYTES
            || (capacity as usize) > RESPONSE_BUF_BYTES
            || response > u64::MAX - (capacity as u64)
            || ranges_overlap(control, t::RING_CONTROL_BYTES, data, RING_DATA_BYTES)
            || ranges_overlap(control, t::RING_CONTROL_BYTES, response, capacity as u64)
            || ranges_overlap(data, RING_DATA_BYTES, response, capacity as u64);
        if bad_geom {
            s.ring_state = t::RING_FAULT;
            return;
        }
        if s.has_iothread {
            let ok = unsafe {
                (self.ops.ring_cache_init)(
                    self.host,
                    control,
                    t::RING_CONTROL_BYTES,
                    data,
                    RING_DATA_BYTES,
                    response,
                    capacity,
                )
            };
            if !ok {
                s.ring_state = t::RING_FAULT;
                return;
            }
            s.ring_cached = true;
        }
        s.ring_control = control;
        let magic = self.ring_load32(s, t::RING_MAGIC_OFFSET);
        let version = self.ring_load32(s, t::RING_VERSION_OFFSET);
        let tail = self.ring_load32(s, t::RING_TAIL_OFFSET);
        if magic != Some(t::RING_MAGIC) || version != Some(t::RING_VERSION) || tail != Some(0) {
            self.ring_uncache(s);
            s.ring_state = t::RING_FAULT;
            return;
        }
        s.ring_data = data;
        s.ring_response = response;
        s.ring_response_capacity = capacity;
        s.ring_head = 0;
        s.ring_retired = 0;
        s.ring_posted_errors = 0;
        s.ring_idle = true;
        s.timeline_sequence.fill(0);
        s.ring_registered = true;

        let timeline_bytes = t::RING_TIMELINE_SLOTS * (t::RING_TIMELINE_SLOT_BYTES as u32);
        let zero_ok = unsafe {
            (self.ops.pci_dma_zero)(
                self.host,
                control + (t::RING_TIMELINE_OFFSET as u64),
                timeline_bytes,
            )
        };
        if !zero_ok
            || !self.ring_store32(s, t::RING_HEAD_OFFSET, 0)
            || !self.ring_store32(s, t::RING_RETIRED_OFFSET, 0)
            || !self.ring_store32(s, t::RING_RESULT_STATUS_OFFSET, 0)
            || !self.ring_store32(s, t::RING_RESULT_BYTES_OFFSET, 0)
            || !self.ring_store32(s, t::RING_POSTED_ERRORS_OFFSET, 0)
            || !self.ring_store64(s, t::RING_POSTED_ERROR_CONTEXT_OFFSET, 0)
            || !self.ring_store32(s, t::RING_IDLE_OFFSET, 1)
        {
            self.ring_unregister(s);
            s.ring_state = t::RING_FAULT;
            return;
        }
        self.ring_set_state(s, t::RING_ACTIVE);
    }

    fn destroy_early(&self) {
        {
            let mut s = self.inner.lock().unwrap();
            s.stopping = true;
            self.watch_socket(&mut s);
            if s.socket >= 0 {
                socket::close_fd(s.socket);
                s.socket = -1;
            }
            if s.standby >= 0 {
                socket::close_fd(s.standby);
                s.standby = -1;
            }
        }
        unsafe {
            (self.ops.iothread_stop)(self.host);
            (self.ops.main_handles_free)(self.host);
            (self.ops.host_free)(self.host);
        }
    }
}

// ---- QEMU C callbacks bridged back into Rust ----

unsafe extern "C" fn cb_readable(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if s.socket >= 0 && s.socket_read && LightningVenus::io_active(&s) {
        dev.receive(&mut s);
    }
}

unsafe extern "C" fn cb_writable(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if s.socket >= 0 && s.socket_write && LightningVenus::io_active(&s) {
        dev.send_pending(&mut s);
    }
}

unsafe extern "C" fn cb_timeout(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if LightningVenus::io_active(&s) {
        dev.disconnect(&mut s);
    }
}

unsafe extern "C" fn cb_reconnect(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if s.stopping || s.socket >= 0 {
        return;
    }
    if !s.supervise {
        if let Ok(fd) = dev.open_endpoint(&s) {
            dev.adopt(&mut s, fd, false);
        } else {
            s.reconnect_attempts = s.reconnect_attempts.wrapping_add(1);
            if (s.reconnect_attempts as i64) < TIMEOUT_MS / RECONNECT_MS {
                dev.supervise_after(RECONNECT_MS);
            }
        }
        return;
    }
    if !dev.standby_alive(&mut s) {
        s.standby = dev.open_endpoint(&s).unwrap_or(-1);
    }
    if s.acknowledged && s.standby >= 0 {
        let fd = s.standby;
        s.standby = -1;
        dev.adopt(&mut s, fd, true);
        return;
    }
    s.supervise_ms = (s.supervise_ms * 2).min(SUPERVISE_MAX_MS);
    dev.supervise_after(s.supervise_ms);
}

unsafe extern "C" fn cb_doorbell_event(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if LightningVenus::io_active(&s) {
        dev.counters.inc(&dev.counters.ring_doorbells, 1);
        dev.ring_consume(&mut s);
    }
}

unsafe extern "C" fn cb_doorbell_mmio_write(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    dev.counters.inc(&dev.counters.ring_doorbell_writes, 1);
    if s.has_iothread {
        unsafe { (dev.ops.bh_schedule_io)(dev.host) };
        return;
    }
    dev.ring_consume(&mut s);
}

unsafe extern "C" fn cb_io_bh(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if !LightningVenus::io_active(&s) {
        return;
    }
    dev.watch_socket(&mut s);
    if s.socket >= 0
        && s.status == t::MMIO_PENDING
        && !s.request.is_empty()
        && s.sent < (s.request_bytes as usize)
        && !s.send_blocked
        && (s.main_work & VENUS_MAIN_START) == 0
    {
        dev.send_pending(&mut s);
    }
    dev.ring_consume(&mut s);
}

unsafe extern "C" fn cb_main_bh(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if !LightningVenus::io_active(&s) {
        return;
    }
    let work = s.main_work;
    s.main_work = 0;
    if (work & VENUS_MAIN_DISCONNECT) != 0 {
        dev.disconnect(&mut s);
    } else if (work & VENUS_MAIN_START) != 0 {
        dev.revoke_request(&mut s);
    } else if (work & VENUS_MAIN_FINISH) != 0 {
        s.read_held = false;
        dev.finish_reply(&mut s);
    }
    if s.has_iothread {
        unsafe { (dev.ops.bh_schedule_io)(dev.host) };
    }
}

unsafe extern "C" fn cb_irq_bh(opaque: *mut c_void) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let s = dev.inner.lock().unwrap();
    if !s.stopping {
        dev.update_irq(&s);
    }
}

unsafe extern "C" fn cb_vm_state(opaque: *mut c_void, running: bool) {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    s.paused = !running;
    dev.watch_socket(&mut s);
    dev.watch_doorbell(&mut s);
    if !running {
        unsafe { (dev.ops.timer_del_request)(dev.host) };
        return;
    }
    if s.status == t::MMIO_PENDING && s.socket >= 0 && !s.read_held {
        let now = unsafe { (dev.ops.now_ms)() };
        unsafe { (dev.ops.timer_mod_request)(dev.host, now + TIMEOUT_MS) };
    }
    if s.main_work != 0 {
        unsafe { (dev.ops.bh_schedule_main)(dev.host) };
    }
    unsafe { (dev.ops.bh_schedule_io)(dev.host) };
}

unsafe extern "C" fn cb_get_worker_state(opaque: *mut c_void) -> u32 {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let mut s = dev.inner.lock().unwrap();
    if s.supervise {
        dev.worker_state(&mut s)
    } else if s.socket >= 0 {
        t::WORKER_CONNECTED
    } else {
        0
    }
}

unsafe extern "C" fn cb_get_ring_iothread(opaque: *mut c_void) -> bool {
    let dev = unsafe { &*(opaque as *const LightningVenus) };
    let s = dev.inner.lock().unwrap();
    s.has_iothread
}

unsafe extern "C" fn cb_release_state(opaque: *mut c_void) {
    if opaque.is_null() {
        return;
    }
    let dev = unsafe { Box::from_raw(opaque as *mut LightningVenus) };
    unsafe { (dev.ops.host_free)(dev.host) };
}

// ---- Public C-ABI matching `include/hw/lightning/lightning-venus.h` ----

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_new(
    device: *mut c_void,
    ops: *const LightningVenusHostOps,
    endpoint: *const c_char,
    irq: Option<VenusIrqFn>,
    irq_opaque: *mut c_void,
    aperture_bytes: u64,
    low_mmio: bool,
    ring_iothread: bool,
    supervise: bool,
    errp: *mut c_void,
) -> *mut LightningVenus {
    if ops.is_null() || endpoint.is_null() {
        return core::ptr::null_mut();
    }
    let ops = unsafe { *ops };
    let endpoint_bytes = unsafe { CStr::from_ptr(endpoint) }.to_bytes();
    if endpoint_bytes.is_empty() {
        return core::ptr::null_mut();
    }
    if !aperture_bytes.is_power_of_two()
        || aperture_bytes < t::APERTURE_BYTES
        || aperture_bytes > t::MAX_APERTURE_BYTES
    {
        set_err_cstr(
            &ops,
            errp,
            0,
            "Venus aperture must be a power of two from 512 MiB to 32 GiB",
        );
        return core::ptr::null_mut();
    }
    if low_mmio && aperture_bytes != (1u64 << 30) {
        set_err_cstr(
            &ops,
            errp,
            0,
            "32-bit low-MMIO Venus BAR requires exactly 1 GiB aperture",
        );
        return core::ptr::null_mut();
    }
    if endpoint_bytes.len() >= socket::MAX_UNIX_PATH_BYTES {
        set_err_cstr(&ops, errp, 0, "Venus endpoint is too long");
        return core::ptr::null_mut();
    }

    let host = unsafe { (ops.host_alloc)(device, MAX_MAPPINGS as u32) };
    if host.is_null() {
        set_err_cstr(&ops, errp, 0, "Venus host allocation failed");
        return core::ptr::null_mut();
    }

    let mut instance_id = [0u8; 16];
    unsafe { (ops.uuid_generate)(instance_id.as_mut_ptr()) };

    let dev = Box::new(LightningVenus {
        ops,
        host,
        counters: Counters::new(),
        inner: Mutex::new(VenusInner {
            instance_id,
            irq,
            irq_opaque,
            scanout: None,
            revoke_scanout: None,
            scanout_opaque: core::ptr::null_mut(),
            irq_pending: false,
            irq_enabled: 0,
            socket: -1,
            descriptor: -1,
            aperture_bytes,
            aperture_bar: if aperture_bytes == t::APERTURE_BYTES {
                t::APERTURE_BAR
            } else {
                t::LARGE_APERTURE_BAR
            },
            events: [0u32; EVENT_ENTRIES],
            event_head: 0,
            event_count: 0,
            event_overflow: false,
            frame: [0u8; t::HEADER_BYTES],
            frame_received: 0,
            mappings: vec![VenusMapping::default(); MAX_MAPPINGS],
            endpoint: endpoint_bytes.to_vec(),
            reconnect_attempts: 0,
            request_address: 0,
            response_address: 0,
            request_bytes: 0,
            response_capacity: 0,
            response_bytes: 0,
            status: t::MMIO_IDLE,
            request: Vec::new(),
            sent: 0,
            received: 0,
            expected: 0,
            used: false,
            response: vec![0u8; RESPONSE_BUF_BYTES],
            reply_address: 0,
            reply_capacity: 0,
            ring_entry: false,
            ring_posted: false,
            ring_sequence: 0,
            ring_context: 0,
            host_publish: false,
            ring_staged_control: 0,
            ring_staged_data: 0,
            ring_control: 0,
            ring_data: 0,
            ring_response: 0,
            ring_response_capacity: 0,
            ring_registered: false,
            ring_idle: false,
            ring_state: t::RING_OFF,
            ring_head: 0,
            ring_retired: 0,
            ring_posted_errors: 0,
            timeline_sequence: [0u32; t::RING_TIMELINE_SLOTS as usize],
            doorbell_installed: false,
            doorbell_eventfd: false,
            doorbell_attached: false,
            has_iothread: false,
            main_work: 0,
            paused: false,
            stopping: false,
            read_held: false,
            send_blocked: false,
            socket_read: false,
            socket_write: false,
            ring_cached: false,
            supervise,
            acknowledged: false,
            resetting: false,
            lost_pending: false,
            standby: -1,
            supervise_ms: RECONNECT_MS,
        }),
    });
    let ptr = Box::into_raw(dev);
    let dev = unsafe { &*ptr };

    unsafe {
        (dev.ops.main_handles_init)(dev.host, cb_main_bh, cb_irq_bh, cb_reconnect, dev.as_opaque());
    }
    if ring_iothread {
        let mut paused = false;
        let ok = unsafe {
            (dev.ops.iothread_start)(
                dev.host,
                cb_io_bh,
                cb_vm_state,
                dev.as_opaque(),
                errp,
                &mut paused,
            )
        };
        if !ok {
            dev.destroy_early();
            drop(unsafe { Box::from_raw(ptr) });
            return core::ptr::null_mut();
        }
        let mut s = dev.inner.lock().unwrap();
        s.has_iothread = true;
        s.paused = paused;
    }
    let on_iothread = dev.inner.lock().unwrap().has_iothread;
    unsafe { (dev.ops.request_timer_init)(dev.host, on_iothread, cb_timeout, dev.as_opaque()) };

    let connected_or_supervised = {
        let mut s = dev.inner.lock().unwrap();
        match dev.open_endpoint(&s) {
            Ok(fd) => {
                dev.adopt(&mut s, fd, false);
                true
            }
            Err(_) if supervise => {
                let ep = String::from_utf8_lossy(&s.endpoint);
                report_cstr(
                    dev.ops.report_warn,
                    &format!("Lightning Venus: no worker at {ep} yet; the device waits for one"),
                );
                s.acknowledged = true;
                dev.supervise_after(RECONNECT_MS);
                true
            }
            Err(err) => {
                set_err_cstr(
                    &dev.ops,
                    errp,
                    err,
                    "Cannot connect the Venus host service",
                );
                false
            }
        }
    };
    if !connected_or_supervised {
        dev.destroy_early();
        drop(unsafe { Box::from_raw(ptr) });
        return core::ptr::null_mut();
    }

    let (aperture_bar, is_64bit) = if aperture_bytes == t::APERTURE_BYTES {
        (t::APERTURE_BAR, false)
    } else {
        (t::LARGE_APERTURE_BAR, !low_mmio)
    };
    unsafe { (dev.ops.aperture_init)(dev.host, aperture_bytes, aperture_bar, is_64bit) };

    {
        let mut s = dev.inner.lock().unwrap();
        let mut eventfd_active = false;
        let installed = unsafe {
            (dev.ops.doorbell_install)(
                dev.host,
                s.has_iothread,
                cb_doorbell_mmio_write,
                cb_doorbell_event,
                dev.as_opaque(),
                &mut eventfd_active,
            )
        };
        s.doorbell_installed = installed;
        s.doorbell_eventfd = installed && eventfd_active;
        if s.has_iothread && s.doorbell_eventfd {
            dev.watch_doorbell(&mut s);
        }
    }

    let c = &dev.counters;
    for (name, counter) in [
        (c"venus-events-received", &c.events_received),
        (c"venus-events-dropped", &c.events_dropped),
        (c"venus-ring-doorbells", &c.ring_doorbells),
        (c"venus-ring-doorbell-writes", &c.ring_doorbell_writes),
        (c"venus-ring-requests", &c.ring_requests),
        (c"venus-ring-posted", &c.ring_posted_requests),
        (c"venus-ring-faults", &c.ring_faults),
        (c"venus-sync-values", &c.sync_values),
        (c"venus-ring-thread-retires", &c.ring_thread_retires),
        (c"venus-ring-bql-bounces", &c.ring_bql_bounces),
        (c"venus-worker-epoch", &c.worker_epoch),
        (c"venus-worker-losses", &c.worker_losses),
        (c"venus-worker-probes", &c.worker_probes),
        (c"venus-worker-standby-drops", &c.worker_standby_drops),
        (c"venus-ring-failed-entries", &c.ring_failed_entries),
    ] {
        unsafe { (dev.ops.add_u64_prop)(dev.host, name.as_ptr(), counter.as_ptr()) };
    }
    unsafe {
        (dev.ops.add_u32_prop)(
            dev.host,
            c"venus-worker-state".as_ptr(),
            cb_get_worker_state,
            dev.as_opaque(),
        );
        (dev.ops.add_bool_release_prop)(
            dev.host,
            c"venus-ring-iothread".as_ptr(),
            cb_get_ring_iothread,
            cb_release_state,
            dev.as_opaque(),
        );
    }
    ptr
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_free(venus: *mut LightningVenus) {
    if venus.is_null() {
        return;
    }
    let dev = unsafe { &*venus };
    {
        let mut s = dev.inner.lock().unwrap();
        s.stopping = true;
        dev.watch_socket(&mut s);
        dev.watch_doorbell(&mut s);
        s.irq_enabled = 0;
        s.irq_pending = false;
        dev.update_irq(&s);
        dev.ring_unregister(&mut s);
        dev.disconnect(&mut s);
        if s.standby >= 0 {
            socket::close_fd(s.standby);
            s.standby = -1;
        }
    }
    unsafe {
        (dev.ops.iothread_stop)(dev.host);
        (dev.ops.doorbell_remove)(dev.host);
        (dev.ops.main_handles_free)(dev.host);
        (dev.ops.aperture_unparent)(dev.host);
    }
    dev.inner.lock().unwrap().has_iothread = false;
    // `cb_release_state` drops `Box<LightningVenus>` and calls `host_free` on device finalize.
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_reset(venus: *mut LightningVenus) {
    if venus.is_null() {
        return;
    }
    let dev = unsafe { &*venus };
    let mut s = dev.inner.lock().unwrap();
    unsafe { (dev.ops.uuid_generate)(s.instance_id.as_mut_ptr()) };
    s.irq_enabled = 0;
    s.irq_pending = false;
    s.event_head = 0;
    s.event_count = 0;
    s.event_overflow = false;
    dev.update_irq(&s);
    if s.used || (s.supervise && s.socket < 0) {
        dev.reset_connection(&mut s);
    }
    dev.ring_unregister(&mut s);
    s.ring_staged_control = 0;
    s.ring_staged_data = 0;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_set_scanout(
    venus: *mut LightningVenus,
    scanout: Option<VenusScanoutFn>,
    revoke: Option<VenusRevokeFn>,
    opaque: *mut c_void,
) {
    if venus.is_null() {
        return;
    }
    let dev = unsafe { &*venus };
    let mut s = dev.inner.lock().unwrap();
    s.scanout = scanout;
    s.revoke_scanout = revoke;
    s.scanout_opaque = opaque;
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_read(venus: *mut LightningVenus, address: u64) -> u64 {
    if venus.is_null() {
        return 0;
    }
    let dev = unsafe { &*venus };
    let mut s = dev.inner.lock().unwrap();
    match address as usize {
        t::MMIO_REG_MAGIC => {
            if s.socket >= 0 {
                u64::from(t::MAGIC)
            } else {
                0
            }
        }
        t::MMIO_REG_CAPABILITIES => {
            let mut caps = t::MMIO_INSTANCE_ID;
            if s.irq.is_some() {
                caps |= t::MMIO_COMPLETION_IRQ | t::MMIO_SYNC_EVENTS;
            }
            if s.aperture_bar != t::APERTURE_BAR {
                caps |= t::MMIO_LARGE_APERTURE;
            }
            if s.doorbell_installed {
                caps |= t::MMIO_SHARED_RING | t::MMIO_POSTED_SYNC_WRITES;
            }
            if s.supervise {
                caps |= t::MMIO_WORKER_SUPERVISION;
            }
            u64::from(caps)
        }
        t::MMIO_REG_WORKER_STATE => {
            if s.supervise {
                u64::from(dev.worker_state(&mut s))
            } else {
                0
            }
        }
        t::MMIO_REG_WORKER_EPOCH => {
            if s.supervise {
                u64::from(dev.counters.worker_epoch.load(Ordering::Relaxed) as u32)
            } else {
                0
            }
        }
        t::MMIO_REG_INSTANCE_ID_0
        | t::MMIO_REG_INSTANCE_ID_1
        | t::MMIO_REG_INSTANCE_ID_2
        | t::MMIO_REG_INSTANCE_ID_3 => {
            let off = (address as usize) - t::MMIO_REG_INSTANCE_ID_0;
            u64::from(read_u32_le(&s.instance_id, off))
        }
        t::MMIO_REG_REQUEST_LO => s.request_address & 0xffff_ffff,
        t::MMIO_REG_REQUEST_HI => s.request_address >> 32,
        t::MMIO_REG_REQUEST_BYTES => u64::from(s.request_bytes),
        t::MMIO_REG_RESPONSE_LO => s.response_address & 0xffff_ffff,
        t::MMIO_REG_RESPONSE_HI => s.response_address >> 32,
        t::MMIO_REG_RESPONSE_CAPACITY => u64::from(s.response_capacity),
        t::MMIO_REG_RESPONSE_BYTES => u64::from(s.response_bytes),
        t::MMIO_REG_STATUS => u64::from(s.status),
        t::MMIO_REG_IRQ => u64::from(LightningVenus::irq_sources(&s)),
        t::MMIO_REG_IRQ_ENABLE => u64::from(s.irq_enabled),
        t::MMIO_REG_EVENT => u64::from(dev.pop_event(&mut s)),
        t::MMIO_REG_EVENT_STATUS => {
            if s.event_overflow {
                u64::from(t::MMIO_EVENT_OVERFLOW)
            } else {
                0
            }
        }
        t::MMIO_REG_APERTURE_BAR => u64::from(s.aperture_bar),
        t::MMIO_REG_APERTURE_MIB => s.aperture_bytes >> t::MIB_SHIFT,
        t::MMIO_REG_RING_LO => s.ring_staged_control & 0xffff_ffff,
        t::MMIO_REG_RING_HI => s.ring_staged_control >> 32,
        t::MMIO_REG_RING_DATA_LO => s.ring_staged_data & 0xffff_ffff,
        t::MMIO_REG_RING_DATA_HI => s.ring_staged_data >> 32,
        t::MMIO_REG_RING_STATUS => u64::from(s.ring_state),
        _ => 0,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_write(
    venus: *mut LightningVenus,
    address: u64,
    value: u32,
) {
    if venus.is_null() {
        return;
    }
    let dev = unsafe { &*venus };
    let mut s = dev.inner.lock().unwrap();
    match address as usize {
        t::MMIO_REG_IRQ => {
            if (value & t::MMIO_COMPLETION_IRQ) != 0 {
                s.irq_pending = false;
            }
            dev.update_irq_retrigger(&s, true);
            return;
        }
        t::MMIO_REG_IRQ_ENABLE => {
            s.irq_enabled = if s.irq.is_some() {
                value & IRQ_SOURCES
            } else {
                0
            };
            dev.update_irq(&s);
            return;
        }
        t::MMIO_REG_EVENT_STATUS => {
            if (value & t::MMIO_EVENT_OVERFLOW) != 0 {
                s.event_overflow = false;
            }
            dev.update_irq(&s);
            return;
        }
        t::MMIO_REG_COMMAND if value == t::MMIO_RESET => {
            dev.reset_connection(&mut s);
            return;
        }
        _ => {}
    }
    if s.status == t::MMIO_PENDING || s.socket < 0 {
        return;
    }
    match address as usize {
        t::MMIO_REG_REQUEST_LO => {
            s.request_address = (s.request_address & !0xffff_ffffu64) | u64::from(value);
        }
        t::MMIO_REG_REQUEST_HI => {
            s.request_address = (s.request_address & 0xffff_ffffu64) | (u64::from(value) << 32);
        }
        t::MMIO_REG_REQUEST_BYTES => s.request_bytes = value,
        t::MMIO_REG_RESPONSE_LO => {
            s.response_address = (s.response_address & !0xffff_ffffu64) | u64::from(value);
        }
        t::MMIO_REG_RESPONSE_HI => {
            s.response_address = (s.response_address & 0xffff_ffffu64) | (u64::from(value) << 32);
        }
        t::MMIO_REG_RESPONSE_CAPACITY => s.response_capacity = value,
        t::MMIO_REG_RING_LO => {
            s.ring_staged_control = (s.ring_staged_control & !0xffff_ffffu64) | u64::from(value);
        }
        t::MMIO_REG_RING_HI => {
            s.ring_staged_control =
                (s.ring_staged_control & 0xffff_ffffu64) | (u64::from(value) << 32);
        }
        t::MMIO_REG_RING_DATA_LO => {
            s.ring_staged_data = (s.ring_staged_data & !0xffff_ffffu64) | u64::from(value);
        }
        t::MMIO_REG_RING_DATA_HI => {
            s.ring_staged_data = (s.ring_staged_data & 0xffff_ffffu64) | (u64::from(value) << 32);
        }
        t::MMIO_REG_COMMAND => {
            if value == t::MMIO_REGISTER {
                dev.ring_register(&mut s);
                return;
            }
            if value != t::MMIO_SUBMIT
                || (s.request_bytes as usize) < t::HEADER_BYTES
                || (s.request_bytes as usize) > t::HEADER_BYTES + t::MAX_PAYLOAD_BYTES
                || (s.response_capacity as usize) < t::HEADER_BYTES
                || (s.response_capacity as usize) > RESPONSE_BUF_BYTES
                || s.request_address > u64::MAX - u64::from(s.request_bytes)
                || s.response_address > u64::MAX - u64::from(s.response_capacity)
            {
                dev.complete(&mut s, t::MMIO_ERROR);
                return;
            }
            s.used = true;
            let req_len = s.request_bytes as usize;
            s.request.resize(req_len, 0);
            s.ring_entry = false;
            s.ring_posted = false;
            s.reply_address = s.response_address;
            s.reply_capacity = s.response_capacity;
            let read_ok = unsafe {
                (dev.ops.pci_dma_read)(
                    dev.host,
                    s.request_address,
                    s.request.as_mut_ptr(),
                    s.request_bytes,
                )
            };
            if !read_ok || !dev.start_request(&mut s) {
                s.request.clear();
                dev.complete(&mut s, t::MMIO_ERROR);
            }
        }
        _ => {}
    }
}
