//! Module: lightning.guest_vulkan.acceptance
//! Purpose: Require guest-visible Vulkan and verify a real submitted image readback.
//! Created: 2026-12-25
//! Architecture: Pure-Rust replacement for `acceptance.cpp`. Loads the Windows Khronos
//! loader dynamically via `acceptance_common`, validates LUID/device prefix, executes
//! clear+copy-to-buffer+fence+map+pixel verification, and supports `QLG_TEST_ABORT_AFTER_MAP`.

#![allow(non_snake_case)]

use lightning_guest_vulkan::acceptance_common::{
    self as ac, cstr_to_string, env_flag, exact_module, hex_bytes, parse_luid_hex,
    private_file_env, sys, to_wide, verify_rgba_buffer, HMODULE, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR,
    LOAD_LIBRARY_SEARCH_SYSTEM32, VK_ACCESS_HOST_READ_BIT, VK_ACCESS_TRANSFER_READ_BIT,
    VK_ACCESS_TRANSFER_WRITE_BIT, VK_API_VERSION_1_1, VK_BUFFER_USAGE_TRANSFER_DST_BIT,
    VK_COMMAND_BUFFER_LEVEL_PRIMARY, VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
    VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG, VK_FORMAT_R8G8B8A8_UNORM,
    VK_IMAGE_ASPECT_COLOR_BIT, VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
    VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL, VK_IMAGE_LAYOUT_UNDEFINED, VK_IMAGE_TILING_OPTIMAL,
    VK_IMAGE_TYPE_2D, VK_IMAGE_USAGE_TRANSFER_DST_BIT, VK_IMAGE_USAGE_TRANSFER_SRC_BIT,
    VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME, VK_MAX_MEMORY_TYPES,
    VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
    VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT, VK_NULL_HANDLE_PTR, VK_NULL_HANDLE_U64,
    VK_PHYSICAL_DEVICE_TYPE_CPU, VK_PIPELINE_STAGE_HOST_BIT, VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
    VK_PIPELINE_STAGE_TRANSFER_BIT, VK_QUEUE_FAMILY_IGNORED, VK_QUEUE_GRAPHICS_BIT,
    VK_SAMPLE_COUNT_1_BIT, VK_STRUCTURE_TYPE_APPLICATION_INFO,
    VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO, VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
    VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO, VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
    VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO, VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
    VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
    VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG,
    VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG, VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
    VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO, VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
    VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO, VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
    VK_STRUCTURE_TYPE_SUBMIT_INFO, VK_SUCCESS, VK_TRUE, VK_WHOLE_SIZE,
};
use std::ffi::c_void;
use std::ptr::{null, null_mut};

const QLV_MAX_DEVICES: usize = 16;
const QLV_MAX_QUEUES: usize = 32;
const QLV_WIDTH: u32 = 64;
const QLV_HEIGHT: u32 = 48;
const QLV_PIXEL_BYTES: u32 = 4;
const QLV_IMAGE_BYTES: u64 = (QLV_WIDTH * QLV_HEIGHT * QLV_PIXEL_BYTES) as u64;
const QLV_FENCE_TIMEOUT_NS: u64 = 5_000_000_000;
const QLV_COLOR: [u8; 4] = [17, 85, 204, 255];
const QLV_DEVICE_PREFIX: &str = "QEMU Lightning";
const QLV_INJECTED_PROCESS_EXIT: u32 = 42;

fn fail(stage: &str, status: u32) -> bool {
    println!("FAIL: {stage} status=0x{status:08x}");
    false
}

fn vk_ok(result: ac::VkResult, stage: &str) -> bool {
    result == VK_SUCCESS || fail(stage, result as u32)
}

unsafe fn load_instance_fn<T>(
    gipa: ac::PfnVkGetInstanceProcAddr,
    inst: ac::VkInstance,
    name: &[u8],
) -> Option<T> {
    let f = gipa(inst, name.as_ptr())?;
    Some(core::mem::transmute_copy(&f))
}

unsafe fn load_device_fn<T>(
    gdpa: ac::PfnVkGetDeviceProcAddr,
    dev: ac::VkDevice,
    name: &[u8],
) -> Option<T> {
    let f = gdpa(dev, name.as_ptr())?;
    Some(core::mem::transmute_copy(&f))
}

struct VulkanSession {
    module: HMODULE,
    private_icd: HMODULE,
    instance: ac::VkInstance,
    physical: ac::VkPhysicalDevice,
    device: ac::VkDevice,
    queue: ac::VkQueue,
    image: ac::VkImage,
    buffer: ac::VkBuffer,
    image_memory: ac::VkDeviceMemory,
    buffer_memory: ac::VkDeviceMemory,
    pool: ac::VkCommandPool,
    fence: ac::VkFence,
    mapped: *mut c_void,
    family: u32,
    memory: ac::VkPhysicalDeviceMemoryProperties,
    gipa: Option<ac::PfnVkGetInstanceProcAddr>,
    gdpa: Option<ac::PfnVkGetDeviceProcAddr>,
}

