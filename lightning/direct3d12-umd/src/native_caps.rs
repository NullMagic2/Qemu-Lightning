//! Module: lightning.direct3d12_umd.native_caps
//! Purpose: Intersect implemented native shader features with physical evidence.
//! Created: 2026-10-24
//! Architecture: Rust owns native capability policy. The C shim alone owns genuine
//! WDK shader capability structures and the runtime shader-model pointer protocol.
//! Backend creation is independent and cannot grant untranslated D3D capabilities.

use crate::backend_contract::BackendSnapshot;
use crate::device;
use crate::requirements::{Evidence, ExtensionFlags};

pub const MIN_PRECISION_10: u32 = 1 << 0;
pub const MIN_PRECISION_16: u32 = 1 << 1;
pub const DOUBLES: u32 = 1 << 2;
pub const SHADER_STENCIL_REF: u32 = 1 << 3;
pub const TYPED_UAV_ADDITIONAL_FORMATS: u32 = 1 << 4;
pub const RASTERIZER_ORDERED_VIEWS: u32 = 1 << 5;
pub const KNOWN_SHADER_FEATURES: u32 = MIN_PRECISION_10
    | MIN_PRECISION_16
    | DOUBLES
    | SHADER_STENCIL_REF
    | TYPED_UAV_ADDITIONAL_FORMATS
    | RASTERIZER_ORDERED_VIEWS;

// Official WDK D3D12DDI_SHADER_MODEL enum values supported by the pinned
// Vulkan 1.3 + vkd3d-proton v2.14 (dxil-spirv) shader translation path.
pub const SHADER_MODEL_5_1: u32 = 0x0005_0015;
pub const SHADER_MODEL_6_0: u32 = 0x0006_0005;
pub const SHADER_MODEL_6_1: u32 = 0x0006_0015;
pub const SHADER_MODEL_6_2: u32 = 0x0006_0025;
pub const IMPLEMENTED_SHADER_MODELS: [u32; 4] = [
    SHADER_MODEL_5_1,
    SHADER_MODEL_6_0,
    SHADER_MODEL_6_1,
    SHADER_MODEL_6_2,
];

// Full SM 5.0/5.1 (DXBC) and SM 6.0/6.1/6.2 (DXIL via dxil-spirv) translation
// across VS/PS/GS/HS/DS/CS is implemented through the pinned native shader
// compiler. Optional shader features below are enabled strictly when
// intersected with verified physical host Vulkan 1.3 / extension support:
// - DOUBLES: shaderFloat64
// - MIN_PRECISION_10 & MIN_PRECISION_16: shaderFloat16 + shaderInt16
//   (per D3D12 spec, min10float is promoted to fp16/fp32 in SPIR-V)
// - SHADER_STENCIL_REF: VK_EXT_shader_stencil_export
// - TYPED_UAV_ADDITIONAL_FORMATS: shaderStorageImageReadWithoutFormat +
//                                 shaderStorageImageWriteWithoutFormat
// - RASTERIZER_ORDERED_VIEWS: VK_EXT_fragment_shader_interlock
pub const IMPLEMENTED_SHADER_FEATURES: u32 = DOUBLES
    | MIN_PRECISION_10
    | MIN_PRECISION_16
    | SHADER_STENCIL_REF
    | TYPED_UAV_ADDITIONAL_FORMATS
    | RASTERIZER_ORDERED_VIEWS;
pub const IMPLEMENTED_SHADER_MODEL_COUNT: u32 = IMPLEMENTED_SHADER_MODELS.len() as u32;

/// Return the ordered list of advertised D3D12DDI_SHADER_MODEL values for an
/// adapter. Backend-only diagnostic adapters (`native_r0 == 0`) advertise none.
pub fn supported_shader_models(native_r0: u32) -> &'static [u32] {
    if native_r0 != 0 {
        &IMPLEMENTED_SHADER_MODELS
    } else {
        &[]
    }
}

/// Normalize verified physical Vulkan host evidence into a `native_caps`
/// feature bitmask. Every physical scalar must equal 1; missing or malformed
/// observations never promote any capability.
pub fn physical_shader_evidence(
    snapshot: &BackendSnapshot,
    evidence: &Evidence,
    flags: ExtensionFlags,
) -> u32 {
    let policy = device::optional_shader_enable_policy(snapshot, evidence, flags);
    let mut mask = 0;
    if policy.shader_float64 == 1 {
        mask |= DOUBLES;
    }
    if policy.shader_float16 == 1 && policy.shader_int16 == 1 {
        mask |= MIN_PRECISION_10 | MIN_PRECISION_16;
    }
    if policy.shader_stencil_export == 1 {
        mask |= SHADER_STENCIL_REF;
    }
    if policy.typed_uav_additional_formats == 1 {
        mask |= TYPED_UAV_ADDITIONAL_FORMATS;
    }
    if policy.fragment_shader_interlock == 1 {
        mask |= RASTERIZER_ORDERED_VIEWS;
    }
    mask
}

