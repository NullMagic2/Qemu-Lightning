//! Module: lightning.direct3d12_umd.device
//! Purpose: Admit a concrete conservative selected Vulkan device enable policy.
//! Created: 2026-10-24
//! Architecture: Rust selects validated capabilities/family; C constructs official
//! Vulkan feature chains. This is backend initialization, never a native DDI device.
use crate::backend_contract::BackendSnapshot;
use crate::requirements::{self, Evidence, ExtensionFlags};
pub const DEVICE_POLICY_VERSION: u32 = 1;
pub const ENABLED_EXTENSION_COUNT: u32 = 2;
pub const ENABLED_FEATURE_COUNT: u32 = 15;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct QueueCandidate {
    pub graphics: u32,
    pub compute: u32,
    pub count: u32,
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct DeviceResult {
    pub version: u32,
    pub size: u32,
    pub policy_id: u32,
    pub api_version: u32,
    pub queue_family_index: u32,
    pub queue_index: u32,
    pub enabled_extension_count: u32,
    pub enabled_feature_count: u32,
    pub queue_created: u32,
    pub timeline_created: u32,
    pub initial_counter_low: u32,
    pub initial_counter_high: u32,
    pub native_ddi_implemented: u32,
    pub translator_integrated: u32,
    pub reserved0: u32,
    pub reserved1: u32,
}
pub fn visit_result(mut output: impl FnMut(&str, usize)) {
    macro_rules! field { ($($name:ident),*) => { $(output(stringify!($name), core::mem::offset_of!(DeviceResult, $name));)* }; }
    field!(
        version,
        size,
        policy_id,
        api_version,
        queue_family_index,
        queue_index,
        enabled_extension_count,
        enabled_feature_count,
        queue_created,
        timeline_created,
        initial_counter_low,
        initial_counter_high,
        native_ddi_implemented,
        translator_integrated,
        reserved0,
        reserved1
    );
}
pub fn visit_candidate(mut output: impl FnMut(&str, usize)) {
    output("graphics", core::mem::offset_of!(QueueCandidate, graphics));
    output("compute", core::mem::offset_of!(QueueCandidate, compute));
    output("count", core::mem::offset_of!(QueueCandidate, count));
}
/// The existing pinned hard and conventional descriptor checks are necessary,
/// but not a complete translator initialization proof. Descriptor-buffer-only
/// alternatives remain rejected until their actual bindless path is integrated.
pub fn admits(snapshot: &BackendSnapshot, evidence: &Evidence, flags: ExtensionFlags) -> bool {
    let Some(profile) =
        requirements::evaluate(requirements::RULE_VULKAN13, snapshot, evidence, flags)
    else {
        return false;
    };
    profile.all_checked_hard_requirements_met == 1
        && snapshot.robust_buffer_access == 1
        && snapshot.timeline_semaphore == 1
        && snapshot.buffer_device_address == 1
        && snapshot.synchronization2 == 1
        && snapshot.dynamic_rendering == 1
        && snapshot.maintenance4 == 1
}
pub fn accepts_queue(candidate: QueueCandidate) -> bool {
    candidate.graphics == 1 && candidate.compute == 1 && candidate.count != 0
}
pub fn result(api_version: u32, queue_family_index: u32) -> DeviceResult {
    DeviceResult {
        version: DEVICE_POLICY_VERSION,
        size: core::mem::size_of::<DeviceResult>() as u32,
        policy_id: DEVICE_POLICY_VERSION,
        api_version,
        queue_family_index,
        enabled_extension_count: ENABLED_EXTENSION_COUNT,
        enabled_feature_count: ENABLED_FEATURE_COUNT,
        queue_created: 1,
        timeline_created: 1,
        ..DeviceResult::default()
    }
}

/// Optional Vulkan 1.3 / extension shader features safely enabled on the
/// selected logical device strictly when physically observed on the host ICD.
/// Every boolean field is normalized to 0 or 1; malformed physical scalars
/// (e.g. 2 or u32::MAX) never promote any feature.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OptionalShaderEnablePolicy {
    pub shader_float64: u32,
    pub shader_float16: u32,
    pub shader_int16: u32,
    pub shader_stencil_export: u32,
    pub typed_uav_additional_formats: u32,
    pub fragment_shader_interlock: u32,
}

impl OptionalShaderEnablePolicy {
    pub fn optional_extension_count(self) -> u32 {
        self.shader_stencil_export + self.fragment_shader_interlock
    }

    pub fn optional_feature_count(self) -> u32 {
        self.shader_float64
            + self.shader_float16
            + self.shader_int16
            + self.typed_uav_additional_formats * 2
            + self.fragment_shader_interlock * 2
    }
}

