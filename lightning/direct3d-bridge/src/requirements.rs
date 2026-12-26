//! Module: lightning.direct3d_bridge.requirements
//! Purpose: Parse and emit pinned DXVK Vulkan physical device requirements in pure Rust.
//! Created: 2026-12-25
//! Architecture: Replaces C++ macro header generation (`dxvk_requirements.h`) with typed
//! Rust specifications shared directly by `generate_requirements` and `vulkan_probe`.

use std::{fs, io, path::Path, process::Command};

pub const LEGACY_COMMIT: &str = "c3dd74be6baec53786d4e064a572185b70347a17";
pub const CURRENT_COMMIT: &str = "b1a1c99ab52b687cf950d62c88bc2fa316b41663";
pub const REQUIRED_PUSH_BYTES: u32 = 256;
pub const VK_API_VERSION_1_3: u32 = (1 << 22) | (3 << 12);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RequirementSpec {
    pub commit: String,
    pub release: String,
    pub required_api: u32,
    pub required_push_bytes: u32,
    pub extensions: Vec<String>,
    pub features: Vec<(String, String)>,
}

/// Parse `ENABLE_FEATURE`, `ENABLE_EXT_FEATURE`, and `ENABLE_EXT` declarations from
/// upstream DXVK `src/dxvk/dxvk_device_info.cpp`.
pub fn parse_dxvk_device_info(
    commit: &str,
    release: &str,
    expected_extensions: usize,
    text: &str,
) -> io::Result<RequirementSpec> {
    let mut features = Vec::new();
    let mut extensions: Vec<String> = Vec::new();

    for line in text.lines().map(str::trim) {
        let (kind, tail) = if let Some(tail) = line.strip_prefix("ENABLE_FEATURE(") {
            ("core", tail)
        } else if let Some(tail) = line.strip_prefix("ENABLE_EXT_FEATURE(") {
            ("extension_feature", tail)
        } else if let Some(tail) = line.strip_prefix("ENABLE_EXT(") {
            ("extension", tail)
        } else {
            continue;
        };
        let tail = tail
            .split(')')
            .next()
            .ok_or_else(|| io::Error::other("Invalid feature macro"))?;
        let fields: Vec<_> = tail.split(',').map(str::trim).collect();
        if fields.last() != Some(&"true") {
            continue;
        }
        if kind == "extension" {
            let ext = match fields[0] {
                "khrPipelineLibrary" => "VK_KHR_pipeline_library",
                "khrSwapchain" => "VK_KHR_swapchain",
                "khrLoadStoreOpNone" => "VK_KHR_load_store_op_none",
                _ => return Err(io::Error::other("Unknown required extension")),
            };
            if !extensions.iter().any(|e| e == ext) {
                extensions.push(ext.to_owned());
            }
        } else {
            let structure = match fields[0] {
                "core.features" | "vk11" | "vk12" | "vk13" => fields[0],
                "extRobustness2" => {
                    if !extensions.iter().any(|e| e == "VK_EXT_robustness2") {
                        extensions.push("VK_EXT_robustness2".to_owned());
                    }
                    "robustness"
                }
                "khrMaintenance5" => {
                    if !extensions.iter().any(|e| e == "VK_KHR_maintenance5") {
                        extensions.push("VK_KHR_maintenance5".to_owned());
                    }
                    "maintenance5"
                }
                "khrMaintenance6" => {
                    if !extensions.iter().any(|e| e == "VK_KHR_maintenance6") {
                        extensions.push("VK_KHR_maintenance6".to_owned());
                    }
                    "maintenance6"
                }
                "extDepthClipEnable" => {
                    if !extensions.iter().any(|e| e == "VK_EXT_depth_clip_enable") {
                        extensions.push("VK_EXT_depth_clip_enable".to_owned());
                    }
                    "depth_clip"
                }
                _ => return Err(io::Error::other("Unknown required extension feature")),
            };
            features.push((structure.to_owned(), fields[1].to_owned()));
        }
    }

    if features.is_empty() || extensions.len() != expected_extensions {
        return Err(io::Error::other(
            "Incomplete pinned requirement extraction",
        ));
    }

    Ok(RequirementSpec {
        commit: commit.to_owned(),
        release: release.to_owned(),
        required_api: VK_API_VERSION_1_3,
        required_push_bytes: REQUIRED_PUSH_BYTES,
        extensions,
        features,
    })
}

