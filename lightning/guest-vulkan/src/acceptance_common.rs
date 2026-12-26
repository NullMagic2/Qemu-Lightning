//! Module: lightning.guest_vulkan.acceptance_common
//! Purpose: Shared Vulkan dynamic loader, Win32/DXGI/D3D11/GDI FFI, LUID parsing,
//! QPC/percentile math, and pixel verification helpers for all 10 pure-Rust acceptance probes.
//! Created: 2026-12-25
//! Architecture: Real `#[cfg(windows)]` Win32/DXGI/D3D11/Vulkan ABI paired with
//! `#[cfg(not(windows))]` stubs so every acceptance binary compiles and tests cleanly on Linux.

#![allow(non_camel_case_types, non_snake_case, dead_code)]

use std::ffi::c_void;
use std::path::{Path, PathBuf};

// ---- Fundamental Win32 ABI types ----
pub type BOOL = i32;
pub type BYTE = u8;
pub type WORD = u16;
pub type DWORD = u32;
pub type LONG = i32;
pub type ULONG = u32;
pub type LONGLONG = i64;
pub type ULONGLONG = u64;
pub type UINT = u32;
pub type INT = i32;
pub type HRESULT = i32;
pub type ATOM = u16;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type COLORREF = u32;
pub type HANDLE = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HWND = *mut c_void;
pub type HDC = *mut c_void;
pub type HICON = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HBRUSH = *mut c_void;
pub type FARPROC = *const c_void;

pub const FALSE: BOOL = 0;
pub const TRUE: BOOL = 1;
pub const MAX_PATH: usize = 260;
pub const INVALID_HANDLE_VALUE: HANDLE = (-1isize) as HANDLE;
pub const INVALID_FILE_ATTRIBUTES: DWORD = u32::MAX;
pub const FILE_ATTRIBUTE_DIRECTORY: DWORD = 0x10;
pub const LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR: DWORD = 0x0000_0100;
pub const LOAD_LIBRARY_SEARCH_SYSTEM32: DWORD = 0x0000_0800;
pub const WAIT_OBJECT_0: DWORD = 0;
pub const INFINITE: DWORD = u32::MAX;
pub const CREATE_NO_WINDOW: DWORD = 0x0800_0000;
pub const EVENT_MODIFY_STATE: DWORD = 0x0002;
pub const PAGE_READWRITE: DWORD = 0x04;
pub const FILE_MAP_ALL_ACCESS: DWORD = 0x000f_001f;
pub const WS_OVERLAPPEDWINDOW: DWORD = 0x00CF_0000;
pub const CW_USEDEFAULT: INT = 0x8000_0000u32 as INT;
pub const SW_SHOWNOACTIVATE: INT = 4;
pub const SWP_NOSIZE: UINT = 0x0001;
pub const SWP_NOMOVE: UINT = 0x0002;
pub const SWP_NOACTIVATE: UINT = 0x0010;
pub const HWND_TOPMOST: HWND = (-1isize) as HWND;
pub const SPI_GETWORKAREA: UINT = 0x0030;
pub const PM_REMOVE: UINT = 0x0001;
pub const WM_QUIT: UINT = 0x0012;
pub const DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2: HANDLE = (-4isize) as HANDLE;

pub const S_OK: HRESULT = 0;
pub const E_FAIL: HRESULT = 0x8000_4005u32 as HRESULT;
pub const DXGI_ERROR_NOT_FOUND: HRESULT = 0x887A_0002u32 as HRESULT;
pub const DXGI_ADAPTER_FLAG_SOFTWARE: UINT = 2;

