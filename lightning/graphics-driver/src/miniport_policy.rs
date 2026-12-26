//! Module: lightning.graphics_driver.miniport_policy
//! Purpose: Freestanding `#![no_std]` Rust replacement for legacy `miniport_query.c`
//! and `miniport_contracts.c` policy, validation, capability specs, node metadata,
//! history formatting, and direct WDDM DDI entry points.
//! Created: 2026-12-24

use core::ffi::c_void;
use lightning_contracts::{allocation, memory};

pub const STATUS_SUCCESS: i32 = 0;
pub const STATUS_INVALID_PARAMETER: i32 = 0xC000_000Du32 as i32;
pub const STATUS_BUFFER_TOO_SMALL: i32 = 0xC000_0023u32 as i32;
pub const STATUS_NOT_SUPPORTED: i32 = 0xC000_00BBu32 as i32;

pub const NATIVE_SEGMENT_COUNT: u32 = memory::APERTURE_SEGMENT as u32;
pub const NATIVE_NODE_COUNT: u32 = 1;
pub const REDIRECTION_SHIFT: u32 = 3;
pub const BATCH_ALLOCATIONS: u32 = 16;
pub const INTERRUPT_MESSAGE_NUMBER: u32 = 0;
pub const PAGING_TICKET_BYTES: u32 = 16;
pub const WDDM2_PAGING_PACKET_BUDGET: u32 = 4;

pub const D3DDDIFMT_UNKNOWN: u32 = 0;
pub const D3DDDIFMT_A8R8G8B8: u32 = 21;
pub const D3DDDIFMT_A8B8G8R8: u32 = 32;

