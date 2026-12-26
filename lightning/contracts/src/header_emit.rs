//! Module: lightning.contracts.header_emit
//! Purpose: Single declarative Rust C-header emitter shared across QEMU, WDDM KMD,
//! Mesa Venus ICD, and Direct3D 12 UMD builds.
//! Created: 2026-12-24
//! Architecture: `#![no_std]`-compatible (`core::fmt::Write`) so every subsystem emits
//! uniform include guards, typed `#define` blocks, and `_Static_assert` ABI proofs
//! without maintaining ad-hoc header generator scripts.

use crate::{adapter, memory, scanout, transport};
use core::fmt::{self, Write};

pub struct HeaderWriter<W: Write> {
    out: W,
    guard: Option<&'static str>,
}

impl<W: Write> HeaderWriter<W> {
    pub fn new(out: W) -> Self {
        Self { out, guard: None }
    }

    pub fn into_inner(self) -> W {
        self.out
    }

    pub fn pragma_once(&mut self, banner: &str) -> fmt::Result {
        writeln!(self.out, "/* {banner} */")?;
        writeln!(self.out, "#pragma once")
    }

    pub fn guard(&mut self, guard: &'static str, banner: &str) -> fmt::Result {
        self.guard = Some(guard);
        writeln!(self.out, "/* {banner} */")?;
        writeln!(self.out, "#ifndef {guard}")?;
        writeln!(self.out, "#define {guard}")
    }

    pub fn end_guard(&mut self) -> fmt::Result {
        if self.guard.take().is_some() {
            writeln!(self.out, "#endif")?;
        }
        Ok(())
    }

    pub fn include(&mut self, header: &str) -> fmt::Result {
        writeln!(self.out, "#include {header}")
    }

    pub fn line(&mut self, text: &str) -> fmt::Result {
        writeln!(self.out, "{text}")
    }

    pub fn raw(&mut self, text: &str) -> fmt::Result {
        self.out.write_str(text)
    }

    pub fn define_u32(&mut self, prefix: &str, name: &str, value: u32) -> fmt::Result {
        writeln!(self.out, "#define {prefix}{name} {value}u")
    }

    pub fn defines_u32(&mut self, prefix: &str, items: &[(&str, u32)]) -> fmt::Result {
        for &(name, value) in items {
            self.define_u32(prefix, name, value)?;
        }
        Ok(())
    }

    pub fn defines_hex32(&mut self, prefix: &str, items: &[(&str, u32)]) -> fmt::Result {
        for &(name, value) in items {
            writeln!(self.out, "#define {prefix}{name} 0x{value:08x}u")?;
        }
        Ok(())
    }

    pub fn defines_u32_c(&mut self, prefix: &str, items: &[(&str, u32)]) -> fmt::Result {
        for &(name, value) in items {
            writeln!(self.out, "#define {prefix}{name} UINT32_C({value})")?;
        }
        Ok(())
    }

    pub fn define_u64(&mut self, prefix: &str, name: &str, value: u64) -> fmt::Result {
        writeln!(self.out, "#define {prefix}{name} {value}ull")
    }

    pub fn define_u64_c(&mut self, prefix: &str, name: &str, value: u64) -> fmt::Result {
        writeln!(self.out, "#define {prefix}{name} UINT64_C({value})")
    }

    pub fn defines_i32(&mut self, prefix: &str, items: &[(&str, i32)]) -> fmt::Result {
        for &(name, value) in items {
            writeln!(self.out, "#define {prefix}{name} ({value})")?;
        }
        Ok(())
    }

    pub fn assert_size(&mut self, ty: &str, size: usize, label: &str) -> fmt::Result {
        writeln!(self.out, "_Static_assert(sizeof({ty}) == {size}u, \"{label}\");")
    }

    pub fn assert_offset(
        &mut self,
        ty: &str,
        field: &str,
        offset: usize,
        label: &str,
    ) -> fmt::Result {
        writeln!(
            self.out,
            "_Static_assert(offsetof({ty}, {field}) == {offset}u, \"{label}\");"
        )
    }

    /// Emit a C `typedef struct` + `sizeof`/`offsetof` `_Static_assert`s from a
    /// `(field_name, rust_type_tag, byte_offset)` visitor.
    pub fn struct_typed(
        &mut self,
        name: &str,
        size: usize,
        tag: &str,
        map_field: impl Fn(&str, &str) -> (&'static str, &'static str),
        visit: impl Fn(&mut dyn FnMut(&str, &str, usize)),
    ) -> fmt::Result {
        writeln!(self.out, "typedef struct {name} {{")?;
        let mut status = Ok(());
        visit(&mut |field, kind, _| {
            if status.is_ok() {
                let (c_type, suffix) = map_field(field, kind);
                status = writeln!(self.out, "    {c_type} {field}{suffix};");
            }
        });
        status?;
        writeln!(self.out, "}} {name};")?;
        self.assert_size(name, size, tag)?;
        visit(&mut |field, _, offset| {
            if status.is_ok() {
                status = writeln!(
                    self.out,
                    "_Static_assert(offsetof({name}, {field}) == {offset}u, \"{tag} {field}\");"
                );
            }
        });
        status
    }

