//! Module: lightning.graphics_driver.emit_headers
//! Purpose: Single declarative Rust header emitter for the WDDM miniport and callbacks.
//! Created: 2026-12-24
//! Architecture: Replaces `generate_adapter_header.rs`, `generate_header.rs`,
//! `memory_header.rs`, and `engine_header.rs` using `lightning_contracts::header_emit`.

use lightning_graphics_driver::{contract, engine, memory, miniport_policy, state};

use lightning_contracts::header_emit::{self, HeaderWriter};
use std::{env, fs, io, path::Path};

fn emit_adapter() -> String {
    let mut text = String::new();
    header_emit::emit_graphics_adapter_h(&mut text).unwrap();
    text
}

fn emit_transport() -> String {
    let mut text = String::new();
    header_emit::emit_transport_h(&mut text).unwrap();
    text
}

fn emit_policy() -> String {
    let mut w = HeaderWriter::new(String::new());
    w.pragma_once("Generated from lightning/graphics-driver/state.rs.")
        .unwrap();
    w.include("<stddef.h>").unwrap();
    w.include("<stdint.h>").unwrap();
    w.defines_u32(
        "QLG_KIND_",
        &[
            ("ADAPTER", state::ADAPTER),
            ("PROCESS", state::PROCESS),
            ("DEVICE", state::DEVICE),
            ("CONTEXT", state::CONTEXT),
            ("ALLOCATION", state::ALLOCATION),
            ("OPEN", state::OPEN),
            ("RESOURCE", state::RESOURCE),
        ],
    )
    .unwrap();
    w.defines_u32(
        "QLG_",
        &[
            ("ENGINE_ORDINAL", contract::ENGINE_ORDINAL),
            ("ENGINE_AFFINITY", contract::ENGINE_AFFINITY),
            ("NODE_ORDINAL", contract::NODE_ORDINAL),
        ],
    )
    .unwrap();
    w.define_u64("QLG_", "PAGE_BYTES", state::PAGE_BYTES)
        .unwrap();
    w.define_u64(
        "QLG_",
        "MAX_ALLOCATION_BYTES",
        state::MAX_ALLOCATION_BYTES,
    )
    .unwrap();
    w.define_u64("QLG_", "BUDGET_BYTES", state::BUDGET_BYTES)
        .unwrap();
    w.defines_u32(
        "QLG_",
        &[
            ("COLOR_BYTES", contract::COLOR_BYTES),
            ("PRIVATE_MAGIC", contract::PRIVATE_MAGIC),
            ("PRIVATE_VERSION", contract::PRIVATE_VERSION),
            ("NATIVE_IMAGE_SHARE_MAGIC", contract::NATIVE_IMAGE_SHARE_MAGIC),
            (
                "NATIVE_IMAGE_SHARE_VERSION",
                contract::NATIVE_IMAGE_SHARE_VERSION,
            ),
        ],
    )
    .unwrap();
    w.struct_scalars(
        "QLG_NATIVE_IMAGE_SHARE",
        core::mem::size_of::<contract::NativeImageShare>(),
        "Rust/C native image share",
        |f| contract::visit_native_image_share(f),
    )
    .unwrap();
    w.defines_u32(
        "QLG_",
        &[
            (
                "NATIVE_BUFFER_SHARE_MAGIC",
                contract::NATIVE_BUFFER_SHARE_MAGIC,
            ),
            (
                "NATIVE_BUFFER_SHARE_VERSION",
                contract::NATIVE_BUFFER_SHARE_VERSION,
            ),
            (
                "NATIVE_BUFFER_SHARE_REUSABLE_VERSION",
                contract::NATIVE_BUFFER_SHARE_REUSABLE_VERSION,
            ),
            (
                "NATIVE_BUFFER_MEMORY_REUSABLE",
                contract::NATIVE_BUFFER_MEMORY_REUSABLE,
            ),
        ],
    )
    .unwrap();
    w.struct_scalars(
        "QLG_NATIVE_BUFFER_SHARE",
        core::mem::size_of::<contract::NativeBufferShare>(),
        "Rust/C native sharing",
        |f| contract::visit_native_buffer_share(f),
    )
    .unwrap();
    w.defines_u32(
        "QLG_",
        &[
            ("MAX_PENDING_JOBS", contract::MAX_PENDING_JOBS as u32),
            ("RESOURCE_SHARED_PRIMARY", contract::RESOURCE_SHARED_PRIMARY),
            ("FORMAT_RGBA8", contract::FORMAT_RGBA8),
            ("FORMAT_BGRA8", contract::FORMAT_BGRA8),
            ("RESOURCE_RGBA8", contract::RESOURCE_RGBA8),
            ("RESOURCE_BUFFER", contract::RESOURCE_BUFFER),
        ],
    )
    .unwrap();
    w.raw(
        "\ntypedef struct QLG_ALLOCATION_DESC { uint32_t magic; uint32_t version; uint64_t bytes; uint32_t width, height, kind, shared_id; uint64_t logical_bytes; uint32_t pitch, format, image_format, levels, layers, primary_format, refresh_numerator, refresh_denominator, reserved; } QLG_ALLOCATION_DESC;\n\
         typedef struct QLG_NATIVE_IMAGE_ALLOCATION_DESC { QLG_ALLOCATION_DESC allocation; QLG_NATIVE_IMAGE_SHARE native; } QLG_NATIVE_IMAGE_ALLOCATION_DESC;\n\
         uint32_t qlg_validate_native_image_allocation(const QLG_NATIVE_IMAGE_ALLOCATION_DESC *desc);\n\
         typedef struct QLG_NATIVE_PRIMARY_LAYOUT { uint32_t width,height,pitch,format,offset,shared_id; } QLG_NATIVE_PRIMARY_LAYOUT;\n\
         uint32_t qlg_native_image_primary_layout(const QLG_NATIVE_IMAGE_ALLOCATION_DESC*,QLG_NATIVE_PRIMARY_LAYOUT*);\n\
         uint32_t qlg_native_image_allocation_matches(const QLG_NATIVE_IMAGE_ALLOCATION_DESC *expected,const QLG_NATIVE_IMAGE_ALLOCATION_DESC *opened);\n\
         typedef struct QLG_NATIVE_BUFFER_ALLOCATION_DESC { QLG_ALLOCATION_DESC allocation; QLG_NATIVE_BUFFER_SHARE native; } QLG_NATIVE_BUFFER_ALLOCATION_DESC;\n\
         uint32_t qlg_validate_native_buffer_allocation(const QLG_NATIVE_BUFFER_ALLOCATION_DESC *desc);\n\
         uint32_t qlg_native_buffer_allocation_matches(const QLG_NATIVE_BUFFER_ALLOCATION_DESC *expected,const QLG_NATIVE_BUFFER_ALLOCATION_DESC *opened);\n\
         int32_t qlg_unmap_acquire(void *adapter, void *allocation);\n\
         int32_t qlg_private_device_init(void *adapter, void *process, void *device);\n\
         int32_t qlg_private_device_drop(void *adapter, void *process, void *device);\n\
         int32_t qlg_device_can_drop(const void *process, const void *device);\n\
         uint32_t qlg_validate_allocation(const QLG_ALLOCATION_DESC *desc);\n\
         uint32_t qlg_build_standard_allocation(uint32_t kind, uint32_t width, uint32_t height, uint32_t primary_format, uint32_t refresh_numerator, uint32_t refresh_denominator, QLG_ALLOCATION_DESC *output);\n\
         uint32_t qlg_cursor_straight(uint32_t pixel);\n\
         uint32_t qlg_edid_copy(uint32_t offset, uint8_t *buffer, uint32_t length);\n\
         size_t qlg_state_size(uint32_t kind);\n\
         void qlg_adapter_init(void *adapter);\n\
         int32_t qlg_process_init(void *adapter, void *process);\n\
         int32_t qlg_process_drop(void *adapter, const void *process);\n\
         int32_t qlg_device_init(void *adapter, void *process, void *device);\n\
         int32_t qlg_device_drop(void *process, const void *device);\n\
         int32_t qlg_context_init(const void *adapter, void *device, void *context);\n\
         int32_t qlg_context_drop(void *device, const void *context);\n\
         int32_t qlg_allocation_init(void *adapter, void *allocation, uint64_t bytes);\n\
         int32_t qlg_paging_acquire(void *adapter, void *allocation);\n\
         int32_t qlg_paging_admission(const void *adapter, const void *allocation);\n\
         int32_t qlg_signal_admission(const void *adapter);\n\
         int32_t qlg_paging_release(void *adapter, void *allocation);\n\
         int32_t qlg_allocation_drop(void *adapter, const void *allocation);\n\
         int32_t qlg_open_init(void *device, void *allocation, void *opened, uint32_t readonly);\n\
         int32_t qlg_open_drop(void *device, void *allocation, const void *opened);\n\
         int32_t qlg_reset_begin(void *adapter);\n\
         int32_t qlg_reset_quiesced(void *adapter);\n\
         int32_t qlg_restart_ready(const void *adapter);\n\
         int32_t qlg_restart(void *adapter);\n\
         uint32_t qlg_adapter_empty(const void *adapter);\n\
         int32_t qlg_resource_init(void *adapter, void *resource);\n\
         int32_t qlg_resource_attach(void *resource, void *allocation);\n\
         int32_t qlg_resource_can_drop(const void *adapter, const void *resource, uint32_t releasing);\n\
         int32_t qlg_resource_drop(void *adapter, const void *resource);\n\
         int32_t qlg_allocation_can_drop(const void *adapter, const void *allocation);\n",
    )
    .unwrap();
    w.assert_size(
        "QLG_NATIVE_PRIMARY_LAYOUT",
        core::mem::size_of::<contract::NativePrimaryLayout>(),
        "Rust/C native primary layout size",
    )
    .unwrap();
    w.assert_size(
        "QLG_NATIVE_IMAGE_ALLOCATION_DESC",
        core::mem::size_of::<contract::NativeImageAllocationDesc>(),
        "Rust/C native image allocation size",
    )
    .unwrap();
    w.assert_offset(
        "QLG_NATIVE_IMAGE_ALLOCATION_DESC",
        "native",
        core::mem::offset_of!(contract::NativeImageAllocationDesc, native),
        "Rust/C native image suffix",
    )
    .unwrap();
    w.assert_size(
        "QLG_NATIVE_BUFFER_ALLOCATION_DESC",
        core::mem::size_of::<contract::NativeBufferAllocationDesc>(),
        "Rust/C native allocation size",
    )
    .unwrap();
    w.assert_offset(
        "QLG_NATIVE_BUFFER_ALLOCATION_DESC",
        "native",
        core::mem::offset_of!(contract::NativeBufferAllocationDesc, native),
        "Rust/C native allocation suffix",
    )
    .unwrap();
    w.struct_typed(
        "QLG_DRIVER_CAPS_SPEC",
        core::mem::size_of::<miniport_policy::DriverCapsSpec>(),
        "Rust/C driver caps spec",
        |_, kind| match kind {
            "i64" => ("int64_t", ""),
            "u64" => ("uint64_t", ""),
            _ => ("uint32_t", ""),
        },
        |f| miniport_policy::visit_driver_caps_spec(f),
    )
    .unwrap();
    w.struct_scalars(
        "QLG_SEGMENT_PAGING_SPEC",
        core::mem::size_of::<miniport_policy::SegmentPagingSpec>(),
        "Rust/C segment paging spec",
        |f| miniport_policy::visit_segment_paging_spec(f),
    )
    .unwrap();
    w.raw(
        "uint32_t qlg_build_driver_caps_spec(uint32_t is_wddm2, QLG_DRIVER_CAPS_SPEC *output);\n\
         uint32_t qlg_build_segment_paging_spec(uint32_t is_wddm2, QLG_SEGMENT_PAGING_SPEC *output);\n\
         int32_t qlg_check_query_buffer(uint32_t input_bytes, uint32_t require_zero_input, uint32_t output_bytes, uint32_t required_output);\n\
         uint32_t qlg_describe_allocation_format(uint32_t primary_format, uint32_t resource_kind, uint32_t format);\n\
         int32_t qlg_describe_last_tag(uint32_t width, uint32_t height);\n\
         uint32_t qlg_describe_refresh_denominator(uint32_t denominator);\n\
         int32_t qlg_node_metadata_fill_name(uint32_t ordinal, uint16_t *out_utf16, uint32_t capacity_u16);\n\
         int32_t qlg_format_history_buffer(const uint8_t *source, uint32_t source_bytes, uint8_t *destination, uint32_t destination_bytes, uint32_t offset, uint32_t *written, uint32_t *precision, uint32_t *next);\n",
    )
    .unwrap();
    w.into_inner()
}