pub const ERROR_ENVVAR_NOT_FOUND: DWORD = 203;
pub const ERROR_BAD_ENVIRONMENT: DWORD = 10;
pub const ERROR_INVALID_DATA: DWORD = 13;
pub const ERROR_NOT_SUPPORTED: DWORD = 50;
pub const ERROR_INVALID_PARAMETER: DWORD = 87;
pub const ERROR_PROC_NOT_FOUND: DWORD = 127;
pub const ERROR_INVALID_HANDLE: DWORD = 6;
pub const ERROR_INVALID_DLL: DWORD = 1154;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LUID {
    pub LowPart: u32,
    pub HighPart: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct POINT {
    pub x: LONG,
    pub y: LONG,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct RECT {
    pub left: LONG,
    pub top: LONG,
    pub right: LONG,
    pub bottom: LONG,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub wParam: WPARAM,
    pub lParam: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
}

impl Default for MSG {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

pub type WNDPROC = unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT;

#[repr(C)]
pub struct WNDCLASSEXW {
    pub cbSize: UINT,
    pub style: UINT,
    pub lpfnWndProc: Option<WNDPROC>,
    pub cbClsExtra: INT,
    pub cbWndExtra: INT,
    pub hInstance: HINSTANCE,
    pub hIcon: HICON,
    pub hCursor: HCURSOR,
    pub hbrBackground: HBRUSH,
    pub lpszMenuName: *const u16,
    pub lpszClassName: *const u16,
    pub hIconSm: HICON,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DXGI_ADAPTER_DESC1 {
    pub Description: [u16; 128],
    pub VendorId: UINT,
    pub DeviceId: UINT,
    pub SubSysId: UINT,
    pub Revision: UINT,
    pub DedicatedVideoMemory: usize,
    pub DedicatedSystemMemory: usize,
    pub SharedSystemMemory: usize,
    pub AdapterLuid: LUID,
    pub Flags: UINT,
}

impl Default for DXGI_ADAPTER_DESC1 {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

pub const IID_IDXGIFACTORY1: GUID = GUID {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};

#[repr(C)]
pub struct STARTUPINFOA {
    pub cb: DWORD,
    pub lpReserved: *mut u8,
    pub lpDesktop: *mut u8,
    pub lpTitle: *mut u8,
    pub dwX: DWORD,
    pub dwY: DWORD,
    pub dwXSize: DWORD,
    pub dwYSize: DWORD,
    pub dwXCountChars: DWORD,
    pub dwYCountChars: DWORD,
    pub dwFillAttribute: DWORD,
    pub dwFlags: DWORD,
    pub wShowWindow: WORD,
    pub cbReserved2: WORD,
    pub lpReserved2: *mut u8,
    pub hStdInput: HANDLE,
    pub hStdOutput: HANDLE,
    pub hStdError: HANDLE,
}

impl Default for STARTUPINFOA {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.cb = core::mem::size_of::<Self>() as DWORD;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PROCESS_INFORMATION {
    pub hProcess: HANDLE,
    pub hThread: HANDLE,
    pub dwProcessId: DWORD,
    pub dwThreadId: DWORD,
}

impl Default for PROCESS_INFORMATION {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

pub const fn rgb_colorref(r: u8, g: u8, b: u8) -> COLORREF {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

// ---- Win32 FFI layer (real on Windows, clean stubs on Linux) ----
#[cfg(windows)]
pub mod sys {
    use super::*;

    unsafe extern "system" {
        pub fn LoadLibraryExW(path: *const u16, file: HANDLE, flags: DWORD) -> HMODULE;
        pub fn FreeLibrary(module: HMODULE) -> BOOL;
        pub fn GetProcAddress(module: HMODULE, name: *const u8) -> FARPROC;
        pub fn GetModuleHandleW(name: *const u16) -> HMODULE;
        pub fn GetModuleFileNameW(module: HMODULE, buf: *mut u16, size: DWORD) -> DWORD;
        pub fn GetModuleFileNameA(module: HMODULE, buf: *mut u8, size: DWORD) -> DWORD;
        pub fn GetLastError() -> DWORD;
        pub fn GetCurrentProcess() -> HANDLE;
        pub fn GetCurrentProcessId() -> DWORD;
        pub fn TerminateProcess(process: HANDLE, code: UINT) -> BOOL;
        pub fn GetExitCodeProcess(process: HANDLE, code: *mut DWORD) -> BOOL;
        pub fn QueryPerformanceFrequency(freq: *mut LONGLONG) -> BOOL;
        pub fn QueryPerformanceCounter(count: *mut LONGLONG) -> BOOL;
        pub fn GetTickCount64() -> ULONGLONG;
        pub fn Sleep(ms: DWORD);
        pub fn CloseHandle(handle: HANDLE) -> BOOL;
        pub fn WaitForSingleObject(handle: HANDLE, ms: DWORD) -> DWORD;
        pub fn CreateEventA(
            attrs: *mut c_void,
            manual_reset: BOOL,
            initial: BOOL,
            name: *const u8,
        ) -> HANDLE;
        pub fn OpenEventA(access: DWORD, inherit: BOOL, name: *const u8) -> HANDLE;
        pub fn SetEvent(handle: HANDLE) -> BOOL;
        pub fn CreateMutexA(attrs: *mut c_void, owner: BOOL, name: *const u8) -> HANDLE;
        pub fn ReleaseMutex(handle: HANDLE) -> BOOL;
        pub fn CreateFileMappingA(
            file: HANDLE,
            attrs: *mut c_void,
            protect: DWORD,
            high: DWORD,
            low: DWORD,
            name: *const u8,
        ) -> HANDLE;
        pub fn MapViewOfFile(
            mapping: HANDLE,
            access: DWORD,
            high: DWORD,
            low: DWORD,
            bytes: usize,
        ) -> *mut c_void;
        pub fn UnmapViewOfFile(view: *const c_void) -> BOOL;
        pub fn CreateProcessA(
            app: *const u8,
            cmd: *mut u8,
            proc_attrs: *mut c_void,
            thread_attrs: *mut c_void,
            inherit: BOOL,
            flags: DWORD,
            env: *mut c_void,
            cwd: *const u8,
            startup: *const STARTUPINFOA,
            info: *mut PROCESS_INFORMATION,
        ) -> BOOL;

        // User32 / GDI32
        pub fn DefWindowProcW(hwnd: HWND, msg: UINT, wp: WPARAM, lp: LPARAM) -> LRESULT;
        pub fn RegisterClassExW(cls: *const WNDCLASSEXW) -> ATOM;
        pub fn UnregisterClassW(name: *const u16, inst: HINSTANCE) -> BOOL;
        pub fn AdjustWindowRectEx(rect: *mut RECT, style: DWORD, menu: BOOL, ex: DWORD) -> BOOL;
        pub fn CreateWindowExW(
            ex_style: DWORD,
            class_name: *const u16,
            title: *const u16,
            style: DWORD,
            x: INT,
            y: INT,
            w: INT,
            h: INT,
            parent: HWND,
            menu: HANDLE,
            inst: HINSTANCE,
            param: *mut c_void,
        ) -> HWND;
        pub fn DestroyWindow(hwnd: HWND) -> BOOL;
        pub fn ShowWindow(hwnd: HWND, cmd: INT) -> BOOL;
        pub fn SetWindowPos(
            hwnd: HWND,
            after: HWND,
            x: INT,
            y: INT,
            cx: INT,
            cy: INT,
            flags: UINT,
        ) -> BOOL;
        pub fn IsWindow(hwnd: HWND) -> BOOL;
        pub fn IsIconic(hwnd: HWND) -> BOOL;
        pub fn GetWindowRect(hwnd: HWND, rect: *mut RECT) -> BOOL;
        pub fn SystemParametersInfoW(
            action: UINT,
            param: UINT,
            pv: *mut c_void,
            win_ini: UINT,
        ) -> BOOL;
        pub fn PeekMessageW(
            msg: *mut MSG,
            hwnd: HWND,
            min: UINT,
            max: UINT,
            remove: UINT,
        ) -> BOOL;
        pub fn TranslateMessage(msg: *const MSG) -> BOOL;
        pub fn DispatchMessageW(msg: *const MSG) -> LRESULT;
        pub fn GetDC(hwnd: HWND) -> HDC;
        pub fn ReleaseDC(hwnd: HWND, dc: HDC) -> INT;
        pub fn ClientToScreen(hwnd: HWND, pt: *mut POINT) -> BOOL;
        pub fn GetPixel(dc: HDC, x: INT, y: INT) -> COLORREF;
        pub fn SetProcessDpiAwarenessContext(value: HANDLE) -> BOOL;
    }
}

#[cfg(not(windows))]
pub mod sys {
    use super::*;
    use core::ptr::{null, null_mut};

    pub unsafe fn LoadLibraryExW(_path: *const u16, _file: HANDLE, _flags: DWORD) -> HMODULE {
        null_mut()
    }
    pub unsafe fn FreeLibrary(_module: HMODULE) -> BOOL {
        TRUE
    }
    pub unsafe fn GetProcAddress(_module: HMODULE, _name: *const u8) -> FARPROC {
        null()
    }
    pub unsafe fn GetModuleHandleW(_name: *const u16) -> HMODULE {
        null_mut()
    }
    pub unsafe fn GetModuleFileNameW(_module: HMODULE, _buf: *mut u16, _size: DWORD) -> DWORD {
        0
    }
    pub unsafe fn GetModuleFileNameA(_module: HMODULE, _buf: *mut u8, _size: DWORD) -> DWORD {
        0
    }
    pub unsafe fn GetLastError() -> DWORD {
        ERROR_NOT_SUPPORTED
    }
    pub unsafe fn GetCurrentProcess() -> HANDLE {
        null_mut()
    }
    pub unsafe fn GetCurrentProcessId() -> DWORD {
        std::process::id()
    }
    pub unsafe fn TerminateProcess(_process: HANDLE, _code: UINT) -> BOOL {
        FALSE
    }
    pub unsafe fn GetExitCodeProcess(_process: HANDLE, _code: *mut DWORD) -> BOOL {
        FALSE
    }
    pub unsafe fn QueryPerformanceFrequency(freq: *mut LONGLONG) -> BOOL {
        if !freq.is_null() {
            *freq = 10_000_000;
        }
        TRUE
    }
    pub unsafe fn QueryPerformanceCounter(count: *mut LONGLONG) -> BOOL {
        if !count.is_null() {
            *count = 1;
        }
        TRUE
    }
    pub unsafe fn GetTickCount64() -> ULONGLONG {
        0
    }
    pub unsafe fn Sleep(ms: DWORD) {
        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
    }
    pub unsafe fn CloseHandle(_handle: HANDLE) -> BOOL {
        TRUE
    }
    pub unsafe fn WaitForSingleObject(_handle: HANDLE, _ms: DWORD) -> DWORD {
        1
    }
    pub unsafe fn CreateEventA(
        _attrs: *mut c_void,
        _manual_reset: BOOL,
        _initial: BOOL,
        _name: *const u8,
    ) -> HANDLE {
        null_mut()
    }
    pub unsafe fn OpenEventA(_access: DWORD, _inherit: BOOL, _name: *const u8) -> HANDLE {
        null_mut()
    }
    pub unsafe fn SetEvent(_handle: HANDLE) -> BOOL {
        FALSE
    }
    pub unsafe fn CreateMutexA(_attrs: *mut c_void, _owner: BOOL, _name: *const u8) -> HANDLE {
        null_mut()
    }
    pub unsafe fn ReleaseMutex(_handle: HANDLE) -> BOOL {
        FALSE
    }
    pub unsafe fn CreateFileMappingA(
        _file: HANDLE,
        _attrs: *mut c_void,
        _protect: DWORD,
        _high: DWORD,
        _low: DWORD,
        _name: *const u8,
    ) -> HANDLE {
        null_mut()
    }
    pub unsafe fn MapViewOfFile(
        _mapping: HANDLE,
        _access: DWORD,
        _high: DWORD,
        _low: DWORD,
        _bytes: usize,
    ) -> *mut c_void {
        null_mut()
    }
    pub unsafe fn UnmapViewOfFile(_view: *const c_void) -> BOOL {
        TRUE
    }
    pub unsafe fn CreateProcessA(
        _app: *const u8,
        _cmd: *mut u8,
        _proc_attrs: *mut c_void,
        _thread_attrs: *mut c_void,
        _inherit: BOOL,
        _flags: DWORD,
        _env: *mut c_void,
        _cwd: *const u8,
        _startup: *const STARTUPINFOA,
        _info: *mut PROCESS_INFORMATION,
    ) -> BOOL {
        FALSE
    }
    pub unsafe extern "system" fn DefWindowProcW(
        _hwnd: HWND,
        _msg: UINT,
        _wp: WPARAM,
        _lp: LPARAM,
    ) -> LRESULT {
        0
    }
    pub unsafe fn RegisterClassExW(_cls: *const WNDCLASSEXW) -> ATOM {
        0
    }
    pub unsafe fn UnregisterClassW(_name: *const u16, _inst: HINSTANCE) -> BOOL {
        TRUE
    }
    pub unsafe fn AdjustWindowRectEx(
        _rect: *mut RECT,
        _style: DWORD,
        _menu: BOOL,
        _ex: DWORD,
    ) -> BOOL {
        FALSE
    }
    pub unsafe fn CreateWindowExW(
        _ex_style: DWORD,
        _class_name: *const u16,
        _title: *const u16,
        _style: DWORD,
        _x: INT,
        _y: INT,
        _w: INT,
        _h: INT,
        _parent: HWND,
        _menu: HANDLE,
        _inst: HINSTANCE,
        _param: *mut c_void,
    ) -> HWND {
        null_mut()
    }
    pub unsafe fn DestroyWindow(_hwnd: HWND) -> BOOL {
        TRUE
    }
    pub unsafe fn ShowWindow(_hwnd: HWND, _cmd: INT) -> BOOL {
        FALSE
    }
    pub unsafe fn SetWindowPos(
        _hwnd: HWND,
        _after: HWND,
        _x: INT,
        _y: INT,
        _cx: INT,
        _cy: INT,
        _flags: UINT,
    ) -> BOOL {
        FALSE
    }
    pub unsafe fn IsWindow(_hwnd: HWND) -> BOOL {
        FALSE
    }
    pub unsafe fn IsIconic(_hwnd: HWND) -> BOOL {
        FALSE
    }
    pub unsafe fn GetWindowRect(_hwnd: HWND, _rect: *mut RECT) -> BOOL {
        FALSE
    }
    pub unsafe fn SystemParametersInfoW(
        _action: UINT,
        _param: UINT,
        _pv: *mut c_void,
        _win_ini: UINT,
    ) -> BOOL {
        FALSE
    }
    pub unsafe fn PeekMessageW(
        _msg: *mut MSG,
        _hwnd: HWND,
        _min: UINT,
        _max: UINT,
        _remove: UINT,
    ) -> BOOL {
        FALSE
    }
    pub unsafe fn TranslateMessage(_msg: *const MSG) -> BOOL {
        FALSE
    }
    pub unsafe fn DispatchMessageW(_msg: *const MSG) -> LRESULT {
        0
    }
    pub unsafe fn GetDC(_hwnd: HWND) -> HDC {
        null_mut()
    }
    pub unsafe fn ReleaseDC(_hwnd: HWND, _dc: HDC) -> INT {
        0
    }
    pub unsafe fn ClientToScreen(_hwnd: HWND, _pt: *mut POINT) -> BOOL {
        FALSE
    }
    pub unsafe fn GetPixel(_dc: HDC, _x: INT, _y: INT) -> COLORREF {
        0
    }
    pub unsafe fn SetProcessDpiAwarenessContext(_value: HANDLE) -> BOOL {
        FALSE
    }
}

// ---- Minimal COM vtable dispatch helpers ----
pub unsafe fn com_vtbl_slot(obj: *mut c_void, slot: usize) -> *const c_void {
    let vtbl = *(obj as *const *const *const c_void);
    *vtbl.add(slot)
}

pub unsafe fn com_release(slot: &mut *mut c_void) {
    if !slot.is_null() {
        let f: unsafe extern "system" fn(*mut c_void) -> u32 =
            core::mem::transmute(com_vtbl_slot(*slot, 2));
        let _ = f(*slot);
        *slot = core::ptr::null_mut();
    }
}

// ---- Vulkan 1.1+ & WSI ABI types/constants ----
pub type VkResult = i32;
pub type VkBool32 = u32;
pub type VkFlags = u32;
pub type VkDeviceSize = u64;
pub type VkStructureType = u32;

// Dispatchable handles (pointer-sized)
pub type VkInstance = *mut c_void;
pub type VkPhysicalDevice = *mut c_void;
pub type VkDevice = *mut c_void;
pub type VkQueue = *mut c_void;
pub type VkCommandBuffer = *mut c_void;

// Non-dispatchable handles (always 64-bit in Vulkan)
pub type VkImage = u64;
pub type VkBuffer = u64;
pub type VkDeviceMemory = u64;
pub type VkCommandPool = u64;
pub type VkFence = u64;
pub type VkSemaphore = u64;
pub type VkSurfaceKHR = u64;
pub type VkSwapchainKHR = u64;

pub const VK_NULL_HANDLE_PTR: *mut c_void = core::ptr::null_mut();
pub const VK_NULL_HANDLE_U64: u64 = 0;

pub const VK_FALSE: VkBool32 = 0;
pub const VK_TRUE: VkBool32 = 1;
pub const VK_SUCCESS: VkResult = 0;
pub const VK_NOT_READY: VkResult = 1;
pub const VK_ERROR_OUT_OF_DEVICE_MEMORY: VkResult = -2;
pub const VK_ERROR_INITIALIZATION_FAILED: VkResult = -3;
pub const VK_ERROR_DEVICE_LOST: VkResult = -4;
pub const VK_ERROR_INVALID_EXTERNAL_HANDLE: VkResult = -1000072003;

pub const VK_UUID_SIZE: usize = 16;
pub const VK_LUID_SIZE: usize = 8;
pub const VK_MAX_PHYSICAL_DEVICE_NAME_SIZE: usize = 256;
pub const VK_MAX_MEMORY_TYPES: usize = 32;
pub const VK_MAX_MEMORY_HEAPS: usize = 16;
pub const VK_QUEUE_FAMILY_IGNORED: u32 = u32::MAX;
pub const VK_WHOLE_SIZE: VkDeviceSize = u64::MAX;

pub const fn vk_make_api_version(variant: u32, major: u32, minor: u32, patch: u32) -> u32 {
    (variant << 29) | (major << 22) | (minor << 12) | patch
}
pub const VK_API_VERSION_1_1: u32 = vk_make_api_version(0, 1, 1, 0);

// Structure types
pub const VK_STRUCTURE_TYPE_APPLICATION_INFO: VkStructureType = 0;
pub const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: VkStructureType = 1;
pub const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: VkStructureType = 2;
pub const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: VkStructureType = 3;
pub const VK_STRUCTURE_TYPE_SUBMIT_INFO: VkStructureType = 4;
pub const VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO: VkStructureType = 5;
pub const VK_STRUCTURE_TYPE_FENCE_CREATE_INFO: VkStructureType = 8;
pub const VK_STRUCTURE_TYPE_SEMAPHORE_CREATE_INFO: VkStructureType = 9;
pub const VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO: VkStructureType = 12;
pub const VK_STRUCTURE_TYPE_IMAGE_CREATE_INFO: VkStructureType = 14;
pub const VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO: VkStructureType = 39;
pub const VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO: VkStructureType = 40;
pub const VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO: VkStructureType = 42;
pub const VK_STRUCTURE_TYPE_BUFFER_MEMORY_BARRIER: VkStructureType = 44;
pub const VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER: VkStructureType = 45;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2: VkStructureType = 1000059000;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2: VkStructureType = 1000059001;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES: VkStructureType = 1000071004;
pub const VK_STRUCTURE_TYPE_DEVICE_QUEUE_INFO_2: VkStructureType = 1000145003;
pub const VK_STRUCTURE_TYPE_WIN32_SURFACE_CREATE_INFO_KHR: VkStructureType = 1000009000;
pub const VK_STRUCTURE_TYPE_SWAPCHAIN_CREATE_INFO_KHR: VkStructureType = 1000001000;
pub const VK_STRUCTURE_TYPE_PRESENT_INFO_KHR: VkStructureType = 1000001001;
pub const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SWAPCHAIN_MAINTENANCE_1_FEATURES_KHR: VkStructureType =
    1000275000;
pub const VK_STRUCTURE_TYPE_SWAPCHAIN_PRESENT_FENCE_INFO_KHR: VkStructureType = 1000275001;
pub const VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_INFO_LUNARG: VkStructureType = 1000459000;
pub const VK_STRUCTURE_TYPE_DIRECT_DRIVER_LOADING_LIST_LUNARG: VkStructureType = 1000459001;
pub const VK_STRUCTURE_TYPE_DEVICE_MEMORY_REPORT_CALLBACK_DATA_EXT: VkStructureType = 1000284002;

pub const VK_DIRECT_DRIVER_LOADING_MODE_EXCLUSIVE_LUNARG: u32 = 0;

// Enums & bitmasks
pub const VK_PHYSICAL_DEVICE_TYPE_CPU: u32 = 4;
pub const VK_QUEUE_GRAPHICS_BIT: VkFlags = 0x0000_0001;
pub const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: VkFlags = 0x0000_0001;
pub const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: VkFlags = 0x0000_0002;
pub const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: VkFlags = 0x0000_0004;
pub const VK_IMAGE_TYPE_2D: u32 = 1;
pub const VK_FORMAT_UNDEFINED: u32 = 0;
pub const VK_FORMAT_R8G8B8A8_UNORM: u32 = 37;
pub const VK_FORMAT_B8G8R8A8_UNORM: u32 = 44;
pub const VK_COLOR_SPACE_SRGB_NONLINEAR_KHR: u32 = 0;
pub const VK_SAMPLE_COUNT_1_BIT: VkFlags = 1;
pub const VK_IMAGE_TILING_OPTIMAL: u32 = 0;
pub const VK_IMAGE_USAGE_TRANSFER_SRC_BIT: VkFlags = 0x0000_0001;
pub const VK_IMAGE_USAGE_TRANSFER_DST_BIT: VkFlags = 0x0000_0002;
pub const VK_BUFFER_USAGE_TRANSFER_DST_BIT: VkFlags = 0x0000_0002;
pub const VK_SHARING_MODE_EXCLUSIVE: u32 = 0;
pub const VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR: VkFlags = 0x0000_0001;
pub const VK_PRESENT_MODE_FIFO_KHR: u32 = 2;
pub const VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT: VkFlags = 0x0000_0002;
pub const VK_COMMAND_BUFFER_LEVEL_PRIMARY: u32 = 0;
pub const VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT: VkFlags = 0x0000_0001;
pub const VK_IMAGE_ASPECT_COLOR_BIT: VkFlags = 0x0000_0001;
pub const VK_IMAGE_LAYOUT_UNDEFINED: u32 = 0;
pub const VK_IMAGE_LAYOUT_TRANSFER_SRC_OPTIMAL: u32 = 6;
pub const VK_IMAGE_LAYOUT_TRANSFER_DST_OPTIMAL: u32 = 7;
pub const VK_IMAGE_LAYOUT_PRESENT_SRC_KHR: u32 = 1000001002;
pub const VK_ACCESS_TRANSFER_READ_BIT: VkFlags = 0x0000_0800;
pub const VK_ACCESS_TRANSFER_WRITE_BIT: VkFlags = 0x0000_1000;
pub const VK_ACCESS_HOST_READ_BIT: VkFlags = 0x0000_2000;
pub const VK_PIPELINE_STAGE_TOP_OF_PIPE_BIT: VkFlags = 0x0000_0001;
pub const VK_PIPELINE_STAGE_TRANSFER_BIT: VkFlags = 0x0000_1000;
pub const VK_PIPELINE_STAGE_BOTTOM_OF_PIPE_BIT: VkFlags = 0x0000_2000;
pub const VK_PIPELINE_STAGE_HOST_BIT: VkFlags = 0x0000_4000;
pub const VK_PIPELINE_STAGE_ALL_COMMANDS_BIT: VkFlags = 0x0001_0000;

pub const VK_EXTERNAL_MEMORY_HANDLE_TYPE_OPAQUE_WIN32_BIT: VkFlags = 0x0000_0002;
pub const VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATE_EXT: u32 = 0;
pub const VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_FREE_EXT: u32 = 1;
pub const VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_IMPORT_EXT: u32 = 2;
pub const VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_UNIMPORT_EXT: u32 = 3;
pub const VK_DEVICE_MEMORY_REPORT_EVENT_TYPE_ALLOCATION_FAILED_EXT: u32 = 4;

pub const VK_LUNARG_DIRECT_DRIVER_LOADING_EXTENSION_NAME: &[u8] =
    b"VK_LUNARG_direct_driver_loading\0";
pub const VK_KHR_SURFACE_EXTENSION_NAME: &[u8] = b"VK_KHR_surface\0";
pub const VK_KHR_WIN32_SURFACE_EXTENSION_NAME: &[u8] = b"VK_KHR_win32_surface\0";
pub const VK_KHR_GET_SURFACE_CAPABILITIES_2_EXTENSION_NAME: &[u8] =
    b"VK_KHR_get_surface_capabilities2\0";
pub const VK_KHR_SURFACE_MAINTENANCE_1_EXTENSION_NAME: &[u8] = b"VK_KHR_surface_maintenance1\0";
pub const VK_KHR_SWAPCHAIN_EXTENSION_NAME: &[u8] = b"VK_KHR_swapchain\0";
pub const VK_KHR_SWAPCHAIN_MAINTENANCE_1_EXTENSION_NAME: &[u8] =
    b"VK_KHR_swapchain_maintenance1\0";

pub type PfnVkVoidFunction = unsafe extern "system" fn();
pub type PfnVkGetInstanceProcAddr =
    unsafe extern "system" fn(VkInstance, *const u8) -> Option<PfnVkVoidFunction>;
pub type PfnVkGetDeviceProcAddr =
    unsafe extern "system" fn(VkDevice, *const u8) -> Option<PfnVkVoidFunction>;

#[repr(C)]
pub struct VkApplicationInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub pApplicationName: *const u8,
    pub applicationVersion: u32,
    pub pEngineName: *const u8,
    pub engineVersion: u32,
    pub apiVersion: u32,
}

#[repr(C)]
pub struct VkInstanceCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub pApplicationInfo: *const VkApplicationInfo,
    pub enabledLayerCount: u32,
    pub ppEnabledLayerNames: *const *const u8,
    pub enabledExtensionCount: u32,
    pub ppEnabledExtensionNames: *const *const u8,
}

#[repr(C)]
pub struct VkDirectDriverLoadingInfoLUNARG {
    pub sType: VkStructureType,
    pub pNext: *mut c_void,
    pub flags: VkFlags,
    pub pfnGetInstanceProcAddr: Option<PfnVkGetInstanceProcAddr>,
}

#[repr(C)]
pub struct VkDirectDriverLoadingListLUNARG {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub mode: u32,
    pub driverCount: u32,
    pub pDrivers: *const VkDirectDriverLoadingInfoLUNARG,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceIDProperties {
    pub sType: VkStructureType,
    pub pNext: *mut c_void,
    pub deviceUUID: [u8; VK_UUID_SIZE],
    pub driverUUID: [u8; VK_UUID_SIZE],
    pub deviceLUID: [u8; VK_LUID_SIZE],
    pub deviceNodeMask: u32,
    pub deviceLUIDValid: VkBool32,
}

impl Default for VkPhysicalDeviceIDProperties {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_ID_PROPERTIES;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceProperties {
    pub apiVersion: u32,
    pub driverVersion: u32,
    pub vendorID: u32,
    pub deviceID: u32,
    pub deviceType: u32,
    pub deviceName: [u8; VK_MAX_PHYSICAL_DEVICE_NAME_SIZE],
    pub pipelineCacheUUID: [u8; VK_UUID_SIZE],
    pub limits: [u8; 504],
    pub sparseProperties: [u32; 5],
}

impl Default for VkPhysicalDeviceProperties {
    fn default() -> Self {
        unsafe { core::mem::zeroed() }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceProperties2 {
    pub sType: VkStructureType,
    pub pNext: *mut c_void,
    pub properties: VkPhysicalDeviceProperties,
}

impl Default for VkPhysicalDeviceProperties2 {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_PROPERTIES_2;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceFeatures2 {
    pub sType: VkStructureType,
    pub pNext: *mut c_void,
    pub features: [VkBool32; 55],
}

impl Default for VkPhysicalDeviceFeatures2 {
    fn default() -> Self {
        let mut s: Self = unsafe { core::mem::zeroed() };
        s.sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2;
        s
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VkPhysicalDeviceSwapchainMaintenance1FeaturesKHR {
    pub sType: VkStructureType,
    pub pNext: *mut c_void,
    pub swapchainMaintenance1: VkBool32,
}

impl Default for VkPhysicalDeviceSwapchainMaintenance1FeaturesKHR {
    fn default() -> Self {
        Self {
            sType: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SWAPCHAIN_MAINTENANCE_1_FEATURES_KHR,
            pNext: core::ptr::null_mut(),
            swapchainMaintenance1: VK_FALSE,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkExtent2D {
    pub width: u32,
    pub height: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkExtent3D {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkOffset3D {
    pub x: i32,
    pub y: i32,
    pub z: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkQueueFamilyProperties {
    pub queueFlags: VkFlags,
    pub queueCount: u32,
    pub timestampValidBits: u32,
    pub minImageTransferGranularity: VkExtent3D,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkMemoryType {
    pub propertyFlags: VkFlags,
    pub heapIndex: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkMemoryHeap {
    pub size: VkDeviceSize,
    pub flags: VkFlags,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkPhysicalDeviceMemoryProperties {
    pub memoryTypeCount: u32,
    pub memoryTypes: [VkMemoryType; VK_MAX_MEMORY_TYPES],
    pub memoryHeapCount: u32,
    pub memoryHeaps: [VkMemoryHeap; VK_MAX_MEMORY_HEAPS],
}

#[repr(C)]
pub struct VkDeviceQueueCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub queueFamilyIndex: u32,
    pub queueCount: u32,
    pub pQueuePriorities: *const f32,
}

#[repr(C)]
pub struct VkDeviceQueueInfo2 {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub queueFamilyIndex: u32,
    pub queueIndex: u32,
}

#[repr(C)]
pub struct VkDeviceCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub queueCreateInfoCount: u32,
    pub pQueueCreateInfos: *const VkDeviceQueueCreateInfo,
    pub enabledLayerCount: u32,
    pub ppEnabledLayerNames: *const *const u8,
    pub enabledExtensionCount: u32,
    pub ppEnabledExtensionNames: *const *const u8,
    pub pEnabledFeatures: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkMemoryRequirements {
    pub size: VkDeviceSize,
    pub alignment: VkDeviceSize,
    pub memoryTypeBits: u32,
}

#[repr(C)]
pub struct VkMemoryAllocateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub allocationSize: VkDeviceSize,
    pub memoryTypeIndex: u32,
}

#[repr(C)]
pub struct VkImageCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub imageType: u32,
    pub format: u32,
    pub extent: VkExtent3D,
    pub mipLevels: u32,
    pub arrayLayers: u32,
    pub samples: VkFlags,
    pub tiling: u32,
    pub usage: VkFlags,
    pub sharingMode: u32,
    pub queueFamilyIndexCount: u32,
    pub pQueueFamilyIndices: *const u32,
    pub initialLayout: u32,
}

#[repr(C)]
pub struct VkBufferCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub size: VkDeviceSize,
    pub usage: VkFlags,
    pub sharingMode: u32,
    pub queueFamilyIndexCount: u32,
    pub pQueueFamilyIndices: *const u32,
}

#[repr(C)]
pub struct VkCommandPoolCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub queueFamilyIndex: u32,
}

#[repr(C)]
pub struct VkCommandBufferAllocateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub commandPool: VkCommandPool,
    pub level: u32,
    pub commandBufferCount: u32,
}

#[repr(C)]
pub struct VkCommandBufferBeginInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub pInheritanceInfo: *const c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkImageSubresourceRange {
    pub aspectMask: VkFlags,
    pub baseMipLevel: u32,
    pub levelCount: u32,
    pub baseArrayLayer: u32,
    pub layerCount: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkImageSubresourceLayers {
    pub aspectMask: VkFlags,
    pub mipLevel: u32,
    pub baseArrayLayer: u32,
    pub layerCount: u32,
}

#[repr(C)]
pub struct VkImageMemoryBarrier {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub srcAccessMask: VkFlags,
    pub dstAccessMask: VkFlags,
    pub oldLayout: u32,
    pub newLayout: u32,
    pub srcQueueFamilyIndex: u32,
    pub dstQueueFamilyIndex: u32,
    pub image: VkImage,
    pub subresourceRange: VkImageSubresourceRange,
}

#[repr(C)]
pub struct VkBufferMemoryBarrier {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub srcAccessMask: VkFlags,
    pub dstAccessMask: VkFlags,
    pub srcQueueFamilyIndex: u32,
    pub dstQueueFamilyIndex: u32,
    pub buffer: VkBuffer,
    pub offset: VkDeviceSize,
    pub size: VkDeviceSize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkBufferImageCopy {
    pub bufferOffset: VkDeviceSize,
    pub bufferRowLength: u32,
    pub bufferImageHeight: u32,
    pub imageSubresource: VkImageSubresourceLayers,
    pub imageOffset: VkOffset3D,
    pub imageExtent: VkExtent3D,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union VkClearColorValue {
    pub float32: [f32; 4],
    pub int32: [i32; 4],
    pub uint32: [u32; 4],
}

#[repr(C)]
pub struct VkFenceCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
}

#[repr(C)]
pub struct VkSemaphoreCreateInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
}

#[repr(C)]
pub struct VkSubmitInfo {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub waitSemaphoreCount: u32,
    pub pWaitSemaphores: *const VkSemaphore,
    pub pWaitDstStageMask: *const VkFlags,
    pub commandBufferCount: u32,
    pub pCommandBuffers: *const VkCommandBuffer,
    pub signalSemaphoreCount: u32,
    pub pSignalSemaphores: *const VkSemaphore,
}

#[repr(C)]
pub struct VkWin32SurfaceCreateInfoKHR {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub hinstance: HINSTANCE,
    pub hwnd: HWND,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkSurfaceCapabilitiesKHR {
    pub minImageCount: u32,
    pub maxImageCount: u32,
    pub currentExtent: VkExtent2D,
    pub minImageExtent: VkExtent2D,
    pub maxImageExtent: VkExtent2D,
    pub maxImageArrayLayers: u32,
    pub supportedTransforms: VkFlags,
    pub currentTransform: VkFlags,
    pub supportedCompositeAlpha: VkFlags,
    pub supportedUsageFlags: VkFlags,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VkSurfaceFormatKHR {
    pub format: u32,
    pub colorSpace: u32,
}

#[repr(C)]
pub struct VkSwapchainCreateInfoKHR {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub flags: VkFlags,
    pub surface: VkSurfaceKHR,
    pub minImageCount: u32,
    pub imageFormat: u32,
    pub imageColorSpace: u32,
    pub imageExtent: VkExtent2D,
    pub imageArrayLayers: u32,
    pub imageUsage: VkFlags,
    pub imageSharingMode: u32,
    pub queueFamilyIndexCount: u32,
    pub pQueueFamilyIndices: *const u32,
    pub preTransform: VkFlags,
    pub compositeAlpha: VkFlags,
    pub presentMode: u32,
    pub clipped: VkBool32,
    pub oldSwapchain: VkSwapchainKHR,
}

#[repr(C)]
pub struct VkSwapchainPresentFenceInfoKHR {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub swapchainCount: u32,
    pub pFences: *const VkFence,
}

#[repr(C)]
pub struct VkPresentInfoKHR {
    pub sType: VkStructureType,
    pub pNext: *const c_void,
    pub waitSemaphoreCount: u32,
    pub pWaitSemaphores: *const VkSemaphore,
    pub swapchainCount: u32,
    pub pSwapchains: *const VkSwapchainKHR,
    pub pImageIndices: *const u32,
    pub pResults: *mut VkResult,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct VkDeviceMemoryReportCallbackDataEXT {
    pub sType: VkStructureType,
    pub pNext: *mut c_void,
    pub flags: VkFlags,
    pub event_type: u32,
    pub memoryObjectId: u64,
    pub size: VkDeviceSize,
    pub objectType: u32,
    pub objectHandle: u64,
    pub heapIndex: u32,
}

// ---- Shared parsing, timing, and verification utilities ----

pub fn to_wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(core::iter::once(0)).collect()
}

pub fn cstr_to_string(buf: &[u8]) -> String {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

pub fn hex_bytes(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use core::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

/// Parse a 16-hex-digit adapter LUID string into little-endian 8-byte `VK_LUID_SIZE` form.
pub fn parse_luid_hex(text: &str) -> Option<[u8; VK_LUID_SIZE]> {
    if text.len() != VK_LUID_SIZE * 2 {
        return None;
    }
    let value = u64::from_str_radix(text, 16).ok()?;
    Some(value.to_le_bytes())
}

pub fn env_flag(name: &str) -> Result<bool, String> {
    match std::env::var(name) {
        Err(std::env::VarError::NotPresent) => Ok(false),
        Ok(val) if val == "0" => Ok(false),
        Ok(val) if val == "1" => Ok(true),
        Ok(other) => Err(format!("{name} must be 0 or 1, got {other:?}")),
        Err(e) => Err(format!("{name}: {e}")),
    }
}

pub fn is_windows_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    (bytes.len() >= 3 && bytes[1] == b':' && (bytes[2] == b'\\' || bytes[2] == b'/'))
        || (bytes.len() >= 2 && bytes[0] == b'\\' && bytes[1] == b'\\')
}

pub fn private_file_env(name: &str) -> Result<Option<PathBuf>, String> {
    match std::env::var(name) {
        Err(std::env::VarError::NotPresent) => Ok(None),
        Ok(raw) if raw.is_empty() => Ok(None),
        Ok(raw) => {
            let p = PathBuf::from(&raw);
            if cfg!(windows) && !is_windows_absolute(&raw) {
                return Err(format!("{name} must be an absolute path"));
            }
            if !p.is_file() {
                return Err(format!("{name} does not name an existing regular file"));
            }
            Ok(Some(p))
        }
        Err(e) => Err(format!("{name}: {e}")),
    }
}

pub unsafe fn exact_module(module: HMODULE, expected: &Path) -> bool {
    if module.is_null() {
        return false;
    }
    let mut loaded = [0u16; MAX_PATH];
    let len = sys::GetModuleFileNameW(module, loaded.as_mut_ptr(), MAX_PATH as DWORD) as usize;
    if len == 0 || len >= MAX_PATH {
        return false;
    }
    let actual = String::from_utf16_lossy(&loaded[..len]);
    let expected_str = expected.to_string_lossy();
    actual.eq_ignore_ascii_case(&expected_str)
}

pub fn qpc_ticks_to_us(ticks: i64, frequency: i64) -> i64 {
    if frequency <= 0 {
        return 0;
    }
    (ticks / frequency) * 1_000_000 + ((ticks % frequency) * 1_000_000) / frequency
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct MetricSummary {
    pub p50: i64,
    pub p95: i64,
    pub max: i64,
    pub mean: i64,
}

pub fn summarize_samples(samples: &[i64]) -> MetricSummary {
    if samples.is_empty() {
        return MetricSummary::default();
    }
    let mut sorted = samples.to_vec();
    sorted.sort_unstable();
    let n = sorted.len();
    let p50_idx = ((n * 50 + 99) / 100).saturating_sub(1);
    let p95_idx = ((n * 95 + 99) / 100).saturating_sub(1);
    let sum: i128 = sorted.iter().map(|&v| v as i128).sum();
    MetricSummary {
        p50: sorted[p50_idx],
        p95: sorted[p95_idx],
        max: sorted[n - 1],
        mean: (sum / n as i128) as i64,
    }
}

pub fn verify_rgba_buffer(pixels: &[u8], expected_rgba: [u8; 4]) -> Result<(), usize> {
    for (idx, &byte) in pixels.iter().enumerate() {
        if byte != expected_rgba[idx % 4] {
            return Err(idx);
        }
    }
    Ok(())
}

/// Verify that `expected_luid` belongs to exactly one native Lightning hardware DXGI adapter.
pub fn verify_dxgi_hardware_luid(expected: &[u8; VK_LUID_SIZE]) -> bool {
    #[cfg(not(windows))]
    {
        let _ = expected;
        false
    }
    #[cfg(windows)]
    unsafe {
        use crate::memory_contract::{DEVICE_ID, VENDOR_ID};
        let dxgi_w = to_wide("dxgi.dll");
        let module = sys::LoadLibraryExW(
            dxgi_w.as_ptr(),
            core::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if module.is_null() {
            return false;
        }
        let proc = sys::GetProcAddress(module, b"CreateDXGIFactory1\0".as_ptr());
        if proc.is_null() {
            sys::FreeLibrary(module);
            return false;
        }
        let create_factory: unsafe extern "system" fn(*const GUID, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(proc);
        let mut factory: *mut c_void = core::ptr::null_mut();
        if create_factory(&IID_IDXGIFACTORY1, &mut factory) < 0 || factory.is_null() {
            sys::FreeLibrary(module);
            return false;
        }
        let enum_adapters1: unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> HRESULT =
            core::mem::transmute(com_vtbl_slot(factory, 12));
        let mut matches = 0u32;
        for index in 0..16u32 {
            let mut adapter: *mut c_void = core::ptr::null_mut();
            let hr = enum_adapters1(factory, index, &mut adapter);
            if hr == DXGI_ERROR_NOT_FOUND {
                break;
            }
            if hr < 0 {
                com_release(&mut factory);
                sys::FreeLibrary(module);
                return false;
            }
            let get_desc1: unsafe extern "system" fn(*mut c_void, *mut DXGI_ADAPTER_DESC1) -> HRESULT =
                core::mem::transmute(com_vtbl_slot(adapter, 10));
            let mut desc = DXGI_ADAPTER_DESC1::default();
            let desc_hr = get_desc1(adapter, &mut desc);
            com_release(&mut adapter);
            if desc_hr < 0 {
                com_release(&mut factory);
                sys::FreeLibrary(module);
                return false;
            }
            let mut luid_bytes = [0u8; VK_LUID_SIZE];
            luid_bytes[0..4].copy_from_slice(&desc.AdapterLuid.LowPart.to_le_bytes());
            luid_bytes[4..8].copy_from_slice(&desc.AdapterLuid.HighPart.to_le_bytes());
            if desc.VendorId == VENDOR_ID
                && desc.DeviceId == DEVICE_ID
                && (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) == 0
                && luid_bytes == *expected
            {
                matches += 1;
            }
        }
        com_release(&mut factory);
        sys::FreeLibrary(module);
        matches == 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luid_hex_parsing_produces_little_endian_bytes() {
        let bytes = parse_luid_hex("0123456789abcdef").unwrap();
        assert_eq!(bytes, [0xef, 0xcd, 0xab, 0x89, 0x67, 0x45, 0x23, 0x01]);
        assert!(parse_luid_hex("0123").is_none());
        assert!(parse_luid_hex("zzzzzzzzzzzzzzzz").is_none());
    }

    #[test]
    fn qpc_and_percentile_math_match_exact_contract() {
        assert_eq!(qpc_ticks_to_us(10_000_000, 10_000_000), 1_000_000);
        assert_eq!(qpc_ticks_to_us(166_667, 10_000_000), 16_666);
        assert_eq!(qpc_ticks_to_us(100, 0), 0);

        let samples: Vec<i64> = (1..=100).collect();
        let summary = summarize_samples(&samples);
        assert_eq!(summary.p50, 50);
        assert_eq!(summary.p95, 95);
        assert_eq!(summary.max, 100);
        assert_eq!(summary.mean, 50);
    }

    #[test]
    fn rgba_buffer_and_vulkan_abi_sizes_validate_cleanly() {
        let good = [17, 85, 204, 255, 17, 85, 204, 255];
        assert_eq!(verify_rgba_buffer(&good, [17, 85, 204, 255]), Ok(()));
        let mut bad = good;
        bad[5] = 0;
        assert_eq!(verify_rgba_buffer(&bad, [17, 85, 204, 255]), Err(5));

        assert_eq!(core::mem::size_of::<LUID>(), 8);
        assert_eq!(core::mem::size_of::<VkExtent2D>(), 8);
        assert_eq!(core::mem::size_of::<VkExtent3D>(), 12);
        assert_eq!(core::mem::size_of::<VkMemoryRequirements>(), 24);
        assert_eq!(rgb_colorref(17, 85, 204), 0x00cc_5511);
    }
}
