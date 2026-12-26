//! Module: lightning.contracts.transport
//! Purpose: Define pointer-free Venus guest/kernel/host packets, ring descriptors, and loss probes.
//! Created: 2026-10-09
//! Architecture: Reuses `memory::PAGE_BYTES` and `scanout::valid_geometry`. Owns QEMU proxy
//! wire/ring validators and the atomic Venus worker-loss probe converted from C.

use core::sync::atomic::{AtomicBool, AtomicI64, Ordering};

pub use crate::memory::PAGE_BYTES;

pub const MAGIC: u32 = u32::from_le_bytes(*b"QLVN");
pub const VERSION: u16 = 1;
pub const HEADER_BYTES: usize = 64;
pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_SYNCS: usize = 1024;
pub const MAX_SUBMIT_SYNCS: usize = 64;
pub const MAX_WAIT_SYNCS: usize = MAX_SYNCS;
pub const WAIT_RETRY_MICROSECONDS: u64 = 1000;
pub const TIMER_RESOLUTION_100NS: u64 = 10_000;
pub const WATCH_SAFETY_MILLISECONDS: u64 = 100;
pub const MAX_TIMELINES: u32 = 64;
pub const MAX_CAPSET_BYTES: usize = 4096;
pub const EXTENSION_MASK_WORDS: usize = 32;
pub const CONTROL_BAR_BYTES: u64 = 16384;
pub const APERTURE_BAR: u32 = 3;
pub const APERTURE_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_APERTURE_BYTES: u64 = 32 * 1024 * 1024 * 1024;
pub const LARGE_APERTURE_BAR: u32 = 1;
pub const MIB_SHIFT: u32 = 20;
pub const COMMAND_WORD_BYTES: usize = core::mem::size_of::<u32>();
pub const LUID_BYTES: usize = core::mem::size_of::<u64>();

pub const MMIO_REG_MAGIC: usize = 0x200;
pub const MMIO_REG_CAPABILITIES: usize = 0x204;
pub const MMIO_REG_REQUEST_LO: usize = 0x208;
pub const MMIO_REG_REQUEST_HI: usize = 0x20c;
pub const MMIO_REG_REQUEST_BYTES: usize = 0x210;
pub const MMIO_REG_RESPONSE_LO: usize = 0x218;
pub const MMIO_REG_RESPONSE_HI: usize = 0x21c;
pub const MMIO_REG_RESPONSE_CAPACITY: usize = 0x220;
pub const MMIO_REG_RESPONSE_BYTES: usize = 0x224;
pub const MMIO_REG_STATUS: usize = 0x228;
pub const MMIO_REG_COMMAND: usize = 0x22c;
pub const MMIO_REG_IRQ: usize = 0x230;
pub const MMIO_REG_IRQ_ENABLE: usize = 0x234;
pub const MMIO_REG_EVENT: usize = 0x238;
pub const MMIO_REG_EVENT_STATUS: usize = 0x23c;
pub const MMIO_REG_APERTURE_BAR: usize = 0x240;
pub const MMIO_REG_APERTURE_MIB: usize = 0x244;
pub const MMIO_REG_RING_LO: usize = 0x248;
pub const MMIO_REG_RING_HI: usize = 0x24c;
pub const MMIO_REG_RING_DATA_LO: usize = 0x250;
pub const MMIO_REG_RING_DATA_HI: usize = 0x254;
pub const MMIO_REG_RING_STATUS: usize = 0x258;
pub const MMIO_REG_DOORBELL: usize = 0x25c;
pub const MMIO_REG_WORKER_STATE: usize = 0x260;
pub const MMIO_REG_WORKER_EPOCH: usize = 0x264;
pub const MMIO_REG_INSTANCE_ID_0: usize = 0x268;
pub const MMIO_REG_INSTANCE_ID_1: usize = 0x26c;
pub const MMIO_REG_INSTANCE_ID_2: usize = 0x270;
pub const MMIO_REG_INSTANCE_ID_3: usize = 0x274;
pub const MMIO_REG_END: usize = 0x278;

pub const MMIO_COMPLETION_IRQ: u32 = 1;
pub const MMIO_SYNC_EVENTS: u32 = 1 << 1;
pub const MMIO_SYNC_EVENT_IRQ: u32 = MMIO_SYNC_EVENTS;
pub const MMIO_LARGE_APERTURE: u32 = 1 << 2;
pub const MMIO_SHARED_RING: u32 = 1 << 3;
pub const MMIO_POSTED_SYNC_WRITES: u32 = 1 << 4;
pub const MMIO_WORKER_SUPERVISION: u32 = 1 << 5;
pub const MMIO_INSTANCE_ID: u32 = 1 << 6;

pub const WORKER_CONNECTED: u32 = 1;
pub const WORKER_LOST: u32 = 2;
pub const WORKER_STANDBY: u32 = 3;
pub const WORKER_ADOPTING: u32 = 4;
pub const WORKER_ABSENT: u32 = 5;
pub const RECONNECT_MILLISECONDS: u64 = 10;
pub const MMIO_EVENT_OVERFLOW: u32 = 1;
pub const EVENT_QUEUE_ENTRIES: usize = 64;

pub const MMIO_IDLE: u32 = 0;
pub const MMIO_PENDING: u32 = 1;
pub const MMIO_COMPLETE: u32 = 2;
pub const MMIO_ERROR: u32 = 3;
pub const MMIO_SUBMIT: u32 = 1;
pub const MMIO_RESET: u32 = 2;
pub const MMIO_REGISTER: u32 = 3;