impl Default for VulkanSession {
    fn default() -> Self {
        Self {
            module: null_mut(),
            private_icd: null_mut(),
            instance: VK_NULL_HANDLE_PTR,
            physical: VK_NULL_HANDLE_PTR,
            device: VK_NULL_HANDLE_PTR,
            queue: VK_NULL_HANDLE_PTR,
            image: VK_NULL_HANDLE_U64,
            buffer: VK_NULL_HANDLE_U64,
            image_memory: VK_NULL_HANDLE_U64,
            buffer_memory: VK_NULL_HANDLE_U64,
            pool: VK_NULL_HANDLE_U64,
            fence: VK_NULL_HANDLE_U64,
            mapped: null_mut(),
            family: 0,
            memory: ac::VkPhysicalDeviceMemoryProperties::default(),
            gipa: None,
            gdpa: None,
        }
    }
}

impl Drop for VulkanSession {
    fn drop(&mut self) {
        unsafe {
            if !self.device.is_null() {
                if let Some(gdpa) = self.gdpa {
                    if let Some(wait_idle) =
                        load_device_fn::<unsafe extern "system" fn(ac::VkDevice) -> ac::VkResult>(
                            gdpa,
                            self.device,
                            b"vkDeviceWaitIdle\0",
                        )
                    {
                        let _ = wait_idle(self.device);
                    }
                    if !self.mapped.is_null() {
                        if let Some(unmap) =
                            load_device_fn::<unsafe extern "system" fn(ac::VkDevice, ac::VkDeviceMemory)>(
                                gdpa,
                                self.device,
                                b"vkUnmapMemory\0",
                            )
                        {
                            unmap(self.device, self.buffer_memory);
                        }
                    }
                    if self.fence != 0 {
                        if let Some(destroy) = load_device_fn::<
                            unsafe extern "system" fn(ac::VkDevice, ac::VkFence, *const c_void),
                        >(gdpa, self.device, b"vkDestroyFence\0")
                        {
                            destroy(self.device, self.fence, null());
                        }
                    }
                    if self.pool != 0 {
                        if let Some(destroy) = load_device_fn::<
                            unsafe extern "system" fn(ac::VkDevice, ac::VkCommandPool, *const c_void),
                        >(gdpa, self.device, b"vkDestroyCommandPool\0")
                        {
                            destroy(self.device, self.pool, null());
                        }
                    }
                    if self.buffer != 0 {
                        if let Some(destroy) = load_device_fn::<
                            unsafe extern "system" fn(ac::VkDevice, ac::VkBuffer, *const c_void),
                        >(gdpa, self.device, b"vkDestroyBuffer\0")
                        {
                            destroy(self.device, self.buffer, null());
                        }
                    }
                    if self.image != 0 {
                        if let Some(destroy) = load_device_fn::<
                            unsafe extern "system" fn(ac::VkDevice, ac::VkImage, *const c_void),
                        >(gdpa, self.device, b"vkDestroyImage\0")
                        {
                            destroy(self.device, self.image, null());
                        }
                    }
                    if let Some(free_mem) = load_device_fn::<
                        unsafe extern "system" fn(ac::VkDevice, ac::VkDeviceMemory, *const c_void),
                    >(gdpa, self.device, b"vkFreeMemory\0")
                    {
                        if self.buffer_memory != 0 {
                            free_mem(self.device, self.buffer_memory, null());
                        }
                        if self.image_memory != 0 {
                            free_mem(self.device, self.image_memory, null());
                        }
                    }
                    if let Some(destroy_dev) =
                        load_device_fn::<unsafe extern "system" fn(ac::VkDevice, *const c_void)>(
                            gdpa,
                            self.device,
                            b"vkDestroyDevice\0",
                        )
                    {
                        destroy_dev(self.device, null());
                    }
                }
            }
            if !self.instance.is_null() {
                if let Some(gipa) = self.gipa {
                    if let Some(destroy_inst) =
                        load_instance_fn::<unsafe extern "system" fn(ac::VkInstance, *const c_void)>(
                            gipa,
                            self.instance,
                            b"vkDestroyInstance\0",
                        )
                    {
                        destroy_inst(self.instance, null());
                    }
                }
            }
            if !self.private_icd.is_null() {
                let _ = sys::FreeLibrary(self.private_icd);
            }
            if !self.module.is_null() {
                let _ = sys::FreeLibrary(self.module);
            }
        }
    }
}

