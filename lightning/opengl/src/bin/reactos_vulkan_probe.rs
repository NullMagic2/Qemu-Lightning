// Module: qemu_lightning.opengl.reactos_vulkan_probe
// Purpose: Report actual NT5 Venus Vulkan adapter identity without changing display/PnP registration.
// Created: 2026-12-25
// Architecture: Pure-Rust replacement for reactos_vulkan_probe.cpp using packaged Khronos loader & manifest.

use lightning_opengl::gl_acceptance::bind_proc;
use lightning_opengl::runtime::{
    configure_runtime, sibling_file, verify_loaded_module, wide_slice_to_string, ScopedHandle,
};
use lightning_opengl::win_ffi::{sys, to_wide, *};
use std::ffi::c_void;
use std::process::ExitCode;
use std::ptr::{null, null_mut};

const MAXIMUM_REPORT_BYTES: usize = 65_536;
const MAXIMUM_DEVICES: usize = 16;
const AMD_VENDOR: u32 = 0x1002;
const NAVI31_DEVICE: u32 = 0x744c;
const LIGHTNING_PREFIX: &[u8] = b"QEMU Lightning Venus (";

fn write_all(handle: HANDLE, mut data: &[u8]) -> bool {
    while !data.is_empty() {
        let mut written = 0u32;
        if unsafe {
            sys::WriteFile(
                handle,
                data.as_ptr().cast::<c_void>(),
                data.len() as DWORD,
                &mut written,
                null_mut(),
            )
        } == FALSE
            || written == 0
        {
            return false;
        }
        data = &data[written as usize..];
    }
    true
}

struct Report {
    output: ScopedHandle,
    count: usize,
    good: bool,
}

impl Report {
    fn new() -> Self {
        Self {
            output: ScopedHandle::invalid(),
            count: 0,
            good: true,
        }
    }

    fn open(&mut self, path: &str) -> bool {
        let bytes = path.as_bytes();
        if bytes.len() < 4 || bytes.len() >= 32_767 || bytes[1] != b':' || bytes[2] != b'\\' {
            return false;
        }
        let lower = path.to_ascii_lowercase();
        if !lower.ends_with(".txt") && !lower.ends_with(".log") {
            return false;
        }
        let path_w = to_wide(path);
        self.output = ScopedHandle(unsafe {
            sys::CreateFileW(
                path_w.as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ,
                null(),
                CREATE_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                null_mut(),
            )
        });
        self.output.is_valid() && unsafe { sys::GetFileType(self.output.0) } == FILE_TYPE_DISK
    }

    fn line(&mut self, key: &str, value: &str) {
        let text = format!("{key}={value}\r\n");
        if text.len() > MAXIMUM_REPORT_BYTES.saturating_sub(self.count) {
            self.good = false;
            return;
        }
        self.count += text.len();
        let console = unsafe { sys::GetStdHandle(STD_OUTPUT_HANDLE) };
        if !console.is_null() && console != INVALID_HANDLE_VALUE {
            write_all(console, text.as_bytes());
        }
        if self.output.is_valid()
            && (!write_all(self.output.0, text.as_bytes())
                || unsafe { sys::FlushFileBuffers(self.output.0) } == FALSE)
        {
            self.good = false;
        }
    }

    fn number(&mut self, key: &str, value: u32) {
        self.line(key, &format!("0x{value:08x}"));
    }
}

fn bounded_text(raw: &[u8]) -> String {
    let Some(end) = raw.iter().position(|&b| b == 0) else {
        return "<unterminated>".into();
    };
    let mut out = String::with_capacity(end);
    for &b in &raw[..end] {
        if b < b' ' || b == b'\\' {
            out.push_str(&format!("\\x{b:02x}"));
        } else {
            out.push(b as char);
        }
    }
    out
}