pub const RING_OFF: u32 = 0;
pub const RING_ACTIVE: u32 = 1;
pub const RING_FAULT: u32 = 2;
pub const RING_LOST: u32 = 3;
pub const RING_MAGIC: u32 = u32::from_le_bytes(*b"QLVR");
pub const RING_VERSION: u32 = 1;
pub const RING_CONTROL_BYTES: u64 = 2 * PAGE_BYTES;
pub const RING_ENTRIES: u32 = 8;
pub const RING_SLOT_BYTES: u32 = 4096;
pub const RING_MAGIC_OFFSET: usize = 0;
pub const RING_VERSION_OFFSET: usize = 4;
pub const RING_TAIL_OFFSET: usize = 8;
pub const RING_HEAD_OFFSET: usize = 0x40;
pub const RING_RETIRED_OFFSET: usize = 0x44;
pub const RING_IDLE_OFFSET: usize = 0x48;
pub const RING_STATE_OFFSET: usize = 0x4c;
pub const RING_RESULT_STATUS_OFFSET: usize = 0x50;
pub const RING_RESULT_BYTES_OFFSET: usize = 0x54;
pub const RING_POSTED_ERRORS_OFFSET: usize = 0x58;
pub const RING_POSTED_ERROR_CONTEXT_OFFSET: usize = 0x60;
pub const RING_DESCRIPTORS_OFFSET: usize = 0x80;
pub const RING_DESCRIPTOR_BYTES: usize = 16;
pub const RING_DESCRIPTOR_SEQUENCE_OFFSET: usize = 0;
pub const RING_DESCRIPTOR_FLAGS_OFFSET: usize = 4;
pub const RING_DESCRIPTOR_BYTES_OFFSET: usize = 8;
pub const RING_DESCRIPTOR_CAPACITY_OFFSET: usize = 12;
pub const RING_POSTED: u32 = 1;
pub const RING_TIMELINE_OFFSET: usize = PAGE_BYTES as usize;
pub const RING_TIMELINE_SLOTS: u32 = 256;
pub const RING_TIMELINE_SLOT_BYTES: usize = 16;
pub const RING_TIMELINE_SEQUENCE_OFFSET: usize = 0;
pub const RING_TIMELINE_NATIVE_OFFSET: usize = 4;
pub const RING_TIMELINE_VALUE_OFFSET: usize = 8;

pub const KERNEL_MAX_CLIENTS: usize = 64;
pub const KERNEL_MAX_WATCHES: usize = 256;
pub const MAX_WATCHES: usize = KERNEL_MAX_WATCHES;
pub const WATCH_TOKEN_SLOT_BITS: u32 = 16;
pub const KERNEL_MAX_MAPPINGS: usize = 1024;
pub const KERNEL_REQUEST_DMA_BYTES: usize = 256 * 1024;
pub const KERNEL_EXCHANGE_TIMEOUT_100NS: u64 = 60_000_000;
pub const KERNEL_POOL_TAG: u32 = u32::from_le_bytes(*b"QLVN");
pub const PCI_WORD_SHIFT: u32 = 32;

pub const MAGIC_OFFSET: usize = 0;
pub const VERSION_OFFSET: usize = 4;
pub const OPERATION_OFFSET: usize = 6;
pub const CONTEXT_OFFSET: usize = 8;
pub const RESOURCE_OFFSET: usize = 16;
pub const VALUE_OFFSET: usize = 24;
pub const BYTES_OFFSET: usize = 32;
pub const OFFSET_OFFSET: usize = 40;
pub const STATUS_OFFSET: usize = 48;
pub const FLAGS_OFFSET: usize = 52;
pub const PAYLOAD_BYTES_OFFSET: usize = 56;
pub const RESERVED_OFFSET: usize = 60;

pub const OPEN: u16 = 1;
pub const CLOSE: u16 = 2;
pub const GET_CAPS: u16 = 3;
pub const CREATE_BLOB: u16 = 4;
pub const DESTROY_BLOB: u16 = 5;
pub const MAP_BLOB: u16 = 6;
pub const UNMAP_BLOB: u16 = 7;
pub const SUBMIT: u16 = 8;
pub const CREATE_SYNC: u16 = 9;
pub const DESTROY_SYNC: u16 = 10;
pub const READ_SYNC: u16 = 11;
pub const WRITE_SYNC: u16 = 12;
pub const WAIT_SYNCS: u16 = 13;
pub const FLUSH: u16 = 14;
pub const INVALIDATE: u16 = 15;
pub const IMPORT_BLOB: u16 = 16;
pub const REGISTER_SCANOUT: u16 = 17;
pub const WATCH_SYNCS: u16 = 18;
pub const SYNC_EVENT: u16 = 19;
pub const SYNC_VALUE: u16 = 20;
pub const QUERY_BLOB_BUDGET: u16 = 21;

pub const SYNC_PUBLISH: u32 = 1;
pub const WATCH_SATISFIED: u64 = 1;
pub const HOST_WATCHES: u32 = 1;
pub const HOST_APERTURE_SIZE: u32 = 1 << 1;
pub const HOST_SYNC_PUBLISH: u32 = 1 << 2;
pub const HOST_BLOB_BUDGET: u32 = 1 << 3;

pub const SCANOUT_BGRA8: u32 = 1;
pub const SCANOUT_RGBA8: u32 = 2;
pub const PACKED_WORD_SHIFT: u32 = 32;
pub const SCANOUT_MAX_DIMENSION: u32 = crate::scanout::MAX_DIMENSION;
pub const SCANOUT_PIXEL_BYTES: u32 = crate::scanout::PIXEL_BYTES;

pub const MAPPABLE: u32 = 1;
pub const COHERENT: u32 = 1 << 1;
pub const SHAREABLE: u32 = 1 << 2;
pub const MAP_CACHE_CACHED: u32 = 1;
pub const MAP_CACHE_WRITE_COMBINED: u32 = 2;

pub fn valid_host_memory_cache(properties: u32, cache_mode: u32) -> bool {
    const VISIBLE_COHERENT: u32 = 2 | 4;
    const HOST_CACHED: u32 = 8;
    properties & VISIBLE_COHERENT == VISIBLE_COHERENT
        && match cache_mode {
            MAP_CACHE_CACHED => properties & HOST_CACHED != 0,
            MAP_CACHE_WRITE_COMBINED => properties & HOST_CACHED == 0,
            _ => false,
        }
}

pub const WAIT_ANY: u32 = 1;
pub const STATUS_SUCCESS: i32 = 0;
pub const STATUS_UNSUPPORTED: i32 = 1;
pub const STATUS_INVALID: i32 = 2;
pub const STATUS_DEVICE_LOST: i32 = 3;
pub const STATUS_NO_MEMORY: i32 = 4;
pub const STATUS_TIMEOUT: i32 = 5;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Header {
    pub magic: u32,
    pub version: u16,
    pub operation: u16,
    pub context: u64,
    pub resource: u64,
    pub value: u64,
    pub bytes: u64,
    pub offset: u64,
    pub status: i32,
    pub flags: u32,
    pub payload_bytes: u32,
    pub reserved: u32,
}

impl Header {
    pub fn request(operation: u16, context: u64) -> Self {
        Self {
            magic: MAGIC,
            version: VERSION,
            operation,
            context,
            status: STATUS_UNSUPPORTED,
            ..Self::default()
        }
    }

