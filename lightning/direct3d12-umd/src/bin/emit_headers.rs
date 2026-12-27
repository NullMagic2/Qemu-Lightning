//! Module: lightning.direct3d12_umd.emit_headers
//! Purpose: Single declarative Rust header emitter replacing all 19 `generate_*_header.rs` binaries.
//! Created: 2026-12-24
//! Architecture: Shares `lightning_contracts::header_emit::HeaderWriter`. With `--cfg shader_staging`,
//! emits only `shader_contract.h` and `shader_native_contract.h` for isolated `shader_dependency.rs`
//! builds; otherwise emits all 19 D3D12 contract headers + `graphics_adapter.h` in one invocation.

use lightning_contracts::header_emit::HeaderWriter;
use std::{env, fs, io, path::Path};

#[cfg(shader_staging)]
pub mod shader_contract;
#[cfg(shader_staging)]
pub mod shader_native_contract;
#[cfg(shader_staging)]
mod shader_native_fingerprint;

#[cfg(not(shader_staging))]
use lightning_direct3d12_umd::{
    backend_contract, device, native_caps, native_commands, native_descriptors, native_fences,
    native_fixed_states, native_images, native_objects, native_pipelines, native_resources,
    native_shaders, native_transfer, queue, requirements, resources, shader_contract,
    shader_native_contract, shader_native_fingerprint, transfer,
};

fn emit_shader() -> String {
    use shader_contract::*;
    let mut w = HeaderWriter::new(String::new());
    w.guard(
        "QL_SHADER_CONTRACT_H",
        "Generated from shader_contract.rs; do not edit.",
    )
    .unwrap();
    w.include("<stddef.h>").unwrap();
    w.include("<stdint.h>").unwrap();
    w.defines_u32(
        "QL_SHADER_",
        &[
            ("ABI_VERSION", VERSION),
            ("MAX_INPUT", MAX_INPUT as u32),
            ("MAX_OUTPUT", MAX_OUTPUT as u32),
            ("MAX_RESULTS", MAX_RESULTS as u32),
        ],
    )
    .unwrap();
    w.raw(
        "typedef struct { uint32_t version, bytes, input_limit, output_limit, result_limit, stages, native_ddi, reserved; uint8_t compiler_commit[20]; uint32_t alignment; } QL_SHADER_ABI;\n\
         typedef struct { uint32_t version, bytes; uint64_t token, code_bytes; uint32_t stage, reserved; } QL_SHADER_RESULT;\n",
    )
    .unwrap();
    w.assert_size("QL_SHADER_ABI", core::mem::size_of::<ShaderAbi>(), "Rust shader ABI")
        .unwrap();
    w.assert_size(
        "QL_SHADER_RESULT",
        core::mem::size_of::<ShaderResult>(),
        "Rust result ABI",
    )
    .unwrap();
    w.line(&format!(
        "static const uint8_t QL_SHADER_COMPILER_COMMIT[20] = {{{}}};",
        COMPILER_COMMIT.map(|b| format!("0x{b:02x}")).join(",")
    ))
    .unwrap();
    w.define_u32("QL_SHADER_", "STAGES", STAGES).unwrap();
    w.defines_hex32(
        "QL_SHADER_",
        &[
            ("OUTPUT_QUOTA", OUTPUT_QUOTA as u32),
            ("MIN_INPUT", MIN_INPUT as u32),
            ("STAGE_VERTEX", STAGE_VERTEX),
            ("STAGE_PIXEL", STAGE_PIXEL),
            ("STAGE_COMPUTE", STAGE_COMPUTE),
            ("STAGE_GEOMETRY", STAGE_GEOMETRY),
            ("STAGE_HULL", STAGE_HULL),
            ("STAGE_DOMAIN", STAGE_DOMAIN),
            ("STAGE_INVALID", STAGE_INVALID),
            ("SHADER_MODEL_MAJOR", SHADER_MODEL_MAJOR),
            ("SHADER_MODEL_MINOR", SHADER_MODEL_MINOR),
            ("SHADER_MODEL_MAX_MINOR", SHADER_MODEL_MAX_MINOR),
            ("SHADER_MODEL_6_MAJOR", SHADER_MODEL_6_MAJOR),
            ("SHADER_MODEL_6_MAX_MINOR", SHADER_MODEL_6_MAX_MINOR),
            ("DXBC_FOURCC", DXBC_FOURCC),
            ("DXIL_FOURCC", DXIL_FOURCC),
            ("ILDB_FOURCC", ILDB_FOURCC),
            ("LLVM_BITCODE_MAGIC", LLVM_BITCODE_MAGIC),
            ("DXBC_HEADER_BYTES", DXBC_HEADER_BYTES as u32),
            ("DXIL_PROGRAM_HEADER_BYTES", DXIL_PROGRAM_HEADER_BYTES as u32),
            ("COMPILER_FLAG_REPLACED", COMPILER_FLAG_REPLACED),
            (
                "OBSERVATION_RESOURCE_OR_DOUBLE",
                OBSERVATION_RESOURCE_OR_DOUBLE,
            ),
            ("SSBO_ALIGNMENT", SSBO_ALIGNMENT),
            ("SPIRV_MAGIC", SPIRV_MAGIC),
            ("SPIRV_HEADER_WORDS", SPIRV_HEADER_WORDS as u32),
            ("SPIRV_WORD_BYTES", SPIRV_WORD_BYTES as u32),
            ("SPIRV_WORD_COUNT_SHIFT", SPIRV_WORD_COUNT_SHIFT),
            ("SPIRV_OPCODE_MASK", SPIRV_OPCODE_MASK),
            ("SPIRV_EXECUTION_VERTEX", SPIRV_EXECUTION_VERTEX),
            ("SPIRV_EXECUTION_PIXEL", SPIRV_EXECUTION_PIXEL),
            ("SPIRV_EXECUTION_COMPUTE", SPIRV_EXECUTION_COMPUTE),
            ("SPIRV_EXECUTION_GEOMETRY", SPIRV_EXECUTION_GEOMETRY),
            ("SPIRV_EXECUTION_HULL", SPIRV_EXECUTION_HULL),
            ("SPIRV_EXECUTION_DOMAIN", SPIRV_EXECUTION_DOMAIN),
            ("INVALID", INVALID as u32),
            ("UNSUPPORTED", UNSUPPORTED as u32),
            ("FAIL", FAIL as u32),
            ("NO_MEMORY", NO_MEMORY as u32),
            ("SPIRV_OP_ENTRY_POINT", SPIRV_OP_ENTRY_POINT),
            ("SPIRV_OP_DECORATE", SPIRV_OP_DECORATE),
            ("SPIRV_OP_VARIABLE", SPIRV_OP_VARIABLE),
            ("SPIRV_DECORATION_BINDING", SPIRV_DECORATION_BINDING),
            (
                "SPIRV_DECORATION_DESCRIPTOR_SET",
                SPIRV_DECORATION_DESCRIPTOR_SET,
            ),
            (
                "SPIRV_STORAGE_UNIFORM_CONSTANT",
                SPIRV_STORAGE_UNIFORM_CONSTANT,
            ),
            ("SPIRV_STORAGE_UNIFORM", SPIRV_STORAGE_UNIFORM),
            ("SPIRV_STORAGE_PUSH_CONSTANT", SPIRV_STORAGE_PUSH_CONSTANT),
            ("SPIRV_STORAGE_STORAGE_BUFFER", SPIRV_STORAGE_STORAGE_BUFFER),
            ("SPIRV_OP_CAPABILITY", SPIRV_OP_CAPABILITY),
            ("SPIRV_OP_EXTENSION", SPIRV_OP_EXTENSION),
            ("SPIRV_CAPABILITY_SHADER", SPIRV_CAPABILITY_SHADER),
            ("SPIRV_CAPABILITY_IMAGE_QUERY", SPIRV_CAPABILITY_IMAGE_QUERY),
            (
                "SPIRV_CAPABILITY_DERIVATIVE_CONTROL",
                SPIRV_CAPABILITY_DERIVATIVE_CONTROL,
            ),
            (
                "SPIRV_CAPABILITY_PHYSICAL_STORAGE_BUFFER",
                SPIRV_CAPABILITY_PHYSICAL_STORAGE_BUFFER,
            ),
            (
                "SPIRV_CAPABILITY_SAMPLED_BUFFER",
                SPIRV_CAPABILITY_SAMPLED_BUFFER,
            ),
            (
                "SPIRV_CAPABILITY_IMAGE_BUFFER",
                SPIRV_CAPABILITY_IMAGE_BUFFER,
            ),
            (
                "SPIRV_ADDRESS_PHYSICAL_STORAGE_BUFFER",
                SPIRV_ADDRESS_PHYSICAL_STORAGE_BUFFER,
            ),
            (
                "SPIRV_CAPABILITY_VERTEX_LAYER",
                SPIRV_CAPABILITY_VERTEX_LAYER,
            ),
            ("SPIRV_CAPABILITY_GEOMETRY", SPIRV_CAPABILITY_GEOMETRY),
            ("SPIRV_BUILTIN_LAYER", SPIRV_BUILTIN_LAYER),
            ("SPIRV_DECORATION_BUILTIN", SPIRV_DECORATION_BUILTIN),
            ("SPIRV_VERSION_1_0", SPIRV_VERSION_1_0),
            ("SPIRV_VERSION_1_6", SPIRV_VERSION_1_6),
        ],
    )
    .unwrap();
    w.line("extern uint8_t ql_dx12_dxil_probe_bytes(const uint8_t *bytes, size_t size, uint32_t *stage, uint32_t *major, uint32_t *minor);")
        .unwrap();
    w.line("extern uint8_t ql_dx12_shader_code_probe(const uint32_t *code, uint32_t *stage, uint32_t *count);")
        .unwrap();
    w.define_u32(
        "QL_SHADER_",
        "SPIRV_CAPABILITY_DRAW_PARAMETERS",
        SPIRV_CAPABILITY_DRAW_PARAMETERS,
    )
    .unwrap();
    for (note, ext) in [
        ("Optional native vertex extension", SPIRV_VERTEX_LAYER_EXTENSION),
        ("Only admitted extension", SPIRV_DRAW_PARAMETERS_EXTENSION),
        (
            "Optional native binding extension",
            SPIRV_PHYSICAL_STORAGE_BUFFER_EXTENSION,
        ),
    ] {
        w.line(&format!(
            "/* {note}: {} */",
            core::str::from_utf8(ext).unwrap().trim_end_matches('\0')
        ))
        .unwrap();
    }
    w.defines_u32(
        "QL_SHADER_",
        &[
            ("ALPHA_COVERAGE_SPEC_ID", ALPHA_COVERAGE_SPEC_ID),
            (
                "RASTERIZER_SAMPLE_COUNT_SPEC_ID",
                RASTERIZER_SAMPLE_COUNT_SPEC_ID,
            ),
        ],
    )
    .unwrap();
    w.line(&format!(
        "#define QL_SHADER_POINT_ENTRY_NAME {:?}",
        core::str::from_utf8(POINT_ENTRY_NAME)
            .unwrap()
            .trim_end_matches('\0')
    ))
    .unwrap();
    w.end_guard().unwrap();
    w.into_inner()
}