    /// Emit a C struct whose fields are scalar primitives (`u32`, `u64`, `i32`, `f32`, `usize`).
    pub fn struct_scalars(
        &mut self,
        name: &str,
        size: usize,
        tag: &str,
        visit: impl Fn(&mut dyn FnMut(&str, &str, usize)),
    ) -> fmt::Result {
        self.struct_typed(
            name,
            size,
            tag,
            |_, kind| {
                let c_type = match kind {
                    "u32" => "uint32_t",
                    "u64" => "uint64_t",
                    "i32" => "int32_t",
                    "f32" => "float",
                    "usize" => "uintptr_t",
                    _ => panic!("unexpected scalar type tag"),
                };
                (c_type, "")
            },
            visit,
        )
    }

    /// Emit a C struct whose fields are all `uint32_t` from a `(field_name, offset)` visitor.
    pub fn struct_u32s(
        &mut self,
        name: &str,
        size: usize,
        tag: &str,
        visit: impl Fn(&mut dyn FnMut(&str, usize)),
    ) -> fmt::Result {
        writeln!(self.out, "typedef struct {name} {{")?;
        let mut status = Ok(());
        visit(&mut |field, _| {
            if status.is_ok() {
                status = writeln!(self.out, "    uint32_t {field};");
            }
        });
        status?;
        writeln!(self.out, "}} {name};")?;
        self.assert_size(name, size, tag)?;
        visit(&mut |field, offset| {
            if status.is_ok() {
                status = writeln!(
                    self.out,
                    "_Static_assert(offsetof({name}, {field}) == {offset}u, \"{tag} {field}\");"
                );
            }
        });
        status
    }
}

/// Emit `include/hw/lightning/lightning-memory.h` for QEMU C device shims.
pub fn emit_lightning_memory_h<W: Write>(out: W) -> fmt::Result {
    let mut w = HeaderWriter::new(out);
    w.guard(
        "HW_MISC_LIGHTNING_MEMORY_H",
        "Generated from lightning_contracts::header_emit; do not edit.",
    )?;
    let mut err = Ok(());
    memory::visit(|name, value| {
        if err.is_ok() {
            err = writeln!(w.out, "#define LIGHTNING_MEMORY_{name} {value}u");
        }
    });
    err?;
    scanout::visit(|name, value| {
        if err.is_ok() {
            err = writeln!(w.out, "#define LIGHTNING_SCANOUT_{name} {value}u");
        }
    });
    err?;
    w.include("<stdbool.h>")?;
    w.include("<stddef.h>")?;
    w.include("<stdint.h>")?;
    w.raw(
        "bool lightning_scanout_valid(uint32_t width, uint32_t height, uint32_t stride, uint32_t offset, uint64_t capacity);\n\
         bool lightning_cursor_convert(uint32_t format, uint32_t width, uint32_t height, uint32_t pitch, uint32_t hot_x, uint32_t hot_y, const uint8_t *shape, size_t shape_bytes, uint32_t *pixels, size_t pixel_count);\n\
         bool lightning_venus_request_valid(const uint8_t *request, size_t request_bytes);\n\
         bool lightning_venus_reply_header_valid(const uint8_t *request_header, const uint8_t *response_header, uint32_t reply_capacity, uint32_t *payload_out);\n\
         bool lightning_venus_event_token(const uint8_t *frame, bool has_descriptor, uint32_t *token_out);\n\
         bool lightning_venus_sync_value_decode(const uint8_t *frame, bool has_descriptor, uint32_t *sync_out, uint32_t *slot_out, uint64_t *value_out);\n\
         bool lightning_venus_ring_descriptor_decode(const uint8_t *descriptor, uint32_t expected_sequence, uint32_t ring_response_capacity, uint32_t *bytes_out, uint32_t *capacity_out, bool *posted_out);\n",
    )?;
    w.end_guard()
}