    pub fn valid_request(&self, payload_bytes: usize) -> bool {
        self.magic == MAGIC
            && self.version == VERSION
            && self.reserved == 0
            && payload_bytes <= MAX_PAYLOAD_BYTES
            && self.payload_bytes as usize == payload_bytes
            && ((OPEN..=WATCH_SYNCS).contains(&self.operation)
                || self.operation == QUERY_BLOB_BUDGET)
            && (self.operation == OPEN || self.context != 0)
    }

    pub fn from_le_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != HEADER_BYTES {
            return None;
        }
        let u16_at = |offset| u16::from_le_bytes(bytes[offset..offset + 2].try_into().unwrap());
        let u32_at = |offset| u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        let u64_at = |offset| u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap());
        Some(Self {
            magic: u32_at(MAGIC_OFFSET),
            version: u16_at(VERSION_OFFSET),
            operation: u16_at(OPERATION_OFFSET),
            context: u64_at(CONTEXT_OFFSET),
            resource: u64_at(RESOURCE_OFFSET),
            value: u64_at(VALUE_OFFSET),
            bytes: u64_at(BYTES_OFFSET),
            offset: u64_at(OFFSET_OFFSET),
            status: u32_at(STATUS_OFFSET) as i32,
            flags: u32_at(FLAGS_OFFSET),
            payload_bytes: u32_at(PAYLOAD_BYTES_OFFSET),
            reserved: u32_at(RESERVED_OFFSET),
        })
    }

    pub fn to_le_bytes(self) -> [u8; HEADER_BYTES] {
        let mut bytes = [0; HEADER_BYTES];
        bytes[MAGIC_OFFSET..VERSION_OFFSET].copy_from_slice(&self.magic.to_le_bytes());
        bytes[VERSION_OFFSET..OPERATION_OFFSET].copy_from_slice(&self.version.to_le_bytes());
        bytes[OPERATION_OFFSET..CONTEXT_OFFSET].copy_from_slice(&self.operation.to_le_bytes());
        bytes[CONTEXT_OFFSET..RESOURCE_OFFSET].copy_from_slice(&self.context.to_le_bytes());
        bytes[RESOURCE_OFFSET..VALUE_OFFSET].copy_from_slice(&self.resource.to_le_bytes());
        bytes[VALUE_OFFSET..BYTES_OFFSET].copy_from_slice(&self.value.to_le_bytes());
        bytes[BYTES_OFFSET..OFFSET_OFFSET].copy_from_slice(&self.bytes.to_le_bytes());
        bytes[OFFSET_OFFSET..STATUS_OFFSET].copy_from_slice(&self.offset.to_le_bytes());
        bytes[STATUS_OFFSET..FLAGS_OFFSET].copy_from_slice(&self.status.to_le_bytes());
        bytes[FLAGS_OFFSET..PAYLOAD_BYTES_OFFSET].copy_from_slice(&self.flags.to_le_bytes());
        bytes[PAYLOAD_BYTES_OFFSET..RESERVED_OFFSET]
            .copy_from_slice(&self.payload_bytes.to_le_bytes());
        bytes[RESERVED_OFFSET..HEADER_BYTES].copy_from_slice(&self.reserved.to_le_bytes());
        bytes
    }
}

/// QEMU proxy request framing check (forwards unknown opcodes with valid context so
/// the host worker answers `STATUS_UNSUPPORTED`).
pub fn valid_proxy_request(request_bytes: &[u8]) -> bool {
    let Some(header_bytes) = request_bytes.get(..HEADER_BYTES) else {
        return false;
    };
    let Some(header) = Header::from_le_bytes(header_bytes) else {
        return false;
    };
    header.magic == MAGIC
        && header.version == VERSION
        && header.payload_bytes as usize == request_bytes.len() - HEADER_BYTES
        && header.reserved == 0
        && (header.operation == OPEN || header.context != 0)
}

/// QEMU proxy reply header check against the in-flight request header and reply buffer.
pub fn decode_proxy_reply_payload(
    request_header: &[u8],
    response_header: &[u8],
    reply_capacity: u32,
) -> Option<u32> {
    let req = Header::from_le_bytes(request_header.get(..HEADER_BYTES)?)?;
    let rep = Header::from_le_bytes(response_header.get(..HEADER_BYTES)?)?;
    let payload = rep.payload_bytes;
    (rep.magic == MAGIC
        && rep.version == VERSION
        && (payload as usize) <= MAX_CAPSET_BYTES
        && (payload as usize).checked_add(HEADER_BYTES)? <= reply_capacity as usize
        && rep.operation == req.operation)
        .then_some(payload)
}

/// Decode an unsolicited `SYNC_EVENT` frame from the Venus worker.
pub fn decode_sync_event_frame(frame: &[u8], has_descriptor: bool) -> Option<u32> {
    let header = Header::from_le_bytes(frame)?;
    (!has_descriptor
        && header.magic == MAGIC
        && header.version == VERSION
        && header.operation == SYNC_EVENT
        && header.payload_bytes == 0
        && header.value != 0
        && header.value <= u32::MAX as u64)
        .then_some(header.value as u32)
}

/// Decode an unsolicited `SYNC_VALUE` frame into `(native_sync, slot, value)`.
pub fn decode_sync_value_frame(frame: &[u8], has_descriptor: bool) -> Option<(u32, u32, u64)> {
    let header = Header::from_le_bytes(frame)?;
    let native_sync = header.resource as u32;
    (!has_descriptor
        && header.magic == MAGIC
        && header.version == VERSION
        && header.operation == SYNC_VALUE
        && header.payload_bytes == 0
        && header.offset < RING_TIMELINE_SLOTS as u64
        && native_sync != 0)
        .then_some((native_sync, header.offset as u32, header.value))
}

/// Validated guest-RAM shared request ring descriptor.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RingDescriptor {
    pub bytes: u32,
    pub capacity: u32,
    pub posted: bool,
}

