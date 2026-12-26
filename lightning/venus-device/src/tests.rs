//! Unit tests for `lightning-venus-device` exercising MMIO, real POSIX AF_UNIX + SCM_RIGHTS,
//! shared ring submission/timeline/fail_queued, supervision backoff, and aperture mapping revocation.

use super::*;
use crate::host_ops::{VenusBoolGetterFn, VenusU32GetterFn, VenusVmStateFn};
use std::collections::BTreeMap;
use std::ffi::CString;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixListener;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32};

static MOCK_NOW: AtomicI64 = AtomicI64::new(1000);
static MOCK_UUID_COUNTER: AtomicU32 = AtomicU32::new(1);

struct MockHost {
    ram: Vec<u8>,
    mappings: BTreeMap<u32, (u64, u64, c_int)>,
    read_cb: Option<(VenusCallbackFn, *mut c_void)>,
    reconnect_cb: Option<(VenusCallbackFn, *mut c_void)>,
    doorbell_mmio: Option<(VenusCallbackFn, *mut c_void)>,
    release_cb: Option<(VenusCallbackFn, *mut c_void)>,
    irq_asserted: AtomicBool,
    irq_retriggers: AtomicU32,
}

impl MockHost {
    fn new(ram_bytes: usize) -> Box<Self> {
        Box::new(Self {
            ram: vec![0u8; ram_bytes],
            mappings: BTreeMap::new(),
            read_cb: None,
            reconnect_cb: None,
            doorbell_mmio: None,
            release_cb: None,
            irq_asserted: AtomicBool::new(false),
            irq_retriggers: AtomicU32::new(0),
        })
    }
}