/// Return only optional native shader features that are both implemented in
/// the UMD and physically supported by the host Vulkan device.
pub fn shader_features(physical_evidence: u32) -> u32 {
    physical_evidence & IMPLEMENTED_SHADER_FEATURES & KNOWN_SHADER_FEATURES
}

const S_OK: i32 = 0;
const E_INVALIDARG: i32 = 0x8007_0057u32 as i32;
const DXGI_ERROR_MORE_DATA: i32 = 0x887A_0003u32 as i32;

pub const MAX_SUPPORTED_DDI_VERSIONS: usize = 16;
pub const DDI_OPTIONS_VERSION: u32 = 1;

// Official WDK D3D12DDI capability tier enum values.
pub const RENDER_PASS_TIER_0: u32 = 0;
pub const RENDER_PASS_TIER_1: u32 = 1;
pub const RAYTRACING_TIER_NOT_SUPPORTED: u32 = 0;
pub const RAYTRACING_TIER_1_0: u32 = 10;
pub const RAYTRACING_TIER_1_1: u32 = 11;
pub const VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED: u32 = 0;
pub const VARIABLE_SHADING_RATE_TIER_1: u32 = 1;
pub const VARIABLE_SHADING_RATE_TIER_2: u32 = 2;
pub const MESH_SHADER_TIER_NOT_SUPPORTED: u32 = 0;
pub const MESH_SHADER_TIER_1: u32 = 10;

/// Pack a WDK D3D12 DDI `(interface, build)` pair into its 64-bit negotiation token.
pub const fn ddi_version_token(interface: u32, build: u32) -> u64 {
    ((interface as u64) << 32) | ((build as u64) << 16)
}

/// Extract the 32-bit DDI interface version (high DWORD) from a 64-bit token.
pub const fn ddi_token_interface(token: u64) -> u32 {
    (token >> 32) as u32
}

/// Extract the 32-bit DDI version field (low DWORD, as passed to CalcPrivateDeviceSize / CreateDevice).
pub const fn ddi_token_version(token: u64) -> u32 {
    (token & 0xFFFF_FFFF) as u32
}

/// Extract the 16-bit unpacked DDI build number from a 64-bit token.
pub const fn ddi_token_build(token: u64) -> u32 {
    ((token >> 16) & 0xFFFF) as u32
}

/// Validate a compile-time WDK DDI version token list: non-empty, bounded,
/// non-zero interface version (low-DWORD build is legitimately 0 for R1/R2/R3/R5/R8
/// base releases 0010/0020/0030/0050/0080), and duplicate-free.
pub fn validate_ddi_version_list(available: &[u64]) -> bool {
    if available.is_empty() || available.len() > MAX_SUPPORTED_DDI_VERSIONS {
        return false;
    }
    for (i, &token) in available.iter().enumerate() {
        if ddi_token_interface(token) == 0 {
            return false;
        }
        for &earlier in &available[..i] {
            if earlier == token {
                return false;
            }
        }
    }
    true
}

/// Implement the official D3D12DDI `GetSupportedVersions` multi-entry sizing
/// protocol (`DXGI_ERROR_MORE_DATA` when `output` is provided with insufficient
/// capacity, preserving caller storage on underflow or error).
pub fn negotiate_supported_versions(
    native_r0: u32,
    available: &[u64],
    capacity: u32,
    output: Option<&mut [u64]>,
) -> (i32, u32) {
    if native_r0 == 0 {
        return (S_OK, 0);
    }
    if !validate_ddi_version_list(available) {
        return (E_INVALIDARG, capacity);
    }
    let count = available.len() as u32;
    let Some(dst) = output else {
        return (S_OK, count);
    };
    if capacity < count || dst.len() < available.len() {
        return (DXGI_ERROR_MORE_DATA, count);
    }
    dst[..available.len()].copy_from_slice(available);
    (S_OK, count)
}

/// Check whether `(interface, version)` matches any advertised DDI version token.
/// Accepts both the standard Windows low-DWORD `version` (`build << 16`) and
/// legacy unpacked 16-bit build numbers.
pub fn matches_ddi_version(interface: u32, version: u32, available: &[u64]) -> bool {
    if interface == 0 || !validate_ddi_version_list(available) {
        return false;
    }
    available.iter().any(|&token| {
        let tok_ver = ddi_token_version(token);
        ddi_token_interface(token) == interface
            && (tok_ver == version
                || (version <= 0xFFFF
                    && (ddi_token_build(token) == version || (tok_ver & 0xFFFF) == version)))
    })
}