const NODE_FRIENDLY_NAME: &[u8] = b"QEMU Lightning graphics";

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DriverCapsSpec {
    pub highest_acceptable_address: i64,
    pub aperture_segment_commit_limit: u64,
    pub max_allocation_list_slot_id: u32,
    pub interrupt_message_number: u32,
    pub max_texture_shift: u32,
    pub nb_asymmetric_nodes: u32,
    pub paging_node: u32,
    pub flip_on_vsync_mmio: u32,
    pub support_non_vga: u32,
    pub no_screen_to_screen_blt: u32,
    pub no_overlap_screen_blt: u32,
    pub multi_engine_aware: u32,
    pub cancel_command_aware: u32,
    pub preemption_aware: u32,
    pub support_per_engine_tdr: u32,
    pub virtual_addressing: u32,
    pub gpu_mmu: u32,
    pub section_backed_primary: u32,
    pub reserved: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SegmentPagingSpec {
    pub segment_count: u32,
    pub paging_buffer_segment_id: u32,
    pub paging_buffer_size: u32,
    pub paging_buffer_private_data_size: u32,
    pub aperture_bytes: u64,
}

#[allow(dead_code)]
pub fn visit_driver_caps_spec(mut f: impl FnMut(&str, &str, usize)) {
    f("highest_acceptable_address", "i64", core::mem::offset_of!(DriverCapsSpec, highest_acceptable_address));
    f("aperture_segment_commit_limit", "u64", core::mem::offset_of!(DriverCapsSpec, aperture_segment_commit_limit));
    f("max_allocation_list_slot_id", "u32", core::mem::offset_of!(DriverCapsSpec, max_allocation_list_slot_id));
    f("interrupt_message_number", "u32", core::mem::offset_of!(DriverCapsSpec, interrupt_message_number));
    f("max_texture_shift", "u32", core::mem::offset_of!(DriverCapsSpec, max_texture_shift));
    f("nb_asymmetric_nodes", "u32", core::mem::offset_of!(DriverCapsSpec, nb_asymmetric_nodes));
    f("paging_node", "u32", core::mem::offset_of!(DriverCapsSpec, paging_node));
    f("flip_on_vsync_mmio", "u32", core::mem::offset_of!(DriverCapsSpec, flip_on_vsync_mmio));
    f("support_non_vga", "u32", core::mem::offset_of!(DriverCapsSpec, support_non_vga));
    f("no_screen_to_screen_blt", "u32", core::mem::offset_of!(DriverCapsSpec, no_screen_to_screen_blt));
    f("no_overlap_screen_blt", "u32", core::mem::offset_of!(DriverCapsSpec, no_overlap_screen_blt));
    f("multi_engine_aware", "u32", core::mem::offset_of!(DriverCapsSpec, multi_engine_aware));
    f("cancel_command_aware", "u32", core::mem::offset_of!(DriverCapsSpec, cancel_command_aware));
    f("preemption_aware", "u32", core::mem::offset_of!(DriverCapsSpec, preemption_aware));
    f("support_per_engine_tdr", "u32", core::mem::offset_of!(DriverCapsSpec, support_per_engine_tdr));
    f("virtual_addressing", "u32", core::mem::offset_of!(DriverCapsSpec, virtual_addressing));
    f("gpu_mmu", "u32", core::mem::offset_of!(DriverCapsSpec, gpu_mmu));
    f("section_backed_primary", "u32", core::mem::offset_of!(DriverCapsSpec, section_backed_primary));
    f("reserved", "u32", core::mem::offset_of!(DriverCapsSpec, reserved));
}

#[allow(dead_code)]
pub fn visit_segment_paging_spec(mut f: impl FnMut(&str, &str, usize)) {
    f("segment_count", "u32", core::mem::offset_of!(SegmentPagingSpec, segment_count));
    f("paging_buffer_segment_id", "u32", core::mem::offset_of!(SegmentPagingSpec, paging_buffer_segment_id));
    f("paging_buffer_size", "u32", core::mem::offset_of!(SegmentPagingSpec, paging_buffer_size));
    f("paging_buffer_private_data_size", "u32", core::mem::offset_of!(SegmentPagingSpec, paging_buffer_private_data_size));
    f("aperture_bytes", "u64", core::mem::offset_of!(SegmentPagingSpec, aperture_bytes));
}

// ---- Direct WDDM DDI callbacks implemented completely in Rust (no C shim) ----

#[no_mangle]
pub extern "C" fn QlgMiniportUnload() {}

#[no_mangle]
pub extern "C" fn QlgMiniportNoDisplayReset(_context: *mut c_void) {}

#[no_mangle]
pub extern "C" fn QlgMiniportInterface(context: *mut c_void, query: *mut c_void) -> i32 {
    if context.is_null() || query.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    STATUS_NOT_SUPPORTED
}

#[no_mangle]
pub unsafe extern "C" fn QlgMiniportAcpi(
    context: *mut c_void,
    _event_type: u32,
    _event: u32,
    _argument: *mut c_void,
    flags: *mut u32,
) -> i32 {
    if context.is_null() || flags.is_null() {
        return STATUS_INVALID_PARAMETER;
    }
    *flags = 0;
    STATUS_NOT_SUPPORTED
}

#[no_mangle]
pub extern "C" fn QlgMiniportCalibrateGpuClock(
    handle: *mut c_void,
    node: u32,
    engine: u32,
    output: *mut c_void,
) -> i32 {
    if handle.is_null()
        || output.is_null()
        || node != allocation::NODE_ORDINAL
        || engine != allocation::ENGINE_ORDINAL
    {
        return STATUS_INVALID_PARAMETER;
    }
    STATUS_NOT_SUPPORTED
}

// ---- Rust policy helpers called by the thin WDK struct marshalers ----

#[no_mangle]
pub unsafe extern "C" fn qlg_build_driver_caps_spec(
    is_wddm2: u32,
    out: *mut DriverCapsSpec,
) -> u32 {
    if out.is_null() {
        return 0;
    }
    let wddm2 = u32::from(is_wddm2 != 0);
    *out = DriverCapsSpec {
        highest_acceptable_address: i64::MAX,
        aperture_segment_commit_limit: memory::APERTURE_BYTES,
        max_allocation_list_slot_id: BATCH_ALLOCATIONS - 1,
        interrupt_message_number: INTERRUPT_MESSAGE_NUMBER,
        max_texture_shift: REDIRECTION_SHIFT,
        nb_asymmetric_nodes: NATIVE_NODE_COUNT,
        paging_node: allocation::NODE_ORDINAL,
        flip_on_vsync_mmio: 1,
        support_non_vga: 1,
        no_screen_to_screen_blt: 1,
        no_overlap_screen_blt: 1,
        multi_engine_aware: 1,
        cancel_command_aware: 1,
        preemption_aware: 1,
        support_per_engine_tdr: 1,
        virtual_addressing: wddm2,
        gpu_mmu: wddm2,
        section_backed_primary: wddm2,
        reserved: 0,
    };
    1
}

#[no_mangle]
pub unsafe extern "C" fn qlg_build_segment_paging_spec(
    is_wddm2: u32,
    out: *mut SegmentPagingSpec,
) -> u32 {
    if out.is_null() {
        return 0;
    }
    let max_jobs = allocation::MAX_PENDING_JOBS as u32;
    let packet_jobs = if is_wddm2 != 0 {
        max_jobs / WDDM2_PAGING_PACKET_BUDGET
    } else {
        max_jobs
    };
    *out = SegmentPagingSpec {
        segment_count: NATIVE_SEGMENT_COUNT,
        paging_buffer_segment_id: 0,
        paging_buffer_size: memory::PAGE_BYTES as u32,
        paging_buffer_private_data_size: packet_jobs * PAGING_TICKET_BYTES,
        aperture_bytes: memory::APERTURE_BYTES,
    };
    1
}

#[no_mangle]
pub extern "C" fn qlg_check_query_buffer(
    input_bytes: u32,
    require_zero_input: u32,
    output_bytes: u32,
    required_output: u32,
) -> i32 {
    if require_zero_input != 0 && input_bytes != 0 {
        return STATUS_INVALID_PARAMETER;
    }
    if output_bytes < required_output {
        return STATUS_BUFFER_TOO_SMALL;
    }
    STATUS_SUCCESS
}

#[no_mangle]
pub extern "C" fn qlg_describe_allocation_format(
    primary_format: u32,
    resource_kind: u32,
    format: u32,
) -> u32 {
    if primary_format != 0 {
        primary_format
    } else if resource_kind == allocation::RESOURCE_BUFFER {
        D3DDDIFMT_UNKNOWN
    } else if format == allocation::FORMAT_BGRA8 {
        D3DDDIFMT_A8R8G8B8
    } else {
        D3DDDIFMT_A8B8G8R8
    }
}

#[no_mangle]
pub extern "C" fn qlg_describe_last_tag(width: u32, height: u32) -> i32 {
    ((width << 16) | (height & 0xffff)) as i32
}

#[no_mangle]
pub extern "C" fn qlg_describe_refresh_denominator(denominator: u32) -> u32 {
    if denominator != 0 { denominator } else { 1 }
}

#[no_mangle]
pub unsafe extern "C" fn qlg_node_metadata_fill_name(
    ordinal: u32,
    out_utf16: *mut u16,
    capacity_u16: u32,
) -> i32 {
    if out_utf16.is_null()
        || ordinal != allocation::NODE_ORDINAL
        || (capacity_u16 as usize) <= NODE_FRIENDLY_NAME.len()
    {
        return STATUS_INVALID_PARAMETER;
    }
    let mut i = 0usize;
    while i < NODE_FRIENDLY_NAME.len() {
        *out_utf16.add(i) = u16::from(NODE_FRIENDLY_NAME[i]);
        i += 1;
    }
    *out_utf16.add(i) = 0;
    STATUS_SUCCESS
}

/// Pure `#![no_std]` Rust native GPU history buffer formatter returning exact `NTSTATUS`.
#[no_mangle]
pub unsafe extern "C" fn qlg_format_history_buffer(
    source: *const u8,
    source_bytes: u32,
    destination: *mut u8,
    destination_bytes: u32,
    offset: u32,
    written: *mut u32,
    precision_out: *mut u32,
    next_out: *mut u32,
) -> i32 {
    const HEADER_BYTES: usize = 24;
    if source.is_null()
        || written.is_null()
        || precision_out.is_null()
        || next_out.is_null()
        || (source_bytes as usize) < HEADER_BYTES
    {
        return STATUS_INVALID_PARAMETER;
    }
    let read_u32 = |off: usize| -> u32 {
        let mut b = [0u8; 4];
        core::ptr::copy_nonoverlapping(source.add(off), b.as_mut_ptr(), 4);
        u32::from_le_bytes(b)
    };
    let count_total = read_u32(4);
    let private_bytes = read_u32(8);
    let reserved = read_u32(12);
    let precision = read_u32(16);
    let private_reserved = read_u32(20);

    let max_entries = ((source_bytes as usize) - HEADER_BYTES) / 8;
    if private_bytes != 8
        || reserved != 0
        || private_reserved != 0
        || !(32..=64).contains(&precision)
        || (count_total as usize) > max_entries
        || offset % 8 != 0
        || (offset / 8) > count_total
    {
        return STATUS_INVALID_PARAMETER;
    }

    let first = offset / 8;
    let remaining = count_total - first;
    let width: u32 = if precision == 32 { 4 } else { 8 };
    let capacity = destination_bytes / width;
    let copy_count = if remaining < capacity {
        remaining
    } else {
        capacity
    };
    if remaining != 0 && (destination.is_null() || copy_count == 0) {
        return STATUS_BUFFER_TOO_SMALL;
    }
    let timestamps = source.add(HEADER_BYTES + (offset as usize));
    if width == 8 {
        if copy_count != 0 {
            core::ptr::copy_nonoverlapping(timestamps, destination, (copy_count as usize) * 8);
        }
    } else {
        let mut i = 0usize;
        while i < copy_count as usize {
            let mut raw = [0u8; 8];
            core::ptr::copy_nonoverlapping(timestamps.add(i * 8), raw.as_mut_ptr(), 8);
            let value = (u64::from_le_bytes(raw) as u32).to_le_bytes();
            core::ptr::copy_nonoverlapping(value.as_ptr(), destination.add(i * 4), 4);
            i += 1;
        }
    }
    *written = copy_count;
    *precision_out = precision;
    *next_out = if copy_count == remaining {
        0
    } else {
        offset + copy_count * 8
    };
    STATUS_SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_ddi_callbacks_and_specs_match_wddm_contract() {
        QlgMiniportUnload();
        QlgMiniportNoDisplayReset(core::ptr::null_mut());
        let mut dummy = 0u8;
        let ptr = (&mut dummy as *mut u8).cast::<c_void>();
        assert_eq!(QlgMiniportInterface(core::ptr::null_mut(), ptr), STATUS_INVALID_PARAMETER);
        assert_eq!(QlgMiniportInterface(ptr, ptr), STATUS_NOT_SUPPORTED);

        let mut flags = 99u32;
        assert_eq!(
            unsafe { QlgMiniportAcpi(ptr, 0, 0, core::ptr::null_mut(), &mut flags) },
            STATUS_NOT_SUPPORTED
        );
        assert_eq!(flags, 0);
        assert_eq!(QlgMiniportCalibrateGpuClock(ptr, 0, 0, ptr), STATUS_NOT_SUPPORTED);
        assert_eq!(QlgMiniportCalibrateGpuClock(ptr, 1, 0, ptr), STATUS_INVALID_PARAMETER);

        let mut caps13 = DriverCapsSpec::default();
        let mut caps20 = DriverCapsSpec::default();
        assert_eq!(unsafe { qlg_build_driver_caps_spec(0, &mut caps13) }, 1);
        assert_eq!(unsafe { qlg_build_driver_caps_spec(1, &mut caps20) }, 1);
        assert_eq!(caps13.virtual_addressing, 0);
        assert_eq!(caps20.virtual_addressing, 1);
        assert_eq!(caps20.gpu_mmu, 1);
        assert_eq!(caps20.section_backed_primary, 1);
        assert_eq!(caps13.max_allocation_list_slot_id, 15);

        let mut seg13 = SegmentPagingSpec::default();
        let mut seg20 = SegmentPagingSpec::default();
        assert_eq!(unsafe { qlg_build_segment_paging_spec(0, &mut seg13) }, 1);
        assert_eq!(unsafe { qlg_build_segment_paging_spec(1, &mut seg20) }, 1);
        assert_eq!(seg13.segment_count, 2);
        assert_eq!(seg13.paging_buffer_private_data_size, seg20.paging_buffer_private_data_size * 4);
    }

    #[test]
    fn allocation_format_node_name_and_history_formatter() {
        assert_eq!(qlg_describe_allocation_format(22, 0, 0), 22);
        assert_eq!(qlg_describe_allocation_format(0, allocation::RESOURCE_BUFFER, 0), D3DDDIFMT_UNKNOWN);
        assert_eq!(qlg_describe_allocation_format(0, allocation::RESOURCE_RGBA8, allocation::FORMAT_BGRA8), D3DDDIFMT_A8R8G8B8);
        assert_eq!(qlg_describe_allocation_format(0, allocation::RESOURCE_RGBA8, allocation::FORMAT_RGBA8), D3DDDIFMT_A8B8G8R8);
        assert_eq!(qlg_describe_last_tag(1920, 1080), ((1920u32 << 16) | 1080u32) as i32);
        assert_eq!(qlg_describe_refresh_denominator(0), 1);
        assert_eq!(qlg_describe_refresh_denominator(60), 60);

        let mut name = [0u16; 32];
        assert_eq!(unsafe { qlg_node_metadata_fill_name(0, name.as_mut_ptr(), 32) }, STATUS_SUCCESS);
        assert_eq!(name[0], b'Q' as u16);
        assert_eq!(name[NODE_FRIENDLY_NAME.len()], 0);
        assert_eq!(unsafe { qlg_node_metadata_fill_name(1, name.as_mut_ptr(), 32) }, STATUS_INVALID_PARAMETER);

        // Build a 2-timestamp 32-bit-precision history buffer and verify chunked formatting
        let mut src = [0u8; 24 + 16];
        src[4..8].copy_from_slice(&2u32.to_le_bytes()); // count
        src[8..12].copy_from_slice(&8u32.to_le_bytes()); // private_bytes
        src[16..20].copy_from_slice(&32u32.to_le_bytes()); // precision
        src[24..32].copy_from_slice(&0x1_0000_00AAu64.to_le_bytes());
        src[32..40].copy_from_slice(&0x2_0000_00BBu64.to_le_bytes());
        let mut dst = [0u8; 4];
        let (mut written, mut prec, mut next) = (0u32, 0u32, 0u32);
        assert_eq!(
            unsafe {
                qlg_format_history_buffer(
                    src.as_ptr(),
                    src.len() as u32,
                    dst.as_mut_ptr(),
                    dst.len() as u32,
                    0,
                    &mut written,
                    &mut prec,
                    &mut next,
                )
            },
            STATUS_SUCCESS
        );
        assert_eq!((written, prec, next), (1, 32, 8));
        assert_eq!(u32::from_le_bytes(dst), 0xAA);
        assert_eq!(
            unsafe {
                qlg_format_history_buffer(
                    src.as_ptr(),
                    src.len() as u32,
                    dst.as_mut_ptr(),
                    dst.len() as u32,
                    next,
                    &mut written,
                    &mut prec,
                    &mut next,
                )
            },
            STATUS_SUCCESS
        );
        assert_eq!((written, prec, next), (1, 32, 0));
        assert_eq!(u32::from_le_bytes(dst), 0xBB);
    }
}