pub fn decode_ring_descriptor(
    raw: &[u8],
    expected_sequence: u32,
    ring_response_capacity: u32,
) -> Option<RingDescriptor> {
    if raw.len() != RING_DESCRIPTOR_BYTES {
        return None;
    }
    let u32_at = |off| u32::from_le_bytes(raw[off..off + 4].try_into().unwrap());
    let sequence = u32_at(RING_DESCRIPTOR_SEQUENCE_OFFSET);
    let flags = u32_at(RING_DESCRIPTOR_FLAGS_OFFSET);
    let bytes = u32_at(RING_DESCRIPTOR_BYTES_OFFSET);
    let capacity = u32_at(RING_DESCRIPTOR_CAPACITY_OFFSET);
    let posted = flags & RING_POSTED != 0;
    let capacity_ok = if posted {
        capacity == 0
    } else {
        capacity >= HEADER_BYTES as u32 && capacity <= ring_response_capacity
    };
    (sequence == expected_sequence
        && flags & !RING_POSTED == 0
        && bytes >= HEADER_BYTES as u32
        && bytes <= RING_SLOT_BYTES
        && capacity_ok)
        .then_some(RingDescriptor {
            bytes,
            capacity,
            posted,
        })
}

/// Atomic pacing state machine for Venus worker-loss probes (converted from C11
/// `venus_loss_probe.h`). Zero-initialized storage is valid and probes immediately.
pub const LOSS_PROBE_PERIOD_NS: i64 = 100_000_000;
pub const LOSS_TRANSIENT: i32 = -2;
pub const LOSS_UNSUPPORTED: i32 = -1;
pub const LOSS_LIVE: i32 = 0;
pub const LOSS_LOST: i32 = 1;

#[repr(C, align(8))]
pub struct LossProbe {
    lost: AtomicBool,
    unsupported: AtomicBool,
    _reserved: [u8; 6],
    due: AtomicI64,
}

const _: () = assert!(core::mem::size_of::<LossProbe>() == 16);
const _: () = assert!(core::mem::align_of::<LossProbe>() == 8);

impl LossProbe {
    pub const fn new() -> Self {
        Self {
            lost: AtomicBool::new(false),
            unsupported: AtomicBool::new(false),
            _reserved: [0; 6],
            due: AtomicI64::new(0),
        }
    }

    /// True for exactly one caller once per `LOSS_PROBE_PERIOD_NS` while neither
    /// lost nor unsupported.
    pub fn due(&self, now: i64) -> bool {
        if self.lost.load(Ordering::SeqCst) || self.unsupported.load(Ordering::SeqCst) {
            return false;
        }
        let due = self.due.load(Ordering::SeqCst);
        now >= due
            && self
                .due
                .compare_exchange(
                    due,
                    now.saturating_add(LOSS_PROBE_PERIOD_NS),
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                )
                .is_ok()
    }

    /// Records one probe answer; returns true when the connection is (now) lost.
    pub fn record(&self, answer: i32) -> bool {
        if answer == LOSS_LOST {
            self.lost.store(true, Ordering::SeqCst);
        } else if answer == LOSS_UNSUPPORTED {
            self.unsupported.store(true, Ordering::SeqCst);
        }
        self.lost.load(Ordering::SeqCst)
    }
}