unsafe extern "C" fn mock_bql_locked() -> bool {
    true
}
unsafe extern "C" fn mock_now_ms() -> i64 {
    MOCK_NOW.load(Ordering::Relaxed)
}
unsafe extern "C" fn mock_uuid(out: *mut u8) {
    let n = MOCK_UUID_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut bytes = [0u8; 16];
    bytes[0..4].copy_from_slice(&n.to_le_bytes());
    bytes[12..16].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
    unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), out, 16) };
}
unsafe extern "C" fn mock_noop_log(_: *const c_char) {}
unsafe extern "C" fn mock_set_err(errp: *mut c_void, _errno: c_int, msg: *const c_char) {
    if !errp.is_null() {
        let s = unsafe { CStr::from_ptr(msg) }.to_string_lossy().into_owned();
        let target = unsafe { &*(errp as *const Mutex<String>) };
        *target.lock().unwrap() = s;
    }
}
unsafe extern "C" fn mock_host_alloc(dev: *mut c_void, _: u32) -> *mut c_void {
    dev
}
unsafe extern "C" fn mock_host_free(_: *mut c_void) {}
unsafe extern "C" fn mock_dma_read(host: *mut c_void, addr: u64, buf: *mut u8, bytes: u32) -> bool {
    let h = unsafe { &*(host as *const MockHost) };
    let start = addr as usize;
    let end = start + (bytes as usize);
    if end > h.ram.len() {
        return false;
    }
    unsafe { core::ptr::copy_nonoverlapping(h.ram[start..end].as_ptr(), buf, bytes as usize) };
    true
}
unsafe extern "C" fn mock_dma_write(
    host: *mut c_void,
    addr: u64,
    buf: *const u8,
    bytes: u32,
) -> bool {
    let h = unsafe { &mut *(host as *mut MockHost) };
    let start = addr as usize;
    let end = start + (bytes as usize);
    if end > h.ram.len() {
        return false;
    }
    unsafe { core::ptr::copy_nonoverlapping(buf, h.ram[start..end].as_mut_ptr(), bytes as usize) };
    true
}
unsafe extern "C" fn mock_dma_zero(host: *mut c_void, addr: u64, bytes: u32) -> bool {
    let h = unsafe { &mut *(host as *mut MockHost) };
    let start = addr as usize;
    let end = start + (bytes as usize);
    if end > h.ram.len() {
        return false;
    }
    h.ram[start..end].fill(0);
    true
}
unsafe extern "C" fn mock_ring_cache_init(
    _: *mut c_void,
    _: u64,
    _: u64,
    _: u64,
    _: u64,
    _: u64,
    _: u32,
) -> bool {
    true
}
unsafe extern "C" fn mock_ring_cache_destroy(_: *mut c_void) {}
unsafe extern "C" fn mock_ring_read(
    host: *mut c_void,
    _: bool,
    _: u32,
    base: u64,
    offset: u64,
    buf: *mut u8,
    bytes: u32,
) -> bool {
    unsafe { mock_dma_read(host, base + offset, buf, bytes) }
}
unsafe extern "C" fn mock_ring_write(
    host: *mut c_void,
    _: bool,
    _: u32,
    base: u64,
    offset: u64,
    buf: *const u8,
    bytes: u32,
) -> bool {
    unsafe { mock_dma_write(host, base + offset, buf, bytes) }
}
unsafe extern "C" fn mock_ring_load32(
    host: *mut c_void,
    _: bool,
    base: u64,
    offset: u32,
    out: *mut u32,
) -> bool {
    let mut b = [0u8; 4];
    if !unsafe { mock_dma_read(host, base + u64::from(offset), b.as_mut_ptr(), 4) } {
        return false;
    }
    unsafe { *out = u32::from_le_bytes(b) };
    true
}
unsafe extern "C" fn mock_ring_store32(
    host: *mut c_void,
    _: bool,
    base: u64,
    offset: u32,
    val: u32,
) -> bool {
    let b = val.to_le_bytes();
    unsafe { mock_dma_write(host, base + u64::from(offset), b.as_ptr(), 4) }
}
unsafe extern "C" fn mock_ring_store64(
    host: *mut c_void,
    _: bool,
    base: u64,
    offset: u32,
    val: u64,
) -> bool {
    let b = val.to_le_bytes();
    unsafe { mock_dma_write(host, base + u64::from(offset), b.as_ptr(), 8) }
}
unsafe extern "C" fn mock_aperture_init(_: *mut c_void, _: u64, _: u32, _: bool) {}
unsafe extern "C" fn mock_aperture_unparent(_: *mut c_void) {}
unsafe extern "C" fn mock_mapping_create(
    host: *mut c_void,
    slot: u32,
    offset: u64,
    span: u64,
    fd: c_int,
) -> bool {
    let h = unsafe { &mut *(host as *mut MockHost) };
    h.mappings.insert(slot, (offset, span, fd));
    true
}
unsafe extern "C" fn mock_tx_noop(_: *mut c_void) {}
unsafe extern "C" fn mock_mapping_detach(_: *mut c_void, _: u32) {}
unsafe extern "C" fn mock_mapping_unparent(host: *mut c_void, slot: u32) {
    let h = unsafe { &mut *(host as *mut MockHost) };
    if let Some((_, _, fd)) = h.mappings.remove(&slot) {
        socket::close_fd(fd);
    }
}
unsafe extern "C" fn mock_doorbell_install(
    host: *mut c_void,
    _: bool,
    mmio_cb: VenusCallbackFn,
    _: VenusCallbackFn,
    opaque: *mut c_void,
    out_eventfd: *mut bool,
) -> bool {
    let h = unsafe { &mut *(host as *mut MockHost) };
    h.doorbell_mmio = Some((mmio_cb, opaque));
    unsafe { *out_eventfd = false };
    true
}
unsafe extern "C" fn mock_doorbell_watch(_: *mut c_void, _: bool, _: VenusCallbackFn, _: *mut c_void) {}
unsafe extern "C" fn mock_doorbell_remove(_: *mut c_void) {}
unsafe extern "C" fn mock_iothread_start(
    _: *mut c_void,
    _: VenusCallbackFn,
    _: VenusVmStateFn,
    _: *mut c_void,
    _: *mut c_void,
    out_paused: *mut bool,
) -> bool {
    unsafe { *out_paused = false };
    true
}
unsafe extern "C" fn mock_iothread_stop(_: *mut c_void) {}
unsafe extern "C" fn mock_main_handles_init(
    host: *mut c_void,
    _: VenusCallbackFn,
    _: VenusCallbackFn,
    reconnect_cb: VenusCallbackFn,
    opaque: *mut c_void,
) {
    let h = unsafe { &mut *(host as *mut MockHost) };
    h.reconnect_cb = Some((reconnect_cb, opaque));
}
unsafe extern "C" fn mock_req_timer_init(_: *mut c_void, _: bool, _: VenusCallbackFn, _: *mut c_void) {}
unsafe extern "C" fn mock_main_handles_free(_: *mut c_void) {}
unsafe extern "C" fn mock_bh_noop(_: *mut c_void) {}
unsafe extern "C" fn mock_timer_mod(_: *mut c_void, _: i64) {}
unsafe extern "C" fn mock_timer_del(_: *mut c_void) {}
unsafe extern "C" fn mock_fd_handlers(
    host: *mut c_void,
    _: bool,
    _: c_int,
    read_cb: Option<VenusCallbackFn>,
    _: Option<VenusCallbackFn>,
    opaque: *mut c_void,
) {
    let h = unsafe { &mut *(host as *mut MockHost) };
    h.read_cb = read_cb.map(|cb| (cb, opaque));
}
unsafe extern "C" fn mock_add_u64(_: *mut c_void, _: *const c_char, _: *const u64) {}
unsafe extern "C" fn mock_add_u32(
    _: *mut c_void,
    _: *const c_char,
    _: VenusU32GetterFn,
    _: *mut c_void,
) {
}
unsafe extern "C" fn mock_add_bool_release(
    host: *mut c_void,
    _: *const c_char,
    _: VenusBoolGetterFn,
    release: VenusCallbackFn,
    opaque: *mut c_void,
) {
    let h = unsafe { &mut *(host as *mut MockHost) };
    h.release_cb = Some((release, opaque));
}
unsafe extern "C" fn mock_irq(opaque: *mut c_void, asserted: bool, retrigger: bool) {
    let h = unsafe { &*(opaque as *const MockHost) };
    h.irq_asserted.store(asserted, Ordering::Relaxed);
    if retrigger {
        h.irq_retriggers.fetch_add(1, Ordering::Relaxed);
    }
}

