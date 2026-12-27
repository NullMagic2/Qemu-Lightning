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
// - MIN_PRECISION_16: shaderFloat16 + shaderInt16
// - SHADER_STENCIL_REF: VK_EXT_shader_stencil_export
// - TYPED_UAV_ADDITIONAL_FORMATS: shaderStorageImageReadWithoutFormat +
//                                 shaderStorageImageWriteWithoutFormat
// - RASTERIZER_ORDERED_VIEWS: VK_EXT_fragment_shader_interlock
// MIN_PRECISION_10 remains unimplemented (no dedicated 10-bit SPIR-V type).
pub const IMPLEMENTED_SHADER_FEATURES: u32 = DOUBLES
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
        mask |= MIN_PRECISION_16;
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

pub const MAX_SUPPORTED_DDI_VERSIONS: usize = 8;
pub const DDI_OPTIONS_VERSION: u32 = 1;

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
/// well-formed (non-zero interface and build), and duplicate-free.
pub fn validate_ddi_version_list(available: &[u64]) -> bool {
    if available.is_empty() || available.len() > MAX_SUPPORTED_DDI_VERSIONS {
        return false;
    }
    for (i, &token) in available.iter().enumerate() {
        if ddi_token_interface(token) == 0 || ddi_token_build(token) == 0 {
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
    if interface == 0 || version == 0 || !validate_ddi_version_list(available) {
        return false;
    }
    available.iter().any(|&token| {
        ddi_token_interface(token) == interface
            && (ddi_token_version(token) == version
                || (version <= 0xFFFF && ddi_token_build(token) == version))
    })
}

/// Rust-owned `D3D12DDICAPS_TYPE_D3D12_OPTIONS` capability snapshot marshalled
/// by the thin C shim into `D3D12DDI_D3D12_OPTIONS_DATA_0003` and extended
/// `_0033` / `_0054` / `_0073` / `_0080` structs.
///
/// Advanced optional tiers (Mesh Shaders, Raytracing Tier 1.0/1.1, Work Graphs,
/// Variable Rate Shading, Sampler Feedback, Render Passes, View Instancing) are
/// explicitly reported as `0` (`NOT_SUPPORTED` / `TIER_0`) until their dedicated
/// Vulkan extensions (`VK_EXT_mesh_shader`, `VK_KHR_ray_tracing_pipeline`,
/// `VK_KHR_fragment_shading_rate`) are wired end-to-end.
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
        reserved
    );
}

/// Derive official `D3D12_OPTIONS` capability tiers from a verified
/// `CapabilityStatus`. Returns `None` when baseline prerequisites are not met.
pub fn d3d12_options(status: &CapabilityStatus) -> Option<D3D12OptionsCaps> {
    if status.public_runtime_ready == 0 || status.blockers != 0 {
        return None;
    }
    Some(D3D12OptionsCaps {
        version: DDI_OPTIONS_VERSION,
        bytes: core::mem::size_of::<D3D12OptionsCaps>() as u32,
        resource_binding_tier: status.resource_binding_tier,
        resource_heap_tier: status.resource_heap_tier,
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
        // MIN_PRECISION_10 is not implemented and must never be advertised.
        assert_eq!(shader_features(MIN_PRECISION_10), 0);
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
        assert_eq!(shader_features(physical) & MIN_PRECISION_10, 0);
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
    fn extended_d3d12_options_reports_tier1_baseline_and_not_supported_for_unwired_extensions() {
        let blocked = capability_status(1, 0, 16384, 16384, 16384);
        assert_eq!(d3d12_options(&blocked), None);

        let ready = capability_status(0, 0, 16384, 16384, 16384);
        let opts = d3d12_options(&ready).expect("ready baseline options");
        assert_eq!(opts.version, DDI_OPTIONS_VERSION);
        assert_eq!(opts.bytes as usize, core::mem::size_of::<D3D12OptionsCaps>());
        assert_eq!(opts.resource_binding_tier, 1);
        assert_eq!(opts.resource_heap_tier, 1);
        assert_eq!(opts.mesh_shader_tier, 0);
        assert_eq!(opts.raytracing_tier, 0);
        assert_eq!(opts.work_graphs_tier, 0);
        assert_eq!(opts.variable_shading_rate_tier, 0);
        assert_eq!(opts.sampler_feedback_tier, 0);
        assert_eq!(opts.render_passes_tier, 0);
        assert_eq!(opts.view_instancing_tier, 0);
        assert_eq!(opts.barycentrics_supported, 0);
        assert_eq!(opts.driver_managed_shader_cache, 0);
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