fn emit_shader_native() -> String {
    use shader_native_contract::*;
    use shader_native_fingerprint::UPSTREAM_PATCH_SHA256;
    let mut w = HeaderWriter::new(String::new());
    w.guard(
        "QL_SHADER_NATIVE_CONTRACT_H",
        "Generated from shader_native_contract.rs and verified integration patch.",
    )
    .unwrap();
    w.include("\"shader_contract.h\"").unwrap();
    w.line("typedef struct {uint32_t resource_class,space,register_index,count,binding,first,words;} QL_SHADER_NATIVE_LOGICAL_BINDING;").unwrap();
    w.defines_u32(
        "QL_SHADER_NATIVE_",
        &[
            ("SEMANTICS_VERSION", SEMANTICS_VERSION),
            ("CACHE_VERSION", COMPILED_CACHE_VERSION),
        ],
    )
    .unwrap();
    w.raw(&format!(
        "typedef struct {{ uint32_t system_value, register_index, mask, component_type, minimum_precision; }} QL_SHADER_NATIVE_SIGNATURE;\n\
         typedef struct {{ uint32_t version, bytes, stage, flags, token_count, input_count, output_count, reserved; const uint32_t *tokens; const QL_SHADER_NATIVE_SIGNATURE *inputs, *outputs; uint32_t patch_count,patch_reserved; const QL_SHADER_NATIVE_SIGNATURE *patches; }} QL_SHADER_NATIVE_REQUEST;\n\
         typedef struct {{ uint32_t version, bytes, stage_mask, signature_limit, token_limit, input_limit, output_limit, semantics_version; uint8_t base_commit[20], integration_patch_sha256[32]; uint32_t alignment; }} QL_SHADER_NATIVE_ABI;\n\
         typedef struct {{ uint32_t register_index, space, words, visibility, offset; }} QL_SHADER_NATIVE_CONSTANT_BINDING;\n\
         typedef struct {{ uint32_t resource_class,space,first,last; }} QL_SHADER_NATIVE_DECLARED_RANGE;\n\
         typedef struct {{ QL_SHADER_NATIVE_DECLARED_RANGE range; uint32_t kind; }} QL_SHADER_NATIVE_DECLARED_SRV;\n\
         typedef struct {{ uint32_t count, words; QL_SHADER_NATIVE_CONSTANT_BINDING bindings[64]; }} QL_SHADER_NATIVE_CONSTANT_PLAN;\n\
         typedef struct {{uint32_t kind,register_index,space,words,visibility,offset;}} QL_SHADER_NATIVE_RESOURCE_BINDING;\n\
         typedef struct {{uint32_t count,words,descriptors,reserved;QL_SHADER_NATIVE_RESOURCE_BINDING bindings[64];}} QL_SHADER_NATIVE_BINDING_PLAN;\n\
         typedef struct {{uint32_t resource_bytes[64];}} QL_SHADER_NATIVE_BINDING_REQUIREMENTS;\n\
         typedef struct {{uint32_t version,bytes,flags,reserved;QL_SHADER_NATIVE_BINDING_PLAN bindings;}} QL_SHADER_NATIVE_TABLE_PLAN;\n\
         typedef struct {{uint32_t version,bytes,resource_bytes[64],inputs[32],outputs[32],patch_count;QL_SHADER_NATIVE_SIGNATURE patches[{SIGNATURE_LIMIT}];uint32_t tessellation[5];}} QL_SHADER_NATIVE_IO_REQUIREMENTS;\n\
         typedef struct {{uint32_t version,bytes,logical_count,reserved;QL_SHADER_NATIVE_TABLE_PLAN physical;const QL_SHADER_NATIVE_LOGICAL_BINDING *logical;const void *stream_output;}} QL_SHADER_NATIVE_MAPPED_PLAN;\n\
         typedef struct {{uint32_t version,bytes,flags,reserved;QL_SHADER_NATIVE_BINDING_PLAN bindings;}} QL_SHADER_NATIVE_STRUCTURED_PLAN;\n\
         typedef struct {{uint32_t register_index,mask,slot,stream;}} QL_SHADER_NATIVE_SO_ELEMENT;\n\
         typedef struct {{uint32_t version,bytes,count,rasterized_stream,strides[4];QL_SHADER_NATIVE_SO_ELEMENT elements[32];}} QL_SHADER_NATIVE_SO_PLAN;\n"
    )).unwrap();
    w.define_u32("QL_SHADER_NATIVE_", "MAPPED_VERSION", MAPPED_VERSION)
        .unwrap();
    for (ty, sz, label) in [
        ("QL_SHADER_NATIVE_DECLARED_SRV", core::mem::size_of::<NativeDeclaredSrv>(), "declared SRV type ABI"),
        ("QL_SHADER_NATIVE_DECLARED_RANGE", core::mem::size_of::<NativeDeclaredRange>(), "declared resource interval ABI"),
        ("QL_SHADER_NATIVE_CONSTANT_BINDING", core::mem::size_of::<NativeConstantBinding>(), "native constant binding ABI"),
        ("QL_SHADER_NATIVE_CONSTANT_PLAN", core::mem::size_of::<NativeConstantPlan>(), "native constant plan ABI"),
        ("QL_SHADER_NATIVE_LOGICAL_BINDING", core::mem::size_of::<NativeLogicalBinding>(), "logical binding ABI"),
        ("QL_SHADER_NATIVE_MAPPED_PLAN", core::mem::size_of::<NativeMappedPlan>(), "mapped plan ABI"),
        ("QL_SHADER_NATIVE_IO_REQUIREMENTS", core::mem::size_of::<NativeIoRequirements>(), "native IO requirements ABI"),
        ("QL_SHADER_NATIVE_TABLE_PLAN", core::mem::size_of::<NativeTablePlan>(), "native table plan ABI"),
        ("QL_SHADER_NATIVE_STRUCTURED_PLAN", core::mem::size_of::<NativeStructuredPlan>(), "native structured plan ABI"),
        ("QL_SHADER_NATIVE_RESOURCE_BINDING", core::mem::size_of::<NativeResourceBinding>(), "native resource binding ABI"),
        ("QL_SHADER_NATIVE_BINDING_PLAN", core::mem::size_of::<NativeBindingPlan>(), "native binding plan ABI"),
        ("QL_SHADER_NATIVE_BINDING_REQUIREMENTS", core::mem::size_of::<NativeBindingRequirements>(), "native binding requirements ABI"),
        ("QL_SHADER_NATIVE_SO_PLAN", core::mem::size_of::<NativeStreamOutputPlan>(), "stream-output plan ABI"),
        ("QL_SHADER_NATIVE_SIGNATURE", core::mem::size_of::<NativeSignature>(), "native signature Rust layout"),
        ("QL_SHADER_NATIVE_REQUEST", core::mem::size_of::<NativeRequest>(), "native request Rust layout"),
        ("QL_SHADER_NATIVE_ABI", core::mem::size_of::<NativeAbi>(), "native ABI Rust layout"),
    ] {
        w.assert_size(ty, sz, label).unwrap();
    }
    w.assert_offset("QL_SHADER_NATIVE_TABLE_PLAN", "bindings", 16, "native table frame fields").unwrap();
    w.assert_offset(
        "QL_SHADER_NATIVE_STRUCTURED_PLAN",
        "bindings",
        core::mem::offset_of!(NativeStructuredPlan, bindings),
        "native structured plan fields",
    )
    .unwrap();
    w.assert_offset(
        "QL_SHADER_NATIVE_REQUEST",
        "tokens",
        core::mem::offset_of!(NativeRequest, tokens),
        "native request pointer offset",
    )
    .unwrap();
    w.defines_u32(
        "QL_SHADER_NATIVE_",
        &[
            ("VERSION", NATIVE_VERSION),
            ("FEATURE_STREAM_OUTPUT", FEATURE_STREAM_OUTPUT),
            ("USE_INPUT_READ", USE_INPUT_READ),
            ("USE_OUTPUT_WRITE", USE_OUTPUT_WRITE),
            ("USE_OUTPUT_READ", USE_OUTPUT_READ),
            ("USE_INPUT_WRITE", USE_INPUT_WRITE),
            ("VECTOR_COMPONENTS", VECTOR_COMPONENTS),
            ("SWIZZLE_COMPONENT_BITS", SWIZZLE_COMPONENT_BITS),
            ("SWIZZLE_COMPONENT_MASK", SWIZZLE_COMPONENT_MASK),
            ("SIGNATURE_LIMIT", SIGNATURE_LIMIT),
            ("REGISTER_LIMIT", REGISTER_LIMIT),
            ("TOKEN_MINIMUM", TOKEN_MINIMUM),
            ("TOKEN_LIMIT", TOKEN_LIMIT),
            ("STAGE_MASK", NATIVE_STAGE_MASK),
            ("SYSTEM_NONE", SYSTEM_NONE),
            ("PIXEL_COLOR_REGISTER", PIXEL_COLOR_REGISTER),
            ("SYSTEM_POSITION", SYSTEM_POSITION),
            ("SYSTEM_CLIP_DISTANCE", SYSTEM_CLIP_DISTANCE),
            ("SYSTEM_CULL_DISTANCE", SYSTEM_CULL_DISTANCE),
            ("SYSTEM_LAYER", SYSTEM_LAYER),
            ("SYSTEM_VIEWPORT", SYSTEM_VIEWPORT),
            ("FEATURE_VERTEX_LAYER", FEATURE_VERTEX_LAYER),
            ("FEATURE_VERTEX_INPUT", FEATURE_VERTEX_INPUT),
            ("FEATURE_ROOT_CONSTANTS", FEATURE_ROOT_CONSTANTS),
            ("FEATURE_ROOT_CBV", FEATURE_ROOT_CBV),
            ("FEATURE_ROOT_SRV", FEATURE_ROOT_SRV),
            ("FEATURE_ROOT_UAV", FEATURE_ROOT_UAV),
            ("FEATURE_STRUCTURED_BUFFERS", FEATURE_STRUCTURED_BUFFERS),
            ("FEATURE_DESCRIPTOR_TABLES", FEATURE_DESCRIPTOR_TABLES),
            ("FEATURE_PIXEL_ARITHMETIC", FEATURE_PIXEL_ARITHMETIC),
            ("FEATURE_PIXEL_MATH", FEATURE_PIXEL_MATH),
            ("FEATURE_PIXEL_SATURATION", FEATURE_PIXEL_SATURATION),
            ("FEATURE_STAGE_IO", FEATURE_STAGE_IO),
            ("FEATURE_PIXEL_DOT_PRODUCTS", FEATURE_PIXEL_DOT_PRODUCTS),
            ("FEATURE_PIXEL_SOURCE_MODIFIERS", FEATURE_PIXEL_SOURCE_MODIFIERS),
            ("FEATURE_PIXEL_DERIVATIVES", FEATURE_PIXEL_DERIVATIVES),
            ("FEATURE_PIXEL_MULTI_OUTPUT", FEATURE_PIXEL_MULTI_OUTPUT),
            ("FEATURE_PIXEL_CONTROL_FLOW", FEATURE_PIXEL_CONTROL_FLOW),
            ("FEATURE_PIXEL_COVERAGE_GUARD", FEATURE_PIXEL_COVERAGE_GUARD),
            ("FEATURE_VERTEX_POINT_SIZE", FEATURE_VERTEX_POINT_SIZE),
            ("FEATURE_VERTEX_OPERATIONS", FEATURE_VERTEX_OPERATIONS),
            ("FEATURE_VERTEX_CONTROL_FLOW", FEATURE_VERTEX_CONTROL_FLOW),
            ("FEATURE_SAMPLED_TEXTURES", FEATURE_SAMPLED_TEXTURES),
            ("FEATURE_DRIVER_RESOURCES", FEATURE_DRIVER_RESOURCES),
            ("FEATURE_ROOT_UNIFORMS", FEATURE_ROOT_UNIFORMS),
            ("FEATURE_TEXEL_LOADS", FEATURE_TEXEL_LOADS),
            ("FEATURE_IMAGE_DIMENSIONS", FEATURE_IMAGE_DIMENSIONS),
            ("FEATURE_STORAGE_SRVS", FEATURE_STORAGE_SRVS),
            ("BINDING_DESCRIPTOR_SRV", BINDING_DESCRIPTOR_SRV),
            ("BINDING_DESCRIPTOR_UAV", BINDING_DESCRIPTOR_UAV),
            ("UAV_COUNTER_BINDING_BASE", UAV_COUNTER_BINDING_BASE),
            ("FEATURE_DRIVER_COMPUTE", FEATURE_DRIVER_COMPUTE),
            ("FEATURE_TYPED_BUFFERS", FEATURE_TYPED_BUFFERS),
            ("FEATURE_GRAPHICS_RESOURCES", FEATURE_GRAPHICS_RESOURCES),
            ("FEATURE_COMPUTE_IMAGES", FEATURE_COMPUTE_IMAGES),
            ("SYSTEM_FRONT_FACE", SYSTEM_FRONT_FACE),
            ("SYSTEM_PRIMITIVE_ID", SYSTEM_PRIMITIVE_ID),
            ("SYSTEM_SAMPLE_INDEX", SYSTEM_SAMPLE_INDEX),
            ("BINDING_TYPED_SRV", BINDING_TYPED_SRV),
            ("BINDING_TYPED_UAV", BINDING_TYPED_UAV),
            ("BINDING_IMAGE_ARRAY", BINDING_IMAGE_ARRAY),
            ("BINDING_SAMPLER_ARRAY", BINDING_SAMPLER_ARRAY),
            ("BINDING_CBV_ARRAY", BINDING_CBV_ARRAY),
            ("BINDING_STORAGE_SRV_ARRAY", BINDING_STORAGE_SRV_ARRAY),
            ("BINDING_TYPED_SRV_ARRAY", BINDING_TYPED_SRV_ARRAY),
            ("BINDING_MIXED_SRV_ARRAY", BINDING_MIXED_SRV_ARRAY),
            ("BINDING_UAV_ARRAY", BINDING_UAV_ARRAY),
            ("BINDING_STORAGE_IMAGE_ARRAY", BINDING_STORAGE_IMAGE_ARRAY),
            ("SRV_BUFFER_BINDING_BASE", SRV_BUFFER_BINDING_BASE),
            ("SRV_TEXEL_BINDING_BASE", SRV_TEXEL_BINDING_BASE),
            ("DESCRIPTOR_WINDOW_COUNT", DESCRIPTOR_WINDOW_COUNT as u32),
            ("SRV_LAYOUT_IMAGE", u32::from(SRV_LAYOUT_IMAGE)),
            ("SRV_LAYOUT_TEXEL", u32::from(SRV_LAYOUT_TEXEL)),
            ("UAV_TEXEL_BINDING_BASE", UAV_TEXEL_BINDING_BASE),
            ("UAV_LAYOUT_RAW", u32::from(UAV_LAYOUT_RAW)),
            ("UAV_LAYOUT_TEXEL", u32::from(UAV_LAYOUT_TEXEL)),
            ("UAV_LAYOUT_IMAGE", u32::from(UAV_LAYOUT_IMAGE)),
            ("RESOURCE_ROLE_MASK", u32::from(RESOURCE_ROLE_MASK)),
            ("RESOURCE_ACCESS_READ", u32::from(RESOURCE_ACCESS_READ)),
            ("RESOURCE_ACCESS_WRITE", u32::from(RESOURCE_ACCESS_WRITE)),
            ("RESOURCE_ACCESS_ATOMIC", u32::from(RESOURCE_ACCESS_ATOMIC)),
            ("SRV_LAYOUT_LIMIT", SRV_LAYOUT_LIMIT as u32),
            ("BINDING_STORAGE_IMAGE", BINDING_STORAGE_IMAGE),
            ("BINDING_ROOT_UNIFORM", BINDING_ROOT_UNIFORM),
            ("BINDING_SAMPLED_IMAGE", BINDING_SAMPLED_IMAGE),
            ("BINDING_SAMPLER", BINDING_SAMPLER),
            ("IO_VERSION", IO_VERSION),
            ("BINDING_TABLE_CBV", BINDING_TABLE_CBV),
            ("TABLE_VERSION", TABLE_VERSION),
            ("STRUCTURED_VERSION", STRUCTURED_VERSION),
            ("BINDING_CONSTANTS", BINDING_CONSTANTS),
            ("BINDING_CBV", BINDING_CBV),
            ("BINDING_SRV", BINDING_SRV),
            ("BINDING_UAV", BINDING_UAV),
            ("SYSTEM_VERTEX_ID", SYSTEM_VERTEX_ID),
            ("SYSTEM_INSTANCE_ID", SYSTEM_INSTANCE_ID),
            ("COMPONENT_UINT", COMPONENT_UINT),
            ("COMPONENT_FLOAT", COMPONENT_FLOAT),
            ("COMPONENT_SINT", COMPONENT_SINT),
            ("PRECISION_DEFAULT", PRECISION_DEFAULT),
            ("MASK_SCALAR", MASK_SCALAR),
            ("MASK_VECTOR4", MASK_VECTOR4),
            ("DECLARATION_INDIRECT", DECLARATION_INDIRECT),
            ("DECLARATION_REGISTER_KIND", DECLARATION_REGISTER_KIND),
            ("SRV_LAYOUT_VERSION", SRV_LAYOUT_VERSION),
            ("RESOURCE_LAYOUT_VERSION", RESOURCE_LAYOUT_VERSION),
        ],
    )
    .unwrap();
    w.line(&format!(
        "static const uint8_t QL_SHADER_NATIVE_PATCH_SHA256[32]={{{}}};",
        UPSTREAM_PATCH_SHA256
            .map(|b| format!("0x{b:02x}"))
            .join(",")
    ))
    .unwrap();
    w.raw(&format!(
        "typedef struct {{ uint8_t binding,first,count,format; uint16_t stride,reserved; }} QL_SHADER_NATIVE_SRV_LAYOUT;\n\
         typedef struct {{ uint32_t version,bytes,count,reserved; uint64_t mixed; uint16_t strides[64],formats[64]; QL_SHADER_NATIVE_SRV_LAYOUT ranges[{SRV_LAYOUT_LIMIT}]; }} QL_SHADER_NATIVE_SRV_LAYOUTS;\n\
         typedef struct {{ uint32_t version,bytes,reserved[2]; uint16_t ordinary[64],comparison[64]; }} QL_SHADER_NATIVE_SAMPLER_MODES;\n"
    )).unwrap();
    w.assert_size("QL_SHADER_NATIVE_SRV_LAYOUT", core::mem::size_of::<NativeSrvLayout>(), "native SRV declaration layout").unwrap();
    w.assert_size("QL_SHADER_NATIVE_SRV_LAYOUTS", core::mem::size_of::<NativeSrvLayouts>(), "native SRV result frame").unwrap();
    w.assert_size("QL_SHADER_NATIVE_SAMPLER_MODES", core::mem::size_of::<NativeSamplerModes>(), "native sampler result frame").unwrap();
    w.end_guard().unwrap();
    w.into_inner()
}