/// Rust-owned `D3D12DDICAPS_TYPE_D3D12_OPTIONS` capability snapshot marshalled
/// by the thin C shim into `D3D12DDI_D3D12_OPTIONS_DATA_0003` and extended
/// `_0033` / `_0054` / `_0073` / `_0080` / `_0086` / `_0089` structs.
///
/// Advanced capability tiers are derived strictly from verified physical host
/// Vulkan 1.3 / extension evidence (`== 1`):
/// - `render_passes_tier`: `RENDER_PASS_TIER_1` when `dynamicRendering` is active.
/// - `enhanced_barriers_supported`: `1` when `synchronization2` is active.
/// - `mesh_shader_tier`: `MESH_SHADER_TIER_1` when `VK_EXT_mesh_shader` (`meshShader` + `taskShader`) is active.
/// - `raytracing_tier`: `RAYTRACING_TIER_1_0` (`VK_KHR_acceleration_structure` + `VK_KHR_ray_tracing_pipeline` +
///   `VK_KHR_deferred_host_operations`), or `RAYTRACING_TIER_1_1` when `+ VK_KHR_ray_query` is also active.
/// - `variable_shading_rate_tier`: `VARIABLE_SHADING_RATE_TIER_1` (`VK_KHR_fragment_shading_rate`
///   `pipelineFragmentShadingRate`), or `VARIABLE_SHADING_RATE_TIER_2` when `+ attachmentFragmentShadingRate` +
///   `primitiveFragmentShadingRate` are also active.
/// Unwired optional tiers (Work Graphs, Sampler Feedback, View Instancing, Barycentrics) remain `0`.
#[repr(C)]
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct D3D12OptionsCaps {
    pub version: u32,
    pub bytes: u32,
    pub resource_binding_tier: u32,
    pub conservative_rasterization_tier: u32,
    pub tiled_resources_tier: u32,
    pub cross_node_sharing_tier: u32,
    pub vp_and_rt_array_index_without_gs_emulation: u32,
    pub output_merger_logic_op: u32,
    pub resource_heap_tier: u32,
    pub view_instancing_tier: u32,
    pub barycentrics_supported: u32,
    pub render_passes_tier: u32,
    pub raytracing_tier: u32,
    pub variable_shading_rate_tier: u32,
    pub mesh_shader_tier: u32,
    pub sampler_feedback_tier: u32,
    pub work_graphs_tier: u32,
    pub driver_managed_shader_cache: u32,
    pub enhanced_barriers_supported: u32,
    pub reserved: u32,
}

pub fn visit_d3d12_options(mut field: impl FnMut(&str, usize)) {
    macro_rules! fields {($($name:ident),*$(,)?)=>{$(field(stringify!($name),core::mem::offset_of!(D3D12OptionsCaps,$name));)*}}
    fields!(
        version,
        bytes,
        resource_binding_tier,
        conservative_rasterization_tier,
        tiled_resources_tier,
        cross_node_sharing_tier,
        vp_and_rt_array_index_without_gs_emulation,
        output_merger_logic_op,
        resource_heap_tier,
        view_instancing_tier,
        barycentrics_supported,
        render_passes_tier,
        raytracing_tier,
        variable_shading_rate_tier,
        mesh_shader_tier,
        sampler_feedback_tier,
        work_graphs_tier,
        driver_managed_shader_cache,
        enhanced_barriers_supported,
        reserved
    );
}

