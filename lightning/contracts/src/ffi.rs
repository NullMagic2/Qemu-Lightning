//! Module: lightning.contracts.ffi
//! Purpose: `extern "C"` ABI boundaries for QEMU C device shims, Windows WDDM miniport C shims,
//! and the Mesa Venus Windows ICD shim.
//! Created: 2026-12-24
//! Architecture: Callers supply private, aligned, non-aliasing snapshots for the duration of
//! each call; zero Rust allocations or unwinding cross any boundary.

use crate::{
    adapter::{
        self, AdapterIdentity, AdapterInfo, BlobBudget, PrivateQuery, PrivateQueryError,
        StartupDiagnostics,
    },
    allocation::AllocationDesc,
    device_policy::{
        DevicePolicy, GpuRegisterPlan, IrqAction, PostCapturePlan, GPU_ERR_NO_IMAGE,
    },
    scanout,
    transport::{self, LossProbe},
};

#[unsafe(no_mangle)]
pub extern "C" fn lightning_scanout_valid(
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    capacity: u64,
) -> bool {
    scanout::valid_geometry(width, height, stride, offset, capacity)
}

/// # Safety
/// `shape` must be readable for `shape_bytes` bytes and `pixels` writable for
/// `pixel_count` `u32` elements without overlap for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_cursor_convert(
    format: u32,
    width: u32,
    height: u32,
    pitch: u32,
    hot_x: u32,
    hot_y: u32,
    shape: *const u8,
    shape_bytes: usize,
    pixels: *mut u32,
    pixel_count: usize,
) -> bool {
    if shape.is_null() || pixels.is_null() {
        return false;
    }
    let (shape, pixels) = unsafe {
        (
            core::slice::from_raw_parts(shape, shape_bytes),
            core::slice::from_raw_parts_mut(pixels, pixel_count),
        )
    };
    scanout::convert_cursor(format, width, height, pitch, hot_x, hot_y, shape, pixels)
}

/// # Safety
/// `request` must be readable for `request_bytes` bytes when `request_bytes > 0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_request_valid(
    request: *const u8,
    request_bytes: usize,
) -> bool {
    if request.is_null() || request_bytes < transport::HEADER_BYTES {
        return false;
    }
    let bytes = unsafe { core::slice::from_raw_parts(request, request_bytes) };
    transport::valid_proxy_request(bytes)
}

/// # Safety
/// `request_header` and `response_header` must each be readable for `QLV_HEADER_BYTES`,
/// and `payload_out` must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_reply_header_valid(
    request_header: *const u8,
    response_header: *const u8,
    reply_capacity: u32,
    payload_out: *mut u32,
) -> bool {
    if request_header.is_null() || response_header.is_null() || payload_out.is_null() {
        return false;
    }
    let (req, rep) = unsafe {
        (
            core::slice::from_raw_parts(request_header, transport::HEADER_BYTES),
            core::slice::from_raw_parts(response_header, transport::HEADER_BYTES),
        )
    };
    let Some(payload) = transport::decode_proxy_reply_payload(req, rep, reply_capacity) else {
        return false;
    };
    unsafe { payload_out.write(payload) };
    true
}

/// # Safety
/// `frame` must be readable for `QLV_HEADER_BYTES` and `token_out` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_event_token(
    frame: *const u8,
    has_descriptor: bool,
    token_out: *mut u32,
) -> bool {
    if frame.is_null() || token_out.is_null() {
        return false;
    }
    let raw = unsafe { core::slice::from_raw_parts(frame, transport::HEADER_BYTES) };
    let Some(token) = transport::decode_sync_event_frame(raw, has_descriptor) else {
        return false;
    };
    unsafe { token_out.write(token) };
    true
}

/// # Safety
/// `frame` must be readable for `QLV_HEADER_BYTES`; `sync_out`, `slot_out`, `value_out` writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_sync_value_decode(
    frame: *const u8,
    has_descriptor: bool,
    sync_out: *mut u32,
    slot_out: *mut u32,
    value_out: *mut u64,
) -> bool {
    if frame.is_null() || sync_out.is_null() || slot_out.is_null() || value_out.is_null() {
        return false;
    }
    let raw = unsafe { core::slice::from_raw_parts(frame, transport::HEADER_BYTES) };
    let Some((sync, slot, value)) = transport::decode_sync_value_frame(raw, has_descriptor) else {
        return false;
    };
    unsafe {
        sync_out.write(sync);
        slot_out.write(slot);
        value_out.write(value);
    }
    true
}