#[cfg(not(shader_staging))]
mod full {
    use super::*;
    use core::mem::{offset_of, size_of};

    fn start_std(banner: &str) -> HeaderWriter<String> {
        let mut w = HeaderWriter::new(String::new());
        w.pragma_once(banner).unwrap();
        w.include("<stdint.h>").unwrap();
        w.include("<stddef.h>").unwrap();
        w
    }

    pub fn emit_backend() -> String {
        assert!(backend_contract::BackendSnapshot::default().finalize(1).is_none());
        let mut w = start_std("Generated from direct3d12-umd/backend_contract.rs.");
        w.defines_u32(
            "QLDX12_",
            &[
                ("VERSION", backend_contract::SNAPSHOT_VERSION),
                ("DEVICE_CAPACITY", backend_contract::DEVICE_CAPACITY),
                ("EXTENSION_CAPACITY", backend_contract::EXTENSION_CAPACITY),
                ("QUEUE_CAPACITY", backend_contract::QUEUE_CAPACITY),
                ("REQUIRED_VULKAN_API", backend_contract::REQUIRED_VULKAN_API),
            ],
        )
        .unwrap();
        w.struct_scalars(
            "QLDX12_BACKEND_SNAPSHOT",
            size_of::<backend_contract::BackendSnapshot>(),
            "Rust/C private snapshot",
            |f| backend_contract::visit_fields(f),
        )
        .unwrap();
        w.defines_u32(
            "QLDX12_",
            &[
                ("HEAP_TYPE_CAPACITY", backend_contract::HEAP_TYPE_CAPACITY as u32),
                ("HEAP_BUDGET_CAPACITY", backend_contract::HEAP_BUDGET_CAPACITY as u32),
                ("HEAP_BUDGET_VALID", backend_contract::HEAP_BUDGET_VALID),
                ("HEAP_DEVICE_LOCAL", backend_contract::HEAP_DEVICE_LOCAL),
            ],
        )
        .unwrap();
        w.raw(
            "typedef struct QLDX12_HEAP_BUDGET {\n\
                 uint64_t capacity, budget, usage, owned_bytes;\n\
                 uint32_t flags, owned_allocations;\n\
             } QLDX12_HEAP_BUDGET;\n\
             typedef struct QLDX12_PHYSICAL_HEAP_BUDGETS {\n\
                 uint32_t heap_count, type_count, type_to_heap[QLDX12_HEAP_TYPE_CAPACITY];\n\
                 QLDX12_HEAP_BUDGET heaps[QLDX12_HEAP_BUDGET_CAPACITY];\n\
             } QLDX12_PHYSICAL_HEAP_BUDGETS;\n",
        )
        .unwrap();
        w.assert_size(
            "QLDX12_PHYSICAL_HEAP_BUDGETS",
            size_of::<backend_contract::PhysicalHeapBudgets>(),
            "same C/Rust heap shape",
        )
        .unwrap();
        w.raw(
            "typedef struct QLDX12_MEMORY_BUDGET {\n\
                 uint32_t version, size;\n\
                 uint64_t host_blob_limit, host_blob_used, cpu_aperture, owned_allocation_bytes;\n\
                 uint32_t owned_allocations, heap_count;\n\
                 QLDX12_HEAP_BUDGET heaps[QLDX12_HEAP_BUDGET_CAPACITY];\n\
             } QLDX12_MEMORY_BUDGET;\n",
        )
        .unwrap();
        w.defines_u32(
            "QLDX12_",
            &[
                ("MEMORY_BUDGET_VERSION", backend_contract::MEMORY_BUDGET_VERSION),
                ("MEMORY_BUDGET_BYTES", size_of::<backend_contract::MemoryBudget>() as u32),
                ("SNAPSHOT_BYTES", size_of::<backend_contract::BackendSnapshot>() as u32),
            ],
        )
        .unwrap();
        w.into_inner()
    }

    pub fn emit_requirements() -> String {
        let mut w = start_std("Generated from direct3d12-umd/requirements.rs.");
        w.defines_u32(
            "QLDX12_",
            &[
                ("OBSERVATION_VERSION", requirements::OBSERVATION_VERSION),
                ("PROFILE_ID", requirements::PROFILE_ID),
                ("RULE_COUNT", requirements::RULE_COUNT),
                ("EXTENSION_NAME_BYTES", requirements::EXTENSION_NAME_BYTES as u32),
                ("EXTENSION_PAGE_CAPACITY", requirements::EXTENSION_PAGE_CAPACITY as u32),
                ("HARD", requirements::HARD),
                ("CONDITIONAL", requirements::CONDITIONAL),
                ("OPTIONAL", requirements::OPTIONAL),
                ("ADVISORY", requirements::ADVISORY),
                ("GUEST_BOUNDARY", requirements::GUEST_BOUNDARY),
                ("INTEGRATION", requirements::INTEGRATION),
                ("SATISFIED", requirements::SATISFIED),
                ("MISSING", requirements::MISSING),
                ("UNOBSERVED", requirements::UNOBSERVED),
            ],
        )
        .unwrap();
        requirements::visit_rules(|name, value| w.define_u32("QLDX12_RULE_", name, value).unwrap());
        w.struct_u32s(
            "QLDX12_EVIDENCE",
            size_of::<requirements::Evidence>(),
            "private evidence",
            |f| requirements::visit_evidence(f),
        )
        .unwrap();
        w.struct_u32s(
            "QLDX12_REQUIREMENT_RESULT",
            size_of::<requirements::RequirementResult>(),
            "private report",
            |f| requirements::visit_result(f),
        )
        .unwrap();
        w.line(&format!(
            "typedef struct QLDX12_BACKEND_EXTENSION {{ uint32_t version, spec_version; uint8_t name[{}]; }} QLDX12_BACKEND_EXTENSION;",
            requirements::EXTENSION_NAME_BYTES
        )).unwrap();
        w.assert_size("QLDX12_BACKEND_EXTENSION", size_of::<requirements::BackendExtension>(), "private extension size").unwrap();
        w.assert_offset("QLDX12_BACKEND_EXTENSION", "name", offset_of!(requirements::BackendExtension, name), "private extension name offset").unwrap();
        w.defines_u32(
            "QLDX12_",
            &[
                ("EVIDENCE_BYTES", size_of::<requirements::Evidence>() as u32),
                ("REQUIREMENT_RESULT_BYTES", size_of::<requirements::RequirementResult>() as u32),
            ],
        )
        .unwrap();
        w.into_inner()
    }

    pub fn emit_device() -> String {
        let mut w = start_std("Generated from direct3d12-umd/device.rs.");
        w.defines_u32(
            "QLDX12_",
            &[
                ("DEVICE_POLICY_VERSION", device::DEVICE_POLICY_VERSION),
                ("ENABLED_EXTENSION_COUNT", device::ENABLED_EXTENSION_COUNT),
                ("ENABLED_FEATURE_COUNT", device::ENABLED_FEATURE_COUNT),
            ],
        )
        .unwrap();
        w.struct_u32s("QLDX12_DEVICE_RESULT", size_of::<device::DeviceResult>(), "Rust/C device", |f| device::visit_result(f)).unwrap();
        w.define_u32("QLDX12_", "DEVICE_RESULT_BYTES", size_of::<device::DeviceResult>() as u32).unwrap();
        w.struct_u32s("QLDX12_QUEUE_CANDIDATE", size_of::<device::QueueCandidate>(), "Rust/C device", |f| device::visit_candidate(f)).unwrap();
        w.define_u32("QLDX12_", "QUEUE_CANDIDATE_BYTES", size_of::<device::QueueCandidate>() as u32).unwrap();
        w.into_inner()
    }