impl VulkanSession {
    fn initialize(&mut self) -> bool {
        let Some(expected_luid) =
            std::env::var("QLG_TEST_ADAPTER_LUID").ok().and_then(|s| parse_luid_hex(&s))
        else {
            println!("FAIL: QLG_TEST_ADAPTER_LUID must identify our guest DXGI adapter as 16 hexadecimal digits");
            return false;
        };

        let registry_discovery = match env_flag("QLG_TEST_REGISTRY_DISCOVERY") {
            Ok(v) => v,
            Err(_) => return fail("Invalid QLG_TEST_REGISTRY_DISCOVERY", ac::ERROR_BAD_ENVIRONMENT),
        };
        if registry_discovery {
            for var in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES", "VK_ADD_DRIVER_FILES"] {
                if std::env::var_os(var).is_some() {
                    return fail(
                        "Registry discovery forbids driver environment overrides",
                        ac::ERROR_BAD_ENVIRONMENT,
                    );
                }
            }
        }
        let loader_path = match private_file_env("QLG_TEST_LOADER_PATH") {
            Ok(v) => v,
            Err(_) => {
                println!("FAIL: private loader/ICD paths must both name existing absolute files");
                return false;
            }
        };
        let icd_path = match private_file_env("QLG_TEST_ICD_PATH") {
            Ok(v) => v,
            Err(_) => {
                println!("FAIL: private loader/ICD paths must both name existing absolute files");
                return false;
            }
        };
        if loader_path.is_some() != icd_path.is_some() {
            println!("FAIL: private loader/ICD paths must both name existing absolute files");
            return false;
        }