/// # Safety
/// `descriptor` must be readable for `QLV_RING_DESCRIPTOR_BYTES`; out pointers writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lightning_venus_ring_descriptor_decode(
    descriptor: *const u8,
    expected_sequence: u32,
    ring_response_capacity: u32,
    bytes_out: *mut u32,
    capacity_out: *mut u32,
    posted_out: *mut bool,
) -> bool {
    if descriptor.is_null()
        || bytes_out.is_null()
        || capacity_out.is_null()
        || posted_out.is_null()
    {
        return false;
    }
    let raw =
        unsafe { core::slice::from_raw_parts(descriptor, transport::RING_DESCRIPTOR_BYTES) };
    let Some(decoded) =
        transport::decode_ring_descriptor(raw, expected_sequence, ring_response_capacity)
    else {
        return false;
    };
    unsafe {
        bytes_out.write(decoded.bytes);
        capacity_out.write(decoded.capacity);
        posted_out.write(decoded.posted);
    }
    true
}

/// # Safety
/// `identity` must point to a valid aligned `AdapterIdentity` snapshot when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlv_native_identity_matches(
    identity: *const AdapterIdentity,
    luid_low: u32,
    luid_high: i32,
) -> i32 {
    if identity.is_null() {
        return 0;
    }
    let identity = unsafe { identity.read() };
    i32::from(identity.matches_native_luid(luid_low, luid_high))
}

/// # Safety
/// `probe` must point to a live, 8-byte aligned `LossProbe` (`struct qlv_loss_probe`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlv_loss_probe_due(probe: *const LossProbe, now: i64) -> bool {
    let Some(probe) = (unsafe { probe.as_ref() }) else {
        return false;
    };
    probe.due(now)
}

/// # Safety
/// `probe` must point to a live, 8-byte aligned `LossProbe` (`struct qlv_loss_probe`).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlv_loss_probe_record(probe: *const LossProbe, answer: i32) -> bool {
    let Some(probe) = (unsafe { probe.as_ref() }) else {
        return false;
    };
    probe.record(answer)
}

/// # Safety
/// When `input` is non-null and `input_bytes > 0`, `input` must be readable for `input_bytes`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlga_classify_private_query(
    input: *const u8,
    input_bytes: usize,
    output_bytes: usize,
) -> i32 {
    let slice = if input.is_null() || input_bytes == 0 {
        None
    } else {
        Some(unsafe { core::slice::from_raw_parts(input, input_bytes) })
    };
    match adapter::classify_private_query(slice, input_bytes, output_bytes) {
        Ok(PrivateQuery::AdapterInfo) => adapter::PRIVATE_QUERY_KIND_INFO,
        Ok(PrivateQuery::Identity) => adapter::PRIVATE_QUERY_KIND_IDENTITY,
        Ok(PrivateQuery::BlobBudget) => adapter::PRIVATE_QUERY_KIND_BLOB_BUDGET,
        Ok(PrivateQuery::StartupDiagnostics) => adapter::PRIVATE_QUERY_KIND_DIAGNOSTICS,
        Err(PrivateQueryError::InvalidParameter) => adapter::PRIVATE_QUERY_INVALID_PARAMETER,
        Err(PrivateQueryError::NotSupported) => adapter::PRIVATE_QUERY_NOT_SUPPORTED,
    }
}

/// # Safety
/// `output` must be writable for `sizeof(QLGA_ADAPTER_INFO)` (may be unaligned caller buffer).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlga_write_adapter_info(output: *mut AdapterInfo) -> u32 {
    if output.is_null() {
        return 0;
    }
    unsafe { output.write_unaligned(AdapterInfo::new()) };
    1
}

/// # Safety
/// `output` must be writable for `sizeof(QLGA_ADAPTER_IDENTITY)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlga_write_adapter_identity(
    luid_low: u32,
    luid_high: i32,
    output: *mut AdapterIdentity,
) -> u32 {
    if output.is_null() {
        return 0;
    }
    let Some(identity) = AdapterIdentity::from_luid(luid_low, luid_high) else {
        return 0;
    };
    unsafe { output.write_unaligned(identity) };
    1
}