    pub fn emit_queue() -> String {
        let mut w = start_std("Generated from queue.rs; private scalar ABI.");
        w.defines_u32_c(
            "QLDX12_QUEUE_",
            &[
                ("VERSION", queue::COMMAND_VERSION),
                ("SIGNAL", queue::SIGNAL),
                ("QUERY", queue::QUERY),
                ("WAIT", queue::WAIT),
                ("SUCCESS", queue::SUCCESS),
                ("TIMEOUT", queue::TIMEOUT),
                ("FAILED", queue::FAILED),
                ("READY", queue::READY),
                ("FAULTED", queue::FAULTED),
            ],
        )
        .unwrap();
        w.define_u64_c("QLDX12_QUEUE_", "MAX_WAIT_NS", queue::MAX_WAIT_NS).unwrap();
        w.struct_scalars("QLDX12_QUEUE_COMMAND", size_of::<queue::QueueCommand>(), "QLDX12_QUEUE_COMMAND", |f| queue::visit_command(f)).unwrap();
        w.struct_scalars("QLDX12_QUEUE_PLAN", size_of::<queue::QueuePlan>(), "QLDX12_QUEUE_PLAN", |f| queue::visit_plan(f)).unwrap();
        w.struct_scalars("QLDX12_QUEUE_COMPLETION", size_of::<queue::QueueCompletion>(), "QLDX12_QUEUE_COMPLETION", |f| queue::visit_completion(f)).unwrap();
        w.struct_scalars("QLDX12_QUEUE_REPORT", size_of::<queue::QueueReport>(), "QLDX12_QUEUE_REPORT", |f| queue::visit_report(f)).unwrap();
        w.into_inner()
    }

    pub fn emit_resource() -> String {
        let mut w = start_std("Generated from resources.rs; private scalar bridge.");
        w.defines_u32(
            "QLDX12_",
            &[
                ("RESOURCE_VERSION", resources::VERSION),
                ("SHARED_MEMORY_REUSABLE", resources::SHARED_MEMORY_REUSABLE),
                ("BUFFER_DEFAULT", resources::DEFAULT),
                ("BUFFER_UPLOAD", resources::UPLOAD),
                ("BUFFER_READBACK", resources::READBACK),
                ("BUFFER_CAPACITY", resources::BUFFER_CAPACITY as u32),
                ("MAX_COPY_BYTES", resources::MAX_COPY_BYTES),
                ("MEMORY_DEVICE_LOCAL", resources::DEVICE_LOCAL),
                ("MEMORY_HOST_VISIBLE", resources::HOST_VISIBLE),
                ("MEMORY_HOST_COHERENT", resources::HOST_COHERENT),
                ("MEMORY_HOST_CACHED", resources::HOST_CACHED),
                ("MEMORY_UNSUPPORTED_FLAGS", resources::UNSUPPORTED_FLAGS),
            ],
        )
        .unwrap();
        w.struct_scalars("QLDX12_BUFFER_COMMAND", size_of::<resources::BufferCommand>(), "Rust/C resource", |f| resources::visit_command(f)).unwrap();
        w.struct_scalars("QLDX12_BUFFER_REQUIREMENTS", size_of::<resources::BufferRequirements>(), "Rust/C resource", |f| resources::visit_requirements(f)).unwrap();
        w.struct_scalars("QLDX12_MEMORY_CANDIDATE", size_of::<resources::MemoryCandidate>(), "Rust/C resource", |f| resources::visit_candidate(f)).unwrap();
        w.struct_scalars("QLDX12_BUFFER_RESULT", size_of::<resources::BufferResult>(), "Rust/C resource", |f| resources::visit_result(f)).unwrap();
        w.struct_scalars("QLDX12_BUFFER_SHARED_ALLOCATION", size_of::<resources::BufferSharedAllocation>(), "Rust/C resource", |f| resources::visit_shared_allocation(f)).unwrap();
        w.into_inner()
    }

    pub fn emit_native_caps() -> String {
        let mut w = start_std("Generated from direct3d12-umd/native_caps.rs.");
        w.defines_u32(
            "QLDX12_NATIVE_",
            &[
                ("CAPABILITY_STATUS_VERSION", native_caps::CAPABILITY_STATUS_VERSION),
                ("MISSING_HOST_PREREQUISITES", native_caps::MISSING_HOST_PREREQUISITES),
                ("MISSING_GUEST_DIMENSION", native_caps::MISSING_GUEST_DIMENSION),
                ("MISSING_SHADER_MODEL", native_caps::MISSING_SHADER_MODEL),
                ("MISSING_RESOURCE_BINDING", native_caps::MISSING_RESOURCE_BINDING),
                ("MISSING_RESOURCE_HEAP", native_caps::MISSING_RESOURCE_HEAP),
                ("MISSING_PUBLIC_RESOURCES", native_caps::MISSING_PUBLIC_RESOURCES),
                ("MISSING_GENERAL_COMMANDS", native_caps::MISSING_GENERAL_COMMANDS),
                ("MISSING_PUBLIC_DISPATCH", native_caps::MISSING_PUBLIC_DISPATCH),
                ("MISSING_COMPILER", native_caps::MISSING_COMPILER),
                ("MIN_PRECISION_10", native_caps::MIN_PRECISION_10),
                ("MIN_PRECISION_16", native_caps::MIN_PRECISION_16),
                ("DOUBLES", native_caps::DOUBLES),
                ("SHADER_STENCIL_REF", native_caps::SHADER_STENCIL_REF),
                ("TYPED_UAV_ADDITIONAL_FORMATS", native_caps::TYPED_UAV_ADDITIONAL_FORMATS),
                ("RASTERIZER_ORDERED_VIEWS", native_caps::RASTERIZER_ORDERED_VIEWS),
                ("SHADER_MODEL_5_1", native_caps::SHADER_MODEL_5_1),
                ("SHADER_MODEL_6_0", native_caps::SHADER_MODEL_6_0),
                ("SHADER_MODEL_6_1", native_caps::SHADER_MODEL_6_1),
                ("SHADER_MODEL_6_2", native_caps::SHADER_MODEL_6_2),
                ("SHADER_MODEL_COUNT", native_caps::IMPLEMENTED_SHADER_MODEL_COUNT),
                ("DDI_OPTIONS_VERSION", native_caps::DDI_OPTIONS_VERSION),
                ("MAX_SUPPORTED_DDI_VERSIONS", native_caps::MAX_SUPPORTED_DDI_VERSIONS as u32),
                ("RENDER_PASS_TIER_0", native_caps::RENDER_PASS_TIER_0),
                ("RENDER_PASS_TIER_1", native_caps::RENDER_PASS_TIER_1),
                ("RAYTRACING_TIER_NOT_SUPPORTED", native_caps::RAYTRACING_TIER_NOT_SUPPORTED),
                ("RAYTRACING_TIER_1_0", native_caps::RAYTRACING_TIER_1_0),
                ("RAYTRACING_TIER_1_1", native_caps::RAYTRACING_TIER_1_1),
                ("VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED", native_caps::VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED),
                ("VARIABLE_SHADING_RATE_TIER_1", native_caps::VARIABLE_SHADING_RATE_TIER_1),
                ("VARIABLE_SHADING_RATE_TIER_2", native_caps::VARIABLE_SHADING_RATE_TIER_2),
                ("MESH_SHADER_TIER_NOT_SUPPORTED", native_caps::MESH_SHADER_TIER_NOT_SUPPORTED),
                ("MESH_SHADER_TIER_1", native_caps::MESH_SHADER_TIER_1),
            ],
        )
        .unwrap();
        w.line("typedef struct QLDX12_NATIVE_CAPABILITY_STATUS {").unwrap();
        native_caps::visit_status(|name, _| {
            w.line(&format!(
                "    {} {name};",
                if name == "reserved_tail" { "uint64_t" } else { "uint32_t" }
            ))
            .unwrap();
        });
        w.line("} QLDX12_NATIVE_CAPABILITY_STATUS;").unwrap();
        native_caps::visit_status(|name, offset| {
            w.assert_offset("QLDX12_NATIVE_CAPABILITY_STATUS", name, offset, name).unwrap();
        });
        w.assert_size("QLDX12_NATIVE_CAPABILITY_STATUS", size_of::<native_caps::CapabilityStatus>(), "native capability status size").unwrap();
        w.struct_u32s(
            "QLDX12_NATIVE_D3D12_OPTIONS",
            size_of::<native_caps::D3D12OptionsCaps>(),
            "native D3D12 options caps",
            |f| native_caps::visit_d3d12_options(f),
        )
        .unwrap();
        w.into_inner()
    }

    pub fn emit_transfer() -> String {
        let mut w = start_std("Generated from transfer.rs; private copy bridge.");
        w.define_u32("QLDX12_", "TRANSFER_VERSION", transfer::VERSION).unwrap();
        w.struct_scalars("QLDX12_TRANSFER_COMMAND", size_of::<transfer::TransferCommand>(), "Rust/C transfer", |f| transfer::visit_command(f)).unwrap();
        w.struct_scalars("QLDX12_TRANSFER_PLAN", size_of::<transfer::TransferPlan>(), "Rust/C transfer", |f| transfer::visit_plan(f)).unwrap();
        w.into_inner()
    }

    pub fn emit_native_object() -> String {
        let mut w = start_std("Generated from direct3d12-umd/native_objects.rs.");
        w.defines_u32(
            "QLDX12_NATIVE_",
            &[
                ("INTERFACE_READY", native_objects::INTERFACE_READY),
                ("R0_SHARED_IMAGE_PROFILE", native_objects::R0_SHARED_IMAGE_PROFILE),
                ("R0_SHARED_RESOURCE_PROFILE", native_objects::R0_SHARED_RESOURCE_PROFILE),
                ("R0_MAPPED_RESOURCE_PROFILE", native_objects::R0_MAPPED_RESOURCE_PROFILE),
                ("R0_SCHEDULED_PROFILE", native_objects::R0_SCHEDULED_PROFILE),
                ("INTERFACE_R0", native_objects::INTERFACE_R0),
                ("VERSION_R0", native_objects::VERSION_R0),
                ("DEVICE_FLAG_DISABLE_IMPLICIT_MGPU", native_objects::DEVICE_FLAG_DISABLE_IMPLICIT_MGPU),
                ("ALLOCATOR_TYPE_DIRECT", native_objects::ALLOCATOR_TYPE_DIRECT),
                ("QUEUE_FLAG_3D", native_objects::QUEUE_FLAG_3D),
                ("QUEUE_FLAG_COMPUTE", native_objects::QUEUE_FLAG_COMPUTE),
                ("QUEUE_FLAG_COPY", native_objects::QUEUE_FLAG_COPY),
                ("KIND_DEVICE", native_objects::KIND_DEVICE),
                ("KIND_ALLOCATOR", native_objects::KIND_ALLOCATOR),
                ("KIND_HEAP", native_objects::KIND_HEAP),
                ("KIND_RESOURCE", native_objects::KIND_RESOURCE),
                ("KIND_ROOT_SIGNATURE", native_objects::KIND_ROOT_SIGNATURE),
                ("KIND_SHADER", native_objects::KIND_SHADER),
                ("KIND_FENCE", native_objects::KIND_FENCE),
                ("KIND_QUERY_HEAP", native_objects::KIND_QUERY_HEAP),
                ("KIND_COMMAND_SIGNATURE", native_objects::KIND_COMMAND_SIGNATURE),
                ("KIND_COMMAND_QUEUE", native_objects::KIND_COMMAND_QUEUE),
                ("KIND_COMMAND_LIST", native_objects::KIND_COMMAND_LIST),
                ("KIND_PIPELINE_STATE", native_objects::KIND_PIPELINE_STATE),
                ("KIND_BLEND_STATE", native_objects::KIND_BLEND_STATE),
                ("KIND_RASTERIZER_STATE", native_objects::KIND_RASTERIZER_STATE),
                ("KIND_DEPTH_STENCIL_STATE", native_objects::KIND_DEPTH_STENCIL_STATE),
                ("KIND_ELEMENT_LAYOUT", native_objects::KIND_ELEMENT_LAYOUT),
                ("STORAGE_BYTES", native_objects::STORAGE_BYTES as u32),
                ("STORAGE_ALIGNMENT", native_objects::STORAGE_ALIGNMENT as u32),
            ],
        )
        .unwrap();
        w.line("typedef struct QLDX12_NATIVE_CALLBACK_LEASE { uintptr_t device; uint64_t cookie; uintptr_t runtime; uintptr_t callback; } QLDX12_NATIVE_CALLBACK_LEASE;").unwrap();
        for (f, off) in [
            ("device", offset_of!(native_objects::CallbackLease, device)),
            ("cookie", offset_of!(native_objects::CallbackLease, cookie)),
            ("runtime", offset_of!(native_objects::CallbackLease, runtime)),
            ("callback", offset_of!(native_objects::CallbackLease, callback)),
        ] {
            w.assert_offset("QLDX12_NATIVE_CALLBACK_LEASE", f, off, f).unwrap();
        }
        w.assert_size("QLDX12_NATIVE_CALLBACK_LEASE", size_of::<native_objects::CallbackLease>(), "native callback size").unwrap();
        w.line("typedef struct QLDX12_NATIVE_EXTERNAL_CHILD { uint64_t child; uintptr_t adapter; uint64_t heap_cookie; uint64_t resource_cookie; } QLDX12_NATIVE_EXTERNAL_CHILD;").unwrap();
        for (f, off) in [
            ("child", offset_of!(native_objects::ExternalChildLease, child)),
            ("adapter", offset_of!(native_objects::ExternalChildLease, adapter)),
            ("heap_cookie", offset_of!(native_objects::ExternalChildLease, heap_cookie)),
            ("resource_cookie", offset_of!(native_objects::ExternalChildLease, resource_cookie)),
        ] {
            w.assert_offset("QLDX12_NATIVE_EXTERNAL_CHILD", f, off, f).unwrap();
        }
        w.assert_size("QLDX12_NATIVE_EXTERNAL_CHILD", size_of::<native_objects::ExternalChildLease>(), "native child size").unwrap();
        w.into_inner()
    }