        unsafe {
            self.module = match &loader_path {
                Some(path) => {
                    let w = to_wide(&path.to_string_lossy());
                    sys::LoadLibraryExW(
                        w.as_ptr(),
                        null_mut(),
                        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                    )
                }
                None => {
                    let w = to_wide("vulkan-1.dll");
                    sys::LoadLibraryExW(w.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
                }
            };
            if self.module.is_null() {
                return fail("LoadLibraryExW(native Vulkan loader)", sys::GetLastError());
            }
            if let Some(ref lp) = loader_path {
                if !exact_module(self.module, lp) {
                    println!("FAIL: the loaded Vulkan module differs from the selected native loader");
                    return false;
                }
            }
            let gipa_raw = sys::GetProcAddress(self.module, b"vkGetInstanceProcAddr\0".as_ptr());
            if gipa_raw.is_null() {
                return fail("GetProcAddress(vkGetInstanceProcAddr)", sys::GetLastError());
            }
            let gipa: ac::PfnVkGetInstanceProcAddr = core::mem::transmute(gipa_raw);
            self.gipa = Some(gipa);

            let Some(create_instance) = load_instance_fn::<
                unsafe extern "system" fn(
                    *const ac::VkInstanceCreateInfo,
                    *const c_void,
                    *mut ac::VkInstance,
                ) -> ac::VkResult,
            >(gipa, VK_NULL_HANDLE_PTR, b"vkCreateInstance\0") else {
                return fail("vkCreateInstance entry unavailable", ac::ERROR_PROC_NOT_FOUND);
            };

            let app_info = ac::VkApplicationInfo {
                sType: VK_STRUCTURE_TYPE_APPLICATION_INFO,
                pNext: null(),
                pApplicationName: b"QEMU Lightning guest Vulkan acceptance\0".as_ptr(),
                applicationVersion: 0,
                pEngineName: null(),
                engineVersion: 0,
                apiVersion: VK_API_VERSION_1_1,
            };
            let mut driver_info = ac::VkDirectDriverLoadingInfoLUNARG {
                sType: VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG,
                pNext: null_mut(),
                flags: 0,
                pfnGetInstanceProcAddr: None,
            };
            let mut driver_list = ac::VkDirectDriverLoadingListLUNARG {
                sType: VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG,
                pNext: null(),
                mode: VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG,
                driverCount: 1,
                pDrivers: &driver_info,
            };
            let ext_ptr = VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME.as_ptr();
            let mut create_info = ac::VkInstanceCreateInfo {
                sType: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                pNext: null(),
                flags: 0,
                pApplicationInfo: &app_info,
                enabledLayerCount: 0,
                ppEnabledLayerNames: null(),
                enabledExtensionCount: 0,
                ppEnabledExtensionNames: null(),
            };

            if registry_discovery && icd_path.is_none() {
                return fail(
                    "Registry discovery requires exact installed ICD identity",
                    ac::ERROR_INVALID_PARAMETER,
                );
            }
            if let Some(ref icd) = icd_path {
                if !registry_discovery {
                    let w = to_wide(&icd.to_string_lossy());
                    self.private_icd = sys::LoadLibraryExW(
                        w.as_ptr(),
                        null_mut(),
                        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
                    );
                    if self.private_icd.is_null() {
                        return fail("LoadLibraryExW(native Lightning ICD)", sys::GetLastError());
                    }
                    if !exact_module(self.private_icd, icd) {
                        return fail("Exact native ICD module identity", ac::ERROR_INVALID_DATA);
                    }
                    let icd_gipa =
                        sys::GetProcAddress(self.private_icd, b"vk_icdGetInstanceProcAddr\0".as_ptr());
                    if icd_gipa.is_null() {
                        return fail(
                            "GetProcAddress(vk_icdGetInstanceProcAddr)",
                            sys::GetLastError(),
                        );
                    }
                    driver_info.pfnGetInstanceProcAddr = Some(core::mem::transmute(icd_gipa));
                    driver_list.pDrivers = &driver_info;
                    create_info.pNext = (&driver_list as *const ac::VkDirectDriverLoadingListLUNARG).cast();
                    create_info.enabledExtensionCount = 1;
                    create_info.ppEnabledExtensionNames = &ext_ptr;
                }
            }

            if !vk_ok(
                create_instance(&create_info, null(), &mut self.instance),
                "vkCreateInstance",
            ) {
                return false;
            }

            if registry_discovery {
                if let Some(ref icd) = icd_path {
                    let w = to_wide(&icd.to_string_lossy());
                    let installed = sys::GetModuleHandleW(w.as_ptr());
                    if installed.is_null() || !exact_module(installed, icd) {
                        return fail(
                            "Automatically discovered installed ICD identity",
                            ac::ERROR_INVALID_DLL,
                        );
                    }
                    println!("DISCOVERY: installed adapter ICD loaded through normal Vulkan registry discovery");
                }
            }

            let Some(enum_phys) = load_instance_fn::<
                unsafe extern "system" fn(ac::VkInstance, *mut u32, *mut ac::VkPhysicalDevice) -> ac::VkResult,
            >(gipa, self.instance, b"vkEnumeratePhysicalDevices\0") else {
                println!("FAIL: required Vulkan instance function vkEnumeratePhysicalDevices is unavailable");
                return false;
            };
            let Some(get_props2) = load_instance_fn::<
                unsafe extern "system" fn(ac::VkPhysicalDevice, *mut ac::VkPhysicalDeviceProperties2),
            >(gipa, self.instance, b"vkGetPhysicalDeviceProperties2\0") else {
                println!("FAIL: required Vulkan instance function vkGetPhysicalDeviceProperties2 is unavailable");
                return false;
            };
            let Some(get_queues) = load_instance_fn::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    *mut u32,
                    *mut ac::VkQueueFamilyProperties,
                ),
            >(gipa, self.instance, b"vkGetPhysicalDeviceQueueFamilyProperties\0") else {
                println!("FAIL: required Vulkan instance function vkGetPhysicalDeviceQueueFamilyProperties is unavailable");
                return false;
            };
            let Some(get_mem) = load_instance_fn::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    *mut ac::VkPhysicalDeviceMemoryProperties,
                ),
            >(gipa, self.instance, b"vkGetPhysicalDeviceMemoryProperties\0") else {
                println!("FAIL: required Vulkan instance function vkGetPhysicalDeviceMemoryProperties is unavailable");
                return false;
            };
            let Some(create_device) = load_instance_fn::<
                unsafe extern "system" fn(
                    ac::VkPhysicalDevice,
                    *const ac::VkDeviceCreateInfo,
                    *const c_void,
                    *mut ac::VkDevice,
                ) -> ac::VkResult,
            >(gipa, self.instance, b"vkCreateDevice\0") else {
                println!("FAIL: required Vulkan instance function vkCreateDevice is unavailable");
                return false;
            };
            let Some(gdpa) = load_instance_fn::<ac::PfnVkGetDeviceProcAddr>(
                gipa,
                self.instance,
                b"vkGetDeviceProcAddr\0",
            ) else {
                println!("FAIL: required Vulkan instance function vkGetDeviceProcAddr is unavailable");
                return false;
            };
            self.gdpa = Some(gdpa);

            let mut count = 0u32;
            if enum_phys(self.instance, &mut count, null_mut()) != VK_SUCCESS
                || count as usize > QLV_MAX_DEVICES
            {
                println!("FAIL: selected ICD physical-device enumeration failed");
                return false;
            }
            let mut devices = [VK_NULL_HANDLE_PTR; QLV_MAX_DEVICES];
            if count != 0 && enum_phys(self.instance, &mut count, devices.as_mut_ptr()) != VK_SUCCESS {
                println!("FAIL: selected ICD changed its physical-device list");
                return false;
            }