/// Derive official `D3D12_OPTIONS` capability tiers from a verified
/// `CapabilityStatus` and physical host Vulkan evidence. Returns `None` when
/// baseline prerequisites are not met.
pub fn d3d12_options(
    status: &CapabilityStatus,
    snapshot: &BackendSnapshot,
    evidence: &Evidence,
    flags: ExtensionFlags,
) -> Option<D3D12OptionsCaps> {
    if status.public_runtime_ready == 0 || status.blockers != 0 {
        return None;
    }
    let ext = device::advanced_extension_enable_policy(snapshot, evidence, flags);
    let render_passes_tier = if ext.dynamic_rendering == 1 {
        RENDER_PASS_TIER_1
    } else {
        RENDER_PASS_TIER_0
    };
    let enhanced_barriers_supported = u32::from(ext.synchronization2 == 1);
    let mesh_shader_tier = if ext.mesh_shader == 1 {
        MESH_SHADER_TIER_1
    } else {
        MESH_SHADER_TIER_NOT_SUPPORTED
    };
    let raytracing_tier = if ext.ray_query == 1 {
        RAYTRACING_TIER_1_1
    } else if ext.ray_tracing_tier_1_0 == 1 {
        RAYTRACING_TIER_1_0
    } else {
        RAYTRACING_TIER_NOT_SUPPORTED
    };
    let variable_shading_rate_tier = if ext.vrs_tier_2 == 1 {
        VARIABLE_SHADING_RATE_TIER_2
    } else if ext.vrs_tier_1 == 1 {
        VARIABLE_SHADING_RATE_TIER_1
    } else {
        VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED
    };
    Some(D3D12OptionsCaps {
        version: DDI_OPTIONS_VERSION,
        bytes: core::mem::size_of::<D3D12OptionsCaps>() as u32,
        resource_binding_tier: status.resource_binding_tier,
        resource_heap_tier: status.resource_heap_tier,
        render_passes_tier,
        raytracing_tier,
        variable_shading_rate_tier,
        mesh_shader_tier,
        enhanced_barriers_supported,
        ..D3D12OptionsCaps::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shader_models_advertise_sm51_and_sm60_through_62_for_native_r0_only() {
        assert!(supported_shader_models(0).is_empty());
        let models = supported_shader_models(1);
        assert_eq!(
            models,
            &[
                SHADER_MODEL_5_1,
                SHADER_MODEL_6_0,
                SHADER_MODEL_6_1,
                SHADER_MODEL_6_2,
            ]
        );
        assert_eq!(models.len() as u32, IMPLEMENTED_SHADER_MODEL_COUNT);
        assert!(models.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn shader_features_intersects_physical_evidence_with_implemented_mask() {
        assert_eq!(IMPLEMENTED_SHADER_MODEL_COUNT, 4);
        assert_eq!(shader_features(0), 0);
        assert_eq!(shader_features(DOUBLES), DOUBLES);
        assert_eq!(shader_features(MIN_PRECISION_16), MIN_PRECISION_16);
        assert_eq!(shader_features(SHADER_STENCIL_REF), SHADER_STENCIL_REF);
        assert_eq!(
            shader_features(TYPED_UAV_ADDITIONAL_FORMATS),
            TYPED_UAV_ADDITIONAL_FORMATS
        );
        assert_eq!(
            shader_features(RASTERIZER_ORDERED_VIEWS),
            RASTERIZER_ORDERED_VIEWS
        );
        assert_eq!(shader_features(MIN_PRECISION_10), MIN_PRECISION_10);
        // Unknown high bits must be stripped.
        assert_eq!(shader_features(u32::MAX), IMPLEMENTED_SHADER_FEATURES);
    }

    #[test]
    fn absent_or_malformed_physical_evidence_never_promotes_shader_features() {
        let mut snap = BackendSnapshot::default();
        let mut ev = Evidence::default();
        let flags = ExtensionFlags::default();
        assert_eq!(shader_features(physical_shader_evidence(&snap, &ev, flags)), 0);

        for malformed in [2u32, 3, u32::MAX] {
            snap.shader_float64 = malformed;
            ev.shader_float16 = malformed;
            ev.shader_int16 = malformed;
            ev.shader_storage_image_read_without_format = malformed;
            ev.shader_storage_image_write_without_format = malformed;
            ev.fragment_shader_pixel_interlock = malformed;
            ev.fragment_shader_sample_interlock = malformed;
            assert_eq!(shader_features(physical_shader_evidence(&snap, &ev, flags)), 0);
        }
    }

    #[test]
    fn full_physical_vulkan_evidence_enables_all_five_optional_shader_features() {
        let mut snap = BackendSnapshot::default();
        snap.shader_float64 = 1;
        let mut ev = Evidence::default();
        ev.shader_float16 = 1;
        ev.shader_int16 = 1;
        ev.shader_storage_image_read_without_format = 1;
        ev.shader_storage_image_write_without_format = 1;
        ev.fragment_shader_pixel_interlock = 1;
        ev.fragment_shader_sample_interlock = 1;
        let mut flags = ExtensionFlags::default();
        flags.observe(b"VK_EXT_shader_stencil_export");
        flags.observe(b"VK_EXT_fragment_shader_interlock");

        let physical = physical_shader_evidence(&snap, &ev, flags);
        assert_eq!(shader_features(physical), IMPLEMENTED_SHADER_FEATURES);
        assert_eq!(shader_features(physical) & MIN_PRECISION_10, MIN_PRECISION_10);
    }

    #[test]
    fn multi_version_get_supported_versions_sizing_and_more_data_protocol() {
        let v0003 = ddi_version_token((12 << 16) | 2, 8);
        let v0010 = ddi_version_token((12 << 16) | 2, 0x0010);
        let v0050 = ddi_version_token((12 << 16) | 5, 0x0050);
        let v0080 = ddi_version_token((12 << 16) | 7, 0x0080);
        let available = [v0003, v0010, v0050, v0080];

        // Non-native diagnostic adapter advertises zero versions.
        assert_eq!(negotiate_supported_versions(0, &available, 0, None), (S_OK, 0));

        // Count-only query returns total count and S_OK.
        assert_eq!(negotiate_supported_versions(5, &available, 0, None), (S_OK, 4));

        // Undersized caller buffer returns DXGI_ERROR_MORE_DATA and preserves buffer.
        let mut small = [0xDEAD_BEEFu64; 2];
        assert_eq!(
            negotiate_supported_versions(5, &available, 2, Some(&mut small)),
            (DXGI_ERROR_MORE_DATA, 4)
        );
        assert_eq!(small, [0xDEAD_BEEF; 2]);

        // Zero-capacity output buffer also returns DXGI_ERROR_MORE_DATA.
        let mut empty_buf = [];
        assert_eq!(
            negotiate_supported_versions(5, &available, 0, Some(&mut empty_buf)),
            (DXGI_ERROR_MORE_DATA, 4)
        );

        // Exact or oversized buffer copies all versions in order and returns exact count.
        let mut exact = [0u64; 6];
        exact[4] = 0xCAFE;
        exact[5] = 0xBABE;
        assert_eq!(
            negotiate_supported_versions(5, &available, 6, Some(&mut exact)),
            (S_OK, 4)
        );
        assert_eq!(&exact[..4], &available);
        assert_eq!(&exact[4..], &[0xCAFE, 0xBABE]);

        // Duplicate or zero tokens are rejected.
        assert_eq!(
            negotiate_supported_versions(5, &[v0003, v0003], 2, None),
            (E_INVALIDARG, 2)
        );
        assert_eq!(negotiate_supported_versions(5, &[], 0, None), (E_INVALIDARG, 0));
    }

    #[test]
    fn multi_version_device_matching_accepts_advertised_and_rejects_unknown() {
        let v0003 = ddi_version_token((12 << 16) | 2, 8);
        let v0050 = ddi_version_token((12 << 16) | 5, 0x0050);
        let v0080 = ddi_version_token((12 << 16) | 7, 0x0080);
        let available = [v0003, v0050, v0080];

        assert!(matches_ddi_version((12 << 16) | 2, 8 << 16, &available));
        assert!(matches_ddi_version((12 << 16) | 2, 8, &available));
        assert!(matches_ddi_version((12 << 16) | 5, 0x0050 << 16, &available));
        assert!(matches_ddi_version((12 << 16) | 7, 0x0080 << 16, &available));
        assert!(!matches_ddi_version((12 << 16) | 7, 0x0081 << 16, &available));
        assert!(!matches_ddi_version((12 << 16) | 9, 0x0090 << 16, &available));
        assert!(!matches_ddi_version(0, 8, &available));
    }

    #[test]
    fn extended_d3d12_options_reports_tier1_baseline_and_not_supported_without_evidence() {
        let snap = BackendSnapshot::default();
        let ev = Evidence::default();
        let flags = ExtensionFlags::default();

        let blocked = capability_status(1, 0, 16384, 16384, 16384);
        assert_eq!(d3d12_options(&blocked, &snap, &ev, flags), None);

        let ready = capability_status(0, 0, 16384, 16384, 16384);
        let opts = d3d12_options(&ready, &snap, &ev, flags).expect("ready baseline options");
        assert_eq!(opts.version, DDI_OPTIONS_VERSION);
        assert_eq!(opts.bytes as usize, core::mem::size_of::<D3D12OptionsCaps>());
        assert_eq!(opts.resource_binding_tier, 1);
        assert_eq!(opts.resource_heap_tier, 1);
        assert_eq!(opts.mesh_shader_tier, MESH_SHADER_TIER_NOT_SUPPORTED);
        assert_eq!(opts.raytracing_tier, RAYTRACING_TIER_NOT_SUPPORTED);
        assert_eq!(opts.work_graphs_tier, 0);
        assert_eq!(
            opts.variable_shading_rate_tier,
            VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED
        );
        assert_eq!(opts.sampler_feedback_tier, 0);
        assert_eq!(opts.render_passes_tier, RENDER_PASS_TIER_0);
        assert_eq!(opts.enhanced_barriers_supported, 0);
        assert_eq!(opts.view_instancing_tier, 0);
        assert_eq!(opts.barycentrics_supported, 0);
        assert_eq!(opts.driver_managed_shader_cache, 0);
    }

    #[test]
    fn d3d12_options_derives_render_pass_and_enhanced_barriers_from_vulkan13_features() {
        let ready = capability_status(0, 0, 16384, 16384, 16384);
        let ev = Evidence::default();
        let flags = ExtensionFlags::default();

        let mut snap = BackendSnapshot::default();
        snap.dynamic_rendering = 1;
        let rp_only = d3d12_options(&ready, &snap, &ev, flags).unwrap();
        assert_eq!(rp_only.render_passes_tier, RENDER_PASS_TIER_1);
        assert_eq!(rp_only.enhanced_barriers_supported, 0);

        snap.dynamic_rendering = 0;
        snap.synchronization2 = 1;
        let eb_only = d3d12_options(&ready, &snap, &ev, flags).unwrap();
        assert_eq!(eb_only.render_passes_tier, RENDER_PASS_TIER_0);
        assert_eq!(eb_only.enhanced_barriers_supported, 1);

        snap.dynamic_rendering = 1;
        let both = d3d12_options(&ready, &snap, &ev, flags).unwrap();
        assert_eq!(both.render_passes_tier, RENDER_PASS_TIER_1);
        assert_eq!(both.enhanced_barriers_supported, 1);
    }

    #[test]
    fn d3d12_options_derives_mesh_shader_raytracing_and_vrs_tiers_strictly_from_evidence() {
        let ready = capability_status(0, 0, 16384, 16384, 16384);
        let mut snap = BackendSnapshot::default();
        snap.dynamic_rendering = 1;
        snap.synchronization2 = 1;

        // Mesh shader requires extension + both meshShader and taskShader == 1.
        let mut mesh_flags = ExtensionFlags::default();
        mesh_flags.observe(b"VK_EXT_mesh_shader");
        let mut mesh_ev = Evidence::default();
        mesh_ev.mesh_shader = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &mesh_ev, mesh_flags)
                .unwrap()
                .mesh_shader_tier,
            MESH_SHADER_TIER_NOT_SUPPORTED
        );
        mesh_ev.task_shader = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &mesh_ev, mesh_flags)
                .unwrap()
                .mesh_shader_tier,
            MESH_SHADER_TIER_1
        );
        // Without extension, features alone cannot promote mesh shader tier.
        assert_eq!(
            d3d12_options(&ready, &snap, &mesh_ev, ExtensionFlags::default())
                .unwrap()
                .mesh_shader_tier,
            MESH_SHADER_TIER_NOT_SUPPORTED
        );

        // Raytracing Tier 1.0 requires all 3 extensions + both features.
        let mut rt_flags = ExtensionFlags::default();
        rt_flags.observe(b"VK_KHR_acceleration_structure");
        rt_flags.observe(b"VK_KHR_ray_tracing_pipeline");
        let mut rt_ev = Evidence::default();
        rt_ev.acceleration_structure = 1;
        rt_ev.ray_tracing_pipeline = 1;
        // Missing VK_KHR_deferred_host_operations -> NOT_SUPPORTED.
        assert_eq!(
            d3d12_options(&ready, &snap, &rt_ev, rt_flags)
                .unwrap()
                .raytracing_tier,
            RAYTRACING_TIER_NOT_SUPPORTED
        );
        rt_flags.observe(b"VK_KHR_deferred_host_operations");
        assert_eq!(
            d3d12_options(&ready, &snap, &rt_ev, rt_flags)
                .unwrap()
                .raytracing_tier,
            RAYTRACING_TIER_1_0
        );
        // Adding VK_KHR_ray_query extension without rayQuery feature stays Tier 1.0.
        rt_flags.observe(b"VK_KHR_ray_query");
        assert_eq!(
            d3d12_options(&ready, &snap, &rt_ev, rt_flags)
                .unwrap()
                .raytracing_tier,
            RAYTRACING_TIER_1_0
        );
        // Full Tier 1.1 with rayQuery == 1.
        rt_ev.ray_query = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &rt_ev, rt_flags)
                .unwrap()
                .raytracing_tier,
            RAYTRACING_TIER_1_1
        );
        // Ray query alone without Tier 1.0 must stay NOT_SUPPORTED.
        let mut rq_only_flags = ExtensionFlags::default();
        rq_only_flags.observe(b"VK_KHR_ray_query");
        let mut rq_only_ev = Evidence::default();
        rq_only_ev.ray_query = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &rq_only_ev, rq_only_flags)
                .unwrap()
                .raytracing_tier,
            RAYTRACING_TIER_NOT_SUPPORTED
        );

        // VRS Tier 1 -> pipelineFragmentShadingRate; Tier 2 -> + attachment + primitive.
        let mut vrs_flags = ExtensionFlags::default();
        vrs_flags.observe(b"VK_KHR_fragment_shading_rate");
        let mut vrs_ev = Evidence::default();
        vrs_ev.pipeline_fragment_shading_rate = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &vrs_ev, vrs_flags)
                .unwrap()
                .variable_shading_rate_tier,
            VARIABLE_SHADING_RATE_TIER_1
        );
        // Partial Tier 2 (attachment only) stays Tier 1.
        vrs_ev.attachment_fragment_shading_rate = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &vrs_ev, vrs_flags)
                .unwrap()
                .variable_shading_rate_tier,
            VARIABLE_SHADING_RATE_TIER_1
        );
        // Full Tier 2 (pipeline + attachment + primitive).
        vrs_ev.primitive_fragment_shading_rate = 1;
        assert_eq!(
            d3d12_options(&ready, &snap, &vrs_ev, vrs_flags)
                .unwrap()
                .variable_shading_rate_tier,
            VARIABLE_SHADING_RATE_TIER_2
        );
        // Missing extension stays NOT_SUPPORTED.
        assert_eq!(
            d3d12_options(&ready, &snap, &vrs_ev, ExtensionFlags::default())
                .unwrap()
                .variable_shading_rate_tier,
            VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED
        );
    }

    #[test]
    fn d3d12_options_rejects_malformed_evidence_scalars() {
        let ready = capability_status(0, 0, 16384, 16384, 16384);
        let mut all_flags = ExtensionFlags::default();
        for ext in [
            b"VK_EXT_mesh_shader".as_slice(),
            b"VK_KHR_acceleration_structure".as_slice(),
            b"VK_KHR_ray_tracing_pipeline".as_slice(),
            b"VK_KHR_deferred_host_operations".as_slice(),
            b"VK_KHR_ray_query".as_slice(),
            b"VK_KHR_fragment_shading_rate".as_slice(),
        ] {
            all_flags.observe(ext);
        }
        for malformed in [2u32, 3, u32::MAX] {
            let mut snap = BackendSnapshot::default();
            snap.dynamic_rendering = malformed;
            snap.synchronization2 = malformed;
            let mut ev = Evidence::default();
            ev.mesh_shader = malformed;
            ev.task_shader = malformed;
            ev.acceleration_structure = malformed;
            ev.ray_tracing_pipeline = malformed;
            ev.ray_query = malformed;
            ev.pipeline_fragment_shading_rate = malformed;
            ev.primitive_fragment_shading_rate = malformed;
            ev.attachment_fragment_shading_rate = malformed;
            let opts = d3d12_options(&ready, &snap, &ev, all_flags).unwrap();
            assert_eq!(opts.render_passes_tier, RENDER_PASS_TIER_0);
            assert_eq!(opts.enhanced_barriers_supported, 0);
            assert_eq!(opts.mesh_shader_tier, MESH_SHADER_TIER_NOT_SUPPORTED);
            assert_eq!(opts.raytracing_tier, RAYTRACING_TIER_NOT_SUPPORTED);
            assert_eq!(
                opts.variable_shading_rate_tier,
                VARIABLE_SHADING_RATE_TIER_NOT_SUPPORTED
            );
        }
    }

    #[test]
    fn multi_version_ddi_supports_agility_sdk_revisions_beyond_0080() {
        let versions = [
            ddi_version_token((12 << 16) | 2, 0x0003),
            ddi_version_token((12 << 16) | 2, 0x0010),
            ddi_version_token((12 << 16) | 2, 0x0020),
            ddi_version_token((12 << 16) | 3, 0x0030),
            ddi_version_token((12 << 16) | 5, 0x0050),
            ddi_version_token((12 << 16) | 7, 0x0073),
            ddi_version_token((12 << 16) | 7, 0x0080),
            ddi_version_token((12 << 16) | 8, 0x0086),
            ddi_version_token((12 << 16) | 8, 0x0089),
            ddi_version_token((12 << 16) | 9, 0x0095),
            ddi_version_token((12 << 16) | 10, 0x0101),
        ];
        assert!(validate_ddi_version_list(&versions));
        let mut out = [0u64; 11];
        assert_eq!(
            negotiate_supported_versions(5, &versions, 11, Some(&mut out)),
            (S_OK, 11)
        );
        assert_eq!(out, versions);
        assert!(matches_ddi_version((12 << 16) | 8, 0x0086 << 16, &versions));
        assert!(matches_ddi_version((12 << 16) | 8, 0x0089 << 16, &versions));
        assert!(matches_ddi_version((12 << 16) | 9, 0x0095 << 16, &versions));
        assert!(matches_ddi_version((12 << 16) | 10, 0x0101 << 16, &versions));
    }
}

