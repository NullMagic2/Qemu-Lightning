//! Module: lightning.direct3d_bridge.vulkan_probe
//! Purpose: Gate the native Direct3D bridge on genuine guest Venus Vulkan features.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `vulkan_probe.h`. Reuses `lightning_contracts::adapter`
//! for WDDM `AdapterInfo` validation and `requirements` for pinned DXVK 3.1.1 capabilities,
//! rejects Wine, verifies the paired WDDM LUID via `D3DKMTQueryAdapterInfo`, and validates the
//! real physical Vulkan device via `VK_LUNARG_direct_driver_loading` in exclusive mode.

use core::ffi::{c_char, c_void, CStr};
use core::ptr;
use std::env;
use std::path::Path;

use lightning_contracts::adapter::{AdapterInfo, INFO_BYTES, MAGIC, VERSION};

use crate::d3d_common::get_proc;
use crate::pixel_verify::parse_luid_hex;
use crate::requirements::{
    PINNED_DXVK_311_EXTENSIONS, PINNED_DXVK_311_FEATURES, PINNED_DXVK_311_RELEASE,
    REQUIRED_PUSH_BYTES, VK_API_VERSION_1_3,
};
use crate::win_ffi::*;

pub const EXIT_INVALID_SELECTION: i32 = 2;
pub const EXIT_FAILED_OPERATION: i32 = 3;
pub const EXIT_WINE_REJECTED: i32 = 4;
pub const EXIT_UNSUPPORTED_VULKAN: i32 = 5;

#[derive(Clone, Copy)]
pub struct PhysicalFeatureSnapshot {
    pub core: VkPhysicalDeviceFeatures,
    pub vk11: VkPhysicalDeviceVulkan11Features,
    pub vk12: VkPhysicalDeviceVulkan12Features,
    pub vk13: VkPhysicalDeviceVulkan13Features,
    pub robustness: VkPhysicalDeviceRobustness2FeaturesEXT,
    pub maintenance5: VkPhysicalDeviceMaintenance5FeaturesKHR,
    pub maintenance6: VkPhysicalDeviceMaintenance6FeaturesKHR,
    pub depth_clip: VkPhysicalDeviceDepthClipEnableFeaturesEXT,
    pub transform_feedback: VkPhysicalDeviceTransformFeedbackFeaturesEXT,
}

impl Default for PhysicalFeatureSnapshot {
    fn default() -> Self {
        Self {
            core: VkPhysicalDeviceFeatures::default(),
            vk11: VkPhysicalDeviceVulkan11Features::default(),
            vk12: VkPhysicalDeviceVulkan12Features::default(),
            vk13: VkPhysicalDeviceVulkan13Features::default(),
            robustness: VkPhysicalDeviceRobustness2FeaturesEXT::default(),
            maintenance5: VkPhysicalDeviceMaintenance5FeaturesKHR::default(),
            maintenance6: VkPhysicalDeviceMaintenance6FeaturesKHR::default(),
            depth_clip: VkPhysicalDeviceDepthClipEnableFeaturesEXT::default(),
            transform_feedback: VkPhysicalDeviceTransformFeedbackFeaturesEXT::default(),
        }
    }
}