            let mut ambiguous = false;
            for index in 0..count as usize {
                let mut id_props = ac::VkPhysicalDeviceIDProperties::default();
                let mut props2 = ac::VkPhysicalDeviceProperties2::default();
                props2.pNext = (&mut id_props as *mut ac::VkPhysicalDeviceIDProperties).cast();
                get_props2(devices[index], &mut props2);
                let name = cstr_to_string(&props2.properties.deviceName);
                println!("PHYSICAL.index=0x{index:08x}");
                println!("PHYSICAL.name={name}");
                println!("PHYSICAL.apiVersion=0x{:08x}", props2.properties.apiVersion);
                println!("PHYSICAL.vendorID=0x{:08x}", props2.properties.vendorID);
                println!("PHYSICAL.deviceID=0x{:08x}", props2.properties.deviceID);
                println!("PHYSICAL.deviceType=0x{:08x}", props2.properties.deviceType);
                println!("PHYSICAL.nodeMask=0x{:08x}", id_props.deviceNodeMask);
                println!("PHYSICAL.luidValid=0x{:08x}", id_props.deviceLUIDValid);
                println!("PHYSICAL.uuid={}", hex_bytes(&id_props.deviceUUID));
                println!("PHYSICAL.luid={}", hex_bytes(&id_props.deviceLUID));

                let paired = props2.properties.deviceType != VK_PHYSICAL_DEVICE_TYPE_CPU
                    && id_props.deviceLUIDValid != 0
                    && id_props.deviceNodeMask != 0
                    && id_props.deviceLUID == expected_luid
                    && name.starts_with(QLV_DEVICE_PREFIX);
                if paired {
                    if !self.physical.is_null() {
                        ambiguous = true;
                    } else {
                        self.physical = devices[index];
                    }
                }
            }
            if ambiguous {
                println!("FAIL: ambiguous guest Lightning Vulkan adapters");
                return false;
            }
            if self.physical.is_null() {
                println!("FAIL: no guest-visible Lightning Vulkan GPU; other adapters do not satisfy this test");
                return false;
            }

            let mut families = 0u32;
            get_queues(self.physical, &mut families, null_mut());
            if families == 0 || families as usize > QLV_MAX_QUEUES {
                return fail("Graphics queue family count", families);
            }
            let mut queues = [ac::VkQueueFamilyProperties::default(); QLV_MAX_QUEUES];
            get_queues(self.physical, &mut families, queues.as_mut_ptr());
            let Some(fam) = (0..families as usize)
                .find(|&i| queues[i].queueCount != 0 && (queues[i].queueFlags & VK_QUEUE_GRAPHICS_BIT) != 0)
            else {
                return fail("No graphics queue family", ac::ERROR_NOT_SUPPORTED);
            };
            self.family = fam as u32;