fn emit_memory() -> String {
    let mut w = HeaderWriter::new(String::new());
    w.pragma_once("Generated from lightning/graphics-driver/memory.rs.")
        .unwrap();
    w.include("<stdint.h>").unwrap();
    w.include("<stddef.h>").unwrap();
    memory::layout::visit(|name, value| w.define_u64("QLM_", name, value).unwrap());
    w.defines_u32(
        "QLM_",
        &[
            ("FILL", memory::FILL),
            ("TRANSFER", memory::TRANSFER),
            ("DISCARD", memory::DISCARD),
            ("PARTIAL_FILL", memory::PARTIAL_FILL),
            ("RANGE_COPY", memory::RANGE_COPY),
            ("RANGE_FILL", memory::RANGE_FILL),
            ("TABLE_UPLOAD", memory::TABLE_UPLOAD),
            ("TABLE_COPY", memory::TABLE_COPY),
            ("FENCE_WRITE", memory::FENCE_WRITE),
            ("PROJECT_COMMITTED", memory::PROJECT_COMMITTED),
            ("PROJECT_PATTERN", memory::PROJECT_PATTERN),
            ("PROJECT_SNAPSHOT", memory::PROJECT_SNAPSHOT),
            ("PROJECT_LOCAL", memory::PROJECT_LOCAL),
            ("PROJECT_BARRIER", memory::PROJECT_BARRIER),
            ("BEGIN", memory::BEGIN),
            ("END", memory::END),
            ("PREPARED", memory::PREPARED),
            ("EXECUTING", memory::EXECUTING),
            ("FINISHED", memory::FINISHED),
            ("MAX_JOBS", contract::MAX_PENDING_JOBS as u32),
            ("MAX_PAGING_CAPACITY", contract::MAX_PAGING_CAPACITY as u32),
            ("MAX_LOCAL_GROUP_RUNS", memory::MAX_LOCAL_GROUP_RUNS as u32),
        ],
    )
    .unwrap();
    w.define_u64("QLM_", "NO_LOCATION", memory::NO_LOCATION)
        .unwrap();
    w.define_u64(
        "QLM_",
        "MAX_ALLOCATION_BYTES",
        contract::MAX_ALLOCATION_BYTES,
    )
    .unwrap();
    w.raw(
        "\ntypedef struct QLM_REQUEST { uint32_t operation, source_segment, destination_segment, flags; uint64_t source, destination, offset, bytes; uint32_t pattern, reserved; } QLM_REQUEST;\n\
         typedef struct QLM_DEPENDENCIES { uint64_t epoch; uint32_t count, reserved; uint64_t tickets[QLM_MAX_PAGING_CAPACITY]; uint64_t *tail; uint32_t tail_slots, tail_reserved; } QLM_DEPENDENCIES;\n\
         typedef struct QLM_PROJECTION { uint32_t kind, reserved; uint64_t offset, value; } QLM_PROJECTION;\n\
         typedef struct QLM_PLAN { QLM_REQUEST request; uint64_t identity, epoch, ticket; uint32_t phase; } QLM_PLAN;\n\
         typedef struct QLM_LOCAL_SPAN { uint64_t start, end; } QLM_LOCAL_SPAN;\n\
         typedef struct QLM_LOCAL_INDEX { const QLM_LOCAL_SPAN *source, *destination; size_t source_count, destination_count; uint64_t group; } QLM_LOCAL_INDEX;\n\
         typedef struct QLM_PFN_INDEX_ENTRY { uint64_t frame, ordinal; } QLM_PFN_INDEX_ENTRY;\n\
         /* The owner sorts private metadata at PASSIVE_LEVEL and holds it live during lookup. */\n\
         void qlm_pfn_index_sort(QLM_PFN_INDEX_ENTRY *entries, size_t count);\n\
         uint64_t qlm_pfn_index_last(const QLM_PFN_INDEX_ENTRY *entries, size_t count, uint64_t start, uint64_t bytes, uint64_t physical);\n\
         /* Opaque storage is non-null, uint64_t-aligned and at least the reported size.\n\
          * All objects/requests/plans are disjoint; arena starts zeroed. Calls and queries\n\
          * use one adapter lock. Live allocation IDs are unique until drop/reference drain.\n\
          * Fresh plans cannot alias or overwrite a live job. See memory.rs safety contract. */\n\
         size_t qlm_arena_size(void);\n\
         size_t qlm_allocation_size(void);\n\
         void qlm_arena_init(void *arena);\n\
         size_t qlm_paging_storage_size(uint32_t capacity);\n\
         int32_t qlm_set_paging_capacity(void *arena, uint32_t capacity, uint64_t *storage);\n\
         uint32_t qlg_paging_available(const void *adapter);\n\
         int32_t qlg_set_paging_capacity(void *adapter, uint32_t capacity);\n\
         int32_t qlm_allocation_init(void *allocation, uint64_t identity, uint64_t bytes);\n\
         int32_t qlm_dependency_acquire(void *arena, uint64_t epoch, uint64_t ticket);\n\
         int32_t qlm_dependency_status(const void *arena, uint64_t epoch, uint64_t ticket);\n\
         int32_t qlm_dependencies_validate(const void *arena, const QLM_DEPENDENCIES *dependencies);\n\
         int32_t qlm_dependencies_ready(const void *arena, const QLM_DEPENDENCIES *dependencies);\n\
         int32_t qlm_dependencies_release(void *arena, QLM_DEPENDENCIES *dependencies);\n\
         int32_t qlm_dependencies_truncate(void *arena, QLM_DEPENDENCIES *dependencies, uint32_t keep_count);\n\
         int32_t qlm_immediate_update_ready(const void *arena);\n\
         int32_t qlm_validate_disjoint_copy_runs(const QLM_REQUEST *runs, size_t count, uint64_t *scratch);\n\
         int32_t qlm_index_local_runs(const QLM_REQUEST *runs, size_t count, uint64_t group, QLM_LOCAL_SPAN *spans, QLM_LOCAL_INDEX *index);\n\
         int32_t qlm_range_prepare_sparse_local(void *arena, const QLM_REQUEST *runs, size_t count, const QLM_LOCAL_INDEX *index, QLM_DEPENDENCIES *dependencies, QLM_PLAN *plan);\n\
         uint32_t qlm_sparse_local_writes(const QLM_LOCAL_INDEX *index, uint64_t address, uint64_t bytes);\n\
         int32_t qlm_range_prepare(void *arena, const QLM_REQUEST *request, QLM_PLAN *plan);\n\
         int32_t qlm_range_prepare_ordered(void *arena, const QLM_REQUEST *request, QLM_DEPENDENCIES *dependencies, QLM_PLAN *plan);\n\
         int32_t qlm_range_prepare_snapshot(void *arena, const QLM_REQUEST *request, QLM_DEPENDENCIES *dependencies, QLM_PLAN *plan);\n\
         int32_t qlm_range_prepare_sequenced(void *arena, const QLM_REQUEST *request, QLM_DEPENDENCIES *dependencies, QLM_PLAN *plan);\n\
         int32_t qlm_range_start(const void *arena, QLM_PLAN *plan);\n\
         int32_t qlm_range_finish(void *arena, QLM_PLAN *plan);\n\
         int32_t qlm_project_entry(const void *arena, const QLM_PLAN *plan, uint64_t address, QLM_PROJECTION *projection);\n\
         int32_t qlm_project_system_entry(const void *arena, const QLM_PLAN *plan, uint64_t offset, QLM_PROJECTION *projection);\n\
         int32_t qlm_range_retire(void *arena, QLM_PLAN *plan, uint32_t completed, uint32_t quiesced);\n\
         int32_t qlg_implicit_paging_acquire(void *adapter);\n\
         int32_t qlg_implicit_paging_release(void *adapter);\n\
         int32_t qlm_prepare_adopting_source(void *arena, void *allocation, const QLM_REQUEST *request, QLM_PLAN *plan);\n\
         int32_t qlm_prepare_ordered_allocation(void *arena, void *allocation, const QLM_REQUEST *request, QLM_DEPENDENCIES *dependencies, QLM_PLAN *plan);\n\
         int32_t qlm_retire_ordered_allocation(void *arena, const QLM_PLAN *plan, uint32_t completed);\n\
         int32_t qlm_prepare(void *arena, void *allocation, const QLM_REQUEST *request, QLM_PLAN *plan);\n\
         int32_t qlm_start(const void *arena, const void *allocation, QLM_PLAN *plan);\n\
         int32_t qlm_finish(void *arena, void *allocation, QLM_PLAN *plan);\n\
         int32_t qlm_abort(void *arena, void *allocation, QLM_PLAN *plan, uint32_t quiesced);\n\
         int32_t qlm_can_drop(const void *allocation);\n\
         /* WDDM 2.0: record (or, with UINT64_MAX, forget) a placement VidMm made without paging;\n\
          * without replace, only for an allocation with no known placement. */\n\
         int32_t qlm_adopt(void *arena, void *allocation, uint64_t location, uint32_t replace);\n\
         int32_t qlm_aperture_bind(void *arena, void *allocation, uint64_t offset, uint64_t bytes);\n\
         int32_t qlm_aperture_unbind(void *arena, void *allocation, uint64_t offset, uint64_t bytes);\n\
         int32_t qlm_allocation_drop(void *arena, void *allocation);\n\
         int32_t qlm_abandon_transfer(void *arena, void *allocation, uint32_t quiesced);\n\
         int32_t qlm_reset_epoch(void *arena, uint32_t quiesced);\n",
    )
    .unwrap();
    w.into_inner()
}