/// Evaluate a single `(structure, field)` feature from `PINNED_DXVK_311_FEATURES` against a snapshot.
pub fn snapshot_has_feature(s: &PhysicalFeatureSnapshot, structure: &str, field: &str) -> bool {
    let flag: VkBool32 = match (structure, field) {
        ("core.features", "robustBufferAccess") => s.core.robustBufferAccess,
        ("core.features", "fullDrawIndexUint32") => s.core.fullDrawIndexUint32,
        ("core.features", "imageCubeArray") => s.core.imageCubeArray,
        ("core.features", "independentBlend") => s.core.independentBlend,
        ("core.features", "geometryShader") => s.core.geometryShader,
        ("core.features", "sampleRateShading") => s.core.sampleRateShading,
        ("core.features", "dualSrcBlend") => s.core.dualSrcBlend,
        ("core.features", "logicOp") => s.core.logicOp,
        ("core.features", "multiDrawIndirect") => s.core.multiDrawIndirect,
        ("core.features", "drawIndirectFirstInstance") => s.core.drawIndirectFirstInstance,
        ("core.features", "depthClamp") => s.core.depthClamp,
        ("core.features", "depthBiasClamp") => s.core.depthBiasClamp,
        ("core.features", "fillModeNonSolid") => s.core.fillModeNonSolid,
        ("core.features", "depthBounds") => s.core.depthBounds,
        ("core.features", "samplerAnisotropy") => s.core.samplerAnisotropy,
        ("core.features", "occlusionQueryPrecise") => s.core.occlusionQueryPrecise,
        ("core.features", "fragmentStoresAndAtomics") => s.core.fragmentStoresAndAtomics,
        ("core.features", "shaderImageGatherExtended") => s.core.shaderImageGatherExtended,
        ("core.features", "shaderStorageImageExtendedFormats") => {
            s.core.shaderStorageImageExtendedFormats
        }
        ("core.features", "shaderClipDistance") => s.core.shaderClipDistance,
        ("core.features", "shaderCullDistance") => s.core.shaderCullDistance,
        ("vk11", "shaderDrawParameters") => s.vk11.shaderDrawParameters,
        ("vk12", "drawIndirectCount") => s.vk12.drawIndirectCount,
        ("vk12", "samplerMirrorClampToEdge") => s.vk12.samplerMirrorClampToEdge,
        ("vk12", "hostQueryReset") => s.vk12.hostQueryReset,
        ("vk12", "timelineSemaphore") => s.vk12.timelineSemaphore,
        ("vk12", "imagelessFramebuffer") => s.vk12.imagelessFramebuffer,
        ("vk12", "uniformBufferStandardLayout") => s.vk12.uniformBufferStandardLayout,
        ("vk12", "separateDepthStencilLayouts") => s.vk12.separateDepthStencilLayouts,
        ("vk12", "shaderOutputViewportIndex") => s.vk12.shaderOutputViewportIndex,
        ("vk12", "shaderOutputLayer") => s.vk12.shaderOutputLayer,
        ("vk13", "synchronization2") => s.vk13.synchronization2,
        ("vk13", "dynamicRendering") => s.vk13.dynamicRendering,
        ("vk13", "maintenance4") => s.vk13.maintenance4,
        ("robustness", "robustBufferAccess2") => s.robustness.robustBufferAccess2,
        ("robustness", "robustImageAccess2") => s.robustness.robustImageAccess2,
        ("robustness", "nullDescriptor") => s.robustness.nullDescriptor,
        ("maintenance5", "maintenance5") => s.maintenance5.maintenance5,
        ("maintenance6", "maintenance6") => s.maintenance6.maintenance6,
        ("depth_clip", "depthClipEnable") => s.depth_clip.depthClipEnable,
        _ => 0,
    };
    flag == VK_TRUE
}

/// Evaluate all mandatory DXVK 3.1.1 requirements against an enumerated physical device.
/// Returns a list of missing capability descriptions (empty == PASS).
pub fn evaluate_physical_device_gaps(
    api_version: u32,
    max_push_constants_size: u32,
    extensions: &[&str],
    features: &PhysicalFeatureSnapshot,
    has_graphics_queue: bool,
) -> Vec<String> {
    let mut missing = Vec::new();
    if api_version < VK_API_VERSION_1_3 {
        missing.push("Vulkan 1.3 API".to_owned());
    }
    if max_push_constants_size < REQUIRED_PUSH_BYTES {
        missing.push("maxPushConstantsSize >= 256".to_owned());
    }
    for &req_ext in PINNED_DXVK_311_EXTENSIONS {
        if !extensions.contains(&req_ext) {
            missing.push(format!("extension {req_ext}"));
        }
    }
    for &(structure, field) in PINNED_DXVK_311_FEATURES {
        if !snapshot_has_feature(features, structure, field) {
            missing.push(format!("feature {structure}.{field}"));
        }
    }
    if extensions.contains(&"VK_EXT_transform_feedback")
        && features.transform_feedback.transformFeedback != VK_TRUE
    {
        missing.push("feature transform_feedback.transformFeedback".to_owned());
    }
    if !has_graphics_queue {
        missing.push("VK_QUEUE_GRAPHICS_BIT queue".to_owned());
    }
    missing
}

/// Validate a WDDM `AdapterInfo` returned by `D3DKMTQueryAdapterInfo(KMTQAITYPE_UMDRIVERPRIVATE)`.
pub fn adapter_info_matches_contract(info: &AdapterInfo) -> bool {
    info.magic == MAGIC && info.version == VERSION && info.size == INFO_BYTES
}