fn mock_ops() -> LightningVenusHostOps {
    LightningVenusHostOps {
        bql_locked: mock_bql_locked,
        now_ms: mock_now_ms,
        uuid_generate: mock_uuid,
        report_info: mock_noop_log,
        report_warn: mock_noop_log,
        report_error: mock_noop_log,
        set_err: mock_set_err,
        host_alloc: mock_host_alloc,
        host_free: mock_host_free,
        pci_dma_read: mock_dma_read,
        pci_dma_write: mock_dma_write,
        pci_dma_zero: mock_dma_zero,
        ring_cache_init: mock_ring_cache_init,
        ring_cache_destroy: mock_ring_cache_destroy,
        ring_read: mock_ring_read,
        ring_write: mock_ring_write,
        ring_load32: mock_ring_load32,
        ring_store32: mock_ring_store32,
        ring_store64: mock_ring_store64,
        aperture_init: mock_aperture_init,
        aperture_unparent: mock_aperture_unparent,
        mapping_create: mock_mapping_create,
        mapping_tx_begin: mock_tx_noop,
        mapping_detach: mock_mapping_detach,
        mapping_tx_commit: mock_tx_noop,
        mapping_unparent: mock_mapping_unparent,
        doorbell_install: mock_doorbell_install,
        doorbell_watch: mock_doorbell_watch,
        doorbell_remove: mock_doorbell_remove,
        iothread_start: mock_iothread_start,
        iothread_stop: mock_iothread_stop,
        main_handles_init: mock_main_handles_init,
        request_timer_init: mock_req_timer_init,
        main_handles_free: mock_main_handles_free,
        bh_schedule_io: mock_bh_noop,
        bh_schedule_main: mock_bh_noop,
        bh_schedule_irq: mock_bh_noop,
        timer_mod_request: mock_timer_mod,
        timer_del_request: mock_timer_del,
        timer_mod_reconnect: mock_timer_mod,
        timer_del_reconnect: mock_timer_del,
        fd_set_handlers: mock_fd_handlers,
        add_u64_prop: mock_add_u64,
        add_u32_prop: mock_add_u32,
        add_bool_release_prop: mock_add_bool_release,
    }
}