    pub fn emit_native_descriptor() -> String {
        let mut w = start_std("Generated from direct3d12-umd/native_descriptors.rs.");
        w.defines_u32(
            "QLDX12_ND_",
            &[
                ("BUNDLE_VERSION", native_descriptors::BUNDLE_VERSION),
                ("INFO_VERSION", native_descriptors::INFO_VERSION),
                ("HEAP_TYPE_RESOURCE", native_descriptors::HEAP_TYPE_RESOURCE),
                ("HEAP_TYPE_SAMPLER", native_descriptors::HEAP_TYPE_SAMPLER),
                ("HEAP_SHADER_VISIBLE", native_descriptors::HEAP_SHADER_VISIBLE),
                ("HEAP_TYPE_RTV", native_descriptors::HEAP_TYPE_RTV),
                ("HEAP_TYPE_DSV", native_descriptors::HEAP_TYPE_DSV),
                ("READ_ONLY_DEPTH", native_descriptors::READ_ONLY_DEPTH),
                ("READ_ONLY_STENCIL", native_descriptors::READ_ONLY_STENCIL),
                ("HEAP_CPU_VISIBLE", native_descriptors::HEAP_CPU_VISIBLE),
                ("SINGLE_NODE_MASK", native_descriptors::SINGLE_NODE_MASK),
                ("MAX_DESCRIPTORS", native_descriptors::MAX_DESCRIPTORS),
                ("MAX_HEAPS", native_descriptors::MAX_HEAPS as u32),
                ("DESCRIPTOR_BYTES", native_descriptors::DESCRIPTOR_BYTES),
                ("VIEW_TEXTURE1D", native_descriptors::VIEW_TEXTURE1D),
                ("VIEW_TEXTURE2D", native_descriptors::VIEW_TEXTURE2D),
                ("VIEW_TEXTURE3D", native_descriptors::VIEW_TEXTURE3D),
                ("KIND_DESCRIPTOR_HEAP", native_objects::KIND_DESCRIPTOR_HEAP),
            ],
        )
        .unwrap();
        w.define_u32("QLDX12_NATIVE_", "KIND_DESCRIPTOR_HEAP", native_objects::KIND_DESCRIPTOR_HEAP).unwrap();
        w.struct_scalars("QLDX12_ND_HEAP", size_of::<native_descriptors::HeapShape>(), "native descriptor", |f| native_descriptors::visit_heap(f)).unwrap();
        w.struct_scalars("QLDX12_ND_VIEW", size_of::<native_descriptors::RtvShape>(), "native descriptor", |f| native_descriptors::visit_view(f)).unwrap();
        w.struct_scalars("QLDX12_ND_BUFFER_VIEW", size_of::<native_descriptors::BufferViewShape>(), "native descriptor", |f| native_descriptors::visit_buffer_view(f)).unwrap();
        w.struct_scalars("QLDX12_ND_SAMPLED_IMAGE", size_of::<native_descriptors::SampledImageShape>(), "native descriptor", |f| native_descriptors::visit_sampled_image(f)).unwrap();
        w.struct_scalars("QLDX12_ND_BUFFER_COUNTER", size_of::<native_descriptors::BufferCounterShape>(), "native descriptor", |f| native_descriptors::visit_buffer_counter(f)).unwrap();
        w.raw(
            "int32_t ql_dx12_native_descriptor_create_counter_buffer(uintptr_t,uint64_t,const QLDX12_ND_BUFFER_VIEW *,const QLDX12_ND_BUFFER_COUNTER *,uintptr_t);\n\
             int32_t ql_dx12_native_buffer_counter_shape(uintptr_t,uint64_t,uintptr_t,QLDX12_ND_BUFFER_COUNTER *,uint64_t *);\n\
             int32_t ql_dx12_native_descriptor_create_sampled_image(uintptr_t,uint64_t,const QLDX12_ND_SAMPLED_IMAGE *,uintptr_t);\n\
             int32_t ql_dx12_native_descriptor_create_storage_image(uintptr_t,uint64_t,const QLDX12_ND_SAMPLED_IMAGE *,uintptr_t);\n",
        ).unwrap();
        w.struct_scalars("QLDX12_ND_SAMPLER", size_of::<native_descriptors::SamplerShape>(), "native descriptor", |f| native_descriptors::visit_sampler(f)).unwrap();
        w.struct_scalars("QLDX12_ND_SAMPLER_PLAN", size_of::<native_descriptors::SamplerPlan>(), "native descriptor", |f| native_descriptors::visit_sampler_plan(f)).unwrap();
        w.struct_scalars("QLDX12_ND_INFO", size_of::<native_descriptors::DescriptorInfo>(), "native descriptor", |f| native_descriptors::visit_info(f)).unwrap();
        w.into_inner()
    }

    pub fn emit_native_image() -> String {
        let mut w = start_std("Generated from direct3d12-umd/native_images.rs.");
        let emit_color_macro = |w: &mut HeaderWriter<String>, name: &str, entries: &[native_images::formats::ColorFormat]| {
            w.line(&format!("#define {name}(X) \\")).unwrap();
            for (i, e) in entries.iter().enumerate() {
                let tail = if i + 1 == entries.len() { "" } else { " \\" };
                w.line(&format!("    X({}, {}, {}, {}, {}, {}, {}, {}){tail}", e.dxgi, e.vulkan, e.bytes, e.scalar, e.group, e.channels, e.bits, e.encoding)).unwrap();
            }
        };
        emit_color_macro(&mut w, "QLDX12_NATIVE_COLOR_FORMATS", native_images::formats::COLOR_FORMATS);
        emit_color_macro(&mut w, "QLDX12_NATIVE_BGRX_FORMATS", native_images::formats::BGRX_FORMATS);
        emit_color_macro(&mut w, "QLDX12_NATIVE_RGB32_FORMATS", native_images::formats::RGB32_FORMATS);
        w.line("#define QLDX12_NATIVE_TYPELESS_COLOR_FORMATS(X) \\").unwrap();
        for (i, &fmt) in native_images::formats::TYPELESS_COLOR_FORMATS.iter().enumerate() {
            let e = native_images::formats::color_resource_format(fmt).unwrap();
            let tail = if i + 1 == native_images::formats::TYPELESS_COLOR_FORMATS.len() { "" } else { " \\" };
            w.line(&format!("    X({}, {}, {}, {}){tail}", fmt, e.vulkan, e.bytes, e.group)).unwrap();
        }
        w.line("#define QLDX12_NATIVE_BLOCK_FORMATS(X) \\").unwrap();
        for (i, e) in native_images::formats::BLOCK_FORMATS.iter().enumerate() {
            let tail = if i + 1 == native_images::formats::BLOCK_FORMATS.len() { "" } else { " \\" };
            w.line(&format!("    X({}, {}, {}, {}){tail}", e.dxgi, e.vulkan, e.bytes, e.group)).unwrap();
        }
        w.line("#define QLDX12_NATIVE_TYPELESS_BLOCK_FORMATS(X) \\").unwrap();
        let families: Vec<_> = native_images::formats::BLOCK_FORMATS
            .iter()
            .filter(|e| native_images::formats::block_resource_format(e.group).unwrap().dxgi == e.dxgi)
            .collect();
        for (i, e) in families.iter().enumerate() {
            let tail = if i + 1 == families.len() { "" } else { " \\" };
            w.line(&format!("    X({}, {}, {}, {}){tail}", e.group, e.vulkan, e.bytes, e.group)).unwrap();
        }
        w.defines_u32(
            "QLDX12_NI_",
            &[
                ("BUNDLE_VERSION", native_images::BUNDLE_VERSION),
                ("IMAGE_VERSION", native_images::IMAGE_VERSION),
                ("IMAGE_BACKING_CAPACITY", native_images::IMAGE_BACKING_CAPACITY),
                ("IMAGE_WIDTH", native_images::IMAGE_WIDTH),
                ("IMAGE_HEIGHT", native_images::IMAGE_HEIGHT),
                ("IMAGE_DIMENSION_LIMIT", native_images::IMAGE_DIMENSION_LIMIT),
                ("IMAGE_FORMAT_RGBA16_FLOAT", native_images::IMAGE_FORMAT_RGBA16_FLOAT),
                ("IMAGE_FORMAT_RGBA16_UNORM", native_images::IMAGE_FORMAT_RGBA16_UNORM),
                ("IMAGE_FORMAT_RGB10A2", native_images::IMAGE_FORMAT_RGB10A2),
                ("IMAGE_FORMAT_D32", native_images::IMAGE_FORMAT_D32),
                ("IMAGE_FORMAT_D24S8", native_images::IMAGE_FORMAT_D24S8),
                ("IMAGE_FORMAT_D32S8", native_images::IMAGE_FORMAT_D32S8),
                ("IMAGE_FORMAT_D16", native_images::IMAGE_FORMAT_D16),
                ("IMAGE_USAGE_SAMPLED_TRANSFER", native_images::IMAGE_USAGE_SAMPLED_TRANSFER),
                ("IMAGE_USAGE_DEPTH_TRANSFER", native_images::IMAGE_USAGE_DEPTH_TRANSFER),
                ("IMAGE_RESOURCE_DEPTH_STENCIL", native_images::IMAGE_RESOURCE_DEPTH_STENCIL),
                ("IMAGE_STATE_DEPTH_WRITE", native_images::IMAGE_STATE_DEPTH_WRITE),
                ("IMAGE_STATE_DEPTH_READ", native_images::IMAGE_STATE_DEPTH_READ),
                ("IMAGE_FORMAT_R8_UNORM", native_images::IMAGE_FORMAT_R8_UNORM),
                ("IMAGE_FORMAT_RG8_UNORM", native_images::IMAGE_FORMAT_RG8_UNORM),
                ("IMAGE_FORMAT_R16_UNORM", native_images::IMAGE_FORMAT_R16_UNORM),
                ("IMAGE_FORMAT_RG16_UNORM", native_images::IMAGE_FORMAT_RG16_UNORM),
                ("IMAGE_FORMAT_RGBA8", native_images::IMAGE_FORMAT_RGBA8),
                ("IMAGE_FORMAT_BGRA8", native_images::IMAGE_FORMAT_BGRA8),
                ("IMAGE_USAGE_RENDER_TARGET_TRANSFER", native_images::IMAGE_USAGE_RENDER_TARGET_TRANSFER),
                ("IMAGE_RESOURCE_TEXTURE1D", native_images::IMAGE_RESOURCE_TEXTURE1D),
                ("IMAGE_RESOURCE_TEXTURE2D", native_images::IMAGE_RESOURCE_TEXTURE2D),
                ("IMAGE_RESOURCE_TEXTURE3D", native_images::IMAGE_RESOURCE_TEXTURE3D),
                ("IMAGE_RESOURCE_RENDER_TARGET", native_images::IMAGE_RESOURCE_RENDER_TARGET),
                ("IMAGE_RESOURCE_SIMULTANEOUS_ACCESS", native_images::IMAGE_RESOURCE_SIMULTANEOUS_ACCESS),
                ("IMAGE_STATE_RENDER_TARGET", native_images::IMAGE_STATE_RENDER_TARGET),
                ("IMAGE_LAYOUT_UNDEFINED", native_images::IMAGE_LAYOUT_UNDEFINED),
                ("IMAGE_LAYOUT_OPAQUE", native_images::IMAGE_LAYOUT_OPAQUE),
                ("IMAGE_MEMORY_L1", native_images::IMAGE_MEMORY_L1),
                ("IMAGE_CPU_NOT_AVAILABLE", native_images::IMAGE_CPU_NOT_AVAILABLE),
                ("IMAGE_HEAP_RT_DS", native_images::IMAGE_HEAP_RT_DS),
                ("IMAGE_NODE_MASK", native_images::IMAGE_NODE_MASK),
            ],
        )
        .unwrap();
        w.define_u64_c("QLDX12_NI_", "IMAGE_HEAP_ALIGNMENT", native_images::IMAGE_HEAP_ALIGNMENT).unwrap();
        w.define_u64_c("QLDX12_NI_", "IMAGE_MAX_ALLOCATION_BYTES", native_images::IMAGE_MAX_ALLOCATION_BYTES).unwrap();
        macro_rules! rec {
            ($n:literal, $t:ty, $v:path) => {
                w.struct_scalars($n, size_of::<$t>(), "native image", |f| $v(f)).unwrap();
            };
        }
        rec!("QLDX12_NATIVE_IMAGE_REQUEST", native_images::ImageRequest, native_images::visit_request);
        rec!("QLDX12_NATIVE_IMAGE_SHARED_ALLOCATION", native_images::ImageSharedAllocation, native_images::visit_shared_allocation);
        rec!("QLDX12_NATIVE_IMAGE_REQUIREMENTS", native_images::ImageRequirements, native_images::visit_backend_requirements);
        rec!("QLDX12_NATIVE_IMAGE_RESULT", native_images::ImageResult, native_images::visit_result);
        rec!("QLDX12_NI_SHAPE", native_images::ImageShape, native_images::visit_shape);
        rec!("QLDX12_NI_HEAP", native_images::HeapShape, native_images::visit_heap);
        rec!("QLDX12_NI_REQUIREMENTS", native_images::NativeRequirements, native_images::visit_requirements);
        rec!("QLDX12_NI_CREATED", native_images::Created, native_images::visit_created);
        rec!("QLDX12_NI_INFO", native_images::ImageInfo, native_images::visit_info);
        w.into_inner()
    }