fn emit_engine() -> String {
    let mut w = HeaderWriter::new(String::new());
    w.pragma_once("Generated from engine.rs.").unwrap();
    w.include("<stdint.h>").unwrap();
    w.include("<stddef.h>").unwrap();
    w.defines_u32(
        "QLE_",
        &[
            ("PAGING", engine::PAGING),
            ("CONTEXT_SWITCH", engine::CONTEXT_SWITCH),
            ("QUEUED", engine::QUEUED),
            ("COPIED", engine::COPIED),
        ],
    )
    .unwrap();
    w.defines_i32("QLE_", &[("PREEMPT_READY", engine::PREEMPT_READY)])
        .unwrap();
    w.raw(
        "typedef struct QLE_TASK { uint64_t identity, key; uint32_t kind, fence, phase; } QLE_TASK;\n\n\
         size_t qle_size(void);\n\
         void qle_init(void *engine);\n\
         void qle_expand_paging_queue(void *engine);\n\
         size_t qle_paging_storage_size(uint32_t capacity);\n\
         void qle_set_paging_storage(void *engine, uint32_t capacity, void *storage);\n\
         int32_t qle_check(const void *engine, uint32_t fence);\n\
         int32_t qle_submit(void *engine,uint32_t kind,uint64_t key,uint32_t fence);\n\
         int32_t qle_take(void *engine,QLE_TASK *task);\n\
         int32_t qle_executed(void *engine,uint64_t identity);\n\
         int32_t qle_reported(void *engine,uint64_t identity,int32_t status,uint32_t delivered);\n\
         int32_t qle_failed(void *engine,uint64_t identity);\n\
         int32_t qle_finish(void *engine,uint64_t identity);\n\
         void qle_close(void *engine);\n\
         int32_t qle_pending(const void *engine,QLE_TASK *task);\n\
         int32_t qle_cancel(void *engine,uint64_t identity);\n\
         int32_t qle_stopped(void *engine);\n\
         int32_t qle_restart_ready(const void *engine);\n\
         int32_t qle_restart(void *engine);\n\
         uint32_t qle_current(const void *engine);\n\
         int32_t qle_engine_recover(void *engine);\n\
         int32_t qle_preempt_begin(void *engine,uint32_t fence);\n\
         int32_t qle_preempt_remove(void *engine,uint64_t identity);\n\
         int32_t qle_requeue_tail(const void *engine,QLE_TASK *task);\n\
         int32_t qle_preempt_finish(void *engine,uint32_t *fence,uint32_t *completed);\n",
    )
    .unwrap();
    w.into_inner()
}