/// Validate a Windows absolute file path passed via `QLG_TEST_*` environment variables.
pub fn is_valid_windows_absolute_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive_abs = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/');
    let unc_abs = bytes.len() >= 5 && bytes[0] == b'\\' && bytes[1] == b'\\';
    drive_abs || unc_abs
}

/// Result of running the native Windows Vulkan capability probe.
pub struct ProbeSuccess {
    pub luid: LUID,
    pub vendor_id: u32,
    pub device_id: u32,
    pub loader_path: String,
    pub manifest_path: String,
}

#[derive(Debug)]
pub struct ProbeFailure {
    pub exit_code: i32,
    pub message: String,
}

fn require_env_file(name: &str) -> Result<String, ProbeFailure> {
    let val = env::var(name).unwrap_or_default();
    if val.is_empty() || !is_valid_windows_absolute_path(&val) || !Path::new(&val).is_file() {
        return Err(ProbeFailure {
            exit_code: EXIT_INVALID_SELECTION,
            message: format!("Required private file environment variable missing or invalid: {name}."),
        });
    }
    Ok(val)
}

/// Reject Wine by checking `ntdll.dll` for `wine_get_version`.
pub fn reject_wine() -> Result<(), ProbeFailure> {
    unsafe {
        let ntdll = sys::GetModuleHandleW(to_wide("ntdll.dll").as_ptr());
        if !ntdll.is_null() && !sys::GetProcAddress(ntdll, c"wine_get_version".as_ptr()).is_null() {
            return Err(ProbeFailure {
                exit_code: EXIT_WINE_REJECTED,
                message: "Wine is not native Windows acceptance.".to_owned(),
            });
        }
    }
    Ok(())
}

/// Verify the selected LUID corresponds to a started Qemu-Lightning WDDM miniport adapter.
fn verify_lightning_wddm_adapter(luid: LUID) -> Result<(), ProbeFailure> {
    type PfnOpen = unsafe extern "system" fn(*mut D3DKMT_OPENADAPTERFROMLUID) -> NTSTATUS;
    type PfnQuery = unsafe extern "system" fn(*const D3DKMT_QUERYADAPTERINFO) -> NTSTATUS;
    type PfnClose = unsafe extern "system" fn(*const D3DKMT_CLOSEADAPTER) -> NTSTATUS;

    unsafe {
        let gdi32 = sys::LoadLibraryW(to_wide("gdi32.dll").as_ptr());
        if gdi32.is_null() {
            return Err(ProbeFailure {
                exit_code: EXIT_FAILED_OPERATION,
                message: "gdi32.dll unavailable.".to_owned(),
            });
        }
        let open: Option<PfnOpen> = get_proc(gdi32, "D3DKMTOpenAdapterFromLuid");
        let query: Option<PfnQuery> = get_proc(gdi32, "D3DKMTQueryAdapterInfo");
        let close: Option<PfnClose> = get_proc(gdi32, "D3DKMTCloseAdapter");
        let (Some(open), Some(query), Some(close)) = (open, query, close) else {
            return Err(ProbeFailure {
                exit_code: EXIT_FAILED_OPERATION,
                message: "WDDM D3DKMT adapter query exports unavailable.".to_owned(),
            });
        };
        let mut opened = D3DKMT_OPENADAPTERFROMLUID {
            AdapterLuid: luid,
            hAdapter: 0,
        };
        if open(&mut opened) != 0 || opened.hAdapter == 0 {
            return Err(ProbeFailure {
                exit_code: EXIT_INVALID_SELECTION,
                message: "Selected adapter LUID could not be opened through WDDM.".to_owned(),
            });
        }
        let mut info = AdapterInfo {
            magic: 0,
            version: 0,
            size: 0,
            render_protocol_version: 0,
            private_commands: 0,
            maximum_dimension: 0,
            reserved: 0,
        };
        let req = D3DKMT_QUERYADAPTERINFO {
            hAdapter: opened.hAdapter,
            Type: KMTQAITYPE_UMDRIVERPRIVATE,
            pPrivateDriverData: &mut info as *mut AdapterInfo as *mut c_void,
            PrivateDriverDataSize: INFO_BYTES,
        };
        let status = query(&req);
        let close_req = D3DKMT_CLOSEADAPTER {
            hAdapter: opened.hAdapter,
        };
        let _ = close(&close_req);
        if status != 0 || !adapter_info_matches_contract(&info) {
            return Err(ProbeFailure {
                exit_code: EXIT_INVALID_SELECTION,
                message: "Selected adapter LUID is not a started Qemu-Lightning WDDM adapter."
                    .to_owned(),
            });
        }
    }
    Ok(())
}