    pub fn emit_native_resource() -> String {
        let mut w = start_std("Generated from direct3d12-umd/native_resources.rs.");
        w.defines_u32(
            "QLDX12_NR_",
            &[
                ("MEMORY_L0", native_resources::MEMORY_L0),
                ("MEMORY_L1", native_resources::MEMORY_L1),
                ("CPU_NOT_AVAILABLE", native_resources::CPU_NOT_AVAILABLE),
                ("CPU_WRITE_BACK", native_resources::CPU_WRITE_BACK),
                ("HEAP_BUFFERS", native_resources::HEAP_BUFFERS),
                ("HEAP_RT_DS", native_resources::HEAP_RT_DS),
                ("HEAP_NON_RT_DS", native_resources::HEAP_NON_RT_DS),
                ("RESOURCE_BUFFER", native_resources::RESOURCE_BUFFER),
                ("ROW_MAJOR", native_resources::ROW_MAJOR),
                ("COPY_DEST", native_resources::COPY_DEST),
                ("COPY_SOURCE", native_resources::COPY_SOURCE),
            ],
        )
        .unwrap();
        w.define_u64_c("QLDX12_NR_", "HEAP_ALIGNMENT", native_resources::HEAP_ALIGNMENT).unwrap();
        w.struct_scalars("QLDX12_NR_SHAPE", size_of::<native_resources::Shape>(), "native resource", |f| native_resources::visit_shape(f)).unwrap();
        w.struct_scalars("QLDX12_NR_CREATED", size_of::<native_resources::Created>(), "native resource", |f| native_resources::visit_created(f)).unwrap();
        w.struct_scalars("QLDX12_NR_EXTENT", size_of::<native_resources::Extent>(), "native resource", |f| native_resources::visit_extent(f)).unwrap();
        w.struct_scalars("QLDX12_NR_ALLOCATION_REQUIREMENTS", size_of::<native_resources::AllocationRequirements>(), "native resource", |f| native_resources::visit_allocation_requirements(f)).unwrap();
        w.struct_scalars("QLDX12_NR_REFLECTION", size_of::<native_resources::Reflection>(), "native resource", |f| native_resources::visit_reflection(f)).unwrap();
        w.into_inner()
    }

    pub fn emit_native_shader_object() -> String {
        let mut w = start_std("Generated from native_shaders.rs.");
        w.line("typedef struct { uint32_t stage, reserved; } QLDX12_NATIVE_SHADER_INFO;").unwrap();
        w.assert_size("QLDX12_NATIVE_SHADER_INFO", size_of::<native_shaders::ShaderInfo>(), "native shader info size").unwrap();
        w.defines_u32("QLDX12_", &[("ROOT_PARAMETER_LIMIT", 64), ("ROOT_WORD_LIMIT", 64)]).unwrap();
        w.raw(
            "typedef struct { uint32_t kind, register_index, space, words, visibility, offset; } QLDX12_ROOT_PARAMETER;\n\
             typedef struct { uint32_t count, words, descriptors, root_count; QLDX12_ROOT_PARAMETER parameters[64]; uint8_t table_parameter[64]; uint16_t range_counts[64]; uint32_t static_samplers[64][13]; } QLDX12_ROOT_PLAN;\n",
        ).unwrap();
        w.assert_size("QLDX12_ROOT_PARAMETER", size_of::<native_shaders::RootParameter>(), "root parameter ABI").unwrap();
        w.assert_size("QLDX12_ROOT_PLAN", size_of::<native_shaders::RootPlan>(), "root plan ABI").unwrap();
        for (f, off) in [
            ("kind", offset_of!(native_shaders::RootParameter, kind)),
            ("register_index", offset_of!(native_shaders::RootParameter, register)),
            ("space", offset_of!(native_shaders::RootParameter, space)),
            ("words", offset_of!(native_shaders::RootParameter, words)),
            ("visibility", offset_of!(native_shaders::RootParameter, visibility)),
            ("offset", offset_of!(native_shaders::RootParameter, offset)),
        ] {
            w.assert_offset("QLDX12_ROOT_PARAMETER", f, off, "root parameter field").unwrap();
        }
        w.assert_offset("QLDX12_ROOT_PLAN", "parameters", offset_of!(native_shaders::RootPlan, parameters), "root array offset").unwrap();
        w.line("typedef struct { uint32_t root,kind,register_index,space,count,offset,visibility,sampler[13]; } QLDX12_WIDE_ROOT_ENTRY;").unwrap();
        w.assert_size("QLDX12_WIDE_ROOT_ENTRY", size_of::<native_shaders::wide_roots::Entry>(), "wide root entry size").unwrap();
        for (f, off) in [
            ("root", offset_of!(native_shaders::wide_roots::Entry, root)),
            ("kind", offset_of!(native_shaders::wide_roots::Entry, kind)),
            ("register_index", offset_of!(native_shaders::wide_roots::Entry, register)),
            ("space", offset_of!(native_shaders::wide_roots::Entry, space)),
            ("count", offset_of!(native_shaders::wide_roots::Entry, count)),
            ("offset", offset_of!(native_shaders::wide_roots::Entry, offset)),
            ("visibility", offset_of!(native_shaders::wide_roots::Entry, visibility)),
            ("sampler", offset_of!(native_shaders::wide_roots::Entry, sampler)),
        ] {
            w.assert_offset("QLDX12_WIDE_ROOT_ENTRY", f, off, "wide root entry field").unwrap();
        }
        w.define_u32("QLDX12_", "SUPPORTED_ROOT_FLAGS", native_shaders::SUPPORTED_ROOT_FLAGS).unwrap();
        w.defines_u32(
            "QLDX12_NS_",
            &[
                ("BUNDLE_VERSION", native_shaders::BUNDLE_VERSION),
                ("PIXEL_BUNDLE_VERSION", native_shaders::PIXEL_BUNDLE_VERSION),
                ("STAGE_VERTEX", native_shaders::STAGE_VERTEX),
                ("STAGE_PIXEL", native_shaders::STAGE_PIXEL),
                ("STAGE_COMPUTE", native_shaders::STAGE_COMPUTE),
                ("STAGE_GEOMETRY", native_shaders::STAGE_GEOMETRY),
                ("STAGE_HULL", native_shaders::STAGE_HULL),
                ("STAGE_DOMAIN", native_shaders::STAGE_DOMAIN),
            ],
        )
        .unwrap();
        w.into_inner()
    }

    pub fn emit_native_transfer() -> String {
        let mut w = start_std("Generated from native_transfer.rs; private ownership bridge only.");
        w.struct_scalars(
            "QLDX12_NATIVE_TRANSFER_RESULT",
            size_of::<native_transfer::TransferResult>(),
            "Rust/C native transfer",
            |f| native_transfer::visit_result(f),
        )
        .unwrap();
        w.define_u32("QLDX12_", "NATIVE_COPY_BATCH_LIMIT", native_transfer::COPY_BATCH_LIMIT).unwrap();
        w.into_inner()
    }