/// Extract pinned DXVK requirements directly from a clean Git checkout.
pub fn extract_from_git_checkout(source: &Path) -> io::Result<RequirementSpec> {
    let commit_out = Command::new("git")
        .arg("-C")
        .arg(source)
        .args(["rev-parse", "HEAD"])
        .output()?;
    if !commit_out.status.success() {
        return Err(io::Error::other("Failed to resolve DXVK Git commit"));
    }
    let commit = String::from_utf8_lossy(&commit_out.stdout)
        .trim()
        .to_owned();
    let (release, required_extensions) = match commit.as_str() {
        LEGACY_COMMIT => ("2.7.1", 4),
        CURRENT_COMMIT => ("3.1.1", 6),
        _ => return Err(io::Error::other("Unexpected DXVK source commit")),
    };

    if !Command::new("git")
        .arg("-C")
        .arg(source)
        .args(["diff", "--quiet", "HEAD", "--"])
        .status()?
        .success()
    {
        return Err(io::Error::other("Dirty tracked DXVK source"));
    }

    let instance = fs::read_to_string(source.join("src/dxvk/dxvk_instance.h"))?;
    let limits = fs::read_to_string(source.join("src/dxvk/dxvk_limits.h"))?;
    if !instance.contains("DxvkVulkanApiVersion = VK_API_VERSION_1_3")
        || !limits.contains(&format!(
            "MaxTotalPushDataSize        =   {REQUIRED_PUSH_BYTES}"
        ))
    {
        return Err(io::Error::other("Changed pinned API/push requirements"));
    }

    let device_info = fs::read_to_string(source.join("src/dxvk/dxvk_device_info.cpp"))?;
    parse_dxvk_device_info(&commit, release, required_extensions, &device_info)
}

/// Emit a generated pure-Rust requirements module (`dxvk_requirements.rs`).
pub fn emit_rust_module(spec: &RequirementSpec) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "// Generated from pinned upstream DXVK {}.\n",
        spec.commit
    ));
    out.push_str(&format!("pub const QLB_RELEASE: &str = \"{}\";\n", spec.release));
    out.push_str(&format!(
        "pub const QLB_REQUIRED_API: u32 = 0x{:08x};\n",
        spec.required_api
    ));
    out.push_str(&format!(
        "pub const QLB_REQUIRED_PUSH_BYTES: u32 = {};\n",
        spec.required_push_bytes
    ));
    out.push_str("pub const QLB_REQUIRED_EXTENSIONS: &[&str] = &[\n");
    for ext in &spec.extensions {
        out.push_str(&format!("    \"{ext}\",\n"));
    }
    out.push_str("];\n");
    out.push_str("pub const QLB_REQUIRED_FEATURES: &[(&str, &str)] = &[\n");
    for (structure, field) in &spec.features {
        out.push_str(&format!("    (\"{structure}\", \"{field}\"),\n"));
    }
    out.push_str("];\n");
    out
}