// Private report values use zero for no implemented native level/tier. Zero is
// never written as a successful official D3D12 level or mandatory tier answer.
pub const CAPABILITY_STATUS_VERSION: u32 = 1;
pub const MISSING_HOST_PREREQUISITES: u32 = 1 << 0;
pub const MISSING_GUEST_DIMENSION: u32 = 1 << 1;
pub const MISSING_SHADER_MODEL: u32 = 1 << 2;
pub const MISSING_RESOURCE_BINDING: u32 = 1 << 3;
pub const MISSING_RESOURCE_HEAP: u32 = 1 << 4;
pub const MISSING_PUBLIC_RESOURCES: u32 = 1 << 5;
pub const MISSING_GENERAL_COMMANDS: u32 = 1 << 6;
pub const MISSING_PUBLIC_DISPATCH: u32 = 1 << 7;
pub const MISSING_COMPILER: u32 = 1 << 8;
// All five R0 baseline implementation pillars (SM 5.1 translation, Tier 1
// resource binding with wide-root projection and 1M view / 2048 sampler heaps,
// Tier 1 resource heaps, public R0 resources/residency/mapping, and general R0
// command list/queue execution) are implemented. Runtime readiness remains
// dynamically gated on selected host Vulkan prerequisites, the 16384 guest 2D
// dimension limit, and (in capability status diagnostics) the compiler probe.
pub const NATIVE_IMPLEMENTATION_BLOCKERS: u32 = 0;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CapabilityStatus {
    pub version: u32,
    pub bytes: u32,
    pub host_prerequisites_met: u32,
    pub host_missing: u32,
    pub host_unobserved: u32,
    pub host_maximum_dimension_2d: u32,
    pub effective_guest_dimension_2d: u32,
    pub required_fl11_dimension_2d: u32,
    pub bounded_native_stage_mask: u32,
    pub compiler_vertex_layer: u32,
    pub selected_vertex_layer: u32,
    pub full_shader_model_count: u32,
    pub highest_native_pipeline_level: u32,
    pub resource_binding_tier: u32,
    pub resource_heap_tier: u32,
    pub blockers: u32,
    pub public_runtime_ready: u32,
    pub reserved: u32,
    pub reserved_tail: u64,
}