    pub fn emit_native_command() -> String {
        let mut w = start_std("Generated from native_commands.rs.");
        let map_nc = |_: &str, kind: &str| -> (&'static str, &'static str) {
            match kind {
                "f32" => ("float", ""),
                "u32" => ("uint32_t", ""),
                "u64" => ("uint64_t", ""),
                "i32" => ("int32_t", ""),
                "DirectState" => ("QLDX12_NC_DIRECT_STATE", ""),
                "DirectStateArray" => ("QLDX12_NC_DIRECT_STATE", "[16]"),
                "RasterArrays" => ("QLDX12_NC_RASTER_ARRAYS", ""),
                "DrawArguments" => ("QLDX12_NC_DRAW_ARGUMENTS", ""),
                "IndexedWork" => ("QLDX12_NC_INDEXED_WORK", ""),
                "QueryWork" => ("QLDX12_NC_QUERY_WORK", ""),
                "IndirectWork" => ("QLDX12_NC_INDIRECT_WORK", ""),
                "BufferFillWork" => ("QLDX12_NC_BUFFER_FILL_WORK", ""),
                "BufferCopyWork" => ("QLDX12_NC_BUFFER_COPY_WORK", ""),
                "RenderTargetWork" => ("QLDX12_NC_RENDER_TARGET_WORK", ""),
                "TextureTransferWork" => ("QLDX12_NC_TEXTURE_TRANSFER_WORK", ""),
                "ImageCopyWork" => ("QLDX12_NC_IMAGE_COPY_WORK", ""),
                "ImageResolveWork" => ("QLDX12_NC_IMAGE_RESOLVE_WORK", ""),
                "ImageBlitWork" => ("QLDX12_NC_IMAGE_BLIT_WORK", ""),
                "ImageBlitInput" => ("QLDX12_NC_IMAGE_BLIT_INPUT", ""),
                "ImageRegionWork" => ("QLDX12_NC_IMAGE_REGION_WORK", ""),
                "ImageRegionInput" => ("QLDX12_NC_IMAGE_REGION_INPUT", ""),
                "ImageReadbackFootprint" => ("QLDX12_NC_IMAGE_READBACK_FOOTPRINT", ""),
                "ImageClearWork" => ("QLDX12_NC_IMAGE_CLEAR_WORK", ""),
                "DispatchArguments" => ("QLDX12_NC_DISPATCH_ARGUMENTS", ""),
                "BlendConstants" => ("QLDX12_NC_BLEND_CONSTANTS", ""),
                "RootConstants" => ("QLDX12_NC_ROOT_CONSTANTS", ""),
                "ClearRectArray" => ("QLDX12_NC_CLEAR_RECT", "[QLDX12_NC_CLEAR_RECT_LIMIT]"),
                "TargetOwnerArray" => ("uint64_t", "[7]"),
                "StreamOutputArray" => ("QLDX12_NC_STREAM_OUTPUT_WORK", "[4]"),
                _ => panic!("unexpected native command scalar type"),
            }
        };
        w.defines_u32(
            "QLDX12_NC_",
            &[
                ("PREDICATE_SET", native_commands::PREDICATE_SET),
                ("QUERY_TIMESTAMP", native_commands::QUERY_TIMESTAMP),
                ("QUERY_BEGIN", native_commands::QUERY_BEGIN),
                ("QUERY_END", native_commands::QUERY_END),
                ("QUERY_RESOLVE", native_commands::QUERY_RESOLVE),
                ("INDIRECT_DRAW", native_commands::INDIRECT_DRAW),
                ("INDIRECT_INDEXED_DRAW", native_commands::INDIRECT_INDEXED_DRAW),
                ("BUFFER_UAV_CLEAR", native_commands::BUFFER_UAV_CLEAR),
                ("IMAGE_UAV_CLEAR", native_commands::IMAGE_UAV_CLEAR),
                ("COMPUTE_DISPATCH", native_commands::COMPUTE_DISPATCH),
                ("BUFFER_COPY", native_commands::BUFFER_COPY),
                ("ATTACHMENT_CLEAR", native_commands::ATTACHMENT_CLEAR),
                ("TEXTURE_TRANSFER", native_commands::TEXTURE_TRANSFER),
                ("IMAGE_COPY", native_commands::IMAGE_COPY),
                ("IMAGE_RESOLVE", native_commands::IMAGE_RESOLVE),
                ("IMAGE_REGION_COPY", native_commands::IMAGE_REGION_COPY),
                ("IMAGE_BLIT", native_commands::IMAGE_BLIT),
                ("HISTORY_MARKER", native_commands::HISTORY_MARKER),
                ("MEMORY_BARRIER", native_commands::MEMORY_BARRIER),
                ("DISPATCH_GROUP_LIMIT", native_commands::DISPATCH_GROUP_LIMIT),
                ("COMPUTE_STREAM_LIMIT", native_commands::COMPUTE_STREAM_LIMIT as u32),
                ("BUNDLE_VERSION", native_commands::BUNDLE_VERSION),
                ("DRAW_BUNDLE_VERSION", native_commands::DRAW_BUNDLE_VERSION),
                ("DRAW_VERTEX_COUNT", native_commands::DRAW_VERTEX_COUNT),
                ("DRAW_INSTANCE_COUNT", native_commands::DRAW_INSTANCE_COUNT),
                ("RENDER_TARGET_BUNDLE_VERSION", native_commands::RENDER_TARGET_BUNDLE_VERSION),
                ("RENDER_TARGET_BIND", native_commands::RENDER_TARGET_BIND),
                ("RENDER_TARGET_CLEAR", native_commands::RENDER_TARGET_CLEAR),
                ("RENDER_TARGET_DEPTH_CLEAR", native_commands::RENDER_TARGET_DEPTH_CLEAR),
                ("RENDER_TARGET_STENCIL_CLEAR", native_commands::RENDER_TARGET_STENCIL_CLEAR),
                ("IMAGE_COPY_ROW_ALIGNMENT", native_commands::IMAGE_COPY_ROW_ALIGNMENT),
                ("IMAGE_COPY_DEPTH", native_commands::IMAGE_COPY_DEPTH),
                ("RENDER_TARGET_CLEAR_RECTS", native_commands::RENDER_TARGET_CLEAR_RECTS),
                ("CLEAR_RECT_LIMIT", native_commands::CLEAR_RECT_LIMIT),
                ("DIRECT_BUNDLE_VERSION", native_commands::DIRECT_BUNDLE_VERSION),
                ("DIRECT_TOPOLOGY_TRIANGLELIST", native_commands::DIRECT_TOPOLOGY_TRIANGLELIST),
                ("DIRECT_VIEWPORT_FLOOR_BOUND", native_commands::DIRECT_VIEWPORT_FLOOR_BOUND),
                ("COMPUTE_BUNDLE_VERSION", native_commands::COMPUTE_BUNDLE_VERSION),
                ("COMPLETION_VERSION", native_commands::COMPLETION_VERSION),
                ("IDLE", native_commands::IDLE),
                ("PENDING", native_commands::PENDING),
                ("COMPLETE", native_commands::COMPLETE),
                ("RECORDING_INFO_VERSION", native_commands::RECORDING_INFO_VERSION),
            ],
        )
        .unwrap();
        w.struct_typed(
            "QLDX12_NATIVE_HISTORY_MARKER",
            size_of::<native_commands::NativeHistoryMarker>(),
            "render-target",
            map_nc,
            |f| {
                f("runtime_list", "u64", offset_of!(native_commands::NativeHistoryMarker, runtime_list));
                f("sequence", "u64", offset_of!(native_commands::NativeHistoryMarker, sequence));
            },
        )
        .unwrap();
        macro_rules! nc {
            ($n:literal, $t:ty, $v:path) => {
                w.struct_typed($n, size_of::<$t>(), "render-target", map_nc, |f| $v(f)).unwrap();
            };
        }
        nc!("QLDX12_NC_INDEXED_WORK", native_commands::IndexedWork, native_commands::visit_indexed_work);
        nc!("QLDX12_NC_DISPATCH_ARGUMENTS", native_commands::DispatchArguments, native_commands::visit_dispatch_arguments);
        nc!("QLDX12_NC_BLEND_CONSTANTS", native_commands::BlendConstants, native_commands::visit_blend_constants);
        w.raw(
            "typedef struct { uint32_t words, values[64]; uint64_t cbv_head;uint32_t cbv_count,cbv_reserved; } QLDX12_NC_ROOT_CONSTANTS;\n\
             typedef struct {uint64_t buffer_token;uintptr_t view_owner;uint64_t offset,bytes;uint32_t parameter,word_offset,required_bytes,kind,format,mapping;} QLDX12_NC_CBV_WORK;\n",
        ).unwrap();
        w.assert_size("QLDX12_NC_ROOT_CONSTANTS", size_of::<native_commands::RootConstants>(), "root constant payload").unwrap();
        for (f, off) in [
            ("values", offset_of!(native_commands::RootConstants, values)),
            ("cbv_head", offset_of!(native_commands::RootConstants, cbv_head)),
            ("cbv_count", offset_of!(native_commands::RootConstants, cbv_count)),
            ("cbv_reserved", offset_of!(native_commands::RootConstants, cbv_reserved)),
        ] {
            w.assert_offset("QLDX12_NC_ROOT_CONSTANTS", f, off, "root CBV field").unwrap();
        }
        w.assert_size("QLDX12_NC_CBV_WORK", size_of::<native_commands::CbvWork>(), "CBV work ABI").unwrap();
        for (f, off) in [
            ("format", offset_of!(native_commands::CbvWork, format)),
            ("mapping", offset_of!(native_commands::CbvWork, mapping)),
            ("buffer_token", offset_of!(native_commands::CbvWork, buffer_token)),
            ("view_owner", offset_of!(native_commands::CbvWork, view_owner)),
            ("offset", offset_of!(native_commands::CbvWork, offset)),
            ("bytes", offset_of!(native_commands::CbvWork, bytes)),
            ("parameter", offset_of!(native_commands::CbvWork, parameter)),
            ("word_offset", offset_of!(native_commands::CbvWork, word_offset)),
            ("required_bytes", offset_of!(native_commands::CbvWork, required_bytes)),
            ("kind", offset_of!(native_commands::CbvWork, kind)),
        ] {
            w.assert_offset("QLDX12_NC_CBV_WORK", f, off, "CBV work field").unwrap();
        }
        nc!("QLDX12_NC_DRAW_ARGUMENTS", native_commands::DrawArguments, native_commands::visit_draw_arguments);
        w.line("typedef struct { uint32_t version, bytes, state, reserved; uint64_t submitted, completed; } QLDX12_NC_COMPLETION;").unwrap();
        w.assert_size("QLDX12_NC_COMPLETION", size_of::<native_commands::Completion>(), "native completion size").unwrap();
        for (f, off) in [
            ("version", offset_of!(native_commands::Completion, version)),
            ("bytes", offset_of!(native_commands::Completion, bytes)),
            ("state", offset_of!(native_commands::Completion, state)),
            ("reserved", offset_of!(native_commands::Completion, reserved)),
            ("submitted", offset_of!(native_commands::Completion, submitted)),
            ("completed", offset_of!(native_commands::Completion, completed)),
        ] {
            w.assert_offset("QLDX12_NC_COMPLETION", f, off, "native completion").unwrap();
        }
        w.line("typedef struct { uint32_t version, bytes, recording, reserved; uint64_t generation, id; } QLDX12_NC_RECORDING_INFO;").unwrap();
        w.assert_size("QLDX12_NC_RECORDING_INFO", size_of::<native_commands::RecordingInfo>(), "native recording size").unwrap();
        native_commands::visit_recording_info(|f, _, off| w.assert_offset("QLDX12_NC_RECORDING_INFO", f, off, "native recording").unwrap());
        nc!("QLDX12_NC_DIRECT_STATE", native_commands::DirectState, native_commands::visit_direct_state);
        nc!("QLDX12_NC_CLEAR_COLOR", native_commands::ClearColor, native_commands::visit_clear_color);
        nc!("QLDX12_NC_CLEAR_RECT", native_commands::ClearRect, native_commands::visit_clear_rect);
        nc!("QLDX12_NC_RENDER_TARGET_WORK", native_commands::RenderTargetWork, native_commands::visit_render_target_work);
        nc!("QLDX12_NC_IMAGE_READBACK_FOOTPRINT", native_commands::ImageReadbackFootprint, native_commands::visit_image_readback_footprint);
        nc!("QLDX12_NC_IMAGE_UPLOAD_FOOTPRINT", native_commands::ImageUploadFootprint, native_commands::visit_image_upload_footprint);
        nc!("QLDX12_NC_TEXTURE_COPY_REGION", native_commands::TextureCopyRegion, native_commands::visit_texture_copy_region);
        nc!("QLDX12_NC_STREAM_OUTPUT_VIEW", native_commands::StreamOutputView, native_commands::visit_stream_output_view);
        nc!("QLDX12_NC_STREAM_OUTPUT_WORK", native_commands::StreamOutputWork, native_commands::visit_stream_output_work);
        nc!("QLDX12_NC_VERTEX_VIEW_INPUT", native_commands::VertexViewInput, native_commands::visit_vertex_view_input);
        nc!("QLDX12_NC_VERTEX_WORK", native_commands::VertexWork, native_commands::visit_vertex_work);
        nc!("QLDX12_NC_QUERY_WORK", native_commands::QueryWork, native_commands::visit_query_work);
        nc!("QLDX12_NC_INDIRECT_WORK", native_commands::IndirectWork, native_commands::visit_indirect_work);
        nc!("QLDX12_NC_BUFFER_FILL_WORK", native_commands::BufferFillWork, native_commands::visit_buffer_fill_work);
        nc!("QLDX12_NC_BUFFER_COPY_WORK", native_commands::BufferCopyWork, native_commands::visit_buffer_copy_work);
        nc!("QLDX12_NC_IMAGE_CLEAR_WORK", native_commands::ImageClearWork, native_commands::visit_image_clear_work);
        nc!("QLDX12_NC_IMAGE_BLIT_INPUT", native_commands::ImageBlitInput, native_commands::visit_image_blit_input);
        nc!("QLDX12_NC_IMAGE_BLIT_WORK", native_commands::ImageBlitWork, native_commands::visit_image_blit_work);
        nc!("QLDX12_NC_IMAGE_REGION_INPUT", native_commands::ImageRegionInput, native_commands::visit_image_region_copy);
        nc!("QLDX12_NC_IMAGE_REGION_WORK", native_commands::ImageRegionWork, native_commands::visit_image_region_work);
        nc!("QLDX12_NC_TEXTURE_TRANSFER_WORK", native_commands::TextureTransferWork, native_commands::visit_texture_transfer_work);
        nc!("QLDX12_NC_IMAGE_COPY_WORK", native_commands::ImageCopyWork, native_commands::visit_image_copy_work);
        nc!("QLDX12_NC_IMAGE_RESOLVE_WORK", native_commands::ImageResolveWork, native_commands::visit_image_resolve_work);
        nc!("QLDX12_NC_RASTER_ARRAYS", native_commands::RasterArrays, native_commands::visit_raster_arrays);
        nc!("QLDX12_NC_GRAPHICS_WORK", native_commands::GraphicsWork, native_commands::visit_graphics_work);
        w.into_inner()
    }