/// # Safety
/// `budget` must point to a writable `BlobBudget`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlga_stamp_blob_budget(budget: *mut BlobBudget) {
    if let Some(budget) = unsafe { budget.as_mut() } {
        budget.stamp();
    }
}

/// # Safety
/// `output` must point to a writable `StartupDiagnostics`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlga_write_startup_diagnostics(
    start_stage: u32,
    start_status: i32,
    cleanup_status: i32,
    interrupt_count: u32,
    dpc_count: u32,
    pnp_flags: u32,
    interrupts_ready: u32,
    output: *mut StartupDiagnostics,
) {
    if !output.is_null() {
        let diag = StartupDiagnostics::snapshot(
            start_stage,
            start_status,
            cleanup_status,
            interrupt_count,
            dpc_count,
            pnp_flags,
            interrupts_ready != 0,
        );
        unsafe { output.write_unaligned(diag) };
    }
}

/// # Safety
/// `output` must point to a writable `AllocationDesc`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn qlg_build_standard_allocation(
    kind: u32,
    width: u32,
    height: u32,
    primary_format: u32,
    refresh_numerator: u32,
    refresh_denominator: u32,
    output: *mut AllocationDesc,
) -> u32 {
    if output.is_null() {
        return 0;
    }
    let Some(desc) = AllocationDesc::standard(
        kind,
        width,
        height,
        primary_format,
        refresh_numerator,
        refresh_denominator,
    ) else {
        return 0;
    };
    unsafe { output.write(desc) };
    1
}

// ---- QEMU `lightning-pci` `#![no_std]` device policy FFI ----

/// # Safety
/// `policy` must point to writable storage for `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_init(policy: *mut DevicePolicy) {
    if !policy.is_null() {
        unsafe { policy.write(DevicePolicy::new()) };
    }
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_eval_irq(
    policy: *mut DevicePolicy,
    msix_enabled: bool,
    retrigger: bool,
) -> IrqAction {
    let Some(policy) = (unsafe { policy.as_mut() }) else {
        return IrqAction::default();
    };
    policy.irq.evaluate(msix_enabled, retrigger)
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_post_active(policy: *const DevicePolicy) -> bool {
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return false;
    };
    policy.post.is_active()
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_post_blocks_native(policy: *const DevicePolicy) -> bool {
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return false;
    };
    policy.post.blocks_native()
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_post_new_frame(
    policy: *mut DevicePolicy,
    owner: u32,
    width: u32,
    height: u32,
) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.post.on_new_frame(owner, width, height);
    }
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_post_capture_begin(
    policy: *mut DevicePolicy,
    display_pending: bool,
    gpu_copy_busy: bool,
) -> PostCapturePlan {
    let Some(policy) = (unsafe { policy.as_mut() }) else {
        return PostCapturePlan::default();
    };
    policy.post.on_capture_begin(display_pending, gpu_copy_busy)
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_post_capture_complete(
    policy: *mut DevicePolicy,
    width: u32,
    height: u32,
) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.post.on_capture_complete(width, height);
    }
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_post_disable(policy: *mut DevicePolicy) -> bool {
    let Some(policy) = (unsafe { policy.as_mut() }) else {
        return false;
    };
    policy.post.on_disable()
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_plan_register(
    policy: *const DevicePolicy,
    context: u64,
    resource: u64,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    format: u32,
    file_size: u64,
) -> GpuRegisterPlan {
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return GpuRegisterPlan::default();
    };
    policy
        .gpu
        .plan_register(context, resource, width, height, stride, offset, format, file_size)
}

/// # Safety
/// `policy` must point to a valid `DevicePolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_commit_register(
    policy: *mut DevicePolicy,
    slot_index: u32,
    context: u64,
    resource: u64,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    fourcc: u32,
) -> bool {
    let Some(policy) = (unsafe { policy.as_mut() }) else {
        return false;
    };
    policy
        .gpu
        .commit_register(slot_index as usize, context, resource, width, height, stride, offset, fourcc)
}