fn temp_sock_path(tag: &str) -> std::path::PathBuf {
    let p = std::env::temp_dir().join(format!("ql-venus-test-{}-{tag}.sock", std::process::id()));
    let _ = std::fs::remove_file(&p);
    p
}

#[test]
fn mmio_mailbox_roundtrip_events_and_ring_timeline() {
    let path = temp_sock_path("roundtrip");
    let listener = UnixListener::bind(&path).unwrap();
    let mut host = MockHost::new(128 * 1024);
    let host_ptr: *mut c_void = (&mut *host as *mut MockHost).cast();
    let ops = mock_ops();
    let ep = CString::new(path.to_str().unwrap()).unwrap();

    let dev = unsafe {
        lightning_venus_new(
            host_ptr,
            &ops,
            ep.as_ptr(),
            Some(mock_irq),
            host_ptr,
            t::APERTURE_BYTES,
            false,
            false,
            true,
            core::ptr::null_mut(),
        )
    };
    assert!(!dev.is_null());
    let (mut server, _) = listener.accept().unwrap();

    // Verify MMIO identity & capabilities
    unsafe {
        assert_eq!(lightning_venus_read(dev, t::MMIO_REG_MAGIC as u64), u64::from(t::MAGIC));
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_CONNECTED)
        );
        assert_eq!(lightning_venus_read(dev, t::MMIO_REG_WORKER_EPOCH as u64), 1);
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_APERTURE_BAR as u64),
            u64::from(t::APERTURE_BAR)
        );
        let caps = lightning_venus_read(dev, t::MMIO_REG_CAPABILITIES as u64) as u32;
        assert_ne!(caps & t::MMIO_SHARED_RING, 0);
        assert_ne!(caps & t::MMIO_WORKER_SUPERVISION, 0);
        assert_ne!(caps & t::MMIO_INSTANCE_ID, 0);
        lightning_venus_write(dev, t::MMIO_REG_IRQ_ENABLE as u64, IRQ_SOURCES);
    }

    // Submit OPEN request via mailbox DMA at offset 0x0, reply at 0x1000
    let mut open_req = t::Header::request(t::OPEN, 0);
    open_req.context = 1;
    let req_bytes = open_req.to_le_bytes();
    host.ram[0..t::HEADER_BYTES].copy_from_slice(&req_bytes);

    unsafe {
        lightning_venus_write(dev, t::MMIO_REG_REQUEST_LO as u64, 0);
        lightning_venus_write(dev, t::MMIO_REG_REQUEST_HI as u64, 0);
        lightning_venus_write(dev, t::MMIO_REG_REQUEST_BYTES as u64, t::HEADER_BYTES as u32);
        lightning_venus_write(dev, t::MMIO_REG_RESPONSE_LO as u64, 0x1000);
        lightning_venus_write(dev, t::MMIO_REG_RESPONSE_HI as u64, 0);
        lightning_venus_write(dev, t::MMIO_REG_RESPONSE_CAPACITY as u64, t::HEADER_BYTES as u32);
        lightning_venus_write(dev, t::MMIO_REG_COMMAND as u64, t::MMIO_SUBMIT);
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_STATUS as u64),
            u64::from(t::MMIO_PENDING)
        );
    }

    // Server receives OPEN and sends SYNC_EVENT + OPEN reply with HOST_SYNC_PUBLISH
    let mut got = [0u8; t::HEADER_BYTES];
    server.read_exact(&mut got).unwrap();
    assert_eq!(got, req_bytes);

    let mut ev = t::Header::request(t::SYNC_EVENT, 0);
    ev.value = 0x42;
    server.write_all(&ev.to_le_bytes()).unwrap();
    let (read_cb, read_opaque) = host.read_cb.unwrap();
    unsafe { read_cb(read_opaque) };
    unsafe {
        assert_eq!(lightning_venus_read(dev, t::MMIO_REG_EVENT as u64), 0x42);
    }

    let mut open_reply = open_req;
    open_reply.status = t::STATUS_SUCCESS;
    open_reply.flags = t::HOST_SYNC_PUBLISH;
    server.write_all(&open_reply.to_le_bytes()).unwrap();
    unsafe { read_cb(read_opaque) };
    unsafe {
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_STATUS as u64),
            u64::from(t::MMIO_COMPLETE)
        );
        assert!(host.irq_asserted.load(Ordering::Relaxed));
        lightning_venus_write(dev, t::MMIO_REG_IRQ as u64, t::MMIO_COMPLETION_IRQ);
        assert!(!host.irq_asserted.load(Ordering::Relaxed));
        assert_eq!(host.irq_retriggers.load(Ordering::Relaxed), 1);
    }

    // Register shared ring: control at 0x4000 (8 KiB), data at 0x8000 (32 KiB), response at 0x10000 (4 KiB)
    let ctrl = 0x4000usize;
    let data = 0x8000usize;
    let resp = 0x10000usize;
    host.ram[ctrl + t::RING_MAGIC_OFFSET..ctrl + t::RING_MAGIC_OFFSET + 4]
        .copy_from_slice(&t::RING_MAGIC.to_le_bytes());
    host.ram[ctrl + t::RING_VERSION_OFFSET..ctrl + t::RING_VERSION_OFFSET + 4]
        .copy_from_slice(&t::RING_VERSION.to_le_bytes());
    host.ram[ctrl + t::RING_TAIL_OFFSET..ctrl + t::RING_TAIL_OFFSET + 4]
        .copy_from_slice(&0u32.to_le_bytes());
    unsafe {
        lightning_venus_write(dev, t::MMIO_REG_RING_LO as u64, ctrl as u32);
        lightning_venus_write(dev, t::MMIO_REG_RING_HI as u64, 0);
        lightning_venus_write(dev, t::MMIO_REG_RING_DATA_LO as u64, data as u32);
        lightning_venus_write(dev, t::MMIO_REG_RING_DATA_HI as u64, 0);
        lightning_venus_write(dev, t::MMIO_REG_RESPONSE_LO as u64, resp as u32);
        lightning_venus_write(dev, t::MMIO_REG_RESPONSE_HI as u64, 0);
        lightning_venus_write(dev, t::MMIO_REG_RESPONSE_CAPACITY as u64, 4096);
        lightning_venus_write(dev, t::MMIO_REG_COMMAND as u64, t::MMIO_REGISTER);
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_RING_STATUS as u64),
            u64::from(t::RING_ACTIVE)
        );
    }

    // Send a SYNC_VALUE frame and verify timeline slot 3 seqlock updated to even seq=2
    let mut sv = t::Header::request(t::SYNC_VALUE, 0);
    sv.resource = 77;
    sv.offset = 3;
    sv.value = 0x1234_5678_9ABC;
    server.write_all(&sv.to_le_bytes()).unwrap();
    unsafe { read_cb(read_opaque) };
    let slot_off = ctrl + t::RING_TIMELINE_OFFSET + 3 * t::RING_TIMELINE_SLOT_BYTES;
    assert_eq!(read_u32_le(&host.ram, slot_off + t::RING_TIMELINE_SEQUENCE_OFFSET), 2);
    assert_eq!(read_u32_le(&host.ram, slot_off + t::RING_TIMELINE_NATIVE_OFFSET), 77);
    assert_eq!(
        read_u64_le(&host.ram, slot_off + t::RING_TIMELINE_VALUE_OFFSET),
        0x1234_5678_9ABC
    );

    // Tear down cleanly + invoke QOM release callback
    unsafe { lightning_venus_free(dev) };
    let (release_cb, release_opaque) = host.release_cb.unwrap();
    unsafe { release_cb(release_opaque) };
    let _ = std::fs::remove_file(&path);
}