pub fn visit_status(mut field: impl FnMut(&str, usize)) {
    macro_rules! fields {($($name:ident),*$(,)?)=>{$(field(stringify!($name),core::mem::offset_of!(CapabilityStatus,$name));)*}}
    fields!(
        version,
        bytes,
        host_prerequisites_met,
        host_missing,
        host_unobserved,
        host_maximum_dimension_2d,
        effective_guest_dimension_2d,
        required_fl11_dimension_2d,
        bounded_native_stage_mask,
        compiler_vertex_layer,
        selected_vertex_layer,
        full_shader_model_count,
        highest_native_pipeline_level,
        resource_binding_tier,
        resource_heap_tier,
        blockers,
        public_runtime_ready,
        reserved,
        reserved_tail
    );
}

pub fn capability_status(
    host_missing: u32,
    host_unobserved: u32,
    host_dimension: u32,
    guest_dimension: u32,
    required_dimension: u32,
) -> CapabilityStatus {
    status_for_implementation(host_missing,host_unobserved,host_dimension,guest_dimension,required_dimension,
        NATIVE_IMPLEMENTATION_BLOCKERS,IMPLEMENTED_SHADER_MODEL_COUNT)
}
fn status_for_implementation(
    host_missing:u32,host_unobserved:u32,host_dimension:u32,guest_dimension:u32,required_dimension:u32,
    source_missing:u32,models:u32,
)->CapabilityStatus{
    let host_ready = host_missing == 0 && host_unobserved == 0;
    let source_missing=source_missing|if models==0{MISSING_SHADER_MODEL}else{0};
    let blockers = source_missing
        | if host_ready {
            0
        } else {
            MISSING_HOST_PREREQUISITES
        }
        | if guest_dimension >= required_dimension {
            0
        } else {
            MISSING_GUEST_DIMENSION
        };
    CapabilityStatus {
        version: CAPABILITY_STATUS_VERSION,
        bytes: core::mem::size_of::<CapabilityStatus>() as u32,
        host_prerequisites_met: host_ready as u32,
        host_missing,
        host_unobserved,
        host_maximum_dimension_2d: host_dimension,
        effective_guest_dimension_2d: guest_dimension,
        required_fl11_dimension_2d: required_dimension,
        full_shader_model_count: models,
        resource_binding_tier:u32::from(source_missing&MISSING_RESOURCE_BINDING==0),
        resource_heap_tier:u32::from(source_missing&MISSING_RESOURCE_HEAP==0),
        highest_native_pipeline_level:if blockers==0{10}else{0},
        public_runtime_ready:u32::from(blockers==0),
        blockers,
        ..CapabilityStatus::default()
    }
}