            let priority = 1.0f32;
            let q_create = ac::VkDeviceQueueCreateInfo {
                sType: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
                pNext: null(),
                flags: 0,
                queueFamilyIndex: self.family,
                queueCount: 1,
                pQueuePriorities: &priority,
            };
            let d_create = ac::VkDeviceCreateInfo {
                sType: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
                pNext: null(),
                flags: 0,
                queueCreateInfoCount: 1,
                pQueueCreateInfos: &q_create,
                enabledLayerCount: 0,
                ppEnabledLayerNames: null(),
                enabledExtensionCount: 0,
                ppEnabledExtensionNames: null(),
                pEnabledFeatures: null(),
            };
            if !vk_ok(
                create_device(self.physical, &d_create, null(), &mut self.device),
                "vkCreateDevice",
            ) {
                return false;
            }
            let Some(get_queue) = load_device_fn::<
                unsafe extern "system" fn(ac::VkDevice, u32, u32, *mut ac::VkQueue),
            >(gdpa, self.device, b"vkGetDeviceQueue\0") else {
                return fail("Required Vulkan device function vkGetDeviceQueue", ac::ERROR_PROC_NOT_FOUND);
            };
            get_queue(self.device, self.family, 0, &mut self.queue);
            get_mem(self.physical, &mut self.memory);
            !self.queue.is_null() || fail("vkGetDeviceQueue", ac::ERROR_INVALID_HANDLE)
        }
    }

    unsafe fn allocate(
        &self,
        req: &ac::VkMemoryRequirements,
        flags: ac::VkFlags,
        out: &mut ac::VkDeviceMemory,
    ) -> bool {
        let Some(gdpa) = self.gdpa else {
            return false;
        };
        let Some(alloc_mem) = load_device_fn::<
            unsafe extern "system" fn(
                ac::VkDevice,
                *const ac::VkMemoryAllocateInfo,
                *const c_void,
                *mut ac::VkDeviceMemory,
            ) -> ac::VkResult,
        >(gdpa, self.device, b"vkAllocateMemory\0") else {
            return fail("Required Vulkan device function vkAllocateMemory", ac::ERROR_PROC_NOT_FOUND);
        };
        let count = (self.memory.memoryTypeCount as usize).min(VK_MAX_MEMORY_TYPES);
        for ty in 0..count {
            if (req.memoryTypeBits & (1u32 << ty)) != 0
                && (self.memory.memoryTypes[ty].propertyFlags & flags) == flags
            {
                let info = ac::VkMemoryAllocateInfo {
                    sType: VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
                    pNext: null(),
                    allocationSize: req.size,
                    memoryTypeIndex: ty as u32,
                };
                return vk_ok(alloc_mem(self.device, &info, null(), out), "vkAllocateMemory");
            }
        }
        fail("Required Vulkan memory type", flags)
    }

    fn clear_and_verify(&mut self) -> bool {
        unsafe {
            let Some(gdpa) = self.gdpa else {
                return false;
            };
            macro_rules! dev_fn {
                ($name:literal, $ty:ty) => {
                    match load_device_fn::<$ty>(gdpa, self.device, $name) {
                        Some(f) => f,
                        None => return fail("Required Vulkan device function", ac::ERROR_PROC_NOT_FOUND),
                    }
                };
            }
            let create_image = dev_fn!(b"vkCreateImage\0", unsafe extern "system" fn(ac::VkDevice, *const ac::VkImageCreateInfo, *const c_void, *mut ac::VkImage) -> ac::VkResult);
            let get_img_req = dev_fn!(b"vkGetImageMemoryRequirements\0", unsafe extern "system" fn(ac::VkDevice, ac::VkImage, *mut ac::VkMemoryRequirements));
            let bind_img = dev_fn!(b"vkBindImageMemory\0", unsafe extern "system" fn(ac::VkDevice, ac::VkImage, ac::VkDeviceMemory, ac::VkDeviceSize) -> ac::VkResult);
            let create_buf = dev_fn!(b"vkCreateBuffer\0", unsafe extern "system" fn(ac::VkDevice, *const ac::VkBufferCreateInfo, *const c_void, *mut ac::VkBuffer) -> ac::VkResult);
            let get_buf_req = dev_fn!(b"vkGetBufferMemoryRequirements\0", unsafe extern "system" fn(ac::VkDevice, ac::VkBuffer, *mut ac::VkMemoryRequirements));
            let bind_buf = dev_fn!(b"vkBindBufferMemory\0", unsafe extern "system" fn(ac::VkDevice, ac::VkBuffer, ac::VkDeviceMemory, ac::VkDeviceSize) -> ac::VkResult);
            let create_pool = dev_fn!(b"vkCreateCommandPool\0", unsafe extern "system" fn(ac::VkDevice, *const ac::VkCommandPoolCreateInfo, *const c_void, *mut ac::VkCommandPool) -> ac::VkResult);
            let alloc_cmds = dev_fn!(b"vkAllocateCommandBuffers\0", unsafe extern "system" fn(ac::VkDevice, *const ac::VkCommandBufferAllocateInfo, *mut ac::VkCommandBuffer) -> ac::VkResult);
            let begin_cmd = dev_fn!(b"vkBeginCommandBuffer\0", unsafe extern "system" fn(ac::VkCommandBuffer, *const ac::VkCommandBufferBeginInfo) -> ac::VkResult);
            let end_cmd = dev_fn!(b"vkEndCommandBuffer\0", unsafe extern "system" fn(ac::VkCommandBuffer) -> ac::VkResult);
            let cmd_barrier = dev_fn!(b"vkCmdPipelineBarrier\0", unsafe extern "system" fn(ac::VkCommandBuffer, ac::VkFlags, ac::VkFlags, ac::VkFlags, u32, *const c_void, u32, *const ac::VkBufferMemoryBarrier, u32, *const ac::VkImageMemoryBarrier));
            let cmd_clear = dev_fn!(b"vkCmdClearColorImage\0", unsafe extern "system" fn(ac::VkCommandBuffer, ac::VkImage, u32, *const ac::VkClearColorValue, u32, *const ac::VkImageSubresourceRange));
            let cmd_copy = dev_fn!(b"vkCmdCopyImageToBuffer\0", unsafe extern "system" fn(ac::VkCommandBuffer, ac::VkImage, u32, ac::VkBuffer, u32, *const ac::VkBufferImageCopy));
            let create_fence = dev_fn!(b"vkCreateFence\0", unsafe extern "system" fn(ac::VkDevice, *const ac::VkFenceCreateInfo, *const c_void, *mut ac::VkFence) -> ac::VkResult);
            let queue_submit = dev_fn!(b"vkQueueSubmit\0", unsafe extern "system" fn(ac::VkQueue, u32, *const ac::VkSubmitInfo, ac::VkFence) -> ac::VkResult);
            let wait_fences = dev_fn!(b"vkWaitForFences\0", unsafe extern "system" fn(ac::VkDevice, u32, *const ac::VkFence, ac::VkBool32, u64) -> ac::VkResult);
            let map_mem = dev_fn!(b"vkMapMemory\0", unsafe extern "system" fn(ac::VkDevice, ac::VkDeviceMemory, ac::VkDeviceSize, ac::VkDeviceSize, ac::VkFlags, *mut *mut c_void) -> ac::VkResult);

            let image_create = ac::VkImageCreateInfo {
                sType: VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO,
                pNext: null(),
                flags: 0,
                imageType: VK_IMAGE_TYPE_2D,
                format: VK_FORMAT_R8G8B8A8_UNORM,
                extent: ac::VkExtent3D { width: QLV_WIDTH, height: QLV_HEIGHT, depth: 1 },
                mipLevels: 1,
                arrayLayers: 1,
                samples: VK_SAMPLE_COUNT_1_BIT,
                tiling: VK_IMAGE_TILING_OPTIMAL,
                usage: VK_IMAGE_USAGE_TRANSFER_DST_BIT | VK_IMAGE_USAGE_TRANSFER_SRC_BIT,
                sharingMode: 0,
                queueFamilyIndexCount: 0,
                pQueueFamilyIndices: null(),
                initialLayout: VK_IMAGE_LAYOUT_UNDEFINED,
            };
            if !vk_ok(create_image(self.device, &image_create, null(), &mut self.image), "vkCreateImage") {
                return false;
            }
            let mut req = ac::VkMemoryRequirements::default();
            get_img_req(self.device, self.image, &mut req);
            let mut img_mem = 0;
            if !self.allocate(&req, VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, &mut img_mem) {
                return false;
            }
            self.image_memory = img_mem;
            if !vk_ok(bind_img(self.device, self.image, self.image_memory, 0), "vkBindImageMemory") {
                return false;
            }

            let buf_create = ac::VkBufferCreateInfo {
                sType: VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
                pNext: null(),
                flags: 0,
                size: QLV_IMAGE_BYTES,
                usage: VK_BUFFER_USAGE_TRANSFER_DST_BIT,
                sharingMode: 0,
                queueFamilyIndexCount: 0,
                pQueueFamilyIndices: null(),
            };
            if !vk_ok(create_buf(self.device, &buf_create, null(), &mut self.buffer), "vkCreateBuffer") {
                return false;
            }
            get_buf_req(self.device, self.buffer, &mut req);
            let mut buf_mem = 0;
            if !self.allocate(
                &req,
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                &mut buf_mem,
            ) {
                return false;
            }
            self.buffer_memory = buf_mem;
            if !vk_ok(bind_buf(self.device, self.buffer, self.buffer_memory, 0), "vkBindBufferMemory") {
                return false;
            }

            let pool_create = ac::VkCommandPoolCreateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
                pNext: null(),
                flags: 0,
                queueFamilyIndex: self.family,
            };
            if !vk_ok(create_pool(self.device, &pool_create, null(), &mut self.pool), "vkCreateCommandPool") {
                return false;
            }
            let cmd_alloc = ac::VkCommandBufferAllocateInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
                pNext: null(),
                commandPool: self.pool,
                level: VK_COMMAND_BUFFER_LEVEL_PRIMARY,
                commandBufferCount: 1,
            };
            let mut command = VK_NULL_HANDLE_PTR;
            if !vk_ok(alloc_cmds(self.device, &cmd_alloc, &mut command), "vkAllocateCommandBuffers") {
                return false;
            }
            let begin = ac::VkCommandBufferBeginInfo {
                sType: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                pNext: null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                pInheritanceInfo: null(),
            };
            if !vk_ok(begin_cmd(command, &begin), "vkBeginCommandBuffer") {
                return false;
            }
            let range = ac::VkImageSubresourceRange {
                aspectMask: VK_IMAGE_ASPECT_COLOR_BIT,
                baseMipLevel: 0,
                levelCount: 1,
                baseArrayLayer: 0,
                layerCount: 1,
            };
            let mut img_barrier = ac::VkImageMemoryBarrier {
                sType: VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
                pNext: null(),
                srcAccessMask: 0,
                dstAccessMask: VK_ACCESS_TRANSFER_WRITE_BIT,
                oldLayout: VK_IMAGE_LAYOUT_UNDEFINED,
                newLayout: VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                srcQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                dstQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                image: self.image,
                subresourceRange: range,
            };
            cmd_barrier(
                command,
                VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                0,
                0,
                null(),
                0,
                null(),
                1,
                &img_barrier,
            );
            let color = ac::VkClearColorValue {
                float32: [
                    QLV_COLOR[0] as f32 / 255.0,
                    QLV_COLOR[1] as f32 / 255.0,
                    QLV_COLOR[2] as f32 / 255.0,
                    QLV_COLOR[3] as f32 / 255.0,
                ],
            };
            cmd_clear(
                command,
                self.image,
                VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL,
                &color,
                1,
                &range,
            );
            img_barrier.srcAccessMask = VK_ACCESS_TRANSFER_WRITE_BIT;
            img_barrier.dstAccessMask = VK_ACCESS_TRANSFER_READ_BIT;
            img_barrier.oldLayout = VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL;
            img_barrier.newLayout = VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL;
            cmd_barrier(
                command,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                0,
                0,
                null(),
                0,
                null(),
                1,
                &img_barrier,
            );
            let copy = ac::VkBufferImageCopy {
                bufferOffset: 0,
                bufferRowLength: 0,
                bufferImageHeight: 0,
                imageSubresource: ac::VkImageSubresourceLayers {
                    aspectMask: VK_IMAGE_ASPECT_COLOR_BIT,
                    mipLevel: 0,
                    baseArrayLayer: 0,
                    layerCount: 1,
                },
                imageOffset: ac::VkOffset3D::default(),
                imageExtent: ac::VkExtent3D { width: QLV_WIDTH, height: QLV_HEIGHT, depth: 1 },
            };
            cmd_copy(
                command,
                self.image,
                VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL,
                self.buffer,
                1,
                &copy,
            );
            let buf_barrier = ac::VkBufferMemoryBarrier {
                sType: VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER,
                pNext: null(),
                srcAccessMask: VK_ACCESS_TRANSFER_WRITE_BIT,
                dstAccessMask: VK_ACCESS_HOST_READ_BIT,
                srcQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                dstQueueFamilyIndex: VK_QUEUE_FAMILY_IGNORED,
                buffer: self.buffer,
                offset: 0,
                size: VK_WHOLE_SIZE,
            };
            cmd_barrier(
                command,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                VK_PIPELINE_STAGE_HOST_BIT,
                0,
                0,
                null(),
                1,
                &buf_barrier,
                0,
                null(),
            );
            if !vk_ok(end_cmd(command), "vkEndCommandBuffer") {
                return false;
            }
            let fence_create = ac::VkFenceCreateInfo {
                sType: VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
                pNext: null(),
                flags: 0,
            };
            if !vk_ok(create_fence(self.device, &fence_create, null(), &mut self.fence), "vkCreateFence") {
                return false;
            }
            let submit = ac::VkSubmitInfo {
                sType: VK_STRUCTURE_TYPE_SUBMIT_INFO,
                pNext: null(),
                waitSemaphoreCount: 0,
                pWaitSemaphores: null(),
                pWaitDstStageMask: null(),
                commandBufferCount: 1,
                pCommandBuffers: &command,
                signalSemaphoreCount: 0,
                pSignalSemaphores: null(),
            };
            if !vk_ok(queue_submit(self.queue, 1, &submit, self.fence), "vkQueueSubmit")
                || !vk_ok(
                    wait_fences(self.device, 1, &self.fence, VK_TRUE, QLV_FENCE_TIMEOUT_NS),
                    "vkWaitForFences",
                )
                || !vk_ok(
                    map_mem(self.device, self.buffer_memory, 0, QLV_IMAGE_BYTES, 0, &mut self.mapped),
                    "vkMapMemory",
                )
            {
                return false;
            }

            let pixels = core::slice::from_raw_parts(self.mapped.cast::<u8>(), QLV_IMAGE_BYTES as usize);
            if let Err(byte) = verify_rgba_buffer(pixels, QLV_COLOR) {
                return fail("Actual GPU pixel mismatch at byte", byte as u32);
            }

            if env_flag("QLG_TEST_ABORT_AFTER_MAP").unwrap_or(false) {
                println!("READY: verified guest GPU pixels; injecting abrupt exit with live mapped Vulkan memory");
                if sys::TerminateProcess(sys::GetCurrentProcess(), QLV_INJECTED_PROCESS_EXIT) == 0 {
                    return fail("TerminateProcess lifecycle injection", sys::GetLastError());
                }
                return false;
            }
            true
        }
    }
}

fn main() {
    let passed = {
        let mut session = VulkanSession::default();
        session.initialize() && session.clear_and_verify()
    };
    if passed {
        println!("PASS: native guest Lightning Vulkan enumeration, queue submission, fence and 3072 clear pixels");
    } else {
        println!("FAIL: guest Vulkan acceleration acceptance incomplete");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_pixel_buffer_validation_matches_acceptance_dimensions() {
        let mut buf = vec![0u8; QLV_IMAGE_BYTES as usize];
        for chunk in buf.chunks_exact_mut(4) {
            chunk.copy_from_slice(&QLV_COLOR);
        }
        assert_eq!(QLV_IMAGE_BYTES, 12_288);
        assert_eq!(verify_rgba_buffer(&buf, QLV_COLOR), Ok(()));
        buf[3072] ^= 1;
        assert_eq!(verify_rgba_buffer(&buf, QLV_COLOR), Err(3072));
    }

    #[test]
    fn adapter_luid_format_is_eight_bytes() {
        let luid = parse_luid_hex("0000000000012345").unwrap();
        assert_eq!(luid.len(), ac::VK_LUID_SIZE);
        assert_eq!(luid[0], 0x45);
        assert_eq!(luid[1], 0x23);
    }
}