/// Compute which optional Vulkan shader features may be enabled on the host
/// logical device from verified physical evidence.
pub fn optional_shader_enable_policy(
    snapshot: &BackendSnapshot,
    evidence: &Evidence,
    flags: ExtensionFlags,
) -> OptionalShaderEnablePolicy {
    OptionalShaderEnablePolicy {
        shader_float64: u32::from(snapshot.shader_float64 == 1),
        shader_float16: u32::from(evidence.shader_float16 == 1),
        shader_int16: u32::from(evidence.shader_int16 == 1),
        shader_stencil_export: u32::from(flags.has_shader_stencil_export()),
        typed_uav_additional_formats: u32::from(
            evidence.shader_storage_image_read_without_format == 1
                && evidence.shader_storage_image_write_without_format == 1,
        ),
        fragment_shader_interlock: u32::from(
            flags.has_fragment_shader_interlock()
                && evidence.fragment_shader_pixel_interlock == 1
                && evidence.fragment_shader_sample_interlock == 1,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn optional_shader_policy_requires_exact_physical_proof() {
        let snapshot = BackendSnapshot::default();
        let evidence = Evidence::default();
        let flags = ExtensionFlags::default();
        let empty = optional_shader_enable_policy(&snapshot, &evidence, flags);
        assert_eq!(empty, OptionalShaderEnablePolicy::default());
        assert_eq!(empty.optional_extension_count(), 0);
        assert_eq!(empty.optional_feature_count(), 0);

        // Partial evidence (missing extension or missing paired feature) must stay 0.
        let mut partial_evidence = Evidence::default();
        partial_evidence.shader_float16 = 1;
        partial_evidence.shader_storage_image_read_without_format = 1;
        partial_evidence.fragment_shader_pixel_interlock = 1;
        partial_evidence.fragment_shader_sample_interlock = 1;
        let partial = optional_shader_enable_policy(&snapshot, &partial_evidence, flags);
        assert_eq!(partial.shader_float16, 1);
        assert_eq!(partial.shader_int16, 0);
        assert_eq!(partial.typed_uav_additional_formats, 0);
        assert_eq!(partial.fragment_shader_interlock, 0);

        // Malformed scalars (not equal to 1) must never promote any feature.
        let mut malformed_snap = BackendSnapshot::default();
        malformed_snap.shader_float64 = 2;
        let mut malformed_ev = Evidence::default();
        malformed_ev.shader_float16 = u32::MAX;
        malformed_ev.shader_int16 = 2;
        malformed_ev.shader_storage_image_read_without_format = 2;
        malformed_ev.shader_storage_image_write_without_format = 2;
        malformed_ev.fragment_shader_pixel_interlock = 2;
        malformed_ev.fragment_shader_sample_interlock = 2;
        let mut all_flags = ExtensionFlags::default();
        all_flags.observe(b"VK_EXT_shader_stencil_export");
        all_flags.observe(b"VK_EXT_fragment_shader_interlock");
        let malformed = optional_shader_enable_policy(&malformed_snap, &malformed_ev, all_flags);
        assert_eq!(malformed.shader_float64, 0);
        assert_eq!(malformed.shader_float16, 0);
        assert_eq!(malformed.shader_int16, 0);
        assert_eq!(malformed.typed_uav_additional_formats, 0);
        assert_eq!(malformed.fragment_shader_interlock, 0);
        assert_eq!(malformed.shader_stencil_export, 1);
    }

    #[test]
    fn optional_shader_policy_enables_all_when_fully_observed() {
        let mut snapshot = BackendSnapshot::default();
        snapshot.shader_float64 = 1;
        let mut evidence = Evidence::default();
        evidence.shader_float16 = 1;
        evidence.shader_int16 = 1;
        evidence.shader_storage_image_read_without_format = 1;
        evidence.shader_storage_image_write_without_format = 1;
        evidence.fragment_shader_pixel_interlock = 1;
        evidence.fragment_shader_sample_interlock = 1;
        let mut flags = ExtensionFlags::default();
        flags.observe(b"VK_EXT_shader_stencil_export");
        flags.observe(b"VK_EXT_fragment_shader_interlock");

        let policy = optional_shader_enable_policy(&snapshot, &evidence, flags);
        assert_eq!(
            policy,
            OptionalShaderEnablePolicy {
                shader_float64: 1,
                shader_float16: 1,
                shader_int16: 1,
                shader_stencil_export: 1,
                typed_uav_additional_formats: 1,
                fragment_shader_interlock: 1,
            }
        );
        assert_eq!(policy.optional_extension_count(), 2);
        assert_eq!(policy.optional_feature_count(), 7);
    }
}