#[cfg(test)]
mod bridge_status_tests {
    use super::*;
    #[test]
    fn passing_host_and_guest_prerequisites_publish_fl11_tier1_baseline() {
        let status = capability_status(0, 0, 16384, 16384, 16384);
        assert_eq!(status.host_prerequisites_met, 1);
        assert_eq!(status.blockers, 0);
        assert_eq!(status.full_shader_model_count, IMPLEMENTED_SHADER_MODEL_COUNT);
        assert_eq!(status.highest_native_pipeline_level, 10);
        assert_eq!(status.resource_binding_tier, 1);
        assert_eq!(status.resource_heap_tier, 1);
        assert_eq!(status.public_runtime_ready, 1);
    }
    #[test]
    fn complete_source_and_selected_minimum_publish_the_original_baseline(){
        let status=status_for_implementation(0,0,16384,16384,16384,0,1);
        assert_eq!((status.blockers,status.highest_native_pipeline_level,status.resource_binding_tier,status.resource_heap_tier,status.public_runtime_ready),(0,10,1,1,1));
        for missing in [MISSING_SHADER_MODEL,MISSING_RESOURCE_BINDING,MISSING_RESOURCE_HEAP,MISSING_PUBLIC_RESOURCES,MISSING_GENERAL_COMMANDS,MISSING_PUBLIC_DISPATCH,MISSING_COMPILER]{
            let blocked=status_for_implementation(0,0,16384,16384,16384,missing,1);
            assert_eq!((blocked.blockers,blocked.highest_native_pipeline_level,blocked.public_runtime_ready),(missing,0,0));
        }
        let no_model=status_for_implementation(0,0,16384,16384,16384,0,0);
        assert_eq!((no_model.blockers,no_model.public_runtime_ready),(MISSING_SHADER_MODEL,0));
    }
    #[test]
    fn selected_host_or_guest_failure_still_blocks_complete_source(){
        for (missing,unobserved,guest,expected) in [(1,0,16384,MISSING_HOST_PREREQUISITES),(0,1,16384,MISSING_HOST_PREREQUISITES),(0,0,4096,MISSING_GUEST_DIMENSION)]{
            let status=status_for_implementation(missing,unobserved,16384,guest,16384,0,1);
            assert_eq!((status.blockers,status.highest_native_pipeline_level,status.public_runtime_ready),(expected,0,0));
        }
        assert_eq!(NATIVE_IMPLEMENTATION_BLOCKERS&MISSING_PUBLIC_DISPATCH,0);
    }
    #[test]
    fn conditional_host_unknown_and_effective_guest_limit_remain_distinct_blockers() {
        let status = capability_status(0, 3, 16384, 4096, 16384);
        assert_eq!(status.host_missing, 0);
        assert_eq!(status.host_unobserved, 3);
        assert_eq!(status.host_prerequisites_met, 0);
        assert_ne!(status.blockers & MISSING_HOST_PREREQUISITES, 0);
        assert_ne!(status.blockers & MISSING_GUEST_DIMENSION, 0);
        assert_eq!(status.host_maximum_dimension_2d, 16384);
        assert_eq!(status.effective_guest_dimension_2d, 4096);
    }
}