impl Default for LossProbe {
    fn default() -> Self {
        Self::new()
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SyncPoint {
    pub sync: u64,
    pub value: u64,
}
pub const SYNC_POINT_BYTES: usize = core::mem::size_of::<SyncPoint>();
pub const SYNC_VALUE_OFFSET: usize = core::mem::size_of::<u64>();

impl SyncPoint {
    pub fn from_le_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != SYNC_POINT_BYTES {
            return None;
        }
        Some(Self {
            sync: u64::from_le_bytes(bytes[..SYNC_VALUE_OFFSET].try_into().unwrap()),
            value: u64::from_le_bytes(bytes[SYNC_VALUE_OFFSET..].try_into().unwrap()),
        })
    }

    pub fn to_le_bytes(self) -> [u8; SYNC_POINT_BYTES] {
        let mut bytes = [0; SYNC_POINT_BYTES];
        bytes[..SYNC_VALUE_OFFSET].copy_from_slice(&self.sync.to_le_bytes());
        bytes[SYNC_VALUE_OFFSET..].copy_from_slice(&self.value.to_le_bytes());
        bytes
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Caps {
    pub wire_format_version: u32,
    pub vk_xml_version: u32,
    pub command_serialization_spec_version: u32,
    pub venus_protocol_spec_version: u32,
    pub supports_blob_id_0: u32,
    pub extension_mask: [u32; EXTENSION_MASK_WORDS],
    pub allow_vk_wait_syncs: u32,
    pub supports_multiple_timelines: u32,
    pub use_guest_vram: u32,
}
pub const CAPS_BYTES: usize = core::mem::size_of::<Caps>();

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScanoutLayout {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub offset: u32,
    pub format: u32,
}

impl ScanoutLayout {
    pub fn from_header(header: &Header) -> Self {
        Self {
            width: header.bytes as u32,
            height: (header.bytes >> PACKED_WORD_SHIFT) as u32,
            stride: header.offset as u32,
            offset: (header.offset >> PACKED_WORD_SHIFT) as u32,
            format: header.flags,
        }
    }

    pub fn fits(&self, capacity: u64) -> bool {
        matches!(self.format, SCANOUT_BGRA8 | SCANOUT_RGBA8)
            && crate::scanout::valid_geometry(
                self.width,
                self.height,
                self.stride,
                self.offset,
                capacity,
            )
    }
}

pub fn valid_operation(header: &Header) -> bool {
    let payload = header.payload_bytes as usize;
    if !header.valid_request(payload) {
        return false;
    }
    match header.operation {
        OPEN => {
            payload == 0
                && header.context == 0
                && header.resource == 0
                && header.value == 0
                && header.bytes == 0
                && header.offset == 0
                && header.flags == 0
        }
        CLOSE | QUERY_BLOB_BUDGET => {
            payload == 0
                && header.resource == 0
                && header.value == 0
                && header.bytes == 0
                && header.offset == 0
                && header.flags == 0
        }
        GET_CAPS => {
            payload == 0
                && header.resource == 0
                && header.value == 0
                && header.offset == 0
                && header.flags == 0
                && header.bytes <= MAX_CAPSET_BYTES as u64
        }
        CREATE_BLOB => {
            payload == 0
                && header.resource == 0
                && header.bytes != 0
                && header.bytes <= APERTURE_BYTES
                && header.value == 0
                && header.flags & !(MAPPABLE | COHERENT | SHAREABLE) == 0
                && (header.flags & COHERENT == 0 || header.flags & MAPPABLE != 0)
        }
        DESTROY_BLOB | MAP_BLOB | UNMAP_BLOB | DESTROY_SYNC | READ_SYNC | IMPORT_BLOB => {
            payload == 0
                && header.resource != 0
                && header.flags == 0
                && header.value == 0
                && header.bytes == 0
                && header.offset == 0
        }
        CREATE_SYNC => {
            payload == 0
                && header.resource == 0
                && header.flags & !SYNC_PUBLISH == 0
                && header.bytes == 0
                && header.offset == 0
        }
        WRITE_SYNC => {
            payload == 0
                && header.resource != 0
                && header.flags == 0
                && header.bytes == 0
                && header.offset == 0
        }
        SUBMIT => {
            let syncs = header.offset as usize;
            let command_bytes = header.bytes as usize;
            syncs <= MAX_SUBMIT_SYNCS
                && header.offset == syncs as u64
                && header.value < MAX_TIMELINES as u64
                && header.resource == 0
                && header.flags == 0
                && header.bytes == command_bytes as u64
                && command_bytes.is_multiple_of(COMMAND_WORD_BYTES)
                && syncs
                    .checked_mul(SYNC_POINT_BYTES)
                    .and_then(|bytes| bytes.checked_add(command_bytes))
                    == Some(payload)
        }
        WAIT_SYNCS => {
            header.bytes != 0
                && header.bytes <= MAX_WAIT_SYNCS as u64
                && header.flags & !WAIT_ANY == 0
                && header.resource == 0
                && header.offset == 0
                && header.bytes.checked_mul(SYNC_POINT_BYTES as u64) == Some(payload as u64)
        }
        WATCH_SYNCS => {
            header.bytes != 0
                && header.bytes <= MAX_WAIT_SYNCS as u64
                && header.flags & !WAIT_ANY == 0
                && header.offset == 0
                && header.value <= u32::MAX as u64
                && header.bytes.checked_mul(SYNC_POINT_BYTES as u64) == Some(payload as u64)
        }
        FLUSH | INVALIDATE => {
            payload == 0
                && header.resource != 0
                && header.flags == 0
                && header.value == 0
                && header.offset.checked_add(header.bytes).is_some()
        }
        REGISTER_SCANOUT => {
            payload == 0
                && header.resource != 0
                && header.value != 0
                && header.value <= u32::MAX as u64
                && ScanoutLayout::from_header(header).fits(APERTURE_BYTES)
        }
        _ => false,
    }
}

const _: () = assert!(core::mem::size_of::<Header>() == HEADER_BYTES);

pub fn constants(mut output: impl FnMut(&str, u64)) {
    for (name, value) in [
        ("MAGIC", MAGIC as u64),
        ("VERSION", VERSION as u64),
        ("HEADER_BYTES", HEADER_BYTES as u64),
        ("MAX_PAYLOAD_BYTES", MAX_PAYLOAD_BYTES as u64),
        ("MAX_SYNCS", MAX_SYNCS as u64),
        ("MAX_SUBMIT_SYNCS", MAX_SUBMIT_SYNCS as u64),
        ("MAX_WAIT_SYNCS", MAX_WAIT_SYNCS as u64),
        ("WAIT_RETRY_MICROSECONDS", WAIT_RETRY_MICROSECONDS),
        ("TIMER_RESOLUTION_100NS", TIMER_RESOLUTION_100NS),
        ("WATCH_SAFETY_MILLISECONDS", WATCH_SAFETY_MILLISECONDS),
        ("MAX_TIMELINES", MAX_TIMELINES as u64),
        ("MAX_CAPSET_BYTES", MAX_CAPSET_BYTES as u64),
        ("EXTENSION_MASK_WORDS", EXTENSION_MASK_WORDS as u64),
        ("CONTROL_BAR_BYTES", CONTROL_BAR_BYTES),
        ("APERTURE_BAR", APERTURE_BAR as u64),
        ("APERTURE_BYTES", APERTURE_BYTES),
        ("MAX_APERTURE_BYTES", MAX_APERTURE_BYTES),
        ("LARGE_APERTURE_BAR", LARGE_APERTURE_BAR as u64),
        ("MIB_SHIFT", MIB_SHIFT as u64),
        ("MMIO_REG_EVENT", MMIO_REG_EVENT as u64),
        ("MMIO_REG_EVENT_STATUS", MMIO_REG_EVENT_STATUS as u64),
        ("MMIO_REG_APERTURE_BAR", MMIO_REG_APERTURE_BAR as u64),
        ("MMIO_REG_APERTURE_MIB", MMIO_REG_APERTURE_MIB as u64),
        ("MMIO_REG_RING_LO", MMIO_REG_RING_LO as u64),
        ("MMIO_REG_RING_HI", MMIO_REG_RING_HI as u64),
        ("MMIO_REG_RING_DATA_LO", MMIO_REG_RING_DATA_LO as u64),
        ("MMIO_REG_RING_DATA_HI", MMIO_REG_RING_DATA_HI as u64),
        ("MMIO_REG_RING_STATUS", MMIO_REG_RING_STATUS as u64),
        ("MMIO_REG_DOORBELL", MMIO_REG_DOORBELL as u64),
        ("MMIO_REG_WORKER_STATE", MMIO_REG_WORKER_STATE as u64),
        ("MMIO_REG_WORKER_EPOCH", MMIO_REG_WORKER_EPOCH as u64),
        ("MMIO_REG_INSTANCE_ID_0", MMIO_REG_INSTANCE_ID_0 as u64),
        ("MMIO_REG_INSTANCE_ID_1", MMIO_REG_INSTANCE_ID_1 as u64),
        ("MMIO_REG_INSTANCE_ID_2", MMIO_REG_INSTANCE_ID_2 as u64),
        ("MMIO_REG_INSTANCE_ID_3", MMIO_REG_INSTANCE_ID_3 as u64),
        ("MMIO_REG_END", MMIO_REG_END as u64),
        ("MMIO_SHARED_RING", MMIO_SHARED_RING as u64),
        ("MMIO_POSTED_SYNC_WRITES", MMIO_POSTED_SYNC_WRITES as u64),
        ("MMIO_REGISTER", MMIO_REGISTER as u64),
        ("MMIO_WORKER_SUPERVISION", MMIO_WORKER_SUPERVISION as u64),
        ("MMIO_INSTANCE_ID", MMIO_INSTANCE_ID as u64),
        ("WORKER_CONNECTED", WORKER_CONNECTED as u64),
        ("WORKER_LOST", WORKER_LOST as u64),
        ("WORKER_STANDBY", WORKER_STANDBY as u64),
        ("WORKER_ADOPTING", WORKER_ADOPTING as u64),
        ("WORKER_ABSENT", WORKER_ABSENT as u64),
        ("RECONNECT_MILLISECONDS", RECONNECT_MILLISECONDS),
        ("RING_OFF", RING_OFF as u64),
        ("RING_ACTIVE", RING_ACTIVE as u64),
        ("RING_FAULT", RING_FAULT as u64),
        ("RING_LOST", RING_LOST as u64),
        ("RING_MAGIC", RING_MAGIC as u64),
        ("RING_VERSION", RING_VERSION as u64),
        ("RING_CONTROL_BYTES", RING_CONTROL_BYTES),
        ("RING_ENTRIES", RING_ENTRIES as u64),
        ("RING_SLOT_BYTES", RING_SLOT_BYTES as u64),
        ("RING_MAGIC_OFFSET", RING_MAGIC_OFFSET as u64),
        ("RING_VERSION_OFFSET", RING_VERSION_OFFSET as u64),
        ("RING_TAIL_OFFSET", RING_TAIL_OFFSET as u64),
        ("RING_HEAD_OFFSET", RING_HEAD_OFFSET as u64),
        ("RING_RETIRED_OFFSET", RING_RETIRED_OFFSET as u64),
        ("RING_IDLE_OFFSET", RING_IDLE_OFFSET as u64),
        ("RING_STATE_OFFSET", RING_STATE_OFFSET as u64),
        ("RING_RESULT_STATUS_OFFSET", RING_RESULT_STATUS_OFFSET as u64),
        ("RING_RESULT_BYTES_OFFSET", RING_RESULT_BYTES_OFFSET as u64),
        ("RING_POSTED_ERRORS_OFFSET", RING_POSTED_ERRORS_OFFSET as u64),
        (
            "RING_POSTED_ERROR_CONTEXT_OFFSET",
            RING_POSTED_ERROR_CONTEXT_OFFSET as u64,
        ),
        ("RING_DESCRIPTORS_OFFSET", RING_DESCRIPTORS_OFFSET as u64),
        ("RING_DESCRIPTOR_BYTES", RING_DESCRIPTOR_BYTES as u64),
        (
            "RING_DESCRIPTOR_SEQUENCE_OFFSET",
            RING_DESCRIPTOR_SEQUENCE_OFFSET as u64,
        ),
        ("RING_DESCRIPTOR_FLAGS_OFFSET", RING_DESCRIPTOR_FLAGS_OFFSET as u64),
        ("RING_DESCRIPTOR_BYTES_OFFSET", RING_DESCRIPTOR_BYTES_OFFSET as u64),
        (
            "RING_DESCRIPTOR_CAPACITY_OFFSET",
            RING_DESCRIPTOR_CAPACITY_OFFSET as u64,
        ),
        ("RING_POSTED", RING_POSTED as u64),
        ("RING_TIMELINE_OFFSET", RING_TIMELINE_OFFSET as u64),
        ("RING_TIMELINE_SLOTS", RING_TIMELINE_SLOTS as u64),
        ("RING_TIMELINE_SLOT_BYTES", RING_TIMELINE_SLOT_BYTES as u64),
        (
            "RING_TIMELINE_SEQUENCE_OFFSET",
            RING_TIMELINE_SEQUENCE_OFFSET as u64,
        ),
        ("RING_TIMELINE_NATIVE_OFFSET", RING_TIMELINE_NATIVE_OFFSET as u64),
        ("RING_TIMELINE_VALUE_OFFSET", RING_TIMELINE_VALUE_OFFSET as u64),
        ("MMIO_SYNC_EVENTS", MMIO_SYNC_EVENTS as u64),
        ("MMIO_SYNC_EVENT_IRQ", MMIO_SYNC_EVENT_IRQ as u64),
        ("MMIO_LARGE_APERTURE", MMIO_LARGE_APERTURE as u64),
        ("MMIO_EVENT_OVERFLOW", MMIO_EVENT_OVERFLOW as u64),
        ("EVENT_QUEUE_ENTRIES", EVENT_QUEUE_ENTRIES as u64),
        ("KERNEL_MAX_WATCHES", KERNEL_MAX_WATCHES as u64),
        ("WATCH_TOKEN_SLOT_BITS", WATCH_TOKEN_SLOT_BITS as u64),
        ("WATCH_SYNCS", WATCH_SYNCS as u64),
        ("SYNC_EVENT", SYNC_EVENT as u64),
        ("SYNC_VALUE", SYNC_VALUE as u64),
        ("QUERY_BLOB_BUDGET", QUERY_BLOB_BUDGET as u64),
        ("SYNC_PUBLISH", SYNC_PUBLISH as u64),
        ("WATCH_SATISFIED", WATCH_SATISFIED),
        ("HOST_WATCHES", HOST_WATCHES as u64),
        ("HOST_APERTURE_SIZE", HOST_APERTURE_SIZE as u64),
        ("HOST_SYNC_PUBLISH", HOST_SYNC_PUBLISH as u64),
        ("HOST_BLOB_BUDGET", HOST_BLOB_BUDGET as u64),
        ("PAGE_BYTES", PAGE_BYTES),
        ("COMMAND_WORD_BYTES", COMMAND_WORD_BYTES as u64),
        ("LUID_BYTES", LUID_BYTES as u64),
        ("MMIO_REG_MAGIC", MMIO_REG_MAGIC as u64),
        ("MMIO_REG_CAPABILITIES", MMIO_REG_CAPABILITIES as u64),
        ("MMIO_REG_REQUEST_LO", MMIO_REG_REQUEST_LO as u64),
        ("MMIO_REG_REQUEST_HI", MMIO_REG_REQUEST_HI as u64),
        ("MMIO_REG_REQUEST_BYTES", MMIO_REG_REQUEST_BYTES as u64),
        ("MMIO_REG_RESPONSE_LO", MMIO_REG_RESPONSE_LO as u64),
        ("MMIO_REG_RESPONSE_HI", MMIO_REG_RESPONSE_HI as u64),
        (
            "MMIO_REG_RESPONSE_CAPACITY",
            MMIO_REG_RESPONSE_CAPACITY as u64,
        ),
        ("MMIO_REG_RESPONSE_BYTES", MMIO_REG_RESPONSE_BYTES as u64),
        ("MMIO_REG_STATUS", MMIO_REG_STATUS as u64),
        ("MMIO_REG_COMMAND", MMIO_REG_COMMAND as u64),
        ("MMIO_REG_IRQ", MMIO_REG_IRQ as u64),
        ("MMIO_REG_IRQ_ENABLE", MMIO_REG_IRQ_ENABLE as u64),
        ("MMIO_COMPLETION_IRQ", MMIO_COMPLETION_IRQ as u64),
        ("MMIO_IDLE", MMIO_IDLE as u64),
        ("MMIO_PENDING", MMIO_PENDING as u64),
        ("MMIO_COMPLETE", MMIO_COMPLETE as u64),
        ("MMIO_ERROR", MMIO_ERROR as u64),
        ("MMIO_SUBMIT", MMIO_SUBMIT as u64),
        ("MMIO_RESET", MMIO_RESET as u64),
        ("KERNEL_MAX_CLIENTS", KERNEL_MAX_CLIENTS as u64),
        ("KERNEL_MAX_MAPPINGS", KERNEL_MAX_MAPPINGS as u64),
        ("KERNEL_REQUEST_DMA_BYTES", KERNEL_REQUEST_DMA_BYTES as u64),
        ("KERNEL_EXCHANGE_TIMEOUT_100NS", KERNEL_EXCHANGE_TIMEOUT_100NS),
        ("KERNEL_POOL_TAG", KERNEL_POOL_TAG as u64),
        ("PCI_WORD_SHIFT", PCI_WORD_SHIFT as u64),
        ("MAGIC_OFFSET", MAGIC_OFFSET as u64),
        ("VERSION_OFFSET", VERSION_OFFSET as u64),
        ("OPERATION_OFFSET", OPERATION_OFFSET as u64),
        ("CONTEXT_OFFSET", CONTEXT_OFFSET as u64),
        ("RESOURCE_OFFSET", RESOURCE_OFFSET as u64),
        ("VALUE_OFFSET", VALUE_OFFSET as u64),
        ("BYTES_OFFSET", BYTES_OFFSET as u64),
        ("OFFSET_OFFSET", OFFSET_OFFSET as u64),
        ("STATUS_OFFSET", STATUS_OFFSET as u64),
        ("FLAGS_OFFSET", FLAGS_OFFSET as u64),
        ("PAYLOAD_BYTES_OFFSET", PAYLOAD_BYTES_OFFSET as u64),
        ("RESERVED_OFFSET", RESERVED_OFFSET as u64),
        ("SYNC_VALUE_OFFSET", SYNC_VALUE_OFFSET as u64),
        ("SYNC_POINT_BYTES", SYNC_POINT_BYTES as u64),
        ("CAPS_BYTES", CAPS_BYTES as u64),
        ("OPEN", OPEN as u64),
        ("CLOSE", CLOSE as u64),
        ("GET_CAPS", GET_CAPS as u64),
        ("CREATE_BLOB", CREATE_BLOB as u64),
        ("DESTROY_BLOB", DESTROY_BLOB as u64),
        ("MAP_BLOB", MAP_BLOB as u64),
        ("UNMAP_BLOB", UNMAP_BLOB as u64),
        ("SUBMIT", SUBMIT as u64),
        ("CREATE_SYNC", CREATE_SYNC as u64),
        ("DESTROY_SYNC", DESTROY_SYNC as u64),
        ("READ_SYNC", READ_SYNC as u64),
        ("WRITE_SYNC", WRITE_SYNC as u64),
        ("WAIT_SYNCS", WAIT_SYNCS as u64),
        ("FLUSH", FLUSH as u64),
        ("INVALIDATE", INVALIDATE as u64),
        ("IMPORT_BLOB", IMPORT_BLOB as u64),
        ("REGISTER_SCANOUT", REGISTER_SCANOUT as u64),
        ("SCANOUT_BGRA8", SCANOUT_BGRA8 as u64),
        ("SCANOUT_RGBA8", SCANOUT_RGBA8 as u64),
        ("PACKED_WORD_SHIFT", PACKED_WORD_SHIFT as u64),
        ("SCANOUT_MAX_DIMENSION", SCANOUT_MAX_DIMENSION as u64),
        ("SCANOUT_PIXEL_BYTES", SCANOUT_PIXEL_BYTES as u64),
        ("MAP_CACHE_CACHED", MAP_CACHE_CACHED as u64),
        ("MAP_CACHE_WRITE_COMBINED", MAP_CACHE_WRITE_COMBINED as u64),
        ("MAPPABLE", MAPPABLE as u64),
        ("COHERENT", COHERENT as u64),
        ("SHAREABLE", SHAREABLE as u64),
        ("WAIT_ANY", WAIT_ANY as u64),
        ("STATUS_SUCCESS", STATUS_SUCCESS as u64),
        ("STATUS_UNSUPPORTED", STATUS_UNSUPPORTED as u64),
        ("STATUS_INVALID", STATUS_INVALID as u64),
        ("STATUS_DEVICE_LOST", STATUS_DEVICE_LOST as u64),
        ("STATUS_NO_MEMORY", STATUS_NO_MEMORY as u64),
        ("STATUS_TIMEOUT", STATUS_TIMEOUT as u64),
    ] {
        output(name, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use std::thread;

    #[test]
    fn aperture_cache_attributes_match_real_allocation_properties() {
        assert!(valid_host_memory_cache(2 | 4 | 8, MAP_CACHE_CACHED));
        assert!(valid_host_memory_cache(2 | 4, MAP_CACHE_WRITE_COMBINED));
        assert!(!valid_host_memory_cache(2 | 4 | 8, MAP_CACHE_WRITE_COMBINED));
        assert!(!valid_host_memory_cache(2 | 4, MAP_CACHE_CACHED));
        for properties in [0, 2, 4, 8, 2 | 8, 4 | 8] {
            assert!(!valid_host_memory_cache(properties, MAP_CACHE_CACHED));
            assert!(!valid_host_memory_cache(properties, MAP_CACHE_WRITE_COMBINED));
        }
        assert!(!valid_host_memory_cache(2 | 4, 0));
        assert!(!valid_host_memory_cache(2 | 4, 3));
    }

    #[test]
    fn display_layout_checks_packed_fields_and_last_pixel() {
        const WIDTH: u32 = 1280;
        const HEIGHT: u32 = 720;
        const STRIDE: u32 = WIDTH * SCANOUT_PIXEL_BYTES + 64;
        const OFFSET: u32 = PAGE_BYTES as u32;
        let mut packet = Header::request(REGISTER_SCANOUT, 1);
        packet.resource = 2;
        packet.value = 3;
        packet.bytes = (u64::from(HEIGHT) << PACKED_WORD_SHIFT) | u64::from(WIDTH);
        packet.offset = (u64::from(OFFSET) << PACKED_WORD_SHIFT) | u64::from(STRIDE);
        packet.flags = SCANOUT_BGRA8;
        let layout = ScanoutLayout::from_header(&packet);
        let end = u64::from(OFFSET)
            + u64::from(HEIGHT - 1) * u64::from(STRIDE)
            + u64::from(WIDTH * SCANOUT_PIXEL_BYTES);

        assert!(valid_operation(&packet));
        assert!(layout.fits(end));
        assert!(!layout.fits(end - 1));
        packet.value = u64::MAX;
        assert!(!valid_operation(&packet));

        for invalid in [
            ScanoutLayout { width: 0, ..layout },
            ScanoutLayout {
                height: u32::MAX,
                ..layout
            },
            ScanoutLayout {
                stride: WIDTH * SCANOUT_PIXEL_BYTES - 1,
                ..layout
            },
            ScanoutLayout {
                offset: OFFSET + 1,
                ..layout
            },
            ScanoutLayout {
                format: u32::MAX,
                ..layout
            },
        ] {
            assert!(!invalid.fits(u64::MAX));
        }
    }

    #[test]
    fn proxy_framing_and_ring_descriptor_validators_match_qemu_contract() {
        let open = Header::request(OPEN, 0).to_le_bytes();
        assert!(valid_proxy_request(&open));

        let mut no_ctx = Header::request(CLOSE, 0).to_le_bytes();
        assert!(!valid_proxy_request(&no_ctx));
        no_ctx[CONTEXT_OFFSET] = 1;
        assert!(valid_proxy_request(&no_ctx));

        let mut reply = Header::request(OPEN, 1);
        reply.payload_bytes = 64;
        assert_eq!(
            decode_proxy_reply_payload(&open, &reply.to_le_bytes(), 128),
            Some(64)
        );
        assert_eq!(
            decode_proxy_reply_payload(&open, &reply.to_le_bytes(), 127),
            None
        );

        let mut ev = Header::request(SYNC_EVENT, 0);
        ev.value = 0x1234;
        assert_eq!(decode_sync_event_frame(&ev.to_le_bytes(), false), Some(0x1234));
        assert_eq!(decode_sync_event_frame(&ev.to_le_bytes(), true), None);

        let mut sv = Header::request(SYNC_VALUE, 0);
        sv.resource = 9;
        sv.offset = 3;
        sv.value = 77;
        assert_eq!(
            decode_sync_value_frame(&sv.to_le_bytes(), false),
            Some((9, 3, 77))
        );

        let mut desc = [0u8; RING_DESCRIPTOR_BYTES];
        desc[0..4].copy_from_slice(&5u32.to_le_bytes());
        desc[8..12].copy_from_slice(&(HEADER_BYTES as u32).to_le_bytes());
        desc[12..16].copy_from_slice(&(HEADER_BYTES as u32).to_le_bytes());
        assert_eq!(
            decode_ring_descriptor(&desc, 5, 256),
            Some(RingDescriptor {
                bytes: HEADER_BYTES as u32,
                capacity: HEADER_BYTES as u32,
                posted: false,
            })
        );
        desc[4..8].copy_from_slice(&RING_POSTED.to_le_bytes());
        assert_eq!(decode_ring_descriptor(&desc, 5, 256), None);
        desc[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert!(decode_ring_descriptor(&desc, 5, 256).unwrap().posted);
    }

    #[test]
    fn loss_probe_pacing_and_thread_contention() {
        let probe = LossProbe::new();
        assert!(probe.due(0));
        assert!(!probe.due(LOSS_PROBE_PERIOD_NS - 1));
        assert!(!probe.record(LOSS_LIVE));
        assert!(probe.due(LOSS_PROBE_PERIOD_NS));
        assert!(!probe.record(LOSS_TRANSIENT));
        assert!(probe.due(2 * LOSS_PROBE_PERIOD_NS));
        assert!(probe.record(LOSS_LOST));
        assert!(probe.record(LOSS_LIVE));
        assert!(!probe.due(100 * LOSS_PROBE_PERIOD_NS));

        let old_kernel = LossProbe::new();
        assert!(old_kernel.due(0) && !old_kernel.record(LOSS_UNSUPPORTED));
        for step in 0..1000 {
            assert!(!old_kernel.due(step * LOSS_PROBE_PERIOD_NS));
        }

        let healthy = LossProbe::new();
        let mut probes = 0;
        let mut now = 0i64;
        while now < 10_000_000_000 {
            if healthy.due(now) {
                probes += 1;
                healthy.record(LOSS_LIVE);
            }
            now += 160_000;
        }
        assert_eq!(probes, 100);

        let shared = Arc::new(LossProbe::new());
        let winners = Arc::new(AtomicUsize::new(0));
        for round in 0..200i64 {
            let start = Arc::new(AtomicBool::new(false));
            let now = round * LOSS_PROBE_PERIOD_NS;
            let handles: Vec<_> = (0..8)
                .map(|_| {
                    let s = Arc::clone(&shared);
                    let w = Arc::clone(&winners);
                    let go = Arc::clone(&start);
                    thread::spawn(move || {
                        while !go.load(Ordering::Acquire) {
                            core::hint::spin_loop();
                        }
                        if s.due(now) {
                            w.fetch_add(1, Ordering::Relaxed);
                        }
                    })
                })
                .collect();
            start.store(true, Ordering::Release);
            for h in handles {
                h.join().unwrap();
            }
        }
        assert_eq!(winners.load(Ordering::Relaxed), 200);
    }

    #[test]
    fn shared_ring_and_framing_invariants() {
        let mut packet = Header::request(IMPORT_BLOB, 1);
        packet.resource = 1;
        let decoded = Header::from_le_bytes(&packet.to_le_bytes()).unwrap();
        assert!(decoded.valid_request(0) && valid_operation(&decoded));
        packet.operation = SYNC_EVENT;
        assert!(!packet.valid_request(0));
        let frame = Header::request(SYNC_VALUE, 1);
        assert!(!frame.valid_request(0));
    }
}