/// Emit `transport.h` for QEMU Venus, WDDM kernel transport, and Mesa Venus ICD.
pub fn emit_transport_h<W: Write>(out: W) -> fmt::Result {
    assert!(transport::Header::request(transport::OPEN, 0).valid_request(0));
    assert!(transport::valid_operation(&transport::Header::request(
        transport::OPEN,
        0
    )));
    let header = transport::Header::request(transport::OPEN, 0);
    assert_eq!(
        transport::Header::from_le_bytes(&header.to_le_bytes()),
        Some(header)
    );
    let point = transport::SyncPoint::default();
    assert_eq!(
        transport::SyncPoint::from_le_bytes(&point.to_le_bytes()),
        Some(point)
    );

    let mut w = HeaderWriter::new(out);
    w.guard(
        "QLV_TRANSPORT_H",
        "Generated from lightning_contracts::header_emit; do not edit.",
    )?;
    w.include("<stdint.h>")?;
    w.include("<stddef.h>")?;
    let mut err = Ok(());
    transport::constants(|name, value| {
        if err.is_ok() {
            err = w.define_u64_c("QLV_", name, value);
        }
    });
    err?;
    w.raw(
        "typedef struct QLV_HEADER {\n\
             uint32_t magic; uint16_t version; uint16_t operation;\n\
             uint64_t context; uint64_t resource; uint64_t value;\n\
             uint64_t bytes; uint64_t offset;\n\
             int32_t status; uint32_t flags; uint32_t payload_bytes; uint32_t reserved;\n\
         } QLV_HEADER;\n\
         typedef struct QLV_SYNC_POINT { uint64_t sync; uint64_t value; } QLV_SYNC_POINT;\n\
         typedef struct QLV_CAPS {\n\
             uint32_t wire_format_version; uint32_t vk_xml_version;\n\
             uint32_t command_serialization_spec_version; uint32_t venus_protocol_spec_version;\n\
             uint32_t supports_blob_id_0; uint32_t extension_mask[QLV_EXTENSION_MASK_WORDS];\n\
             uint32_t allow_vk_wait_syncs; uint32_t supports_multiple_timelines; uint32_t use_guest_vram;\n\
         } QLV_CAPS;\n",
    )?;
    w.end_guard()
}