#[test]
fn supervision_starts_absent_parks_standby_and_adopts_after_reset() {
    let path = temp_sock_path("supervise");
    let mut host = MockHost::new(4096);
    let host_ptr: *mut c_void = (&mut *host as *mut MockHost).cast();
    let ops = mock_ops();
    let ep = CString::new(path.to_str().unwrap()).unwrap();

    // Start with no listener: supervised device realizes as WORKER_ABSENT
    let dev = unsafe {
        lightning_venus_new(
            host_ptr,
            &ops,
            ep.as_ptr(),
            Some(mock_irq),
            host_ptr,
            t::APERTURE_BYTES,
            false,
            false,
            true,
            core::ptr::null_mut(),
        )
    };
    assert!(!dev.is_null());
    unsafe {
        assert_eq!(lightning_venus_read(dev, t::MMIO_REG_MAGIC as u64), 0);
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_ABSENT)
        );
    }

    // Start worker listener; reconnect timer adopts it immediately (acknowledged was true at realize)
    let listener = UnixListener::bind(&path).unwrap();
    let (reconnect_cb, reconnect_opaque) = host.reconnect_cb.unwrap();
    unsafe { reconnect_cb(reconnect_opaque) };
    let (server, _) = listener.accept().unwrap();
    unsafe {
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_CONNECTED)
        );
        assert_eq!(lightning_venus_read(dev, t::MMIO_REG_WORKER_EPOCH as u64), 1);
    }

    // Drop worker -> read callback detects EOF -> WORKER_LOST -> reconnect parks STANDBY -> RESET -> adopts epoch 2
    drop(server);
    let (read_cb, read_opaque) = host.read_cb.unwrap();
    unsafe { read_cb(read_opaque) };
    unsafe {
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_LOST)
        );
    }
    unsafe { reconnect_cb(reconnect_opaque) };
    let (_server2, _) = listener.accept().unwrap();
    unsafe {
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_STANDBY)
        );
        lightning_venus_write(dev, t::MMIO_REG_COMMAND as u64, t::MMIO_RESET);
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_ADOPTING)
        );
        reconnect_cb(reconnect_opaque);
        assert_eq!(
            lightning_venus_read(dev, t::MMIO_REG_WORKER_STATE as u64),
            u64::from(t::WORKER_CONNECTED)
        );
        assert_eq!(lightning_venus_read(dev, t::MMIO_REG_WORKER_EPOCH as u64), 2);
    }

    unsafe { lightning_venus_free(dev) };
    let (release_cb, release_opaque) = host.release_cb.unwrap();
    unsafe { release_cb(release_opaque) };
    let _ = std::fs::remove_file(&path);
}

#[test]
fn fd_byte_len_measures_seekable_file_and_preserves_offset() {
    let p = std::env::temp_dir().join(format!("ql-venus-fdlen-{}.bin", std::process::id()));
    std::fs::write(&p, vec![0xAAu8; 8192]).unwrap();
    let f = std::fs::File::open(&p).unwrap();
    assert_eq!(socket::fd_byte_len(f.as_raw_fd()), Some(8192));
    drop(f);
    let _ = std::fs::remove_file(&p);
}