fn uuid_string(uuid: &[u8; VK_UUID_SIZE]) -> String {
    let mut out = String::with_capacity(VK_UUID_SIZE * 2);
    for &b in uuid {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

unsafe fn bind_instance<T: Copy>(get: PFN_vkGetInstanceProcAddr, inst: VkInstance, name_z: &[u8]) -> Option<T> {
    let fp = get(inst, name_z.as_ptr())?;
    debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of_val(&fp));
    Some(std::mem::transmute_copy(&fp))
}

struct InstanceGuard {
    instance: VkInstance,
    destroy: Option<PFN_vkDestroyInstance>,
}

impl Drop for InstanceGuard {
    fn drop(&mut self) {
        if !self.instance.is_null() {
            if let Some(destroy) = self.destroy {
                unsafe { destroy(self.instance, null()) };
            }
        }
    }
}

fn inspect(report: &mut Report) -> bool {
    let manifest = match configure_runtime() {
        Ok(m) => m,
        Err(err) => {
            report.number("CONFIGURE_ERROR", err);
            return false;
        }
    };
    let (Ok(loader_path), Ok(icd_path)) = (
        sibling_file("vulkan-1.dll"),
        sibling_file("QemuLightningVulkan.dll"),
    ) else {
        return false;
    };
    report.line("MANIFEST", &wide_slice_to_string(&manifest));
    report.line("VULKAN_STAGE", "load_packaged_loader");

    let loader = unsafe { sys::LoadLibraryExW(loader_path.as_ptr(), null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
    if loader.is_null() {
        report.number("LOADER_ERROR", unsafe { sys::GetLastError() });
        return false;
    }
    let actual = match verify_loaded_module(loader, &loader_path) {
        Ok(p) => p,
        Err(err) => {
            report.number("MODULE_ERROR", err);
            return false;
        }
    };
    report.line("LOADER_MODULE", &wide_slice_to_string(&actual));
    let mut retained: HMODULE = null_mut();
    if unsafe { sys::GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, actual.as_ptr(), &mut retained) } == FALSE
        || retained != loader
    {
        return false;
    }

    let Some(get): Option<PFN_vkGetInstanceProcAddr> =
        (unsafe { bind_proc(loader, b"vkGetInstanceProcAddr\0") })
    else {
        return false;
    };
    let Some(create): Option<PFN_vkCreateInstance> =
        (unsafe { bind_instance(get, null_mut(), b"vkCreateInstance\0") })
    else {
        return false;
    };

    let app_name = b"Lightning NT5 Vulkan identity probe\0";
    let app = VkApplicationInfo {
        sType: VK_STRUCTURE_TYPE_APPLICATION_INFO,
        pNext: null(),
        pApplicationName: app_name.as_ptr(),
        applicationVersion: 0,
        pEngineName: null(),
        engineVersion: 0,
        apiVersion: VK_API_VERSION_1_1,
    };
    let req = VkInstanceCreateInfo {
        sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
        pNext: null(),
        flags: 0,
        pApplicationInfo: &app,
        enabledLayerCount: 0,
        ppEnabledLayerNames: null(),
        enabledExtensionCount: 0,
        ppEnabledExtensionNames: null(),
    };
    report.line("VULKAN_STAGE", "create_instance");
    let mut guard = InstanceGuard {
        instance: null_mut(),
        destroy: None,
    };
    let created = unsafe { create(&req, null(), &mut guard.instance) };
    report.number("CREATE_INSTANCE_RESULT", created as u32);
    if created != VK_SUCCESS {
        return false;
    }
    guard.destroy = unsafe { bind_instance(get, guard.instance, b"vkDestroyInstance\0") };
    if guard.destroy.is_none() {
        return false;
    }

    let icd = unsafe { sys::GetModuleHandleW(icd_path.as_ptr()) };
    let icd_actual = if icd.is_null() {
        Err(ERROR_MOD_NOT_FOUND)
    } else {
        verify_loaded_module(icd, &icd_path)
    };
    let icd_actual = match icd_actual {
        Ok(p) => p,
        Err(err) => {
            report.number("ICD_MODULE_ERROR", err);
            return false;
        }
    };
    report.line("ICD_MODULE", &wide_slice_to_string(&icd_actual));
    if unsafe { sys::GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_PIN, icd_actual.as_ptr(), &mut retained) } == FALSE
        || retained != icd
    {
        return false;
    }

    let Some(enumerate): Option<PFN_vkEnumeratePhysicalDevices> =
        (unsafe { bind_instance(get, guard.instance, b"vkEnumeratePhysicalDevices\0") })
    else {
        return false;
    };
    let Some(get_props2): Option<PFN_vkGetPhysicalDeviceProperties2> =
        (unsafe { bind_instance(get, guard.instance, b"vkGetPhysicalDeviceProperties2\0") })
    else {
        return false;
    };

    report.line("VULKAN_STAGE", "enumerate_actual_devices");
    let mut count = 0u32;
    let counted = unsafe { enumerate(guard.instance, &mut count, null_mut()) };
    report.number("ENUMERATE_COUNT_RESULT", counted as u32);
    report.number("PHYSICAL_DEVICE_COUNT", count);
    if counted != VK_SUCCESS || count == 0 || (count as usize) > MAXIMUM_DEVICES {
        return false;
    }
    let mut devices = [null_mut(); MAXIMUM_DEVICES];
    let mut received = count;
    let enumerated = unsafe { enumerate(guard.instance, &mut received, devices.as_mut_ptr()) };
    report.number("ENUMERATE_DEVICES_RESULT", enumerated as u32);
    report.number("PHYSICAL_DEVICES_RECEIVED", received);
    if enumerated != VK_SUCCESS || received > count {
        return false;
    }

    let mut matched = 0u32;
    for (idx, &device) in devices[..received as usize].iter().enumerate() {
        let mut identity = VkPhysicalDeviceIDProperties {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES,
            pNext: null_mut(),
            deviceUUID: [0; VK_UUID_SIZE],
            driverUUID: [0; VK_UUID_SIZE],
            deviceLUID: [0; VK_LUID_SIZE],
            deviceNodeMask: 0,
            deviceLUIDValid: 0,
        };
        let mut observed: VkPhysicalDeviceProperties2 = unsafe { std::mem::zeroed() };
        observed.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        observed.pNext = (&mut identity as *mut VkPhysicalDeviceIDProperties).cast::<c_void>();
        unsafe { get_props2(device, &mut observed) };
        report.number("PHYSICAL_INDEX", idx as u32);
        report.line("DEVICE_NAME", &bounded_text(&observed.properties.deviceName));
        report.number("VENDOR_ID", observed.properties.vendorID);
        report.number("DEVICE_ID", observed.properties.deviceID);
        report.number("DEVICE_TYPE", observed.properties.deviceType);
        report.number("API_VERSION", observed.properties.apiVersion);
        report.line("DEVICE_UUID", &uuid_string(&identity.deviceUUID));
        report.number("DEVICE_LUID_VALID", identity.deviceLUIDValid);

        let is_lightning = observed.properties.deviceName.starts_with(LIGHTNING_PREFIX);
        let is_amd = observed.properties.vendorID == AMD_VENDOR && observed.properties.deviceID == NAVI31_DEVICE;
        let is_hw = observed.properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU;
        if is_lightning && is_amd && is_hw && identity.deviceLUIDValid == VK_FALSE {
            matched += 1;
        }
    }
    report.line("OBSERVED_LIGHTNING_AMD_NAVI31", if matched == 1 { "yes" } else { "no" });
    matched == 1 && report.good
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut report = Report::new();
    match args.as_slice() {
        [] => {}
        [flag, path] if flag == "--output" => {
            if !report.open(path) {
                eprintln!("Output must be a writable absolute local .txt or .log file.");
                return ExitCode::from(2);
            }
        }
        _ => {
            eprintln!("Usage: QemuLightningVulkanProbe.exe [--output C:\\absolute\\report.txt]");
            return ExitCode::from(2);
        }
    }
    report.line("VULKAN_PROBE", "identity only; no PnP changes or rendering claim");
    let matched = inspect(&mut report);
    report.line(
        "VULKAN_PROBE_RESULT",
        if matched {
            "AMD_NAVI31_OBSERVED"
        } else {
            "UNAVAILABLE_OR_NOT_MATCHED"
        },
    );
    if matched && report.good {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