fn write_if_changed(path: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(path).ok().as_deref() != Some(text) {
        fs::write(path, text)?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let mut args = env::args().skip(1);
    let target = args
        .next()
        .ok_or_else(|| io::Error::other("usage: emit-headers <adapter|transport|policy|memory|engine|all> [out]"))?;
    let output = args.next();
    let emit_one = |name: &str| -> io::Result<String> {
        match name {
            "adapter" | "graphics_adapter" => Ok(emit_adapter()),
            "transport" => Ok(emit_transport()),
            "policy" => Ok(emit_policy()),
            "memory" | "memory_policy" => Ok(emit_memory()),
            "engine" | "engine_policy" => Ok(emit_engine()),
            _ => Err(io::Error::other(format!("Unknown header target: {name}"))),
        }
    };
    if target == "all" {
        let dir = output.ok_or_else(|| io::Error::other("all requires output directory"))?;
        let dir = Path::new(&dir);
        for (kind, file) in [
            ("adapter", "graphics_adapter.h"),
            ("transport", "transport.h"),
            ("policy", "policy.h"),
            ("memory", "memory_policy.h"),
            ("engine", "engine_policy.h"),
        ] {
            write_if_changed(&dir.join(file), &emit_one(kind)?)?;
        }
        return Ok(());
    }
    let text = emit_one(&target)?;
    match output {
        Some(path) => write_if_changed(Path::new(&path), &text),
        None => {
            print!("{text}");
            Ok(())
        }
    }
}