/// Built-in pinned DXVK 3.1.1 mandatory physical Vulkan requirements used when building
/// offline without re-running `generate_requirements` against an external DXVK checkout.
pub const PINNED_DXVK_311_RELEASE: &str = "3.1.1";
pub const PINNED_DXVK_311_EXTENSIONS: &[&str] = &[
    "VK_KHR_swapchain",
    "VK_KHR_load_store_op_none",
    "VK_EXT_robustness2",
    "VK_KHR_maintenance5",
    "VK_KHR_maintenance6",
    "VK_EXT_depth_clip_enable",
];
pub const PINNED_DXVK_311_FEATURES: &[(&str, &str)] = &[
    ("core.features", "robustBufferAccess"),
    ("core.features", "fullDrawIndexUint32"),
    ("core.features", "imageCubeArray"),
    ("core.features", "independentBlend"),
    ("core.features", "geometryShader"),
    ("core.features", "sampleRateShading"),
    ("core.features", "dualSrcBlend"),
    ("core.features", "logicOp"),
    ("core.features", "multiDrawIndirect"),
    ("core.features", "drawIndirectFirstInstance"),
    ("core.features", "depthClamp"),
    ("core.features", "depthBiasClamp"),
    ("core.features", "fillModeNonSolid"),
    ("core.features", "depthBounds"),
    ("core.features", "samplerAnisotropy"),
    ("core.features", "occlusionQueryPrecise"),
    ("core.features", "fragmentStoresAndAtomics"),
    ("core.features", "shaderImageGatherExtended"),
    ("core.features", "shaderStorageImageExtendedFormats"),
    ("core.features", "shaderClipDistance"),
    ("core.features", "shaderCullDistance"),
    ("vk11", "shaderDrawParameters"),
    ("vk12", "drawIndirectCount"),
    ("vk12", "samplerMirrorClampToEdge"),
    ("vk12", "hostQueryReset"),
    ("vk12", "timelineSemaphore"),
    ("vk12", "imagelessFramebuffer"),
    ("vk12", "uniformBufferStandardLayout"),
    ("vk12", "separateDepthStencilLayouts"),
    ("vk12", "shaderOutputViewportIndex"),
    ("vk12", "shaderOutputLayer"),
    ("vk13", "synchronization2"),
    ("vk13", "dynamicRendering"),
    ("vk13", "maintenance4"),
    ("robustness", "robustBufferAccess2"),
    ("robustness", "robustImageAccess2"),
    ("robustness", "nullDescriptor"),
    ("maintenance5", "maintenance5"),
    ("maintenance6", "maintenance6"),
    ("depth_clip", "depthClipEnable"),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dxvk_311_macros_and_emits_rust() {
        let sample = r#"
            ENABLE_EXT(khrSwapchain, true);
            ENABLE_EXT(khrLoadStoreOpNone, true);
            ENABLE_EXT(khrPipelineLibrary, false);
            ENABLE_FEATURE(core.features, robustBufferAccess, true);
            ENABLE_FEATURE(vk12, timelineSemaphore, true);
            ENABLE_FEATURE(vk13, dynamicRendering, true);
            ENABLE_EXT_FEATURE(extRobustness2, nullDescriptor, true);
            ENABLE_EXT_FEATURE(khrMaintenance5, maintenance5, true);
            ENABLE_EXT_FEATURE(khrMaintenance6, maintenance6, true);
            ENABLE_EXT_FEATURE(extDepthClipEnable, depthClipEnable, true);
        "#;
        let spec = parse_dxvk_device_info(CURRENT_COMMIT, "3.1.1", 6, sample).unwrap();
        assert_eq!(spec.extensions.len(), 6);
        assert_eq!(spec.features.len(), 7);
        let rs = emit_rust_module(&spec);
        assert!(rs.contains("pub const QLB_RELEASE: &str = \"3.1.1\";"));
        assert!(rs.contains("\"VK_EXT_robustness2\""));
        assert!(rs.contains("(\"vk13\", \"dynamicRendering\")"));
    }

    #[test]
    fn rejects_incomplete_extension_count() {
        let sample = "ENABLE_FEATURE(core.features, robustBufferAccess, true);\n";
        assert!(parse_dxvk_device_info(CURRENT_COMMIT, "3.1.1", 6, sample).is_err());
    }
}