/// Emit `graphics_adapter.h` for the WDDM miniport, Venus ICD, and D3D12 UMD.
pub fn emit_graphics_adapter_h<W: Write>(out: W) -> fmt::Result {
    assert!(adapter::AdapterInfo::new().valid());
    assert_eq!(adapter::IDENTITY_BYTES, 48);

    let mut w = HeaderWriter::new(out);
    w.pragma_once("Generated from lightning_contracts::header_emit; do not edit.")?;
    w.include("<stddef.h>")?;
    w.include("<stdint.h>")?;
    w.defines_u32(
        "QLGA_",
        &[
            ("MAGIC", adapter::MAGIC),
            ("VERSION", adapter::VERSION),
            ("PCI_VENDOR_ID", memory::VENDOR_ID),
            ("PCI_DEVICE_ID", memory::DEVICE_ID),
            ("INFO_BYTES", adapter::INFO_BYTES),
            ("IDENTITY_VERSION", adapter::IDENTITY_VERSION),
            ("IDENTITY_BYTES", adapter::IDENTITY_BYTES),
            ("BLOB_BUDGET_VERSION", adapter::BLOB_BUDGET_VERSION),
            ("BLOB_BUDGET_BYTES", adapter::BLOB_BUDGET_BYTES),
            ("QUERY_BLOB_BUDGET", adapter::QUERY_BLOB_BUDGET),
            ("QUERY_ADAPTER_IDENTITY", adapter::QUERY_ADAPTER_IDENTITY),
            (
                "QUERY_STARTUP_DIAGNOSTICS",
                adapter::QUERY_STARTUP_DIAGNOSTICS,
            ),
            ("DIAGNOSTIC_VERSION", adapter::DIAGNOSTIC_VERSION),
            ("DIAGNOSTIC_BYTES", adapter::DIAGNOSTIC_BYTES),
            ("START_ADDED", adapter::START_ADDED),
            ("START_LIFECYCLE", adapter::START_LIFECYCLE),
            ("START_DEVICE_INFO", adapter::START_DEVICE_INFO),
            ("START_ARENA_MAP", adapter::START_ARENA_MAP),
            ("START_ARENA_ATTACH", adapter::START_ARENA_ATTACH),
            ("START_VENUS", adapter::START_VENUS),
            ("START_COMPLETION", adapter::START_COMPLETION),
            ("START_ENGINE", adapter::START_ENGINE),
            ("START_WORKER_INITIALIZE", adapter::START_WORKER_INITIALIZE),
            ("START_INTERRUPT_ENABLE", adapter::START_INTERRUPT_ENABLE),
            ("START_WORKER_START", adapter::START_WORKER_START),
            ("START_READY", adapter::START_READY),
            ("DIAGNOSTIC_STARTED", adapter::DIAGNOSTIC_STARTED),
            ("DIAGNOSTIC_STOPPING", adapter::DIAGNOSTIC_STOPPING),
            (
                "DIAGNOSTIC_INTERRUPTS_READY",
                adapter::DIAGNOSTIC_INTERRUPTS_READY,
            ),
            (
                "RENDER_PROTOCOL_VERSION",
                adapter::RENDER_PROTOCOL_VERSION,
            ),
            ("MAXIMUM_DIMENSION", adapter::MAXIMUM_DIMENSION),
        ],
    )?;
    w.defines_i32(
        "QLGA_",
        &[
            (
                "PRIVATE_QUERY_INVALID_PARAMETER",
                adapter::PRIVATE_QUERY_INVALID_PARAMETER,
            ),
            (
                "PRIVATE_QUERY_NOT_SUPPORTED",
                adapter::PRIVATE_QUERY_NOT_SUPPORTED,
            ),
            ("PRIVATE_QUERY_KIND_INFO", adapter::PRIVATE_QUERY_KIND_INFO),
            (
                "PRIVATE_QUERY_KIND_IDENTITY",
                adapter::PRIVATE_QUERY_KIND_IDENTITY,
            ),
            (
                "PRIVATE_QUERY_KIND_BLOB_BUDGET",
                adapter::PRIVATE_QUERY_KIND_BLOB_BUDGET,
            ),
            (
                "PRIVATE_QUERY_KIND_DIAGNOSTICS",
                adapter::PRIVATE_QUERY_KIND_DIAGNOSTICS,
            ),
        ],
    )?;
    let mut err = Ok(());
    scanout::visit(|name, value| {
        if err.is_ok() {
            err = writeln!(w.out, "#define LIGHTNING_SCANOUT_{name} {value}u");
        }
    });
    err?;
    w.raw(
        "\ntypedef struct QLGA_ADAPTER_INFO {\n\
             uint32_t magic, version, size, render_protocol_version;\n\
             uint64_t private_commands;\n\
             uint32_t maximum_dimension, reserved;\n\
         } QLGA_ADAPTER_INFO;\n\
         typedef struct QLGA_ADAPTER_IDENTITY {\n\
             uint32_t magic, version, size, reserved0;\n\
             uint32_t luid_low;\n\
             int32_t luid_high;\n\
             uint32_t pci_vendor_id, pci_device_id, node_mask;\n\
             uint32_t reserved[3];\n\
         } QLGA_ADAPTER_IDENTITY;\n\
         typedef struct QLGA_BLOB_BUDGET {\n\
             uint32_t magic, version, size, reserved, luid_low;\n\
             int32_t luid_high;\n\
             uint64_t limit_bytes, used_bytes, aperture_bytes, reserved_tail;\n\
         } QLGA_BLOB_BUDGET;\n\
         typedef struct QLGA_STARTUP_DIAGNOSTICS {\n\
             uint32_t magic, version, size, start_stage;\n\
             int32_t start_status, cleanup_status;\n\
             uint32_t interrupt_count, dpc_count, flags, reserved;\n\
         } QLGA_STARTUP_DIAGNOSTICS;\n\
         #ifdef __cplusplus\n\
         extern \"C\" {\n\
         #endif\n\
         int32_t qlga_classify_private_query(const void *input, size_t input_bytes, size_t output_bytes);\n\
         uint32_t qlga_write_adapter_info(QLGA_ADAPTER_INFO *output);\n\
         uint32_t qlga_write_adapter_identity(uint32_t luid_low, int32_t luid_high, QLGA_ADAPTER_IDENTITY *output);\n\
         void qlga_stamp_blob_budget(QLGA_BLOB_BUDGET *budget);\n\
         void qlga_write_startup_diagnostics(uint32_t start_stage, int32_t start_status, int32_t cleanup_status,\n\
             uint32_t interrupt_count, uint32_t dpc_count, uint32_t pnp_flags, uint32_t interrupts_ready,\n\
             QLGA_STARTUP_DIAGNOSTICS *output);\n\
         #ifdef __cplusplus\n\
         }\n\
         #endif\n",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_contract_headers_emit_expected_guards_and_symbols() {
        let mut mem = String::new();
        emit_lightning_memory_h(&mut mem).unwrap();
        assert!(mem.contains("#define HW_MISC_LIGHTNING_MEMORY_H"));
        assert!(mem.contains("lightning_venus_ring_descriptor_decode"));
        assert!(mem.ends_with("#endif\n"));

        let mut tr = String::new();
        emit_transport_h(&mut tr).unwrap();
        assert!(tr.contains("#define QLV_MAGIC UINT64_C("));
        assert!(tr.contains("typedef struct QLV_CAPS"));

        let mut ga = String::new();
        emit_graphics_adapter_h(&mut ga).unwrap();
        assert!(ga.contains("#define QLGA_MAGIC"));
        assert!(ga.contains("qlga_classify_private_query"));
    }
}
