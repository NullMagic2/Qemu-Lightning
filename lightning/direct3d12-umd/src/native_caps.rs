//! Module: lightning.direct3d12_umd.native_caps
//! Purpose: Intersect implemented native shader features with physical evidence.
//! Created: 2026-10-24
//! Architecture: Rust owns native capability policy. The C shim alone owns genuine
//! WDK shader capability structures and the runtime shader-model pointer protocol.
//! Backend creation is independent and cannot grant untranslated D3D capabilities.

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
// compiler. Optional shader features (doubles, native 10/16-bit min-precision,
// stencil ref, additional typed UAV load formats, ROVs) remain 0 until their
// corresponding native paths are implemented.
pub const IMPLEMENTED_SHADER_FEATURES: u32 = 0;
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

/// Return only optional native shader features implemented through the complete
/// native path. Physical evidence is normalized, never a D3D capability mask.
pub fn shader_features(physical_float64: u32) -> u32 {
    let physical = if physical_float64 == 1 { DOUBLES } else { 0 };
    physical & IMPLEMENTED_SHADER_FEATURES & KNOWN_SHADER_FEATURES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_doubles_do_not_enable_an_untranslated_native_feature() {
        assert_eq!(shader_features(1), 0);
        assert_eq!(IMPLEMENTED_SHADER_MODEL_COUNT, 4);
    }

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
    fn absent_or_malformed_evidence_never_promotes_capability() {
        for evidence in [0, 2, u32::MAX] {
            assert_eq!(shader_features(evidence), 0);
        }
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