/// # Safety
/// `policy` must be valid; when `out_cap > 0`, `out_slots` must be writable for `out_cap` `u32`s.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_revoke(
    policy: *mut DevicePolicy,
    context: u64,
    resource: u64,
    out_slots: *mut u32,
    out_cap: usize,
) -> usize {
    let Some(policy) = (unsafe { policy.as_mut() }) else {
        return 0;
    };
    let slice = if out_slots.is_null() || out_cap == 0 {
        &mut []
    } else {
        unsafe { core::slice::from_raw_parts_mut(out_slots, out_cap) }
    };
    policy.gpu.revoke(context, resource, slice)
}

/// # Safety
/// `policy` must be valid; `slot_out` and `err_out` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_lookup_present(
    policy: *const DevicePolicy,
    resource: u64,
    expected_width: u32,
    expected_height: u32,
    slot_out: *mut u32,
    err_out: *mut u32,
) -> bool {
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        if !err_out.is_null() {
            unsafe { err_out.write(GPU_ERR_NO_IMAGE) };
        }
        return false;
    };
    match policy.gpu.lookup_present(resource, expected_width, expected_height) {
        Ok(idx) => {
            if !slot_out.is_null() {
                unsafe { slot_out.write(idx as u32) };
            }
            if !err_out.is_null() {
                unsafe { err_out.write(crate::device_policy::GPU_ERR_OK) };
            }
            true
        }
        Err(code) => {
            if !err_out.is_null() {
                unsafe { err_out.write(code) };
            }
            false
        }
    }
}

/// # Safety
/// `policy` must be valid; `slot_out` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_lookup_gdi(
    policy: *const DevicePolicy,
    context: u64,
    resource: u64,
    width: u32,
    height: u32,
    stride: u32,
    offset: u32,
    slot_out: *mut u32,
) -> bool {
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return false;
    };
    match policy
        .gpu
        .lookup_external_gdi(context, resource, width, height, stride, offset)
    {
        Some(idx) => {
            if !slot_out.is_null() {
                unsafe { slot_out.write(idx as u32) };
            }
            true
        }
        None => false,
    }
}

/// # Safety
/// `policy` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_record_completion(
    policy: *mut DevicePolicy,
    elapsed_ns: u64,
    active: bool,
) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.gpu.record_completion(elapsed_ns, active);
    }
}

/// # Safety
/// `policy` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_gpu_record_invalid(policy: *mut DevicePolicy, error_code: u32) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.gpu.record_invalid(error_code);
    }
}

/// # Safety
/// `policy` must be valid; `out_val` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_read_scanout(
    policy: *const DevicePolicy,
    addr: u32,
    post_capture_supported: bool,
    gpu_scanout_enabled: bool,
    out_val: *mut u32,
) -> bool {
    let Some(policy) = (unsafe { policy.as_ref() }) else {
        return false;
    };
    let Some(val) = policy.read_scanout_reg(addr, post_capture_supported, gpu_scanout_enabled) else {
        return false;
    };
    if !out_val.is_null() {
        unsafe { out_val.write(val) };
    }
    true
}

/// # Safety
/// `policy` must be valid; `out_actions` must be writable when non-null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_write_scanout(
    policy: *mut DevicePolicy,
    addr: u32,
    val: u32,
    post_capture_supported: bool,
    out_actions: *mut u32,
) -> bool {
    let Some(policy) = (unsafe { policy.as_mut() }) else {
        return false;
    };
    let (handled, actions) = policy.write_scanout_reg(addr, val, post_capture_supported);
    if !out_actions.is_null() {
        unsafe { out_actions.write(actions) };
    }
    handled
}

/// # Safety
/// `policy` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_reset(policy: *mut DevicePolicy) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.reset_non_wakeup();
    }
}

/// # Safety
/// `policy` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_cursor_presented(
    policy: *mut DevicePolicy,
    x: i32,
    y: i32,
    enabled: bool,
) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.cursor.on_presented(x, y, enabled);
    }
}

/// # Safety
/// `policy` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_cursor_detached(policy: *mut DevicePolicy) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.cursor.on_detached();
    }
}

/// # Safety
/// `policy` must be valid.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ql_device_cursor_sync_diag(
    policy: *mut DevicePolicy,
    defines: u64,
    rejects: u64,
    moves: u64,
) {
    if let Some(policy) = unsafe { policy.as_mut() } {
        policy.cursor.sync_diagnostics(defines, rejects, moves);
    }
}