/// Run the full exclusive Vulkan 1.3 + DXVK 3.1.1 capability probe on the selected LUID.
pub fn run_native_vulkan_probe() -> Result<ProbeSuccess, ProbeFailure> {
    reject_wine()?;

    let luid_text = env::var("QLG_TEST_ADAPTER_LUID").unwrap_or_default();
    let luid = parse_luid_hex(&luid_text).ok_or_else(|| ProbeFailure {
        exit_code: EXIT_INVALID_SELECTION,
        message: "QLG_TEST_ADAPTER_LUID must be 16 hex digits.".to_owned(),
    })?;
    verify_lightning_wddm_adapter(luid)?;

    let loader_path = require_env_file("QLG_TEST_LOADER_PATH")?;
    let icd_path = require_env_file("QLG_TEST_ICD_PATH")?;
    let manifest_path = require_env_file("QLG_TEST_DRIVER_MANIFEST")?;

    unsafe {
        let loader = sys::LoadLibraryExW(
            to_wide(&loader_path).as_ptr(),
            ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        let icd = sys::LoadLibraryExW(
            to_wide(&icd_path).as_ptr(),
            ptr::null_mut(),
            LOAD_WITH_ALTERED_SEARCH_PATH,
        );
        if loader.is_null() || icd.is_null() {
            if !icd.is_null() {
                sys::FreeLibrary(icd);
            }
            if !loader.is_null() {
                sys::FreeLibrary(loader);
            }
            return Err(ProbeFailure {
                exit_code: EXIT_FAILED_OPERATION,
                message: "Could not load private Vulkan loader or guest Venus ICD.".to_owned(),
            });
        }

        let probe_res = probe_loaded_vulkan(loader, icd, luid, &loader_path, &manifest_path);
        sys::FreeLibrary(icd);
        sys::FreeLibrary(loader);
        probe_res
    }
}

unsafe fn probe_loaded_vulkan(
    loader: HMODULE,
    icd: HMODULE,
    luid: LUID,
    loader_path: &str,
    manifest_path: &str,
) -> Result<ProbeSuccess, ProbeFailure> {
    type PfnCreateInstance = unsafe extern "system" fn(
        *const VkInstanceCreateInfo,
        *const c_void,
        *mut VkInstance,
    ) -> VkResult;
    type PfnDestroyInstance = unsafe extern "system" fn(VkInstance, *const c_void);
    type PfnEnumPhysDevs =
        unsafe extern "system" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
    type PfnGetProps2 =
        unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceProperties2);
    type PfnGetFeats2 =
        unsafe extern "system" fn(VkPhysicalDevice, *mut VkPhysicalDeviceFeatures2);
    type PfnEnumDevExts = unsafe extern "system" fn(
        VkPhysicalDevice,
        *const c_char,
        *mut u32,
        *mut VkExtensionProperties,
    ) -> VkResult;
    type PfnGetQueueProps =
        unsafe extern "system" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);

    let loader_gpa: Option<PFN_vkGetInstanceProcAddr> = get_proc(loader, "vkGetInstanceProcAddr");
    let icd_gpa: Option<PFN_vkGetInstanceProcAddr> = get_proc(icd, "vk_icdGetInstanceProcAddr");
    let (Some(loader_gpa), Some(icd_gpa)) = (loader_gpa, icd_gpa) else {
        return Err(ProbeFailure {
            exit_code: EXIT_FAILED_OPERATION,
            message: "Private Vulkan loader or ICD lacks required proc-address export.".to_owned(),
        });
    };

    let create_ptr = loader_gpa(ptr::null_mut(), c"vkCreateInstance".as_ptr());
    if create_ptr.is_null() {
        return Err(ProbeFailure {
            exit_code: EXIT_FAILED_OPERATION,
            message: "vkCreateInstance unavailable from private loader.".to_owned(),
        });
    }
    let create_instance: PfnCreateInstance = core::mem::transmute(create_ptr);

    let driver = VkDirectDriverLoadingInfoLUNARG {
        sType: VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG,
        pNext: ptr::null_mut(),
        flags: 0,
        pfnGetInstanceProcAddr: icd_gpa,
    };
    let drivers = VkDirectDriverLoadingListLUNARG {
        sType: VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG,
        pNext: ptr::null(),
        mode: VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG,
        driverCount: 1,
        pDrivers: &driver,
    };
    let app = VkApplicationInfo {
        sType: VK_STRUCTURE_TYPE_APPLICATION_INFO,
        pNext: ptr::null(),
        pApplicationName: c"LightningD3dBridgeSmoke".as_ptr(),
        applicationVersion: 1,
        pEngineName: c"QemuLightning".as_ptr(),
        engineVersion: 1,
        apiVersion: VK_API_VERSION_1_3,
    };
    let inst_ext = c"VK_LUNARG_direct_driver_loading".as_ptr();
    let ci = VkInstanceCreateInfo {
        sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        pNext: &drivers as *const _ as *const c_void,
        flags: 0,
        pApplicationInfo: &app,
        enabledLayerCount: 0,
        ppEnabledLayerNames: ptr::null(),
        enabledExtensionCount: 1,
        ppEnabledExtensionNames: &inst_ext,
    };
    let mut instance: VkInstance = ptr::null_mut();
    if create_instance(&ci, ptr::null(), &mut instance) != VK_SUCCESS || instance.is_null() {
        return Err(ProbeFailure {
            exit_code: EXIT_FAILED_OPERATION,
            message: "Exclusive direct-driver vkCreateInstance failed.".to_owned(),
        });
    }

    let destroy_instance: Option<PfnDestroyInstance> = {
        let p = loader_gpa(instance, c"vkDestroyInstance".as_ptr());
        if p.is_null() {
            None
        } else {
            Some(core::mem::transmute(p))
        }
    };

    let res = (|| -> Result<ProbeSuccess, ProbeFailure> {
        let resolve = |name: &CStr| -> Result<PFN_vkVoidFunction, ProbeFailure> {
            let p = loader_gpa(instance, name.as_ptr());
            if p.is_null() {
                Err(ProbeFailure {
                    exit_code: EXIT_FAILED_OPERATION,
                    message: format!("Missing Vulkan instance entry point: {}", name.to_string_lossy()),
                })
            } else {
                Ok(p)
            }
        };
        let enum_phys: PfnEnumPhysDevs = core::mem::transmute(resolve(c"vkEnumeratePhysicalDevices")?);
        let get_props2: PfnGetProps2 =
            core::mem::transmute(resolve(c"vkGetPhysicalDeviceProperties2")?);
        let get_feats2: PfnGetFeats2 =
            core::mem::transmute(resolve(c"vkGetPhysicalDeviceFeatures2")?);
        let enum_exts: PfnEnumDevExts =
            core::mem::transmute(resolve(c"vkEnumerateDeviceExtensionProperties")?);
        let get_queues: PfnGetQueueProps =
            core::mem::transmute(resolve(c"vkGetPhysicalDeviceQueueFamilyProperties")?);

        let mut count = 0u32;
        if enum_phys(instance, &mut count, ptr::null_mut()) != VK_SUCCESS || count == 0 {
            return Err(ProbeFailure {
                exit_code: EXIT_UNSUPPORTED_VULKAN,
                message: "Guest Venus ICD exposed no physical Vulkan devices.".to_owned(),
            });
        }
        let mut devs = vec![ptr::null_mut(); count as usize];
        if enum_phys(instance, &mut count, devs.as_mut_ptr()) != VK_SUCCESS {
            return Err(ProbeFailure {
                exit_code: EXIT_FAILED_OPERATION,
                message: "vkEnumeratePhysicalDevices failed.".to_owned(),
            });
        }

        let mut expected_luid = [0u8; 8];
        expected_luid[0..4].copy_from_slice(&luid.low_part.to_le_bytes());
        expected_luid[4..8].copy_from_slice(&luid.high_part.to_le_bytes());

        let mut matched: Option<(VkPhysicalDevice, VkPhysicalDeviceProperties)> = None;
        for &phys in &devs {
            let mut id_props = VkPhysicalDeviceIDProperties::default();
            let mut props2 = VkPhysicalDeviceProperties2 {
                sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2,
                pNext: &mut id_props as *mut _ as *mut c_void,
                properties: VkPhysicalDeviceProperties::default(),
            };
            get_props2(phys, &mut props2);
            if id_props.deviceLUIDValid == VK_TRUE && id_props.deviceLUID == expected_luid {
                matched = Some((phys, props2.properties));
                break;
            }
        }
        let Some((phys, props)) = matched else {
            return Err(ProbeFailure {
                exit_code: EXIT_INVALID_SELECTION,
                message: "Selected WDDM adapter LUID did not match any guest Venus Vulkan device."
                    .to_owned(),
            });
        };

        let mut ext_count = 0u32;
        if enum_exts(phys, ptr::null(), &mut ext_count, ptr::null_mut()) != VK_SUCCESS {
            return Err(ProbeFailure {
                exit_code: EXIT_FAILED_OPERATION,
                message: "vkEnumerateDeviceExtensionProperties count failed.".to_owned(),
            });
        }
        let mut ext_props = vec![VkExtensionProperties::default(); ext_count as usize];
        if ext_count > 0
            && enum_exts(phys, ptr::null(), &mut ext_count, ext_props.as_mut_ptr()) != VK_SUCCESS
        {
            return Err(ProbeFailure {
                exit_code: EXIT_FAILED_OPERATION,
                message: "vkEnumerateDeviceExtensionProperties failed.".to_owned(),
            });
        }
        let ext_names: Vec<&str> = ext_props
            .iter()
            .filter_map(|e| CStr::from_ptr(e.extensionName.as_ptr()).to_str().ok())
            .collect();

        let mut snap = PhysicalFeatureSnapshot::default();
        snap.transform_feedback.pNext = ptr::null_mut();
        snap.depth_clip.pNext = &mut snap.transform_feedback as *mut _ as *mut c_void;
        snap.maintenance6.pNext = &mut snap.depth_clip as *mut _ as *mut c_void;
        snap.maintenance5.pNext = &mut snap.maintenance6 as *mut _ as *mut c_void;
        snap.robustness.pNext = &mut snap.maintenance5 as *mut _ as *mut c_void;
        snap.vk13.pNext = &mut snap.robustness as *mut _ as *mut c_void;
        snap.vk12.pNext = &mut snap.vk13 as *mut _ as *mut c_void;
        snap.vk11.pNext = &mut snap.vk12 as *mut _ as *mut c_void;
        let mut feats2 = VkPhysicalDeviceFeatures2 {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
            pNext: &mut snap.vk11 as *mut _ as *mut c_void,
            features: VkPhysicalDeviceFeatures::default(),
        };
        get_feats2(phys, &mut feats2);
        snap.core = feats2.features;

        let mut q_count = 0u32;
        get_queues(phys, &mut q_count, ptr::null_mut());
        let mut queues = vec![VkQueueFamilyProperties::default(); q_count as usize];
        if q_count > 0 {
            get_queues(phys, &mut q_count, queues.as_mut_ptr());
        }
        let has_graphics = queues
            .iter()
            .any(|q| q.queueCount > 0 && (q.queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0);

        let gaps = evaluate_physical_device_gaps(
            props.apiVersion,
            props.limits.maxPushConstantsSize,
            &ext_names,
            &snap,
            has_graphics,
        );
        if !gaps.is_empty() {
            return Err(ProbeFailure {
                exit_code: EXIT_UNSUPPORTED_VULKAN,
                message: format!(
                    "FAIL: guest Venus Vulkan lacks pinned DXVK {PINNED_DXVK_311_RELEASE} requirements: {}",
                    gaps.join(", ")
                ),
            });
        }

        println!(
            "PASS: genuine DXVK {PINNED_DXVK_311_RELEASE} mandatory physical Vulkan requirements."
        );
        Ok(ProbeSuccess {
            luid,
            vendor_id: props.vendorID,
            device_id: props.deviceID,
            loader_path: loader_path.to_owned(),
            manifest_path: manifest_path.to_owned(),
        })
    })();

    if let Some(destroy) = destroy_instance {
        destroy(instance, ptr::null());
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn full_dxvk_311_snapshot() -> PhysicalFeatureSnapshot {
        let mut s = PhysicalFeatureSnapshot::default();
        s.core.robustBufferAccess = VK_TRUE;
        s.core.fullDrawIndexUint32 = VK_TRUE;
        s.core.imageCubeArray = VK_TRUE;
        s.core.independentBlend = VK_TRUE;
        s.core.geometryShader = VK_TRUE;
        s.core.sampleRateShading = VK_TRUE;
        s.core.dualSrcBlend = VK_TRUE;
        s.core.logicOp = VK_TRUE;
        s.core.multiDrawIndirect = VK_TRUE;
        s.core.drawIndirectFirstInstance = VK_TRUE;
        s.core.depthClamp = VK_TRUE;
        s.core.depthBiasClamp = VK_TRUE;
        s.core.fillModeNonSolid = VK_TRUE;
        s.core.depthBounds = VK_TRUE;
        s.core.samplerAnisotropy = VK_TRUE;
        s.core.occlusionQueryPrecise = VK_TRUE;
        s.core.fragmentStoresAndAtomics = VK_TRUE;
        s.core.shaderImageGatherExtended = VK_TRUE;
        s.core.shaderStorageImageExtendedFormats = VK_TRUE;
        s.core.shaderClipDistance = VK_TRUE;
        s.core.shaderCullDistance = VK_TRUE;
        s.vk11.shaderDrawParameters = VK_TRUE;
        s.vk12.drawIndirectCount = VK_TRUE;
        s.vk12.samplerMirrorClampToEdge = VK_TRUE;
        s.vk12.hostQueryReset = VK_TRUE;
        s.vk12.timelineSemaphore = VK_TRUE;
        s.vk12.imagelessFramebuffer = VK_TRUE;
        s.vk12.uniformBufferStandardLayout = VK_TRUE;
        s.vk12.separateDepthStencilLayouts = VK_TRUE;
        s.vk12.shaderOutputViewportIndex = VK_TRUE;
        s.vk12.shaderOutputLayer = VK_TRUE;
        s.vk13.synchronization2 = VK_TRUE;
        s.vk13.dynamicRendering = VK_TRUE;
        s.vk13.maintenance4 = VK_TRUE;
        s.robustness.robustBufferAccess2 = VK_TRUE;
        s.robustness.robustImageAccess2 = VK_TRUE;
        s.robustness.nullDescriptor = VK_TRUE;
        s.maintenance5.maintenance5 = VK_TRUE;
        s.maintenance6.maintenance6 = VK_TRUE;
        s.depth_clip.depthClipEnable = VK_TRUE;
        s.transform_feedback.transformFeedback = VK_TRUE;
        s
    }

    #[test]
    fn full_dxvk_311_snapshot_passes_with_zero_gaps() {
        let snap = full_dxvk_311_snapshot();
        let gaps = evaluate_physical_device_gaps(
            VK_API_VERSION_1_3,
            256,
            PINNED_DXVK_311_EXTENSIONS,
            &snap,
            true,
        );
        assert!(gaps.is_empty(), "unexpected gaps: {gaps:?}");
    }

    #[test]
    fn catches_missing_api_push_ext_feature_and_transform_feedback() {
        let mut snap = full_dxvk_311_snapshot();
        snap.vk13.dynamicRendering = 0;
        snap.transform_feedback.transformFeedback = 0;
        let mut exts = PINNED_DXVK_311_EXTENSIONS.to_vec();
        exts.pop(); // drop VK_EXT_depth_clip_enable
        exts.push("VK_EXT_transform_feedback");
        let gaps = evaluate_physical_device_gaps((1 << 22) | (2 << 12), 128, &exts, &snap, false);
        assert!(gaps.iter().any(|g| g.contains("Vulkan 1.3")));
        assert!(gaps.iter().any(|g| g.contains("256")));
        assert!(gaps.iter().any(|g| g.contains("VK_EXT_depth_clip_enable")));
        assert!(gaps.iter().any(|g| g.contains("vk13.dynamicRendering")));
        assert!(gaps.iter().any(|g| g.contains("transformFeedback")));
        assert!(gaps.iter().any(|g| g.contains("VK_QUEUE_GRAPHICS_BIT")));
    }

    #[test]
    fn validates_contract_adapter_info_and_windows_paths() {
        assert!(adapter_info_matches_contract(&AdapterInfo::new()));
        let mut bad = AdapterInfo::new();
        bad.magic = 0;
        assert!(!adapter_info_matches_contract(&bad));
        assert!(is_valid_windows_absolute_path("C:\\ProgramData\\vulkan-1.dll"));
        assert!(is_valid_windows_absolute_path("\\\\server\\share\\icd.dll"));
        assert!(!is_valid_windows_absolute_path("vulkan-1.dll"));
        assert!(!is_valid_windows_absolute_path(".\\QemuLightningVulkan.dll"));
    }
}