    pub fn emit_native_fixed_state() -> String {
        let mut w = start_std("Generated from native_fixed_states.rs.");
        w.defines_u32(
            "QLDX12_NF_",
            &[
                ("BUNDLE_VERSION", native_fixed_states::BUNDLE_VERSION),
                ("BLEND_ENABLED", native_fixed_states::BLEND_ENABLED),
                ("BLEND_SRC_COLOR_SHIFT", native_fixed_states::BLEND_SRC_COLOR_SHIFT),
                ("BLEND_DST_COLOR_SHIFT", native_fixed_states::BLEND_DST_COLOR_SHIFT),
                ("BLEND_SRC_ALPHA_SHIFT", native_fixed_states::BLEND_SRC_ALPHA_SHIFT),
                ("BLEND_DST_ALPHA_SHIFT", native_fixed_states::BLEND_DST_ALPHA_SHIFT),
                ("BLEND_COLOR_OP_SHIFT", native_fixed_states::BLEND_COLOR_OP_SHIFT),
                ("BLEND_ALPHA_OP_SHIFT", native_fixed_states::BLEND_ALPHA_OP_SHIFT),
                ("STENCIL_ENABLE", native_fixed_states::STENCIL_ENABLE),
                ("STENCIL_FRONT_ENABLE", native_fixed_states::STENCIL_FRONT_ENABLE),
                ("STENCIL_BACK_ENABLE", native_fixed_states::STENCIL_BACK_ENABLE),
                ("STENCIL_READ_SHIFT", native_fixed_states::STENCIL_READ_SHIFT),
                ("STENCIL_WRITE_SHIFT", native_fixed_states::STENCIL_WRITE_SHIFT),
                ("STENCIL_FRONT_SHIFT", native_fixed_states::STENCIL_FRONT_SHIFT),
                ("STENCIL_BACK_SHIFT", native_fixed_states::STENCIL_BACK_SHIFT),
                ("STENCIL_BITS", native_fixed_states::STENCIL_BITS),
                ("DEPTH_ENABLE", native_fixed_states::DEPTH_ENABLE),
                ("DEPTH_WRITE", native_fixed_states::DEPTH_WRITE),
                ("DEPTH_COMPARE_SHIFT", native_fixed_states::DEPTH_COMPARE_SHIFT),
                ("DEPTH_COMPARE_MASK", native_fixed_states::DEPTH_COMPARE_MASK),
                ("RGBA_WRITE_MASK", native_fixed_states::RGBA_WRITE_MASK),
                ("RASTER_DEPTH_CLIP", native_fixed_states::RASTER_DEPTH_CLIP),
                ("RASTER_SCISSOR", native_fixed_states::RASTER_SCISSOR),
                ("RASTER_CULL_FRONT", native_fixed_states::RASTER_CULL_FRONT),
                ("RASTER_CULL_BACK", native_fixed_states::RASTER_CULL_BACK),
                ("RASTER_FRONT_CCW", native_fixed_states::RASTER_FRONT_CCW),
                ("RASTER_WIREFRAME", native_fixed_states::RASTER_WIREFRAME),
                ("RASTER_CULL_MASK", native_fixed_states::RASTER_CULL_MASK),
                ("RASTER_FORCED_SAMPLE_SHIFT", native_fixed_states::RASTER_FORCED_SAMPLE_SHIFT),
                ("RASTER_FORCED_SAMPLE_MASK", native_fixed_states::RASTER_FORCED_SAMPLE_MASK),
                ("RASTER_ALLOWED_FLAGS", native_fixed_states::RASTER_ALLOWED_FLAGS),
                ("RASTER_SUPPORTED_FLAGS", native_fixed_states::RASTER_SUPPORTED_FLAGS),
                ("DEPTH_STENCIL_DISABLED", native_fixed_states::DEPTH_STENCIL_DISABLED),
                ("INPUT_ELEMENTS_EMPTY", native_fixed_states::INPUT_ELEMENTS_EMPTY),
                ("RENDER_TARGET_LIMIT", native_fixed_states::RENDER_TARGET_LIMIT as u32),
                ("VERTEX_ELEMENT_LIMIT", native_fixed_states::VERTEX_ELEMENT_LIMIT as u32),
                ("VERTEX_SLOT_LIMIT", native_fixed_states::VERTEX_SLOT_LIMIT as u32),
            ],
        )
        .unwrap();
        w.struct_u32s("QLDX12_NATIVE_BLEND_PLAN", size_of::<native_fixed_states::BlendPlan>(), "blend plan", |f| native_fixed_states::visit_blend_plan(f)).unwrap();
        w.line("typedef struct QLDX12_NATIVE_MRT_PLAN {uint32_t count;uint32_t formats[QLDX12_NF_RENDER_TARGET_LIMIT];QLDX12_NATIVE_BLEND_PLAN blends[QLDX12_NF_RENDER_TARGET_LIMIT];} QLDX12_NATIVE_MRT_PLAN;").unwrap();
        w.assert_size("QLDX12_NATIVE_MRT_PLAN", size_of::<native_fixed_states::MrtPlan>(), "MRT plan size").unwrap();
        for (f, off) in [
            ("count", offset_of!(native_fixed_states::MrtPlan, count)),
            ("formats", offset_of!(native_fixed_states::MrtPlan, formats)),
            ("blends", offset_of!(native_fixed_states::MrtPlan, blends)),
        ] {
            w.assert_offset("QLDX12_NATIVE_MRT_PLAN", f, off, "MRT member").unwrap();
        }
        w.line("typedef struct QLDX12_NATIVE_FIXED_PLAN { uint32_t rgba_write_mask; uint32_t raster_flags; uint64_t depth_stencil_flags; uint32_t input_elements; int32_t depth_bias; float depth_bias_clamp; float slope_scaled_depth_bias; } QLDX12_NATIVE_FIXED_PLAN;").unwrap();
        native_fixed_states::visit_fixed_plan(|f, off| w.assert_offset("QLDX12_NATIVE_FIXED_PLAN", f, off, "fixed plan").unwrap());
        w.assert_size("QLDX12_NATIVE_FIXED_PLAN", size_of::<native_fixed_states::FixedPlan>(), "fixed plan size").unwrap();
        w.raw(
            "typedef struct QLDX12_NATIVE_VERTEX_ELEMENT { uint32_t slot,offset,format,input_class,step,reg; } QLDX12_NATIVE_VERTEX_ELEMENT;\n\
             typedef struct QLDX12_NATIVE_INPUT_LAYOUT {uint32_t count; QLDX12_NATIVE_VERTEX_ELEMENT elements[QLDX12_NF_VERTEX_ELEMENT_LIMIT];} QLDX12_NATIVE_INPUT_LAYOUT;\n",
        ).unwrap();
        w.assert_size("QLDX12_NATIVE_VERTEX_ELEMENT", size_of::<native_fixed_states::VertexElement>(), "Rust vertex element layout").unwrap();
        w.assert_size("QLDX12_NATIVE_INPUT_LAYOUT", size_of::<native_fixed_states::InputLayoutPlan>(), "Rust input layout snapshot").unwrap();
        for (f, off) in [
            ("slot", offset_of!(native_fixed_states::VertexElement, slot)),
            ("offset", offset_of!(native_fixed_states::VertexElement, offset)),
            ("format", offset_of!(native_fixed_states::VertexElement, format)),
            ("input_class", offset_of!(native_fixed_states::VertexElement, class)),
            ("step", offset_of!(native_fixed_states::VertexElement, step)),
            ("reg", offset_of!(native_fixed_states::VertexElement, register)),
        ] {
            w.assert_offset("QLDX12_NATIVE_VERTEX_ELEMENT", f, off, "Rust vertex element member").unwrap();
        }
        w.assert_offset("QLDX12_NATIVE_INPUT_LAYOUT", "elements", offset_of!(native_fixed_states::InputLayoutPlan, elements), "Rust element array offset").unwrap();
        w.into_inner()
    }

    pub fn emit_native_pipeline() -> String {
        let mut w = start_std("Generated from native_pipelines.rs.");
        w.defines_u32(
            "QLDX12_NP_",
            &[
                ("BUNDLE_VERSION", native_pipelines::BUNDLE_VERSION),
                ("GRAPHICS_BUNDLE_VERSION", native_pipelines::GRAPHICS_BUNDLE_VERSION),
                ("RGBA8_UNORM", native_pipelines::RGBA8_UNORM),
                ("TOPOLOGY_TRIANGLE", native_pipelines::TOPOLOGY_TRIANGLE),
                ("STRIP_CUT_DISABLED", native_pipelines::STRIP_CUT_DISABLED),
                ("FORMAT_UNKNOWN", native_pipelines::FORMAT_UNKNOWN),
                ("SAMPLE_MASK_ALL", native_pipelines::SAMPLE_MASK_ALL),
                ("SINGLE_NODE_MASK", native_pipelines::SINGLE_NODE_MASK),
                ("GRAPHICS_STATE_ABSENT", native_pipelines::GRAPHICS_STATE_ABSENT),
            ],
        )
        .unwrap();
        w.struct_typed(
            "QLDX12_NATIVE_GRAPHICS_REQUEST",
            size_of::<native_pipelines::GraphicsRequest>(),
            "graphics request",
            |_, kind| match kind {
                "formats7" => ("uint32_t", "[7]"),
                "usize" => ("uintptr_t", ""),
                "u64" => ("uint64_t", ""),
                "u32" => ("uint32_t", ""),
                _ => panic!("unexpected graphics request field type"),
            },
            |f| native_pipelines::visit_graphics_request(f),
        )
        .unwrap();
        w.into_inner()
    }

    pub fn emit_native_fence() -> String {
        let mut w = HeaderWriter::new(String::new());
        w.pragma_once("Generated native fence constants; genuine DDI layouts remain in WDK.").unwrap();
        w.defines_u32(
            "QLDX12_NATIVE_FENCE_",
            &[
                ("BUNDLE_VERSION", native_fences::BUNDLE_VERSION),
                ("COMPLETION_BUNDLE_VERSION", native_fences::COMPLETION_BUNDLE_VERSION),
                ("CAPACITY", native_fences::FENCE_CAPACITY as u32),
            ],
        )
        .unwrap();
        w.into_inner()
    }

    pub fn emit_all(out_dir: &Path) -> io::Result<()> {
        let mut adapter_h = String::new();
        lightning_contracts::header_emit::emit_graphics_adapter_h(&mut adapter_h)
            .map_err(io::Error::other)?;
        write_if_changed(&out_dir.join("graphics_adapter.h"), &adapter_h)?;
        for (file, content) in [
            ("backend_contract.h", emit_backend()),
            ("requirements_contract.h", emit_requirements()),
            ("device_contract.h", emit_device()),
            ("queue_contract.h", emit_queue()),
            ("resource_contract.h", emit_resource()),
            ("native_caps_contract.h", emit_native_caps()),
            ("transfer_contract.h", emit_transfer()),
            ("native_object_contract.h", emit_native_object()),
            ("shader_contract.h", emit_shader()),
            ("native_descriptor_contract.h", emit_native_descriptor()),
            ("native_image_contract.h", emit_native_image()),
            ("native_resource_contract.h", emit_native_resource()),
            ("native_shader_object_contract.h", emit_native_shader_object()),
            ("shader_native_contract.h", emit_shader_native()),
            ("native_transfer_contract.h", emit_native_transfer()),
            ("native_command_contract.h", emit_native_command()),
            ("native_fixed_state_contract.h", emit_native_fixed_state()),
            ("native_pipeline_contract.h", emit_native_pipeline()),
            ("native_fence_contract.h", emit_native_fence()),
        ] {
            write_if_changed(&out_dir.join(file), &content)?;
        }
        Ok(())
    }
}

fn write_if_changed(path: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(path).ok().as_deref() != Some(text) {
        fs::write(path, text)?;
    }
    Ok(())
}

#[cfg(not(shader_staging))]
fn emit_blit_shaders(source_dir: &Path) -> io::Result<()> {
    use std::process::Command;
    let temp = env::temp_dir().join(format!("ql-blit-shaders-{}", std::process::id()));
    fs::create_dir_all(&temp)?;
    let mut output = String::from(
        "/* Generated by emit-dx12-headers blit-shaders with glslc; Vulkan 1.2 SPIR-V. */\n\
         #pragma once\n\
         #include <stdint.h>\n",
    );
    let specs: &[(&str, &str, &str, &[&str])] = &[
        ("vertex", "vertex", "vert", &[]),
        ("pixel", "pixel", "frag", &["-DQL_MULTISAMPLE=0"]),
        ("pixel_ms", "pixel", "frag", &["-DQL_MULTISAMPLE=1"]),
    ];
    let result = (|| -> io::Result<()> {
        for &(name, src, stage, defines) in specs {
            let spv = temp.join(format!("{name}.spv"));
            let status = Command::new("glslc")
                .args(["--target-env=vulkan1.2", "-O"])
                .arg(format!("-fshader-stage={stage}"))
                .args(defines)
                .arg(source_dir.join(format!("backend_blit_{src}.inc")))
                .arg("-o")
                .arg(&spv)
                .status()?;
            if !status.success() {
                return Err(io::Error::other(format!("glslc failed for {name}: {status}")));
            }
            let data = fs::read(&spv)?;
            if data.len() % 4 != 0 {
                return Err(io::Error::other("non-word-aligned SPIR-V output"));
            }
            output.push_str(&format!("static const uint32_t ql_blit_{name}[]={{\n"));
            let words: Vec<u32> = data
                .chunks_exact(4)
                .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
                .collect();
            for chunk in words.chunks(8) {
                for w in chunk {
                    output.push_str(&format!("0x{w:08x}u,"));
                }
                output.push('\n');
            }
            output.push_str("};\n");
        }
        write_if_changed(&source_dir.join("backend_blit_spirv.h"), &output)
    })();
    let _ = fs::remove_dir_all(&temp);
    result
}

fn main() -> io::Result<()> {
    let first = env::args()
        .nth(1)
        .ok_or_else(|| io::Error::other("usage: emit-dx12-headers <OUTPUT_DIR | blit-shaders [SRC_DIR]>"))?;
    #[cfg(not(shader_staging))]
    if first == "blit-shaders" {
        let dir = env::args().nth(2).unwrap_or_else(|| ".".to_string());
        return emit_blit_shaders(Path::new(&dir));
    }
    let out_dir = Path::new(&first);
    fs::create_dir_all(out_dir)?;
    #[cfg(shader_staging)]
    {
        write_if_changed(&out_dir.join("shader_contract.h"), &emit_shader())?;
        write_if_changed(&out_dir.join("shader_native_contract.h"), &emit_shader_native())?;
        Ok(())
    }
    #[cfg(not(shader_staging))]
    {
        full::emit_all(out_dir)
    }
}
